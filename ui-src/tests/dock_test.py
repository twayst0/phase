#!/usr/bin/env python3
"""v1.4: the bar resting in a corner / in the upper half of the screen, tested against the built page.

  1. The logo in a corner: a card that opens is laid out where the screen is (the logo stays).
  2. The upper half: the bar is at the top of the window, the cards hang below it.
  3. Dragging: pressing the bar or pulling the logo starts the shell's drag; a tap does not.
Usage: python3 tests/dock_test.py
"""
import json, sys, threading, http.server, functools
from pathlib import Path
from playwright.sync_api import sync_playwright

HERE = Path(__file__).resolve().parent
UI = (HERE.parent.parent / "ui").resolve()
SHOTS = HERE / "shots"
INIT = """
window.__ipc = [];
window.ipc = { postMessage: m => { try { window.__ipc.push(JSON.parse(m)); } catch (e) {} } };
localStorage.setItem('phase.connect.dismissed', '1');
localStorage.setItem('phase.lang', 'tr');
"""
HELLO = {"type": "hello", "version": "1.4.0", "lang": "tr", "settings": {"ui.lang": "tr", "agent.connector": "antigravity-cli"},
         "connectors": [{"id": "antigravity-cli", "label": "Antigravity CLI", "kind": "mcp", "available": True, "detail": ""}],
         "connector": "antigravity-cli", "clients": [], "running": False}


def main():
    SHOTS.mkdir(exist_ok=True)
    bad = []

    def ok(c, what):
        print(("  ok   " if c else "  FAIL ") + what)
        if not c:
            bad.append(what)

    class H(http.server.SimpleHTTPRequestHandler):
        def log_message(self, *a):
            pass
    srv = http.server.ThreadingHTTPServer(("127.0.0.1", 0), functools.partial(H, directory=str(UI)))
    threading.Thread(target=srv.serve_forever, daemon=True).start()
    with sync_playwright() as p:
        b = p.chromium.launch()
        page = b.new_context(viewport={"width": 880, "height": 720}, locale="tr-TR").new_page()
        errors = []
        page.on("pageerror", lambda e: errors.append(str(e)))
        page.add_init_script(INIT)
        page.goto(f"http://127.0.0.1:{srv.server_address[1]}/index.html?test=1&stt=off")
        page.wait_for_function("() => window.__ipc.some(m => m.cmd === 'ready')")
        page.evaluate("h => window.__phase.emit(h)", HELLO)
        shape = lambda: page.evaluate("() => window.__ipc.filter(m => m.cmd === 'set_shape').pop().args")
        dock = lambda **d: page.evaluate("d => window.dispatchEvent(new CustomEvent('phase:dock', {detail: d}))", d)
        card = lambda: page.evaluate("() => window.__phase.emit({type:'confirm_request', id:'c1', label:'Mesajı gönder', reason:'Gönderme işlemi'})")
        inner = lambda r: (r["x"] + 18, r["y"] + 18, r["x"] + r["w"] - 18, r["y"] + r["h"] - 18)
        page.wait_for_timeout(400)

        # 1. folded, bottom right corner: 48 px of screen to the right of the logo's middle
        page.evaluate("() => { window.__S.handsFree = true; }")
        page.wait_for_timeout(900)
        s = shape()
        ok(len(s["rects"]) == 1 and s["rects"][0]["w"] == 112, "folded: the window is cut down to the logo")
        dock(flip=False, left=1872, right=48, height=900)
        card()
        page.wait_for_timeout(700)
        s = shape()
        big = max(s["rects"], key=lambda r: r["w"])
        l, _, r, _ = inner(big)
        orb = min(s["rects"], key=lambda r: r["w"])
        ok(orb["x"] == 384, "the logo did not move")
        ok(big["w"] > 300 and (r <= 440 + 48 - 10 or l == 10), f"the card is laid out on the screen side ({l}..{r}, screen ends at 488)")
        page.screenshot(path=str(SHOTS / "dock-corner.png"))
        page.evaluate("() => window.__phase.emit({type:'confirm_result', id:'c1'})")
        page.wait_for_timeout(500)

        # 2. the top left corner: cards below the logo, to its right
        dock(flip=True, left=48, right=1872, height=900)
        page.wait_for_timeout(200)
        s = shape()
        ok(s["flip"] is True and inner(s["rects"][0])[1] == 20, f"flipped: the logo is at the top of the window {s['rects']}")
        card()
        page.wait_for_timeout(700)
        s = shape()
        big = max(s["rects"], key=lambda r: r["w"])
        l, t, r, _ = inner(big)
        ok(t >= 100 and l >= 440 - 48 + 10 - 1 or r == 870, f"the card hangs below, on the screen ({l},{t})")
        page.screenshot(path=str(SHOTS / "dock-top.png"))
        page.evaluate("() => window.__phase.emit({type:'confirm_result', id:'c1'})")
        page.evaluate("() => { window.__S.handsFree = false; }")
        page.wait_for_timeout(1100)
        s = shape()
        ok(any(r["w"] == 876 for r in s["rects"]) and s["flip"], "unfolds at the top as well")
        page.evaluate("() => window.__S.toggleMenu('settings')")
        page.wait_for_timeout(700)
        page.screenshot(path=str(SHOTS / "dock-top-settings.png"))
        page.evaluate("() => window.__S.toggleMenu('settings')")
        page.wait_for_timeout(400)

        # 3. dragging
        n = lambda: page.evaluate("() => window.__ipc.filter(m => m.cmd === 'start_drag').length")
        page.mouse.click(46, 58)
        page.wait_for_timeout(200)
        ok(n() == 0 and page.evaluate("() => window.__S.panel"), "a tap on the logo opens the activity, no drag")
        page.mouse.click(46, 58)
        page.mouse.move(46, 58); page.mouse.down(); page.mouse.move(56, 60, steps=4)
        page.wait_for_timeout(60)
        ok(n() == 1 and page.evaluate("() => window.__S.held"), "pulling the logo starts the drag")
        page.mouse.up()
        page.wait_for_timeout(60)
        ok(not page.evaluate("() => window.__S.held") and not page.evaluate("() => window.__S.panel"), "released: no click, no longer held")
        page.mouse.move(16 + 860 // 2 + 420, 58); page.mouse.move(32, 30); page.mouse.down()
        page.wait_for_timeout(30)
        ok(n() == 2, "pressing the bar itself starts the drag")
        page.mouse.up()
        ok(not errors, f"no page errors {errors[:2]}")
        b.close()
    print("dock:", "OK" if not bad else f"{len(bad)} FAILED")
    sys.exit(1 if bad else 0)


main()
