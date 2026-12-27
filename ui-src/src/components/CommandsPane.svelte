<script lang="ts">
  // v1.4 settings → "Komutlar": the user's own spoken commands ("oyun modu" → "Discord'u aç,
  // Steam'i aç") and what phase does at once, without the agent.
  import { S } from '../lib/store.svelte';
  import Icon from './Icon.svelte';
  import { onMount } from 'svelte';
  onMount(() => S.send({ type: 'skills' }));
  type Cmd = { say: string; do: string };
  let list = $derived<Cmd[]>(Array.isArray(S.settings['voice.commands']) ? S.settings['voice.commands'] : []);
  let say = $state('');
  let what = $state('');
  let edit = $state(-1);
  let ready = $derived(say.trim().length > 1 && what.trim().length > 1);
  const save = (l: Cmd[]) => S.setSetting('voice.commands', l);
  function add() {
    if (!ready) return;
    const c = { say: say.trim(), do: what.trim() };
    const same = (x: Cmd) => x.say.toLocaleLowerCase('tr') === c.say.toLocaleLowerCase('tr');
    save(edit >= 0 ? list.map((x, i) => (i === edit ? c : x)) : [...list.filter(x => !same(x)), c]);
    say = ''; what = ''; edit = -1;
  }
  function pick(i: number) { say = list[i].say; what = list[i].do; edit = i; }
  function drop(i: number) { save(list.filter((_, k) => k !== i)); if (edit === i) { say = ''; what = ''; edit = -1; } }
  const key = (e: KeyboardEvent) => { if (e.key === 'Enter' && !e.isComposing) { e.preventDefault(); add(); } };
  let examples = $derived(S.lang === 'tr'
    ? [['Tarayıcı', 'geri dön · yeni sekme aç · sekmeyi kapat · kapanan sekmeyi aç · yenile'],
       ['Sayfa', 'aşağı kaydır · en üste çık · videoyu durdur · tam ekran yap · ileri sar'],
       ['Ara', 'YouTube’da lofi ara · Google’da hava durumu ara · Trendyol’da kulaklık ara'],
       ['Pencere', 'pencereyi kapat · küçült · sola yasla · masaüstünü göster'],
       ['Bilgisayar', 'ekran görüntüsü al · bu pencerenin ekran görüntüsünü al · ekrandan parça al · sesi yüzde 30 yap · bilgisayarı kilitle'],
       ['Sor', 'saat kaç · şarjım kaç · 145 çarpı 12 kaç eder'],
       ['Zaman', 'saati göster · kronometre başlat · ne kadar oldu · 5 dakikalık zamanlayıcı kur · ne kadar kaldı · bu iş ne kadar sürdü'],
       ['Hatırlat', '10 dakika sonra çayı hatırlat · saat 17:30’da ilacımı hatırlat'],
       ['phase', 'sağ üste geç · sol alta geç · eski yerine dön']]
    : [['Browser', 'go back · new tab · close this tab · reopen the closed tab · refresh'],
       ['Page', 'scroll down · scroll to the top · pause the video · full screen'],
       ['Search', 'search YouTube for lofi · search Google for the weather'],
       ['Window', 'close the window · minimize · show desktop'],
       ['Computer', 'take a screenshot · screenshot of this window · lock the computer'],
       ['Music', 'play Daft Punk on Spotify · play lofi hip hop on YouTube · next song'],
       ['Chat', 'message Mia on Discord: I’m late · open my chat with Mia on Discord'],
       ['Ask', 'what time is it · 145 x 12'],
       ['Time', 'show the clock · start the stopwatch · how long has it been · set a timer for 5 minutes · how much time is left'],
       ['phase', 'move yourself to the top right']]);
</script>

<div class="cp">
  <div class="own">
    <p class="why">{S.tr('cm_why')}</p>
    {#each list as c, i (c.say)}
      <div class="cmd" class:on={edit === i}>
        <button class="pick" onclick={() => pick(i)} title={S.tr('cm_edit')}><b>{c.say}</b><span>{c.do}</span></button>
        <button class="x" onclick={() => drop(i)} aria-label={S.tr('cm_remove')} title={S.tr('cm_remove')}><Icon name="x" size={13} /></button>
      </div>
    {/each}
    <div class="add">
      <input bind:value={say} onkeydown={key} maxlength="60" placeholder={S.tr('cm_say')} aria-label={S.tr('cm_say')} spellcheck="false" autocomplete="off" />
      <input bind:value={what} onkeydown={key} maxlength="400" placeholder={S.tr('cm_do')} aria-label={S.tr('cm_do')} spellcheck="false" autocomplete="off" />
      <button class="b" disabled={!ready} onclick={add}>{S.tr(edit >= 0 ? 'cm_save' : 'cm_add')}</button>
    </div>
  </div>
  <h4><Icon name="spark" size={14} />{S.tr('sk_title')}</h4>
  <p class="why">{S.tr('sk_why')}</p>
  <div class="sk">
    {#each S.skills.list as s (s.name)}<span class:own={s.own} title={s.when.join(', ')}>{S.lang === 'tr' ? s.title_tr : s.title}</span>{/each}
    <button class="lnk" onclick={() => S.send({ type: 'skills_open' })}>{S.tr('sk_open')}</button>
  </div>
  <h4><Icon name="bolt" size={14} />{S.tr('cm_instant')}</h4>
  <dl>
    {#each examples as [g, t] (g)}<dt>{g}</dt><dd>{t}</dd>{/each}
  </dl>
</div>

<style>
  .cp { display: flex; flex-direction: column; gap: 12px; }
  p { margin: 0; font-size: 13px; line-height: 1.5; color: var(--text2); }
  .own { display: flex; flex-direction: column; gap: 8px; }
  .cmd { display: flex; align-items: center; gap: 4px; border-radius: 14px; background: var(--field); border: 1px solid var(--hair); transition: border-color .2s; }
  .cmd.on { border-color: rgba(195,101,60,.4); }
  .pick { flex: 1; min-width: 0; display: flex; flex-direction: column; gap: 2px; padding: 9px 4px 9px 14px; border: 0; background: none; font: inherit; color: var(--text); text-align: left; cursor: pointer; }
  .pick b { font-size: 13.5px; font-weight: 500; }
  .pick span { font-size: 12.5px; color: var(--text2); white-space: nowrap; overflow: hidden; text-overflow: ellipsis; }
  .x { width: 30px; height: 30px; margin-right: 6px; border: 0; background: none; border-radius: 50%; color: var(--text2); cursor: pointer; display: grid; place-items: center; transition: background .2s, color .2s; }
  .x:hover { background: rgba(200,85,61,.10); color: var(--danger); }
  .add { display: grid; grid-template-columns: 150px 1fr auto; gap: 8px; }
  input { min-width: 0; height: 36px; box-sizing: border-box; border-radius: 18px; border: 1px solid var(--hair); background: #fff; padding: 0 14px; font: inherit; font-size: 13.5px; color: var(--text); outline: 0; transition: border-color .2s, box-shadow .2s; }
  input:focus { border-color: rgba(195,101,60,.35); box-shadow: 0 0 0 3px rgba(195,101,60,.08); }
  input::placeholder { color: var(--placeholder); }
  .b { font: inherit; font-size: 13.5px; height: 36px; padding: 0 16px; border-radius: 18px; border: 0; background: var(--accent); color: #fff; cursor: pointer; transition: opacity .2s, transform .15s var(--ease); }
  .b:disabled { opacity: .4; cursor: default; }
  .b:active:not(:disabled) { transform: scale(.97); }
  h4 { margin: 4px 0 0; padding-top: 14px; border-top: 1px solid var(--hair); font-size: 13.5px; font-weight: 500; display: flex; align-items: center; gap: 7px; }
  h4 :global(.ic) { color: var(--accent); }
  .sk { display: flex; flex-wrap: wrap; align-items: center; gap: 6px; }
  .sk span { font-size: 12.5px; line-height: 1; padding: 7px 11px; border-radius: 14px; background: var(--field); border: 1px solid var(--hair); }
  .sk span.own { border-color: rgba(195,101,60,.35); color: var(--accent); }
  .lnk { border: 0; background: none; padding: 6px 4px; font: inherit; font-size: 12.5px; color: var(--accent); text-decoration: underline; text-underline-offset: 3px; cursor: pointer; }
  dl { margin: 0; display: grid; grid-template-columns: 86px 1fr; gap: 7px 12px; font-size: 12.5px; line-height: 1.5; }
  dt { color: var(--text2); }
  dd { margin: 0; color: var(--text); }
</style>
