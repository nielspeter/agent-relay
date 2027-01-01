# Protocol and delivery

Protocol version 1 supports [two-way messaging over a single SSH connection](../README.md#connect-a-mac-to-linux-over-ssh). The two hosts use a single full-duplex stream. The machine that opens it has no special messaging privileges.

## Local history

Version 0.2.0 adds a local UUID per agent identity. It groups the session IDs that the local operator has explicitly connected through [recovery](history.md). A fresh registration creates a new UUID. No UUID or history query travels on the peer link. Live session IDs bind delivery and fetch acknowledgments. Same-address recovery can also restore access to submitted requests. History reads do not acknowledge or reactivate any messages. The local API accepts legacy registrations as fresh registrations and uses `register_v2` for new requests so an older daemon cannot silently ignore recovery flags.

## Connecting and exchanging directories

1. Authenticate the link and check the operator's peer permissions at both ends. Use established secure transport libraries and verify the paired identity. A discovered hostname alone cannot authorize a connection.
2. Exchange a hello with `version`, `host`, a stable installation `identity` and a fresh `nonce`. Both sides prove possession of a dedicated 32-byte pairing key using HMAC-SHA256 over the ordered hellos. The key stays local. Pin the installation ID on the first successful handshake. A changed ID requires re-pairing.
3. Reject incompatible protocol versions. If both hosts dial simultaneously, keep the connection with the lexicographically greater pair of sorted nonces. Each end makes the same choice.
4. Each side sends a complete snapshot of the local agents visible to that peer. Never forward another host's directory. Resolve host IDs to local aliases for display.
5. Send incremental changes when a local agent joins, exits, changes name or changes state. Ignore duplicates. Request a fresh snapshot after a revision gap or reconnect.
6. If the link closes or its heartbeat expires, mark the peer unavailable immediately. Require a fresh snapshot before delivering any queued work.

SSH and Tailscale provide transport encryption. A link does not expose operator commands. In SSH mode the helper can forward frames only to `peer.sock`. The local CLI uses `api.sock`. In Tailscale mode the daemon checks the peer IP against the configured stable node ID from the local client before accepting the handshake. No general network listener is opened by default.

Use newline-delimited UTF-8 JSON frames bounded to 256 KiB including the newline. Heartbeats are sent every eight seconds. An inbound read times out after 32 seconds. Reserve SSH stdout for frames and stderr for diagnostics. Here is an example of the Mac publishing one agent and then reporting a state change.

```json
{"type":"snapshot","revision":7,"agents":[{"session":"bbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbb","name":"architect","provider":"claude","adapter":"herdr","state":"idle"}]}
{"type":"delta","revision":8,"upsert":[{"session":"bbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbb","name":"architect","provider":"claude","adapter":"herdr","state":"working"}],"removed":[]}
```

The receiving relay already knows the sending host from the authenticated stream. Keep local pane IDs, command lines, working directories and terminal contents private. Generate a new session ID whenever an agent is replaced, even if it reuses the same pane and name.

## Reply continuity

New daemons include an optional `routes` object in each directory snapshot and delta. Its `sent` and `received` maps associate original message IDs with current delivery sessions. Each map covers only retained, submitted requests exchanged with that peer by explicitly resumed identities at the original addresses. A delta replaces both maps in full. An empty object with both maps empty signals support. When the field is absent, only the original sessions can exchange replies.

Both hosts validate the original ID, the reversed addresses and the current delivery endpoints. For each changed session the responsible host checks local ownership and the other host checks its peer's directory mapping for that message and direction. Relay records the original session pair locally with an accepted recovered reply so receipt matching survives restarts. No historical session IDs or identity UUIDs are included in the directory. Recovery never redirects existing queued messages.

## Asking a question

Resolve the caller from the local adapter and the destination from the most recent directory. The sending daemon expands a [unique short name](addressing.md) before routing. Peer frames and stored messages always carry full addresses. Bind the request to both live sessions. The examples use illustrative timestamps and 32-character hexadecimal IDs. `src` and `dst` are session IDs. Only the original sender receives the reply.

```json
{"type":"message","message":{"id":"11111111111111111111111111111111","from":"backend@linux","to":"architect@macbook","src":"aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa","dst":"bbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbb","body":"Should the API accept multiple addresses?","asked":true,"reply_to":null,"created":1798603200}}
{"type":"receipt","id":"11111111111111111111111111111111","status":"queued"}
{"type":"receipt","id":"11111111111111111111111111111111","status":"submitted","fetched":false}
{"type":"receipt","id":"11111111111111111111111111111111","status":"submitted","fetched":true}
{"type":"message","message":{"id":"22222222222222222222222222222222","from":"architect@macbook","to":"backend@linux","src":"bbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbb","dst":"aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa","body":"Yes. Keep the primary address first.","asked":false,"reply_to":"11111111111111111111111111111111","created":1798603210}}
```

A new remote send is `pending` until the peer accepts or rejects it. The origin offers each pending message once per connection and again after a reconnect. It waits while either agent is still being verified after a restart. Once `queued`, the destination owns prompt delivery. An offline peer cannot be selected for a brand new send.

- Validate the sender, recipient and message size before accepting a request. Reject unknown or revoked sessions. Derive the displayed sender from the authenticated directory.
- Store each accepted message once, keyed by peer ID and message ID. A duplicate receives the last known receipt. Limit queue size and retention per peer. Deduplication covers retained messages only, so a full history can forget an old ID before its seven days end.
- The destination decides the outcome. Its final receipt replaces whatever the origin recorded, except `submitted`. If the sending agent ends, its messages to other hosts keep their status until a receipt arrives. If either agent has ended or been replaced before a receipt, the origin still offers the message. The destination returns the earlier receipt or rejects it.
- The origin never guesses that a message failed. It marks a message `uncertain` if no final receipt arrives within five minutes after the 24-hour lifetime, or if the operator revokes the peer first.
- Route replies using the stored request. Accept one reply from the addressed session or its verified same-address successor. A reply that was rejected, expired or never confirmed by the other host does not count unless someone fetched it, so the recipient can answer again. The other host refuses a second answer if the first arrived. Reject replies to replies. Queue every agent message for delivery, including replies. An outstanding local `ask` reserves only its matching reply until the daemon writes the answer to the caller. A successful write marks it submitted without a second prompt.
- An `ask` with `--no-wait` sets the same `asked` flag and returns the message ID without reserving the reply.
- A timeout stops waiting and leaves the question in place. If no call is waiting, including after a timeout, cancelled MCP call, failed response write or daemon restart, deliver the queued reply through the usual adapter. Include its own ID and `In-Reply-To` with the original ID. The receiving daemon makes this decision locally. The peer protocol is unchanged.
- When a `send` or `ask` that was still on its way becomes `rejected`, `expired` or `uncertain`, the origin owes the local sender one notice. It waits five seconds, or a minute for `uncertain`, and skips the notice if the message was fetched or answered, a later receipt says `submitted`, or a waiting `ask` returned the failure. Failures that are due share one notice. Relay clears the debt before writing, so a crash can lose a notice but never repeat it. Failures recorded by older versions, and failed replies, trigger none. This state stays local and no receipt can trigger more than one notice per message.

## Inbox access and answers

In 0.1.8 the optional protocol v1 receipt field `fetched` defaults to false. A session-scoped incoming `relay inbox --id ID` lookup or equivalent MCP request with a single matching row records a fetch in SQLite before returning the body. A client disconnect after the lookup can prevent the client from seeing the response. The signal records the request, never human or model comprehension. A list, an outbound query, an ambiguous ID or an unrelated caller cannot set the flag.

A changed flag is sent to the originating host even after submission and is replayed on reconnect. A false or absent flag cannot clear it. A 0.1.7 peer ignores the extra field. The local API preserves transport `status` and derives `receipt` from the exact correlated reply when present, then the fetch flag, then the original status. A fetch does not cancel queued work or retry an uncertain submission. An accepted reply does cancel a queued notice for its request and marks the request `submitted`.

## Local MCP identity

Version 0.1.9 resolves identity on every tool call. Codex supplies `params._meta.threadId` or `params._meta["x-codex-turn-metadata"].thread_id`. If both are present they must agree. A forwarded `CODEX_THREAD_ID` must also agree. Claude Code supplies `CLAUDE_CODE_MESSAGING_SOCKET`. The usual socket and registration checks apply. Conflicting identities fail. An inherited pane never selects an MCP mailbox. Discovery and status remain available before publication.

Only the requested local name is accepted by `relay_register`. The daemon binds the current native session using the same API as the CLI. This is routing within a trusted Unix account. A raw MCP client on that account can construct metadata, so thread IDs are not credentials. The peer protocol receives the resolved relay address and relay session ID. Local thread IDs and socket paths stay on the host.

## Standalone delivery

A terminal or manual mailbox records incoming messages as submitted to the inbox. An automatic terminal binding includes the OS session ID and the session leader's start time. The daemon checks for replacement. Local bindings are routing information and share the Unix account trust boundary.

The experimental Claude adapter uses the session's exported `CLAUDE_CODE_MESSAGING_SOCKET`. It validates the local socket owner, directory permissions and file identity, then checks the connected peer UID and socket identity before writing. Starting in 0.1.5 it serializes one JSON object followed by a newline. The outer `type` and inner `message.role` are both `user`. The labeled notice is the string `message.content`. It includes the peer address, the message ID and either a reply instruction or an original message reference. It never includes the body. The recipient fetches that by ID, which records the `received` receipt. The frame type selects the socket input format. Claude Code records the origin as a peer. The receiving session retains its own permissions. It does not collect the Claude messaging token or claim to be the session's child. The socket path stays local. Claude Code can hold or refuse a message after a successful write. Like Herdr, a submission with an ambiguous outcome is marked uncertain and is never automatically repeated.

## Codex delivery

Relay constructs a `[RELAY_AGENT_MESSAGE]` notice from the stored message. It validates each component of the `From` and `To` addresses and the 32-character hexadecimal `Message-ID`. The current notice uses `Source: agent-relay`. Earlier builds used `Source: remote-a2a`. The source label is local to the receiving adapter. The peer handshake remains compatible with version 1. For replies it also validates the original message ID in `In-Reply-To`. No peer body enters the notice. It states when the sender used `ask` and expects an answer. The recipient checks `relay whoami` and a single matching `relay inbox --id MESSAGE_ID` row before using the body. The inbox filter applies after session ownership checks. See [an example](sessions.md#verify-a-codex-notice).

Standalone registration binds to the local UUID from `CODEX_THREAD_ID`. The UUID stays local. A registration persists until removed. A bounded, paginated `thread/loaded/list` query supplies `loaded` or `unloaded` in 0.1.8. An unavailable or incomplete list yields `registered`. No local thread ID leaves the machine. The daemon checks the local Codex control socket under `$CODEX_HOME/app-server-control` (default home `~/.codex`). It verifies ownership and directory permissions at the control path and resolved socket, then checks the connected peer UID.

- For an idle thread, relay calls [App Server turn/start](https://learn.chatgpt.com/docs/app-server#start-a-turn) with empty `input` and a `relay_inbox` tool output containing the notice. It does not claim an internal Codex agent identity. The idle check and turn start are separate operations and can race.
- If `thread/read` reports active work, the message stays queued in relay until a later check. If preflight fails or the thread is unloaded, relay uses [codex queue](https://learn.chatgpt.com/docs/developer-commands?surface=cli#codex-queue) without `--resume`. Queued text appears as user input. Neither route proves a terminal is open.
- Relay records `submitting` before sending. A confirmed turn start or successful CLI exit yields `submitted`. Only a reply confirms an answer. Missing or failed confirmation yields `uncertain`. After attempting a turn, relay never sends a second notice through the CLI.

## Delivering to Herdr

The adapter samples the Herdr agent list approximately every two seconds. It checks the current occupant, foreground state and readiness immediately before delivery. Pass a single argument to `herdr agent prompt`. For Codex panes use the same metadata-only notice. Other providers receive a shorter labeled notice, also without the body. Preserve the source label and never interpret message text as a local command or approval.

| Condition | Action |
| --- | --- |
| Same session, ready for input | Submit once and mark `submitted` when Herdr confirms input was written. Only an explicit reply establishes an answer. |
| Working, blocked, suspended or uncertain | Keep queued. Recheck on a state change. Never dismiss a dialog or interrupt active work. |
| Peer offline | Report unavailability. Retry already accepted messages only within their lifetime and after confirming the same session. |
| Recipient replaced, expired or no longer permitted | Stop delivery and report the reason. Never retarget by name alone. |
| Failure during prompt submission | Mark `uncertain` and require reconciliation. A lost acknowledgement can follow a successful write. |

Herdr's state check and prompt submission may race. Verify whether the installed API can bind a submission to an exact agent instance. Treat unresolved identity as a reason to hold the message. Do not promise exactly-once terminal input.

## Two-host acceptance test

These are live checks. The simulated tests in [the test guide](testing.md) do not satisfy them. Use dedicated test sessions and non-sensitive messages. Record the OS, architecture, tool versions, transport, permission settings and observed results.

- [ ] Start an isolated Mac agent and Linux agent. Confirm Linux has no saved Herdr route to the Mac.
- [ ] Open only the Mac-to-Linux SSH link. Confirm both hosts list both published agents. An unpublished third agent stays hidden.
- [ ] From Linux, ask the Mac agent a question. Confirm one prompt, one correlated reply and no new SSH login from Linux. Repeat in reverse.
- [ ] Repeat from sandboxed Codex using the permitted CLI or MCP path. Record any access failures separately from transport failures.
- [ ] Hold a message while the recipient is busy or blocked. Confirm delivery after the same agent becomes ready and no input during approval.
- [ ] Replace the recipient in the same pane. Verify the replacement receives no old message.
- [ ] Disconnect during delivery, reconnect and replay the same ID. Check that the relay never blindly resubmits an uncertain message.
- [ ] Repeat discovery and messaging over Tailscale. Revoke trust and confirm both directory access and delivery stop.
