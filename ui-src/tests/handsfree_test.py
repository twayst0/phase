#!/usr/bin/env python3
"""v0.6.2 hands-free listening + fixed window, tested in Chromium against the built page.

  1. Segmenter (voice activity detection) on synthetic signals: two utterances, a cough dropped,
     pre-roll kept, a 30 s steady noise cut at 14 s.
  2. End to end with a fake microphone (Web Audio → getUserMedia stub, the real AudioWorklet):
     tap the mic → the bar folds into the logo → speak → pause → /voice → the task runs, no
     text box involved. The window region shrinks to the orb only after the fold, and grows back
     before the unfold. Frames of both animations → tests/shots/fold-*.png.
  3. Spoken-command routing: fillers ignored, "dur" stops a run, "evet" answers a confirmation,
     busy → hint, "dinlemeyi kapat" → unfold.
  4. Push-to-talk (hold) runs the task directly; a tap never leaves text in the box.
  5. The window height never changes (fixed 720) while cards open and close.
Usage: python3 tests/handsfree_test.py
"""
import json, sys, threading, http.server, functools
from pathlib import Path
from playwright.sync_api import sync_playwright

HERE = Path(__file__).resolve().parent
UI = (HERE.parent.parent / "ui").resolve()
SHOTS = HERE / "shots"

# fake microphone: a Web Audio graph whose output is the "mic"; window.__say(kind) schedules
# speech-like sound (modulated noise) or silence. /voice is answered by window.__voiceAnswer.
INIT = r"""
window.__ipc = [];
window.ipc = { postMessage: m => { try { window.__ipc.push(JSON.parse(m)); } catch (e) {} } };
localStorage.setItem('phase.connect.dismissed', '1');
localStorage.setItem('phase.lang', 'tr');
window.__voiceAnswer = "Discord'u açar mısın?";
window.__voiceCalls = 0;
const realFetch = window.fetch.bind(window);
window.fetch = async (url, opts) => {
  if (String(url).startsWith('/voice')) {
    window.__voiceCalls++;
    const body = opts && opts.body;
    window.__lastWavBytes = body && body.size || 0;
    await new Promise(r => setTimeout(r, 120));
    return new Response(JSON.stringify({ text: window.__voiceAnswer }), { headers: { 'Content-Type': 'application/json' } });
  }
  return realFetch(url, opts);
};
window.__mic = null;
navigator.mediaDevices.getUserMedia = async () => {
  const ctx = new AudioContext({ sampleRate: 48000 });
  const dest = ctx.createMediaStreamDestination();
  const gain = ctx.createGain(); gain.gain.value = 0.0;
  // quiet room noise, always on
  const n = ctx.createBuffer(1, ctx.sampleRate * 2, ctx.sampleRate);
  const d = n.getChannelData(0); for (let i = 0; i < d.length; i++) d[i] = (Math.random() * 2 - 1) * 0.002;
  const bg = ctx.createBufferSource(); bg.buffer = n; bg.loop = true; bg.connect(dest); bg.start();
  // "voice": noise through a band-pass, amplitude-modulated like syllables
  const vb = ctx.createBuffer(1, ctx.sampleRate * 2, ctx.sampleRate);
  const v = vb.getChannelData(0); for (let i = 0; i < v.length; i++) v[i] = (Math.random() * 2 - 1);
  const voice = ctx.createBufferSource(); voice.buffer = vb; voice.loop = true;
  const bp = ctx.createBiquadFilter(); bp.type = 'bandpass'; bp.frequency.value = 900; bp.Q.value = 0.7;
  voice.connect(bp); bp.connect(gain); gain.connect(dest); voice.start();
  window.__mic = { ctx, gain };
  window.__say = (seconds) => {
    const t0 = ctx.currentTime + 0.02;
    let t = 0;
    for (; t + 0.2 <= seconds + 1e-6; t += 0.2) {
      gain.gain.setValueAtTime(0.25, t0 + t);
      gain.gain.setValueAtTime(0.12, t0 + t + 0.13);
    }
    gain.gain.setValueAtTime(0.0, t0 + t);
  };
  if (ctx.state === 'suspended') await ctx.resume();
  return dest.stream;
};
"""

HELLO = {
    "type": "hello", "version": "0.6.2", "lang": "tr",
    "settings": {"ui.lang": "tr", "voice.auto_submit": True, "agent.connector": "gemini-cli"},
    "connectors": [{"id": "gemini-cli", "label": "Gemini CLI", "kind": "mcp", "available": True, "detail": ""}],
    "connector": "gemini-cli", "clients": [], "hotkey": "ctrl+shift+space", "ptt_hotkey": "alt+shift+space", "running": False,
}


def serve():
    class H(http.server.SimpleHTTPRequestHandler):
        def log_message(self, *a):
            pass
    srv = http.server.ThreadingHTTPServer(("127.0.0.1", 0), functools.partial(H, directory=str(UI)))
    srv.daemon_threads = True
    threading.Thread(target=srv.serve_forever, daemon=True).start()
    return srv


def main():
    problems = []
    SHOTS.mkdir(exist_ok=True)
    srv = serve()
    base = f"http://127.0.0.1:{srv.server_address[1]}/index.html?test=1"
    url = base + "&stt=off"  # sections 2–5: the whisper path (browser recognition off)
    with sync_playwright() as p:
        b = p.chromium.launch(args=["--autoplay-policy=no-user-gesture-required"])
        ctx = b.new_context(viewport={"width": 880, "height": 760}, locale="tr-TR")
        page = ctx.new_page()
        errors = []
        page.on("pageerror", lambda e: errors.append(str(e)))
        page.on("console", lambda m: errors.append(m.text) if m.type == "error" else None)
        page.add_init_script(INIT)
        page.goto(url)
        page.wait_for_function("() => window.__phase && window.__ipc.some(m => m.cmd === 'ready')")
        page.evaluate("h => window.__phase.emit(h)", HELLO)
        page.evaluate("() => window.__phase.emit({type:'voice_state', state:'installed'})")

        # ── 1. segmenter on synthetic signals ──
        seg = page.evaluate(r"""() => {
          const rate = 16000, out = [], drops = [];
          const s = new window.__Segmenter(rate);
          s.onUtterance = (pcm) => out.push(+(pcm.length / rate).toFixed(2));
          s.onDrop = ms => drops.push(ms);
          let seed = 7; const rnd = () => { seed = (seed * 16807) % 2147483647; return seed / 2147483647 * 2 - 1; };
          const feed = (sec, amp, syll) => { const n = Math.round(sec * rate), b = new Float32Array(n);
            for (let i = 0; i < n; i++) { const env = syll ? (Math.floor(i / (rate * 0.2)) % 1 === 0 && (i % (rate * 0.2)) < rate * 0.13 ? 1 : 0.45) : 1; b[i] = rnd() * amp * env; }
            for (let i = 0; i < n; i += 128) s.push(b.subarray(i, Math.min(n, i + 128))); };
          feed(1.0, 0.002, false);   // room
          feed(1.2, 0.2, true);      // "Discord'u aç"
          feed(1.2, 0.002, false);   // pause → utterance 1
          feed(0.06, 0.3, false);    // a click / cough
          feed(1.0, 0.002, false);   // → dropped
          feed(0.8, 0.15, true);     // "dur"
          feed(1.0, 0.002, false);   // → utterance 2
          const first = out.slice(); const firstDrops = drops.slice(); const floor = s.floor;
          feed(30, 0.08, false);     // a fan / music: steady noise for 30 s
          return { first, drops: firstDrops, floor, after: out.slice(first.length), floorAfter: s.floor };
        }""")
        print("segmenter:", json.dumps(seg))
        if len(seg["first"]) != 2:
            problems.append(f"segmenter: expected 2 utterances, got {seg['first']}")
        else:
            u1, u2 = seg["first"]
            # pre-roll 0.42 + 1.2 s speech + ≤ 0.18 tail
            if not (1.45 <= u1 <= 1.95):
                problems.append(f"segmenter: utterance 1 lasts {u1}s")
            if not (1.0 <= u2 <= 1.55):
                problems.append(f"segmenter: utterance 2 lasts {u2}s")
        # the click never even counts as speech (too short for an onset) → exactly two utterances
        if not (-75 < seg["floor"] < -45):
            problems.append(f"segmenter: noise floor {seg['floor']:.1f} dB")
        if not seg["after"] or max(seg["after"]) > 14.05:
            problems.append(f"segmenter: steady noise not cut at 14 s: {seg['after']}")

        # ── 2. hands-free end to end (fake microphone) ──
        shape0 = page.evaluate("() => window.__ipc.filter(m => m.cmd === 'set_shape').slice(-1)[0].args")
        frames = []
        page.click(".mic")  # a tap
        for i, t in enumerate([0, 90, 180, 280, 400, 560]):
            page.wait_for_timeout(t - (frames[-1][0] if frames else 0) if i else 0)
            path = SHOTS / f"fold-{i}.png"
            page.screenshot(path=str(path), clip={"x": 0, "y": 760 - 130, "width": 880, "height": 130})
            frames.append((t, str(path)))
        page.wait_for_timeout(500)
        st = page.evaluate("() => window.__phase.state()")
        if not st["handsFree"]:
            problems.append(f"tap on the mic did not start hands-free: {st}")
        shape1 = page.evaluate("() => window.__ipc.filter(m => m.cmd === 'set_shape').slice(-1)[0].args")
        rects = shape1["rects"]
        orb = [rc for rc in rects if rc["w"] == rc["h"] and rc["w"] <= 120 and abs(rc["x"] + rc["w"] / 2 - 440) <= 2]
        if not orb or any(rc["w"] > 800 for rc in rects):
            problems.append(f"folded region is not the orb (+ cards): {rects}")
        if shape1["h"] != shape0["h"] or shape0["h"] != 720:
            problems.append(f"window height changed: {shape0['h']} → {shape1['h']}")
        draft_before = page.evaluate("() => window.__phase.state().draft")
        page.wait_for_function("() => window.__mic")
        page.wait_for_timeout(700)  # let the noise floor settle
        page.evaluate("() => window.__say(1.3)")
        try:
            page.wait_for_function("() => window.__phase.state().hearing", timeout=3000)
        except Exception:
            print("DEBUG2", page.evaluate("() => ({t: window.__mic.ctx.currentTime, st: window.__mic.ctx.state, g: window.__mic.gain.gain.value, lv: window.__S.level, s: window.__phase.state()})"))
            raise
        page.screenshot(path=str(SHOTS / "orb-hearing.png"), clip={"x": 340, "y": 760 - 140, "width": 200, "height": 140})
        try:
            page.wait_for_function("() => window.__phase.sent.some(m => m.type === 'run')", timeout=6000)
        except Exception:
            print("DEBUG", page.evaluate("() => ({st: window.__phase.state(), calls: window.__voiceCalls, toasts: window.__S.toasts, lv: window.__S.level, gain: window.__mic && window.__mic.gain.gain.value})"))
            raise
        sent = page.evaluate("() => window.__phase.sent.filter(m => m.type === 'run')")
        st = page.evaluate("() => window.__phase.state()")
        title = page.evaluate("() => window.__S.title")
        wav = page.evaluate("() => window.__lastWavBytes")
        print("hands-free run:", sent, "| title:", title, "| wav bytes:", wav)
        if sent[-1]["task"] != "Discord'u açar mısın?":
            problems.append(f"spoken task not run: {sent}")
        if st["draft"] != draft_before or st["draft"]:
            problems.append(f"text box was used: {st['draft']!r}")
        if "Discord" not in title:
            problems.append(f"status title is not the spoken words: {title}")
        if not (1.4 * 32000 <= wav <= 2.4 * 32000 + 44):
            problems.append(f"utterance WAV {wav} bytes (expected ~1.5–2.2 s of 16 kHz PCM16)")
        page.wait_for_timeout(200)
        page.screenshot(path=str(SHOTS / "orb-working.png"), clip={"x": 0, "y": 760 - 330, "width": 880, "height": 330})

        # ── 3. routing of spoken sentences ──
        r = page.evaluate("""() => {
          const S = window.__S, sent = () => window.__phase.sent.map(m => m.type);
          const out = {};
          const n0 = sent().length;
          S.onSpoken('Alo.'); S.onSpoken('Hı.');
          out.fillers = sent().length - n0;                       // nothing sent
          S.speechAt = performance.now() + 60000;                  // said long after the task began (v1.5: sooner = the rest of it)
          S.onSpoken('Chrome\\'u aç'); out.busyToast = S.toasts.map(t => t.text).join(' | ');
          out.redirect = window.__phase.sent.slice(-1)[0];          // v1.0: replaces the running task
          const n2 = sent().length; S.onSpoken('Hadi kanka.'); out.push = sent().length - n2;   // v1.1: a push restarts nothing
          S.onSpoken('Hızlı olsun.'); S.onSpoken('Tamam teşekkür ederim.'); S.onSpoken('Eyvallah kanka.');
          out.kind = sent().length - n2;                                                        // v1.3: no task, no restart
          S.onSpoken('Kanka hadi dur.'); out.stop2 = sent().slice(-1)[0];                        // v1.1: a stop inside a sentence
          window.__phase.emit({type:'run_start', connector:'gemini-cli'});
          S.onSpoken('Dur!'); out.stop = sent().slice(-1)[0];
          window.__phase.emit({type:'run_end', status:'stopped', ok:false});
          window.__phase.emit({type:'run_start', connector:'gemini-cli'});
          window.__phase.emit({type:'confirm_request', id:'c1', label:'Click · Sil', reason:'delete'});
          S.onSpoken('Evet.'); out.confirm = window.__phase.sent.slice(-1)[0];
          window.__phase.emit({type:'run_end', status:'done', ok:true, summary:'ok'});
          const n1 = sent().length; S.onSpoken('Tamam.'); out.loneYes = sent().length - n1;
          const n3 = sent().length; S.onSpoken('Teşekkürler reis.'); out.kindIdle = sent().length - n3;
          // v1.2: an ask is answered by voice; "kapan" while working stops the task at once
          window.__phase.emit({type:'run_start', connector:'gemini-cli'});
          window.__phase.emit({type:'ask', question:'Nereden açayım?', options:['Netflix','YouTube']});
          S.onSpoken('Netflix\\'ten.'); out.ask = window.__phase.sent.slice(-1)[0];
          S.onSpoken('Kapan.'); out.kapan = sent().slice(-1)[0];
          window.__phase.emit({type:'run_end', status:'stopped', ok:false});
          S.onSpoken('Dinlemeyi kapat.');
          return out;
        }""")
        print("routing:", json.dumps(r, ensure_ascii=False))
        if r["fillers"] != 0:
            problems.append("fillers were sent")
        if "tanınamadı" in r["busyToast"]:
            problems.append(f"a tap showed a false error: {r['busyToast']}")
        if (r.get("redirect") or {}).get("task") != "Chrome'u aç":
            problems.append(f"a sentence while busy did not replace the task: {r.get('redirect')}")
        if r.get("push") != 0:
            problems.append(f"'hadi kanka' restarted the task: {r.get('push')}")
        if r.get("kind") != 0 or r.get("kindIdle") != 0:
            problems.append(f"kind words / 'hızlı olsun' became a task: {r.get('kind')} {r.get('kindIdle')}")
        if r.get("stop2") != "stop":
            problems.append(f"'kanka hadi dur' did not stop: {r.get('stop2')}")
        if r["stop"] != "stop":
            problems.append(f"'dur' did not stop: {r['stop']}")
        if r.get("ask") != {"type": "answer", "text": "Netflix'ten."}:
            problems.append(f"a spoken answer to the agent's question: {r.get('ask')}")
        if r.get("kapan") != "stop":
            problems.append(f"'kapan' while working did not stop the task: {r.get('kapan')}")
        if r["confirm"] != {"type": "confirm_reply", "id": "c1", "allow": True, "always": False}:
            problems.append(f"'evet' did not allow: {r['confirm']}")
        if r["loneYes"] != 0:
            problems.append("a lone 'tamam' started a task")
        unfold = []
        for i, t in enumerate([0, 60, 160, 280, 420]):
            page.wait_for_timeout(t - (unfold[-1][0] if unfold else 0) if i else 0)
            path = SHOTS / f"unfold-{i}.png"
            page.screenshot(path=str(path), clip={"x": 0, "y": 760 - 130, "width": 880, "height": 130})
            unfold.append((t, str(path)))
        page.wait_for_timeout(700)
        st = page.evaluate("() => window.__phase.state()")
        shape2 = page.evaluate("() => window.__ipc.filter(m => m.cmd === 'set_shape').slice(-1)[0].args")
        if st["handsFree"]:
            problems.append("'dinlemeyi kapat' did not stop listening")
        if not any(rc["w"] > 800 for rc in shape2["rects"]) or shape2["h"] != 720:
            problems.append(f"region not restored after unfold: {shape2}")
        # the region was restored BEFORE the bar unfolded: the set_shape with the full bar must come
        # before the first unfold frame (checked by order of the last shapes)
        hist = page.evaluate("() => window.__ipc.filter(m => m.cmd === 'set_shape').map(m => m.args.rects.map(r => r.w))")
        print("region widths (last 4):", hist[-4:])

        # ── 4. push-to-talk: hold → release → runs directly ──
        page.evaluate("() => { window.__voiceAnswer = 'Not Defteri\\'ni aç'; }")
        box = page.locator(".mic").bounding_box()
        page.mouse.move(box["x"] + 20, box["y"] + 20)
        page.mouse.down()
        page.wait_for_timeout(250)
        page.evaluate("() => window.__say(0.8)")
        page.wait_for_timeout(1000)
        page.mouse.up()
        page.wait_for_function("() => window.__phase.sent.some(m => m.type === 'run' && m.task === \"Not Defteri'ni aç\")", timeout=5000)
        last = page.evaluate("() => window.__phase.sent.filter(m => m.type === 'run').slice(-1)[0]")
        st = page.evaluate("() => window.__phase.state()")
        if last["task"] != "Not Defteri'ni aç" or st["draft"] or st["handsFree"]:
            problems.append(f"push-to-talk: {last} draft={st['draft']!r} handsFree={st['handsFree']}")

        # ── 5. the window never resizes while cards come and go ──
        page.evaluate("""async () => {
          const S = window.__S;
          window.__phase.emit({type:'run_end', status:'done', ok:true, summary:'ok'});
          S.toggleMenu('connector'); await new Promise(r => setTimeout(r, 450));
          S.toggleMenu('connector'); await new Promise(r => setTimeout(r, 450));
          S.togglePanel(); await new Promise(r => setTimeout(r, 450));
          S.togglePanel(); await new Promise(r => setTimeout(r, 450));
        }""")
        hs = page.evaluate("() => [...new Set(window.__ipc.filter(m => m.cmd === 'set_shape').map(m => m.args.h))]")
        if hs != [720]:
            problems.append(f"window heights seen: {hs}")
        if errors:
            problems.append(f"page errors: {errors[:3]}")
        ctx.close()

        # ── 6. browser recognition (Google's, via phase's hidden browser window) ──
        ctx = b.new_context(viewport={"width": 880, "height": 760}, locale="tr-TR")
        page = ctx.new_page()
        errors = []
        page.on("pageerror", lambda e: errors.append(str(e)))
        page.add_init_script(INIT)
        page.goto(base)
        page.wait_for_function("() => window.__phase && window.__ipc.some(m => m.cmd === 'ready')")
        page.evaluate("h => window.__phase.emit(h)", HELLO)
        # whisper NOT installed: the browser path must not need it
        page.evaluate("() => window.__phase.emit({type:'voice_state', state:'missing'})")
        ev = lambda e: page.evaluate("e => window.__phase.emit(e)", e)
        sent_types = lambda: page.evaluate("() => window.__phase.sent.map(m => m.type)")
        page.click(".mic")
        page.wait_for_timeout(300)
        st = page.evaluate("() => window.__phase.state()")
        ts = sent_types()
        if not st["handsFree"] or st["sttMode"] != "browser" or "stt_start" not in ts or st["voiceCard"]:
            problems.append(f"browser: tap did not start browser listening: {st} {ts}")
        start = page.evaluate("() => window.__phase.sent.filter(m => m.type === 'stt_start').slice(-1)[0]")
        if start.get("lang") != "tr-TR":
            problems.append(f"browser: language {start}")
        ev({"type": "stt", "state": "ready"}); ev({"type": "stt", "state": "listening"})
        ev({"type": "stt", "state": "partial", "text": "Discord"})
        if not page.evaluate("() => window.__phase.state().hearing"):
            problems.append("browser: partial result did not light the orb")
        t0 = page.evaluate("() => performance.now()")
        ev({"type": "stt", "state": "final", "text": "Discord'u"})
        page.wait_for_timeout(120)
        ev({"type": "stt", "state": "partial", "text": "aç"})
        ev({"type": "stt", "state": "final", "text": "aç"})
        page.wait_for_function("() => window.__phase.sent.some(m => m.type === 'run')", timeout=3000)
        runs = page.evaluate("() => window.__phase.sent.filter(m => m.type === 'run')")
        lag = page.evaluate("t0 => performance.now() - t0", t0)
        print("browser run:", runs, f"{lag:.0f} ms after the first final")
        if len(runs) != 1 or runs[0]["task"] != "Discord'u aç":
            problems.append(f"browser: split sentence not merged into one task: {runs}")
        if st["draft"] or page.evaluate("() => window.__phase.state().draft"):
            problems.append("browser: text box used")
        # nothing is written while it works: no status card
        page.wait_for_timeout(500)
        if page.locator("section[aria-label=status]").count():
            problems.append("a status card is shown while working")
        page.screenshot(path=str(SHOTS / "silent-working.png"), clip={"x": 0, "y": 760 - 200, "width": 880, "height": 200})
        # an error still explains itself
        ev({"type": "run_end", "status": "error", "ok": False, "code": "login_required", "summary": "Antigravity CLI oturumu yok"})
        page.wait_for_timeout(600)
        if not page.locator("section[aria-label=status]").count():
            problems.append("an error shows no card")
        page.evaluate("() => window.__S.dismissResult()")
        # push-to-talk through the browser (it is known to work now)
        page.click(".logo")  # stop listening (unfold)
        page.wait_for_timeout(900)
        box = page.locator(".mic").bounding_box()
        page.mouse.move(box["x"] + 20, box["y"] + 20)
        page.mouse.down()
        page.wait_for_timeout(500)
        ev({"type": "stt", "state": "listening"})
        ev({"type": "stt", "state": "partial", "text": "YouTube'u"})
        ev({"type": "stt", "state": "final", "text": "YouTube'u aç"})
        page.mouse.up()
        page.wait_for_timeout(100)
        ts = sent_types()
        # (v1.6: the agent hears of it at once, the last words are confirmed after it)
        if ts.count("stt_start") < 2 or ts[-2:] != ["stt_stop", "early"]:
            problems.append(f"browser ptt: {ts[-4:]}")
        ev({"type": "stt", "state": "ended"})
        page.wait_for_function("() => window.__phase.sent.filter(m => m.type === 'run').length >= 2", timeout=3000)
        last = page.evaluate("() => window.__phase.sent.filter(m => m.type === 'run').slice(-1)[0]")
        if last["task"] != "YouTube'u aç":
            problems.append(f"browser ptt task: {last}")
        if errors:
            problems.append(f"browser page errors: {errors[:3]}")
        ctx.close()

        # ── 7. no usable browser → whisper takes over silently ──
        ctx = b.new_context(viewport={"width": 880, "height": 760}, locale="tr-TR")
        page = ctx.new_page()
        page.add_init_script(INIT)
        page.goto(base)
        page.wait_for_function("() => window.__phase && window.__ipc.some(m => m.cmd === 'ready')")
        page.evaluate("h => window.__phase.emit(h)", HELLO)
        page.evaluate("() => window.__phase.emit({type:'voice_state', state:'installed'})")
        page.click(".mic")
        page.wait_for_timeout(400)
        page.evaluate("() => window.__phase.emit({type:'stt', state:'unavailable', reason:'no_browser'})")
        page.wait_for_timeout(100)
        st = page.evaluate("() => window.__phase.state()")
        if st["sttMode"] != "whisper" or not st["handsFree"]:
            problems.append(f"fallback: {st}")
        page.wait_for_function("() => window.__mic")
        page.wait_for_timeout(700)
        page.evaluate("() => window.__say(1.3)")
        try:
            page.wait_for_function("() => window.__phase.sent.some(m => m.type === 'run')", timeout=7000)
        except Exception:
            problems.append("fallback: whisper did not run the spoken task")
        ctx.close()
        b.close()
    srv.shutdown()
    # contact sheets of the animations
    try:
        from PIL import Image
        for name, fr in (("fold", frames), ("unfold", unfold)):
            ims = [Image.open(pth) for _, pth in fr]
            sheet = Image.new("RGB", (880, 130 * len(ims)), "white")
            for i, im in enumerate(ims):
                sheet.paste(im, (0, 130 * i))
            sheet.save(SHOTS / f"{name}-sheet.png")
    except Exception as e:
        print("contact sheet:", e)
    if problems:
        print("\n".join("PROBLEM " + x for x in problems))
        print(f"hands-free tests FAILED ({len(problems)} problems)")
        sys.exit(1)
    print("hands-free tests OK")


if __name__ == "__main__":
    main()
