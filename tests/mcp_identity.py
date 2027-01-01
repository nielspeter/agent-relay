"""Portable stdio routing tests with two Codex IDs and a disposable Claude socket."""
import json
from pathlib import Path
import socket
import subprocess as sp
import sys
import tempfile
import time

binary = str(Path(sys.argv[1]).resolve())
alice = "12345678-9abc-7000-8000-0123456789ab"
bob = "12345678-9abc-7000-8000-0123456789cd"


def client(**extra):
    return sp.Popen([binary, "mcp"], env=dict(env, **extra), stdin=sp.PIPE, stdout=sp.PIPE,
                    text=True, start_new_session=True)


def call(proc, tool, thread=None, fail=False, meta=None, **args):
    params = dict(name="relay_"+tool, arguments=args)
    if thread is not None:
        params["_meta"] = {"threadId": thread}
    if meta is not None:
        params["_meta"] = meta
    print(json.dumps(dict(id=1, jsonrpc="2.0", method="tools/call", params=params)),
          file=proc.stdin, flush=True)
    result = json.loads(proc.stdout.readline())["result"]
    assert result["isError"] == fail, (tool, result)
    return result["content"][0]["text"]


with tempfile.TemporaryDirectory(dir="/tmp") as work:
    root = Path(work)
    env = dict(HOME=work, PATH=work+":/usr/bin:/bin", HERDR_PANE_ID="stale")
    cli = root / "codex"
    cli.write_text('#!/bin/sh\nif test "$2" = --help; then echo "--thread --message"; fi\n')
    cli.chmod(0o700)
    daemon = sp.Popen([binary, "start", "--host", "fixture"], env=env)
    try:
        for _ in range(100):
            if (root / ".agent-relay/api.sock").is_socket():
                break
            time.sleep(.05)
        with client() as p:
            call(p, "register", fail=True, name="missing")
            call(p, "register", alice, fail=True, name="alice", pane="stale")
            call(p, "register", alice, fail=True, name="alice", manual=True)
            assert call(p, "register", alice, name="alice") == "alice@fixture"
            call(p, "register", bob, fail=True, name="alice")
            call(p, "register", alice, fail=True, name="duplicate")
            assert call(p, "register", bob, name="bob") == "bob@fixture"
            assert call(p, "whoami", alice.upper()) == "alice@fixture"
            assert call(p, "whoami", bob) == "bob@fixture"
            assert call(p, "whoami", meta={"x-codex-turn-metadata":{"thread_id":alice}}) == "alice@fixture"
            call(p, "whoami", meta={"threadId":bob,"x-codex-turn-metadata":{"thread_id":alice}}, fail=True)
            call(p, "whoami", threadId=alice, fail=True)
            call(p, "whoami", fail=True)
            call(p, "whoami", "invalid", fail=True)
            call(p, "unregister", alice, name="alice", fail=True)
            call(p, "send", alice, fail=True, threadId=bob, address="bob", body="wrong")
            mid = json.loads(call(p, "send", alice, address="bob", body="fixture"))["id"]
            assert json.loads(call(p, "inbox", alice, id=mid)) == []
            call(p, "register", bob, name="recover", resume=True, fail=True)
            call(p, "identities", bob, fail=True)
            call(p, "read", "12345678-9abc-7000-8000-0123456789ef", id=mid, fail=True)
            call(p, "history", bob, owner="alice", fail=True)
            call(p, "history", bob, limit="1", fail=True)
            call(p, "search", bob, query=" ", fail=True)
            call(p, "history", bob, since="0d", fail=True)
            row, = json.loads(call(p, "history", bob, limit=1, **{"with":"alice","since":"1h"}))
            assert row["id"] == mid and row["direction"] == "received" and "body" not in row
            assert json.loads(call(p, "search", bob, query="FIXTURE")) == [row]
            assert json.loads(call(p, "read", bob, id=mid))["body"] == "fixture"
            assert json.loads(call(p, "history", alice))[0]["receipt"] != "received"
            call(p, "reply", alice, id=mid, body="wrong", fail=True)
            received, = json.loads(call(p, "inbox", bob, id=mid))
            assert (received["from"],received["to"]) == ("alice@fixture","bob@fixture")
            call(p, "reply", bob, id=mid, body="ok")
            answer, = json.loads(call(p, "inbox", alice))
            assert answer["from"] == "bob@fixture" and answer["reply_to"] == mid
            assert alice not in call(p, "agents") and bob not in call(p, "agents")
        with client(CODEX_THREAD_ID=alice) as p:
            call(p,"whoami",bob,fail=True)
        with client(RELAY_SESSION="manual") as p:
            call(p,"register",name="unsafe",fail=True)
        with socket.socket(socket.AF_UNIX) as sock:
            path = root/"claude.sock"
            sock.bind(str(path))
            sock.listen()
            with client(CLAUDE_CODE_MESSAGING_SOCKET="uds:"+str(path)) as p:
                assert call(p, "register", name="review") == "review@fixture"
                assert call(p, "whoami") == "review@fixture"
                call(p, "whoami", alice, fail=True)
                old_mid = json.loads(call(p,"send",address="bob",body="before restart"))["id"]
                for _ in range(120):
                    sent, = json.loads(call(p,"inbox",id=old_mid,sent=True))
                    if sent["status"] == "submitted":
                        break
                    time.sleep(.05)
                assert sent["status"] == "submitted"
                call(p,"read",id=mid,fail=True)
                path.unlink()
                call(p, "whoami", fail=True)
        # The owner CLI explicitly restores access for the replacement Claude inbox.
        with socket.socket(socket.AF_UNIX) as sock:
            sock.bind(str(path))
            sock.listen()
            current = dict(env, CLAUDE_CODE_MESSAGING_SOCKET=str(path))
            for _ in range(100):
                if "review@fixture" not in sp.check_output([binary,"agents"],env=env,text=True):
                    break
                time.sleep(.05)
            saved, = [r for r in json.loads(sp.check_output([binary,"--json","identities"],env=current))
                      if r["name"] == "review"]
            assert saved["adapter"] == "claude" and saved["last_message_id"] == old_mid
            registration = sp.run([binary,"--native","register","review","--resume-id",saved["id"]],
                                  env=current, text=True, capture_output=True, check=True)
            assert "relay --native whoami" in registration.stderr
            for args in (["whoami"], ["inbox"], ["inbox", "--sent"]):
                clean = {k:v for k,v in current.items() if k != "HERDR_PANE_ID"}
                expected = sp.check_output([binary, *args], env=clean)
                for key in ("HERDR_PANE_ID", "RELAY_SESSION"):
                    mixed = dict(clean, **{key:"unused-fixture-value"})
                    wrong = sp.run([binary, *args], env=mixed, capture_output=True, text=True)
                    assert wrong.returncode and key in wrong.stderr and "--native" in wrong.stderr
                    assert "unused-fixture-value" not in wrong.stderr
                    assert sp.check_output([binary, "--native", *args], env=mixed) == expected
            with client(CLAUDE_CODE_MESSAGING_SOCKET=str(path)) as p:
                assert call(p,"whoami") == "review@fixture"
                assert json.loads(call(p,"read",id=old_mid))["body"] == "before restart"
                assert json.loads(sp.check_output([binary,"--native","--json","history"],env=current))[0]["id"] == old_mid
                assert json.loads(sp.check_output([binary,"--native","--json","search","before"],env=current))[0]["id"] == old_mid
                assert json.loads(sp.check_output([binary,"--native","read",old_mid],env=current))["body"] == "before restart"
                assert json.loads(call(p,"inbox")) == []
                call(p,"reply",id=old_mid,body="old session",fail=True)
                with client() as other:
                    reply = json.loads(call(other,"reply",bob,id=old_mid,body="late answer"))
                sock.settimeout(8)
                with sock.accept()[0] as incoming:
                    incoming.settimeout(3)
                    prompt = json.load(incoming.makefile("rb"))["message"]["content"]
                assert reply["id"] in prompt and f"In-Reply-To: {old_mid}" in prompt
                assert "late answer" not in prompt
                sent, = json.loads(call(p,"inbox",id=old_mid,sent=True))
                assert sent["recovered"] and sent["receipt"] == "answered"

                def ask(proc, number, body):
                    params = dict(name="relay_ask", arguments=dict(address="bob", body=body))
                    print(json.dumps(dict(id=number, jsonrpc="2.0", method="tools/call", params=params)),
                          file=proc.stdin, flush=True)
                    for _ in range(100):
                        rows = [r for r in json.loads(call(other, "inbox", bob)) if r["body"] == body]
                        if rows:
                            return rows[0]["id"]
                        time.sleep(.05)
                    raise AssertionError("question not received")

                def woken_by(question, body):
                    reply = json.loads(call(other, "reply", bob, id=question, body=body))["id"]
                    with sock.accept()[0] as incoming:
                        incoming.settimeout(3)
                        prompt = json.load(incoming.makefile("rb"))["message"]["content"]
                    assert reply in prompt and body not in prompt, prompt

                with client() as other:
                    # Without waiting, the call returns an ID and the answer wakes the agent.
                    question = json.loads(call(p, "ask", address="bob", body="later", wait=False))["id"]
                    assert json.loads(call(other, "inbox", bob, id=question))[0]["asked"]
                    woken_by(question, "after returning")
                    call(p, "ask", address="bob", body="later", wait="no", fail=True)
                    # Other requests continue during an ask, which still gets its own answer.
                    question = ask(p, 50, "waiting")
                    assert call(p, "whoami") == "review@fixture"
                    call(other, "reply", bob, id=question, body="direct")
                    response = json.loads(p.stdout.readline())
                    assert response["id"] == 50 and response["result"]["content"][0]["text"] == "direct"
                    # Nobody reads the result of a cancelled call, so its answer must wake the agent.
                    question = ask(p, 51, "cancelled")
                    print(json.dumps(dict(jsonrpc="2.0", method="notifications/cancelled",
                                          params=dict(requestId=51))), file=p.stdin, flush=True)
                    assert call(p, "whoami") == "review@fixture"
                    woken_by(question, "after cancel")
                    assert call(p, "whoami") == "review@fixture"
                    # The same applies when the client shuts the server down.
                    with client(CLAUDE_CODE_MESSAGING_SOCKET=str(path)) as closing:
                        question = ask(closing, 52, "closed")
                        closing.stdin.close()
                        assert closing.wait(timeout=5) == 0
                    woken_by(question, "after close")
        print("MCP per-call identity, mailbox isolation, replies, missing and conflicting contexts passed")
    finally:
        daemon.terminate()
        daemon.wait(timeout=5)
