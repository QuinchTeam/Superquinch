<script module lang="ts">
  const labels: Record<string, string> = {
    codex: 'Codex',
    claude: 'Claude Code',
    antigravity: 'Antigravity',
  };
  export function providerName(provider: string) {
    return labels[provider] ?? provider;
  }
</script>

<script lang="ts">
  let { provider, large = false }: { provider: string; large?: boolean } = $props();
</script>

<span aria-hidden="true" class={['harness-mark', provider, { large }]}>
  <svg
    viewBox="0 0 28 28"
    fill="none"
    width="22"
    height="22"
    stroke="currentColor"
    stroke-linecap="round"
    stroke-linejoin="round"
    stroke-width="2.4"
  >
    {#if provider === 'codex'}
      <path
        d="m7.5 10 4.5 4-4.5 4m7-.5h6M3 11l1.5-4Q5 5 7 5h14q2 0 2.5 2L25 11M3 17l1.5 4Q5 23 7 23h14q2 0 2.5-2l1.5-4"
      />
    {:else if provider === 'claude'}
      <path
        stroke-width="3"
        d="m14 14-1-11m1 11 4-10m-4 10 9-6m-9 6 11-1m-11 1 10 5m-10-5 6 9m-6-9 1 11m-1-11-5 10m5-10-9 6m9-6L3 15m11-1L4 9m10 5L8 5"
      />
    {:else if provider === 'antigravity'}
      <path stroke-width="3.6" d="M3 20Q7.5 20 11 9c1.6-5 4.4-5 6 0q3.5 11 8 11" />
      <path d="m12 19 2-3 2 3" />
    {:else}
      <path d="M5 6h18v16H5zM10 13v2m8-2v2M14 2v4" />
    {/if}
  </svg>
</span>
