<script lang="ts">
  import { onMount } from 'svelte';
  import { Studio } from './studio.svelte';
  import { label, matches, tone } from './presentation';
  import Icon from './Icon.svelte';
  import SessionView from './SessionView.svelte';
  import HarnessHub from './HarnessHub.svelte';
  import NewSession from './NewSession.svelte';
  import Chat from './Chat.svelte';

  const studio = new Studio();
  const desk = studio.desk;
  let query = $state('');
  let data = $derived(desk.snapshot);
  let connected = $derived(desk.connected);
  let initial = $derived(!data && !desk.error);
  let brand = $derived(data?.brand || 'Superquinch');
  let grouped = $derived(new Set(studio.chats.flatMap((c) => c.members)));
  let filtered = $derived(matches(studio.sessions, query));
  let visible = $derived(filtered.filter((row) => !grouped.has(row.id)));
  let rooms = $derived(
    studio.chats.filter(
      (c) =>
        !query ||
        c.title?.toLowerCase().includes(query.trim().toLowerCase()) ||
        filtered.some((row) => c.members.includes(row.id)),
    ),
  );
  let view = $derived(studio.view);
  let showSessions = $state(false);
  const mapping = $derived(view === 'chat' && !!studio.room);
  const mini = $derived(mapping && !showSessions);
  const sessionTitle = $derived(
    studio.current?.title ??
      studio.sessions.find((row) => row.id === studio.lead)?.profile ??
      'Session',
  );
  let subtitle = $derived(
    {
      auto: 'Sessions',
      inspect: 'Session details',
      chat: 'Chat',
      new: 'New session',
      harnesses: 'Harnesses',
    }[view],
  );
  onMount(() => studio.start());

  function refresh() {
    void desk.refresh();
    void studio.refresh();
  }
</script>

<svelte:head><title>{brand} · {subtitle}</title></svelte:head>

<div class={['shell', { mapping, mini }]} data-theme={studio.theme}>
  <a class="skip" href="#content">Skip to session</a>
  <aside class="rail" aria-label="Session navigator">
    <div class="brand">
      <span class="brand-symbol" aria-hidden="true"></span>
      <span class={mini ? 'sr' : undefined}>{brand}</span>
    </div>
    <div class="rail-options">
      {#if mapping}
        <button
          class="nav-item sessions-toggle"
          aria-label={mini ? 'Show sessions' : 'Hide sessions'}
          aria-expanded={!mini}
          title={mini ? 'Show sessions' : 'Hide sessions'}
          onclick={() => (showSessions = !showSessions)}
        >
          <Icon name="sidebar" size={19} />{#if !mini}Hide sessions{/if}
        </button>
      {/if}
      <button
        class="primary new-button"
        title="New session"
        disabled={studio.locked}
        onclick={() => studio.navigate('new')}
      >
        <Icon name="plus" size={18} /><span class={mini ? 'sr' : undefined}>New session</span>
      </button>
      <button
        class="nav-item"
        title="Harnesses"
        disabled={studio.locked}
        aria-current={view === 'harnesses' ? 'page' : undefined}
        onclick={() => studio.navigate('harnesses')}
      >
        <Icon name="plug" size={18} /><span class={mini ? 'sr' : undefined}>Harnesses</span><span
          class="rail-count"
        >
          {studio.accountCount}
        </span>
      </button>
    </div>
    {#if !mini}
      <div class="rail-heading">
        <h2>Sessions</h2>
        {#if data}<span class="rail-count">
            {studio.chats.length + studio.sessions.filter((s) => !grouped.has(s.id)).length}
          </span>{/if}
      </div>
      <label class="field session-filter">
        <Icon name="search" />
        <input
          type="search"
          aria-label="Find a session"
          placeholder="Find a session"
          bind:value={query}
        />
      </label>
      <nav class="tree" aria-label="Sessions">
        {#each rooms as room (room.lead)}
          {const lead = $derived(studio.sessions.find((s) => s.id === room.lead))}
          {const team = $derived(studio.sessions.filter((s) => room.members.includes(s.id)))}
          {const live = $derived(team.filter((s) => s.running).length)}
          {const pending = $derived(team.some((s) => s.pending))}
          <button
            class="session-row room-row"
            aria-current={room.lead === studio.lead ? 'true' : undefined}
            disabled={studio.locked}
            title={room.title ? room.title + ' · ' + room.lead : room.lead}
            onclick={() => {
              showSessions = false;
              studio.navigate('chat', room.lead);
            }}
          >
            <Icon name="message" size={17} />
            <span class="row-copy">
              <span class="row-top">
                <strong>{room.title ?? lead?.profile ?? 'Session'}</strong><code>
                  {room.lead.slice(0, 6)}
                </code>
              </span>
              <span class="row-bottom">
                <span class={['dot', { positive: live, attention: pending }]}></span>
                {pending
                  ? 'Approval'
                  : live
                    ? `${live} active`
                    : room.title
                      ? (lead?.profile ?? 'Chat')
                      : 'Chat'} · {room.members.length}
                {room.members.length === 1 ? 'agent' : 'agents'}
              </span>
            </span>
          </button>
        {/each}
        {#if visible.length && studio.chats.length}<span class="other-heading">
            Other sessions
          </span>{/if}
        {#each visible as row (row.id)}
          <button
            class="session-row"
            aria-current={view === 'inspect' && row.id === desk.target ? 'true' : undefined}
            disabled={studio.locked}
            title={row.id}
            onclick={() => studio.navigate('inspect', row.id)}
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
                <span>{label(row.state)}</span><span class="provider">{row.provider}</span>
              </span>
            </span>
          </button>
        {/each}
        {#if !rooms.length && !visible.length}
          <p class="rail-note">
            {query
              ? 'No matching sessions.'
              : data
                ? 'No sessions yet.'
                : 'Waiting for the service.'}
          </p>
        {/if}
      </nav>
    {/if}
    <div class="rail-footer">
      <button
        class="nav-item"
        title={studio.theme === 'dark' ? 'Light mode' : 'Dark mode'}
        onclick={() => studio.switchTheme()}
      >
        <Icon name={studio.theme === 'dark' ? 'sun' : 'moon'} size={18} />
        <span class={mini ? 'sr' : undefined}>
          {studio.theme === 'dark' ? 'Light mode' : 'Dark mode'}
        </span>
      </button>
    </div>
  </aside>

  <main id="content" tabindex="-1">
    <header class="topbar">
      <div class="breadcrumb">
        {#if view === 'inspect' && studio.lead}
          <button
            class="link"
            disabled={studio.locked}
            onclick={() => studio.navigate('chat', studio.lead)}
          >
            <Icon name="back" />Chat
          </button>
          <Icon name="chevron" size={14} />
        {:else}
          <Icon
            name={view === 'chat' ? 'network' : view === 'harnesses' ? 'plug' : 'branch'}
            size={17}
          />
        {/if}
        {#if mapping}<h1 title={sessionTitle}>{sessionTitle}</h1>{:else}<span>{subtitle}</span>{/if}
        {#if view === 'inspect' && desk.session}
          <Icon name="chevron" size={14} /><code title={desk.session.id}>
            {desk.session.id.slice(0, 8)}
          </code>
        {:else if view === 'chat' && studio.lead}
          <Icon name="chevron" size={14} /><code title={studio.lead}>
            {studio.lead.slice(0, 8)}
          </code>
        {/if}
      </div>
      <div
        class="connection"
        role="status"
        title={data ? `PID ${data.pid} · Event ${data.cursor}` : ''}
      >
        <span class={['dot', { positive: connected, negative: !connected && !initial }]}></span>
        {connected ? 'Connected' : initial ? 'Connecting' : 'Disconnected'}
      </div>
      {#if connected && !studio.legacy}
        <button
          class="icon-button"
          title="Stop local service when idle"
          aria-label="Stop local service"
          disabled={studio.locked || !studio.ready}
          onclick={() => studio.stopService()}
        >
          <Icon name="power" size={16} />
        </button>
      {/if}
      <button
        class="icon-button"
        aria-label="Refresh dashboard"
        title="Refresh dashboard"
        disabled={desk.busy}
        onclick={refresh}
      >
        <Icon name="refresh" size={17} />
      </button>
    </header>
    {#if !connected && !initial && data && !studio.stoppedLocally}
      <div class="notice error" role="alert">
        <Icon name="error" size={18} />
        <div>
          <strong>{desk.error || 'Updates stopped.'}</strong>
          <p>Showing the last snapshot. Actions are disabled.</p>
        </div>
        <button disabled={studio.serviceBusy} onclick={() => studio.service()}>Reconnect</button>
      </div>
    {/if}
    {#if studio.legacy && connected && !studio.serviceBusy}
      <div class="notice warning" role="status">
        <Icon name="error" size={18} />
        <div>
          <strong>Restart the service to enable automatic team routing.</strong>
          <p>Finish active work and keep other clients idle before restarting.</p>
        </div>
        <button disabled={studio.locked} onclick={() => studio.service(true)}>
          Restart service
        </button>
      </div>
    {:else if studio.readError && connected && !studio.serviceBusy}
      <div class="notice error" role="alert">
        {studio.readError}<button onclick={refresh}>Retry</button>
      </div>
    {/if}
    {#if studio.problem || desk.feedback}
      <div class={['notice', { error: !!studio.problem || desk.feedback?.failed }]} role="status">
        <Icon name={studio.problem || desk.feedback?.failed ? 'error' : 'check'} />
        <span>{studio.problem || desk.feedback?.message}</span>
        <button
          class="icon-button"
          aria-label="Dismiss message"
          onclick={() => {
            studio.problem = '';
            desk.feedback = null;
          }}
        >
          <Icon name="close" />
        </button>
      </div>
    {/if}
    {#if !data || (studio.stoppedLocally && !connected)}
      <section class="empty launch">
        <img src="/mark.svg" alt="" width="66" height="66" />
        <h1>{initial ? 'Opening ' + brand : 'Start ' + brand}</h1>
        {#if !initial}
          <p>The local service keeps your sessions running when you close this window.</p>
          <button class="primary" disabled={studio.serviceBusy} onclick={() => studio.service()}>
            <Icon name="resume" />{studio.serviceBusy ? 'Starting…' : 'Start local service'}
          </button>
        {/if}
      </section>
    {:else if view === 'inspect' && desk.session && desk.detail}
      {#key desk.session.id}
        <SessionView {desk} session={desk.session} detail={desk.detail} snapshot={data} />
      {/key}
    {:else if view === 'harnesses' || (view === 'new' && !studio.accountCount)}
      <HarnessHub {studio} />
    {:else if view === 'new'}
      <NewSession {studio} />
    {:else if view === 'chat' && studio.room}
      {#key studio.room.lead}
        <Chat {studio} room={studio.room} />
      {/key}
    {:else}
      <section class="empty">
        <Icon name="branch" size={34} />
        <h1>Loading session</h1>
      </section>
    {/if}
  </main>
</div>
