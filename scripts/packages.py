"""Stage npm and Homebrew packages from three verified release archives. No publishing."""
import hashlib
import json
from pathlib import Path
import shutil
import subprocess
import sys
import tarfile
import tempfile
import tomllib

root = Path(__file__).resolve().parents[1]
source = Path(sys.argv[1]) if len(sys.argv) > 1 else root / "dist"
output = root / "dist/packages"
output.mkdir(parents=True, exist_ok=True)
version = tomllib.loads((root / "Cargo.toml").read_text())["package"]["version"]
templates = root / "packaging"
formula = (templates / "agent-relay.rb.in").read_text().replace("@VERSION@", version)
manifest = json.loads((templates / "npm/package.json").read_text())
manifest["version"] = version
del manifest["private"]

with tempfile.TemporaryDirectory() as work:
    package = Path(work)
    for target in ("aarch64-apple-darwin", "aarch64-unknown-linux-gnu", "x86_64-unknown-linux-gnu"):
        name = f"agent-relay-{version}-{target}"
        archive = source / f"{name}.tar.gz"
        digest = hashlib.sha256(archive.read_bytes()).hexdigest()
        if Path(f"{archive}.sha256").read_text().split() != [digest, archive.name]:
            sys.exit(f"Checksum mismatch for {archive.name}")
        formula = formula.replace(f"@{target}@", digest)
        with tarfile.open(archive, "r:gz") as tar:
            member = tar.getmember(f"{name}/relay")
            if not member.isfile():
                sys.exit(f"Expected a regular executable in {archive.name}")
            dest = package / target / "relay"
            dest.parent.mkdir()
            with tar.extractfile(member) as binary, dest.open("wb") as file:
                shutil.copyfileobj(binary, file)
            dest.chmod(0o755)
    shutil.copy(templates / "npm/relay", package / "relay")
    shutil.copy(templates.parent / "LICENSE", package / "LICENSE")
    (package / "package.json").write_text(json.dumps(manifest, indent=2) + "\n")
    (package / "README.md").write_text(
        "# Agent Relay\n\nRun `relay --help` to get started. "
        "See the [setup guide](https://github.com/nielspeter/agent-relay#readme).\n")
    subprocess.run(["npm", "pack", "--ignore-scripts", "--pack-destination", output],
                   cwd=package, check=True)
    (output / "agent-relay.rb").write_text(formula)
