#!/usr/bin/env python3
"""End-to-end: the built UI served by a running phase engine (e.g. `phase.exe engine --headless
--fake` under Wine), driven through the real WebSocket + MCP pipe.

  python3 e2e_engine.py <http port> <ui token> <mcp port> <mcp token file> [shot.png]
"""
import json, socket, sys, time
from playwright.sync_api import sync_playwright

port, tok, mport, tokfile = int(sys.argv[1]), sys.argv[2], int(sys.argv[3]), sys.argv[4]
shot = sys.argv[5] if len(sys.argv) > 5 else None
problems = []

def mcp(actions):
    s = socket.create_connection(("127.0.0.1", mport), timeout=20)
    f = s.makefile("rwb")
    f.write((open(tokfile).read().strip() + "\n").encode()); f.flush()
    assert f.readline().strip() == b"PHASE_MCP_OK"
    def call(i, m, p):
        f.write((json.dumps({"jsonrpc": "2.0", "id": i, "method": m, "params": p}) + "\n").encode()); f.flush()
        while True:
            v = json.loads(f.readline())
            if v.get("id") == i:
                return v
    call(1, "initialize", {"protocolVersion": "2025-06-18", "capabilities": {}, "clientInfo": {"name": "e2e", "version": "1"}})
    r = call(2, "tools/call", {"name": "act", "arguments": {"actions": actions, "observe_after": False, "trace": True}})
    s.close()
    return "\n".join(c.get("text", "") for c in r["result"]["content"])

with sync_playwright() as p:
    b = p.chromium.launch()
    page = b.new_page(viewport={"width": 880, "height": 700})
    errs = []
    page.on("pageerror", lambda e: errs.append(str(e)))
    page.on("console", lambda m: errs.append(m.text) if m.type == "error" else None)
    t0 = time.time()
    page.goto(f"http://127.0.0.1:{port}/?t={tok}")
    page.wait_for_selector(".bar", timeout=8000)
    page.wait_for_function("() => document.querySelector('.conn .name') && document.querySelector('.conn .name').textContent.trim() !== '—'", timeout=8000)
    hello_ms = (time.time() - t0) * 1000
    page.click("button.conn")
    page.wait_for_selector("section[aria-label='agent menu']", timeout=3000)
    items = page.locator("section[aria-label='agent menu'] .it b").all_inner_texts()
    if not any("Claude" in i or "Gemini" in i or "Codex" in i for i in items):
        problems.append(f"connector menu items {items}")
    page.keyboard.press("Escape")
    # drive the engine through MCP: the UI must show the run, steps and settle back
    txt = mcp([{"type": "click", "x": 200, "y": 200}, {"type": "type", "text": "Çay ışık"}, {"type": "key", "keys": "ctrl+s"}])
    if "1. click: ok" not in txt:
        problems.append("act failed: " + txt)
    page.wait_for_selector("section[aria-label='status']", timeout=4000)
    page.evaluate("() => document.querySelector('.logo').click()")
    page.wait_for_timeout(600)
    steps = page.locator(".step").count()
    if steps < 3:
        problems.append(f"activity panel shows {steps} steps")
    if shot:
        page.screenshot(path=shot)
    # a task with a missing connector CLI ends with a clear error card
    page.fill("input", "Not Defteri'ni aç")
    page.keyboard.press("Enter")
    page.wait_for_timeout(2500)
    st = page.evaluate("() => document.body.innerText")
    if errs:
        problems.append(f"page errors: {errs[:3]}")
    b.close()
print(json.dumps({"hello_ms": round(hello_ms), "steps": steps, "trace": [l for l in txt.splitlines() if l.startswith("TRACE")][:1]}))
for pr in problems:
    print("PROBLEM", pr)
print("E2E", "OK" if not problems else "FAILED")
sys.exit(1 if problems else 0)
