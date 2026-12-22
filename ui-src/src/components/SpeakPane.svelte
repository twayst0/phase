<script lang="ts">
  // Settings → Ses → spoken answers (v1.7): on / off, which voice, and hearing it once.
  import { S } from '../lib/store.svelte';
  import Icon from './Icon.svelte';
  let how = $derived(String(S.settings['voice.speak'] || 'natural'));
  let on = $derived(how !== 'off');
  let last = $state('natural');
  $effect(() => { if (how !== 'off') last = how; });
  const flip = () => { if (on) S.quiet(); S.setSetting('voice.speak', on ? 'off' : last); };
  const pick = (v: string) => { if (v !== how) { S.quiet(); S.setSetting('voice.speak', v); } };
</script>

<div class="sp" class:on>
  <div class="top">
    <span class="t"><b>{S.tr('sp_title')}</b><span>{S.tr('sp_sub')}</span></span>
    <button class="tg" role="switch" aria-checked={on} class:on aria-label={S.tr('sp_title')} onclick={flip}><i></i></button>
  </div>
  {#if on}
    <div class="line">
      <div class="seg" role="radiogroup" aria-label={S.tr('sp_voice')}>
        <button role="radio" aria-checked={how === 'natural'} class:on={how === 'natural'} onclick={() => pick('natural')}>{S.tr('sp_natural')}</button>
        <button role="radio" aria-checked={how === 'local'} class:on={how === 'local'} onclick={() => pick('local')}>{S.tr('sp_local')}</button>
      </div>
      <button class="b" class:live={S.speaking} onclick={() => (S.speaking ? S.quiet() : S.speak(S.tr('sp_sample')))}>
        <Icon name="speaker" size={15} />{S.tr(S.speaking ? 'sp_stop' : 'sp_try')}
      </button>
    </div>
    <p class="note" aria-live="polite">
      {#if S.voiceNote === 'none'}{S.tr('sp_none')}
      {:else if S.voiceNote === 'fallback' && how === 'natural'}{S.tr('sp_fallback', { voice: S.voiceName })}
      {:else}{S.tr(how === 'natural' ? 'sp_note_natural' : 'sp_note_local')}{/if}
    </p>
  {/if}
</div>

<style>
  .sp { margin: 2px 0 8px; padding: 14px 14px 12px; border-radius: 18px; background: var(--field); border: 1px solid var(--hair); transition: border-color .3s; }
  .sp.on { border-color: rgba(195,101,60,.32); }
  .top { display: flex; align-items: center; gap: 12px; }
  .t { flex: 1; min-width: 0; display: flex; flex-direction: column; gap: 2px; }
  .t b { font-weight: 500; font-size: 14.5px; }
  .t span { font-size: 12.5px; color: var(--text2); }
  .line { display: flex; align-items: center; justify-content: space-between; gap: 8px; margin-top: 12px; }
  .seg { display: flex; background: #fff; border: 1px solid var(--hair); border-radius: 19px; padding: 3px; }
  .seg button { font: inherit; font-size: 12.5px; height: 30px; padding: 0 12px; border: 0; background: none; border-radius: 15px; color: var(--text2); cursor: pointer; white-space: nowrap;
    transition: background .25s var(--ease), color .2s; }
  .seg button:hover:not(.on) { color: var(--text); }
  .seg button.on { background: rgba(195,101,60,.12); color: var(--text); }
  .b { font: inherit; font-size: 13.5px; height: 38px; padding: 0 15px 0 12px; border-radius: 19px; border: 1px solid var(--hair); background: #fff; color: var(--text); cursor: pointer; display: inline-flex; align-items: center; gap: 7px;
    white-space: nowrap; transition: background .2s, border-color .2s, color .2s, transform .15s var(--ease); }
  .b :global(.ic) { color: var(--accent); }
  .b:hover { background: #FBF6F2; }
  .b:active { transform: scale(.97); }
  .b.live { background: var(--accent); border-color: transparent; color: #fff; }
  .b.live :global(.ic) { color: #fff; }
  .note { margin: 10px 2px 0; font-size: 12.5px; line-height: 1.5; color: var(--text2); }
  .tg { width: 42px; height: 25px; border-radius: 13px; border: 0; background: #DDD3CB; position: relative; cursor: pointer; flex: none; transition: background .3s var(--ease); }
  .tg i { position: absolute; top: 3px; left: 3px; width: 19px; height: 19px; border-radius: 50%; background: #fff; box-shadow: 0 1px 3px rgba(0,0,0,.18); transition: transform .3s cubic-bezier(.3,1.2,.5,1); }
  .tg.on { background: var(--accent); }
  .tg.on i { transform: translateX(17px); }
</style>
