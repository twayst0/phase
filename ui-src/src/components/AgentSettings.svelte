<script lang="ts">
  // Settings → Agent: one card per connector (Antigravity CLI, Claude Code, Codex, Gemini CLI).
  // The card of the agent in use is open: one-click setup (install / sign in in a terminal),
  // the agent's own model list, and its remaining quota as animated meters.
  import { onMount } from 'svelte';
  import { slide, fade } from 'svelte/transition';
  import { cubicOut } from 'svelte/easing';
  import { S, type Connector, type ModelsInfo, type SetupInfo, type UsageItem } from '../lib/store.svelte';
  import type { Key } from '../lib/i18n';
  import Icon from './Icon.svelte';
  import { prettyModel } from '../lib/i18n';

  let openId = $state(S.connector);
  let pick = $state(''); // the connector whose model list is open
  let now = $state(Date.now());
  onMount(() => {
    const id = setInterval(() => (now = Date.now()), 30_000); // reset countdowns; nothing faster
    return () => clearInterval(id);
  });

  function toggle(c: Connector) {
    pick = '';
    if (openId === c.id) { openId = ''; return; }
    openId = c.id;
    const m = S.models[c.id];
    if (!m || (!m.loading && !m.list.length && !m.error)) S.loadAgent(c.id);
  }
  function use(c: Connector) {
    S.selectConnector(c.id, true);
    openId = c.id;
    S.loadAgent(c.id);
  }
  const mono = (l: string) => l.replace(/ (CLI|Code)$/, '').split(/\s+/).map(w => w[0] || '').join('').slice(0, 2).toUpperCase();
  const selOf = (c: Connector, m?: ModelsInfo) => m?.selected ?? c.model ?? '';
  function modelLabel(c: Connector, m?: ModelsInfo): string {
    const id = selOf(c, m);
    if (!id) return S.tr('ag_model_default');
    return m?.list.find(x => x.id === id)?.label || prettyModel(id);
  }
  function resetMs(it: UsageItem, received: number, t: number): number | null {
    if (it.resets_at) {
      const at = Date.parse(it.resets_at);
      if (!isNaN(at)) return at - t;
    }
    if (it.resets_in_s != null) return it.resets_in_s * 1000 - (t - received);
    return null;
  }
  function dur(ms: number): string {
    const m = Math.max(1, Math.round(ms / 60_000));
    const d = Math.floor(m / 1440), h = Math.floor((m % 1440) / 60), mm = m % 60;
    if (d) return `${d} ${S.tr('t_d')} ${h} ${S.tr('t_h')}`;
    if (h) return `${h} ${S.tr('t_h')} ${mm} ${S.tr('t_min')}`;
    return `${mm} ${S.tr('t_min')}`;
  }
  function sub(it: UsageItem, received: number): string {
    const ms = resetMs(it, received, now);
    const r = ms === null ? '' : ms <= 0 ? S.tr('ag_reset_now') : S.tr('ag_resets_in', { t: dur(ms) });
    return [it.detail, r].filter(Boolean).join(' · ');
  }
  function setupText(su: SetupInfo): string {
    if (su.state === 'pending') return S.tr('ag_setup_pending');
    if (su.state === 'error') return su.detail || S.tr('failed');
    return su.detail || S.tr(su.action === 'install' ? 'ag_setup_install' : 'ag_setup_login');
  }
</script>

<div class="agents">
  {#each S.connectors as c (c.id)}
    {@const sel = c.id === S.connector}
    {@const open = openId === c.id}
    {@const mi = S.models[c.id]}
    {@const ui = S.usage[c.id]}
    {@const su = S.setup[c.id]}
    {@const selId = selOf(c, mi)}
    <article class="ag" class:sel class:open class:off={!c.available} data-agent={c.id}>
      <button class="head" onclick={() => toggle(c)} aria-expanded={open}>
        <span class="mono" aria-hidden="true">{mono(c.label)}</span>
        <span class="nm"><b>{c.label}</b><small>{c.available ? modelLabel(c, mi) : c.detail || S.tr('ag_missing')}</small></span>
        <span class="chip" class:on={sel} class:warn={!c.available}>{sel ? S.tr('ag_in_use') : c.available ? S.tr('ag_ready') : S.tr('ag_missing')}</span>
        <span class="chev" aria-hidden="true"><Icon name="chev" size={15} /></span>
      </button>

      {#if open}
        <div class="body" transition:slide={{ duration: 260, easing: cubicOut }}>
          <div class="acts">
            {#if !sel}
              <button class="btn pri" disabled={!c.available} onclick={() => use(c)}>{S.tr('ag_use')}</button>
            {/if}
            <button class="btn" onclick={() => S.setupConnector(c.id, c.available ? 'login' : 'install')}>
              <Icon name="term" size={15} />{c.available ? S.tr('ag_login') : S.tr('ag_install')}
            </button>
            <button class="btn" disabled={S.tests[c.id] && !S.tests[c.id].done} onclick={() => S.testConnector(c.id)}>
              <Icon name="plug" size={15} />{S.tr('ag_test')}
            </button>
            <span class="sp"></span>
            <button class="btn ico" class:spin={mi?.loading || ui?.loading} onclick={() => S.loadAgent(c.id)}
                    title={S.tr('ag_refresh')} aria-label={S.tr('ag_refresh')}><Icon name="refresh" size={15} /></button>
          </div>
          {#if su}
            <p class="setup" class:err={su.state === 'error'} in:fade={{ duration: 180 }}>
              <span class="pulse" aria-hidden="true"></span>{setupText(su)}
            </p>
          {/if}

          {#if S.tests[c.id]}
            {@const tst = S.tests[c.id]}
            <ul class="tests" in:fade={{ duration: 160 }}>
              {#each tst.checks as ck, i (ck.id)}
                <li class:ok={ck.ok === true} class:bad={ck.ok === false} style="--i:{i}">
                  <span class="tk" aria-hidden="true">{#if ck.ok === true}<Icon name="check" size={13} />{:else if ck.ok === false}<Icon name="x" size={13} />{:else}–{/if}</span>
                  <b>{S.tr(('tc_' + ck.id) as Key)}</b><small title={ck.detail}>{ck.detail}</small>
                </li>
              {/each}
              {#if !tst.done}
                <li class="run"><span class="dots" aria-hidden="true"><i></i><i></i><i></i></span></li>
              {:else}
                <li class="sum" class:bad={tst.checks.some(x => x.ok === false)}>
                  {tst.checks.some(x => x.ok === false) ? S.tr('tc_bad') : S.tr('tc_ok')}
                </li>
              {/if}
            </ul>
          {/if}

          <div class="lb">{S.tr('ag_model')}</div>
          <div class="mp" class:open={pick === c.id}>
            <button class="mp-btn" onclick={() => (pick = pick === c.id ? '' : c.id)} aria-haspopup="listbox" aria-expanded={pick === c.id}>
              <span class="bolt"><Icon name="bolt" size={15} /></span>
              <span class="v">{modelLabel(c, mi)}</span>
              {#if selId && selId === mi?.recommended}<span class="fast">{S.tr('ag_fast')}</span>{/if}
              {#if mi?.loading}<span class="dots" aria-hidden="true"><i></i><i></i><i></i></span>{/if}
              <span class="chev" aria-hidden="true"><Icon name="chev" size={14} /></span>
            </button>
            {#if pick === c.id}
              <div class="mp-list" role="listbox" transition:slide={{ duration: 200, easing: cubicOut }}>
                {#each [{ id: '', label: S.tr('ag_model_default') }, ...(mi?.list ?? [])] as m (m.id)}
                  <button role="option" aria-selected={m.id === selId} class:on={m.id === selId}
                          onclick={() => { S.selectModel(c.id, m.id); pick = ''; }}>
                    <span class="ml">{m.label}</span>
                    {#if m.id && m.id !== m.label}<span class="mid">{m.id}</span>{/if}
                    {#if m.id && m.id === mi?.recommended}<span class="fast">{S.tr('ag_fast')}</span>{/if}
                    <span class="ck">{#if m.id === selId}<Icon name="check" size={14} />{/if}</span>
                  </button>
                {/each}
                {#if mi?.loading && !mi.list.length}
                  <span class="sk" aria-hidden="true"></span><span class="sk" aria-hidden="true"></span>
                {:else if mi && !mi.loading && !mi.list.length}
                  <p class="muted">{mi.error || S.tr('ag_no_models')}</p>
                {/if}
              </div>
            {/if}
          </div>

          <div class="lb">{S.tr('ag_usage')}</div>
          <div class="usage">
            {#if ui?.items.length}
              {#each ui.items as it, i (it.label + i)}
                {@const rem = it.remaining_pct}
                <div class="meter" style="--i:{i}">
                  <div class="mrow">
                    <span class="ul">{it.label}</span>
                    {#if rem !== null}<span class="pct">{Math.round(rem)}<small>%</small></span><span class="lft">{S.tr('ag_left')}</span>{/if}
                  </div>
                  {#if rem !== null}
                    <div class="track"><div class="fill" class:mid={rem < 50} class:low={rem < 20} style="transform: scaleX({(rem / 100).toFixed(4)})"></div></div>
                  {/if}
                  {#if sub(it, ui.received)}<div class="msub">{sub(it, ui.received)}</div>{/if}
                </div>
              {/each}
            {:else if ui?.loading}
              <div class="meter skm" aria-hidden="true"><span class="sk w40"></span><span class="sk skbar"></span></div>
            {/if}
            {#if ui?.note}
              <div class="note">
                <Icon name="info" size={16} />
                <span>{ui.note}</span>
                {#if c.id === 'claude-code'}
                  <button class="btn sm" onclick={() => S.setupConnector(c.id, 'login')}>{S.tr('ag_open_quota')}</button>
                {/if}
              </div>
            {/if}
            {#if ui?.error && !ui.loading}<p class="muted">{ui.error}</p>{/if}
            {#if ui && !ui.loading && !ui.items.length && !ui.note && !ui.error}<p class="muted">{S.tr('ag_no_usage')}</p>{/if}
          </div>
        </div>
      {/if}
    </article>
  {/each}

  {#if S.clients.length}
    <section class="clients">
      <div class="lb">{S.tr('clients_title')}</div>
      <p class="muted">{S.tr('clients_body')}</p>
      {#each S.clients as cl (cl.id)}
        <div class="cl">
          <span class="cn">{cl.label || cl.id}</span>
          {#if cl.configured}
            <span class="chip on"><Icon name="check" size={13} />{S.tr('client_connected')}</span>
          {:else}
            <button class="btn sm" onclick={() => S.connectClient(cl.id)}><Icon name="plug" size={14} />{S.tr('connect_btn')}</button>
          {/if}
        </div>
      {/each}
    </section>
  {/if}
</div>

<style>
  .agents { display: flex; flex-direction: column; gap: 10px; }
  .ag { border: 1px solid var(--hair); border-radius: 18px; background: rgba(255,255,255,.38); transition: background .3s var(--ease), border-color .3s, box-shadow .3s var(--ease); }
  .ag.sel { background: rgba(255,255,255,.72); border-color: rgba(195,101,60,.28); box-shadow: 0 6px 18px rgba(120,70,40,.08), inset 0 0 0 1px rgba(255,255,255,.6); }
  .ag.off .mono { filter: grayscale(.8); opacity: .6; }

  .head { width: 100%; display: flex; align-items: center; gap: 12px; padding: 10px 12px; border: 0; background: none; font: inherit; color: inherit; text-align: left; cursor: pointer; border-radius: 18px; }
  .head:focus-visible { outline: 2px solid rgba(195,101,60,.35); outline-offset: -2px; }
  .mono { width: 36px; height: 36px; flex: none; border-radius: 12px; display: grid; place-items: center; font-size: 13px; font-weight: 600; letter-spacing: .02em; color: #fff;
    background: linear-gradient(140deg, #D2875F, #B4552E); box-shadow: 0 3px 8px rgba(180,85,46,.25), inset 0 1px 0 rgba(255,255,255,.35); }
  .nm { flex: 1; min-width: 0; display: flex; flex-direction: column; gap: 1px; }
  .nm b { font-size: 14.5px; font-weight: 500; white-space: nowrap; overflow: hidden; text-overflow: ellipsis; }
  .nm small { font-size: 12px; color: var(--text2); white-space: nowrap; overflow: hidden; text-overflow: ellipsis; }
  .chip { flex: none; display: inline-flex; align-items: center; gap: 4px; height: 22px; padding: 0 9px; border-radius: 11px; font-size: 11.5px; color: var(--text2); background: rgba(74,54,40,.06); white-space: nowrap; }
  .chip.on { color: #9C4A26; background: rgba(195,101,60,.13); }
  .chip.warn { color: #946420; background: rgba(216,155,58,.15); }
  .chev { flex: none; color: var(--text2); display: grid; place-items: center; transition: transform .3s var(--ease); }
  .open > .head .chev { transform: rotate(180deg); }

  .body { padding: 0 14px 14px; }
  .acts { display: flex; align-items: center; gap: 8px; padding: 2px 0 4px; }
  .sp { flex: 1; }
  .btn { display: inline-flex; align-items: center; gap: 6px; height: 32px; padding: 0 13px; border-radius: 16px; border: 1px solid var(--hair2); background: var(--field); font: inherit; font-size: 13px; color: var(--text); cursor: pointer; white-space: nowrap;
    transition: background .2s, transform .15s var(--ease), box-shadow .2s; }
  .btn:hover:not(:disabled) { background: #fff; box-shadow: 0 2px 6px rgba(70,50,36,.08); }
  .btn:active:not(:disabled) { transform: scale(.97); }
  .btn:disabled { opacity: .5; cursor: default; }
  .btn :global(.ic) { color: var(--accent); }
  .btn.pri { background: var(--accent); border-color: transparent; color: #fff; box-shadow: 0 4px 12px rgba(195,101,60,.25); }
  .btn.pri:hover:not(:disabled) { background: #B95D35; }
  .btn.ico { width: 32px; padding: 0; justify-content: center; }
  .btn.ico.spin :global(.ic) { animation: spin .9s linear infinite; }
  .btn.sm { height: 28px; padding: 0 11px; font-size: 12.5px; }
  @keyframes spin { to { transform: rotate(360deg); } }

  .setup { display: flex; align-items: center; gap: 8px; margin: 6px 0 2px; padding: 8px 12px; border-radius: 12px; background: rgba(195,101,60,.08); color: #8A4423; font-size: 12.5px; line-height: 1.4; }
  .setup.err { background: rgba(200,85,61,.1); color: var(--danger); }
  .pulse { width: 7px; height: 7px; flex: none; border-radius: 50%; background: currentColor; animation: blink 1.6s ease-in-out infinite; }
  .setup.err .pulse { animation: none; }
  @keyframes blink { 0%,100% { opacity: .35; transform: scale(.85); } 50% { opacity: 1; transform: scale(1); } }

  .lb { margin: 12px 2px 6px; font-size: 11.5px; letter-spacing: .04em; text-transform: uppercase; color: var(--text2); }

  .mp { border: 1px solid var(--hair2); border-radius: 14px; background: var(--field); overflow: hidden; transition: border-color .2s, box-shadow .25s; }
  .mp.open { border-color: rgba(195,101,60,.32); box-shadow: 0 0 0 3px rgba(195,101,60,.07); }
  .mp-btn { width: 100%; height: 40px; display: flex; align-items: center; gap: 8px; padding: 0 12px; border: 0; background: none; font: inherit; font-size: 13.5px; color: var(--text); cursor: pointer; text-align: left; }
  .bolt { color: var(--accent); display: grid; place-items: center; }
  .v { flex: 1; min-width: 0; white-space: nowrap; overflow: hidden; text-overflow: ellipsis; }
  .mp.open .mp-btn .chev { transform: rotate(180deg); }
  .fast { flex: none; height: 18px; padding: 0 7px; border-radius: 9px; font-size: 11px; line-height: 18px; color: #fff; background: linear-gradient(90deg, #C3653C, #D99267); white-space: nowrap; }
  .mp-list { max-height: 196px; overflow-y: auto; border-top: 1px solid var(--hair); padding: 4px; display: flex; flex-direction: column; }
  .mp-list button { display: flex; align-items: center; gap: 8px; min-height: 34px; padding: 0 10px; border: 0; background: none; border-radius: 10px; font: inherit; font-size: 13px; color: var(--text); cursor: pointer; text-align: left; transition: background .15s; }
  .mp-list button:hover { background: rgba(74,54,40,.05); }
  .mp-list button.on { background: rgba(195,101,60,.09); }
  .ml { flex: none; max-width: 52%; white-space: nowrap; overflow: hidden; text-overflow: ellipsis; }
  .mid { flex: 1; min-width: 0; font-size: 11.5px; color: var(--text2); white-space: nowrap; overflow: hidden; text-overflow: ellipsis; font-family: ui-monospace, Consolas, monospace; }
  .ck { flex: none; width: 16px; margin-left: auto; color: var(--accent); display: grid; place-items: center; }

  .dots { display: inline-flex; gap: 3px; }
  .dots i { width: 4px; height: 4px; border-radius: 50%; background: var(--accent); opacity: .3; animation: dot 1s ease-in-out infinite; }
  .dots i:nth-child(2) { animation-delay: .15s; }
  .dots i:nth-child(3) { animation-delay: .3s; }
  @keyframes dot { 0%,100% { opacity: .25; transform: translateY(0); } 50% { opacity: 1; transform: translateY(-2px); } }

  .sk { display: block; height: 12px; margin: 8px 10px; border-radius: 6px; overflow: hidden; position: relative; background: rgba(74,54,40,.07); }
  .sk::after { content: ''; position: absolute; inset: 0; transform: translateX(-100%);
    background: linear-gradient(90deg, transparent, rgba(255,255,255,.65), transparent); animation: shim 1.3s ease-in-out infinite; }
  .sk.w40 { width: 40%; margin: 2px 0 10px; }
  .sk.skbar { height: 8px; margin: 0; }
  @keyframes shim { to { transform: translateX(100%); } }

  .usage { display: flex; flex-direction: column; gap: 10px; }
  .meter { padding: 11px 13px 10px; border-radius: 14px; background: rgba(255,255,255,.55); border: 1px solid var(--hair);
    animation: rise .5s var(--ease) both; animation-delay: calc(var(--i, 0) * 70ms); }
  @keyframes rise { from { opacity: 0; transform: translateY(6px); } }
  .mrow { display: flex; align-items: baseline; gap: 6px; }
  .ul { flex: 1; min-width: 0; font-size: 13.5px; white-space: nowrap; overflow: hidden; text-overflow: ellipsis; }
  .pct { flex: none; font-size: 20px; font-weight: 600; letter-spacing: -.02em; color: var(--text); font-variant-numeric: tabular-nums; }
  .pct small { font-size: 12px; font-weight: 500; margin-left: 1px; color: var(--text2); }
  .lft { flex: none; font-size: 12px; color: var(--text2); }
  .track { position: relative; height: 8px; margin-top: 7px; border-radius: 4px; background: rgba(74,54,40,.08); overflow: hidden; }
  .fill { position: absolute; inset: 0; transform-origin: 0 50%; border-radius: 4px; background: linear-gradient(90deg, #B85E37, #DE9A72);
    animation: grow 1.1s cubic-bezier(.2,.8,.2,1) both; animation-delay: calc(120ms + var(--i, 0) * 70ms); transition: transform .8s var(--ease); }
  .fill::after { content: ''; position: absolute; inset: 0; background: linear-gradient(90deg, transparent 60%, rgba(255,255,255,.45)); }
  .fill.mid { background: linear-gradient(90deg, #C9832F, #E5B46A); }
  .fill.low { background: linear-gradient(90deg, #C04A34, #DD8066); }
  @keyframes grow { from { transform: scaleX(0); } }
  .msub { margin-top: 6px; font-size: 12px; color: var(--text2); }
  .note { display: flex; align-items: center; gap: 10px; padding: 10px 12px; border-radius: 14px; background: rgba(195,101,60,.07); font-size: 12.5px; line-height: 1.45; color: #6E4A36; }
  .note :global(.ic) { flex: none; color: var(--accent); }
  .note span { flex: 1; min-width: 0; }
  .muted { margin: 2px 2px 0; font-size: 12.5px; color: var(--text2); line-height: 1.45; }

  .clients { margin-top: 4px; padding: 4px 4px 2px; }
  .clients .muted { margin-bottom: 8px; }
  .cl { display: flex; align-items: center; gap: 10px; min-height: 38px; padding: 0 4px; border-top: 1px solid var(--hair); }
  .cn { flex: 1; min-width: 0; font-size: 13.5px; white-space: nowrap; overflow: hidden; text-overflow: ellipsis; }

  @media (prefers-reduced-motion: reduce) {
    .meter, .fill, .sk::after, .dots i, .pulse, .btn.ico.spin :global(.ic) { animation: none; }
  }
  .tests { list-style: none; margin: 10px 0 2px; padding: 8px 10px; border-radius: 14px; background: var(--field); border: 1px solid var(--hair); display: grid; gap: 4px; }
  .tests li { display: grid; grid-template-columns: 20px auto 1fr; align-items: center; gap: 8px; min-height: 24px; font-size: 12.5px;
              animation: tin .28s var(--ease) both; animation-delay: calc(var(--i, 0) * 40ms); }
  .tests li b { font-weight: 600; color: var(--text); white-space: nowrap; }
  .tests li small { color: var(--text2); overflow: hidden; text-overflow: ellipsis; white-space: nowrap; min-width: 0; }
  .tests .tk { width: 18px; height: 18px; border-radius: 9px; display: grid; place-items: center; background: var(--keycap); color: var(--keycap-text); font-size: 11px; }
  .tests li.ok .tk { background: color-mix(in srgb, var(--ok) 22%, transparent); color: var(--ok-ink); }
  .tests li.bad .tk { background: color-mix(in srgb, var(--danger) 18%, transparent); color: var(--danger); }
  .tests li.bad small { color: var(--danger); white-space: normal; }
  .tests li.run, .tests li.sum { grid-template-columns: 1fr; color: var(--text2); padding-left: 28px; }
  .tests li.sum { color: var(--ok-ink); font-weight: 600; }
  .tests li.sum.bad { color: var(--danger); }
  @keyframes tin { from { opacity: 0; transform: translateY(4px); } }
</style>
