<script lang="ts">
  import { S } from '../lib/store.svelte';
  import Sheet from './Sheet.svelte';
  // v0.6.4, while it works nothing is written on screen (the bar / orb breathes, the
  // cursor moves) and success needs no words (the logo settles); only a failure gets a card
  let open = $derived(S.run === 'error' && !!S.result && !S.panel);
  let tone = $derived(S.run === 'error' ? 'err' : S.run === 'done' ? 'ok' : S.run === 'paused' ? 'warn' : '');
</script>

<Sheet {open} width={440} label="status">
  <div class="st unfold-content {tone}" class:run={S.busy}>
    <div class="row">
      {#key S.title}
        <p class="title" title={S.title}>{S.title || S.tr('working')}</p>
      {/key}
      {#if S.busy}
        <button class="kbd" onclick={() => S.stop()} title={S.tr('stop')}>{S.tr('esc')}</button>
      {:else if S.result}
        <button class="kbd" onclick={() => S.dismissResult()} aria-label="close">✕</button>
      {/if}
    </div>
    {#if S.result && !S.busy && S.result.text && S.result.text !== S.title}
      <p class="sum">{S.result.text}</p>
    {/if}
    <div class="track" aria-hidden="true">
      <div class="fill" style="transform: scaleX({S.progress.toFixed(4)})"><span class="flow"></span></div>
    </div>
  </div>
</Sheet>

<style>
  .st { padding: 18px 22px 18px; }
  .row { display: flex; align-items: center; gap: 12px; min-height: 30px; }
  .title { flex: 1; min-width: 0; margin: 0; font-size: 15px; font-weight: 500; white-space: nowrap; overflow: hidden; text-overflow: ellipsis;
    animation: swap .32s var(--ease) both; }
  @keyframes swap { from { opacity: 0; transform: translateY(5px); } }
  .kbd { flex: none; font: inherit; font-size: 13px; color: var(--keycap-text); background: var(--keycap); border: 0; border-radius: 8px; padding: 5px 10px; cursor: pointer; }
  .kbd:hover { filter: brightness(.97); }
  .sum { margin: 6px 0 2px; color: var(--text2); font-size: 13.5px; line-height: 1.45; max-height: 60px; overflow: hidden; display: -webkit-box; -webkit-line-clamp: 3; -webkit-box-orient: vertical; }
  .track { position: relative; height: 6px; margin-top: 14px; border-radius: 3px; background: rgba(74,54,40,.08); overflow: hidden; }
  .fill { position: absolute; inset: 0; transform-origin: 0 50%; border-radius: 3px; overflow: hidden;
    background: linear-gradient(90deg, #B85E37, #D2906C); transition: transform .9s var(--ease); }
  .flow { position: absolute; inset: 0 -100% 0 -100%;
    background: linear-gradient(90deg, rgba(255,255,255,0) 0%, rgba(255,255,255,.28) 12%, rgba(255,255,255,0) 24%, rgba(255,255,255,0) 50%, rgba(255,255,255,.28) 62%, rgba(255,255,255,0) 74%);
    opacity: 0; }
  .run .flow { opacity: 1; animation: flow 2.4s linear infinite; }
  @keyframes flow { from { transform: translateX(0); } to { transform: translateX(50%); } }
  .ok .fill { background: linear-gradient(90deg, #C3653C, #D2906C); }
  .err .fill { background: linear-gradient(90deg, #C8553D, #D98670); }
  .warn .fill { background: linear-gradient(90deg, #D89B3A, #E3B56B); }
  @media (prefers-reduced-motion: reduce) { .title { animation: none; } .run .flow { animation: none; opacity: 0; } }
</style>
