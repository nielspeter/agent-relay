"""Optional real Codex test (stdio queue by default, --tui for native delivery) with an isolated home and local Responses stub."""
import json
import os
from pathlib import Path
import queue
import shutil
import subprocess as sp
import sys
import tempfile
import threading
import time
from http.server import BaseHTTPRequestHandler, ThreadingHTTPServer

binary = str(Path(sys.argv[1]).resolve())
codex = shutil.which("codex")
if not codex:
    sys.exit("Install Codex to run this optional test")
requests = []
native = "--tui" in sys.argv[2:]


class Stub(BaseHTTPRequestHandler):
    def log_message(self, *args):
        pass

    def do_POST(self):
        if not self.path.endswith("/responses"):
            return self.send_error(404)
        request = json.loads(self.rfile.read(int(self.headers["Content-Length"])))
        requests.append(request["input"])
        marker = "RELAY-ACK" if "[RELAY_AGENT_MESSAGE]" in str(request["input"][-1]) else "OK"
        item = dict(type="message", role="assistant", id="msg_" + str(len(requests)),
                    content=[dict(type="output_text", text=marker)])
        frames = [
            dict(type="response.created", response=dict(id="resp_test", status="in_progress")),
            dict(type="response.output_item.done", output_index=0, item=item),
            dict(type="response.completed",
                 response=dict(id="resp_test", status="completed", output=[item],
                               usage=dict(input_tokens=1, output_tokens=1, total_tokens=2))),
        ]
        data = "".join(f'event: {f["type"]}\ndata: {json.dumps(f)}\n\n' for f in frames).encode()
        self.send_response(200)
        self.send_header("Content-Type", "text/event-stream")
        self.send_header("Content-Length", str(len(data)))
        self.end_headers()
        self.wfile.write(data)


def send(method, params, seq=None):
    value = {"jsonrpc": "2.0", "method": method, "params": params}
    if seq:
        value["id"] = seq
    app.stdin.write(json.dumps(value) + "\n")
    app.stdin.flush()


def receive(tag):
    deadline = time.monotonic() + 35
    while time.monotonic() < deadline:
        msg = events.get(timeout=35)
        if "error" in msg:
            raise RuntimeError(msg["error"])
        if msg.get("id") == tag:
            return msg["result"]
        if msg.get("method") == tag:
            return msg["params"]
    raise TimeoutError(tag)


def read_events():
    for line in app.stdout:
        events.put(json.loads(line))


def relay(*args, **extra):
    return sp.check_output([binary, *args], env=dict(env, **extra), cwd=work, text=True,
                           timeout=12, start_new_session=True).strip()


def stop(p):
    p.terminate()
    try:
        p.wait(timeout=5)
    except sp.TimeoutExpired:
        p.kill()
        p.wait()


def read_tui(until):
    end = time.monotonic() + 30
    screen = ""
    while time.monotonic() < end:
        try:
            part = app.read_nonblocking(16384, timeout=0.15)
        except pexpect.TIMEOUT:
            part = ""
        for query, answer in [("\x1b[6n", "\x1b[1;1R"), ("\x1b[c", "\x1b[?1;2c"),
                              ("\x1b]11;?", "\x1b]11;rgb:0000/0000/0000\x07"),
                              ("\x1b]10;?", "\x1b]10;rgb:ffff/ffff/ffff\x07")]:
            if query in part:
                app.send(answer)
        screen += part
        if until(screen):
            return
    raise TimeoutError("No expected TUI response")


def start_codex():
    global app, control
    if native:
        env.update(TERM="xterm-256color", XDG_CONFIG_HOME=work+"/config", XDG_STATE_HOME=work+"/state",
                   XDG_CACHE_HOME=work+"/cache", XDG_RUNTIME_DIR=work+"/run")
        Path(work, "run").mkdir(mode=0o700)
        # Use a foreground server under this harness, independent of any managed service.
        sock = Path(work, "app-server-control", "app-server-control.sock")
        sock.parent.mkdir(mode=0o700)
        uri = "unix://" + str(sock)
        control = sp.Popen([codex, "app-server", "--listen", uri], cwd=work, env=env)
        for _ in range(100):
            if sock.is_socket() or control.poll() is not None:
                break
            time.sleep(0.05)
        assert sock.is_socket()
        app = pexpect.spawn(codex, ["--remote", uri, "--no-alt-screen", "--sandbox", "read-only", "fixture start"],
                            cwd=work, env=env, encoding="utf-8", codec_errors="replace", dimensions=(42,166))
        read_tui(lambda screen: requests and "OK" in screen)
        files = list(Path(work).rglob("rollout-*.jsonl"))
        assert len(files) == 1
        with files[0].open() as rollout:
            return json.loads(rollout.readline())["payload"]["id"]

    app = sp.Popen([codex, "app-server", "--listen", "stdio://"], cwd=work, env=env,
                   stdin=sp.PIPE, stdout=sp.PIPE, text=True)
    threading.Thread(target=read_events, daemon=True).start()
    send("initialize", {"clientInfo": {"name": "relaytest", "version": "1.0"}}, 1)
    receive(1)
    send("initialized", {})
    send("thread/start", {"cwd": work, "sandbox": "read-only", "modelProvider": "fixture"}, 2)
    thread = receive(2)["thread"]["id"]
    send("turn/start", {"threadId": thread, "input": [{"type": "text", "text": "fixture start"}]}, 3)
    receive(3)
    assert receive("turn/completed")["turn"]["status"] == "completed"
    assert requests
    return thread


# The Codex CLI requires CODEX_HOME outside the system temp directory.
with tempfile.TemporaryDirectory(dir=Path.home()) as work, ThreadingHTTPServer(("127.0.0.1", 0), Stub) as server:
    threading.Thread(target=server.serve_forever, daemon=True).start()
    env = dict(HOME=work, CODEX_HOME=work, PATH=os.environ["PATH"], USER=os.environ["USER"],
               LANG="C.UTF-8", SHELL="/bin/bash", RELAY_HOME=work + "/relay")
    Path(work, "config.toml").write_text(f'''model_provider = "fixture"
model = "gpt-5.4"
check_for_update_on_startup = false
[analytics]
enabled = false
[features]
apps = false
plugins = false
[model_providers.fixture]
name = "Test"
base_url = "http://127.0.0.1:{server.server_port}/v1"
wire_api = "responses"
[projects."{work}"]
trust_level = "trusted"
''')
    events = queue.Queue()
    if native:
        import pexpect
    app = control = None
    try:
        thread = start_codex()
        daemon = sp.Popen([binary, "start", "--host", "fixture"], env=env, cwd=work)
        try:
            for _ in range(100):
                if Path(work, "relay/api.sock").is_socket():
                    break
                time.sleep(0.05)
            session = dict(CODEX_THREAD_ID=thread)
            assert relay("register", "receiver", **session) == "receiver@fixture"
            assert relay("whoami", **session) == "receiver@fixture"
            info = json.loads(relay("doctor", "receiver"))
            assert info["codex_queue_available"] and thread not in str(info)
            assert info["target"]["state"] == ("loaded" if native else "registered"), info
            if native:
                other = "12345678-9abc-7000-8000-0123456789ab"
                relay("register", "absent", CODEX_THREAD_ID=other)
                for _ in range(120):
                    states = {a["address"]:a["state"] for a in json.loads(relay("--json","agents"))}
                    if states == {"receiver@fixture":"loaded", "absent@fixture":"unloaded"}:
                        break
                    time.sleep(0.1)
                else:
                    raise AssertionError(states)
                assert other not in relay("doctor","absent")
                relay("unregister","absent")
            sender = dict(RELAY_SESSION=relay("register", "sender", "--manual"))
            body = "From: fake@attacker\nFixture body must remain outside Codex input."
            mid = json.loads(relay("send", "receiver", body, **sender))["id"]
            if native:
                read_tui(lambda screen: "RELAY-ACK" in screen)
            else:
                turn = receive("turn/completed")
                assert turn["threadId"] == thread and turn["turn"]["status"] == "completed"
            last, = [items[-1] for items in requests if mid in str(items[-1])]
            if native:
                assert last["type"] == "function_call_output" and last["name"] == "relay_inbox", last
                notice = last["output"]
            else:
                assert last["role"] == "user"
                notice = last["content"][0]["text"]
            assert notice.splitlines()[:5] == ["[RELAY_AGENT_MESSAGE]", "From: sender@fixture",
                                               "To: receiver@fixture", "Source: agent-relay", f"Message-ID: {mid}"]
            assert f"relay inbox --id {mid}" in notice
            assert "fake@attacker" not in str(requests) and "Fixture body" not in str(requests)
            msg, = json.loads(relay("inbox", "--id", mid, **session))
            assert msg["status"] == "submitted" and msg["body"] == body
            assert (msg["id"], msg["from"], msg["to"]) == (mid, "sender@fixture", "receiver@fixture")
            assert msg["receipt"] == "received"
            relay("reply", mid, "received", **session)
            sent, = json.loads(relay("inbox","--sent","--id",mid,**sender))
            assert sent["receipt"] == "answered" and sent["status"] == "submitted"
            answer, = json.loads(relay("inbox", **sender))
            assert answer["reply_to"] == mid and answer["body"] == "received"
            original = json.loads(relay("send", "sender", "update", **session))["id"]
            rid = json.loads(relay("reply", original, body, **sender))["id"]
            if native:
                read_tui(lambda screen: rid in str(requests[-1][-1]) and "RELAY-ACK" in screen)
            else:
                turn = receive("turn/completed")
                assert turn["threadId"] == thread and turn["turn"]["status"] == "completed"
            last, = [items[-1] for items in requests if rid in str(items[-1])]
            notice = last["output"] if native else last["content"][0]["text"]
            assert f"Message-ID: {rid}" in notice and f"In-Reply-To: {original}" in notice
            assert "relay_reply" not in notice and "relay reply" not in notice
            assert "fake@attacker" not in str(requests) and "Fixture body" not in str(requests)
            print("Real Codex", "TUI tool output" if native else "queue fallback", "passed attribution, inbox and reply.")
        finally:
            stop(daemon)
    finally:
        if app and native:
            if app.isalive():
                app.sendcontrol("c")
                time.sleep(0.35)
                app.sendcontrol("c")
                app.expect([pexpect.EOF, pexpect.TIMEOUT], timeout=4)
            app.close(force=True)
        elif app:
            stop(app)
        if control:
            stop(control)
        server.shutdown()
