<script lang="ts">
  // The phase mark: three slashes. Idle = the mark; listening = the slashes are a level meter;
  // success = they settle upright and aligned, then relax back; error = a soft dip.
  // Thinking / working (v1.5) = the mark steps forward: every slash moves on one place, the last
  // one leaves, a new one comes in — and between two steps it stands there as the mark again.
  // (Before: a wave through the slashes with orange balls circling around them.) The moving
  // slashes are plain boxes on their own layers, so the compositor runs them even while the page
  // is busy.
  import { untrack } from 'svelte';
  import type { LogoMode } from '../lib/store.svelte';
  let { mode = 'idle', level = 0, settle = 0, shake = 0 }: { mode?: LogoMode; level?: number; settle?: number; shake?: number } = $props();

  const SL = [
    { cx: 13, cy: 24, o: 0.42 },
    { cx: 24, cy: 24, o: 0.7 },
    { cx: 35, cy: 24, o: 1 },
  ];
  const LEN = 30.5;
  const ANGLE = 23.2;

  // per-slash smoothed meter values (the outer ones lag a little: reads as a voice, not a VU bar)
  // (driven by the level updates themselves — no animation-frame loop while the mic is open)
  let m = $state([0, 0, 0]);
  $effect(() => {
    const l = level;
    if (mode !== 'meter') { if (m[0] || m[1] || m[2]) m = [0, 0, 0]; return; }
    const p = untrack(() => m);
    m = [p[0] * 0.55 + l * 0.75 * 0.45, p[1] * 0.3 + l * 0.7, p[2] * 0.5 + l * 0.9 * 0.5];
  });

  // the steps fade out under the standing mark when the work is over
  let flowing = $derived(mode === 'think' || mode === 'work');
  let run = $state(false);
  let pace = $state<'think' | 'work'>('work');
  $effect(() => {
    if (flowing) { run = true; pace = mode === 'think' ? 'think' : 'work'; return; }
    const id = setTimeout(() => (run = false), 260);
    return () => clearTimeout(id);
  });

  // replay "settle" / "dip" each time the counters go up (not on mount)
  let settling = $state(false);
  let dipping = $state(false);
  let seen = { settle: -1, shake: -1 };
  $effect(() => {
    const v = settle;
    if (seen.settle >= 0 && v > seen.settle) {
      settling = true;
      const id = setTimeout(() => (settling = false), 1500);
      seen.settle = v;
      return () => clearTimeout(id);
    }
    seen.settle = v;
  });
  $effect(() => {
    const v = shake;
    if (seen.shake >= 0 && v > seen.shake) {
      dipping = true;
      const id = setTimeout(() => (dipping = false), 900);
      seen.shake = v;
      return () => clearTimeout(id);
    }
    seen.shake = v;
  });
</script>

<span class="box" class:flowing class:slow={pace === 'work'}>
{#if run}
  <span class="flow" aria-hidden="true">{#each [0, 1, 2, 3] as i (i)}<span class="mv v{i}"><i></i></span>{/each}</span>
{/if}
<svg class="logo m-{mode}" class:settling class:dipping viewBox="0 0 48 48" aria-hidden="true">
  {#each SL as s, i}
    <g transform="translate({s.cx} {s.cy}) rotate({ANGLE})">
      <g class="sl" style="--i:{i}; --o:{s.o}; --k:{(0.55 + m[i] * 0.9).toFixed(3)}">
        <rect x="-2.35" y={-LEN / 2} width="4.7" height={LEN} rx="2.35" />
      </g>
    </g>
  {/each}
</svg>
</span>

<style>
  .logo { width: 100%; height: 100%; overflow: visible; color: var(--accent); }
  .sl { transform-box: fill-box; transform-origin: center; opacity: var(--o); }
  .sl rect { fill: currentColor; }

  /* one step: the front slash sets off first, the others follow, then all of them stand */
  .box { position: relative; display: block; width: 100%; height: 100%; container-type: size; --step: .82s; }
  .box.slow { --step: 1.16s; }
  .box .logo { position: absolute; inset: 0; transition: opacity .16s linear .06s; }
  .flowing .logo { opacity: 0; transition: opacity .12s linear; }
  .flow { position: absolute; inset: 0; color: var(--accent); opacity: 0; transition: opacity .2s linear; --u: calc(100cqw / 48); }
  .flowing .flow { opacity: 1; transition-duration: .1s; }
  .mv { position: absolute; top: 50%; width: 0; height: 0; opacity: 0; will-change: transform, opacity;
    animation: var(--step) cubic-bezier(.55, 0, .12, 1) infinite both; }
  .mv i { position: absolute; left: calc(var(--u) * -2.35); top: calc(var(--u) * -15.25); width: calc(var(--u) * 4.7); height: calc(var(--u) * 30.5);
    border-radius: 99px; background: currentColor; will-change: transform; transform: rotate(23.2deg);
    animation: lean var(--step) cubic-bezier(.4, 0, .2, 1) infinite both; }
  .v0 { left: calc(var(--u) * 2); animation-name: s0; }
  .v1 { left: calc(var(--u) * 13); animation-name: s1; }
  .v2 { left: calc(var(--u) * 24); animation-name: s2; }
  .v3 { left: calc(var(--u) * 35); animation-name: s3; }
  .v0 i { animation-delay: calc(var(--step) * .16); }
  .v1 i { animation-delay: calc(var(--step) * .14); }
  .v2 i { animation-delay: calc(var(--step) * .07); }
  @keyframes s3 { 0% { transform: none; opacity: 1; } 34% { opacity: 0; } 46%, 100% { transform: translateX(calc(var(--u) * 12)); opacity: 0; } }
  @keyframes s2 { 0%, 7% { transform: none; opacity: .7; } 55%, 100% { transform: translateX(calc(var(--u) * 11)); opacity: 1; } }
  @keyframes s1 { 0%, 14% { transform: none; opacity: .42; } 63%, 100% { transform: translateX(calc(var(--u) * 11)); opacity: .7; } }
  @keyframes s0 { 0%, 10% { transform: translateX(calc(var(--u) * -2)); opacity: 0; } 66%, 100% { transform: translateX(calc(var(--u) * 11)); opacity: .42; } }
  /* it leans into the step and straightens up again */
  @keyframes lean { 0% { transform: rotate(23.2deg); } 20% { transform: rotate(33deg) scaleY(.93); } 46% { transform: rotate(20.4deg) scaleY(1.02); } 64%, 100% { transform: rotate(23.2deg); } }
  .m-meter .sl { opacity: calc(.5 + var(--o) * .5); transform: scaleY(var(--k)); transition: transform 60ms linear; }

  .settling .sl { animation: settle 1.5s cubic-bezier(.22,.61,.36,1) both; animation-delay: calc(var(--i) * 60ms); }
  @keyframes settle {
    0% { transform: none; opacity: var(--o); }
    38%, 62% { transform: rotate(-23.2deg) scaleY(.92); opacity: 1; }
    100% { transform: none; opacity: var(--o); }
  }
  .dipping .sl { animation: dip .9s cubic-bezier(.22,.61,.36,1) both; animation-delay: calc(var(--i) * 50ms); }
  @keyframes dip {
    0%, 100% { transform: none; }
    40% { transform: translateY(2.5px) scaleY(.82); opacity: .4; }
  }
  @media (prefers-reduced-motion: reduce) {
    .sl { animation: none !important; transition: none !important; transform: none !important; }
    .mv, .mv i { animation: none; }
    .flowing .logo { opacity: 1; animation: calm 2.4s ease-in-out infinite; }
    .flow { display: none; }
    @keyframes calm { 50% { opacity: .5; } }
    .m-meter .sl { opacity: calc(.4 + var(--k) * .5); }
  }
</style>
