#!/usr/bin/env python3
"""Fake Antigravity CLI with a "model" behind it (v1.6): it thinks for a moment and calls phase's
`act` over MCP, like agy does through `phase.exe mcp`. What it saw goes to $HOME/agent.log."""
import json, os, socket, sys, time, uuid
args = sys.argv[1:]
assert args[args.index("--input-format") + 1] == "stream-json", args
THINK = float(os.environ.get("PHASE_FAKE_THINK", "0.4"))
def out(o):
    print(json.dumps(o), flush=True)
def log(*a):
    with open(os.path.join(os.environ["HOME"], "agent.log"), "a") as f:
        f.write(json.dumps([os.environ.get("PHASE_SESSION"), *a], ensure_ascii=False) + "\n")
sock = socket.create_connection(("127.0.0.1", int(os.environ["PHASE_FAKE_MCP"])))
io = sock.makefile("rw", encoding="utf-8", newline="\n")
io.write("session=" + os.environ.get("PHASE_SESSION", "") + "\n"); io.flush()
rpc = 0
def act(actions):
    global rpc
    rpc += 1
    io.write(json.dumps({"jsonrpc": "2.0", "id": rpc, "method": "tools/call", "params": {"name": "act", "arguments": {"actions": actions, "observe_after": False}}}) + "\n")
    io.flush()
    r = json.loads(io.readline())
    assert r["id"] == rpc, r
    return "\n".join(c.get("text", "") for c in r["result"]["content"])
out({"event": "init", "conversation_id": str(uuid.uuid4()), "init": {"tools": ["call_mcp_tool"], "model": "fake"}})
step = 0
def after(text, mark):
    lines = text.split("\n")
    return lines[next(i for i, l in enumerate(lines) if mark in l) + 1]
def seen(text):
    # what it is told about the work done ahead, and the window it is shown
    cut = lambda a, b: text.split(a, 1)[1].split(b, 1)[0] if a in text else ""
    return [cut("done so far: ", "]"), cut("Active window: ", "\n")]
for line in sys.stdin:
    text = json.loads(line)["message"]["content"]
    if "The user's tasks come next" in text:
        out({"event": "result", "result": {"status": "SUCCESS", "response": "ok"}})
        continue
    task, how, shown = after(text, "from the user"), "message", seen(text)
    while True:
        log("task", how, task, *shown)
        time.sleep(THINK)
        step += 1
        out({"event": "step_update", "step_update": {"step_index": step, "step_type": "tool", "state": "ACTIVE", "tool_name": "call_mcp_tool"}})
        r = act([{"type": "key", "keys": "ctrl+a"}, {"type": "done", "text": "Did: " + task}])
        log("result", r[:60])
        shown = seen(r)
        if "NEXT TASK" in r:
            task, how = after(r, "NEXT TASK"), "open"
        elif "The whole instruction is now:" in r:
            task, how = after(r, "The whole instruction is now:"), "grown"
        else:
            break
    time.sleep(0.15)
    out({"event": "result", "result": {"status": "SUCCESS", "response": "ok"}})
