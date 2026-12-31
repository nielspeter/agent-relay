# Build and test Agent Relay

From a source checkout with stable Rust, Python 3 and system SQLite available, run the native checks.

```sh
cargo fmt --check
cargo clippy --locked --all-targets -- -D warnings
cargo test --locked
cargo build --release --locked
scripts/package.sh "$(rustc -vV | sed -n 's/^host: //p')" target/release/relay
```

The packaging script writes a tarball and a SHA-256 file to `dist/`. Extract one build into a fresh directory. From inside the extracted folder run the portable tests.

```sh
python3 tests/smoke.py ./relay
python3 tests/history.py ./relay
python3 tests/standalone.py ./relay
python3 tests/codex.py ./relay
python3 tests/mcp_identity.py ./relay
python3 tests/mcp_prompts.py ./relay
python3 tests/install.py .
```

These tests use disposable state. The history test checks recovery, isolation, migration and receipts. To test an upgrade from an actual older binary, run `python3 tests/history.py ./relay /path/to/0.1.x/relay`. The smoke test uses a local SSH stand-in. For a live deployment follow the [two-host acceptance test](protocol.md#two-host-acceptance-test).

## Optional client checks

The following checks use installed client programs, temporary homes and local model stubs. Run only the checks supported by your environment.

- `python3 tests/mcp_clients.py ./relay` exercises both clients. Append `codex` or `claude` to select one. A managed Claude installation that requires an organization login may reject the stub. In that case run the Codex subset and record the Claude check as blocked.
- `python3 tests/codex_queue.py ./relay` checks the queue fallback. Add `--tui` for the interactive terminal test with Python's `pexpect`.
- `python3 tests/claude_socket.py ./relay` exercises Claude Code's inbox parser.

## Known limitations

A loaded Codex thread can outlive its terminal. A submitted message may still be waiting for the agent to read it. Check the [receipt](../README.md#check-a-receipt) before retrying.

The standalone test changes permissions on a live Claude inbox, restarts the daemon, and checks delivery and removal diagnostics. During an upgrade, Relay converts an older socket binding only if its saved metadata still matches. If it already changed, check `relay doctor NAME@HOST` and `relay_whoami` before re-registering. A new Claude process normally has a new inbox.
