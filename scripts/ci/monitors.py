"""phase on a desktop with two monitors, end to end over MCP: a window goes to the second one, the
view follows it, phase types and clicks there, and it comes back.

    python scripts/ci/monitors.py <phase> <pictures folder> <editor command> <its process>

It uses the real screen: for CI machines, not for a desk somebody works at."""
import base64
import json
import os
import re
import subprocess
import sys
import threading
import time

phase, out, editor, process = sys.argv[1], sys.argv[2], sys.argv[3], sys.argv[4]
os.makedirs(out, exist_ok=True)
if hasattr(sys.stdout, "reconfigure"):
    sys.stdout.reconfigure(encoding="utf-8", errors="replace")
env = dict(os.environ, PHASE_QA="1", PHASE_NO_ASK="1", PHASE_NO_AUTOSTART="1")
p = subprocess.Popen([phase, "mcp", "--standalone"], stdin=subprocess.PIPE, stdout=subprocess.PIPE, env=env)
watchdog = threading.Timer(240, p.kill)
watchdog.daemon = True
watchdog.start()
n, bad = 0, 0


def call(method, params):
    global n
    n += 1
    p.stdin.write((json.dumps({"jsonrpc": "2.0", "id": n, "method": method, "params": params}) + "\n").encode())
    p.stdin.flush()
    while True:
        line = p.stdout.readline()
        if not line:
            sys.exit("phase has ended")
        m = json.loads(line)
        if m.get("id") == n:
            return m.get("result") or m


def tool(name, picture=None, **args):
    r = call("tools/call", {"name": name, "arguments": args})
    text = "\n".join(c.get("text", "") for c in r.get("content", []))
    for c in r.get("content", []):
        if picture and c.get("type") == "image":
            with open(os.path.join(out, picture + ".jpg"), "wb") as f:
                f.write(base64.b64decode(c["data"]))
    return text


def act(*actions, picture=None):
    return tool("act", picture, actions=list(actions))


def check(ok, what, detail=""):
    global bad
    bad += not ok
    print(("✓ " if ok else "✗ ") + what + ("" if ok else "\n" + "\n".join("     " + l[:260] for l in str(detail).splitlines()[:45])), flush=True)
    return ok


def looking_at(text):
    m = re.search(r"(\d) \([^)]*\) = this view", text)
    return int(m.group(1)) if m else 0


call("initialize", {"protocolVersion": "2025-06-18", "capabilities": {}, "clientInfo": {"name": "monitors", "version": "1"}})
v = tool("observe", "1-start")
print(v.splitlines()[0], flush=True)
if not check(looking_at(v) >= 1 and "2 (" in v, "phase knows of two monitors", v):
    sys.exit(1)

subprocess.Popen(editor, shell=True)
wins = ""
for _ in range(60):
    time.sleep(0.5)
    wins = tool("windows")
    if process.lower() in wins.lower():
        break
check(process.lower() in wins.lower(), "the editor is open", wins)
time.sleep(1.5)

v = act({"type": "window", "op": "move", "window": process.split(".")[0], "monitor": 2}, picture="2-moved")
check("1. window: ok" in v, "a window goes to the second monitor", v)
v = tool("observe", "3-second")
check(looking_at(v) == 2, "the view has followed it", v)
field = re.search(r"\[(\d+)\] (?:edit|document)\b.*@\((\d+),(\d+)\) (\d+)x(\d+)", v)
if check(field is not None, "its text field is listed there", v):
    v = act({"type": "click", "id": int(field.group(1))}, {"type": "type", "text": "Second screen 4711"}, picture="4-typed")
    v = tool("observe", "5-typed")
    check("4711" in v, "typing into it by id", v)
    # by the place in the picture of that monitor
    x, y, w, h = (int(field.group(i)) for i in (2, 3, 4, 5))
    # into the middle of the words: what is typed then stands between them
    r = act({"type": "click", "x": x - w // 2 + 40, "y": y - h // 2 + 8}, {"type": "type", "text": "by its place 815"})
    v = tool("observe", "6-by-place")
    check(re.search(r"S\w*.*by its place 815.*4711", v) is not None, "a click at x,y of that view goes right there", r + "\n" + v)
    check("screen changed" in r, "phase noticed the change there", r)
    w = tool("find", query="815")
    check("815" in w, "finding it there", w)

v = tool("observe", "7-main", monitor=1)
check(looking_at(v) == 1 and "The active window is on monitor 2" in v, "looking at the main one while the window is on the other", v)
v = tool("observe", "8-second-again", monitor=2)
check(looking_at(v) == 2 and "815" in v, "… and back", v)
v = tool("observe", monitor=7)
check("there is no monitor 7" in v, "a monitor that is not there", v)

v = act({"type": "window", "op": "maximize", "window": process.split(".")[0]}, picture="9-maximised")
check(looking_at(v) == 2, "maximised, it stays on its monitor", v)
v = act({"type": "window", "op": "move", "window": process.split(".")[0], "monitor": 1}, picture="10-back")
v = tool("observe", "11-back")
check(looking_at(v) == 1 and "815" in v, "it comes back to the main one, and the view with it", v)

p.stdin.close()
try:
    p.wait(8)
except subprocess.TimeoutExpired:
    p.kill()
print("all well" if not bad else f"{bad} failed")
sys.exit(bad > 0)
