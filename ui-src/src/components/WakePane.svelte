<script lang="ts">
  // Settings → Ses → "Hey …" (v1.5): the name phase answers to while it is not listening, a way to
  // teach it how you say it, and — in plain words — what the open microphone means.
  import { S } from '../lib/store.svelte';
  import Icon from './Icon.svelte';
  let on = $derived(S.settings['voice.wake'] === true);
  let local = $derived(S.settings['voice.engine'] === 'whisper');
  let saved = $derived(String(S.settings['voice.wake_name'] || 'phase'));
  let name = $state('');
  let typing = $state(false);
  $effect(() => { if (!typing) name = saved; });
  function save() {
    typing = false;
    if (name.trim() && name.trim() !== saved) S.setWakeName(name);
    else name = saved;
  }
  const key = (e: KeyboardEvent) => {
    if (e.key === 'Enter' && !e.isComposing) { e.preventDefault(); (e.currentTarget as HTMLInputElement).blur(); }
    else if (e.key === 'Escape') { e.stopPropagation(); name = saved; (e.currentTarget as HTMLInputElement).blur(); }
  };
  $effect(() => () => { if (S.teaching === 'listen') S.endTeach(null); });
</script>

<div class="wk" class:on={on && !local}>
  <div class="top">
    <span class="t"><b>{S.tr('wk_title', { name: saved })}</b><span>{S.tr('wk_sub')}</span></span>
    <button class="tg" role="switch" aria-checked={on && !local} class:on={on && !local} disabled={local} aria-label={S.tr('wk_title', { name: saved })}
            onclick={() => S.setSetting('voice.wake', !on)}><i></i></button>
  </div>
  <div class="name">
    <label class="f"><span>Hey</span>
      <input bind:value={name} onfocus={() => (typing = true)} onblur={save} onkeydown={key} maxlength="24" spellcheck="false" autocomplete="off"
             placeholder="phase" aria-label={S.tr('wk_name')} />
    </label>
    <button class="b" class:live={S.teaching === 'listen'} disabled={local} onclick={() => S.teach()}>
      <Icon name="mic" size={15} />{S.tr(S.teaching === 'listen' ? 'wk_say' : 'wk_teach', { name: saved })}
    </button>
  </div>
  <p class="note" aria-live="polite">
    {#if local}{S.tr('wk_local')}
    {:else if S.teaching === 'heard'}{S.tr('wk_heard', { text: S.taughtAs })}
    {:else if S.teaching === 'missed'}{S.tr('wk_missed')}
    {:else if on && S.wakeTrouble}{S.tr('wk_trouble')}
    {:else}{S.tr('wk_note', { name: saved })}{/if}
  </p>
</div>

<style>
  .wk { margin: 2px 0 8px; padding: 14px 14px 12px; border-radius: 18px; background: var(--field); border: 1px solid var(--hair); transition: border-color .3s; }
  .wk.on { border-color: rgba(195,101,60,.32); }
  .top { display: flex; align-items: center; gap: 12px; }
  .t { flex: 1; min-width: 0; display: flex; flex-direction: column; gap: 2px; }
  .t b { font-weight: 500; font-size: 14.5px; }
  .t span { font-size: 12.5px; color: var(--text2); }
  .name { display: flex; gap: 8px; margin-top: 12px; }
  .f { flex: 1; min-width: 0; height: 38px; box-sizing: border-box; display: flex; align-items: center; gap: 7px; padding: 0 14px; border-radius: 19px; border: 1px solid var(--hair); background: #fff;
    font-size: 14px; cursor: text; transition: border-color .2s, box-shadow .2s; }
  .f:focus-within { border-color: rgba(195,101,60,.35); box-shadow: 0 0 0 3px rgba(195,101,60,.08); }
  .f span { color: var(--text2); }
  input { flex: 1; min-width: 0; border: 0; outline: 0; background: none; font: inherit; color: var(--text); }
  input::placeholder { color: var(--placeholder); }
  .b { font: inherit; font-size: 13.5px; height: 38px; padding: 0 15px 0 12px; border-radius: 19px; border: 1px solid var(--hair); background: #fff; color: var(--text); cursor: pointer; display: inline-flex; align-items: center; gap: 7px;
    white-space: nowrap; transition: background .2s, border-color .2s, color .2s, transform .15s var(--ease); }
  .b :global(.ic) { color: var(--accent); }
  .b:hover:not(:disabled) { background: #FBF6F2; }
  .b:active:not(:disabled) { transform: scale(.97); }
  .b:disabled { opacity: .5; cursor: default; }
  .b.live { background: var(--accent); border-color: transparent; color: #fff; }
  .b.live :global(.ic) { color: #fff; animation: soft 1.2s ease-in-out infinite; }
  @keyframes soft { 50% { opacity: .45; } }
  .note { margin: 10px 2px 0; font-size: 12.5px; line-height: 1.5; color: var(--text2); min-height: 2.9em; }
  .tg { width: 42px; height: 25px; border-radius: 13px; border: 0; background: #DDD3CB; position: relative; cursor: pointer; flex: none; transition: background .3s var(--ease); }
  .tg i { position: absolute; top: 3px; left: 3px; width: 19px; height: 19px; border-radius: 50%; background: #fff; box-shadow: 0 1px 3px rgba(0,0,0,.18); transition: transform .3s cubic-bezier(.3,1.2,.5,1); }
  .tg.on { background: var(--accent); }
  .tg.on i { transform: translateX(17px); }
  .tg:disabled { opacity: .5; cursor: default; }
  @media (prefers-reduced-motion: reduce) { .b.live :global(.ic) { animation: none; } }
</style>
