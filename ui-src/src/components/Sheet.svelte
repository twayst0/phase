<script lang="ts">
  // A card that unfolds from the bar like a sheet. Opening: lay out invisibly → grow the window
  // (set_shape) → unfold. Closing: fold → remove → shrink the window. transform/opacity/filter only.
  import { tick, untrack, type Snippet } from 'svelte';
  import { reshape } from '../lib/shape';

  let {
    open,
    width = 440,
    radius = 20,
    align = 'center',
    offset = 0,
    tone = '',
    label = '',
    children,
  }: {
    open: boolean;
    width?: number;
    radius?: number;
    align?: 'center' | 'end' | 'start';
    offset?: number;
    tone?: string;
    label?: string;
    children: Snippet;
  } = $props();

  let mounted = $state(false);
  let phase = $state<'pending' | 'in' | 'shown' | 'out'>('pending');
  let gen = 0;

  async function show() {
    if (mounted && phase !== 'out') return;
    const my = ++gen;
    mounted = true;
    phase = 'pending';
    await tick();
    await reshape();
    if (my !== gen) return;
    phase = 'in';
  }

  async function hide() {
    const my = ++gen;
    if (!mounted) return;
    phase = 'out';
    await new Promise(r => setTimeout(r, matchMedia('(prefers-reduced-motion: reduce)').matches ? 90 : 210));
    if (my !== gen) return;
    mounted = false;
    await tick();
    await reshape();
  }

  $effect(() => {
    const o = open;
    untrack(() => (o ? show() : hide()));
  });
</script>

{#if mounted}
  <section
    class="sheet {phase} {tone}"
    class:end={align === 'end'}
    class:start={align === 'start'}
    style="width:{width}px; --off:{offset}px; border-radius:{radius}px"
    data-surface
    data-radius={radius}
    aria-label={label || undefined}
    onanimationend={e => { if (e.target === e.currentTarget && phase === 'in') phase = 'shown'; }}
  >
    {@render children()}
  </section>
{/if}

<style>
  .sheet {
    position: relative;
    flex: none;
    align-self: center;
    background: var(--card);
    border: 1px solid var(--hair);
    box-shadow: var(--shadow);
    transform-origin: 50% 100%;
    overflow: hidden;
    color: var(--text);
  }
  .sheet::before {
    /* top sheen */
    content: '';
    position: absolute;
    inset: 0 0 auto 0;
    height: 46px;
    background: linear-gradient(180deg, rgba(255, 255, 255, .5), rgba(255, 255, 255, 0));
    pointer-events: none;
  }
  .sheet.end { align-self: flex-end; margin-right: var(--off); }
  .sheet.start { align-self: flex-start; margin-left: var(--off); }
  /* v1.4: below the bar (it rests in the upper half of the screen) the card unfolds downwards */
  :global(.flip) .sheet { transform-origin: 50% 0; --rise: -10px; --sink: -6px; }
  .pending { opacity: 0; }
  /* v1.2: calmer — one uniform scale (text never squishes), no overshoot wobble, shorter */
  .in { animation: unfold 340ms cubic-bezier(.2,.8,.25,1) both; will-change: transform, opacity; }
  .out { animation: fold 170ms var(--ease-in) both; pointer-events: none; will-change: transform, opacity; }
  .in :global(.unfold-content) { animation: content-in 320ms var(--ease) 50ms both; }
  @keyframes unfold {
    0% { opacity: 0; transform: translateY(var(--rise, 10px)) scale(.97); }
    60% { opacity: 1; }
    100% { opacity: 1; transform: none; }
  }
  @keyframes content-in {
    from { opacity: 0; transform: translateY(4px); }
    to { opacity: 1; transform: none; }
  }
  @keyframes fold {
    from { opacity: 1; transform: none; }
    to { opacity: 0; transform: translateY(var(--sink, 6px)) scale(.985); }
  }
  @media (prefers-reduced-motion: reduce) {
    .in { animation: fade 160ms linear both; }
    .out { animation: fade 90ms linear reverse both; }
    .in :global(.unfold-content) { animation: none; }
    @keyframes fade { from { opacity: 0; } to { opacity: 1; } }
  }
</style>
