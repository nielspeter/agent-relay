"""Portable owner recovery, upgrade, filtering and read-only receipt checks.

Optionally pass a 0.1.x relay as a second binary for a live migration fixture.
"""
from contextlib import contextmanager
import json
from pathlib import Path
import sqlite3
import subprocess as sp
import sys
import tempfile
import time
from uuid import UUID

binary = str(Path(sys.argv[1]).resolve())
old = str(Path(sys.argv[2]).resolve()) if len(sys.argv) > 2 else binary


def run(*args, token="", exe=binary, error=None):
    cmd = sp.run([exe, "--json", *args], env=dict(env, RELAY_SESSION=token), text=True,
                 capture_output=True, timeout=10)
    if error is not None:
        assert cmd.returncode and error in cmd.stderr, (args, cmd.stderr)
        return
    assert cmd.returncode == 0, (args, cmd.stderr)
    return json.loads(cmd.stdout)


@contextmanager
def daemon(exe=binary):
    proc = sp.Popen([exe, "start", "--host", "fixture"], env=env)
    try:
        for _ in range(150):
            if (state / "api.sock").is_socket():
                break
            assert proc.poll() is None
            time.sleep(.05)
        else:
            raise TimeoutError("missing relay socket")
        yield
    finally:
        proc.terminate()
        proc.wait(timeout=5)


with tempfile.TemporaryDirectory(dir="/tmp") as work:
    state = Path(work) / "state"
    env = dict(HOME=work, RELAY_HOME=str(state), PATH="/usr/bin:/bin", USER="fixture")
    text = "ø" * 122 + "\nSensitive second line: SiGning"
    with daemon(old):
        def legacy(*args, **kwargs):
            return run(*args, exe=old, **kwargs)

        obsolete = legacy("register", "worker", "--manual")
        sender = legacy("register", "sender", "--manual")
        foreign = legacy("send", "worker", "unrelated identity", token=sender)["id"]
        legacy("unregister", "worker")
        user = legacy("register", "worker", "--manual")
        mid = legacy("send", "worker", text, token=sender)["id"]
        outgoing = legacy("send", "sender", "back", token=user)["id"]
    if old == binary:
        # Simulate the legacy state shape even without a previous release.
        with sqlite3.connect(state / "relay.sqlite") as db:
            doc = json.loads(db.execute("SELECT doc FROM state_v1").fetchone()[0])
            del doc["identities"]
            db.execute("UPDATE state_v1 SET doc=?", (json.dumps(doc),))

    with daemon():
        def profile(name):
            item, = [i for i in run("identities") if i["name"] == name and i["active"]]
            assert UUID(item["id"]).version == 4
            return item["id"]

        worker_id = profile("worker")
        assert worker_id not in str(run("agents"))
        rows = run("history", "--with", "sender", "--since", "7d", token=user)
        assert [r["direction"] for r in rows] == ["sent", "received"]
        assert rows[1]["preview"] == "ø" * 120 + "…" and not any("body" in r for r in rows)
        display = sp.check_output([binary, "history"], text=True, env=dict(env, RELAY_SESSION=user))
        assert mid in display and "Sensitive" not in display
        assert run("history", "--limit", "1", "--offset", "1", token=user) == rows[1:]
        assert run("history", "--grep", "SIGNING", token=user) == rows[1:]
        assert run("search", "signing", "--with", "sender@fixture", token=user) == rows[1:]
        assert run("read", mid, token=user)["body"] == text
        assert run("read", outgoing, token=user)["body"] == "back"
        run("read", foreign, token=user, error="no such message")
        run("history", token=obsolete, error="unregistered")
        run("history", "--limit", "101", token=user, error="limit")
        run("history", "--since", "1y", token=user, error="duration")
        run("search", " ", token=user, error="search text")
        run("register", "noone", "--resume", "--manual", error="no saved identity")
        run("register", "worker", "--resume", "--manual", error="name taken")
        run("register", "other", "--resume-id", worker_id, "--manual", error="still registered")
        run("unregister", "worker")
        run("history", token=user, error="unregistered")
    with daemon():
        resumed = run("register", "worker", "--manual", "--resume")
        assert resumed != user and profile("worker") == worker_id
        assert run("history", token=resumed) == rows
        incoming, = run("inbox", token=resumed)
        sent, = run("inbox", "--sent", token=resumed)
        assert incoming["id"] == mid and incoming["recovered"]
        assert sent["id"] == outgoing and sent["recovered"]
        assert run("read", mid, token=resumed)["receipt"] == "submitted"
        assert run("inbox", "--sent", "--id", mid, token=sender)[0]["receipt"] == "submitted"
        run("reply", mid, "recovered", token=resumed)
        run("reply", outgoing, "late answer", token=sender)
        run("reply", mid, "duplicate", token=resumed, error="already answered")
        assert run("read", mid, token=sender)["receipt"] == "answered"
        assert run("read", outgoing, token=resumed)["receipt"] == "answered"
        remaining, = run("inbox", token=resumed)
        assert remaining["body"] == "late answer" and not remaining["recovered"]
        unanswered = run("send", "worker", "before rename", token=sender)["id"]
        rows = run("history", token=resumed)
        run("unregister", "worker")
        fresh = run("register", "worker", "--manual")
        assert profile("worker") != worker_id and run("history", token=fresh) == []
        run("read", mid, token=fresh, error="no such message")
        run("reply", unanswered, "different owner", token=fresh, error="no such received")
        different = run("send", "worker", "fresh identity only", token=sender)["id"]
        run("unregister", "worker")
        run("register", "worker", "--manual", "--resume", error="multiple saved identities")
        profiles = {r["id"]:r for r in run("identities") if r["name"] == "worker"}
        saved = profiles[worker_id]
        assert saved["adapter"] == "manual" and saved["message_count"] == 5
        assert saved["last_message_id"] == unanswered and saved["last_activity"] == rows[0]["created"]
        assert sorted(p["message_count"] for p in profiles.values()) == [1, 5]
        listing = sp.check_output([binary, "identities"], text=True, env=env)
        assert worker_id in listing and unanswered[:8] in listing and "manual" in listing
        assert "Sensitive" not in listing and "Sensitive" not in str(profiles)
        renamed = run("register", "review", "--manual", "--resume-id", worker_id)
        assert profile("review") == worker_id
        assert run("history", token=renamed) == rows
        assert run("inbox", token=renamed) == []
        run("reply", unanswered, "changed address", token=renamed, error="no such received")
        run("read", different, token=renamed, error="no such message")
        run("send", "sender", "renamed", token=renamed)
    with daemon():
        assert profile("review") == worker_id
        rows = run("history", token=renamed)
        assert len(rows) == 6 and rows[0]["from"] == "review@fixture"
        assert run("history", "--with", "missing", token=renamed) == []
    print("Legacy upgrade, identity isolation, receipts, search, resume and rename passed")
