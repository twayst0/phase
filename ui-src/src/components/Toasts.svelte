<script lang="ts">
  import { S } from '../lib/store.svelte';
  import Sheet from './Sheet.svelte';
  import Icon from './Icon.svelte';
  let last = $derived(S.toasts.at(-1));
</script>

<Sheet open={!!last} width={440} radius={20} label="notice">
  {#key last?.id}
    <div class="tt k-{last?.kind}" role="status">
      <Icon name={last?.kind === 'ok' ? 'check' : last?.kind === 'error' ? 'warn' : 'info'} size={16} />
      <span>{last?.text}</span>
    </div>
  {/key}
</Sheet>

<style>
  .tt { display: flex; align-items: flex-start; gap: 10px; padding: 13px 18px; font-size: 13.5px; line-height: 1.45; animation: in .3s var(--ease) both; }
  @keyframes in { from { opacity: 0; transform: translateY(4px); } }
  .tt :global(.ic) { flex: none; margin-top: 1px; color: var(--accent); }
  .k-ok :global(.ic) { color: var(--ok-ink); }
  .k-error :global(.ic), .k-error { color: var(--danger); }
  .k-warn :global(.ic) { color: #B07A22; }
  @media (prefers-reduced-motion: reduce) { .tt { animation: none; } }
</style>
