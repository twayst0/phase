<script lang="ts">
  // v1.2 settings → "Canlı": what the agent is thinking and doing right now — the task, each
  // thinking step of the model with its time, every look at the screen and every action.
  import { S } from '../lib/store.svelte';
  import Icon from './Icon.svelte';
  let list: HTMLDivElement | undefined = $state();
  $effect(() => {
    void S.steps.length;
    if (list) requestAnimationFrame(() => list && list.scrollTo({ top: list.scrollHeight, behavior: 'smooth' }));
  });
  const on = (k: string, d: boolean) => (S.settings[k] ?? d) !== false;
  let status = $derived(S.busy ? (S.ask ? S.tr('live_asking') : S.tr('live_working')) : S.tr('live_idle'));
</script>

<div class="lp">
  <div class="now" class:busy={S.busy}>
    <span class="dot" aria-hidden="true"></span>
    <div class="nt">
      <b>{status}</b>
      <span>{S.busy ? S.title : S.result?.text || S.tr('live_empty')}</span>
    </div>
    {#if S.thumb}<img src={S.thumb} alt="" draggable="false" />{/if}
  </div>
  <div class="feed" bind:this={list} aria-live="polite">
    {#each S.steps.slice(-40) as s (s.n)}
      <div class="it k-{s.kind} s-{s.status}">
        <span class="ic"><Icon name={s.kind} size={14} /></span>
        <span class="lb" title={s.label}>{s.label}</span>
        {#if s.ms != null}<span class="ms">{s.ms < 1000 ? `${s.ms} ms` : `${(s.ms / 1000).toFixed(1)} s`}</span>{/if}
        {#if s.status === 'live'}<i class="live"></i>{/if}
      </div>
    {:else}
      <p class="ph">{S.tr('live_none')}</p>
    {/each}
  </div>
  <div class="row">
    <span class="rl">{S.tr('s_live')}</span>
    <button class="tg" role="switch" aria-checked={on('ui.live', false)} class:on={on('ui.live', false)} aria-label={S.tr('s_live')}
            onclick={() => S.setSetting('ui.live', !on('ui.live', false))}><i></i></button>
  </div>
  <div class="row">
    <span class="rl">{S.tr('s_deaf_hides')}</span>
    <button class="tg" role="switch" aria-checked={on('voice.deaf_hides', true)} class:on={on('voice.deaf_hides', true)} aria-label={S.tr('s_deaf_hides')}
            onclick={() => S.setSetting('voice.deaf_hides', !on('voice.deaf_hides', true))}><i></i></button>
  </div>
  <button class="open" onclick={() => { S.menu = null; S.panel = true; }}><Icon name="eye" size={15} />{S.tr('live_open')}</button>
</div>

<style>
  .lp { display: flex; flex-direction: column; gap: 10px; }
  .now { display: flex; align-items: center; gap: 12px; padding: 12px 14px; border-radius: 16px; background: var(--field); border: 1px solid var(--hair); }
  .dot { width: 9px; height: 9px; border-radius: 50%; background: #CBBFB5; flex: none; transition: background .3s; }
  .now.busy .dot { background: var(--accent); animation: breathe 1.6s ease-in-out infinite; }
  @keyframes breathe { 0%,100% { box-shadow: 0 0 0 0 rgba(195,101,60,.35); } 50% { box-shadow: 0 0 0 6px rgba(195,101,60,0); } }
  .nt { flex: 1; min-width: 0; display: flex; flex-direction: column; gap: 2px; }
  .nt b { font-weight: 500; font-size: 13.5px; }
  .nt span { font-size: 12.5px; color: var(--text2); white-space: nowrap; overflow: hidden; text-overflow: ellipsis; }
  .now img { width: 92px; height: 52px; object-fit: cover; border-radius: 8px; border: 1px solid var(--hair); flex: none; animation: fadein .3s var(--ease) both; }
  @keyframes fadein { from { opacity: 0; } }
  .feed { height: 142px; overflow-y: auto; padding: 4px 2px; scrollbar-width: thin; -webkit-mask-image: linear-gradient(transparent 0, #000 10px, #000 calc(100% - 10px), transparent); mask-image: linear-gradient(transparent 0, #000 10px, #000 calc(100% - 10px), transparent); }
  .it { display: flex; align-items: center; gap: 9px; padding: 6px 8px; border-radius: 10px; font-size: 13px; animation: rise .32s var(--ease) both; }
  @keyframes rise { from { opacity: 0; transform: translateY(5px); } }
  .ic { color: var(--accent); flex: none; }
  .k-think .ic, .k-look .ic, .k-session .ic { color: var(--text2); }
  .k-think .lb { color: var(--text2); font-style: italic; }
  .lb { flex: 1; min-width: 0; white-space: nowrap; overflow: hidden; text-overflow: ellipsis; }
  .ms { flex: none; color: var(--placeholder); font: 11.5px/1 ui-monospace, Consolas, monospace; }
  .s-fail .lb { color: var(--danger); }
  .live { width: 7px; height: 7px; border-radius: 50%; background: var(--accent); flex: none; animation: livep 1.2s ease-in-out infinite; }
  @keyframes livep { 0%,100% { opacity: .3; transform: scale(.8); } 50% { opacity: 1; transform: none; } }
  .ph { margin: 28px 0 0; text-align: center; color: var(--placeholder); font-size: 13px; }
  .row { display: flex; align-items: center; gap: 12px; min-height: 40px; padding: 2px 2px; border-top: 1px solid var(--hair); }
  .rl { flex: 1; min-width: 0; font-size: 13.5px; line-height: 1.35; }
  .tg { width: 42px; height: 25px; border-radius: 13px; border: 0; background: #DDD3CB; position: relative; cursor: pointer; flex: none; transition: background .3s var(--ease); }
  .tg i { position: absolute; top: 3px; left: 3px; width: 19px; height: 19px; border-radius: 50%; background: #fff; box-shadow: 0 1px 3px rgba(0,0,0,.18); transition: transform .3s cubic-bezier(.3,1.2,.5,1); }
  .tg.on { background: var(--accent); }
  .tg.on i { transform: translateX(17px); }
  .open { align-self: flex-start; display: inline-flex; align-items: center; gap: 7px; height: 32px; padding: 0 14px; border-radius: 16px; border: 1px solid var(--hair);
    background: #fff; font: inherit; font-size: 13px; color: var(--text); cursor: pointer; transition: transform .2s var(--ease), box-shadow .2s; }
  .open:hover { transform: translateY(-1px); box-shadow: 0 3px 10px rgba(70,50,36,.10); }
  .open :global(.ic) { color: var(--accent); }
  @media (prefers-reduced-motion: reduce) { .it, .now img { animation: none; } .now.busy .dot, .live { animation: none; } }
</style>
