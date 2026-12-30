<script lang="ts">
  import { onMount } from 'svelte';
  import { Dashboard } from './dashboard.svelte';
  import { label, matches, tone } from './presentation';
  import Icon from './Icon.svelte';
  import SessionView from './SessionView.svelte';
  import Timeline from './Timeline.svelte';

  const desk = new Dashboard();
  let query = $state('');
  let data = $derived(desk.snapshot);
  let visible = $derived(matches(data?.sessions ?? [], query));
  let connected = $derived(desk.connected);
  let initial = $derived(!data && !desk.error);
  let brand = $derived(data?.brand || 'Superquinch');
  onMount(() => desk.start());
</script>

<svelte:head><title>{brand} · Sessions</title></svelte:head>

<div class="shell">
  <a class="skip" href="#content">Skip to session</a>
  <aside class="rail" aria-label="Session navigator">
    <div class="brand">
      <svg width="31" height="31" viewBox="0 0 32 32" aria-hidden="true">
        <circle cx="14" cy="14" r="11.5" stroke="currentColor" stroke-width="3" fill="none" />
        <path
          d="m14 14 14 14m-8-8h8"
          stroke="currentColor"
          stroke-width="3"
          fill="none"
          stroke-linecap="round"
        />
        <circle cx="14" cy="14" r="3" fill="currentColor" />
      </svg>
      <span>{brand}</span>
    </div>
    <div class="rail-heading">
      <h2>Sessions</h2>
      {#if data}<span class="rail-count">{data.sessions.length}</span>{/if}
    </div>
    <label class="field session-filter">
      <Icon name="search" />
      <input
        type="search"
        aria-label="Find a session"
        placeholder="Find session or profile"
        bind:value={query}
      />
    </label>
    <nav class="tree" aria-label="Sessions">
      {#each visible as row (row.id)}
        <button
          class="session-row"
          aria-current={row.id === desk.target ? 'true' : undefined}
          disabled={desk.busy}
          title={row.id}
          onclick={() => desk.select(row.id)}
        >
          {#if row.depth}
            <span class="elbow" aria-hidden="true">
              {#each Array(Math.min(4, row.depth)).keys() as index (index)}<i></i>{/each}
            </span>
            <span class="sr">Level {row.depth + 1}.</span>
          {/if}
          <span class="row-copy">
            <span class="row-top">
              <strong>{row.profile}</strong>
              {#if row.pending}<span class="pending">
                  <Icon name="lock" size={13} /><span class="sr">Pending approval</span>
                </span>{/if}
              <code>{row.id.slice(0, 8)}</code>
            </span>
            <span class="row-bottom">
              <span class="dot {tone(row.state)}"></span>
              <span>{label(row.state)}</span>
              <span class="provider">{row.provider}</span>
            </span>
          </span>
        </button>
      {:else}
        <p class="rail-note">
          {query ? 'No matching sessions.' : data ? 'No sessions yet.' : 'Waiting for the daemon.'}
        </p>
      {/each}
    </nav>
    {#if data}
      <details class="profiles">
        <summary>
          <Icon name="people" /><span>Profiles</span><span class="rail-count">
            {data.profiles.length}
          </span><Icon name="down" />
        </summary>
        <ul>
          {#each data.profiles as entry (entry.name)}
            <li><span>{entry.name}</span><code>{entry.provider}</code></li>
          {:else}<li>No profiles registered.</li>{/each}
        </ul>
      </details>
    {/if}
  </aside>

  <main id="content" tabindex="-1">
    <header class="topbar">
      <div class="breadcrumb">
        <Icon name="branch" size={17} />
        Sessions
        {#if desk.session}
          <Icon name="chevron" size={14} />
          <code title={desk.session.id}>{desk.session.id.slice(0, 8)}</code>
        {/if}
      </div>
      <div class="connection" role="status">
        <span class={['dot', { positive: connected, negative: !connected && !initial }]}></span>
        {connected ? 'Connected' : initial ? 'Connecting' : 'Disconnected'}
      </div>
      {#if data}
        <code class="revision" title="Daemon process and event cursor">
          PID {data.pid} · Cursor {data.cursor}
        </code>
      {/if}
      <button
        class="icon-button"
        aria-label="Refresh dashboard"
        title="Refresh dashboard"
        disabled={desk.busy}
        onclick={() => desk.refresh()}
      >
        <Icon name="refresh" size={17} />
      </button>
    </header>
    {#if !connected && !initial}
      <div class="notice error" role="alert">
        <Icon name="error" size={18} />
        <div>
          <strong>{desk.error || 'The dashboard has stopped receiving updates.'}</strong>
          <p>
            {data
              ? 'Showing the last snapshot. Actions are disabled.'
              : 'Start the local daemon to view sessions.'} Retrying automatically.
          </p>
        </div>
        <button disabled={desk.fetching} onclick={() => desk.refresh()}>Retry</button>
      </div>
    {/if}
    {#if desk.feedback}
      <div class={['notice', { error: desk.feedback.failed }]} role="status">
        <Icon name={desk.feedback.failed ? 'error' : 'check'} />
        <span>{desk.feedback.message}</span>
        <button
          class="icon-button"
          aria-label="Dismiss message"
          onclick={() => (desk.feedback = null)}
        >
          <Icon name="close" />
        </button>
      </div>
    {/if}
    {#if data && desk.session && desk.detail}
      {#key desk.session.id}
        <SessionView {desk} session={desk.session} detail={desk.detail} snapshot={data} />
      {/key}
    {:else if data && !data.sessions.length}
      <section class="starter">
        <h1>No sessions yet</h1>
        <p>Start a session from an editor or the CLI using this daemon.</p>
        {#if data.profiles.length === 0}<p>Register a provider profile first.</p>{/if}
        {#if data.events.length}
          <h2>Daemon timeline</h2>
          <Timeline events={data.events} earlier={data.earlier} />
        {/if}
      </section>
    {:else}
      <section class="empty">
        <Icon name="branch" size={34} />
        <h1>{initial || connected ? 'Loading sessions' : 'Waiting for the local daemon'}</h1>
        {#if !connected && !initial && data}
          <button onclick={() => desk.select(null)}>Return to available sessions</button>
        {/if}
      </section>
    {/if}
  </main>
</div>
