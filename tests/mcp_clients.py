"""Optional real Codex and Claude Code tool calls, only disposable homes and loopback stubs."""
from http.server import BaseHTTPRequestHandler, ThreadingHTTPServer
import json
import os
from pathlib import Path
import shutil
import subprocess as sp
import sys
import tempfile
import threading
import time

binary = str(Path(sys.argv[1]).resolve())


class Stub(BaseHTTPRequestHandler):
    inputs = []

    def log_message(self, *args):
        pass

    def do_POST(self):
        data = json.loads(self.rfile.read(int(self.headers["Content-Length"])))
        if self.path.endswith("/responses"):
            frames = self.codex(data)
        elif self.path.startswith("/v1/messages"):
            frames = self.claude(data)
        else:
            return self.send_error(404)
        wire = "".join(f'event: {f["type"]}\ndata: {json.dumps(f)}\n\n' for f in frames).encode()
        self.send_response(200)
        self.send_header("Content-Type", "text/event-stream")
        self.send_header("Content-Length", str(len(wire)))
        self.end_headers()
        self.wfile.write(wire)

    def codex(self, data):
        items = data["input"]
        self.inputs.append(str(items))
        turn = sum(i.get("type") == "function_call_output" for i in items)
        if turn < 3 and "codex1" in str(items) and any(t.get("name") == "mcp__relay" for t in data["tools"]):
            item = dict(type="function_call", namespace="mcp__relay", call_id=f"call_{turn}",
                        name=("relay_register", "relay_whoami", "relay_history")[turn],
                        arguments=json.dumps({"name": "codex1"} if not turn else {}))
        else:
            item = dict(type="message", role="assistant", id="msg_fixture",
                        content=[dict(type="output_text", text="OK")])
        return [
            dict(type="response.created", response=dict(id=f"resp_{turn}", status="in_progress")),
            dict(type="response.output_item.done", output_index=0, item=item),
            dict(type="response.completed", response=dict(id=f"resp_{turn}", status="completed",
                 output=[item], usage=dict(input_tokens=1, output_tokens=1, total_tokens=2))),
        ]

    def claude(self, data):
        messages = data["messages"]
        self.inputs.append(str(messages))
        turn = sum(i.get("type") == "tool_result" for m in messages if isinstance(m.get("content"), list)
                   for i in m["content"])
        use = turn < 3 and "claude1" in str(messages)
        msg = dict(id=f"msg_{turn}", type="message", role="assistant", content=[], model=data["model"],
                   stop_reason=None, stop_sequence=None, usage=dict(input_tokens=2, output_tokens=1))
        if use:
            tool = ("relay_register", "relay_whoami", "relay_history")[turn]
            block = dict(type="tool_use", id=f"toolu_{turn}", name="mcp__relay__"+tool, input={})
            delta = dict(type="input_json_delta", partial_json=json.dumps({"name": "claude1"} if not turn else {}))
        else:
            block = dict(type="text", text="")
            delta = dict(type="text_delta", text="OK")
        return [
            dict(type="message_start", message=msg),
            dict(type="content_block_start", index=0, content_block=block),
            dict(type="content_block_delta", index=0, delta=delta),
            dict(type="content_block_stop", index=0),
            dict(type="message_delta", delta=dict(stop_reason="tool_use" if use else "end_turn", stop_sequence=None),
                 usage=dict(output_tokens=1)),
            dict(type="message_stop"),
        ]


def run(cmd, extra):
    result = sp.run(cmd, env=dict(env, **extra), cwd=work, input="", capture_output=True, timeout=35, text=True)
    assert result.returncode == 0, result.stderr[:400]
    return [json.loads(line) for line in result.stdout.splitlines()]


with tempfile.TemporaryDirectory(dir=Path.home()) as work, ThreadingHTTPServer(("127.0.0.1", 0), Stub) as server:
    threading.Thread(target=server.serve_forever, daemon=True).start()
    env = dict(HOME=work, USER=os.environ["USER"], SHELL="/bin/bash", PATH=os.environ["PATH"],
               LANG="C.UTF-8", HERDR_PANE_ID="wrong")
    url = f"http://127.0.0.1:{server.server_port}"
    # A clean HOME keeps this test independent of the installed MCP configuration.
    daemon = sp.Popen([binary, "start", "--host", "fixture"], env=env, cwd=work)
    try:
        for _ in range(100):
            if Path(work, ".agent-relay/api.sock").is_socket():
                break
            time.sleep(.05)
        skill = sp.check_output([binary, "skill"], text=True, env=env)
        for directory in (".agents", ".claude"):
            dest = Path(work, directory, "skills/relay/SKILL.md")
            dest.parent.mkdir(parents=True)
            dest.write_text(skill)
        if "claude" not in sys.argv[2:]:
            Path(work, "config.toml").write_text(f'''model_provider="fixture"
model="gpt-5.4"
check_for_update_on_startup=false
[model_providers.fixture]
name="Test"
base_url="{url}/v1"
wire_api="responses"
[features]
apps=false
plugins=false
[mcp_servers.relay]
command={json.dumps(binary)}
args=["mcp"]
tools.relay_register.approval_mode="approve"
tools.relay_whoami.approval_mode="approve"
tools.relay_history.approval_mode="approve"
[projects."{work}"]
trust_level="trusted"
''')
            events = run(["codex", "exec", "--json", "--sandbox", "read-only", "--skip-git-repo-check",
                          "$relay register codex1"], dict(CODEX_HOME=work))
            assert any("relay_inbox" in item and "relay_reply" in item and "relay_history" in item for item in Stub.inputs), "skill missing"
            print("Codex expanded $relay")
            thread, = [e["thread_id"] for e in events if e["type"] == "thread.started"]
            outputs = [e["item"]["result"]["content"][0]["text"] for e in events if e["type"] == "item.completed"
                       and e["item"]["type"] == "mcp_tool_call" and e["item"].get("result")]
            assert outputs == ["codex1@fixture"] * 2 + ["[]"], outputs
            assert sp.check_output([binary, "--native", "whoami"], env=dict(env, CODEX_THREAD_ID=thread),
                                   cwd=work, text=True).strip() == "codex1@fixture"
            print("Codex MCP registration and per-call thread identity matched the native CLI")
        if "codex" not in sys.argv[2:]:
            config = json.dumps(dict(mcpServers={"relay": {"command": binary, "args": ["mcp"]}}))
            def claude(prompt):
                Stub.inputs.clear()
                return run([shutil.which("claude"), "-p", "--verbose", "--output-format", "stream-json",
                          "--strict-mcp-config", "--mcp-config", config,
                          "--no-session-persistence", "--tools", "", "--allowedTools",
                          "mcp__relay__relay_register,mcp__relay__relay_whoami,mcp__relay__relay_history", "--", prompt],
                         dict(ANTHROPIC_API_KEY="test-only", ANTHROPIC_BASE_URL=url,
                              CLAUDE_CODE_DISABLE_NONESSENTIAL_TRAFFIC="1", DISABLE_AUTOUPDATER="1",
                              DISABLE_TELEMETRY="1"))
            events = claude("/mcp__relay__register claude1")
            commands = next(e["slash_commands"] for e in events if e.get("subtype") == "init")
            assert "relay" in commands and sum(c.startswith("mcp__relay__") for c in commands) == 11, commands
            outputs = [c["content"][0]["text"] for e in events if e["type"] == "user"
                       for c in e["message"]["content"] if c["type"] == "tool_result"]
            assert outputs == ["claude1@fixture"] * 2 + ["[]"], outputs
            print("Claude Code MCP registration and socket identity passed")
            claude('/mcp__relay__send bob "a multiword message"')
            assert any('"body":"a multiword message"' in item for item in Stub.inputs)
            claude('/mcp__relay__search "release checklist" reviewer@mac 2h')
            assert any(all(part in item for part in ('"query":"release checklist"', '"with":"reviewer@mac"',
                                                       '"since":"2h"')) for item in Stub.inputs)
            claude("/relay catchup")
            assert any("relay_inbox" in item and "relay_reply" in item and "relay_history" in item for item in Stub.inputs)
            print("Claude Code discovered eleven prompts, preserved the quoted body and expanded /relay")
    finally:
        daemon.terminate()
        daemon.wait(timeout=5)
        server.shutdown()
