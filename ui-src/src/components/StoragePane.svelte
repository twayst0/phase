<script lang="ts">
  // v1.3 settings → "Temizlik": what phase's tasks left in Antigravity's folder, how long it is
  // kept, and "clean now". Only conversations phase opened itself are ever counted or deleted.
  import { S } from '../lib/store.svelte';
  import Icon from './Icon.svelte';
  let sure = $state(false);
  const DAYS = ['1', '3', '7', '30', '0'];
  let keep = $derived(String(S.settings['data.keep_days'] ?? '3'));
  const mb = (b: number) => (b >= 1e9 ? `${(b / 1e9).toFixed(1)} GB` : b >= 1e6 ? `${Math.round(b / 1e6)} MB` : `${Math.ceil(b / 1e3)} KB`);
  const label = (d: string) => (d === '0' ? S.tr('stg_never') : S.tr('stg_days').replace('{n}', d));
  $effect(() => { S.loadStorage(); });
</script>

<div class="sp">
  <div class="sum">
    <span class="big">{S.storage ? mb(S.storage.bytes) : '…'}</span>
    <span class="sub">{S.storage ? S.tr('stg_count').replace('{n}', String(S.storage.conversations)) : S.tr('stg_reading')}</span>
  </div>
  <p class="why">{S.tr('stg_why')}</p>
  <div class="row">
    <span class="rl">{S.tr('stg_auto')}</span>
    <div class="seg" role="radiogroup" aria-label={S.tr('stg_auto')}>
      {#each DAYS as d (d)}
        <button role="radio" aria-checked={keep === d} class={{ on: keep === d }} onclick={() => S.setSetting('data.keep_days', d)}>{label(d)}</button>
      {/each}
    </div>
  </div>
  <div class="act">
    {#if sure}
      <span class="ask">{S.tr('stg_sure')}</span>
      <button class="b" onclick={() => (sure = false)}>{S.tr('stg_cancel')}</button>
      <button class="b del" onclick={() => { sure = false; S.cleanStorage(); }}>{S.tr('stg_delete')}</button>
    {:else}
      <button class="b" disabled={!S.storage || S.cleaning || S.storage.bytes === 0} onclick={() => (sure = true)}><Icon name="trash" size={15} />{S.cleaning ? S.tr('stg_cleaning') : S.tr('stg_now')}</button>
      {#if S.storage?.removed && !S.cleaning}
        <span class="done"><Icon name="check" size={14} />{S.tr('stg_done').replace('{n}', String(S.storage.removed.conversations)).replace('{mb}', mb(S.storage.removed.bytes))}</span>
      {/if}
    {/if}
  </div>
  <p class="note">{S.tr('stg_note')}</p>
</div>

<style>
  .sp { display: flex; flex-direction: column; gap: 12px; }
  .sum { display: flex; align-items: baseline; gap: 10px; padding: 14px 16px; border-radius: 16px; background: var(--field); border: 1px solid var(--hair); }
  .big { font-size: 26px; font-weight: 500; font-variant-numeric: tabular-nums; }
  .sub { font-size: 13px; color: var(--text2); }
  p { margin: 0; font-size: 13px; line-height: 1.5; color: var(--text2); }
  .row { display: flex; flex-wrap: wrap; align-items: center; gap: 8px 12px; padding-top: 12px; border-top: 1px solid var(--hair); }
  .rl { flex: 1 1 100%; font-size: 13.5px; }
  .seg { display: flex; background: var(--field); border: 1px solid var(--hair); border-radius: 17px; padding: 2px; }
  .seg button { font: inherit; font-size: 12.5px; height: 28px; padding: 0 12px; border: 0; background: none; border-radius: 14px; color: var(--text2); cursor: pointer; white-space: nowrap;
    transition: background .25s var(--ease), color .2s, box-shadow .25s; }
  .seg button:hover:not(.on) { color: var(--text); }
  .seg button.on { background: #fff; color: var(--text); box-shadow: 0 1px 4px rgba(70,50,36,.14); }
  .act { display: flex; align-items: center; gap: 10px; min-height: 40px; padding-top: 12px; border-top: 1px solid var(--hair); }
  .ask { flex: 1; font-size: 13.5px; line-height: 1.35; }
  .b { font: inherit; font-size: 13.5px; height: 34px; padding: 0 15px; border-radius: 17px; border: 1px solid var(--hair); background: #fff; color: var(--text); cursor: pointer; display: inline-flex; align-items: center; gap: 7px; flex: none;
    transition: background .2s, transform .15s var(--ease); }
  .b:hover:not(:disabled) { background: #FBF7F3; }
  .b:active:not(:disabled) { transform: scale(.97); }
  .b:disabled { opacity: .5; cursor: default; }
  .b :global(.ic) { color: var(--accent); }
  .b.del { background: var(--danger); border-color: transparent; color: #fff; }
  .b.del:hover { background: #B54A34; }
  .done { display: inline-flex; align-items: center; gap: 6px; font-size: 13px; color: var(--ok-ink); }
  .note { font-size: 12.5px; }
</style>
