#!/usr/bin/env python3
"""Fake Codex: rejects the optional setting once (old version) to exercise the retry."""
import json, sys
args = sys.argv[1:]
prompt = sys.stdin.read()
assert args[0] == "exec" and "--json" in args and args[-1] == "-"
assert "mcp_servers.phase_desktop.args=[\"mcp\"]" in args, args
if any("default_tools_approval_mode" in a for a in args):
    print("Error: unknown field `default_tools_approval_mode`", file=sys.stderr)
    sys.exit(2)
def out(o):
    print(json.dumps(o), flush=True)
out({"type": "thread.started", "thread_id": "t1"})
out({"type": "item.started", "item": {"type": "mcp_tool_call", "server": "phase_desktop", "tool": "observe", "arguments": {}}})
out({"type": "item.completed", "item": {"type": "agent_message", "text": "Codex finished: " + prompt.split("Task from the user:")[-1].strip()}})
out({"type": "turn.completed", "usage": {"input_tokens": 1}})
