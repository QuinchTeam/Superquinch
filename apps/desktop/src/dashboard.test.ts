import { afterEach, expect, test, vi } from 'vitest';
import { clearMocks, mockIPC } from '@tauri-apps/api/mocks';
import { cleanup, render, screen, within } from '@testing-library/svelte';
import userEvent from '@testing-library/user-event';
import axe from 'axe-core';
import App from './App.svelte';
import { Dashboard } from './dashboard.svelte';
import { steeringError } from './presentation';
import type { Action, Approval, Detail, Session, Snapshot } from './native';

const task = '73f6a627-2f58-49aa-b878-cc3a802d5263';
const unsafeText = '<img src=x onerror="doNotExecute()">';

function fixture(): Snapshot & { selected: Detail } {
  const main: Session = {
    id: 'session-1',
    profile: 'Design',
    provider: 'fake',
    state: 'idle',
    depth: 0,
    parent: null,
    task,
    queued: 2,
    pending: false,
    running: false,
    editor: false,
  };
  const child = { ...main, id: 'session-2', profile: 'Review', depth: 1, parent: main.id };
  return {
    brand: 'Local test',
    pid: 100,
    cursor: 7,
    profiles: [
      { name: 'Design', provider: 'fake' },
      { name: 'Review', provider: 'fake' },
    ],
    sessions: [
      main,
      child,
      { ...child, id: 'session-3', profile: 'Audit', depth: 2, parent: child.id },
      { ...main, id: 'session-4', profile: 'Separate' },
    ],
    selected: {
      id: main.id,
      can_steer: false,
      can_interrupt: false,
      can_arm: false,
      can_cancel: true,
      armed: false,
      approval: null,
      plan: null,
      metrics: [{ label: 'Context used', value: 'Unknown' }],
      activity: ['Worker exited'],
      assignments: ['Task assigned'],
      checks: ['Check passed'],
      workspaces: [{ task, repository: 'local', branch: 'review', state: 'ready', can_diff: true }],
    },
    events: [
      { cursor: 4, kind: 'session', title: 'Session created', detail: 'Design' },
      { cursor: 7, kind: 'message', title: 'Message queued', detail: unsafeText },
    ],
    earlier: true,
  };
}

const request: Approval = {
  id: 'request-1',
  task,
  tool: 'Inspect local files',
  workspace: '/tmp/fixture',
  arguments: '{\n  "text": "<strong>untrusted</strong>"\n}',
  remaining_ms: 2500,
};

function backend(data = fixture()) {
  const state = { data, offline: false, failAction: false, wrongPatch: false };
  const actions: Action[] = [];
  mockIPC((command, args) => {
    if (state.offline) return Promise.reject('Daemon offline');
    switch (command) {
      case 'dashboard_read': {
        const { selected } = args as { selected: string | null };
        const next = structuredClone(state.data);
        next.selected.id = selected ?? next.selected.id;
        return next;
      }
      case 'dashboard_act':
        actions.push((args as { action: Action }).action);
        return state.failAction ? Promise.reject('Outcome unknown') : 'Action received';
      case 'dashboard_diff':
        expect(args).toEqual({ session: 'session-1', task });
        return {
          session: state.wrongPatch ? 'other' : 'session-1',
          task,
          committed: 'commit patch',
          staged: unsafeText,
          unstaged: '',
          truncated: true,
        };
      default:
        throw new Error('Unexpected command ' + command);
    }
  });
  return { state, actions };
}

// jsdom has no modal lifecycle. Native dialog focus and Escape are also
// exercised in the browser. The shim supplies only the missing open state.
Object.assign(HTMLDialogElement.prototype, {
  showModal(this: HTMLDialogElement) {
    this.open = true;
  },
  close(this: HTMLDialogElement) {
    this.open = false;
  },
});

afterEach(() => {
  cleanup();
  clearMocks();
  vi.useRealTimers();
});

const button = (name: string | RegExp) => screen.getByRole('button', { name });

const plan = {
  id: '1234cafe-1902-4016-88da-e5a02e6bb5bb',
  revision: 5,
  paused: false,
  can_change: true,
  affected: ['session-1', 'session-4'],
};

test('plan review covers other roots, preserves approvals and sends exact pause and resume guards', async () => {
  const data = fixture();
  data.selected.plan = { ...plan };
  data.selected.approval = { ...request, remaining_ms: 60000 };
  const { actions } = backend(data);
  const user = userEvent.setup();
  render(App);
  (await screen.findByRole('button', { name: 'Pause plan' })).focus();
  await user.keyboard('{Enter}');
  const dialog = within(
    screen.getByRole('dialog', { name: 'Pause this plan?', description: /deadlines continue/i }),
  );
  expect(dialog.getByText(plan.id)).toBeDefined();
  expect(dialog.getByText(/approval still pending/i)).toBeDefined();
  expect(dialog.getAllByRole('listitem')).toHaveLength(2);
  expect(dialog.getByText('Separate')).toBeDefined();
  expect(dialog.queryByText('Audit')).toBeNull();
  expect(actions).toEqual([]);
  await user.click(button('Confirm pause'));
  const first = {
    kind: 'control_plan',
    session: 'session-1',
    plan: plan.id,
    cursor: 7,
    revision: 5,
    paused: true,
  };
  expect(actions).toEqual([first]);
  expect(button('Review')).toHaveProperty('disabled', false);
  data.selected.plan = { ...plan, paused: true, revision: 6 };
  data.cursor++;
  await user.click(button('Refresh dashboard'));
  await user.click(await screen.findByRole('button', { name: 'Resume plan' }));
  expect(screen.getByText(/immediately/i)).toBeDefined();
  await user.click(button('Confirm resume'));
  expect(actions).toEqual([first, { ...first, cursor: 8, revision: 6, paused: false }]);
  await user.click(button('Review'));
  expect(screen.getByText('Allow once')).toBeDefined();
});

test.each(['revision', 'cursor', 'membership', 'pid', 'permission'])(
  'plan confirmation stays invalid after a change to %s',
  async (change) => {
    const data = fixture();
    data.selected.plan = { ...plan };
    const { actions } = backend(data);
    const user = userEvent.setup();
    render(App);
    await user.click(await screen.findByRole('button', { name: 'Pause plan' }));
    switch (change) {
      case 'revision':
        data.selected.plan.revision++;
        break;
      case 'cursor':
        data.cursor++;
        break;
      case 'membership':
        data.selected.plan.affected = ['session-1', 'session-2'];
        break;
      case 'pid':
        data.pid++;
        break;
      case 'permission':
        data.selected.plan.can_change = false;
        break;
    }
    await user.click(button('Refresh dashboard'));
    await screen.findByRole('alert');
    data.selected.plan = { ...plan };
    data.cursor = 7;
    data.pid = 100;
    await user.click(button('Refresh dashboard'));
    expect(screen.queryByText('Confirm pause')).toBeNull();
    await user.click(button('Close dialog'));
    data.selected.plan.can_change = false;
    await user.click(button('Refresh dashboard'));
    expect(screen.queryByRole('button', { name: 'Pause plan' })).toBeNull();
    expect(actions).toEqual([]);
  },
);

test('history and workspace patches remain escaped, searchable and accessible', async () => {
  const { state, actions } = backend();
  const user = userEvent.setup();
  render(App);
  await screen.findByText('Message queued');
  expect(screen.getByText('Unknown')).toBeDefined();
  expect(screen.queryByRole('button', { name: 'Redirect' })).toBeNull();
  expect(screen.queryByRole('button', { name: 'Interrupt turn' })).toBeNull();
  expect(screen.getByText(unsafeText)).toBeDefined();
  expect(document.querySelector('img')).toBeNull();
  const entries = screen.getByRole('list', { name: 'Session timeline' });
  expect(within(entries).getAllByRole('listitem')[0]?.textContent).toContain('Message queued');
  // Structural rules run in jsdom. Layout and contrast need an actual WebView.
  const results = await axe.run(document.body, {
    runOnly: {
      type: 'rule',
      values: [
        'button-name',
        'label',
        'select-name',
        'heading-order',
        'aria-valid-attr',
        'aria-valid-attr-value',
        'aria-allowed-attr',
        'aria-required-attr',
        'aria-hidden-focus',
        'nested-interactive',
      ],
    },
  });
  expect(results.violations.map((v) => [v.id, v.nodes.map((n) => n.target)])).toEqual([]);
  await user.selectOptions(
    screen.getByRole('combobox', { name: 'Filter by event type' }),
    'message',
  );
  expect(screen.queryByText('Session created')).toBeNull();
  await user.type(screen.getByRole('searchbox', { name: 'Search timeline' }), 'absent');
  await user.click(button('Clear filters'));
  expect(screen.getByText('Session created')).toBeDefined();
  await user.click(button('Work 1'));
  await user.click(button('Inspect diff'));
  expect(await screen.findByRole('alert')).toHaveProperty(
    'textContent',
    expect.stringContaining('truncated'),
  );
  expect(screen.getByText(unsafeText)).toBeDefined();
  expect(document.querySelector('img')).toBeNull();
  await user.click(button('Committed'));
  expect(screen.getByText('commit patch')).toBeDefined();
  await user.click(button('Close dialog'));
  state.wrongPatch = true;
  await user.click(button('Inspect diff'));
  expect(await screen.findByText('This patch belongs to another task.')).toBeDefined();
  expect(screen.queryByText(unsafeText)).toBeNull();
  expect(actions).toEqual([]);
});

test('session filtering retains ancestors and keyboard selection reaches a child', async () => {
  backend();
  const user = userEvent.setup();
  render(App);
  await screen.findByRole('heading', { name: 'Design' });
  const filter = screen.getByRole('searchbox', { name: 'Find a session' });
  await user.type(filter, 'audit');
  expect(button(/Design/)).toBeDefined();
  expect(button(/Review/)).toBeDefined();
  expect(screen.queryByRole('button', { name: /Separate/ })).toBeNull();
  button(/Audit/).focus();
  await user.keyboard('{Enter}');
  await screen.findByRole('heading', { name: 'Audit' });
  expect(button(/Audit/).getAttribute('aria-current')).toBe('true');
});

test('subtree cancellation includes only descendants and requires a fresh revision', async () => {
  const { state, actions } = backend();
  const user = userEvent.setup();
  render(App);
  await screen.findByRole('heading', { name: 'Design' });
  await user.click(button('Cancel session'));
  const dialog = within(screen.getByRole('dialog'));
  expect(dialog.getAllByRole('listitem')).toHaveLength(3);
  expect(dialog.queryByText('Separate')).toBeNull();
  expect(actions).toEqual([]);
  state.data.cursor++;
  // A refresh may land while a confirmation is open.
  await user.click(button('Refresh dashboard'));
  await screen.findByRole('alert');
  expect(screen.queryByRole('button', { name: 'Confirm cancellation' })).toBeNull();
  await user.click(button('Close dialog'));
  await user.click(button('Cancel session'));
  await user.click(button('Confirm cancellation'));
  expect(actions).toEqual([{ kind: 'cancel', session: 'session-1', cursor: 8 }]);
});

test('approval review binds exact arguments and one use to the displayed ID', async () => {
  const data = fixture();
  data.selected.approval = { ...request, remaining_ms: 60000 };
  const { actions } = backend(data);
  const user = userEvent.setup();
  render(App);
  await screen.findByRole('button', { name: 'Review' });
  await user.click(button('Review'));
  const dialog = screen.getByRole('dialog');
  expect(dialog.querySelector('pre')?.textContent).toBe(request.arguments);
  expect(dialog.querySelector('pre strong')).toBeNull();
  expect(actions).toEqual([]);
  await user.click(button('Allow once'));
  expect(actions).toEqual([
    { kind: 'decide', session: 'session-1', task, id: request.id, allow: true },
  ]);
  expect(button('Review')).toHaveProperty('disabled', true);
});

test('a lost connection invalidates the open review even if the same request returns', async () => {
  const data = fixture();
  data.selected.approval = { ...request, remaining_ms: 60000 };
  const { state, actions } = backend(data);
  const user = userEvent.setup();
  render(App);
  await user.click(await screen.findByRole('button', { name: 'Review' }));
  state.offline = true;
  await user.click(button('Refresh dashboard'));
  await screen.findByText('Disconnected');
  expect(screen.queryByText('Allow once')).toBeNull();
  state.offline = false;
  await user.click(button('Refresh dashboard'));
  await screen.findByText('Connected');
  expect(screen.queryByText('Allow once')).toBeNull();
  await user.click(button('Close dialog'));
  await user.click(button('Review'));
  await user.click(button('Deny'));
  expect(actions).toEqual([
    { kind: 'decide', session: 'session-1', task, id: request.id, allow: false },
  ]);
});

test('a listener never grants consent and directions target only the active task', async () => {
  const data = fixture();
  data.selected.can_steer = true;
  data.selected.can_cancel = false;
  data.selected.can_arm = true;
  const { actions } = backend(data);
  const user = userEvent.setup();
  render(App);
  const arm = await screen.findByRole('button', { name: 'Listen for approval' });
  await user.click(arm);
  expect(actions).toEqual([{ kind: 'arm', session: 'session-1' }]);
  await user.click(button('Redirect'));
  expect(button('Send direction')).toHaveProperty('disabled', true);
  await user.type(screen.getByRole('textbox', { name: 'New direction' }), 'Review tests');
  await user.click(button('Send direction'));
  expect(actions[1]).toEqual({ kind: 'steer', session: 'session-1', task, text: 'Review tests' });
});

test('the client expires a grant even if repeated snapshots retain its original lifetime', async () => {
  vi.useFakeTimers();
  const data = fixture();
  data.selected.approval = request;
  const { actions } = backend(data);
  const desk = new Dashboard();
  const stop = desk.start();
  try {
    await vi.advanceTimersByTimeAsync(2000);
    expect(desk.canDecide).toBe(true);
    await vi.advanceTimersByTimeAsync(500);
    expect(desk.canDecide).toBe(false);
    await desk.send({ kind: 'decide', session: 'session-1', task, id: request.id, allow: false });
    expect(actions).toEqual([]);
  } finally {
    stop();
  }
});

test('polls coalesce, replace obsolete selections and discard late responses', async () => {
  let release!: (value: Snapshot) => void;
  const slow = new Promise<Snapshot>((resolve) => (release = resolve));
  const selections: (string | null)[] = [];
  mockIPC((cmd, payload) => {
    expect(cmd).toBe('dashboard_read');
    const { selected } = payload as { selected: string | null };
    selections.push(selected);
    if (!selected) return slow;
    const next = fixture();
    next.selected.id = selected;
    return next;
  });
  const desk = new Dashboard();
  const first = desk.refresh();
  desk.select('session-2');
  desk.select('session-3');
  void desk.refresh();
  expect(selections).toEqual([null]);
  release(fixture());
  await first;
  await vi.waitFor(() => expect(desk.ready).toBe(true));
  expect(selections).toEqual([null, 'session-3']);
  expect(desk.detail?.id).toBe('session-3');
});

test('disconnection disables controls, failed actions are never replayed', async () => {
  const data = fixture();
  data.selected.can_interrupt = true;
  data.selected.can_steer = true;
  const { state, actions } = backend(data);
  const desk = new Dashboard();
  await desk.refresh();
  const action: Action = { kind: 'interrupt', session: 'session-1', task };
  await desk.send({ ...action, task: 'previous' });
  state.offline = true;
  await desk.refresh();
  await desk.send(action);
  expect(desk.connected).toBe(false);
  expect(actions).toEqual([]);
  state.offline = false;
  await desk.refresh();
  expect(desk.ready).toBe(true);
  state.failAction = true;
  await Promise.all([desk.send(action), desk.send(action)]);
  await desk.refresh();
  expect(desk.feedback).toEqual({ message: 'Outcome unknown', failed: true });
  expect(actions).toEqual([action]);
  expect(steeringError('é'.repeat(2048))).toBe('');
  for (const text of [' ', 'abc\ndef', 'é'.repeat(2049)]) {
    expect(steeringError(text)).not.toBe('');
    await desk.send({ kind: 'steer', session: 'session-1', task, text });
  }
  expect(actions).toEqual([action]);
});
