"""Install only into a disposable HOME."""
from contextlib import contextmanager
import json
import plistlib
from pathlib import Path
import shutil
import subprocess as sp
import sys
import tempfile
import time

package = Path(sys.argv[1]).resolve()
binary = package / "relay"
script = package / "scripts/install.sh"

with tempfile.TemporaryDirectory(dir="/tmp") as work:
    home = Path(work)
    env = dict(HOME=work, PATH="/usr/bin:/bin")
    dest = home / ".local/bin/relay"
    legacy = home / ".remote-a2a"
    state = home / ".agent-relay"
    codex = home / ".agents/skills/relay/SKILL.md"
    claude = home / ".claude/skills/relay/SKILL.md"

    hint = b"start your relay service"

    def install(*flags, fail=False, bootstrap=False):
        settings = dict(env, RELAY_BOOTSTRAP="1") if bootstrap else env
        result = sp.run(["sh", script, *flags], env=settings, capture_output=True, timeout=10)
        assert bool(result.returncode) == fail, result
        return result.stdout

    @contextmanager
    def server(exe, directory, settings, *args):
        process = sp.Popen([exe, "start", *args], env=settings)
        try:
            for _ in range(120):
                if (directory / "api.sock").is_socket():
                    break
                assert process.poll() is None
                time.sleep(.05)
            else:
                raise TimeoutError("daemon startup")
            def run(*cmd, token=""):
                return json.loads(sp.check_output([exe, "--json", *cmd],
                                  env=dict(settings, RELAY_SESSION=token), timeout=5))
            yield run
        finally:
            process.terminate()
            process.wait(timeout=5)

    def rejected(reason):
        r = sp.run([binary, "start", "--host", "fixture"], env=env, capture_output=True, timeout=5)
        assert r.returncode and reason in r.stderr, r.stderr

    assert hint in install()
    assert hint not in install(bootstrap=True)
    assert hint in install("--upgrade", bootstrap=True)
    with server(dest, state, env, "--host", "fixture"):
        assert not legacy.exists() and state.stat().st_mode & 0o777 == 0o700
    shutil.rmtree(state)
    assert dest.read_bytes() == binary.read_bytes() and not codex.exists()
    install("--codex-skill", "--claude-skill")
    assert codex.read_bytes() == claude.read_bytes() == (package / "skills/relay/SKILL.md").read_bytes()
    codex.write_text("custom")
    install("--codex-skill", fail=True)
    assert codex.read_text() == "custom"
    legacy.symlink_to(home)
    rejected(b"private directory")
    legacy.unlink()
    legacy.mkdir(mode=0o700)
    rejected(b"relay.sqlite")
    assert not state.exists()
    legacy.chmod(0o755)
    rejected(b"private directory")
    legacy.chmod(0o700)
    with dest.open("ab") as f:
        f.write(b"old")
    old = dest.read_bytes()
    install(fail=True)
    # The simulated old file lacks a valid signature on macOS.
    with server(binary, legacy, dict(env, RELAY_HOME=str(legacy)), "--host", "fixture") as run:
        run("invite", "peer")
        peers = run("peers")
        alice = run("register", "alice", "--manual")
        bob = run("register", "bob", "--manual")
        mid = run("send", "bob", "before upgrade", token=alice)["id"]
        install("--upgrade", fail=True)
        rejected(b"another relay")
        assert not state.exists() and dest.read_bytes() == old
    unit = home / ".config/systemd/user/remote-a2a.service"
    unit.parent.mkdir(parents=True)
    env_file = home / ".config/remote-a2a/environment"
    env_file.parent.mkdir()
    env_file.write_text("USER_SETTING=yes\n")
    plist = home / "Library/LaunchAgents/dev.remote-a2a.relay.plist"
    plist.parent.mkdir(parents=True)
    new_unit = unit.with_name("agent-relay.service")
    new_plist = plist.with_name("dev.nielspeter.agent-relay.plist")
    unit_text = (package / "packaging" / new_unit.name).read_text().replace("relay start", "relay start --tailscale")
    plist_text = (package / "packaging" / new_plist.name).read_text().replace("__HOME__", work)
    assert plistlib.loads(plist_text.encode())["SoftResourceLimits"]["NumberOfFiles"] > 256
    unit.write_text(unit_text.replace(".config/agent-relay", ".config/remote-a2a"))
    plist.write_text(plist_text.replace("dev.nielspeter.agent-relay", "dev.remote-a2a.relay")
                     .replace("/agent-relay.log", "/remote-a2a.log"))
    original = (legacy / "relay.sqlite").read_bytes()
    flags = ("--upgrade", "--migrate-services", "--codex-skill")
    install("--migrate-services", fail=True)
    state.mkdir(mode=0o700)
    rejected(b"both")
    install(*flags, fail=True)
    assert (legacy / "relay.sqlite").read_bytes() == original
    state.rmdir()
    new_plist.write_text("custom")
    install(*flags, fail=True)
    assert new_plist.read_text() == "custom" and dest.read_bytes() == old
    new_plist.unlink()
    enabled = unit.parent / "default.target.wants" / unit.name
    enabled.parent.mkdir()
    enabled.symlink_to(unit)
    install(*flags, fail=True)
    enabled.unlink()
    install(*flags)
    backup, = home.glob(".agent-relay-backup.*")
    assert backup.stat().st_mode & 0o077 == 0
    assert (backup/"state/relay.sqlite").read_bytes() == original
    assert (backup/"relay").read_bytes() == old
    assert (backup/"codex-SKILL.md").read_text() == "custom"
    assert codex.read_bytes() == claude.read_bytes()
    assert dest.read_bytes() == binary.read_bytes()
    assert new_unit.read_text() == unit_text
    assert plistlib.loads(new_plist.read_bytes()) == plistlib.loads(plist_text.encode())
    assert (home/".config/agent-relay/environment").read_text() == "USER_SETTING=yes\n"
    for path in (unit, plist, env_file):
        assert not path.exists() and (backup/path.name).is_file()
    assert not state.exists()
    with server(dest, home/"other", dict(env, RELAY_HOME=str(home/"other")), "--host", "custom") as run:
        assert run("peers")["local"] == "custom"
        assert not state.exists() and (legacy / "relay.sqlite").read_bytes() == original
    for _ in range(2):
        with server(dest, state, env) as run:
            assert not legacy.exists() and run("peers") == peers
            assert run("whoami", token=alice) == "alice@fixture"
            row, = run("inbox", token=bob)
            assert row["id"] == mid and row["body"] == "before upgrade"
    print("Fresh install, guarded upgrade, service migration, pairing, mail and restart passed")
