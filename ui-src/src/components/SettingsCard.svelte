<script lang="ts">
  // The settings window (v0.6.6): sections on the left, the section on the right. Fixed size, so
  // switching sections never resizes the window region (no reshape, no jump).
  import { S, type SettingsTab } from '../lib/store.svelte';
  import { prettyKeys, type Key } from '../lib/i18n';
  import Sheet from './Sheet.svelte';
  import Icon from './Icon.svelte';
  import Logo from './Logo.svelte';
  import { SPEECH } from '../lib/langs';
  import AgentSettings from './AgentSettings.svelte';
  import LivePane from './LivePane.svelte';
  import StoragePane from './StoragePane.svelte';
  import CommandsPane from './CommandsPane.svelte';
  import BrainPane from './BrainPane.svelte';
  import WakePane from './WakePane.svelte';
  import SpeakPane from './SpeakPane.svelte';

  const TABS: { id: SettingsTab; icon: string; key: Key }[] = [
    { id: 'agent', icon: 'bot', key: 'st_agent' },
    { id: 'commands', icon: 'bolt', key: 'st_commands' },
    { id: 'brain', icon: 'note', key: 'st_brain' },
    { id: 'live', icon: 'think', key: 'st_live' },
    { id: 'general', icon: 'sliders', key: 'st_general' },
    { id: 'voice', icon: 'mic', key: 'st_voice' },
    { id: 'look', icon: 'eye', key: 'st_look' },
    { id: 'storage', icon: 'trash', key: 'st_storage' },
  ];
  let idx = $derived(Math.max(0, TABS.findIndex(t => t.id === S.settingsTab)));

  type Opt = [string, string];
  type Row = { kind: 'seg'; key: string; label: string; opts: Opt[] } | { kind: 'pick'; key: string; label: string; opts: Opt[] } | { kind: 'sw'; key: string; label: string; def: boolean };
  let rows = $derived<Record<Exclude<SettingsTab, 'agent' | 'brain' | 'live' | 'storage' | 'commands'>, Row[]>>({
    general: [
      { kind: 'seg', key: 'ui.lang', label: S.tr('s_language'), opts: [['en', 'English'], ['tr', 'Türkçe']] },
      { kind: 'sw', key: 'app.startup', label: S.tr('s_startup'), def: false },
      { kind: 'seg', key: 'safety.level', label: S.tr('s_safety'), opts: [['strict', S.tr('sf_strict')], ['balanced', S.tr('sf_balanced')], ['off', S.tr('sf_off')]] },
      { kind: 'seg', key: 'ui.motion', label: S.tr('s_motion'), opts: [['human', S.tr('m_human')], ['demo', S.tr('m_demo')], ['max', S.tr('m_max')]] },
      { kind: 'sw', key: 'agent.quick', label: S.tr('s_quick'), def: true },
      { kind: 'sw', key: 'agent.answers', label: S.tr('s_answers'), def: true },
      { kind: 'sw', key: 'input.ghost', label: S.tr('s_ghost'), def: true },
      { kind: 'sw', key: 'shot.copy', label: S.tr('s_shot_copy'), def: true },
      { kind: 'sw', key: 'agent.warm', label: S.tr('s_warm'), def: true },
    ],
    voice: [
      { kind: 'seg', key: 'voice.engine', label: S.tr('s_voice_engine'), opts: [['auto', S.tr('ve_auto')], ['browser', S.tr('ve_browser')], ['whisper', S.tr('ve_whisper')]] },
      { kind: 'pick', key: 'voice.lang', label: S.tr('s_voice_lang'), opts: [['', S.tr('vl_auto')], ...SPEECH.map(([c, , n]) => [c, n] as Opt)] },
      { kind: 'sw', key: 'voice.auto_submit', label: S.tr('s_auto_submit'), def: true },
    ],
    look: [
      { kind: 'seg', key: 'ui.hide_from_capture', label: S.tr('s_capture'), opts: [['working', S.tr('cap_working')], ['always', S.tr('cap_always')], ['never', S.tr('cap_never')]] },
      { kind: 'sw', key: 'ui.clock', label: S.tr('s_clock'), def: false },
      { kind: 'sw', key: 'ui.cursor', label: S.tr('s_cursor'), def: true },
      { kind: 'sw', key: 'ui.cursor_labels', label: S.tr('s_cursor_labels'), def: false },
    ],
  });
  const DEFAULTS: Record<string, string> = { 'voice.lang': '', 'voice.engine': 'auto', 'ui.motion': 'human', 'safety.level': 'balanced', 'ui.hide_from_capture': 'working' };
  const val = (k: string) => (k === 'ui.lang' ? S.lang : S.settings[k] ?? DEFAULTS[k]);
  const on = (k: string, d: boolean) => (S.settings[k] ?? d) !== false;
</script>

<Sheet open={S.menu === 'settings'} width={680} radius={24} label="settings">
  <div class="sw unfold-content">
    <header>
      <span class="hic"><Logo /></span>
      <b>{S.tr('settings')}</b>
      <button class="x" onclick={() => (S.menu = null)} aria-label="close"><Icon name="x" size={15} /></button>
    </header>
    <div class="body">
      <nav aria-label={S.tr('settings')}>
        <span class="ind" style="transform: translateY({idx * 44}px)" aria-hidden="true"></span>
        {#each TABS as t (t.id)}
          <button class:on={S.settingsTab === t.id} aria-current={S.settingsTab === t.id ? 'page' : undefined} onclick={() => S.openSettings(t.id)}>
            <Icon name={t.icon} size={16} /><span>{S.tr(t.key)}</span>
          </button>
        {/each}
      </nav>
      <div class="pane">
        {#key S.settingsTab}
          <div class="tab">
            {#if S.settingsTab === 'agent'}
              <AgentSettings />
            {:else if S.settingsTab === 'live'}
              <LivePane />
            {:else if S.settingsTab === 'storage'}
              <StoragePane />
            {:else if S.settingsTab === 'commands'}
              <CommandsPane />
            {:else if S.settingsTab === 'brain'}
              <BrainPane />
            {:else}
              {#if S.settingsTab === 'voice'}<WakePane /><SpeakPane />{/if}
              {#each rows[S.settingsTab] as r (r.key)}
                <div class="row" class:wide={r.kind === 'seg'}>
                  <span class="rl">{r.label}</span>
                  {#if r.kind === 'seg'}
                    <div class="seg" role="radiogroup" aria-label={r.label}>
                      {#each r.opts as [v, l] (v)}
                        <button role="radio" aria-checked={val(r.key) === v} class:on={val(r.key) === v} onclick={() => S.setSetting(r.key, v)}>{l}</button>
                      {/each}
                    </div>
                  {:else if r.kind === 'pick'}
                    <span class="pick"><select aria-label={r.label} value={val(r.key) === 'auto' ? '' : val(r.key)} onchange={e => S.setSetting(r.key, e.currentTarget.value)}>
                      {#each r.opts as [v, l] (v)}<option value={v}>{l}</option>{/each}
                    </select><Icon name="chev" size={14} /></span>
                  {:else}
                    <button class="tg" role="switch" aria-checked={on(r.key, r.def)} class:on={on(r.key, r.def)} aria-label={r.label}
                            onclick={() => S.setSetting(r.key, !on(r.key, r.def))}><i></i></button>
                  {/if}
                </div>
              {/each}
              {#if S.settingsTab === 'voice'}
                <p class="keys">
                  <kbd>{prettyKeys(S.hotkey || 'ctrl+shift+space')}</kbd> {S.tr('s_show_hide')} · <kbd>{S.pttLabel()}</kbd> {S.tr('s_ptt')}
                </p>
                {#if S.voice.state === 'installed' || S.voice.state === 'ready'}
                  <button class="link" onclick={() => S.removeVoice()}>{S.tr('s_remove_voice')}</button>
                {/if}
              {/if}
            {/if}
          </div>
        {/key}
      </div>
    </div>
    <footer>
      <span>{S.tr('s_keys')}: <kbd>{prettyKeys(S.hotkey || 'ctrl+shift+space')}</kbd> {S.tr('s_show_hide')}</span>
      <span class="ver">phase {S.versionShown}</span>
    </footer>
  </div>
</Sheet>

<style>
  .sw { height: 520px; display: flex; flex-direction: column; }
  header { flex: none; height: 54px; display: flex; align-items: center; gap: 10px; padding: 0 14px 0 18px; border-bottom: 1px solid var(--hair); }
  .hic { width: 30px; height: 30px; border-radius: 10px; display: grid; place-items: center; color: var(--accent); background: rgba(195,101,60,.10); padding: 4px; box-sizing: border-box; }
  header b { flex: 1; font-weight: 500; font-size: 15.5px; }
  .x { width: 30px; height: 30px; border: 0; background: none; border-radius: 50%; color: var(--text2); cursor: pointer; display: grid; place-items: center; transition: background .2s, transform .2s var(--ease); }
  .x:hover { background: rgba(74,54,40,.07); transform: rotate(90deg); }

  .body { flex: 1; min-height: 0; display: grid; grid-template-columns: 172px 1fr; }
  nav { position: relative; padding: 12px 10px; border-right: 1px solid var(--hair); display: flex; flex-direction: column; gap: 4px; }
  nav button { position: relative; z-index: 1; height: 40px; display: flex; align-items: center; gap: 10px; padding: 0 12px; border: 0; background: none; border-radius: 12px;
    font: inherit; font-size: 14px; color: var(--text2); cursor: pointer; text-align: left; transition: color .25s; }
  nav button:hover { color: var(--text); }
  nav button.on { color: var(--text); }
  nav button :global(.ic) { color: inherit; transition: transform .3s var(--ease); }
  nav button.on :global(.ic) { color: var(--accent); transform: scale(1.08); }
  nav button span { white-space: nowrap; overflow: hidden; text-overflow: ellipsis; }
  /* the selection slides between the sections */
  .ind { position: absolute; left: 10px; right: 10px; top: 12px; height: 40px; border-radius: 12px; background: #fff;
    box-shadow: 0 2px 8px rgba(70,50,36,.09), inset 0 0 0 1px rgba(195,101,60,.10);
    transition: transform .34s cubic-bezier(.3,1.12,.5,1); }
  .ind::before { content: ''; position: absolute; left: 0; top: 10px; bottom: 10px; width: 3px; border-radius: 2px; background: var(--accent); }

  .pane { min-width: 0; overflow-y: auto; overscroll-behavior: contain; padding: 14px 16px 16px; }
  .tab { animation: tab-in .28s var(--ease) both; }
  @keyframes tab-in { from { opacity: 0; transform: translateY(5px); } }

  .row { display: flex; align-items: center; gap: 12px; min-height: 46px; padding: 6px 2px; border-bottom: 1px solid var(--hair); }
  .row.wide { flex-wrap: wrap; row-gap: 8px; }
  .rl { flex: 1 1 160px; min-width: 0; font-size: 13.5px; line-height: 1.35; }
  .seg { display: flex; background: var(--field); border: 1px solid var(--hair); border-radius: 17px; padding: 2px; flex: none; }
  .seg button { font: inherit; font-size: 12.5px; height: 28px; padding: 0 11px; border: 0; background: none; border-radius: 14px; color: var(--text2); cursor: pointer;
    transition: background .25s var(--ease), color .2s, box-shadow .25s; white-space: nowrap; }
  .seg button:hover:not(.on) { color: var(--text); }
  .seg button.on { background: #fff; color: var(--text); box-shadow: 0 1px 4px rgba(70,50,36,.14); }
  .pick { position: relative; flex: none; display: inline-flex; align-items: center; color: var(--text2); }
  .pick select { appearance: none; font: inherit; font-size: 13px; color: var(--text); height: 34px; max-width: 230px; padding: 0 34px 0 14px; border-radius: 17px; border: 1px solid var(--hair); background: var(--field); cursor: pointer; outline: 0;
    transition: border-color .2s, box-shadow .2s; }
  .pick select:focus-visible { border-color: rgba(195,101,60,.4); box-shadow: 0 0 0 3px rgba(195,101,60,.08); }
  .pick select option { background: #fff; color: var(--text); }
  .pick :global(.ic) { position: absolute; right: 12px; pointer-events: none; }
  .tg { width: 42px; height: 25px; border-radius: 13px; border: 0; background: #DDD3CB; position: relative; cursor: pointer; flex: none; transition: background .3s var(--ease); }
  .tg i { position: absolute; top: 3px; left: 3px; width: 19px; height: 19px; border-radius: 50%; background: #fff; box-shadow: 0 1px 3px rgba(0,0,0,.18); transition: transform .3s cubic-bezier(.3,1.2,.5,1); }
  .tg.on { background: var(--accent); }
  .tg.on i { transform: translateX(17px); }
  .keys { margin: 14px 2px 6px; font-size: 12.5px; color: var(--text2); line-height: 1.8; }
  kbd { font-family: inherit; font-size: 11.5px; line-height: 1; background: var(--keycap); color: var(--keycap-text); border-radius: 5px; padding: 2px 6px; }
  .link { border: 0; background: none; padding: 0 2px; font: inherit; font-size: 12.5px; color: var(--text2); text-decoration: underline; cursor: pointer; }

  footer { flex: none; height: 40px; display: flex; align-items: center; justify-content: space-between; gap: 10px; padding: 0 18px; border-top: 1px solid var(--hair); font-size: 12px; color: var(--text2); }
  .ver { flex: none; }
  @media (prefers-reduced-motion: reduce) { .tab { animation: none; } .ind, .tg i { transition-duration: .05s; } }
</style>
