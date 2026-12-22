#!/usr/bin/env python3
"""Playwright checks for the phase UI (ui/index.html).

Every state × DPR (1, 1.25, 1.5) × language (EN, TR):
  * no page errors / console errors
  * no clipped text (overflow without an ellipsis)
  * set_shape: one rect per visible surface, each rect covers its surface (+ shadow margin),
    window height = what the stack needs, cards never overlap the bar
  * browser behaviours off: context menu (except in fields), Ctrl+P/F/R, F5, F12, Ctrl+wheel
Also: reduced-motion run, timing of the unfold, screenshots → tests/shots/ (+ selected → docs/).
Usage: python3 tests/ui_test.py [--quick]
"""
import json, os, sys, threading, time, http.server, functools, shutil
from pathlib import Path
from playwright.sync_api import sync_playwright

HERE = Path(__file__).resolve().parent
UI = (HERE.parent.parent / "ui").resolve()
DOCS = (HERE / "shots").resolve()
SHOTS = HERE / "shots"
QUICK = "--quick" in sys.argv

INIT = """
window.__ipc = [];
window.ipc = { postMessage: m => { try { window.__ipc.push(JSON.parse(m)); } catch (e) {} } };
"""

HELLO = {
    "type": "hello", "version": "0.6.6", "lang": "en",
    "settings": {"ui.lang": "en", "ui.motion": "human", "ui.cursor": True, "ui.auto_compact": True,
                 "ui.hide_from_capture": "working", "safety.level": "balanced", "voice.lang": "", "voice.auto_submit": True,
                 "agent.connector": "antigravity-cli", "agent.quick": True, "agent.answers": True, "voice.engine": "auto", "ui.cursor_labels": False},
    "connectors": [
        {"id": "antigravity-cli", "label": "Antigravity", "kind": "mcp", "available": True, "detail": "C:/Users/me/AppData/Local/agy/bin/agy.exe", "model": "gemini-4-hydrogen-low"},
        {"id": "claude-code", "label": "Claude Code", "kind": "mcp", "available": True, "detail": "C:/Users/me/AppData/Roaming/npm/claude.cmd", "model": ""},
        {"id": "codex", "label": "Codex", "kind": "mcp", "available": False, "detail": "npm i -g @openai/codex", "model": ""},
        {"id": "gemini-cli", "label": "Gemini CLI", "kind": "mcp", "available": True, "detail": "C:/gemini.cmd", "model": ""},
    ],
    "connector": "antigravity-cli",
    "clients": [{"id": "antigravity", "label": "Antigravity", "configured": True}, {"id": "claude-desktop", "label": "Claude Desktop", "configured": False},
                {"id": "cursor", "label": "Cursor", "configured": False}],
    "hotkey": "ctrl+shift+space", "ptt_hotkey": "alt+shift+space", "running": False,
}

THUMB = None  # filled with a tiny generated JPEG data URL


def serve():
    class H(http.server.SimpleHTTPRequestHandler):
        def log_message(self, *a):
            pass
    h = functools.partial(H, directory=str(UI))
    class Q(http.server.ThreadingHTTPServer):
        daemon_threads = True
    srv = Q(("127.0.0.1", 0), h)
    threading.Thread(target=srv.serve_forever, daemon=True).start()
    return srv


def emit(page, ev):
    page.evaluate("ev => window.__phase.emit(ev)", ev)


def run_events(n_steps=5, lang="en"):
    labels = ["Open · notepad", "Click · Text Editor", "Type · “Merhaba dünya”", "Key · Ctrl+S", "Click · Kaydet", "Scroll ↓", "Drag · Dosya.txt"]
    evs = [{"type": "run_start", "task": "Not Defteri'ni aç ve yaz", "connector": "gemini-cli", "provider": "gemini-cli"}]
    for i in range(n_steps):
        lb = labels[i % len(labels)]
        kind = lb.split(" ")[0].lower()
        evs.append({"type": "action", "kind": {"open": "launch"}.get(kind, kind), "label": lb, "text": lb, "pt": [0.3 + 0.05 * i, 0.4]})
        if i < n_steps - 1:
            evs.append({"type": "result", "text": lb, "result": {"status": "ok", "ms": 180 + 37 * i}})
    return evs


STATES = {}

def state(name):
    def deco(f):
        STATES[name] = f
        return f
    return deco

@state("idle")
def s_idle(page):
    pass

@state("typing")
def s_typing(page):
    page.fill("input", "Instagram'ı aç ve son gönderiyi beğen")

@state("listening")
def s_listening(page):
    page.evaluate("() => { window.__S.mic = 'listening'; window.__S.level = 0.7; }")

@state("running")
def s_running(page):
    for ev in run_events(4):
        emit(page, ev)

@state("panel")
def s_panel(page):
    for ev in run_events(6):
        emit(page, ev)
    emit(page, {"type": "observation", "thumb": THUMB, "window": "Adsız - Not Defteri"})
    emit(page, {"type": "agent_text", "text": "Not Defteri açıldı, metni yazıyorum.", "delta": False})
    page.evaluate("() => window.__S.togglePanel()")

@state("confirm")
def s_confirm(page):
    for ev in run_events(2):
        emit(page, ev)
    emit(page, {"type": "confirm_request", "id": "c1", "label": "Click → “Delete account permanently”", "reason": "the 'Delete' button may do something irreversible"})

@state("ask")
def s_ask(page):
    for ev in run_events(2):
        emit(page, ev)
    emit(page, {"type": "ask", "question": "Which Instagram account should I use — personal or work?"})

@state("done")
def s_done(page):
    for ev in run_events(3):
        emit(page, ev)
    emit(page, {"type": "run_end", "status": "done", "ok": True, "summary": "Opened Notepad and typed the Turkish text.", "steps": 3, "duration_ms": 4210})

@state("error")
def s_error(page):
    for ev in run_events(2):
        emit(page, ev)
    emit(page, {"type": "run_end", "status": "error", "ok": False, "code": "login_required", "summary": "Please set an Auth method", "steps": 2})

@state("connector_menu")
def s_menu(page):
    page.click("button.conn")

@state("settings")
def s_settings(page):
    page.evaluate("() => window.__S.toggleMenu('settings')")

MODELS = {"type": "models", "connector": "antigravity-cli", "error": None, "selected": "gemini-4-hydrogen-low", "recommended": "gemini-4-hydrogen-low",
          "models": [{"id": "gemini-4-hydrogen-low", "label": "Gemini Hydrogen (Low)"}, {"id": "gemini-4-hydrogen-medium", "label": "Gemini Hydrogen (Medium)"},
                     {"id": "gemini-4-neon-high", "label": "Gemini Neon (High)"}, {"id": "gemini-4-carbon-medium", "label": "Gemini Carbon (Medium)"},
                     {"id": "claude-sonnet-5-5-thinking", "label": "Claude Sonnet 5.5 (Thinking)"}]}
USAGE = {"type": "usage", "connector": "antigravity-cli", "note": "", "error": None, "updated_at": 1797866883,
         "items": [{"label": "Gemini models", "remaining_pct": 72.5, "used_pct": 27.5, "resets_at": None, "resets_in_s": 8040, "detail": "5-hour window"},
                   {"label": "Claude and GPT models", "remaining_pct": 18, "used_pct": 82, "resets_at": None, "resets_in_s": 259200, "detail": "Weekly"}]}

@state("settings_agent")
def s_settings_agent(page):
    page.evaluate("() => window.__S.toggleMenu('settings')")
    emit(page, MODELS)
    emit(page, USAGE)

@state("settings_models")
def s_settings_models(page):
    s_settings_agent(page)
    page.click("[data-agent=antigravity-cli] .mp-btn")

@state("settings_claude")
def s_settings_claude(page):
    page.evaluate("() => window.__S.toggleMenu('settings')")
    page.click("[data-agent=claude-code] .head")
    emit(page, {"type": "models", "connector": "claude-code", "models": [{"id": "sonnet", "label": "Sonnet"}, {"id": "opus", "label": "Opus"}, {"id": "haiku", "label": "Haiku"}], "selected": "", "recommended": "sonnet", "error": None})
    emit(page, {"type": "usage", "connector": "claude-code", "items": [], "note": "Claude Code shows its plan limits only on its own /usage screen.", "error": None, "updated_at": 0})
    emit(page, {"type": "connector_setup", "connector": "claude-code", "action": "login", "state": "started", "detail": ""})

@state("settings_general")
def s_settings_general(page):
    page.evaluate("() => window.__S.openSettings('general')")

@state("settings_voice")
def s_settings_voice(page):
    page.evaluate("() => window.__S.openSettings('voice')")

@state("settings_look")
def s_settings_look(page):
    page.evaluate("() => window.__S.openSettings('look')")

@state("voice_offer")
def s_voice_offer(page):
    emit(page, {"type": "voice_state", "state": "missing", "size_mb": 198})
    page.evaluate("() => { window.__S.voiceCard = true; }")

@state("voice_download")
def s_voice_dl(page):
    emit(page, {"type": "voice_state", "state": "missing", "size_mb": 198})
    page.evaluate("() => { window.__S.voiceCard = true; }")
    emit(page, {"type": "voice_state", "state": "downloading", "stage": "model", "pct": 42.5, "got": 84000000, "total": 198000000, "size_mb": 198})

@state("connect_first_run")
def s_connect(page):
    h = json.loads(json.dumps(HELLO))
    h["clients"] = [{"id": "antigravity", "label": "Antigravity", "configured": False}]
    page.evaluate("() => localStorage.removeItem('phase.connect.dismissed')")
    emit(page, h)

@state("toast")
def s_toast(page):
    emit(page, {"type": "info", "code": "settings_saved", "text": "Settings saved."})


def check(page, name, problems):
    r = page.evaluate("""() => {
      const out = { clipped: [], overlap: [], shape: null, surfaces: [] };
      const vh = innerHeight;
      const surf = [...document.querySelectorAll('[data-surface]')].filter(e => e.offsetParent !== null && e.dataset.surface !== 'off');
      for (const s of surf) {
        const b = s.getBoundingClientRect();
        out.surfaces.push({ x: b.left, y: b.top, w: b.width, h: b.height, fromBottom: vh - b.top });
        for (const el of s.querySelectorAll('*')) {
          if (!el.childNodes.length || el.offsetParent === null) continue;
          const hasText = [...el.childNodes].some(n => n.nodeType === 3 && n.textContent.trim());
          if (!hasText) continue;
          const cs = getComputedStyle(el);
          if (el.scrollWidth > el.clientWidth + 1 && cs.textOverflow !== 'ellipsis' && cs.overflow !== 'visible' && el.tagName !== 'INPUT')
            out.clipped.push(el.className + ': ' + el.textContent.trim().slice(0, 40));
          if (el.scrollHeight > el.clientHeight + 2 && cs.overflowY === 'hidden' && !cs.webkitLineClamp && cs.webkitLineClamp !== '3' && el.clientHeight > 0 && cs.display !== '-webkit-box')
            out.clipped.push('(v) ' + el.className + ': ' + el.textContent.trim().slice(0, 40));
        }
      }
      const bar = document.querySelector('.bar').getBoundingClientRect();
      for (const s of surf) {
        if (s.classList.contains('bar')) continue;
        const b = s.getBoundingClientRect();
        if (b.bottom > bar.top - 6 && b.width > 0) out.overlap.push(s.getAttribute('aria-label'));
        if (b.left < 0 || b.right > 880) out.overlap.push('outside:' + s.getAttribute('aria-label'));
      }
      const shapes = window.__ipc.filter(m => m.cmd === 'set_shape');
      out.shape = shapes.length ? shapes[shapes.length - 1].args : null;
      return out;
    }""")
    if r["clipped"]:
        problems.append(f"{name}: clipped text {r['clipped'][:3]}")
    if r["overlap"]:
        problems.append(f"{name}: overlap {r['overlap']}")
    sh = r["shape"]
    if not sh:
        problems.append(f"{name}: no set_shape sent")
        return r
    if sh["w"] != 880:
        problems.append(f"{name}: shape w {sh['w']}")
    if len(sh["rects"]) != len(r["surfaces"]):
        problems.append(f"{name}: {len(sh['rects'])} rects for {len(r['surfaces'])} surfaces")
    H = sh["h"]
    need = max([116] + [s["fromBottom"] + 22 for s in r["surfaces"]])
    # v0.6.2: fixed window height (720, grows only when a stack needs more) — no resize glitches
    if H < 720 or H < min(1400, need) - 2:
        problems.append(f"{name}: shape h {H} but stack needs {need:.0f}")
    for s in r["surfaces"]:
        y_in = H - s["fromBottom"]
        ok = any(rc["x"] <= s["x"] + 0.5 and rc["x"] + rc["w"] >= s["x"] + s["w"] - 0.5 and rc["y"] <= y_in + 0.5 and rc["y"] + rc["h"] >= y_in + s["h"] - 0.5 for rc in sh["rects"])
        if not ok:
            problems.append(f"{name}: surface at {s} not covered by set_shape rects")
    return r


def guards(page, problems):
    res = page.evaluate("""() => {
      const fire = (el, type, init) => { const e = new (type === 'keydown' ? KeyboardEvent : type === 'wheel' ? WheelEvent : MouseEvent)(type, Object.assign({ bubbles: true, cancelable: true }, init || {})); el.dispatchEvent(e); return e.defaultPrevented; };
      const card = document.querySelector('.bar');
      const input = document.querySelector('input');
      return {
        ctx_bar: fire(card, 'contextmenu'), ctx_input: fire(input, 'contextmenu'),
        ctrl_p: fire(document.body, 'keydown', { key: 'p', ctrlKey: true }), f5: fire(document.body, 'keydown', { key: 'F5' }),
        f12: fire(document.body, 'keydown', { key: 'F12' }), ctrl_r: fire(document.body, 'keydown', { key: 'r', ctrlKey: true }),
        ctrl_f: fire(document.body, 'keydown', { key: 'f', ctrlKey: true }), ctrl_c_input: fire(input, 'keydown', { key: 'c', ctrlKey: true }),
        zoom: fire(document.body, 'wheel', { ctrlKey: true, deltaY: -100 }), select: (() => { const e = new Event('selectstart', { bubbles: true, cancelable: true }); card.dispatchEvent(e); return e.defaultPrevented; })(),
        userSelect: getComputedStyle(document.body).userSelect,
      };
    }""")
    want = {"ctx_bar": True, "ctx_input": False, "ctrl_p": True, "f5": True, "f12": True, "ctrl_r": True, "ctrl_f": True,
            "ctrl_c_input": False, "zoom": True, "select": True}
    for k, v in want.items():
        if res[k] != v:
            problems.append(f"guard {k}: prevented={res[k]} expected {v}")
    if res["userSelect"] != "none":
        problems.append(f"body user-select is {res['userSelect']}")


def make_thumb(page):
    return page.evaluate("""() => { const c = document.createElement('canvas'); c.width = 320; c.height = 180; const g = c.getContext('2d');
      g.fillStyle = '#dfe6ee'; g.fillRect(0, 0, 320, 180); g.fillStyle = '#fafafa'; g.fillRect(20, 14, 220, 150); g.fillStyle = '#eaeaea'; g.fillRect(20, 14, 220, 14);
      g.fillStyle = '#333'; g.font = '10px sans-serif'; g.fillText('Merhaba dünya! Çağrı, ışık…', 28, 46); g.fillStyle = '#2b2522'; g.fillRect(260, 40, 46, 110);
      return c.toDataURL('image/jpeg', .8); }""")


def main():
    global THUMB
    SHOTS.mkdir(exist_ok=True)
    srv = serve()
    url = f"http://127.0.0.1:{srv.server_address[1]}/index.html?test=1"
    problems, errors = [], []
    timings = {}
    dprs = [1.0] if QUICK else [1.0, 1.25, 1.5]
    langs = ["en"] if QUICK else ["en", "tr"]
    n = 0
    with sync_playwright() as p:
        b = p.chromium.launch()
        for dpr in dprs:
            for lang in langs:
                for name, fn in STATES.items():
                    ctx = b.new_context(viewport={"width": 880, "height": 900}, device_scale_factor=dpr, locale="tr-TR" if lang == "tr" else "en-US")
                    page = ctx.new_page()
                    page.add_init_script(INIT + f"localStorage.setItem('phase.lang', '{lang}'); localStorage.setItem('phase.connect.dismissed', '1');")
                    page.on("pageerror", lambda e, nm=name: errors.append(f"{nm}: {e}"))
                    page.on("console", lambda m, nm=name: errors.append(f"{nm}: console {m.type}: {m.text}") if m.type == "error" else None)
                    page.goto(url)
                    page.wait_for_function("() => window.__phase && window.__ipc.some(m => m.cmd === 'ready')", timeout=5000)
                    if THUMB is None:
                        THUMB = make_thumb(page)
                    h = json.loads(json.dumps(HELLO))
                    h["lang"] = lang
                    h["settings"]["ui.lang"] = lang
                    emit(page, h)
                    t0 = time.time()
                    fn(page)
                    page.wait_for_timeout(750)
                    r = check(page, f"{name}@{dpr}/{lang}", problems)
                    if dpr == 1.0 and lang == "en":
                        guards(page, problems) if name == "idle" else None
                    shot = SHOTS / f"{name}-{lang}-{dpr}.png"
                    sh = r.get("shape") or {"h": 300}
                    clip_h = min(900, sh["h"] + 10)
                    page.screenshot(path=str(shot), clip={"x": 0, "y": 900 - clip_h, "width": 880, "height": clip_h})
                    n += 1
                    ctx.close()
        # unfold timing + reduced motion
        ctx = b.new_context(viewport={"width": 880, "height": 900}, reduced_motion="reduce")
        page = ctx.new_page()
        page.add_init_script(INIT + "localStorage.setItem('phase.connect.dismissed','1');")
        page.on("pageerror", lambda e: errors.append(f"reduced: {e}"))
        page.goto(url)
        page.wait_for_function("() => window.__phase && window.__ipc.some(m => m.cmd === 'ready')")
        emit(page, HELLO)
        for ev in run_events(3):
            emit(page, ev)
        page.wait_for_timeout(400)
        check(page, "running@reduced", problems)
        ctx.close()
        ctx = b.new_context(viewport={"width": 880, "height": 900})
        page = ctx.new_page()
        page.add_init_script(INIT + "localStorage.setItem('phase.connect.dismissed','1');")
        page.goto(url)
        page.wait_for_function("() => window.__phase && window.__ipc.some(m => m.cmd === 'ready')")
        emit(page, HELLO)
        t = page.evaluate("""async () => {
          // v0.6.4: only a failure shows a card — time that one
          window.__phase.emit({type:'run_start', connector:'gemini-cli'});
          const t0 = performance.now(); window.__phase.emit({type:'run_end', status:'error', ok:false, summary:'x'});
          let shapeAt = 0, visibleAt = 0;
          await new Promise(res => { const tick = () => { const n = window.__ipc.filter(m => m.cmd === 'set_shape').length;
            const s = document.querySelector('section[aria-label=status]');
            if (!shapeAt && s) shapeAt = performance.now() - t0;
            if (s && s.classList.contains('shown')) { visibleAt = performance.now() - t0; return res(); }
            if (performance.now() - t0 > 2000) return res(); requestAnimationFrame(tick); }; tick(); });
          // frame pacing during the unfold
          const frames = []; let last = performance.now();
          window.__S.dismissResult(); window.__phase.emit({type:'run_start', connector:'gemini-cli'}); window.__phase.emit({type:'run_end', status:'error', ok:false, summary:'y'});
          await new Promise(res => { const f = now => { frames.push(now - last); last = now; if (frames.length < 40) requestAnimationFrame(f); else res(); }; requestAnimationFrame(f); });
          frames.sort((a, b) => a - b);
          return { shapeAt, visibleAt, p95frame: frames[Math.floor(frames.length * .95)], medFrame: frames[Math.floor(frames.length / 2)] };
        }""")
        timings["status_card"] = t
        size = (UI / "index.html").stat().st_size
        timings["index_html_bytes"] = size
        ctx.close()
        b.close()
    srv.shutdown()
    for name in ["idle-en-1.25", "running-en-1.25", "panel-tr-1.25", "confirm-en-1.25", "voice_download-tr-1.25", "settings-en-1.25", "connector_menu-en-1.25", "listening-tr-1.25", "done-en-1.25"]:
        src = SHOTS / f"{name}.png"
        if src.exists():
            shutil.copy(src, DOCS / f"v6-ui-{name.rsplit('-', 1)[0]}.png")
    for name in ["settings_agent-tr-1.25", "settings_models-tr-1.25", "settings_claude-tr-1.25", "settings_general-tr-1.25", "settings_voice-en-1.25", "connector_menu-tr-1.25"]:
        src = SHOTS / f"{name}.png"
        if src.exists():
            shutil.copy(src, DOCS / f"v066-{name.rsplit('-', 1)[0].replace('_', '-')}.png")
    print(f"{n} state renders · {len(STATES)} states × {len(dprs)} DPR × {len(langs)} languages")
    print("timings:", json.dumps(timings))
    for e in errors[:20]:
        print("ERROR", e)
    for pr in problems[:40]:
        print("PROBLEM", pr)
    ok = not errors and not problems
    print("UI tests", "OK" if ok else f"FAILED ({len(errors)} errors, {len(problems)} problems)")
    sys.exit(0 if ok else 1)


if __name__ == "__main__":
    main()
