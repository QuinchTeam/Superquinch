<script lang="ts">
  import type { TeamConfig } from './native';
  import type { Account } from './coordination';
  import { grant, memberLimit } from './coordination';
  import { providerName } from './HarnessMark.svelte';
  import TurnControls from './TurnControls.svelte';
  import Icon from './Icon.svelte';

  let {
    config = $bindable(),
    accounts,
    disabled = false,
  }: { config: TeamConfig; accounts: Account[]; disabled?: boolean } = $props();
  const approved = $derived(config.recruits.length);
  const unavailable = $derived(
    config.recruits.filter((r) => !accounts.some((p) => p.name === r.profile)),
  );
  function remove(name: string) {
    config.recruits = config.recruits.filter((r) => r.profile !== name);
  }
</script>

<details class="access">
  <summary>
    <Icon name="network" size={15} />
    <span>
      <strong>Worker access</strong>
      <small>
        {approved}
        {approved === 1 ? 'account' : 'accounts'} · Up to {config.limit}
        {config.limit === 1 ? 'task' : 'tasks'}
      </small>
    </span>
    <Icon name="chevron" size={13} />
  </summary>
  <div class="access-body">
    <p>
      The lead can send assignments to selected accounts and receive their reports. New workers use
      the defaults below.
    </p>
    <label class="limit">
      Tasks per request
      <select bind:value={config.limit} {disabled}>
        {#each [1, 2, 3, 4, 5, 6, 7] as count (count)}
          <option value={count}>{count}</option>
        {/each}
      </select>
    </label>
    {#each accounts as p (p.name)}
      {const index = $derived(config.recruits.findIndex((r) => r.profile === p.name))}
      <div class="account">
        <label>
          <input
            type="checkbox"
            disabled={disabled || (index < 0 && memberLimit(config))}
            checked={index >= 0}
            onchange={(e) =>
              e.currentTarget.checked ? grant(config, p.name, !!p.direct) : remove(p.name)}
          />
          <span>
            <strong>{p.name}</strong><small>
              {providerName(p.provider)}{p.direct ? ' · Manual handoff' : ''}
            </small>
          </span>
        </label>
        {#if index >= 0}
          <TurnControls
            scope={p.direct ? 'Claude handoff' : 'New workers'}
            profile={p.name}
            provider={p.provider}
            {disabled}
            bind:settings={config.recruits[index]!.settings}
          />
        {/if}
      </div>
    {/each}
    {#each unavailable as r (r.profile)}
      <button type="button" class="link" {disabled} onclick={() => remove(r.profile)}>
        Remove unavailable account · {r.profile}
      </button>
    {/each}
    {#if config.recruits.some((r) => r.handoff)}
      <p>Claude Code opens on your click. You choose what to copy and return.</p>
    {/if}
    <p>Changes apply to the next message. Active work continues.</p>
  </div>
</details>

<style>
  .access {
    font-size: 0.88rem;
    margin: 6px 0 12px;
    min-width: 0;
    border: 1px solid var(--line);
    border-radius: 10px;
  }
  summary,
  .limit,
  .account label {
    display: flex;
    gap: 8px;
    align-items: center;
    cursor: pointer;
    min-width: 0;
  }
  summary {
    padding: 10px 11px;
    color: var(--muted);
  }
  summary::-webkit-details-marker {
    display: none;
  }
  summary:hover {
    color: var(--ink);
  }
  summary > span {
    display: flex;
    align-items: baseline;
    gap: 2px 8px;
    justify-content: space-between;
    flex-wrap: wrap;
    flex: 1;
    color: var(--ink);
  }
  summary :global(svg:last-child) {
    transition: transform 0.15s;
  }
  .access[open] summary :global(svg:last-child) {
    transform: rotate(90deg);
  }
  small,
  p {
    font-size: 0.83rem;
    color: var(--muted);
    overflow-wrap: anywhere;
  }
  .access-body {
    padding: 0 11px 12px;
    display: grid;
    gap: 10px;
    grid-template-columns: minmax(0, 1fr);
  }
  .access-body p {
    margin: 0;
  }
  .limit {
    justify-content: space-between;
  }
  .limit select {
    width: auto;
    min-width: 55px;
    padding: 3px 8px;
    background: var(--surface);
    color: var(--ink);
    border: 1px solid var(--border);
    border-radius: 7px;
  }
  .account {
    border-top: 1px solid var(--line);
    padding-top: 9px;
  }
  input {
    accent-color: var(--accent);
    width: 16px;
    height: 16px;
    flex: none;
  }
  .account span {
    display: flex;
    gap: 0 8px;
    flex-wrap: wrap;
    align-items: baseline;
    min-width: 0;
    overflow-wrap: anywhere;
  }
  .account label {
    margin-bottom: 3px;
  }
</style>
