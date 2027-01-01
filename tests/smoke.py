"""Exercise packaged CLI, real Unix sockets, SQLite, stdio and a simulated SSH command."""
import json
import os
import socket
from concurrent.futures import ThreadPoolExecutor
from pathlib import Path
import subprocess as sp
import sys
import tempfile
import time

binary = str(Path(sys.argv[1]).resolve())


def until(test):
    deadline = time.monotonic() + 15
    while time.monotonic() < deadline:
        if test():
            return
        time.sleep(0.1)
    raise RuntimeError("Timed out waiting for " + str(test))


def run(host, *args, data=None, token=""):
    return sp.check_output(
        [binary, *args], env=dict(host, RELAY_SESSION=token),
        text=True, input=data, timeout=15
    ).strip()


def start(env, name):
    process = sp.Popen([binary, "start", "--host", name], env=env)
    running.append(process)
    until(lambda: Path(env["RELAY_HOME"], "peer.sock").is_socket() or process.poll() is not None)
    if process.poll() is not None:
        raise RuntimeError("Local socket startup failed")
    return process


def stop(process):
    process.terminate()
    process.wait(timeout=5)
    running.remove(process)


def check_hello(host):
    # Keep both inputs open and delay reading until after the helper has
    # started waiting for its second frame. A reader blocked inside read()
    # can outlive a select() timeout, so enforce the deadline from a thread.
    helpers = []
    with ThreadPoolExecutor(max_workers=2) as pool:
        try:
            for _ in range(2):
                helpers.append(sp.Popen(
                    [binary, "peer", "--stdio"], env=host,
                    stdin=sp.PIPE, stdout=sp.PIPE
                ))
            time.sleep(0.25)
            lines = [pool.submit(p.stdout.readline) for p in helpers]
            hellos = [json.loads(line.result(timeout=3)) for line in lines]
            assert all(h["host"] == "linux" and h["version"] == 1 for h in hellos)
            assert hellos[0]["nonce"] != hellos[1]["nonce"]
        finally:
            for helper in helpers:
                helper.stdin.close()
                try:
                    helper.wait(timeout=3)
                except sp.TimeoutExpired:
                    helper.kill()
                    helper.wait()
                helper.stdout.close()
    print("Both simultaneous helpers sent Hello with stdin open")


running = []
with tempfile.TemporaryDirectory(dir="/tmp") as work:
    root = Path(work)
    # No host lookup or live SSH. Only the expected, fixed remote command is accepted.
    ssh = root / "ssh"
    ssh.write_text("""#!/bin/sh
set -eu
for arg in "$@"; do last=$arg; done
test "$last" = 'relay peer --stdio'
export RELAY_HOME="$TEST_REMOTE_HOME"
exec "$TEST_BINARY" peer --stdio
""")
    ssh.chmod(0o700)
    mac = dict(HOME=work, PATH=work + ":/usr/bin:/bin",
               RELAY_HOME=str(root / "mac"), TEST_BINARY=binary,
               TEST_REMOTE_HOME=str(root / "linux"))
    linux = dict(mac, RELAY_HOME=mac["TEST_REMOTE_HOME"])
    try:
        start(mac, "mac")
        remote = start(linux, "linux")
        check_hello(linux)
        alice = run(mac, "register", "alice", "--manual")
        bob = run(linux, "register", "bob", "--manual")
        key = run(mac, "invite", "linux")
        run(linux, "trust", "mac", data=key + "\n")
        run(mac, "connect", "--ssh", "linux")
        until(lambda: "alice@mac" in run(linux, "list"))
        until(lambda: "bob@linux" in run(mac, "list"))
        assert json.loads(run(linux, "status", "alice"))["address"] == "alice@mac"
        assert json.loads(run(linux, "doctor", "alice"))["target"]["address"] == "alice@mac"
        assert json.loads(run(linux, "doctor", "test@unknown"))["target"]["issue"] == "unpaired host"
        def receipt(mid):
            row, = json.loads(run(linux, "inbox", "--sent", "--id", mid, token=bob))
            return row["receipt"]
        check = json.loads(run(linux, "send", "alice", "receipt check", token=bob))["id"]
        until(lambda: receipt(check) == "submitted")
        assert "receipt check" in run(mac, "inbox", token=alice)
        assert not json.loads(run(mac, "inbox", "--sent", "--id", check, token=alice))
        assert receipt(check) == "submitted"
        received, = json.loads(run(mac, "inbox", "--id", check, token=alice))
        assert received["receipt"] == "received"
        until(lambda: receipt(check) == "received")
        with sp.Popen([binary, "ask", "alice", "ping", "--timeout", "8s"],
                      env=dict(linux, RELAY_SESSION=bob), stdout=sp.PIPE, text=True) as ask:
            until(lambda: "ping" in run(mac, "inbox", token=alice))
            msg, = [m for m in json.loads(run(mac, "inbox", token=alice)) if m["asked"]]
            assert msg["to"] == "alice@mac" and msg["from"] == "bob@linux"
            run(mac, "reply", msg["id"], "pong", token=alice)
            assert ask.communicate(timeout=10)[0].strip() == "pong"
        assert receipt(msg["id"]) == "answered"
        # A fresh claimant cannot answer or receive a prior session's replies.
        # Explicit recovery restores both directions, even across a reconnect.
        def resume(host, name, key):
            return run(host, "register", name, "--manual", "--resume-id", key)

        def identity(host, name):
            return next(row["id"] for row in json.loads(run(host, "--json", "identities"))
                        if row["name"] == name and row["active"])

        def rejected_reply(host, token, mid):
            r = sp.run([binary, "reply", mid, "wrong"], env=dict(host, RELAY_SESSION=token),
                       text=True, capture_output=True, timeout=5)
            assert r.returncode != 0, r.stdout

        alice_id, bob_id = identity(mac, "alice"), identity(linux, "bob")
        reverse = json.loads(run(mac, "send", "bob", "from Mac", token=alice))["id"]
        until(lambda: reverse in run(linux, "inbox", token=bob))
        until(lambda: json.loads(run(mac, "inbox", "--sent", "--id", reverse,
                                    token=alice))[0]["status"] == "submitted")
        run(mac, "unregister", "alice")
        until(lambda: "alice@mac" not in run(linux, "agents"))
        fresh = run(mac, "register", "alice", "--manual")
        until(lambda: "alice@mac" in run(linux, "agents"))
        assert json.loads(run(mac, "inbox", token=fresh)) == []
        rejected_reply(mac, fresh, check)
        rejected_reply(linux, bob, reverse)
        run(mac, "unregister", "alice")
        alice = resume(mac, "alice", alice_id)
        run(linux, "unregister", "bob")
        bob = resume(linux, "bob", bob_id)
        stop(remote)
        until(lambda: "bob@linux" not in run(mac, "agents"))
        remote = start(linux, "linux")
        until(lambda: "bob@linux" in run(mac, "agents") and "alice@mac" in run(linux, "agents"))
        recovered, = json.loads(run(mac, "inbox", token=alice))
        assert recovered["id"] == check and recovered["recovered"]
        run(mac, "reply", check, "after reload", token=alice)
        run(linux, "reply", reverse, "after reload", token=bob)
        until(lambda: receipt(check) == "answered")
        until(lambda: json.loads(run(mac, "inbox", "--sent", "--id", reverse,
                                    token=alice))[0]["receipt"] == "answered")
        rejected_reply(mac, alice, check)
        rejected_reply(linux, bob, reverse)
        # A reply to a Mac send must wake the original Claude session over
        # the same link, even when the Linux side uses a manual mailbox.
        with socket.socket(socket.AF_UNIX) as sock:
            path = root / "claude.sock"
            sock.bind(str(path))
            sock.listen()
            sock.settimeout(8)
            claude = dict(mac, CLAUDE_CODE_MESSAGING_SOCKET=str(path))
            run(claude, "register", "reviewer")
            until(lambda: "reviewer@mac" in run(linux, "agents"))
            mid = json.loads(run(claude, "send", "bob", "review complete"))["id"]
            until(lambda: mid in run(linux, "inbox", token=bob))
            rid = json.loads(run(linux, "reply", mid, "thanks", token=bob))["id"]
            with sock.accept()[0] as incoming:
                incoming.settimeout(3)
                prompt = json.load(incoming.makefile("rb"))["message"]["content"]
            assert f"Peer reply {rid} from bob@linux" in prompt
            assert f"In-Reply-To: {mid}" in prompt and "thanks" not in prompt
            until(lambda: receipt(rid) == "submitted")
            run(claude, "unregister", "reviewer")
        stop(remote)
        until(lambda: "bob@linux" not in run(mac, "agents"))
        assert json.loads(run(mac, "doctor", "bob@linux"))["target"]["issue"] == "peer disconnected"
        # Historical lookups continue locally while the other daemon is down.
        histories = json.loads(run(mac, "--json", "history", "--with", "bob@linux", token=alice))
        assert {r["direction"] for r in histories} == {"sent", "received"}
        assert json.loads(run(mac, "read", msg["id"], token=alice))["body"] == "ping"
        assert json.loads(run(mac, "--json", "search", "PONG", "--with", "bob", token=alice))[0]["reply_to"] == msg["id"]
        start(linux, "linux")
        until(lambda: "bob@linux" in run(mac, "agents"))
        assert receipt(check) == receipt(msg["id"]) == "answered"
        assert "pong" in run(linux, "history", token=bob)
        req = {"jsonrpc":"2.0","id":1,"method":"tools/call",
               "params":{"name":"relay_whoami","arguments":{}}}
        out = run(linux, "mcp", token=bob, data=json.dumps(req)+"\n")
        assert json.loads(out)["result"]["content"][0]["text"] == "bob@linux"
        req["params"] = {"name":"relay_inbox","arguments":{"sent":True,"id":check}}
        result = json.loads(run(linux, "mcp", token=bob, data=json.dumps(req)+"\n"))["result"]
        assert json.loads(result["content"][0]["text"])[0]["receipt"] == "answered"
        second = run(linux, "register", "alice", "--manual")
        ambiguous = sp.run([binary, "send", "alice", "ambiguous"], text=True,
                           capture_output=True, timeout=5, env=dict(linux, RELAY_SESSION=bob))
        assert ambiguous.returncode != 0
        assert "alice@mac" in ambiguous.stderr and "alice@linux" in ambiguous.stderr
        assert json.loads(run(linux, "inbox", token=second)) == []
        run(linux, "send", "alice@linux", "explicit", token=bob)
        assert json.loads(run(linux, "inbox", token=second))[0]["body"] == "explicit"
        run(mac, "revoke", "linux")
        until(lambda: "alice@mac" not in run(linux, "agents"))
        print("Two-daemon CLI smoke test passed")
    finally:
        for proc in running[:]:
            if proc.poll() is None:
                stop(proc)
