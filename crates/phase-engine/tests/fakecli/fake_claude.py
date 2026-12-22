#!/usr/bin/env python3
"""Fake Claude Code: checks the command line, reads the task from stdin, emits stream-json."""
import json, os, sys, time
args = sys.argv[1:]
task = sys.stdin.read()
first = task.strip().split("\n")[0]  # the instruction (the rest: context, the screen)
cfg = json.load(open(args[args.index("--mcp-config") + 1]))
srv = cfg["mcpServers"]["phase"]
assert srv["args"] == ["mcp"], srv
assert "--strict-mcp-config" in args and "mcp__phase__*" in args
assert os.environ.get("ANTHROPIC_API_KEY") is None, "API key must be hidden"
def out(o):
    print(json.dumps(o), flush=True)
out({"type": "system", "subtype": "init", "model": "fake-opus", "mcp_servers": [{"name": "phase", "status": "connected"}]})
if "SLEEP" in first:
    import subprocess
    subprocess.Popen([sys.executable, "-c", "import time; time.sleep(60)"])  # grandchild: must die too
    time.sleep(60)
out({"type": "stream_event", "event": {"type": "content_block_delta", "delta": {"type": "text_delta", "text": "On "}}})
out({"type": "stream_event", "event": {"type": "content_block_delta", "delta": {"type": "text_delta", "text": "it"}}})
out({"type": "assistant", "message": {"content": [{"type": "text", "text": "On it"},
     {"type": "tool_use", "name": "mcp__phase__act", "input": {"actions": [{"type": "click"}, {"type": "type"}]}}]}})
if "LOGIN" in first:
    print("Error: Not logged in · Please run /login", file=sys.stderr, flush=True)
    out({"type": "result", "subtype": "error_during_execution", "is_error": True, "result": "Not logged in"})
    sys.exit(1)
out({"type": "result", "subtype": "success", "result": "Did: " + task.strip(), "total_cost_usd": 0.0123})
