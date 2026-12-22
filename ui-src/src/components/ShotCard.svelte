<script lang="ts">
  // The screenshot phase has just taken (v1.5): a small preview to open it or its folder from.
  import { S, type Shot } from '../lib/store.svelte';
  import Sheet from './Sheet.svelte';
  import Icon from './Icon.svelte';
  let last = $state<Shot | null>(null); // stays while the card folds away
  $effect(() => { if (S.shot) last = S.shot; });
</script>

<Sheet open={!!S.shot} width={400} label="shot">
  {#if last}
    <!-- svelte-ignore a11y_no_static_element_interactions -->
    <div class="sc unfold-content" onpointerenter={() => S.keepShot(true)} onpointerleave={() => S.keepShot(false)}>
      <button class="pic" onclick={() => S.openShot('file')} title={S.tr('shot_open')} aria-label={S.tr('shot_open')}><img src={last.thumb} alt="" draggable="false" /></button>
      <div class="tx">
        <b>{S.tr(last.of ? 'shot_window' : 'shot_taken')}</b>
        <span title={last.path}>{last.copied ? S.tr('shot_copied') : last.name}</span>
        <div class="bt">
          <button onclick={() => S.openShot('file')}>{S.tr('shot_open')}</button>
          <button onclick={() => S.openShot('folder')}>{S.tr('shot_folder')}</button>
        </div>
      </div>
      <button class="x" onclick={() => (S.shot = null)} aria-label="close"><Icon name="x" size={14} /></button>
    </div>
  {/if}
</Sheet>

<style>
  .sc { position: relative; display: flex; align-items: center; gap: 14px; padding: 12px; }
  button { font: inherit; border: 0; background: none; padding: 0; color: inherit; cursor: pointer; }
  .pic { flex: none; width: 148px; height: 86px; border-radius: 12px; overflow: hidden; background: var(--field); border: 1px solid var(--hair); display: grid; place-items: center; }
  .pic img { max-width: 100%; max-height: 100%; display: block; transition: transform .35s var(--ease); }
  .pic:hover img { transform: scale(1.04); }
  .tx { flex: 1; min-width: 0; display: flex; flex-direction: column; gap: 3px; padding-right: 22px; }
  .tx b { font-weight: 500; font-size: 14.5px; }
  .tx span { font-size: 12.5px; color: var(--text2); line-height: 1.4; }
  .bt { display: flex; gap: 6px; margin-top: 8px; }
  .bt button { height: 29px; padding: 0 12px; border-radius: 15px; font-size: 12.5px; background: var(--field); border: 1px solid var(--hair); transition: background .2s, transform .15s var(--ease); white-space: nowrap; }
  .bt button:hover { background: #F8F4F0; }
  .bt button:active { transform: scale(.97); }
  .x { position: absolute; top: 8px; right: 8px; width: 26px; height: 26px; border-radius: 50%; color: var(--text2); display: grid; place-items: center; }
  .x:hover { background: rgba(74,54,40,.07); }
</style>
