#!/usr/bin/env python3
"""phase 1: the settings (logo, version, languages, skills, clock), questions without a window,
the words on the screen follow the page's own voice, and stopping in other languages.
Usage: python3 tests/phase1_test.py"""
import json, sys
from pathlib import Path
from playwright.sync_api import sync_playwright

sys.path.insert(0, str(Path(__file__).resolve().parent))
import ui_test as U  # noqa: E402

VOICE = r"""
(() => {
  const V = [{ name: 'Microsoft Tolga', lang: 'tr-TR', localService: true }, { name: 'Microsoft Hedda', lang: 'de-DE', localService: true }];
  window.__spoken = [];
  window.SpeechSynthesisUtterance = class { constructor(t) { this.text = t; } };
  const syn = { getVoices: () => V, cancel() {}, addEventListener() {}, speak(u) { window.__spoken.push(u); } };
  Object.defineProperty(window, 'speechSynthesis', { value: syn, configurable: true });
})();
"""


def main():
    U.SHOTS.mkdir(exist_ok=True)
    srv = U.serve()
    url = f"http://127.0.0.1:{srv.server_address[1]}/index.html?test=1"
    bad, errors = [], []
    ok = lambda c, m: None if c else bad.append(m)
    with sync_playwright() as p:
        b = p.chromium.launch(args=["--use-fake-ui-for-media-stream", "--use-fake-device-for-media-stream"])
        ctx = b.new_context(viewport={"width": 880, "height": 900}, device_scale_factor=1.25, locale="tr-TR")
        ctx.grant_permissions(["microphone"])
        page = ctx.new_page()
        page.add_init_script(U.INIT + VOICE + "localStorage.setItem('phase.lang','tr'); localStorage.setItem('phase.connect.dismissed','1'); localStorage.setItem('phase.hf.hint','5');")
        page.on("pageerror", lambda e: errors.append(str(e)))
        page.goto(url)
        page.wait_for_function("() => window.__phase && window.__ipc.some(m => m.cmd === 'ready')")
        h = json.loads(json.dumps(U.HELLO)); h["lang"] = "tr"; h["version"] = "1.0.0"
        h["settings"].update({"ui.lang": "tr", "voice.speak": "local", "agent.answers": True})
        U.emit(page, h)
        page.wait_for_timeout(200)
        sent = lambda ty: [m for m in page.evaluate("() => window.__phase.sent") if m.get("type") == ty]

        # ── settings ──
        page.evaluate("() => window.__S.openSettings('voice')")
        page.wait_for_timeout(700)
        ok(page.inner_text(".ver") == "phase 1", f"version shown: {page.inner_text('.ver')!r}")
        ok(page.query_selector("header .hic svg.logo") is not None, "no logo beside 'Ayarlar'")
        langs = page.evaluate("() => [...document.querySelectorAll('.pick select option')].map(o => o.textContent)")
        ok(len(langs) >= 45 and "Deutsch" in langs and "日本語" in langs and "Türkçe" in langs, f"languages: {len(langs)}")
        page.screenshot(path=str(U.SHOTS / "p1-voice.png"))
        page.select_option(".pick select", "de")
        page.wait_for_timeout(100)
        ok(any(m.get("values", {}).get("voice.lang") == "de" for m in sent("settings")), "picking a language is not sent")
        page.evaluate("() => window.__S.openSettings('commands')")
        page.wait_for_timeout(200)
        ok(len(sent("skills")) == 1, "the skills are not asked for")
        U.emit(page, {"type": "skills", "folder": "x", "skills": [
            {"name": "games", "title": "Playing games", "title_tr": "Oyun oynama", "own": False, "when": ["oyun"]},
            {"name": "fatura", "title": "Invoices", "title_tr": "Faturalar", "own": True, "when": ["fatura"]}]})
        page.wait_for_timeout(300)
        ok("Oyun oynama" in page.inner_text(".sk") and page.query_selector(".sk .own") is not None, "skills are not shown")
        page.screenshot(path=str(U.SHOTS / "p1-commands.png"))
        page.click(".sk .lnk")
        ok(len(sent("skills_open")) == 1, "the folder does not open")
        page.evaluate("() => window.__S.openSettings('look')")
        page.wait_for_timeout(400)
        page.screenshot(path=str(U.SHOTS / "p1-look.png"))
        page.evaluate("() => { window.__S.menu = null; }")

        # ── the voice tells where it is ──
        page.evaluate("() => window.__S.settings['voice.lang'] = 'tr'")
        say = "Saat 17:30.\nİkinci satır burada."
        U.emit(page, {"type": "answer", "text": "**Saat** 17:30.\nİkinci satır burada.", "say": say})
        page.wait_for_timeout(150)
        n = page.evaluate("() => window.__spoken.length")
        ok(n == 2, f"two sentences expected, got {n}")
        page.evaluate("() => { const [a, b] = window.__spoken; a.onstart(); a.onboundary({name:'word', charIndex: 5}); a.onend(); b.onstart(); b.onboundary({name:'word', charIndex: 7}); b.onend(); }")
        ev = [(m["state"], m.get("at")) for m in sent("say_event")]
        ok(ev == [("start", None), ("word", 5), ("word", say.index("satır")), ("end", None)], f"say_event: {ev}")

        # ── a question while the microphone is open: no window ──
        page.evaluate("() => { window.__S.handsFree = true; }")
        for e in U.run_events(2):
            U.emit(page, e)
        U.emit(page, {"type": "ask", "question": "Hangi filmi?", "say": "Hangi filmi?", "options": ["Dune", "Sen seç"]})
        page.wait_for_timeout(500)
        ok(not page.evaluate("() => [...document.querySelectorAll('.nc .q')].some(x => x.offsetParent && x.getBoundingClientRect().height > 4)"), "the question opened a window")
        page.evaluate("() => window.__S.onSpoken('Dune olsun')")
        ok(any(m.get("text") == "Dune olsun" for m in sent("answer")), "the spoken answer is not sent")
        U.emit(page, {"type": "ask_end"})

        # ── stop in German ──
        page.evaluate("() => { const s = window.__S; s.settings['voice.lang'] = 'de'; s.speak('Hallo'); }")
        before = len(sent("stop"))
        page.evaluate("() => window.__S.onSpoken('Stopp')")
        ok(len(sent("stop")) == before + 1, "'Stopp' does not stop")
        U.emit(page, {"type": "run_end", "status": "stopped", "ok": False, "summary": "", "steps": 1, "duration_ms": 5})
        page.wait_for_timeout(100)
        runs = len(sent("run"))
        page.evaluate("() => window.__S.onSpoken('Ich öffne den Browser und suche Katzen')")
        ok(len(sent("run")) == runs + 1, "a German sentence does not run")
        b.close()
    for e in errors:
        bad.append("page error: " + e)
    print("\n".join(["PROBLEM " + x for x in bad]) or "phase1_test: all right")
    sys.exit(1 if bad else 0)


if __name__ == "__main__":
    main()
