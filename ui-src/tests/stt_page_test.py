#!/usr/bin/env python3
"""v0.6.4 browser speech recognition, end to end through the real phase server (headless engine):

  UI client (Python WebSocket) ──stt_start──▶ phase ──stt_ctl──▶ /stt page (Chromium, with a
  scripted webkitSpeechRecognition) ──stt_event──▶ phase ──stt──▶ UI client

Checks: the page says hello (supported), starts recognizing with the right language when asked,
partial/final results reach the UI with the browser name, stop stops it, the recognizer restarts
by itself after an `end`, and a page without SpeechRecognition makes phase report `unavailable`.
Usage: python3 tests/stt_page_test.py <path to the phase binary>
"""
import asyncio, json, os, socket, subprocess, sys, tempfile, time
from playwright.async_api import async_playwright
import websockets

PHASE = sys.argv[1] if len(sys.argv) > 1 else os.path.join(os.environ.get("CARGO_TARGET_DIR") or os.path.join(os.path.dirname(__file__), "..", "..", "target"), "debug", "phase")

FAKE_SR = r"""
(() => {
  window.__sr = { starts: [], stops: 0, inst: null };
  class FakeSR {
    constructor() { this.lang = ''; this.continuous = false; this.interimResults = false; window.__sr.inst = this; }
    start() { window.__sr.starts.push({ lang: this.lang, continuous: this.continuous, interim: this.interimResults });
              setTimeout(() => this.onstart && this.onstart(), 10); }
    stop() { window.__sr.stops++; setTimeout(() => this.onend && this.onend(), 10); }
    abort() { this.stop(); }
  }
  window.__say = (text, final) => {
    const r = window.__sr.inst; const res = [{ transcript: text, confidence: .9 }]; res.isFinal = !!final;
    r.onresult && r.onresult({ resultIndex: 0, results: [res] });
  };
  window.__end = () => { const r = window.__sr.inst; r.onend && r.onend(); };
  if (!location.search.includes('nosr=1')) { window.webkitSpeechRecognition = FakeSR; window.SpeechRecognition = FakeSR; }
  else { delete window.webkitSpeechRecognition; delete window.SpeechRecognition; }
})();
"""


def free_port():
    s = socket.socket(); s.bind(("127.0.0.1", 0)); p = s.getsockname()[1]; s.close(); return p


async def main():
    problems = []
    port, token = free_port(), "t" * 32
    env = dict(os.environ, PHASE_HOME=tempfile.mkdtemp(), XDG_DATA_HOME=tempfile.mkdtemp(), PHASE_STT_BROWSER="/nonexistent")
    proc = subprocess.Popen([PHASE, "engine", "--headless", "--fake", "--port", str(port), "--token", token],
                            stdout=subprocess.PIPE, stderr=subprocess.STDOUT, env=env)
    try:
        for _ in range(100):
            try:
                socket.create_connection(("127.0.0.1", port), timeout=0.2).close(); break
            except OSError:
                time.sleep(0.1)
        url = f"ws://127.0.0.1:{port}/ws?t={token}"
        async with websockets.connect(url) as ui:
            got = []
            async def reader():
                async for m in ui:
                    d = json.loads(m)
                    if d.get("type") == "stt":
                        got.append(d)
            rt = asyncio.create_task(reader())
            async def wait(pred, t=5.0):
                t0 = time.time()
                while time.time() - t0 < t:
                    for g in got:
                        if pred(g):
                            return g
                    await asyncio.sleep(0.05)
                return None

            # 1) no browser on this machine (PHASE_STT_BROWSER=/nonexistent, Linux) → unavailable
            await ui.send(json.dumps({"type": "stt_start", "lang": "tr"}))
            g = await wait(lambda d: d.get("state") == "unavailable")
            if not g or g.get("reason") != "no_browser":
                problems.append(f"no browser: {g}")

            async with async_playwright() as p:
                b = await p.chromium.launch()
                ctx = await b.new_context()
                await ctx.add_init_script(FAKE_SR)
                page = await ctx.new_page()
                page.on("console", lambda m: print("PAGE:", m.type, m.text))
                page.on("pageerror", lambda e: print("PAGEERR:", e))
                # 2) the page (as phase's browser would open it) connects and is told to listen
                await page.goto(f"http://127.0.0.1:{port}/stt?t={token}&lang=tr-TR")
                g = await wait(lambda d: d.get("state") == "ready")
                if not g:
                    problems.append(f"page never said hello: {got}")
                got.clear()
                await ui.send(json.dumps({"type": "stt_start", "lang": "tr"}))
                g = await wait(lambda d: d.get("state") == "listening")
                starts = await page.evaluate("() => window.__sr.starts")
                if not starts:
                    print("DEBUG got:", got, "title:", await page.title())
                if not g or not starts or starts[-1] != {"lang": "tr-TR", "continuous": True, "interim": True}:
                    problems.append(f"start: {g} {starts}")
                # 3) results stream to the UI
                await page.evaluate("() => window.__say('Discord', false)")
                await page.evaluate("() => window.__say(\"Discord'u aç\", true)")
                part = await wait(lambda d: d.get("state") == "partial")
                fin = await wait(lambda d: d.get("state") == "final")
                if not part or part.get("text") != "Discord":
                    problems.append(f"partial: {part}")
                if not fin or fin.get("text") != "Discord'u aç" or "type" in fin and fin["type"] != "stt":
                    problems.append(f"final: {fin}")
                # 4) the recognizer ends by itself (silence) → the page restarts it
                n0 = len(await page.evaluate("() => window.__sr.starts"))
                await page.evaluate("() => window.__end()")
                await asyncio.sleep(0.6)
                n1 = len(await page.evaluate("() => window.__sr.starts"))
                if n1 != n0 + 1:
                    problems.append(f"no restart after end: {n0} → {n1}")
                # 5) stop
                await ui.send(json.dumps({"type": "stt_stop"}))
                await asyncio.sleep(0.4)
                stops = await page.evaluate("() => window.__sr.stops")
                n2 = len(await page.evaluate("() => window.__sr.starts"))
                if stops < 1 or n2 != n1:
                    problems.append(f"stop: stops={stops} starts {n1}→{n2}")
                # 6a) a recognizer that dies right after each start → error start_failed (UI → whisper)
                got.clear()
                await page.evaluate("""() => { window.__sr.inst.start = function () { window.__sr.starts.push({}); setTimeout(() => this.onend && this.onend(), 5); }; }""")
                await page.evaluate("""() => { const C = window.SpeechRecognition; C.prototype.start = function () { window.__sr.starts.push({}); setTimeout(() => this.onend && this.onend(), 5); }; }""")
                await ui.send(json.dumps({"type": "stt_start", "lang": "tr"}))
                g = await wait(lambda d: d.get("state") == "error" and d.get("error") == "start_failed", 8)
                if not g:
                    problems.append(f"endless restart loop not detected: {got[-3:]}")
                await ui.send(json.dumps({"type": "stt_stop"}))
                # 6) a browser without speech recognition → unavailable
                got.clear()
                await page.goto(f"http://127.0.0.1:{port}/stt?t={token}&lang=tr-TR&nosr=1")
                g = await wait(lambda d: d.get("state") == "unavailable")
                if not g or g.get("reason") != "unsupported":
                    problems.append(f"unsupported: {g}")
                # 7) a wrong token cannot connect
                bad = await ctx.new_page()
                await bad.goto(f"http://127.0.0.1:{port}/stt?t=wrong")
                await asyncio.sleep(0.5)
                await b.close()
            rt.cancel()
    finally:
        proc.terminate()
        try:
            out = proc.communicate(timeout=5)[0].decode(errors="replace")
        except Exception:
            out = ""
    if problems:
        print("\n".join("PROBLEM " + x for x in problems))
        print(out[-2000:])
        print("stt page tests FAILED")
        sys.exit(1)
    print("stt page tests OK")


asyncio.run(main())
