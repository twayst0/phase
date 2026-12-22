<script lang="ts">
  import { S } from '../lib/store.svelte';
  import Sheet from './Sheet.svelte';
  import Icon from './Icon.svelte';
  import { prettyModel } from '../lib/i18n';
</script>

<Sheet open={S.menu === 'connector'} width={300} align="end" offset={92} label="agent menu">
  <div class="mn unfold-content" role="menu">
    <div class="cap">{S.tr('pick_agent')}</div>
    {#each S.connectors as c (c.id)}
      <button class="it" class:sel={c.id === S.connector} role="menuitemradio" aria-checked={c.id === S.connector} onclick={() => S.selectConnector(c.id)}>
        <span class="av" class:ok={c.available}></span>
        <span class="tx"><b>{c.label}</b><small>{!c.available ? S.tr('not_installed') : c.id === S.connector && c.model ? (S.models[c.id]?.list.find(m => m.id === c.model)?.label || prettyModel(c.model)) : S.tr('available')}</small></span>
        {#if c.id === S.connector}<Icon name="check" size={16} />{/if}
      </button>
    {/each}
    <div class="sep"></div>
    <button class="it" role="menuitem" onclick={() => { S.menu = null; S.connectAntigravity(); }}>
      <span class="ico"><Icon name="plug" size={16} /></span><span class="tx"><b>{S.tr('connect_antigravity')}</b></span>
    </button>
    <button class="it" role="menuitem" onclick={() => S.openSettings('agent')}>
      <span class="ico"><Icon name="bot" size={16} /></span><span class="tx"><b>{S.tr('agent_settings')}</b></span>
    </button>
    <button class="it" role="menuitem" onclick={() => S.openSettings('general')}>
      <span class="ico"><Icon name="gear" size={16} /></span><span class="tx"><b>{S.tr('settings')}</b></span>
    </button>
  </div>
</Sheet>

<style>
  .mn { padding: 8px; }
  .cap { padding: 6px 10px 6px; font-size: 12px; color: var(--text2); }
  .it { width: 100%; display: flex; align-items: center; gap: 10px; padding: 8px 10px; border: 0; background: none; border-radius: 12px; font: inherit; color: var(--text); cursor: pointer; text-align: left; transition: background .15s; }
  .it:hover { background: rgba(74,54,40,.05); }
  .it.sel { background: rgba(195,101,60,.07); }
  .it :global(.ic) { color: var(--accent); }
  .av { width: 8px; height: 8px; border-radius: 50%; background: #C9BDB4; flex: none; margin: 0 4px; }
  .av.ok { background: var(--accent); box-shadow: 0 0 0 3px rgba(195,101,60,.14); }
  .ico { width: 16px; display: grid; place-items: center; color: var(--text2); }
  .ico :global(.ic) { color: var(--text2); }
  .tx { flex: 1; min-width: 0; display: flex; flex-direction: column; gap: 1px; }
  .tx b { font-weight: 500; font-size: 14px; }
  .tx small { font-size: 12px; color: var(--text2); white-space: nowrap; overflow: hidden; text-overflow: ellipsis; }
  .sep { height: 1px; background: var(--hair); margin: 6px 8px; }
</style>
