"""Simulate Claude Code sessions. Check their state and who keeps a name after a restart."""
import json
import os
from pathlib import Path
import socket
import subprocess as sp
import sys
import tempfile
import time

binary = str(Path(sys.argv[1]).resolve())


def until(test):
    deadline = time.monotonic() + 10
    while not test():
        assert time.monotonic() < deadline, "timeout"
        time.sleep(0.1)


def run(*args, client=None, fail=False):
    p = sp.run([binary, *args], env=client or env, text=True, capture_output=True, timeout=10)
    assert (p.returncode != 0) == fail, (args, p.stdout, p.stderr)
    return p.stdout.strip()


def listed(name):
    return name + "@fixture" in run("agents")


def settle():
    """Give the daemon time for a full check of all sessions."""
    time.sleep(2.3)


class Session:
    """One running Claude Code process with its inbox and its own record."""
    count = 0

    def __init__(self, conversation, entrypoint="cli"):
        Session.count += 1
        self.process = sp.Popen(["sleep", "60"])
        self.path = root / f"{Session.count}.sock"
        self.inbox = socket.socket(socket.AF_UNIX)
        self.inbox.bind(str(self.path))
        self.inbox.listen()
        self.record = records / f"{self.process.pid}.json"
        self.entrypoint = entrypoint
        self.conversation = conversation
        self.write()
        self.client = dict(env, CLAUDE_CODE_MESSAGING_SOCKET=str(self.path))

    def switch(self, conversation):
        self.conversation = conversation
        self.write()

    def write(self, status="idle"):
        self.record.write_text(json.dumps(dict(
            pid=self.process.pid, sessionId=self.conversation, messagingSocketPath=str(self.path),
            entrypoint=self.entrypoint, status=status)))

    def call(self, *args, **options):
        return run(*args, client=self.client, **options)

    def crash(self):
        self.inbox.close()
        self.process.kill()
        self.process.wait()

    def exit(self):
        self.crash()
        self.path.unlink()
        self.record.unlink()


with tempfile.TemporaryDirectory(dir="/tmp") as work:
    root = Path(work)
    env = dict(PATH=os.environ["PATH"], HOME=work, RELAY_HOME=str(root / "state"))
    records = root / ".claude/sessions"
    records.mkdir(parents=True, mode=0o700)
    a, b, c, d = (f"{n}1111111-2222-4333-8444-555555555555" for n in "abcd")
    daemon = sp.Popen([binary, "start", "--host", "fixture"], env=env, stderr=sp.DEVNULL)
    try:
        until(lambda: sp.run([binary, "peers"], env=env, capture_output=True).returncode == 0)
        token = run("register", "sender", "--manual")
        # Closing right after registering is enough to remember the conversation.
        keeper = Session(a)
        keeper.call("register", "keeper")
        note = json.loads(keeper.call("send", "sender", "before restart"))["id"]
        keeper.exit()
        # The first call can come before the daemon looks again.
        keeper = Session(a)
        assert keeper.call("whoami") == "keeper@fixture"
        assert json.loads(keeper.call("read", note))["body"] == "before restart"
        # Agents may register again by habit. That confirms the name.
        assert keeper.call("register", "keeper") == "keeper@fixture"
        assert keeper.call("register", "keeper", "--resume") == "keeper@fixture"

        # The name follows /clear, but never into another agent's conversation.
        other = Session(c)
        other.call("register", "other")
        other.exit()
        keeper.switch(b)
        settle()
        keeper.switch(c)
        # Neither a copy of a live conversation nor a one-off run gets the name.
        copy = Session(b)
        settle()
        copy.call("whoami", fail=True)
        copy.call("register", "keeper", fail=True)
        assert keeper.call("whoami") == "keeper@fixture" and not listed("other")
        copy.exit()
        keeper.exit()
        until(lambda: not listed("keeper"))
        others = [Session(a), Session(b, entrypoint="sdk-cli"), Session(d)]
        settle()
        assert not listed("keeper") and not listed("other")
        keeper, other = Session(b), Session(c)
        until(lambda: listed("keeper") and listed("other"))
        assert keeper.call("whoami") == "keeper@fixture"
        assert other.call("whoami") == "other@fixture"
        for session in others:
            session.call("whoami", fail=True)
            session.exit()

        # A crash leaves the record and the socket file behind.
        keeper.crash()
        keeper = Session(b)
        until(lambda: sp.run([binary, "whoami"], env=keeper.client,
                             capture_output=True).returncode == 0)
        # Someone else may use a free name. They keep it.
        keeper.exit()
        until(lambda: not listed("keeper"))
        newer = Session(d)
        newer.call("register", "keeper")
        keeper = Session(b)
        settle()
        assert newer.call("whoami") == "keeper@fixture"
        keeper.call("whoami", fail=True)
        newer.exit()
        until(lambda: not listed("keeper"))
        settle()
        assert not listed("keeper")
        newer = Session(d)
        until(lambda: listed("keeper"))

        # The directory shows what a session is doing.
        sender = dict(env, RELAY_SESSION=token)
        for status, state in (("busy", "working"), ("waiting", "blocked")):
            newer.write(status)
            until(lambda: json.loads(run("status", "keeper"))["state"] == state)
            sent = json.loads(run("ask", "keeper", "question", "--no-wait", client=sender))
            assert ("warning" in sent) == (state == "blocked"), sent
            p = sp.run([binary, "ask", "keeper", "question", "--timeout", "1s"], env=sender,
                       text=True, capture_output=True)
            hint = "blocked, waiting for its user" if state == "blocked" else "still working"
            assert p.returncode and f"keeper@fixture is {hint}" in p.stderr, p.stderr
        newer.write("something new")
        until(lambda: json.loads(run("status", "keeper"))["state"] == "available")

        # An explicit unregister is final, before or after the session ends.
        run("unregister", "keeper")
        newer.exit()
        other.exit()
        until(lambda: not listed("other"))
        run("unregister", "other")
        run("unregister", "other", fail=True)
        newer, other = Session(d), Session(c)
        settle()
        assert not listed("keeper") and not listed("other")
        newer.call("whoami", fail=True)
        for session in (newer, other, keeper):
            session.exit()
        public = run("--json", "identities") + run("--json", "agents")
        assert not any(conversation in public for conversation in (a, b, c, d))
        print("States, restarts, copies, conversation switches, crashes and explicit removal passed")
    finally:
        daemon.terminate()
        daemon.wait(timeout=5)
