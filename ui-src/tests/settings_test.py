#!/usr/bin/env python3
"""v0.6.6 settings window + bar checks against a scripted engine (ui/index.html?test=1).

* opening settings asks the engine for the current agent's models and usage
  (list_models / get_usage), the answers render (model list, meters, countdown)
* picking a model sends select_model; "Use" on another agent sends select_connector and keeps the
  window open; "Sign in" sends setup_connector and shows the inline status; MCP clients connect
* unknown events ("answer") are ignored; switching sections never changes the window shape
* the green status dot is gone; working → the mark steps forward and a light swells behind it; idle → no
  infinite animation runs anywhere in the bar
* a tap on the mic does NOT warm whisper while browser recognition is possible; holding does
Frames → tests/shots/, tests/shots/. Usage: python3 tests/settings_test.py
"""
import json, sys, shutil
from pathlib import Path
from playwright.sync_api import sync_playwright

sys.path.insert(0, str(Path(__file__).resolve().parent))
import ui_test as U  # noqa: E402

SHOTS = U.SHOTS
DOCS = U.DOCS


def sent(page, ty=None):
    s = page.evaluate("() => window.__phase.sent")
    return [m for m in s if ty is None or m.get("type") == ty]


def last_shape(page):
    sh = [m for m in page.evaluate("() => window.__ipc") if m.get("cmd") == "set_shape"]
    return sh[-1]["args"] if sh else None


def main():
    SHOTS.mkdir(exist_ok=True)
    srv = U.serve()
    url = f"http://127.0.0.1:{srv.server_address[1]}/index.html?test=1"
    problems, errors = [], []
    with sync_playwright() as p:
        b = p.chromium.launch(args=["--use-fake-ui-for-media-stream", "--use-fake-device-for-media-stream"])
        ctx = b.new_context(viewport={"width": 880, "height": 900}, device_scale_factor=1.25, locale="tr-TR")
        ctx.grant_permissions(["microphone"])
        page = ctx.new_page()
        page.add_init_script(U.INIT + "localStorage.setItem('phase.lang','tr'); localStorage.setItem('phase.connect.dismissed','1'); localStorage.setItem('phase.hf.hint','5');")
        page.on("pageerror", lambda e: errors.append(str(e)))
        page.on("console", lambda m: errors.append(f"console {m.type}: {m.text}") if m.type == "error" else None)
        page.goto(url)
        page.wait_for_function("() => window.__phase && window.__ipc.some(m => m.cmd === 'ready')")
        h = json.loads(json.dumps(U.HELLO)); h["lang"] = "tr"; h["settings"]["ui.lang"] = "tr"
        U.emit(page, h)
        page.wait_for_timeout(300)

        # ── bar: no status dot; idle = no infinite animations ──
        if page.query_selector(".bar .dot"):
            problems.append("the status dot is still in the bar")
        idle_anims = page.evaluate("""() => document.getAnimations().filter(a => a.effect && a.effect.getTiming().iterations === Infinity
              && a.effect.target && a.effect.target.closest && a.effect.target.closest('.bar')).map(a => a.animationName || a.id)""")
        if idle_anims:
            problems.append(f"infinite animations while idle: {idle_anims}")

        # ── working (v1.5): the slashes step, a light swells; nothing circles any more ──
        for ev in U.run_events(2):
            U.emit(page, ev)
        page.wait_for_timeout(500)
        work = page.evaluate("""() => ({
            names: document.getAnimations().map(a => a.animationName).filter(Boolean),
            slashes: document.querySelectorAll('.bar .flow .mv').length,
            old: document.querySelectorAll('.bar .orbit, .bar .spin, .bar .edge').length,
            still: +getComputedStyle(document.querySelector('.bar svg.logo')).opacity,
        })""")
        for want in ("s0", "s1", "s2", "s3", "lean", "swell"):
            if not any(n == want or n.endswith("-" + want) for n in work["names"]):
                problems.append(f"working: no '{want}' animation ({work['names']})")
        if work["slashes"] != 4 or work["old"] or work["still"] > 0.05:
            problems.append(f"working: {work}")
        # three slashes are always there: the ones that fade in and out add up
        ink = page.evaluate("""async () => {
            const out = [];
            for (let i = 0; i < 40; i++) {
                out.push([...document.querySelectorAll('.bar .flow .mv')].reduce((s, e) => s + +getComputedStyle(e).opacity, 0));
                await new Promise(r => setTimeout(r, 30));
            }
            return [Math.min(...out), Math.max(...out)];
        }""")
        if ink[0] < 1.15 or ink[1] > 2.6:
            problems.append(f"working: the mark falls apart while it steps {ink}")
        U.emit(page, {"type": "run_end", "status": "done", "ok": True, "summary": "ok", "steps": 2, "duration_ms": 800})
        page.wait_for_timeout(120)
        if not page.query_selector(".bar .burst") or not page.query_selector(".bar .flash"):
            problems.append("done: no finish flourish (burst / flash)")
        page.evaluate("() => window.__S.dismissResult()")
        page.wait_for_timeout(1100)
        left = page.evaluate("""() => document.getAnimations().filter(a => a.effect && a.effect.getTiming().iterations === Infinity
              && a.effect.target && a.effect.target.closest && a.effect.target.closest('.bar')).map(a => a.animationName)""")
        if left:
            problems.append(f"after the run, still animating: {left}")

        # ── settings: open → list_models + get_usage for the current agent ──
        before = len(sent(page))
        page.evaluate("() => window.__S.toggleMenu('settings')")
        page.wait_for_timeout(500)
        new = sent(page)[before:]
        if {"type": "list_models", "connector": "antigravity-cli"} not in new or {"type": "get_usage", "connector": "antigravity-cli"} not in new:
            problems.append(f"open settings: expected list_models + get_usage, sent {new}")
        page.screenshot(path=str(SHOTS / "v066-settings-loading.png"), clip={"x": 0, "y": 200, "width": 880, "height": 700})
        U.emit(page, U.MODELS)
        U.emit(page, U.USAGE)
        U.emit(page, {"type": "answer", "text": "x", "title": "y"})  # ignored
        page.wait_for_timeout(1300)
        txt = page.inner_text("section[aria-label=settings]")
        for want in ("Gemini Hydrogen (Low)", "73", "18", "hızlı", "sonra yenilenir"):
            if want not in txt:
                problems.append(f"agent card: '{want}' missing")
        shape0 = last_shape(page)

        # model list → select_model
        page.click("[data-agent=antigravity-cli] .mp-btn")
        page.wait_for_timeout(300)
        page.screenshot(path=str(SHOTS / "v066-settings-models.png"), clip={"x": 0, "y": 200, "width": 880, "height": 700})
        page.click("[data-agent=antigravity-cli] .mp-list button:has-text('Gemini Neon (High)')")
        if not any(m.get("model") == "gemini-4-neon-high" and m.get("connector") == "antigravity-cli" for m in sent(page, "select_model")):
            problems.append("select_model not sent")
        if page.evaluate("() => window.__S.connectors.find(c => c.id === 'antigravity-cli').model") != "gemini-4-neon-high":
            problems.append("model not selected optimistically")
        # default entry
        page.click("[data-agent=antigravity-cli] .mp-btn")
        page.wait_for_timeout(250)
        page.click("[data-agent=antigravity-cli] .mp-list button >> nth=0")
        if sent(page, "select_model")[-1].get("model") != "":
            problems.append("default model: select_model with '' not sent")

        # sign in → setup_connector + inline status
        page.click("[data-agent=antigravity-cli] .acts .btn:has-text('Giriş yap')")
        if {"type": "setup_connector", "connector": "antigravity-cli", "action": "login"} not in sent(page, "setup_connector"):
            problems.append("setup_connector login not sent")
        U.emit(page, {"type": "connector_setup", "connector": "antigravity-cli", "action": "login", "state": "started", "detail": ""})
        page.wait_for_timeout(250)
        if "Terminal açıldı" not in page.inner_text("[data-agent=antigravity-cli]"):
            problems.append("setup status not shown")

        # v1.0: "Bağlantıyı test et" → test_connector; the checks appear one by one
        page.click("[data-agent=antigravity-cli] .acts .btn:has-text('Bağlantıyı test et')")
        if {"type": "test_connector", "connector": "antigravity-cli"} not in sent(page, "test_connector"):
            problems.append("test_connector not sent")
        checks = [{"id": "exe", "ok": True, "detail": "C:\\Users\\me\\AppData\\Local\\agy\\bin\\agy.exe"},
                  {"id": "version", "ok": True, "detail": "agy 1.6.2"},
                  {"id": "signin", "ok": True, "detail": "giriş yapılmış · 23 model"}]
        U.emit(page, {"type": "connector_test", "connector": "antigravity-cli", "checks": checks, "done": False})
        page.wait_for_timeout(200)
        checks += [{"id": "mcp", "ok": True, "detail": "7 araç · 412 ms"}, {"id": "warm", "ok": True, "detail": "hazır ve ısınmış"}]
        U.emit(page, {"type": "connector_test", "connector": "antigravity-cli", "checks": checks, "done": True})
        page.wait_for_timeout(450)
        txt = page.inner_text("[data-agent=antigravity-cli] .tests")
        for want in ("Kurulu", "Giriş yapılmış", "phase MCP sunucusu", "7 araç", "Her şey yolunda"):
            if want not in txt:
                problems.append(f"connection test: '{want}' missing in {txt!r}")
        page.screenshot(path=str(SHOTS / "v100-connection-test.png"), clip={"x": 0, "y": 200, "width": 880, "height": 700})

        # another agent: open its card → loads it; "Kullan" → select_connector, window stays open
        page.click("[data-agent=claude-code] .head")
        page.wait_for_timeout(350)
        if {"type": "list_models", "connector": "claude-code"} not in sent(page):
            problems.append("opening the Claude card did not load its models")
        U.emit(page, {"type": "usage", "connector": "claude-code", "items": [], "note": "Claude Code kotasını yalnızca kendi /usage ekranında gösteriyor.", "error": None, "updated_at": 0})
        page.wait_for_timeout(300)
        page.click("[data-agent=claude-code] .btn.pri")
        page.wait_for_timeout(300)
        if {"type": "select_connector", "id": "claude-code"} not in sent(page, "select_connector"):
            problems.append("Kullan did not send select_connector")
        if page.evaluate("() => window.__S.menu") != "settings":
            problems.append("settings closed after choosing an agent")
        page.screenshot(path=str(SHOTS / "v066-settings-claude.png"), clip={"x": 0, "y": 200, "width": 880, "height": 700})

        # MCP clients
        page.click("section.clients .cl:has-text('Cursor') .btn")
        if {"type": "connect_client", "client": "cursor"} not in sent(page, "connect_client"):
            problems.append("connect_client cursor not sent")

        # sections: no shape change while switching
        for tab in ("general", "voice", "look", "agent"):
            page.click(f"nav button:has-text('{ {'general': 'Genel', 'voice': 'Ses', 'look': 'Görünüm', 'agent': 'Ajan'}[tab] }')")
            page.wait_for_timeout(420)
            if last_shape(page) != shape0:
                problems.append(f"section {tab}: the window shape changed")
            if tab == "general":
                page.screenshot(path=str(SHOTS / "v066-settings-general.png"), clip={"x": 0, "y": 200, "width": 880, "height": 700})
                page.click(".row:has-text('Anında komutlar') .tg")
                v = [m for m in sent(page, "settings") if "agent.quick" in m.get("values", {})]
                if not v or v[-1]["values"]["agent.quick"] is not False:
                    problems.append("agent.quick switch did not send false")
            if tab == "voice":
                page.click(".seg button:has-text('Çevrimdışı')")
                v = [m for m in sent(page, "settings") if "voice.engine" in m.get("values", {})]
                if not v or v[-1]["values"]["voice.engine"] != "whisper":
                    problems.append("voice.engine whisper not sent")
                page.click(".seg button:has-text('Otomatik') >> nth=0")
        # ── v1.2 live tab: the model's thinking steps, looks and actions while a task runs ──
        page.click("nav button:has-text('Canlı')")
        page.wait_for_timeout(420)
        if last_shape(page) != shape0:
            problems.append("section live: the window shape changed")
        U.emit(page, {"type": "run_start", "connector": "antigravity-cli", "task": "YouTube'da kedi videosu aç"})
        page.wait_for_timeout(250)
        page.evaluate("() => window.__S.openSettings('live')")  # a run start closes menus
        page.wait_for_timeout(450)
        U.emit(page, {"type": "live", "k": "session", "hot": True, "n": 2, "id": 7})
        U.emit(page, {"type": "live", "k": "think", "ms": 1900, "thinking_tokens": 120, "text": ""})
        U.emit(page, {"type": "live", "k": "tool", "name": "read_file", "detail": "screen"})
        U.emit(page, {"type": "action", "kind": "click", "label": "Click “Ara”"})
        U.emit(page, {"type": "result", "result": {"status": "ok", "ms": 240}})
        page.wait_for_timeout(500)
        items = page.eval_on_selector_all(".lp .feed .it .lb", "els => els.map(e => e.textContent)")
        if len(items) < 4 or "Düşündü" not in items or "Ekrana baktı" not in items:
            problems.append(f"live feed: {items}")
        if "1.9 s" not in page.inner_text(".lp .feed"):
            problems.append("live feed: the thinking time is missing")
        page.screenshot(path=str(SHOTS / "v12-settings-live.png"), clip={"x": 0, "y": 200, "width": 880, "height": 700})
        page.click(".lp .row:has-text('canlı paneli aç') .tg")
        v = [m for m in sent(page, "settings") if "ui.live" in m.get("values", {})]
        if not v or v[-1]["values"]["ui.live"] is not True:
            problems.append("ui.live switch did not send true")
        page.keyboard.press("Escape")
        page.wait_for_timeout(400)

        # ── v1.3 clean-up tab: sizes, the period, "clean now" only after a second click ──
        page.evaluate("() => window.__S.openSettings('storage')")
        page.wait_for_timeout(450)
        if not sent(page, "storage"):
            problems.append("the clean-up tab did not ask for the sizes")
        U.emit(page, {"type": "storage", "conversations": 65, "bytes": 59_400_000, "keep_days": "3"})
        page.wait_for_timeout(250)
        body = page.inner_text(".sp")
        if "59 MB" not in body or "65" not in body:
            problems.append(f"clean-up sizes: {body!r}")
        if page.get_attribute(".sp .seg button.on", "aria-checked") != "true" or page.inner_text(".sp .seg button.on") != "3 gün":
            problems.append("clean-up: 3 days is not the default")
        page.screenshot(path=str(SHOTS / "v13-settings-storage.png"), clip={"x": 0, "y": 200, "width": 880, "height": 700})
        page.click(".sp .seg button:has-text('7 gün')")
        v = [m for m in sent(page, "settings") if "data.keep_days" in m.get("values", {})]
        if not v or v[-1]["values"]["data.keep_days"] != "7":
            problems.append("data.keep_days was not sent")
        page.click(".sp .b:has-text('Şimdi temizle')")
        page.wait_for_timeout(150)
        if sent(page, "storage_clean"):
            problems.append("clean-up ran without asking")
        page.click(".sp .b:has-text('Vazgeç')")
        page.click(".sp .b:has-text('Şimdi temizle')")
        page.click(".sp .b.del")
        page.wait_for_timeout(150)
        if len(sent(page, "storage_clean")) != 1:
            problems.append("clean-up: 'Sil' did not send storage_clean once")
        U.emit(page, {"type": "storage", "conversations": 1, "bytes": 600_000, "removed": {"conversations": 64, "bytes": 58_800_000}})
        page.wait_for_timeout(250)
        if "64 konuşma silindi, 59 MB" not in page.inner_text(".sp"):
            problems.append(f"clean-up result: {page.inner_text('.sp')!r}")
        page.keyboard.press("Escape")
        page.wait_for_timeout(400)

        # ── v1.2 ask: the agent's question with answer chips; a chip answers ──
        U.emit(page, {"type": "ask", "question": "Hangi filmi, nereden açayım?", "options": ["Netflix", "YouTube", "Sen seç"]})
        page.wait_for_timeout(700)
        chips = page.eval_on_selector_all(".chips .chip", "els => els.map(e => e.textContent)")
        if chips != ["Netflix", "YouTube", "Sen seç"]:
            problems.append(f"ask chips: {chips}")
        page.screenshot(path=str(SHOTS / "v12-ask.png"), clip={"x": 0, "y": 300, "width": 880, "height": 600})
        page.click(".chips .chip:has-text('YouTube')")
        page.wait_for_timeout(300)
        if {"type": "answer", "text": "YouTube"} not in sent(page, "answer"):
            problems.append("a chip did not send the answer")
        if page.evaluate("() => !!window.__S.ask"):
            problems.append("the question stayed open after the answer")
        U.emit(page, {"type": "run_end", "status": "done", "summary": "Açtım", "steps": 2, "ms": 4000})
        page.wait_for_timeout(300)

        # ── whisper is not warmed by a tap while browser recognition is possible ──
        U.emit(page, {"type": "voice_state", "state": "installed"})
        before = len(sent(page))
        page.evaluate("async () => { const p = window.__S.micDown('button'); await new Promise(r => setTimeout(r, 120)); await window.__S.micUp('button'); await p; }")
        page.wait_for_timeout(700)
        tap = [m["type"] for m in sent(page)[before:]]
        if "voice_warm" in tap:
            problems.append(f"tap warmed whisper: {tap}")
        if "stt_start" not in tap:
            problems.append(f"tap did not start browser recognition: {tap}")
        page.evaluate("() => window.__S.stopHandsFree()")
        page.wait_for_timeout(900)
        before = len(sent(page))
        page.evaluate("async () => { await window.__S.micDown('button'); }")
        page.wait_for_timeout(700)
        hold = [m["type"] for m in sent(page)[before:]]
        if "voice_warm" not in hold:
            problems.append(f"push-to-talk hold (browser untried) did not warm whisper: {hold}")
        page.evaluate("() => window.__S.cancelMic()")
        ctx.close()
        b.close()
    srv.shutdown()
    for n in ("v066-settings-loading", "v066-settings-models", "v066-settings-claude", "v066-settings-general", "v12-settings-live", "v12-ask", "v13-settings-storage"):
        src = SHOTS / f"{n}.png"
        if src.exists():
            shutil.copy(src, DOCS / f"{n}.png")
    for e in errors[:10]:
        print("ERROR", e)
    for pr in problems:
        print("PROBLEM", pr)
    ok = not errors and not problems
    print("settings test", "OK" if ok else f"FAILED ({len(errors)} errors, {len(problems)} problems)")
    sys.exit(0 if ok else 1)


if __name__ == "__main__":
    main()
