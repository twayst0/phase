<script lang="ts">
  import { tick, untrack } from 'svelte';
  import { S } from '../lib/store.svelte';
  import { dragFrom, host, onHeld, onHold } from '../lib/host';
  onHeld(on => { S.held = on; });
  import { reshape } from '../lib/shape';
  import Logo from './Logo.svelte';
  import Icon from './Icon.svelte';

  let input: HTMLInputElement | undefined = $state();
  export function focus() { if (!fold) input?.focus(); }

  // ── hands-free: the bar folds into the logo ──
  // fold = what you see (the pill shrinks around the logo, the rest fades out);
  // settled = the window region is cut down to the orb (only after the fold finished, and put
  // back BEFORE unfolding — so nothing is ever clipped mid-animation and nothing jumps).
  let fold = $state(false);
  let settled = $state(false);
  let gen = 0;
  let snap = $state(false); // no folding movement
  const reduced = () => matchMedia('(prefers-reduced-motion: reduce)').matches;
  const frame = () => new Promise(r => requestAnimationFrame(() => r(null)));
  $effect(() => {
    const want = S.handsFree;
    untrack(() => (want ? collapse() : expand()));
  });
  async function collapse() {
    const my = ++gen;
    if (S.hidden) {
      // called by its name while hidden: it comes up as the orb at once (v1.5)
      snap = fold = settled = true;
      input?.blur();
      await new Promise(r => setTimeout(r, 120));
      snap = false;
      return;
    }
    fold = true;
    input?.blur();
    await new Promise(r => setTimeout(r, reduced() ? 90 : 640));
    if (my === gen) settled = true;
  }
  async function expand() {
    const my = ++gen;
    if (settled) {
      settled = false;
      await tick();
      await reshape();
      await frame();
      await frame();
    }
    if (my !== gen) return;
    fold = false;
  }

  // the logo: a tap stops listening (folded) or opens the activity, a drag moves the bar
  let press: { x: number; y: number } | null = null;
  let dragged = false;
  function logoDown(e: PointerEvent) {
    dragged = false;
    press = e.button === 0 ? { x: e.screenX, y: e.screenY } : null;
  }
  function logoMove(e: PointerEvent) {
    if (!press || !(e.buttons & 1)) return;
    if (Math.hypot(e.screenX - press.x, e.screenY - press.y) > 4) {
      press = null;
      dragged = true;
      host.call('start_drag');
      onHold(true);
    }
  }
  function logoClick() {
    press = null;
    if (dragged) { dragged = false; return; }
    if (fold) void S.stopHandsFree();
    else S.togglePanel();
  }

  let placeholder = $derived(
    S.mic === 'listening' ? (S.micHint || S.tr('listening'))
      : S.mic === 'transcribing' || S.mic === 'arming' ? S.tr('transcribing')
        : S.busy ? S.tr('placeholder_running') : S.tr('placeholder'),
  );
  let primary = $derived(S.run === 'paused' && !S.draft.trim() ? 'resume' : S.busy && !S.draft.trim() ? 'stop' : 'send');
  let canSend = $derived(primary !== 'send' || S.draft.trim().length > 0);
  // waveform bars follow the voice while listening
  const BARS = [0.42, 0.72, 1, 0.72, 0.42];
  let bars = $derived(BARS.map((b, i) => S.mic === 'listening' ? Math.max(0.28, Math.min(1.25, b * (0.45 + S.level * (1.1 + (i % 2) * 0.25)))) : b));

  function key(e: KeyboardEvent) {
    if (e.key === 'Enter' && !e.shiftKey && !e.isComposing) { e.preventDefault(); S.submit(); }
  }
  function micDown(e: PointerEvent) {
    if (e.button !== 0) return;
    (e.currentTarget as HTMLElement).setPointerCapture?.(e.pointerId);
    void S.micDown('button');
  }
  function micUp() { void S.micUp('button'); }

  // working / understanding: the mark steps forward (Logo.svelte), a warm light behind it swells
  // with every step. Nothing runs around the pill any more, nothing at all runs while idle.
  let active = $derived(S.busy || (fold && S.thinking) || S.mic === 'transcribing');
  let quick = $derived((fold && S.thinking) || S.mic === 'transcribing');
</script>

<div class="bar" class:snap class:fold class:working={S.busy} class:listening={S.mic === 'listening'} class:active class:quick
     class:hearing={fold && S.hearing} class:thinking={fold && S.thinking} class:offline={S.conn !== 'online'} class:held={S.held}
     data-surface={settled ? 'off' : ''} data-radius="38" onpointerdown={dragFrom} role="group" aria-label="phase"
     style="--lv:{S.level.toFixed(3)}">
  <span class="skin" aria-hidden="true">
    <span class="clip">
      <span class="glow"></span>
      {#key S.settle}{#if S.settle > 0}<span class="flash"></span>{/if}{/key}
    </span>
  </span>

  <button class="logo" title={fold ? S.tr('hf_orb') : S.tr('activity')} aria-label={fold ? S.tr('hf_orb') : S.tr('activity')}
          aria-pressed={fold ? true : S.panel} onpointerdown={logoDown} onpointermove={logoMove} onclick={logoClick}>
    <span class="halo"></span>
    <span class="orb-ring" aria-hidden="true"></span>
    {#key S.ack}
      {#if S.ack > 0}<span class="orb-ack" aria-hidden="true"></span>{/if}
    {/key}
    {#key S.settle}
      {#if S.settle > 0}<span class="burst" aria-hidden="true"><b></b></span>{/if}
    {/key}
    <span class="mark"><Logo mode={S.logo} level={S.level} settle={S.settle} shake={S.shake} /></span>
  </button>

  <div class="rest" aria-hidden={fold} inert={fold}>
    <label class="field" class:hot={S.mic !== 'off'}>
      <input bind:this={input} bind:value={S.draft} {placeholder} spellcheck="false" autocomplete="off" maxlength="4000"
             onkeydown={key} aria-label={S.tr('placeholder')} />
    </label>

    <span class="div"></span>

    <button class="mic" class:on={S.mic === 'listening'} class:busy={S.mic === 'transcribing' || S.mic === 'arming'}
            title={S.tr('mic') + (S.pttKey ? ` · ${S.pttLabel()}` : '')} aria-label={S.tr('mic')}
            onpointerdown={micDown} onpointerup={micUp} onpointercancel={micUp}>
      <span class="ring"></span>
      <svg viewBox="0 0 24 24" aria-hidden="true">
        {#each bars as b, i}
          <rect x={3.4 + i * 4} y={12 - 8 * BARS[i]} width="2.2" height={16 * BARS[i]} rx="1.1" style="transform: scaleY({(b / BARS[i]).toFixed(3)})" />
        {/each}
      </svg>
    </button>

    <button class="conn" class:open={S.menu === 'connector'} class:warn={S.currentConnector?.available === false}
            onclick={() => S.toggleMenu('connector')} aria-haspopup="menu"
            aria-expanded={S.menu === 'connector'} title={S.conn !== 'online' ? S.tr('offline') : S.tr('connectors')}>
      <span class="name">{S.currentConnector?.label?.replace(/ (CLI|Code)$/, '') || '—'}</span>
      <Icon name="chev" size={14} />
    </button>

    <span class="div"></span>

    <button class="primary {primary}" disabled={!canSend} onclick={() => S.submit()}
            title={S.tr(primary === 'stop' ? 'stop' : primary === 'resume' ? 'resume' : 'send')} aria-label={S.tr(primary === 'stop' ? 'stop' : primary === 'resume' ? 'resume' : 'send')}>
      <span class="face f-send"><Icon name="up" size={19} /></span>
      <span class="face f-stop"><span class="sq"></span></span>
      <span class="face f-resume"><Icon name="play" size={18} /></span>
    </button>
  </div>
</div>
<!-- the window region while folded: just the orb -->
<span class="orbbox" data-surface={settled ? '' : 'off'} data-radius="38" aria-hidden="true"></span>

<style>
  .bar {
    --fold: cubic-bezier(.32, .72, 0, 1);
    position: absolute; left: 20px; bottom: 20px; width: 840px; height: 76px; box-sizing: border-box;
    display: flex; align-items: center; gap: 10px; padding: 0 14px 0 12px;
    isolation: isolate;
  }
  /* the pill itself: a separate layer so it can shrink around the logo */
  .skin {
    position: absolute; inset: 0; left: 0; right: 0; z-index: -1; pointer-events: none;
    background: var(--surface); border: 1px solid var(--hair); border-radius: 38px; box-shadow: var(--shadow);
    transition: left .52s var(--fold), right .52s var(--fold);
  }
  .skin::before {
    content: ''; position: absolute; inset: 0; border-radius: inherit; pointer-events: none;
    background: linear-gradient(180deg, rgba(255,255,255,.55), rgba(255,255,255,0) 58%);
  }
  /* working: the pill breathes (a warm halo, opacity only) */
  .skin::after {
    content: ''; position: absolute; inset: -1px; border-radius: inherit; pointer-events: none; z-index: -1;
    box-shadow: 0 0 0 1px rgba(195,101,60,.16), 0 10px 34px rgba(195,101,60,.20); opacity: 0;
    transition: opacity .5s var(--ease);
  }
  .working .skin::after { animation: breathe 3.2s ease-in-out infinite; }
  .listening .skin::after { opacity: .9; }
  @keyframes breathe { 0%,100% { opacity: .25; } 50% { opacity: 1; } }

  /* in the user's hand: a deeper shadow, the grabbing cursor */
  .bar { cursor: grab; }
  .bar.held, .bar.held * { cursor: grabbing !important; }
  .held .skin::after { opacity: 1; animation: none !important; box-shadow: 0 0 0 1px rgba(74,54,40,.10), 0 14px 26px rgba(74,54,40,.20); transition-duration: .16s; }
  .held .logo .mark { transform: scale(1.12); }

  /* folding: the text fades first (110 ms), then the pill closes around the logo */
  .fold .skin { left: 382px; right: 382px; transition: left .58s var(--fold) .07s, right .58s var(--fold) .07s; }

  /* ── thinking / working ──
     one warm light under the glass, behind the mark: it swells as the slashes step and goes down
     while they stand (the same beat as in Logo.svelte) */
  .clip { position: absolute; inset: 0; border-radius: inherit; overflow: hidden; }
  .glow { position: absolute; left: -64px; top: 50%; width: 204px; height: 204px; margin-top: -102px; border-radius: 50%; opacity: 0;
    background: radial-gradient(circle, rgba(222,140,96,.30) 0%, rgba(222,140,96,.12) 42%, rgba(222,140,96,0) 68%);
    transition: opacity .5s var(--ease), left .52s var(--fold); }
  .fold .glow { left: -65px; transition: opacity .5s var(--ease), left .58s var(--fold) .07s; }
  .active .glow { opacity: .55; animation: swell var(--beat, 1.16s) cubic-bezier(.4,0,.3,1) infinite; will-change: transform, opacity; }
  .quick { --beat: .82s; }
  @keyframes swell { 0%, 100% { opacity: .38; transform: scale(.86); } 38% { opacity: 1; transform: scale(1.06); } }
  /* done: one bright pass */
  .flash { position: absolute; top: -10%; bottom: -10%; left: 0; width: 40%; pointer-events: none;
    background: linear-gradient(100deg, rgba(255,255,255,0), rgba(255,250,244,.9) 45%, rgba(232,160,118,.30) 60%, rgba(255,255,255,0));
    animation: flash .9s cubic-bezier(.3,.6,.3,1) .05s both; }
  @keyframes flash { from { transform: translateX(-110%) skewX(-16deg); opacity: 1; } to { transform: translateX(280%) skewX(-16deg); opacity: 0; } }

  button { font: inherit; color: inherit; border: 0; background: none; padding: 0; cursor: pointer; }
  button:focus-visible { outline: 2px solid rgba(195,101,60,.35); outline-offset: 2px; }

  .logo { position: relative; width: 52px; height: 52px; flex: none; border-radius: 50%; display: grid; place-items: center;
    transition: transform .52s var(--fold); }
  .fold .logo { transform: translateX(382px); transition: transform .58s var(--fold) .07s; }
  .logo .halo { position: absolute; inset: 4px; border-radius: 50%; background: radial-gradient(circle, rgba(195,101,60,.20), rgba(195,101,60,0) 68%); transition: opacity .3s; }
  .active .logo .halo { opacity: 0; }
  .offline .logo .mark { opacity: .45; filter: grayscale(.7); }
  .logo:hover .halo { opacity: .7; }
  .logo .mark { position: relative; width: 30px; height: 30px; animation: mark-in .5s var(--ease) .08s both; transition: transform .5s var(--fold); }
  @keyframes mark-in { from { opacity: 0; transform: translateY(3px); } }
  .fold .logo .mark { transform: scale(1.1); animation: orb-pop .62s var(--ease) .4s both; }
  @keyframes orb-pop { 0% { transform: scale(1.1); } 45% { transform: scale(1.22); } 100% { transform: scale(1.1); } }

  /* the orb's live ring: breathes while listening, follows the voice while someone talks */
  .orb-ring { position: absolute; inset: -12px; border-radius: 50%; pointer-events: none; opacity: 0;
    box-shadow: 0 0 0 0 rgba(195,101,60,.0); transition: opacity .3s; }
  /* v1.2: transform + opacity only (no box-shadow repaint every frame) */
  .fold .orb-ring { opacity: 1; border: 1.5px solid rgba(195,101,60,.42); animation: live 2.6s cubic-bezier(.2,.7,.3,1) .6s infinite; will-change: transform, opacity; }
  @keyframes live {
    0% { transform: scale(.8); opacity: .9; }
    70%, 100% { transform: scale(1.16); opacity: 0; }
  }
  .hearing .orb-ring { animation: none; border: 2px solid rgba(195,101,60,.85);
    opacity: calc(.35 + var(--lv) * .65); transform: scale(calc(1 + var(--lv) * .12));
    transition: opacity 70ms linear, transform 70ms linear; }
  /* done: a ring opens around the mark */
  .burst { position: absolute; inset: 0; pointer-events: none; }
  .burst b { position: absolute; inset: 3px; border-radius: 50%; border: 2px solid rgba(195,101,60,.55); opacity: 0; animation: ring .85s var(--ease) both; }
  @keyframes ring { from { transform: scale(.7); opacity: .9; } to { transform: scale(1.95); opacity: 0; } }
  /* a spoken command was taken: one soft ripple */
  .orb-ack { position: absolute; inset: -12px; border-radius: 50%; pointer-events: none;
    animation: ack .7s var(--ease) both; }
  @keyframes ack {
    0% { box-shadow: 0 0 0 0 rgba(195,101,60,.45); }
    100% { box-shadow: 0 0 0 18px rgba(195,101,60,0); }
  }

  .snap .skin, .snap .logo, .snap .mark, .snap .rest, .snap .glow { transition: none !important; }

  .rest { flex: 1; min-width: 0; display: flex; align-items: center; gap: 10px;
    transition: opacity .26s ease .2s, transform .5s var(--fold) .06s, filter .26s ease .2s; }
  .fold .rest { opacity: 0; transform: translateX(-18px) scale(.98); filter: blur(3px); pointer-events: none;
    transition: opacity .11s ease, transform .3s ease, filter .11s ease; }
  /* unfolding: the orb's rings leave at once (they must not travel with the logo) */
  .bar:not(.fold) .orb-ring, .bar:not(.fold) .orb-ack { opacity: 0; animation: none; transition: none; }

  .field { flex: 1; min-width: 0; height: 52px; display: flex; align-items: center; background: var(--field);
    border: 1px solid var(--hair); border-radius: 26px; padding: 0 22px; transition: border-color .25s, box-shadow .25s; cursor: text; }
  .field:focus-within { border-color: rgba(195,101,60,.30); box-shadow: 0 0 0 3px rgba(195,101,60,.08); }
  .field.hot { border-color: rgba(195,101,60,.38); box-shadow: inset 0 0 0 1px rgba(195,101,60,.10), 0 0 0 4px rgba(195,101,60,.07); }
  input { flex: 1; min-width: 0; border: 0; outline: 0; background: transparent; font: inherit; font-size: 15px; color: var(--text); }
  input::placeholder { color: var(--placeholder); transition: color .2s; }
  .field.hot input::placeholder { color: var(--accent); }

  .div { width: 1px; height: 30px; background: var(--hair2); flex: none; }

  .mic { position: relative; width: 52px; height: 52px; flex: none; border-radius: 50%; background: var(--field);
    border: 1px solid var(--hair); display: grid; place-items: center; color: var(--accent); touch-action: none; transition: background .2s, transform .2s var(--ease); }
  .mic:hover { background: #F8F4F0; }
  .mic:active { transform: scale(.97); }
  .mic svg { position: relative; width: 24px; height: 24px; }
  .mic rect { fill: currentColor; transform-box: fill-box; transform-origin: center; transition: transform 70ms linear; }
  .mic .ring { position: absolute; inset: -5px; border-radius: 50%; border: 1.5px solid rgba(195,101,60,.45); opacity: 0; transform: scale(.9); transition: opacity .2s; }
  .mic.on { background: #FBEDE5; border-color: rgba(195,101,60,.35); }
  .mic.on .ring { opacity: calc(.25 + var(--lv) * .75); transform: scale(calc(.94 + var(--lv) * .14)); transition: opacity 80ms linear, transform 80ms linear; }
  .mic.busy svg { animation: pulse 1.1s ease-in-out infinite; }
  @keyframes pulse { 0%,100% { opacity: .45; } 50% { opacity: 1; } }

  .conn { height: 44px; padding: 0 8px 0 10px; display: flex; align-items: center; gap: 6px; border-radius: 22px; font-size: 15px; color: var(--text); flex: none; transition: background .2s; }
  .conn:hover, .conn.open { background: rgba(74,54,40,.05); }
  .conn .name { max-width: 140px; white-space: nowrap; overflow: hidden; text-overflow: ellipsis; transition: color .3s; }
  .conn.warn .name { color: #9A6B22; }
  .conn :global(.ic) { color: var(--text2); transition: transform .25s var(--ease); }
  .conn.open :global(.ic) { transform: rotate(180deg); }

  .primary { position: relative; width: 46px; height: 46px; flex: none; border-radius: 50%; background: var(--field); border: 1px solid var(--hair);
    color: var(--text2); transition: background .25s var(--ease), color .25s, transform .15s; }
  .primary:active:not(:disabled) { transform: scale(.95); }
  .primary:disabled { cursor: default; opacity: .7; }
  .primary.send:not(:disabled) { background: var(--accent); border-color: transparent; color: #fff; box-shadow: 0 4px 14px rgba(195,101,60,.28); }
  .face { position: absolute; inset: 0; display: grid; place-items: center; opacity: 0; transform: scale(.7); transition: opacity .22s var(--ease), transform .3s var(--ease); }
  .send .f-send, .stop .f-stop, .resume .f-resume { opacity: 1; transform: none; }
  .sq { width: 14px; height: 14px; border-radius: 3.5px; background: var(--ink); }
  .stop { background: #F4EFEA; }

  .orbbox { position: absolute; left: 402px; bottom: 20px; width: 76px; height: 76px; pointer-events: none; }

  @media (prefers-reduced-motion: reduce) {
    .working .skin::after, .mic.busy svg, .fold .orb-ring, .orb-ack, .active .glow, .flash, .burst b { animation: none; }
    .flash, .burst { opacity: 0; }
    .logo .mark, .fold .logo .mark { animation: none; }
    .skin, .fold .skin, .logo, .fold .logo, .rest, .fold .rest { transition-duration: .08s; transition-delay: 0s; }
  }
</style>
