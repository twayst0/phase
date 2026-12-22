<script lang="ts">
  // Cards that need the user: confirmation, the agent's question, first-run connect, voice setup.
  import { S } from '../lib/store.svelte';
  import Sheet from './Sheet.svelte';
  import Icon from './Icon.svelte';

  let answer = $state('');
  let answerBox: HTMLInputElement | undefined = $state();
  $effect(() => { if (S.ask && !S.askSpoken) setTimeout(() => answerBox?.focus(), 420); });
  function sendAnswer() { const v = answer.trim(); if (!v) return; S.answer(v); answer = ''; }
  let mb = $derived(Math.round(S.voice.size_mb || 198));
  let vstate = $derived(S.voice.state);
</script>

<!-- first run: connect Antigravity -->
<Sheet open={S.connect !== 'hidden' && !S.busy} width={440} label="connect">
  <div class="nc unfold-content">
    <div class="hd"><span class="badge"><Icon name="plug" size={16} /></span><b>{S.tr('connect_title')}</b></div>
    {#if S.connect === 'ok' || S.connect === 'fail'}
      <p class:bad={S.connect === 'fail'}>{S.connectMsg}</p>
      <div class="btns"><button class="b ghost" onclick={() => S.dismissConnect()}>OK</button></div>
    {:else}
      <p>{S.tr('connect_body')}</p>
      <div class="btns">
        <button class="b ghost" onclick={() => S.dismissConnect()}>{S.tr('later')}</button>
        <button class="b main" disabled={S.connect === 'busy'} onclick={() => S.connectAntigravity()}>
          {S.connect === 'busy' ? S.tr('connecting') : S.tr('connect_btn')}
        </button>
      </div>
    {/if}
  </div>
</Sheet>

<!-- voice: one-time download / progress / error -->
<Sheet open={S.voiceCard} width={440} label="voice">
  <div class="nc unfold-content">
    <div class="hd"><span class="badge"><Icon name="mic" size={16} /></span><b>{S.tr('voice_title')}</b></div>
    {#if vstate === 'downloading'}
      <p>{S.tr('voice_downloading')} <span class="dim">({S.voice.stage === 'engine' ? S.tr('voice_engine') : S.tr('voice_model')})</span></p>
      <div class="track"><div class="fill" style="transform: scaleX({((S.voice.pct || 0) / 100).toFixed(4)})"><span class="flow"></span></div></div>
      <div class="btns"><span class="pct">{(S.voice.pct || 0).toFixed(0)}% · {mb} MB</span><button class="b ghost" onclick={() => S.cancelVoice()}>{S.tr('voice_cancel')}</button></div>
    {:else if vstate === 'error'}
      <p class="bad">{S.tr('voice_error')}{S.voice.code === 'cancelled' ? '' : `: ${S.voice.message || S.voice.code || ''}`}</p>
      <div class="btns">
        <button class="b ghost" onclick={() => (S.voiceCard = false)}>{S.tr('voice_not_now')}</button>
        <button class="b main" onclick={() => S.installVoice()}>{S.tr('voice_retry')}</button>
      </div>
    {:else if vstate === 'starting'}
      <p>{S.tr('voice_starting')}</p>
    {:else}
      <p>{S.tr('voice_body', { mb })}</p>
      <div class="btns">
        <button class="b ghost" onclick={() => (S.voiceCard = false)}>{S.tr('voice_not_now')}</button>
        <button class="b main" onclick={() => S.installVoice()}><Icon name="download" size={16} />{S.tr('voice_download')}</button>
      </div>
    {/if}
  </div>
</Sheet>

<!-- the agent asks -->
<!-- (phase 1: with the microphone open the question only runs over the screen and is spoken) -->
<Sheet open={!!S.ask && !S.askSpoken} width={440} label="ask">
  <div class="nc unfold-content">
    <div class="hd"><span class="badge"><Icon name="info" size={16} /></span><b>{S.tr('ask_title')}</b></div>
    <p class="q">{S.ask?.question}</p>
    {#if S.ask?.options?.length}
      <div class="chips" role="group" aria-label={S.tr('ask_title')}>
        {#each S.ask.options as o, i (o)}
          <button class="chip" style="--i:{i}" onclick={() => S.answer(o)}>{o}</button>
        {/each}
      </div>
    {/if}
    <form class="ans" onsubmit={e => { e.preventDefault(); sendAnswer(); }}>
      <input bind:this={answerBox} bind:value={answer} placeholder={S.ask?.options?.length ? S.tr('ask_or') : S.tr('answer_ph')} spellcheck="false" />
      <button class="b main" type="submit" disabled={!answer.trim()}>{S.tr('answer')}</button>
    </form>
  </div>
</Sheet>

<!-- confirmation -->
<Sheet open={!!S.confirm} width={440} tone="warnc" label="confirm">
  <div class="nc unfold-content">
    <div class="hd"><span class="badge warn"><Icon name="shield" size={16} /></span><b>{S.tr('confirm_title')}</b></div>
    <p class="lbl">{S.confirm?.label}</p>
    {#if S.confirm?.reason}<p class="dim">{S.confirm.reason}</p>{/if}
    <div class="btns">
      <button class="b ghost" onclick={() => S.replyConfirm(false)}>{S.tr('deny')}</button>
      <button class="b ghost" onclick={() => S.replyConfirm(true, true)}>{S.tr('always')}</button>
      <button class="b main" onclick={() => S.replyConfirm(true)}>{S.tr('allow')}</button>
    </div>
  </div>
</Sheet>

<style>
  .nc { padding: 18px 20px 16px; }
  .hd { display: flex; align-items: center; gap: 10px; font-size: 15px; }
  .hd b { font-weight: 500; }
  .badge { width: 30px; height: 30px; border-radius: 50%; display: grid; place-items: center; background: #F6E5DB; color: var(--accent); flex: none; }
  .badge.warn { background: #F7EBD5; color: #B07A22; }
  p { margin: 10px 0 0; font-size: 14px; line-height: 1.5; color: var(--text); }
  .dim { color: var(--text2); font-size: 13px; }
  .bad { color: var(--danger); }
  .lbl { font-weight: 500; word-break: break-word; }
  .q { white-space: pre-wrap; }
  .btns { display: flex; align-items: center; justify-content: flex-end; gap: 8px; margin-top: 14px; }
  .pct { margin-right: auto; color: var(--text2); font-size: 13px; font-variant-numeric: tabular-nums; }
  .b { font: inherit; font-size: 14px; height: 36px; padding: 0 16px; border-radius: 18px; border: 1px solid var(--hair); background: var(--field); color: var(--text); cursor: pointer; display: inline-flex; align-items: center; gap: 7px; transition: background .2s, transform .15s; }
  .b:hover { background: #F8F4F0; }
  .b:active:not(:disabled) { transform: scale(.97); }
  .b.main { background: var(--accent); border-color: transparent; color: #fff; }
  .b.main:hover { background: #B95D35; }
  .b:disabled { opacity: .55; cursor: default; }
  .chips { display: flex; flex-wrap: wrap; gap: 8px; margin-top: 12px; }
  .chip { font: inherit; font-size: 13.5px; height: 34px; padding: 0 15px; border-radius: 17px; border: 1px solid rgba(195,101,60,.28); background: #fff; color: var(--text);
    cursor: pointer; animation: chip-in .36s var(--ease) both; animation-delay: calc(var(--i) * 45ms + 120ms);
    transition: background .2s, border-color .2s, transform .15s var(--ease); }
  .chip:hover { background: #FBF3EE; border-color: rgba(195,101,60,.5); }
  .chip:active { transform: scale(.96); }
  @keyframes chip-in { from { opacity: 0; transform: translateY(6px) scale(.97); } }
  .ans { display: flex; gap: 8px; margin-top: 12px; }
  .ans input { flex: 1; min-width: 0; height: 36px; border-radius: 18px; border: 1px solid var(--hair); background: var(--field); padding: 0 14px; font: inherit; font-size: 14px; color: var(--text); outline: 0; }
  .ans input:focus { border-color: rgba(195,101,60,.35); }
  .track { position: relative; height: 6px; margin-top: 12px; border-radius: 3px; background: rgba(74,54,40,.08); overflow: hidden; }
  .fill { position: absolute; inset: 0; transform-origin: 0 50%; background: linear-gradient(90deg, #B85E37, #D2906C); transition: transform .4s var(--ease); overflow: hidden; }
  .flow { position: absolute; inset: 0 -100%; background: linear-gradient(90deg, rgba(255,255,255,0), rgba(255,255,255,.3) 25%, rgba(255,255,255,0) 50%); animation: flow 1.8s linear infinite; }
  @keyframes flow { from { transform: translateX(-25%); } to { transform: translateX(25%); } }
  @media (prefers-reduced-motion: reduce) { .flow, .chip { animation: none; } }
</style>
