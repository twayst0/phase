<script lang="ts">
  // phase 1.4 settings → "Second brain": where the notes are, what is in them, who may read them.
  import { S } from '../lib/store.svelte';
  import Icon from './Icon.svelte';
  import { onMount } from 'svelte';
  onMount(() => S.send({ type: 'brain' }));
  let other = $state('');
  let b = $derived(S.brain);
  let share = $derived((S.settings['brain.share'] ?? true) !== false);
  // (a vault that is not in Obsidian's list any more is still shown when it is the chosen one)
  let vaults = $derived(!b ? [] : b.own || b.vaults.some(v => v.path === b.folder) ? b.vaults : [{ name: b.folder.split(/[\\/]/).filter(Boolean).pop() || b.folder, path: b.folder }, ...b.vaults]);
  const use = (folder: string) => { S.send({ type: 'brain_use', folder }); other = ''; };
  const n = (k: 'br_notes' | 'br_memory' | 'br_always', v: number) => S.tr(k).replace('{n}', String(v));
  let examples = $derived(S.lang === 'tr'
    ? ['şunu aklında tut: kardeşimin doğum günü 14 Mayıs', 'bundan sonra hep kısa cevap ver', 'not al: ışıkları değiştir', 'bunu notlarıma ekle (seçili yer ya da sayfa)', 'kardeşim hakkında ne biliyorsun', 'notlarımda makarna ara', 'son notu sil']
    : ['remember that my sister’s birthday is 14 May', 'from now on, answer me in short sentences', 'note: change the light bulbs', 'note this (what is selected, or the page)', 'what do you know about my sister', 'search my notes for pasta', 'delete the last note']);
</script>

<div class="bp">
  <p class="why">{S.tr('br_why')}</p>
  <div class="sum">
    {#if b}
      <span><b>{n('br_memory', b.memory)}</b></span><span>{n('br_always', b.always)}</span><span>{n('br_notes', b.notes)}</span>
    {:else}<span>…</span>{/if}
    <button class="b" onclick={() => S.send({ type: 'brain_open' })}><Icon name="note" size={15} />{S.tr('br_open')}</button>
  </div>

  <h4>{S.tr('br_where')}</h4>
  <div class="list" role="radiogroup" aria-label={S.tr('br_where')}>
    <button role="radio" aria-checked={b?.own ?? true} class={{ pl: true, on: b?.own ?? true }} onclick={() => use('')}><i></i><span><b>{S.tr('br_own')}</b></span></button>
    {#each vaults as v (v.path)}
      <button role="radio" aria-checked={b?.folder === v.path} class={{ pl: true, on: b?.folder === v.path }} title={v.path} onclick={() => use(v.path)}><i></i><span><b>{v.name}</b><small>{S.tr('br_vault')}</small></span></button>
    {/each}
  </div>
  <div class="add">
    <input bind:value={other} onkeydown={e => { if (e.key === 'Enter' && !e.isComposing && other.trim()) { e.preventDefault(); use(other.trim()); } }} maxlength="400" placeholder={S.tr('br_other')} aria-label={S.tr('br_other')} spellcheck="false" autocomplete="off" />
    <button class="b go" disabled={other.trim().length < 2} onclick={() => use(other.trim())}>{S.tr('br_use')}</button>
  </div>
  {#if b?.missing}<p class="miss">{S.tr('br_missing')}</p>{/if}
  <p>{S.tr('br_safe')}</p>

  <div class="row">
    <span class="rl">{S.tr('br_share')}</span>
    <button class="tg" role="switch" aria-checked={share} class:on={share} aria-label={S.tr('br_share')} onclick={() => S.setSetting('brain.share', !share)}><i></i></button>
  </div>
  <p>{S.tr('br_share_note')}</p>

  <h4>{S.tr('br_try')}</h4>
  <ul>{#each examples as x (x)}<li>{x}</li>{/each}</ul>
</div>

<style>
  .bp { display: flex; flex-direction: column; gap: 10px; }
  p { margin: 0; font-size: 12.5px; line-height: 1.5; color: var(--text2); }
  .why { font-size: 13px; }
  .miss { color: var(--danger); }
  .sum { display: flex; flex-wrap: wrap; align-items: center; gap: 6px 14px; padding: 10px 10px 10px 16px; border-radius: 16px; background: var(--field); border: 1px solid var(--hair); font-size: 13px; color: var(--text2); font-variant-numeric: tabular-nums; }
  .sum b { font-weight: 500; color: var(--text); }
  .sum .b { margin-left: auto; }
  h4 { margin: 4px 0 0; padding-top: 12px; border-top: 1px solid var(--hair); font-size: 13.5px; font-weight: 500; }
  .list { display: flex; flex-direction: column; gap: 6px; }
  .pl { display: flex; align-items: center; gap: 11px; min-height: 40px; padding: 6px 14px; border-radius: 14px; border: 1px solid var(--hair); background: var(--field); font: inherit; color: var(--text); text-align: left; cursor: pointer; transition: border-color .2s, background .2s; }
  .pl:hover:not(.on) { background: #fff; }
  .pl.on { background: #fff; border-color: rgba(195,101,60,.4); }
  .pl i { flex: none; width: 16px; height: 16px; box-sizing: border-box; border-radius: 50%; border: 1.6px solid #CDBFB4; transition: border .2s var(--ease); }
  .pl.on i { border: 5px solid var(--accent); }
  .pl span { min-width: 0; display: flex; align-items: baseline; gap: 9px; }
  .pl b { font-size: 13.5px; font-weight: 400; white-space: nowrap; overflow: hidden; text-overflow: ellipsis; }
  .pl small { flex: none; font-size: 12px; color: var(--text2); }
  .add { display: grid; grid-template-columns: 1fr auto; gap: 8px; }
  input { min-width: 0; height: 36px; box-sizing: border-box; border-radius: 18px; border: 1px solid var(--hair); background: #fff; padding: 0 14px; font: inherit; font-size: 13px; color: var(--text); outline: 0; transition: border-color .2s, box-shadow .2s; }
  input:focus { border-color: rgba(195,101,60,.35); box-shadow: 0 0 0 3px rgba(195,101,60,.08); }
  input::placeholder { color: var(--placeholder); }
  .b { font: inherit; font-size: 13px; height: 34px; padding: 0 14px; border-radius: 17px; border: 1px solid var(--hair); background: #fff; color: var(--text); cursor: pointer; display: inline-flex; align-items: center; gap: 7px; flex: none; transition: background .2s, transform .15s var(--ease); }
  .b:hover:not(:disabled) { background: #FBF7F3; }
  .b:active:not(:disabled) { transform: scale(.97); }
  .b:disabled { opacity: .45; cursor: default; }
  .b :global(.ic) { color: var(--accent); }
  .b.go { height: 36px; border-radius: 18px; }
  .row { display: flex; align-items: center; gap: 12px; min-height: 40px; padding-top: 10px; border-top: 1px solid var(--hair); }
  .rl { flex: 1; font-size: 13.5px; }
  .tg { width: 42px; height: 25px; border-radius: 13px; border: 0; background: #DDD3CB; position: relative; cursor: pointer; flex: none; transition: background .3s var(--ease); }
  .tg i { position: absolute; top: 3px; left: 3px; width: 19px; height: 19px; border-radius: 50%; background: #fff; box-shadow: 0 1px 3px rgba(0,0,0,.18); transition: transform .3s cubic-bezier(.3,1.2,.5,1); }
  .tg.on { background: var(--accent); }
  .tg.on i { transform: translateX(17px); }
  ul { margin: 0; padding: 0; list-style: none; display: flex; flex-direction: column; gap: 5px; }
  li { font-size: 12.5px; line-height: 1.45; color: var(--text); }
  @media (prefers-reduced-motion: reduce) { .tg i { transition-duration: .05s; } }
</style>
