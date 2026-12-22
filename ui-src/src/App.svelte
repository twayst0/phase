<script lang="ts">
  import { onMount, tick, untrack } from 'svelte';
  import { speakable, withoutEcho } from './lib/speak';
  import { S, TEST, asksFor, beforeDeaf, isTalk, deafLater, corrects, hasParts, isPush, isNoise, isThanks, speakWish, unused, normSpeech, soundsFinished, wantsDeaf, wantsStop } from './lib/store.svelte';
  import { called, learned } from './lib/wake';
  import { host, installGuards } from './lib/host';
  import { dock, reshape, watchResizes, onShape, type Dock, type Shape } from './lib/shape';
  import { Segmenter, utteranceWav } from './lib/voice';
  import Bar from './components/Bar.svelte';
  import StatusCard from './components/StatusCard.svelte';
  import ActivityPanel from './components/ActivityPanel.svelte';
  import Notices from './components/Notices.svelte';
  import ConnectorMenu from './components/ConnectorMenu.svelte';
  import SettingsCard from './components/SettingsCard.svelte';
  import Toasts from './components/Toasts.svelte';
  import ShotCard from './components/ShotCard.svelte';

  let win: HTMLDivElement | undefined = $state();
  let bar: Bar | undefined = $state();
  let shown = $state(false);
  let leaving = $state(false);
  let flip = $state(false); // the bar rests in the upper half of the screen: cards below it
  const shapes: Shape[] = [];
  // typing a task: the agent gets ready meanwhile (v1.0)
  $effect(() => { if (S.draft.trim().length >= 2) S.warm('typing'); });
  // "Hey …": the recognizer runs for phase's name while nothing else uses it (v1.5)
  $effect(() => { const want = S.wakeWanted; untrack(() => S.syncWake(want)); });

  onMount(() => {
    installGuards();
    if (!host.native) document.body.classList.add('wall');
    document.documentElement.lang = S.lang;
    if (win) watchResizes(win);
    onShape(s => { shapes.push(s); if (shapes.length > 100) shapes.shift(); });
    window.__phase = { emit: ev => S.handle(ev), sent: S.sent, shapes: shapes as unknown as Record<string, unknown>[], state: () => S.snapshot() };
    if (TEST) Object.assign(window, { __S: S, __Segmenter: Segmenter, __utteranceWav: utteranceWav, __words: { asksFor, beforeDeaf, isTalk, called, deafLater, corrects, hasParts, isNoise, isPush, isThanks, learned, normSpeech, soundsFinished, speakable, speakWish, unused, withoutEcho, wantsDeaf, wantsStop } });
    window.__phaseShell = info => {
      if (info?.version && !S.version) S.version = String(info.version);
      if (typeof info?.visible === 'boolean') S.hidden = !info.visible;
    };
    window.__phaseExit = async (cmd = 'hide') => {
      leaving = true;
      await new Promise(r => setTimeout(r, matchMedia('(prefers-reduced-motion: reduce)').matches ? 60 : 190));
      host.call(cmd);
      S.hidden = true;
      leaving = false;
      shown = false;
      await S.stopHandsFree(); // a hidden bar does not keep listening (but for its name, if that is on)
    };
    addEventListener('phase:dock', async (e: Event) => {
      Object.assign(dock, (e as CustomEvent<Dock>).detail);
      flip = dock.flip;
      await tick();
      await reshape();
    });
    addEventListener('phase:dropped', () => { S.held = false; });
    addEventListener('phase:summon', () => { shown = true; S.hidden = false; S.warm('summon'); setTimeout(() => bar?.focus(), 30); });
    addEventListener('phase:shown', () => { shown = true; S.hidden = false; S.warm('shown'); });
    addEventListener('phase:ptt', (e: Event) => {
      const down = !!(e as CustomEvent).detail?.down;
      if (down) S.warm('ptt');
      if (down) void S.micDown('hotkey'); else void S.micUp('hotkey');
    });
    addEventListener('keydown', e => {
      if (e.key === 'Escape') {
        if (S.escape()) e.preventDefault();
        else if (host.native) window.__phaseExit?.('hide');
      } else if (e.ctrlKey && e.key === ',') {
        e.preventDefault();
        S.toggleMenu('settings');
      }
    });
    S.connectWs();
    (async () => {
      await tick();
      await reshape();
      requestAnimationFrame(() => requestAnimationFrame(() => {
        shown = true;
        host.call('ready');
        host.call('hello');
        if (!TEST) setTimeout(() => bar?.focus(), 60);
      }));
    })();
  });
</script>

<div class="win" class:shown class:leaving class:flip bind:this={win}>
  <div class="deck" aria-live="polite">
    <ActivityPanel />
    <SettingsCard />
    <ConnectorMenu />
    <Notices />
    <ShotCard />
    <Toasts />
    <StatusCard />
  </div>
  <div class="barwrap"><Bar bind:this={bar} /></div>
</div>

<style>
  .win { position: fixed; left: 0; bottom: 0; width: 880px; height: 100%; }
  .deck { position: absolute; left: calc(20px + var(--shift, 0px)); right: calc(20px - var(--shift, 0px)); bottom: 110px; display: flex; flex-direction: column; align-items: center; justify-content: flex-end; gap: 12px; }
  .barwrap { position: absolute; inset: auto 0 0 0; height: 116px; opacity: 0; transform: translateY(10px); }
  .flip .deck { bottom: auto; top: 110px; flex-direction: column-reverse; }
  .flip .barwrap { inset: 0 0 auto 0; }
  .shown .barwrap { animation: rise .36s cubic-bezier(.2,.8,.25,1) both; }
  .leaving .barwrap { animation: sink .17s var(--ease-in) both; }
  @keyframes rise { from { opacity: 0; transform: translateY(8px) scale(.985); } to { opacity: 1; transform: none; } }
  @keyframes sink { from { opacity: 1; transform: none; } to { opacity: 0; transform: translateY(6px) scale(.99); } }
  .leaving .deck { opacity: 0; transition: opacity .15s; }
  @media (prefers-reduced-motion: reduce) {
    .shown .barwrap { animation: fade .2s linear both; }
    @keyframes fade { from { opacity: 0; } to { opacity: 1; } }
  }
</style>
