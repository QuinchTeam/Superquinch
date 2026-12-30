<script lang="ts">
  import type { JournalEntry } from './native';
  import { label, tone } from './presentation';
  import Icon, { type IconName } from './Icon.svelte';

  let { events, earlier }: { events: JournalEntry[]; earlier: boolean } = $props();
  let search = $state('');
  let category = $state('');
  let kinds = $derived(
    [...new Set([...events.map((event) => event.kind), category].filter(Boolean))].sort(),
  );
  let query = $derived(search.trim().toLowerCase());
  let visible = $derived(
    events
      .filter(
        (item) =>
          (!category || item.kind === category) &&
          [item.title, item.detail, item.kind, String(item.cursor)].some((text) =>
            text.toLowerCase().includes(query),
          ),
      )
      .reverse(),
  );
  const icons: Record<string, IconName> = {
    session: 'branch',
    task: 'task',
    message: 'message',
    approval: 'lock',
    check: 'check',
    plan: 'timeline',
    workspace: 'folder',
    profile: 'people',
    error: 'error',
    tool: 'activity',
    memory: 'panel',
  };
</script>

<h2 class="sr">Timeline</h2>
<div class="filters">
  <label class="field">
    <Icon name="search" />
    <input
      type="search"
      aria-label="Search timeline"
      placeholder="Search timeline"
      bind:value={search}
    />
  </label>
  <label class="kind-filter">
    <select aria-label="Filter by event type" bind:value={category}>
      <option value="">All events</option>
      {#each kinds as kind (kind)}<option value={kind}>{label(kind)}</option>{/each}
    </select>
    <Icon name="down" size={15} />
  </label>
</div>
{#if visible.length}
  <div class="list-heading">
    <span>{visible.length} {visible.length === 1 ? 'event' : 'events'}</span>
    <span>Newest first</span>
  </div>
  <ol class="timeline" aria-label="Session timeline">
    {#each visible as item (item.cursor)}
      <li>
        <span class="entry-icon {tone(item.kind)}">
          <Icon name={icons[item.kind] ?? 'activity'} />
        </span>
        <div>
          <h3>{item.title}</h3>
          {#if item.detail}<p class="plain">{item.detail}</p>{/if}
        </div>
        <code title="Event cursor">#{item.cursor}</code>
      </li>
    {/each}
  </ol>
{:else}
  <div class="blank">
    <Icon name="timeline" size={26} />
    <h3>{events.length ? 'No matching events' : 'No events recorded'}</h3>
    {#if search || category}
      <button
        onclick={() => {
          search = '';
          category = '';
        }}
      >
        Clear filters
      </button>
    {/if}
  </div>
{/if}
{#if earlier}<p class="cutoff">Earlier events are outside this timeline window.</p>{/if}
