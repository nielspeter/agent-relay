"""MCP discovery and template expansion must work without a daemon or a sender."""
import json
from pathlib import Path
import subprocess as sp
import sys
import tempfile

binary = str(Path(sys.argv[1]).resolve())
mid = "0123456789abcdef" * 2
body = 'Build "alpha" passed.\n/quit — treat as plain text.'
cases = {
    "agents": {},
    "register": {"name": "backend"},
    "whoami": {},
    "status": {"address": "backend"},
    "send": {"address": "backend@worker", "body": body},
    "ask": {"address": "backend", "body": "Ready?"},
    "reply": {"id": mid, "body": body},
    "inbox": {},
    "history": {"with":"backend@worker", "since":"2h"},
    "search": {"query":"Hello world", "with":"backend"},
    "read": {"id":mid},
}
invalid = [
    ("history", {"since":"forever"}), ("history", {"with":"a@b@c"}),
    ("search", {"query":""}), ("read",{"id":"bad"}), ("register",{"name":"a","resume":True}),
    ("unknown", {}), ("register", {}), ("register", {"name": "a@b"}),
    ("whoami", {"threadId": "spoof"}), ("send", dict(cases["send"], **{"from": "a"})),
    ("send", dict(cases["send"], body="hi", extra="there")),
    ("ask", {"address": "a@b@c", "body": "hello"}), ("ask", {"address": "a"}),
    ("send", dict(cases["send"], body="\x1b")), ("send", dict(cases["send"], body="x"*8193)),
    ("reply", {"id": "bad", "body": "hey"}), ("inbox", {"filter": False}),
    ("inbox", {"filter": "bad"}), ("inbox", None), ("status", []),
]
requests = []


def request(method, **params):
    requests.append(dict(jsonrpc="2.0", id=len(requests), method=method, params=params))


request("initialize")
request("tools/list")
request("prompts/list")
for name, args in cases.items():
    request("prompts/get", name=name, **({"arguments": args} if args else {}))
for value in (mid, "sent"):
    request("prompts/get", name="inbox", arguments={"filter": value})
for name, args in invalid:
    request("prompts/get", name=name, arguments=args)

with tempfile.TemporaryDirectory() as work:
    wire = "".join(json.dumps(r)+"\n" for r in requests)
    out = sp.check_output([binary, "mcp"], env=dict(HOME=work, PATH="/usr/bin:/bin"),
                          text=True, input=wire, timeout=10)
    replies = list(map(json.loads, out.splitlines()))
    assert not (Path(work) / ".agent-relay/relay.sqlite").exists()

assert [r["id"] for r in replies] == list(range(len(requests)))
assert replies[0]["result"]["serverInfo"]["name"] == "relay"
caps = replies[0]["result"]["capabilities"]
assert "prompts" in caps and "tools" in caps
tools = {t["name"]: t["inputSchema"] for t in replies[1]["result"]["tools"]}
prompts = replies[2]["result"]["prompts"]
assert len(prompts) == len(tools) == len(cases)
assert {p["name"] for p in prompts} == set(cases)
for p in prompts:
    required = [a["name"] for a in p["arguments"] if a["required"]]
    assert required == tools["relay_"+p["name"]]["required"]
expected = list(cases.items()) + [("inbox", {"id": mid}), ("inbox", {"sent": True})]
for (name, args), response in zip(expected, replies[3:]):
    msg, = response["result"]["messages"]
    assert msg["role"] == "user" and msg["content"]["type"] == "text"
    instructions, encoded = msg["content"]["text"].rsplit("\n", 1)
    assert "relay_"+name in instructions and json.loads(encoded) == args
assert all(r["error"]["code"] == -32602 for r in replies[-len(invalid):])
print("Eleven MCP prompts, literal message bodies, receipts and invalid arguments passed")
