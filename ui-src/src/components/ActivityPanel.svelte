<script lang="ts">
  import { S } from '../lib/store.svelte';
  import Sheet from './Sheet.svelte';
  import Icon from './Icon.svelte';
  let list: HTMLDivElement | undefined = $state();
  let stick = true;
  $effect(() => {
    void S.steps.length;
    void S.agentText;
    if (list && stick) requestAnimationFrame(() => list && list.scrollTo({ top: list.scrollHeight }));
  });
  function onScroll() { if (list) stick = list.scrollHeight - list.scrollTop - list.clientHeight < 40; }
  let elapsed = $derived(S.result ? S.result.ms : 0);
</script>

<Sheet open={S.panel} width={440} label="activity">
  <div class="ap unfold-content">
    <header>
      <span class="win"><Icon name="app" size={15} /><span>{S.thumbWin || '—'}</span></span>
      <span class="count">{S.steps.length} {S.tr('steps')}{#if elapsed} · {(elapsed / 1000).toFixed(1)} s{/if}</span>
      <button class="x" onclick={() => S.takeShot()} title={S.tr('shot_button')} aria-label={S.tr('shot_button')}><Icon name="camera" size={16} /></button>
      <button class="x" onclick={() => (S.panel = false)} aria-label={S.tr('hide_steps')}><Icon name="chev" size={16} /></button>
    </header>
    <div class="thumb">
      {#if S.thumb}
        <img src={S.thumb} alt="" draggable="false" />
        {#if S.pt}
          <span class="pt" style="left:{(S.pt[0] * 100).toFixed(2)}%; top:{(S.pt[1] * 100).toFixed(2)}%"></span>
        {/if}
      {:else}
        <span class="ph">{S.tr('no_screen')}</span>
      {/if}
    </div>
    <div class="steps" bind:this={list} onscroll={onScroll}>
      {#each S.steps as s (s.n)}
        <div class="step s-{s.status}" style="--d:{Math.min(6, Math.max(0, S.steps.length - s.n)) * 0}ms">
          <span class="ic"><Icon name={s.kind} size={15} /></span>
          <span class="lb" title={s.note || s.label}>{s.label}</span>
          <span class="ms">{s.ms != null ? `${s.ms} ms` : ''}</span>
          <span class="st">{#if s.status === 'live'}<i class="live"></i>{:else if s.status === 'ok'}<Icon name="check" size={14} />{:else if s.status === 'fail'}<Icon name="x" size={14} />{:else}–{/if}</span>
        </div>
      {/each}
      {#if S.agentText}
        <p class="agent">{S.agentText}</p>
      {/if}
    </div>
  </div>
</Sheet>

<style>
  .ap { display: flex; flex-direction: column; max-height: 440px; }
  header { display: flex; align-items: center; gap: 6px; padding: 14px 14px 10px 18px; font-size: 13px; color: var(--text2); }
  .win { flex: 1; min-width: 0; display: flex; align-items: center; gap: 6px; color: var(--text); }
  .win span { white-space: nowrap; overflow: hidden; text-overflow: ellipsis; }
  .count { flex: none; font-variant-numeric: tabular-nums; }
  .x { width: 28px; height: 28px; border-radius: 50%; border: 0; background: none; color: var(--text2); display: grid; place-items: center; cursor: pointer; }
  .x:hover { background: rgba(74,54,40,.06); }
  .thumb { position: relative; margin: 0 16px; height: 148px; border-radius: 12px; overflow: hidden; background: var(--field); border: 1px solid var(--hair); display: grid; place-items: center; flex: none; }
  .thumb img { width: 100%; height: 100%; object-fit: contain; display: block; animation: fadein .35s var(--ease) both; }
  @keyframes fadein { from { opacity: 0; } }
  .ph { color: var(--placeholder); font-size: 13px; }
  .pt { position: absolute; width: 10px; height: 10px; margin: -5px 0 0 -5px; border-radius: 50%; background: var(--accent); box-shadow: 0 0 0 3px rgba(255,251,246,.9), 0 0 0 7px rgba(195,101,60,.25); transition: left .35s var(--ease), top .35s var(--ease); }
  .steps { overflow-y: auto; padding: 10px 10px 14px; min-height: 40px; scrollbar-width: thin; -webkit-mask-image: linear-gradient(transparent 0, #000 12px); mask-image: linear-gradient(transparent 0, #000 12px); }
  .step { display: flex; align-items: center; gap: 10px; padding: 7px 8px; border-radius: 10px; font-size: 13.5px; animation: cascade .38s var(--ease) both; }
  .step:hover { background: rgba(74,54,40,.035); }
  @keyframes cascade { from { opacity: 0; transform: translateY(6px); } }
  .ic { color: var(--accent); flex: none; }
  .lb { flex: 1; min-width: 0; white-space: nowrap; overflow: hidden; text-overflow: ellipsis; }
  .ms { flex: none; color: var(--placeholder); font: 12px/1 ui-monospace, Consolas, monospace; }
  .st { flex: none; width: 16px; display: grid; place-items: center; color: var(--ok-ink); }
  .s-fail .st { color: var(--danger); }
  .s-fail .lb { color: var(--danger); }
  .s-skip { opacity: .55; }
  .live { width: 7px; height: 7px; border-radius: 50%; background: var(--accent); animation: livep 1.2s ease-in-out infinite; }
  @keyframes livep { 0%,100% { opacity: .3; transform: scale(.8); } 50% { opacity: 1; transform: none; } }
  .agent { margin: 8px 8px 0; padding: 10px 12px; border-radius: 12px; background: var(--field); color: var(--text2); font-size: 13px; line-height: 1.5; white-space: pre-wrap; max-height: 140px; overflow: hidden; }
  @media (prefers-reduced-motion: reduce) { .step, .thumb img { animation: none; } .live { animation: none; opacity: 1; } }
</style>
