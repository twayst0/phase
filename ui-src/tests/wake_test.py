#!/usr/bin/env python3
"""v1.5: "Hey …", "kendini kapat", one breath = one task, the screenshot card.

The recognizer's events are fed in as phase's engine sends them; the shell is a stub.
"""
import json, sys, threading, http.server, functools
from pathlib import Path
from playwright.sync_api import sync_playwright

UI = (Path(__file__).resolve().parent.parent.parent / "ui").resolve()
bad = []


def check(ok, what):
    if not ok:
        bad.append(what)


def main():
    class H(http.server.SimpleHTTPRequestHandler):
        def log_message(self, *a):
            pass
    srv = http.server.ThreadingHTTPServer(("127.0.0.1", 0), functools.partial(H, directory=str(UI)))
    threading.Thread(target=srv.serve_forever, daemon=True).start()
    with sync_playwright() as p:
        b = p.chromium.launch(args=["--use-fake-ui-for-media-stream", "--use-fake-device-for-media-stream"])
        page = b.new_page(viewport={"width": 880, "height": 720})
        errors = []
        page.on("pageerror", lambda e: errors.append(str(e)))
        page.add_init_script("""
          localStorage.setItem('phase.connect.dismissed', '1'); localStorage.setItem('phase.lang', 'tr'); localStorage.setItem('phase.hf.hint', '3');
          window.__ipc = []; window.ipc = { postMessage: m => window.__ipc.push(JSON.parse(m)) };""")
        page.goto(f"http://127.0.0.1:{srv.server_address[1]}/index.html?test=1")
        page.wait_for_function("() => window.__S")
        page.wait_for_timeout(400)
        ev = lambda o: page.evaluate("o => window.__phase.emit(o)", o)
        stt = lambda state, text="", **k: ev({"type": "stt", "state": state, "text": text, **k})
        st = lambda: page.evaluate("() => window.__phase.state()")
        sent = lambda t: page.evaluate("t => window.__S.sent.filter(m => m.type === t)", t)
        clear = lambda: page.evaluate("() => { window.__S.sent.length = 0; window.__ipc.length = 0; }")
        ipc = lambda: page.evaluate("() => window.__ipc.map(m => m.cmd)")
        ev({"type": "hello", "version": "1.5.0", "settings": {"ui.lang": "tr", "voice.wake": False, "voice.wake_name": "phase", "voice.wake_heard": []}, "connectors": [], "state": "idle"})
        page.evaluate("() => { window.__S.conn = 'online'; }")
        page.wait_for_timeout(80)
        check(not st()["standby"] and not sent("stt_start"), "off: the microphone must stay closed")

        # ── on: the recognizer runs, but only the name does anything ──
        page.evaluate("() => window.__S.setSetting('voice.wake', true)")
        page.wait_for_timeout(80)
        check(st()["standby"] and len(sent("stt_start")) == 1, f"on: listening for the name {st()['standby']}")
        stt("listening")
        clear()
        for t in ["Discord'u aç", "dün akşam film izledik", "kendini kapat"]:
            stt("partial", t)
            stt("final", t)
        page.wait_for_timeout(1500)
        check(not sent("run") and not st()["handsFree"], f"without the name nothing may run: {sent('run')}")

        # ── hidden, called with a task in the same sentence ──
        page.evaluate("() => { window.__S.hidden = true; }")
        stt("speech")
        stt("partial", "hey feyz")
        page.wait_for_timeout(60)
        s = st()
        check(s["handsFree"] and s["sttMode"] == "browser" and not s["standby"], f"called: hands-free starts {s}")
        check("show" in ipc(), f"called while hidden: the bar comes up ({ipc()})")
        page.evaluate("() => dispatchEvent(new CustomEvent('phase:shown', { detail: { activated: false } }))")
        folded = page.evaluate("() => document.querySelector('.bar').classList.contains('fold')")
        check(folded, "it comes up as the orb at once")
        stt("partial", "hey feyz YouTube'u")
        stt("final", "Hey feyz YouTube'u aç")
        page.wait_for_timeout(600)
        runs = [r["task"] for r in sent("run")]
        check(runs == ["YouTube'u aç"], f"the words after the name are the task: {runs}")
        check(not sent("stt_stop"), "the recognizer goes on without a gap")
        ev({"type": "run_start", "task": runs[0] if runs else "", "connector": "phase", "kind": "quick"})
        ev({"type": "run_end", "status": "done", "ok": True, "summary": "YouTube açıldı.", "steps": 1, "duration_ms": 900})
        page.wait_for_timeout(100)

        # ── a long instruction in two breaths is one task ──
        clear()
        stt("speech"); stt("partial", "masaüstünden cmd'yi açıp")
        stt("final", "masaüstünden cmd'yi açıp klasöre tıkla")
        page.wait_for_timeout(450)
        check(not sent("run"), "a long sentence: wait for the rest of it")
        page.wait_for_timeout(500)
        check([r["task"] for r in sent("run")] == ["masaüstünden cmd'yi açıp klasöre tıkla"], f"first half {sent('run')}")
        ev({"type": "run_start", "task": "x", "connector": "antigravity-cli"})
        page.wait_for_timeout(300)
        stt("speech"); stt("final", "sonra da Bilgisayarım'a gir")
        page.wait_for_timeout(900)
        last = (sent("run") or [{}])[-1]
        check(last.get("task") == "masaüstünden cmd'yi açıp klasöre tıkla sonra da Bilgisayarım'a gir" and last.get("join") is True, f"the rest joins it: {last}")
        # … a correction does not
        stt("speech"); stt("final", "yok onu değil Discord'u aç")
        page.wait_for_timeout(900)
        last = (sent("run") or [{}])[-1]
        check(last.get("task") == "yok onu değil Discord'u aç" and "join" not in last, f"a correction replaces it: {last}")
        ev({"type": "run_start", "task": "x", "connector": "antigravity-cli"})

        # ── "kendini kapat" in a longer sentence: everything stops, only the name is listened for ──
        clear()
        stt("speech"); stt("final", "tamam kendini de kapatabilirsin görüşürüz")
        page.wait_for_timeout(1500)
        s = st()
        check(not sent("run") and len(sent("stop")) == 1, f"kendini kapat: no task, the running one stops {sent('run')}")
        check(not s["handsFree"] and s["standby"] and "hide" in ipc(), f"kendini kapat: asleep {s['handsFree']} {s['standby']} {ipc()}")
        # called again with nothing after it: it listens, the next sentence is the task
        ev({"type": "run_end", "status": "stopped", "ok": False, "summary": "", "steps": 0, "duration_ms": 1})
        clear()
        stt("final", "hey carpediem", alts=["hey face"])
        page.wait_for_timeout(400)
        check(st()["handsFree"] and not sent("run"), "another reading of the recognizer has the name")
        stt("speech"); stt("final", "saat kaç")
        page.wait_for_timeout(500)
        check([r["task"] for r in sent("run")] == ["saat kaç"], f"the next sentence: {sent('run')}")
        ev({"type": "run_start", "task": "saat kaç", "connector": "phase", "kind": "quick"})
        # the agent can do it, too — its own task is not cut off
        clear()
        ev({"type": "rest"})
        page.wait_for_timeout(700)
        check(not st()["handsFree"] and not sent("stop"), "rest: quiet, without a stop")
        ev({"type": "run_end", "status": "done", "ok": True, "summary": "", "steps": 0, "duration_ms": 1})

        # ── teaching the name, a new name ──
        page.evaluate("() => { dispatchEvent(new CustomEvent('phase:shown')); window.__S.openSettings('voice'); }")
        page.wait_for_timeout(500)
        clear()
        page.click(".wk .b")
        check(st()["teaching"] == "listen" and not st()["standby"], "teach: listening")
        stt("final", "Hey fes", alts=["hey fiz"])
        page.wait_for_timeout(120)
        check(page.evaluate("() => window.__S.settings['voice.wake_heard']") == ["fes", "fiz"], "teach: the spellings are kept")
        check(st()["standby"] and "“Hey fes”" in page.inner_text(".wk .note"), "teach: says what it heard and goes on listening")
        page.fill(".wk input", "Hey Bilgisayar")
        page.press(".wk input", "Enter")
        page.wait_for_timeout(80)
        got = page.evaluate("() => [window.__S.settings['voice.wake_name'], window.__S.settings['voice.wake_heard'].length]")
        check(got == ["Bilgisayar", 0], f"a new name: {got}")
        stt("final", "hey phase")
        check(not st()["handsFree"], "the old name does not wake it any more")
        # trouble with the recognizer: quiet, and it tries again
        stt("error", error="audio-capture")
        page.wait_for_timeout(60)
        check(not st()["standby"] and page.locator(".toast").count() == 0, "no microphone: no noise about it")
        # the offline recognizer cannot do it: said so, switched off
        page.evaluate("() => { window.__S.wakeTrouble = false; window.__S.setSetting('voice.engine', 'whisper'); }")
        page.wait_for_timeout(80)
        check(not st()["standby"] and page.is_disabled(".wk .tg"), "whisper: not offered")

        # ── the screenshot card ──
        page.evaluate("() => { window.__S.menu = null; }")
        clear()
        ev({"type": "shot", "id": 3, "name": "Ekran görüntüsü 1.png", "path": "C:/a.png", "w": 1920, "h": 1080, "copied": True, "of": "", "thumb": ""})
        page.wait_for_timeout(500)
        page.click(".sc .bt button:nth-child(2)")
        check(sent("shot_open") == [{"type": "shot_open", "id": 3, "what": "folder"}], f"shot card: {sent('shot_open')}")
        page.click(".sc .x")
        page.wait_for_timeout(400)
        check(page.locator(".sc").count() == 0, "the card closes")
        check(not errors, f"page errors {errors}")
        b.close()
    for x in bad:
        print("  FAIL", x)
    print("wake:", "OK" if not bad else f"{len(bad)} FAILED")
    sys.exit(1 if bad else 0)


main()
