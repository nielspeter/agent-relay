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
python3 tests/restart.py ./relay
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

A loaded Codex thread can outlive its terminal and still appear `idle`. A submitted message may still be waiting for the agent to read it. Check the [receipt](../README.md#check-a-receipt) before retrying.

The standalone test changes permissions on a simulated Claude inbox, restarts the daemon, and checks delivery and removal diagnostics. During an upgrade, Relay converts an older socket binding only if its saved metadata still matches. If it already changed, check `relay doctor NAME@HOST` and `relay_whoami` before re-registering. A new Claude process normally has a new inbox.

## Live Linux and macOS results

On 2026-12-31, Codex on Linux x86-64 and Claude Code on Apple Silicon exchanged messages over a Mac-initiated SSH connection. Both hosts ran local Relay 0.2.0 builds from the source committed as [fa2cc79](https://github.com/nielspeter/agent-relay/commit/fa2cc79fbfb5cd417eb70d781021f0dcde8affa3). The [separate CI run on main](https://github.com/nielspeter/agent-relay/actions/runs/52948718515) passed on both Linux architectures and Apple Silicon.

| Check | Observed result |
| --- | --- |
| Linux daemon upgrade | The Mac reconnected over SSH. All seven addresses returned, and the Linux CLI and MCP client identified the same Codex registration. |
| Mac socket permissions | The Mac operator reported that reapplying mode `0600` left `ctime` unchanged on APFS. Changing to `0700` and back changed `ctime`. The original Claude registration remained available. |
| Linux sends to Mac | Claude started a turn automatically and replied. A subsequent waiting `ask` returned the word from the first exchange directly to the caller. |
| Mac sends to Linux | Codex answered through the inbox while busy. Claude reported that the answer arrived once as a separate automatic turn and identified the expected commit. |
| Codex becomes idle | The first reply and the Mac request each woke Codex. Both notice IDs matched the original messages. Codex checked the [delayed request](sessions.md#delayed-notifications) and avoided a second reply. |

The managed Mac required an organization login, so the isolated Claude fixture could not run there. The Mac results above used the signed-in client. These checks cover the SSH path and native adapters. The [full acceptance checklist](protocol.md#two-host-acceptance-test) also covers Herdr, disconnects and Tailscale.

## Claude session continuity

In a disposable Linux home, Claude Code 2.1.358 ran with a loopback model stub and no agent tools. A temporary `SessionStart` hook compared the event's `session_id` with `CLAUDE_CODE_SESSION_ID` and tried connecting to the inbox without sending data. The IDs matched and the socket accepted a connection at every observed start.

| Linux action | Conversation ID | Inbox socket path | `SessionStart` source |
| --- | --- | --- | --- |
| Restart with `--resume` or `--continue` | Preserved | New | `resume` |
| Restart with `--resume` and `--fork-session` | New | New | `fork` |
| Fresh process | New | New | `startup` |
| Interactive `/resume` from another conversation | Selected conversation's ID | Same | `resume` |
| `/clear` | New | Same | `clear` |
| `/reload-plugins` | Preserved | Same | No event |

A temporary `UserPromptSubmit` hook confirmed the ID and socket path on the first prompt after plugin reload.

On macOS, the operator observed the original conversation ID and a new socket path after each of at least three reloads. These observations happened after startup. Socket readiness at hook time and the other Linux cases remain unverified on macOS.

Claude Code also keeps one file per running session with its current conversation ID and inbox path. On Linux with 2.1.358 the file followed `/clear`, disappeared on exit and named the same conversation after `--resume`. Relay uses it to [restore a name after a restart](sessions.md#restarting-claude-code) and needs no hook. When repeating these checks, record only whether IDs and paths match, the event source and whether the connection succeeds. Keep identifiers and paths private.
