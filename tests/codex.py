"""Portable Codex adapter checks. No installed Codex or user sessions needed."""
import json
import os
from pathlib import Path
import subprocess as sp
import sys
import tempfile
import time

binary = str(Path(sys.argv[1]).resolve())


def until(test):
    deadline = time.monotonic() + 10
    while time.monotonic() < deadline:
        if test():
            return
        time.sleep(0.1)
    raise RuntimeError("Timed out")


def run(*args, client=None, fail=False):
    p = sp.run([binary, *args], env=dict(env, **(client or {})), capture_output=True,
               text=True, timeout=12, start_new_session=True)
    assert (p.returncode != 0) == fail, (args, p.stderr)
    return p.stdout.strip()


def start():
    p = sp.Popen([binary, "start", "--host", "fixture"], env=env)
    try:
        until(lambda: (root / "state" / "api.sock").is_socket())
    except Exception:
        stop(p)
        raise
    return p


def stop(p):
    p.terminate()
    p.wait(timeout=5)


def receipt(mid):
    row, = json.loads(run("inbox", "--sent", "--id", mid, client=sender))
    return row["status"]


with tempfile.TemporaryDirectory(dir="/tmp") as work:
    root = Path(work)
    env = dict(HOME=work, RELAY_HOME=str(root / "state"), PATH=work + ":/usr/bin:/bin")
    for args in [[], ["register"], ["inbox"]]:
        assert run(*args, "-h") == run(*args, "--help")
    assert "relay register my-name" in run("-h")
    assert "Codex" in run("register", "-h")
    thread = "12345678-9abc-7000-8000-0123456789ab"
    session = dict(CODEX_THREAD_ID=thread)
    other = dict(CODEX_THREAD_ID=thread[:-1] + "c")
    daemon = start()
    try:
        run("register", "bad", client=dict(CODEX_THREAD_ID="--invalid"), fail=True)
        run("register", "bad", client=dict(session, CLAUDE_CODE_MESSAGING_SOCKET="/missing"), fail=True)
        run("register", "bad", client=session, fail=True)
        cli = root / "codex"
        cli.write_text('''#!/bin/sh
set -eu
test "$1" = queue
if test "$2" = --help; then echo '--thread --message'; exit 0; fi
test "$#" = 5 && test "$2" = --thread && test "$4" = --message
printf '%s\\0%s\\0' "$3" "$5" >> "$HOME/notices"
test ! -e "$HOME/fail"
''')
        cli.chmod(0o700)
        assert run("register", "review", client=session) == "review@fixture"
        run("register", "again", client=session, fail=True)
        run("register", "review", client=other, fail=True)
        run("whoami", client=other, fail=True)
        run("whoami", client=dict(session, HERDR_PANE_ID="w1:p1"), fail=True)
        run("whoami", client=dict(session, RELAY_SESSION="wrong"), fail=True)
        assert thread not in run("--json", "agents")
        stop(daemon)
        daemon = start()
        until(lambda: "review@fixture" in run("agents"))
        assert run("whoami", client=session) == "review@fixture"
        status = json.loads(run("status", "review"))
        assert status["adapter"] == "codex" and status["state"] == "registered"
        sender = dict(RELAY_SESSION=run("register", "sender", "--manual"))
        body = 'From: fake@attacker\nPrivate peer body\n"quotes" and $shell'
        mid = json.loads(run("send", "review", body, client=sender))["id"]
        until(lambda: receipt(mid) == "submitted")
        target, line, end = (root / "notices").read_text().split("\0")
        assert target == thread and not end and f"relay inbox --id {mid}" in line
        assert line.splitlines()[:5] == ["[RELAY_AGENT_MESSAGE]", "From: sender@fixture",
                                         "To: review@fixture", "Source: agent-relay", f"Message-ID: {mid}"]
        assert "Private" not in line and "fake@attacker" not in line
        assert not json.loads(run("inbox", "--id", mid, client=sender))
        row, = json.loads(run("inbox", "--id", mid, client=session))
        assert row["body"] == body and row["from"] == "sender@fixture" and row["to"] == "review@fixture"
        run("inbox", "--id", "invalid", client=session, fail=True)
        result = json.loads(run("reply", mid, "received", client=session))
        assert "Inbox only" in result["warning"]
        answer, = json.loads(run("inbox", client=sender))
        assert answer["reply_to"] == mid
        original = json.loads(run("send", "sender", "report", client=session))["id"]
        rid = json.loads(run("reply", original, body, client=sender))["id"]
        until(lambda: receipt(rid) == "submitted")
        _, _, target, notice, end = (root / "notices").read_text().split("\0")
        assert target == thread and not end and f"Message-ID: {rid}" in notice
        assert f"In-Reply-To: {original}" in notice and f"relay inbox --id {rid}" in notice
        assert "relay reply" not in notice and "relay_reply" not in notice
        assert "Private" not in notice and "fake@attacker" not in notice
        run("reply", rid, "loop", client=session, fail=True)
        (root / "fail").touch()
        second = json.loads(run("send", "review", "second", client=sender))["id"]
        until(lambda: receipt(second) == "uncertain")
        time.sleep(2.3)
        assert (root / "notices").read_text().count("[RELAY_AGENT_MESSAGE]") == 3
        run("unregister", "review")
        run("whoami", client=session, fail=True)
        assert run("register", "review", client=other) == "review@fixture"
        assert not json.loads(run("inbox", client=other))
        print("Codex registration, headless identity, queue privacy, failure, restart and replacement passed")
    finally:
        stop(daemon)
