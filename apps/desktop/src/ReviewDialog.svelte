<script module lang="ts">
  import type { Approval, PlanAction, Session, Workspace } from './native';

  export type Review =
    | { kind: 'plan'; action: PlanAction; affected: string[] }
    | { kind: 'cancel'; cursor: number; affected: Session[] }
    | { kind: 'steer'; task: string }
    | { kind: 'approval'; approval: Approval }
    | { kind: 'diff'; workspace: Workspace };

  const titles = {
    cancel: 'Cancel this session?',
    steer: 'Redirect the current turn',
    approval: 'Review tool request',
    diff: 'Workspace diff',
  };
  const parts = ['unstaged', 'staged', 'committed'] as const;
</script>

<script lang="ts">
  import { onMount, untrack } from 'svelte';
  import { failure, type Dashboard } from './dashboard.svelte';
  import { diff, type Patch, type Action } from './native';
  import { steeringError, label } from './presentation';
  import Icon from './Icon.svelte';

  let {
    desk,
    session,
    review,
    close,
  }: {
    desk: Dashboard;
    session: string;
    review: Review;
    close: () => void;
  } = $props();
  let dialog: HTMLDialogElement;
  let text = $state('');
  let error = $state('');
  let patch = $state.raw<Patch | null>(null);
  let section = $state<(typeof parts)[number]>('unstaged');
  const pid = untrack(() => desk.snapshot?.pid);
  let invalidated = $state(false);
  let valid = $derived.by(() => {
    if (!desk.ready || desk.target !== session || pid !== desk.snapshot?.pid) return false;
    switch (review.kind) {
      case 'plan': {
        const current = desk.detail?.plan;
        return (
          desk.canControlPlan(review.action) &&
          current?.affected.length === review.affected.length &&
          review.affected.every((id, i) => current.affected[i] === id)
        );
      }
      case 'cancel':
        return desk.detail?.can_cancel && desk.snapshot?.cursor === review.cursor;
      case 'steer':
        return desk.detail?.can_steer && desk.session?.task === review.task;
      case 'approval': {
        const before = review.approval;
        const now = desk.detail?.approval;
        return (
          desk.canDecide &&
          now?.id === before.id &&
          now.task === before.task &&
          now.tool === before.tool &&
          now.workspace === before.workspace &&
          now.arguments === before.arguments
        );
      }
      case 'diff': {
        const before = review.workspace;
        return desk.detail?.workspaces.some(
          (w) =>
            w.can_diff &&
            w.task === before.task &&
            w.repository === before.repository &&
            w.branch === before.branch,
        );
      }
    }
  });

  // Lost authority never reactivates an already-open confirmation on reconnect.
  $effect(() => {
    if (!valid) invalidated = true;
  });

  onMount(() => {
    dialog.showModal();
    let active = true;
    if (review.kind === 'diff' && valid) {
      const task = review.workspace.task;
      void diff(session, task)
        .then((result) => {
          if (!active) return;
          if (result.task !== task || result.session !== session) {
            error = 'This patch belongs to another task.';
            return;
          }
          patch = result;
          section = parts.find((part) => result[part]) ?? 'unstaged';
        })
        .catch((reason: unknown) => {
          if (active) error = failure(reason, 'Could not read the workspace diff.');
        });
    }
    return () => {
      active = false;
      dialog.close();
    };
  });

  function submit(action: Action) {
    if (!valid || invalidated) return;
    close();
    void desk.send(action);
  }
</script>

<dialog
  bind:this={dialog}
  class={{ wide: review.kind === 'diff' }}
  aria-labelledby="dialog-title"
  aria-describedby={review.kind === 'plan' && valid && !invalidated ? 'plan-effect' : undefined}
  oncancel={(event) => {
    event.preventDefault();
    close();
  }}
>
  <header>
    <h2 id="dialog-title">
      {review.kind === 'plan'
        ? review.action.paused
          ? 'Pause this plan?'
          : 'Resume this plan?'
        : titles[review.kind]}
    </h2>
    <button class="icon-button" aria-label="Close dialog" onclick={close}>
      <Icon name="close" size={20} />
    </button>
  </header>
  {#if !valid || invalidated}
    <p class="dialog-body" role="alert">
      {review.kind === 'approval' && !desk.remaining
        ? 'The approval request expired or was withdrawn.'
        : review.kind === 'plan'
          ? 'The plan changed or disconnected. Close this dialog and review the latest state.'
          : 'The session changed or disconnected. Close this dialog and review the latest state.'}
    </p>
  {:else if review.kind === 'plan'}
    {const action = $derived(review.action)}
    <div class="dialog-body">
      <p>Plan <code>{action.plan}</code></p>
      <p id="plan-effect">
        {action.paused
          ? 'Pause new work for the whole plan. Running tasks and deadlines continue.'
          : 'Resume scheduling for the whole plan. Queued work may start immediately.'}
      </p>
      {#if desk.canDecide}
        <p class="expires"><Icon name="clock" />Approval still pending · {desk.remaining}s left</p>
      {/if}
      <h3>Sessions in this plan ({review.affected.length})</h3>
      <ul class="affected">
        {#each review.affected as id (id)}
          <li>
            <strong>
              {desk.snapshot?.sessions.find((s) => s.id === id)?.profile ?? 'Unknown'}
            </strong><code>{id}</code>
          </li>
        {/each}
      </ul>
    </div>
    <footer>
      <button onclick={close}>Back</button>
      <button class="primary" onclick={() => submit(action)}>
        {action.paused ? 'Confirm pause' : 'Confirm resume'}
      </button>
    </footer>
  {:else if review.kind === 'cancel'}
    {const cursor = $derived(review.cursor)}
    <div class="dialog-body">
      <p>
        This cancels the session and its descendants. Changes already made to files will remain.
      </p>
      <h3>Affected sessions ({review.affected.length})</h3>
      <ul class="affected">
        {#each review.affected as item (item.id)}
          <li><strong>{item.profile}</strong><code>{item.id}</code></li>
        {/each}
      </ul>
    </div>
    <footer>
      <button onclick={close}>Keep sessions</button>
      <button class="danger" onclick={() => submit({ kind: 'cancel', session, cursor })}>
        Confirm cancellation
      </button>
    </footer>
  {:else if review.kind === 'steer'}
    {const task = $derived(review.task)}
    <div class="dialog-body">
      <p>Task <code>{task}</code></p>
      <label for="direction">New direction</label>
      <textarea id="direction" rows="4" aria-describedby="steer-help" bind:value={text}></textarea>
      <p id="steer-help">
        {text && steeringError(text)
          ? steeringError(text)
          : 'Use a single line without secrets. Limit 4,096 UTF-8 bytes.'}
      </p>
    </div>
    <footer>
      <button onclick={close}>Back</button>
      <button
        class="primary"
        disabled={!!steeringError(text)}
        onclick={() => submit({ kind: 'steer', session, task, text })}
      >
        Send direction
      </button>
    </footer>
  {:else if review.kind === 'approval'}
    {const request = $derived(review.approval)}
    <div class="dialog-body">
      <p>Review the exact tool and arguments. A decision applies to this request only.</p>
      <dl>
        <div class="stack">
          <dt>Tool</dt>
          <dd>{request.tool}</dd>
        </div>
        <div class="stack">
          <dt>Workspace</dt>
          <dd><code>{request.workspace}</code></dd>
        </div>
        <div class="stack">
          <dt>Task</dt>
          <dd><code>{request.task}</code></dd>
        </div>
        <div class="stack">
          <dt>Request</dt>
          <dd><code>{request.id}</code></dd>
        </div>
      </dl>
      <h3>Arguments</h3>
      <pre class="arguments">{request.arguments}</pre>
    </div>
    <footer>
      <span class="expires"><Icon name="clock" />Expires in {desk.remaining}s</span>
      <button
        onclick={() =>
          submit({ kind: 'decide', session, task: request.task, id: request.id, allow: false })}
      >
        Deny
      </button>
      <button
        class="primary"
        onclick={() =>
          submit({ kind: 'decide', session, task: request.task, id: request.id, allow: true })}
      >
        Allow once
      </button>
    </footer>
  {:else}
    <div class="dialog-body">
      <p><strong>{review.workspace.repository}</strong> · <code>{review.workspace.branch}</code></p>
      {#if error}
        <p role="alert">{error}</p>
      {:else if patch}
        <div class="views" role="group" aria-label="Diff section">
          {#each parts as part (part)}
            <button aria-pressed={section === part} onclick={() => (section = part)}>
              {label(part)}
            </button>
          {/each}
        </div>
        {#if patch.truncated}<p class="waiting" role="alert">
            This preview is truncated. Review the full diff locally.
          </p>{/if}
        {#if patch[section]}
          <pre class="patch">{patch[section]}</pre>
        {:else}
          <p>No {section} patch to display.</p>
        {/if}
        <p class="hint">Read-only snapshot. Reopen to check for newer edits.</p>
      {:else}
        <p role="status">Reading workspace…</p>
      {/if}
    </div>
  {/if}
</dialog>
