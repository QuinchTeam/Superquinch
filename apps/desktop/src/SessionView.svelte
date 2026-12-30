<script lang="ts">
  import type { Dashboard } from './dashboard.svelte';
  import type { Detail, Session, Snapshot } from './native';
  import { label, subtree, tone } from './presentation';
  import Icon from './Icon.svelte';
  import ReviewDialog, { type Review } from './ReviewDialog.svelte';
  import Timeline from './Timeline.svelte';

  let {
    desk,
    session,
    detail,
    snapshot,
  }: {
    desk: Dashboard;
    session: Session;
    detail: Detail;
    snapshot: Snapshot;
  } = $props();
  const views = ['Timeline', 'Work', 'Activity'] as const;
  let view = $state<(typeof views)[number]>('Timeline');
  let inspect = $state(false);
  let review = $state.raw<Review | null>(null);
  let task = $derived(session.task);
  let request = $derived(detail.approval);
  let plan = $derived(detail.plan);
  let canChange = $derived(plan?.can_change && plan.affected.includes(session.id));
  let counts = $derived([
    snapshot.events.length,
    detail.assignments.length,
    detail.activity.length,
  ]);
</script>

<section class="session-head" aria-label="Selected session">
  <div class="session-title">
    <div>
      <div class="title-line">
        <h1>{session.profile}</h1>
        <span class="badge {tone(session.state)}">
          <span class="dot"></span>{label(session.state)}
        </span>
      </div>
      <div class="session-meta">
        <span>{session.provider}</span>
        {#if session.editor}<span>Editor session</span>{/if}
        <span>{session.queued} queued</span>
        {#if desk.connected}
          <span class={{ live: session.running }}>
            {session.running ? 'Live turn' : 'No live turn'}
          </span>
          {#if plan}
            <span class={{ attention: plan.paused }}>
              {plan.paused ? 'Plan paused' : 'Scheduling enabled'}{canChange
                ? ''
                : ' · controls unavailable'}
            </span>
          {/if}
        {:else}<span>Last known state</span>{/if}
      </div>
    </div>
    <button
      class="inspect-toggle"
      aria-expanded={inspect}
      aria-controls="inspector"
      onclick={() => (inspect = !inspect)}
    >
      <Icon name="panel" />{inspect ? 'Back to session' : 'Details'}
    </button>
  </div>
  {#if canChange || detail.can_cancel || (task && (detail.can_steer || detail.can_interrupt)) || detail.can_arm || detail.armed}
    <div class="actions">
      {#if plan && canChange}
        {const current = $derived(plan)}
        <button
          disabled={!desk.ready}
          onclick={() =>
            (review = {
              kind: 'plan',
              affected: current.affected,
              action: {
                kind: 'control_plan',
                session: session.id,
                plan: current.id,
                revision: current.revision,
                cursor: snapshot.cursor,
                paused: !current.paused,
              },
            })}
        >
          <Icon name={plan.paused ? 'resume' : 'pause'} />
          {plan.paused ? 'Resume plan' : 'Pause plan'}
        </button>
      {/if}
      {#if detail.can_steer && task}
        {const currentTask = $derived(task)}
        <button
          class="primary"
          disabled={!desk.ready}
          onclick={() => (review = { kind: 'steer', task: currentTask })}
        >
          <Icon name="steer" />Redirect
        </button>
      {/if}
      {#if detail.can_arm && !detail.armed && !request}
        <button
          disabled={!desk.ready}
          title="Listen for a single tool request without granting permission"
          onclick={() => desk.send({ kind: 'arm', session: session.id })}
        >
          <Icon name="lock" />Listen for approval
        </button>
      {/if}
      {#if detail.armed && desk.connected}
        <span class="listening">
          <Icon name="lock" size={14} />Listening once · Switching sessions stops listening
        </span>
      {/if}
      {#if detail.can_interrupt && task}
        {const currentTask = $derived(task)}
        <button
          disabled={!desk.ready}
          onclick={() => desk.send({ kind: 'interrupt', session: session.id, task: currentTask })}
        >
          <Icon name="stop" />Interrupt turn
        </button>
      {/if}
      {#if detail.can_cancel}
        <button
          class="danger-text"
          disabled={!desk.ready}
          onclick={() =>
            (review = {
              kind: 'cancel',
              cursor: snapshot.cursor,
              affected: subtree(snapshot.sessions, session.id),
            })}
        >
          <Icon name="cancel" />Cancel session
        </button>
      {/if}
    </div>
  {/if}
  {#if request && desk.connected}
    {const approval = $derived(request)}
    <div class="approval-bar">
      <Icon name="lock" size={18} />
      <div>
        <strong>{approval.tool}</strong>
        <p>{desk.remaining ? 'Approval requested' : 'Request expired'}</p>
      </div>
      <code>{desk.remaining}s</code>
      <button disabled={!desk.canDecide} onclick={() => (review = { kind: 'approval', approval })}>
        Review
      </button>
    </div>
  {:else if session.pending && desk.connected}
    <p class="waiting">Approval pending. Only the active listener can review the request.</p>
  {/if}
</section>

<div class={['session-grid', { 'show-inspector': inspect }]}>
  <section class="session-content" aria-label="Session history">
    <div class="views" role="group" aria-label="View">
      {#each views as name, i (name)}
        <button aria-pressed={view === name} onclick={() => (view = name)}>
          {name} <span>{counts[i]}</span>
        </button>
      {/each}
    </div>
    {#key view}
      <div class="scroll">
        {#if view === 'Timeline'}
          <Timeline events={snapshot.events} earlier={snapshot.earlier} />
        {:else if view === 'Work'}
          <section class="records">
            <h2><Icon name="folder" />Workspaces</h2>
            {#each detail.workspaces as workspace (workspace.task)}
              <div class="workspace">
                <div>
                  <strong>{workspace.repository}</strong>
                  <span class="hint">{label(workspace.state)}</span>
                  <code>{workspace.branch}</code>
                  <small>Task {workspace.task}</small>
                </div>
                {#if workspace.can_diff}
                  <button
                    disabled={!desk.ready}
                    onclick={() => (review = { kind: 'diff', workspace })}
                  >
                    <Icon name="diff" />Inspect diff
                  </button>
                {/if}
              </div>
            {:else}<p>No linked workspaces.</p>{/each}
          </section>
          {@render records('Assignments', detail.assignments, 'No assignments recorded.')}
          {@render records('Verification', detail.checks, 'No check results reported.')}
        {:else}
          {@render records(
            'Provider activity',
            detail.activity,
            'No activity reported by this provider.',
          )}
        {/if}
      </div>
    {/key}
  </section>

  <aside class="inspector" id="inspector" aria-label="Session details">
    <section>
      <h2><Icon name="branch" />Session details</h2>
      <dl>
        <div>
          <dt>Provider</dt>
          <dd>{session.provider}</dd>
        </div>
        <div>
          <dt>Profile</dt>
          <dd>{session.profile}</dd>
        </div>
        <div class="stack">
          <dt>Session ID</dt>
          <dd><code>{session.id}</code></dd>
        </div>
        {#if session.parent}
          {const parent = $derived(session.parent)}
          <div>
            <dt>Parent</dt>
            <dd>
              <button
                class="link"
                title={parent}
                disabled={desk.busy || !snapshot.sessions.some((s) => s.id === parent)}
                onclick={() => desk.select(parent)}
              >
                <code>{parent.slice(0, 8)}</code><Icon name="arrow" size={14} />
              </button>
            </dd>
          </div>
        {/if}
        {#if task}<div class="stack">
            <dt>Current task</dt>
            <dd><code>{task}</code></dd>
          </div>{/if}
      </dl>
    </section>
    <section>
      <h2><Icon name="activity" />Usage &amp; budgets</h2>
      {#if detail.metrics.length}
        <dl>
          {#each detail.metrics as metric, i (i)}
            <div>
              <dt>{metric.label}</dt>
              <dd class={{ unknown: !metric.value || metric.value.toLowerCase() === 'unknown' }}>
                {metric.value || 'Unknown'}
              </dd>
            </div>
          {/each}
        </dl>
      {:else}<p>Usage has not been reported.</p>{/if}
    </section>
    <section>
      <h2><Icon name="task" />Work summary</h2>
      <dl>
        <div>
          <dt>Assignments</dt>
          <dd>{detail.assignments.length}</dd>
        </div>
        <div>
          <dt>Workspaces</dt>
          <dd>{detail.workspaces.length}</dd>
        </div>
        <div>
          <dt>Checks</dt>
          <dd>{detail.checks.length}</dd>
        </div>
      </dl>
      <button
        class="link"
        onclick={() => {
          view = 'Work';
          inspect = false;
        }}
      >
        View work <Icon name="arrow" size={15} />
      </button>
    </section>
  </aside>
</div>

{#if review}
  <ReviewDialog {desk} {review} session={session.id} close={() => (review = null)} />
{/if}

{#snippet records(heading: string, rows: string[], fallback: string)}
  <section class="records">
    <h2>
      <Icon
        name={heading === 'Verification'
          ? 'check'
          : heading === 'Assignments'
            ? 'task'
            : 'activity'}
      />{heading}
    </h2>
    {#if rows.length}
      <ul>
        {#each rows as entry, i (i)}<li class="plain">{entry}</li>{/each}
      </ul>
    {:else}<p>{fallback}</p>{/if}
  </section>
{/snippet}
