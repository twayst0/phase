#!/usr/bin/env python3
"""v1.6: what happens before the last word is confirmed — the recognizer's partial results, the
engine's plans (played by this test) and what is sent when."""
import sys, threading, http.server, functools
from pathlib import Path
from playwright.sync_api import sync_playwright

UI = (Path(__file__).resolve().parent.parent.parent / "ui").resolve()
INIT = """
window.__ipc = []; window.ipc = { postMessage: m => { try { window.__ipc.push(JSON.parse(m)); } catch (e) {} } };
localStorage.setItem('phase.connect.dismissed', '1'); localStorage.setItem('phase.lang', 'tr');
navigator.mediaDevices.getUserMedia = async () => { const c = new AudioContext(); const d = c.createMediaStreamDestination(); return d.stream; };
"""
HELLO = {"type": "hello", "version": "1.6.0", "lang": "tr", "settings": {"ui.lang": "tr", "voice.auto_submit": True, "agent.connector": "antigravity-cli"},
         "connectors": [{"id": "antigravity-cli", "label": "Antigravity", "kind": "mcp", "available": True, "detail": ""}], "connector": "antigravity-cli", "clients": [], "running": False}
# what the engine would answer
PLANS = {"discord'u aç": ("quick", 430), "pencereyi kapat": ("quick", 0), "aşağı kaydır": ("quick", 430)}


def main():
    class H(http.server.SimpleHTTPRequestHandler):
        def log_message(self, *a):
            pass
    srv = http.server.ThreadingHTTPServer(("127.0.0.1", 0), functools.partial(H, directory=str(UI)))
    threading.Thread(target=srv.serve_forever, daemon=True).start()
    bad = []
    with sync_playwright() as p:
        b = p.chromium.launch(args=["--autoplay-policy=no-user-gesture-required"])
        page = b.new_page(viewport={"width": 880, "height": 760}, locale="tr-TR")
        page.add_init_script(INIT)
        page.goto(f"http://127.0.0.1:{srv.server_address[1]}/index.html?test=1")
        page.wait_for_function("() => window.__phase && window.__words")
        ev = lambda e: page.evaluate("e => window.__phase.emit(e)", e)
        ev(HELLO)
        page.wait_for_timeout(200)
        page.click(".mic")
        page.wait_for_timeout(500)
        ev({"type": "stt", "state": "listening"})
        # the engine: answers every `early` a moment later
        page.evaluate("""plans => { const sent = window.__phase.sent; let k = sent.length; window.__log = [];
            setInterval(() => { for (; k < sent.length; k++) { const m = sent[k]; window.__log.push([m.type, m.task || m.note || '', !!m.start, Math.round(performance.now())]);
              if (m.type === 'early') { const p = plans[window.__words.normSpeech(m.task).replace("discord u", "discord'u")] || ['agent', 0];
                setTimeout(() => window.__phase.emit({ type: 'early_plan', task: m.task, kind: p[0], hold: p[1] }), 15); } } }, 5); }""", PLANS)
        partial = lambda t: ev({"type": "stt", "state": "partial", "text": t})
        final = lambda t: ev({"type": "stt", "state": "final", "text": t})
        log = lambda: page.evaluate("() => { const l = window.__log; window.__log = []; return l; }")
        kinds = lambda l: [(x[0], x[1]) for x in l if x[0] in ("run", "early_off")]
        done = lambda: (ev({"type": "run_end", "status": "done", "ok": True, "summary": "x"}), page.wait_for_timeout(120), log())
        now = lambda: page.evaluate("() => performance.now()")

        # 1. an instant command: done when it has stood still for 0.43 s, not again at the final
        partial("Discord'u"); page.wait_for_timeout(120)
        t0 = now(); partial("Discord'u aç"); page.wait_for_timeout(700)
        l = log()
        runs = [x for x in l if x[0] == "run"]
        if not l or l[0][0] != "prepare":
            bad.append(f"the screen is not read ahead: {l}")
        if len(runs) != 1 or not 400 <= runs[0][3] - t0 <= 560:
            bad.append(f"instant: {runs} (started at {t0:.0f})")
        final("Discord'u aç."); page.wait_for_timeout(600)
        if kinds(log()):
            bad.append("the final result ran it again")
        done()

        # 2. … and it goes on: only the rest is new
        partial("Discord'u aç"); page.wait_for_timeout(520)
        if [x[1] for x in log() if x[0] == "run"] != ["Discord'u aç"]:
            bad.append("instant (2)")
        done()
        partial("Discord'u aç ve Volkan'a selam yaz"); page.wait_for_timeout(300)
        final("Discord'u aç ve Volkan'a selam yaz"); page.wait_for_timeout(900)
        r = [x[1] for x in log() if x[0] == "run"]
        if len(r) != 1 or not r[0].endswith("ve Volkan'a selam yaz") or r[0].startswith("Discord"):
            bad.append(f"the rest of the sentence: {r}")
        done()

        # 3. closing something waits for the final word, then goes at once
        partial("pencereyi kapat"); page.wait_for_timeout(900)
        if kinds(log()):
            bad.append("closed a window on words that were not final")
        t0 = now(); final("Pencereyi kapat"); page.wait_for_timeout(400)
        runs = [x for x in log() if x[0] == "run"]
        if len(runs) != 1 or runs[0][3] - t0 > 220:
            bad.append(f"after the final word: {runs} {t0:.0f}")
        done()

        # 4. a task for the agent: it hears of it before the final result
        partial("bu sayfayı bana"); page.wait_for_timeout(500)
        if any(x[0] == "early" for x in log()):
            bad.append("half a sentence went to the agent")
        t0 = now(); partial("bu sayfayı bana özetleyip oku"); page.wait_for_timeout(600)
        l = log(); e = [x for x in l if x[0] == "early"]
        if [x[2] for x in e] != [False, True] or not 380 <= e[1][3] - t0 <= 520 or kinds(l):
            bad.append(f"head start: {l}")
        final("Bu sayfayı bana özetleyip oku"); page.wait_for_timeout(1000)
        l = kinds(log())
        if l != [("run", "Bu sayfayı bana özetleyip oku")]:
            bad.append(f"confirmed: {l}")
        done()

        # 5. it was no instruction: taken back
        partial("bu sayfayı bana özetleyip oku"); page.wait_for_timeout(520); log()
        final("tamam teşekkürler"); page.wait_for_timeout(700)
        if kinds(log()) != [("early_off", "")]:
            bad.append("the head start was not taken back")
        # 6. noise starts nothing
        for t in ("Tamam şimdi", "Tamam nedir", "evet şey"):
            partial(t); page.wait_for_timeout(500); final(t); page.wait_for_timeout(1500)
            l = [x for x in log() if x[0] in ("run", "early")]
            if l:
                bad.append(f"{t!r} started something: {l}")
        # 7. the arithmetic of what was done already
        for text, used, want in [("Discord'u aç", "discord u aç", ("", "")), ("Discord'u aç ve kapat", "discord u aç", ("ve kapat", "")), ("Discord'u", "discord u aç", ("", "aç")),
                                 ("Opera'yı aç", "operayı aç", ("", "")), ("YouTube'u aç", "discord u aç", ("YouTube'u aç", "")), ("aç", "", ("aç", ""))]:
            g = page.evaluate("([t, u]) => window.__words.unused(t, u)", [text, used])
            if (g["rest"], g["left"]) != want:
                bad.append(f"unused({text!r}, {used!r}) = {g}")
        b.close()
    srv.shutdown()
    print("early: OK" if not bad else "early: FAILED\n  " + "\n  ".join(bad))
    sys.exit(1 if bad else 0)


if __name__ == "__main__":
    main()
