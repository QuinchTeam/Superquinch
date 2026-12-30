<script lang="ts">
  import type { Studio } from './studio.svelte';
  import ClaudeActions from './ClaudeActions.svelte';
  import HarnessMark from './HarnessMark.svelte';

  let {
    studio,
    selection = null,
    lead = null,
  }: { studio: Studio; selection?: string | null; lead?: string | null } = $props();
  let selected = $state('');
  const account = $derived(
    studio.direct.find((p) => p.name === (selected || studio.directName))?.name ??
      studio.direct[0]?.name ??
      '',
  );
</script>

<div class="direct-session">
  <label class="inline-picker">
    <HarnessMark provider="claude" />
    <span>Account</span>
    <select
      aria-label="Claude Code account"
      value={account}
      disabled={studio.locked}
      onchange={(e) => (selected = e.currentTarget.value)}
    >
      {#each studio.direct as item (item.name)}
        <option value={item.name}>{item.name}</option>
      {/each}
    </select>
  </label>
  <p class="hint">
    {lead
      ? 'Opens the same folder in a separate terminal. No messages are shared.'
      : 'Chat directly in Claude Code. Your messages and approvals stay in that terminal.'}
  </p>
  {#key account}
    <ClaudeActions {studio} name={account} {selection} {lead} />
  {/key}
</div>
