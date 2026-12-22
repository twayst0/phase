#!/usr/bin/env python3
"""Fake Antigravity CLI in warm-session mode: stream-json on stdin, one turn per line."""
import json, os, sys, time, uuid
args = sys.argv[1:]
assert args[args.index("--input-format") + 1] == "stream-json", args
assert args[args.index("--output-format") + 1] == "stream-json", args
assert "-p" not in args, "prompts on -p are dropped in stream-json input mode"
settings = json.load(open(args[args.index("--settings") + 1]))
allow = settings["permissions"]["allow"]
assert "mcp(phase/*)" in allow and any(a.startswith("read_file(") for a in allow), allow
assert "read_file(*)" not in settings["permissions"]["deny"]
def out(o):
    print(json.dumps(o), flush=True)
# like the real one: every conversation leaves a database and a folder of screenshots
conv = str(uuid.uuid4())
base = os.path.join(os.environ["HOME"], ".gemini", "antigravity-cli")
old = time.time() - 3600
for f, size in ((f"conversations/{conv}.db", 5000), (f"brain/{conv}/.system_generated/steps/4/media_0.jpg", 700)):
    f = os.path.join(base, f)
    os.makedirs(os.path.dirname(f), exist_ok=True)
    open(f, "wb").write(b"x" * size)
    os.utime(f, (old, old))
out({"event": "init", "conversation_id": conv, "init": {"tools": ["read_file", "call_mcp_tool"], "model": "fake-hydrogen"}})
n = 0
for line in sys.stdin:
    msg = json.loads(line)
    assert msg["event"] == "user", msg
    text = msg["message"]["content"]
    n += 1
    if "Reply with the single word: ok" in text:
        assert "phase" in text  # the system prompt goes in the priming turn
        out({"event": "result", "result": {"status": "SUCCESS", "response": "ok", "num_turns": n}})
        continue
    def note(what):
        with open(os.path.join(os.environ["HOME"], "turns.txt"), "a") as t:
            t.write(what + "\n")
    if text.startswith("You stopped"):  # it fell silent in the middle of a game and was sent on
        note("sent on")
        out({"event": "result", "result": {"status": "SUCCESS", "response": "still here", "num_turns": n}})
        continue
    lines = text.split("\n")
    head = next(i for i, l in enumerate(lines) if "from the user" in l)
    first = lines[head + 1]
    if text.startswith("New task from the user"):
        how = "hot"  # the same conversation, the next task
    elif "You are operating" not in text:
        how = "primed"  # the task message alone (the prompt came before)
    else:
        how = "cold"
    if "and die" in first:
        cut = "cut off in the middle" in text
        note("goes on" if cut else "dies")
        if not cut:
            out({"event": "step_update", "step_update": {"step_index": 1, "step_type": "tool", "state": "ACTIVE", "tool_name": "call_mcp_tool"}})
            sys.exit(3)
    out({"event": "step_update", "step_update": {"step_index": 1, "step_type": "tool", "state": "ACTIVE", "tool_name": "call_mcp_tool"}})
    out({"event": "result", "result": {"status": "SUCCESS", "response": "Did: " + first + " [" + how + "]", "num_turns": n}})
