#!/usr/bin/env python3
"""v1.7 spoken answers.

  1. words: what is said of an answer, phase's own voice taken out of what the microphone hears,
     "sesli cevabı kapat".
  2. the bar's page with a scripted recognizer: its own voice starts nothing, "sus" and talking
     over it stop it, no natural voice → the computer's, off = silent.
  3. end to end through the real phase server (headless engine): "saat kaç" typed in the bar →
     answer → /tts page with scripted voices → the bar knows that it speaks.
Usage: python3 tests/speak_test.py [<path to the phase binary>]
"""
import functools, http.server, os, socket, subprocess, sys, tempfile, threading, time
from pathlib import Path
from playwright.sync_api import sync_playwright

PHASE = sys.argv[1] if len(sys.argv) > 1 else os.path.join(os.environ.get("CARGO_TARGET_DIR") or os.path.join(os.path.dirname(__file__), "..", "..", "target"), "debug", "phase")
UI = (Path(__file__).resolve().parent.parent.parent / "ui").resolve()
SHOTS = Path(__file__).resolve().parent / "shots"
INIT = """
window.__ipc = []; window.ipc = { postMessage: m => { try { window.__ipc.push(JSON.parse(m)); } catch (e) {} } };
localStorage.setItem('phase.connect.dismissed', '1'); localStorage.setItem('phase.lang', 'tr');
navigator.mediaDevices.getUserMedia = async () => { const c = new AudioContext(); return c.createMediaStreamDestination().stream; };
"""
# voices: VOICES is replaced by a list of [name, lang]
VOICE = """
(() => {
  const list = VOICES.map(([name, lang]) => ({ name, lang, localService: !/Online/.test(name), voiceURI: name, default: false }));
  const spoken = window.__spoken = []; let q = [];
  const syn = { getVoices: () => list, onvoiceschanged: null, addEventListener() {}, removeEventListener() {},
    cancel() { q.forEach(clearTimeout); q = []; spoken.push('CANCEL'); },
    speak(u) { spoken.push([u.voice && u.voice.name, u.text]); q.push(setTimeout(() => u.onstart && u.onstart(), 30)); q.push(setTimeout(() => u.onend && u.onend(), 900)); } };
  Object.defineProperty(window, 'speechSynthesis', { value: syn, configurable: true });
  window.SpeechSynthesisUtterance = class { constructor(t) { this.text = t; } };
})();
"""
HELLO = {"type": "hello", "version": "1.7.0", "lang": "tr", "settings": {"ui.lang": "tr", "voice.auto_submit": True, "agent.connector": "antigravity-cli", "voice.speak": "natural"},
         "connectors": [{"id": "antigravity-cli", "label": "Antigravity", "kind": "mcp", "available": True, "detail": ""}], "connector": "antigravity-cli", "clients": [], "running": False}
SAID = "Saat on yedi otuz. Volkan sana yarın geleceğini yazmış, bir de fotoğraf göndermiş."


def main():
    bad = []
    SHOTS.mkdir(exist_ok=True)

    class H(http.server.SimpleHTTPRequestHandler):
        def log_message(self, *a):
            pass
    srv = http.server.ThreadingHTTPServer(("127.0.0.1", 0), functools.partial(H, directory=str(UI)))
    threading.Thread(target=srv.serve_forever, daemon=True).start()
    with sync_playwright() as p:
        b = p.chromium.launch(args=["--autoplay-policy=no-user-gesture-required"])
        page = b.new_page(viewport={"width": 880, "height": 760}, locale="tr-TR")
        errs = []
        page.on("pageerror", lambda e: errs.append(str(e)))
        page.add_init_script(INIT + VOICE.replace("VOICES", '[["Microsoft Zira - English (United States)", "en-US"], ["Microsoft Tolga - Turkish (Turkey)", "tr-TR"]]'))
        page.goto(f"http://127.0.0.1:{srv.server_address[1]}/index.html?test=1")
        page.wait_for_function("() => window.__phase && window.__words")
        ev = lambda e: page.evaluate("e => window.__phase.emit(e)", e)
        sent = lambda k=None: page.evaluate("k => window.__phase.sent.filter(m => !k || k.includes(m.type)).map(m => ({...m}))", k)
        clear = lambda: page.evaluate("() => { window.__phase.sent.length = 0; }")
        say = lambda st, t: ev({"type": "stt", "state": st, "text": t})

        # 1. words
        for text, want in [
            ("**Saat** 17:30.", "Saat 17:30."), ("Şurada: [bilet](https://x.com/a?b=1) 🎉", "Şurada: bilet"), ("- bir\n- iki", "bir. iki"), ("https://www.trendyol.com/abc/d?x=1 adresinde", "trendyol.com adresinde"),
        ]:
            got = page.evaluate("t => window.__words.speakable(t)", text)
            if got != want:
                bad.append(f"speakable({text!r}) = {got!r}")
        long = "Bu uzun bir cümledir ve devam eder. " * 40
        got = page.evaluate("t => window.__words.speakable(t)", long)
        if len(got) > 521 or not got.endswith("."):
            bad.append(f"a long answer: {len(got)} {got[-20:]!r}")
        for heard, want in [
            ("saat on yedi otuz", ""), ("volkan sana yarın geleceğini", ""), ("Saat 10 7 otuz Volkan sana yarın geleceğini yazmış", ""), ("saat on yedi otuz dur", "dur"),
            ("Discord'u aç", "Discord'u aç"), ("sus", "sus"), ("yarın gelecek yazmış bir de fotoğraf göndermiş ona tamam yaz", "ona tamam yaz"),
        ]:
            got = page.evaluate("([h, s]) => window.__words.withoutEcho(h, s)", [heard, SAID])
            if got != want:
                bad.append(f"withoutEcho({heard!r}) = {got!r}, want {want!r}")
        for t, want in [("sesli cevabı kapat", "off"), ("tamam cevapları sesli söyleme artık", "off"), ("sesli cevap ver", "on"), ("cevapları sesli oku", "on"), ("sesi kapat", None), ("bu cevabı sesli mesaj at", None), ("sesli komutu kapat", None)]:
            got = page.evaluate("t => window.__words.speakWish(window.__words.normSpeech(t))", t)
            if got != want:
                bad.append(f"speakWish({t!r}) = {got!r}")

        # 2. the bar
        ev(HELLO)
        page.wait_for_timeout(150)
        page.click(".mic")
        page.wait_for_timeout(500)
        ev({"type": "stt", "state": "listening"})
        clear()
        ev({"type": "answer", "text": SAID, "title": "Cevap"})
        s = sent(["tts_say"])
        if len(s) != 1 or not s[0]["text"].startswith("Saat on yedi otuz"):
            bad.append(f"not said: {s}")
            s = [{"id": 1}]
        ev({"type": "tts", "id": s[0]["id"], "state": "start", "voice": "Microsoft Emel Online (Natural) - Turkish (Türkiye)"})
        if not page.evaluate("() => window.__S.speaking"):
            bad.append("the bar does not know that it speaks")
        clear()
        ev({"type": "stt", "state": "speech"})
        say("partial", "saat on yedi"); page.wait_for_timeout(300); say("partial", "saat on yedi otuz volkan sana"); page.wait_for_timeout(700); say("final", "Saat on yedi otuz Volkan sana yarın"); page.wait_for_timeout(1500)
        st = page.evaluate("() => window.__phase.state()")
        if sent(["run", "early", "prepare", "tts_stop"]) or st["hearing"]:
            bad.append(f"it heard itself: {sent()} {st['hearing']}")
        # "sus": quiet, nothing else (the microphone stays open, no task)
        say("partial", "geleceğini yazmış sus"); page.wait_for_timeout(60)
        if page.evaluate("() => window.__S.speaking") or not sent(["tts_stop"]):
            bad.append("“sus” does not stop it")
        say("final", "sus"); page.wait_for_timeout(700)
        if sent(["run", "stt_stop"]) or not page.evaluate("() => window.__phase.state().handsFree"):
            bad.append(f"“sus” did more than that: {sent()}")
        # talking over it: it stops, the words count
        ev({"type": "answer", "text": SAID, "title": "Cevap"})
        i = sent(["tts_say"])[-1]["id"]
        ev({"type": "tts", "id": i, "state": "start"})
        clear()
        say("partial", "saat on yedi otuz Discord'u aç"); page.wait_for_timeout(80)
        if page.evaluate("() => window.__S.speaking"):
            bad.append("it goes on while the user speaks")
        say("final", "saat on yedi otuz Discord'u aç"); page.wait_for_timeout(900)
        if [r["task"] for r in sent(["run"])] != ["Discord'u aç"]:
            bad.append(f"spoken over it: {sent(['run'])}")
        ev({"type": "run_end", "status": "done", "ok": True, "summary": "x"})
        page.wait_for_timeout(100)
        # v1.8: "… aç, sonra kendini kapat": the work first, it closes when that is done
        clear()
        say("partial", "Spotify'da şarkıyı aç sonra kendini kapat"); page.wait_for_timeout(80)
        say("final", "Spotify'da şarkıyı aç sonra kendini kapat"); page.wait_for_timeout(1100)
        if [r["task"] for r in sent(["run"])] != ["Spotify'da şarkıyı aç"] or sent(["stop"]) or not page.evaluate("() => window.__phase.state().handsFree"):
            bad.append(f"work before closing: {sent()}")
        ev({"type": "run_start", "task": "Spotify'da şarkıyı aç", "connector": "antigravity-cli"})
        ev({"type": "run_end", "status": "done", "ok": True, "summary": "x"})
        page.wait_for_timeout(900)
        if page.evaluate("() => window.__phase.state().handsFree"):
            bad.append("it does not close after the work")
        page.click(".mic"); page.wait_for_timeout(500)
        ev({"type": "stt", "state": "listening"})
        # no natural voice: the computer's own, and only a Turkish one
        page.evaluate("() => { window.__spoken.length = 0; }")
        ev({"type": "answer", "text": "Toplam 1.740 lira. Bugün pazartesi.", "title": "Bugün"})
        ev({"type": "tts", "id": sent(["tts_say"])[-1]["id"], "state": "unavailable", "reason": "no_browser"})
        page.wait_for_timeout(200)
        sp = [x for x in page.evaluate("() => window.__spoken") if x != "CANCEL"]
        if sp != [["Microsoft Tolga - Turkish (Turkey)", x] for x in ("Toplam 1.740 lira.", "Bugün pazartesi.")] or not page.evaluate("() => window.__S.speaking"):
            bad.append(f"the computer's voice: {sp}")
        page.wait_for_timeout(1000)
        if page.evaluate("() => window.__S.speaking"):
            bad.append("it never ends")
        # the settings
        page.evaluate("() => window.__S.stopHandsFree()")
        page.wait_for_timeout(700)
        page.keyboard.press("Control+,"); page.wait_for_timeout(500)
        page.evaluate("() => window.__S.openSettings('voice')"); page.wait_for_timeout(600)
        page.screenshot(path=str(SHOTS / "speak-settings.png"))
        clear()
        page.click(".sp .seg button:nth-of-type(2)"); page.wait_for_timeout(100)
        page.click(".sp .tg"); page.wait_for_timeout(100)
        if [m["values"] for m in sent(["settings"])] != [{"voice.speak": "local"}, {"voice.speak": "off"}]:
            bad.append(f"settings: {sent(['settings'])}")
        clear()
        ev({"type": "answer", "text": "Bugün pazartesi.", "title": "Bugün"})
        page.wait_for_timeout(200)
        if sent(["tts_say"]):
            bad.append("off is not off")
        if errs:
            bad.append(f"page errors: {errs}")

        # 3. end to end
        if os.path.exists(PHASE):
            s0 = socket.socket(); s0.bind(("127.0.0.1", 0)); port = s0.getsockname()[1]; s0.close()
            env = dict(os.environ, PHASE_HOME=tempfile.mkdtemp(), XDG_DATA_HOME=tempfile.mkdtemp(), PHASE_STT_BROWSER="/nonexistent", PHASE_TTS_BROWSER="/nonexistent")
            proc = subprocess.Popen([PHASE, "engine", "--headless", "--fake", "--port", str(port), "--token", "t" * 32], stdout=subprocess.DEVNULL, stderr=subprocess.DEVNULL, env=env)
            try:
                for _ in range(100):
                    try:
                        socket.create_connection(("127.0.0.1", port), timeout=.2).close(); break
                    except OSError:
                        time.sleep(.1)
                tts = b.new_page()
                tts.add_init_script(VOICE.replace("VOICES", '[["Microsoft Tolga - Turkish (Turkey)", "tr-TR"], ["Microsoft Ahmet Online (Natural) - Turkish (Türkiye)", "tr-TR"], ["Microsoft Emel Online (Natural) - Turkish (Türkiye)", "tr-TR"]]'))
                tts.goto(f"http://127.0.0.1:{port}/tts?t={'t' * 32}")
                bar = b.new_page(viewport={"width": 880, "height": 760}, locale="tr-TR")
                bar.add_init_script(INIT)
                bar.goto(f"http://127.0.0.1:{port}/?t={'t' * 32}")
                bar.wait_for_timeout(1200)
                # (a second connection of the bar sets the language, as Settings would)
                bar.evaluate("t => new Promise(r => { const w = new WebSocket(`ws://${location.host}/ws?t=${t}`); w.onopen = () => { w.send(JSON.stringify({ type: 'settings', values: { 'ui.lang': 'tr', 'voice.lang': 'tr' } })); setTimeout(() => { w.close(); r(); }, 400); }; })", "t" * 32)
                bar.fill(".field input", "145 çarpı 12 kaç eder"); bar.press(".field input", "Enter")
                bar.wait_for_timeout(2500)
                sp = [x for x in tts.evaluate("() => window.__spoken") if x != "CANCEL"]
                if sp != [["Microsoft Emel Online (Natural) - Turkish (Türkiye)", "1.740"]]:
                    bad.append(f"end to end: {sp}")
            finally:
                proc.terminate()
        b.close()
    srv.shutdown()
    print("speak: OK" if not bad else "speak: FAILED\n  " + "\n  ".join(bad))
    sys.exit(1 if bad else 0)


if __name__ == "__main__":
    main()
