"""Install only into a disposable HOME. An optional second argument is an older relay."""
import os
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
    state = home / ".remote-a2a"
    codex = home / ".agents/skills/relay/SKILL.md"
    claude = home / ".claude/skills/relay/SKILL.md"

    def install(*flags, fail=False):
        result = sp.run(["sh", script, *flags], env=env, capture_output=True, timeout=10)
        assert bool(result.returncode) == fail, result

    install()
    assert dest.read_bytes() == binary.read_bytes() and not codex.exists()
    install("--codex-skill", "--claude-skill")
    assert codex.read_bytes() == claude.read_bytes() == (package / "skills/relay/SKILL.md").read_bytes()
    codex.write_text("custom")
    install("--codex-skill", fail=True)
    assert codex.read_text() == "custom"
    if len(sys.argv) > 2:
        shutil.copyfile(sys.argv[2], dest)
    else:
        with dest.open("ab") as f:
            f.write(b"old")
    old = dest.read_bytes()
    install(fail=True)
    # Use the packaged executable if the simulated old file lacks a valid signature.
    with sp.Popen([dest if len(sys.argv) > 2 else binary, "start", "--host", "fixture"], env=env) as daemon:
        try:
            for _ in range(100):
                if (state / "api.sock").is_socket():
                    break
                time.sleep(0.05)
            assert (state / "api.sock").is_socket()
            install("--upgrade", fail=True)
            assert dest.read_bytes() == old
        finally:
            daemon.terminate()
            daemon.wait(timeout=5)
    install("--upgrade", "--codex-skill")
    backup, = home.glob(".remote-a2a-backup.*")
    assert backup.stat().st_mode & 0o077 == 0
    assert (backup/"state/relay.sqlite").read_bytes() == (state/"relay.sqlite").read_bytes()
    assert (backup/"relay").read_bytes() == old
    assert (backup/"codex-SKILL.md").read_text() == "custom"
    assert codex.read_bytes() == claude.read_bytes()
    assert dest.read_bytes() == binary.read_bytes()
    print("Fresh install, skill conflict, running-service guard, upgrade and backups passed")
