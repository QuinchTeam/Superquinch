import { checkStructure } from './accessibility.test-support';
import { afterEach, expect, test, vi } from 'vitest';
import { clearMocks, mockIPC } from '@tauri-apps/api/mocks';
import { cleanup, render, screen, waitFor } from '@testing-library/svelte';
import userEvent from '@testing-library/user-event';
import App from './App.svelte';
import { brief, planFor, latestReplies, summaryDraft } from './planning';
import type { ChatAction, Post } from './native';

afterEach(() => {
  cleanup();
  clearMocks();
  vi.restoreAllMocks();
});

const lead = '11111111-1111-4111-8111-111111111111';
const worker = '22222222-2222-4222-8222-222222222222';
const profiles = [
  { name: 'personal', provider: 'codex' },
  { name: 'team', provider: 'antigravity' },
];
const empty = {
  brand: 'Superquinch',
  pid: 22,
  cursor: 0,
  profiles: [],
  sessions: [],
  events: [],
  selected: null,
  earlier: false,
};
const button = (name: string | RegExp) => screen.getByRole('button', { name });
const row = (id: string, profile: string, provider: string) => ({
  id,
  profile,
  provider,
  state: 'running',
  running: true,
  queued: 0,
  pending: false,
  task: 't',
  depth: 0,
  parent: null,
  editor: false,
});

test('first launch offers a real harness without scanning or running it before a click', async () => {
  const user = userEvent.setup();
  const seen: string[] = [];
  mockIPC((cmd, args) => {
    seen.push(cmd);
    switch (cmd) {
      case 'desktop_appearance':
        return (args as { theme?: string }).theme ?? 'dark';
      case 'dashboard_read':
        return empty;
      case 'chat_read':
        return { chats: [], selected: null };
      case 'harness_configured':
        return [];
      case 'harness_scan':
        return {
          providers: [{ provider: 'codex', candidates: [{ kind: 'file', path: '/local/codex' }] }],
        };
      default:
        throw Error(cmd);
    }
  });
  render(App);
  const connect = await screen.findByRole('button', { name: 'Connect Codex' });
  expect(seen).not.toContain('harness_scan');
  await checkStructure();
  expect(screen.queryByText('fake')).toBeNull();
  await user.click(connect);
  await screen.findByDisplayValue('/local/codex');
  expect(seen).not.toContain('harness_connect');
  expect(seen).not.toContain('harness_login');
  await user.click(button('Light mode'));
  await screen.findByRole('button', { name: 'Dark mode' });
});

test('choose a lead and a second harness, then address a busy worker without interrupting it', async () => {
  const user = userEvent.setup();
  const actions: unknown[] = [];
  const room = {
    lead,
    title: 'Queue review',
    total: 1,
    members: [lead, worker],
    queued: {},
    updated_ms: 0,
  };
  const settings = { model: 'observed-1', reasoning_effort: 'high', fast_mode: 'on' };
  const selected = {
    lead,
    total: 1,
    members: [lead, worker].map((session, i) => ({
      session,
      task: 't',
      live: true,
      approval: false,
      settings: i ? {} : settings,
      omitted: 0,
      activity: null,
      agents: i ? [] : [{ index: 1, parent: 0, status: 'running', settings: { model: 'child-1' } }],
      preview: null,
      input: null,
      output: null,
    })),
    posts: [
      {
        offset: 0,
        created_ms: 1730000000000,
        text: 'Read this project',
        deliveries: [
          {
            session: lead,
            spawned: true,
            task: 't',
            status: 'running',
            body: '<img src=x onerror=alert(1)>',
          },
          { session: worker, spawned: true, task: 't', status: 'running', body: null },
        ],
      },
    ],
  };
  mockIPC((cmd, args) => {
    switch (cmd) {
      case 'desktop_appearance':
        return 'dark';
      case 'dashboard_read':
        return {
          ...empty,
          profiles,
          sessions: actions.length
            ? [row(lead, 'team', 'antigravity'), row(worker, 'personal', 'codex')]
            : [],
        };
      case 'chat_read':
        return {
          chats: actions.length ? [room] : [],
          selected: (args as { lead: string }).lead === lead ? selected : null,
        };
      case 'chat_act':
        actions.push((args as { action: unknown }).action);
        return { lead, sessions: [lead, worker] };
      case 'dashboard_act':
        throw Error('unexpected interrupt or steer');
      default:
        throw Error(cmd);
    }
  });
  render(App);
  await user.selectOptions(await screen.findByRole('combobox', { name: 'Lead harness' }), 'team');
  await user.selectOptions(screen.getByRole('combobox', { name: 'Add worker' }), 'personal');
  await user.type(screen.getByRole('textbox', { name: 'Session name' }), 'Queue review');
  await user.type(screen.getByRole('textbox', { name: 'Objective' }), 'Read this project');
  await user.click(button('Start session'));
  await screen.findByText('<img src=x onerror=alert(1)>');
  expect(document.querySelector('img[src="x"]')).toBeNull();
  expect(actions).toEqual([
    {
      kind: 'post',
      lead: null,
      targets: [
        { kind: 'spawn', profile: 'team' },
        { kind: 'spawn', profile: 'personal' },
      ],
      title: 'Queue review',
      text: 'Read this project',
    },
  ]);
  expect(screen.getByRole('heading', { name: 'Queue review' })).toBeDefined();
  await user.click(button('Show sessions'));
  const search = screen.getByRole('searchbox', { name: 'Find a session' });
  await user.type(search, 'queue');
  expect(button(/Queue review/)).toBeDefined();
  await user.clear(search);
  await user.click(button('Team settings'));
  expect(screen.getByText('observed-1')).toBeDefined();
  expect(screen.getByText('child-1')).toBeDefined();
  await checkStructure();
  await user.selectOptions(screen.getByRole('combobox', { name: 'Send to' }), worker);
  await user.type(screen.getByRole('textbox', { name: 'Message' }), 'Check edge cases{Enter}');
  await waitFor(() =>
    expect(actions[1]).toEqual({
      kind: 'post',
      lead,
      targets: [{ kind: 'member', session: worker }],
      text: 'Check edge cases',
    }),
  );
  expect(actions).toHaveLength(2);
});

test('first registration keeps sign-in open across refresh and clears the one-time code afterwards', async () => {
  const user = userEvent.setup();
  let connected = false;
  let finish!: () => void;
  const login = new Promise<void>((resolve) => {
    finish = resolve;
  });
  mockIPC((cmd, args) => {
    switch (cmd) {
      case 'desktop_appearance':
        return 'dark';
      case 'dashboard_read':
        return { ...empty, profiles: connected ? [profiles[0]] : [] };
      case 'chat_read':
        return { chats: [], selected: null };
      case 'harness_configured':
        return [];
      case 'harness_scan':
        return {
          providers: [{ provider: 'codex', candidates: [{ kind: 'file', path: '/local/codex' }] }],
        };
      case 'harness_pick':
        return '/work';
      case 'harness_review':
        return {
          id: 'review',
          name: 'personal',
          provider: 'codex',
          binary: '/local/codex',
          resolved_binary: '/local/codex',
          expected_version: '0.169.0',
          sha256: '0'.repeat(64),
        };
      case 'harness_connect':
        expect(args).toEqual({ id: 'review' });
        connected = true;
        return { name: 'personal', version: '0.169.0' };
      case 'harness_login':
        return login;
      case 'harness_challenge':
        return { code: 'TEST-ONLY', url: 'https://auth.openai.com/codex/device' };
      default:
        throw Error(cmd);
    }
  });
  render(App);
  await user.click(await screen.findByRole('button', { name: 'Connect Codex' }));
  await screen.findByLabelText('Profile name');
  await user.clear(screen.getByLabelText('Profile name'));
  await user.type(screen.getByLabelText('Profile name'), 'personal');
  await user.click(button('Review connection'));
  await user.click(await screen.findByRole('button', { name: 'Trust and connect' }));
  await user.click(await screen.findByRole('button', { name: 'Sign in with ChatGPT' }));
  await screen.findByText('TEST-ONLY');
  await checkStructure();
  expect(button('New session').hasAttribute('disabled')).toBe(true);
  finish();
  await screen.findByText(/provider confirmed sign-in/);
  expect(screen.queryByText('TEST-ONLY')).toBeNull();
  await user.click(screen.getAllByRole('button', { name: 'New session' })[1]!);
  await screen.findByRole('combobox', { name: 'Lead harness' });
});

function proposal(body: string): Post {
  return {
    offset: 0,
    created_ms: 1,
    text: brief(1) + '\n\nCheck recovery',
    deliveries: [
      { session: lead, spawned: true, status: 'completed', task: 'a', body },
      { session: worker, spawned: true, status: 'added', task: null, body: null },
    ],
  };
}

test('planning starts only the lead and offers an editable, explicitly addressed draft', async () => {
  const user = userEvent.setup();
  const sent: ChatAction[] = [];
  mockIPC((cmd, args) => {
    switch (cmd) {
      case 'desktop_appearance':
        return 'dark';
      case 'dashboard_read':
        return {
          ...empty,
          profiles,
          sessions: sent.length
            ? [row(lead, 'personal', 'codex'), row(worker, 'team', 'antigravity')].map((s) => ({
                ...s,
                state: 'idle',
                running: false,
              }))
            : [],
        };
      case 'chat_read':
        return {
          chats: sent.length
            ? [{ lead, members: [lead, worker], queued: {}, total: 1, updated_ms: 1 }]
            : [],
          selected:
            (args as { lead?: string }).lead === lead
              ? {
                  lead,
                  total: 1,
                  members: [lead, worker].map((session) => ({
                    session,
                    live: false,
                    settings: {},
                    agents: [],
                    omitted: 0,
                  })),
                  team: {
                    config: { coordinate: false, limit: 3, members: [{}, {}], recruits: [] },
                    reported: [],
                    pending: [],
                  },
                  posts: [proposal('["Read the restart tests."]')],
                }
              : null,
        };
      case 'chat_act':
        sent.push((args as { action: ChatAction }).action);
        return { lead, sessions: [lead, worker] };
      default:
        throw Error(cmd);
    }
  });
  render(App);
  await user.selectOptions(await screen.findByRole('combobox', { name: 'Add worker' }), 'team');
  await user.click(button('Lead plans first'));
  await checkStructure();
  await user.type(screen.getByRole('textbox', { name: 'Objective' }), 'Check recovery');
  await user.click(button('Start session'));
  await user.click(await screen.findByRole('button', { name: /Draft assignment for team/ }));
  expect(sent).toEqual([
    {
      kind: 'post',
      lead: null,
      targets: [
        { kind: 'spawn', profile: 'personal' },
        { kind: 'join', profile: 'team' },
      ],
      step: {
        kind: 'user',
        config: { coordinate: false, limit: 3, members: [{}, {}], recruits: [] },
      },
      text: brief(1) + '\n\nCheck recovery',
    },
  ]);
  const draft = screen.getByRole('textbox', { name: 'Message' });
  expect((draft as HTMLTextAreaElement).value).toBe('Read the restart tests.');
  await user.type(draft, ' Focus on the queue.');
  expect(sent).toHaveLength(1);
  await user.click(button('Send'));
  await waitFor(() =>
    expect(sent[1]).toEqual({
      kind: 'post',
      lead,
      targets: [{ kind: 'member', session: worker }],
      step: {
        kind: 'user',
        config: { coordinate: false, limit: 3, members: [{}, {}], recruits: [] },
      },
      text: 'Read the restart tests. Focus on the queue.',
    }),
  );
});

test('only a complete, bounded list of plain text suggestions can fill drafts', () => {
  for (const value of [
    'not JSON',
    '{"worker":"run"}',
    '[{"session":"other","text":"run"}]',
    '["a","b"]',
    '[""]',
    JSON.stringify(['x'.repeat(4097)]),
    JSON.stringify(['\u0007']),
    JSON.stringify(['safe\u202ereversed']),
    JSON.stringify(['\ud800']),
  ])
    expect(planFor(proposal(value))?.tasks).toBeNull();
  const valid = proposal('```json\n["read"]\n```');
  expect(planFor(valid)?.tasks).toEqual([{ session: worker, text: 'read' }]);
  valid.deliveries[0]!.status = 'running';
  expect(planFor(valid)?.tasks).toBeNull();
  valid.deliveries[1]!.status = 'queued';
  expect(planFor(valid)).toBeNull();
});

test('a summary draft contains only the latest completed reply per worker on this page', () => {
  const posts = ['older', 'reviewed', 'preview'].map((text, i) => {
    const p = proposal('private lead answer');
    p.deliveries[1]!.status = i === 2 ? 'running' : 'completed';
    p.deliveries[1]!.body = text;
    return p;
  });
  const selected = latestReplies(lead, posts);
  expect(selected).toHaveLength(1);
  const summary = summaryDraft(selected, () => 'Reviewer');
  expect(summary).toContain('Reviewer\n> reviewed');
  expect(summary).not.toMatch(/preview|older|private lead answer/);
});

test('a fresh service connection does not flash the previous offline error while chat loads', async () => {
  const user = userEvent.setup();
  let started = false;
  let finish!: () => void;
  const pending = new Promise<void>((resolve) => {
    finish = resolve;
  });
  const stops: unknown[] = [];
  mockIPC(async (cmd, args) => {
    switch (cmd) {
      case 'desktop_appearance':
        return 'dark';
      case 'dashboard_read':
        if (!started) throw 'Offline on startup';
        return empty;
      case 'chat_read':
        if (!started) throw 'No chat service on startup';
        await pending;
        return { chats: [], selected: null };
      case 'service_start':
        started = true;
        return empty.pid;
      case 'service_stop':
        stops.push(args);
        started = false;
        return true;
      default:
        throw Error(cmd);
    }
  });
  render(App);
  await user.click(await screen.findByRole('button', { name: 'Start local service' }));
  await screen.findByText('Connected');
  expect(screen.queryByText(/No chat service on startup/)).toBeNull();
  finish();
  await waitFor(() => expect(button('Stop local service').hasAttribute('disabled')).toBe(false));
  await user.click(button('Stop local service'));
  await screen.findByRole('button', { name: 'Start local service' });
  expect(stops).toEqual([{ pid: empty.pid, cursor: empty.cursor }]);
  expect(screen.queryByRole('alert')).toBeNull();
});

test('adding a worker selects the exact session in the receipt, even when two clients add one', async () => {
  const user = userEvent.setup();
  const added = '33333333-3333-4333-8333-333333333333';
  const calls: ChatAction[] = [];
  mockIPC((cmd, args) => {
    const members = calls.length ? [lead, worker, added] : [lead];
    switch (cmd) {
      case 'desktop_appearance':
        return 'dark';
      case 'dashboard_read':
        return {
          ...empty,
          profiles,
          sessions: members.map((id) => ({
            ...row(id, id === lead ? 'personal' : 'team', id === lead ? 'codex' : 'antigravity'),
            state: 'idle',
            running: false,
          })),
        };
      case 'chat_read':
        return {
          chats: [{ lead, members, queued: {}, total: 1, updated_ms: 1 }],
          selected:
            (args as { lead?: string }).lead === lead
              ? {
                  lead,
                  total: 1,
                  posts: [],
                  members: members.map((session) => ({
                    session,
                    live: false,
                    settings: {},
                    agents: [],
                    omitted: 0,
                  })),
                }
              : null,
        };
      case 'chat_act':
        calls.push((args as { action: ChatAction }).action);
        return { lead, sessions: [added] };
      default:
        throw Error(cmd);
    }
  });
  render(App);
  await user.selectOptions(await screen.findByRole('combobox', { name: 'Add worker' }), 'team');
  await waitFor(() =>
    expect((screen.getByRole('combobox', { name: 'Send to' }) as HTMLSelectElement).value).toBe(
      added,
    ),
  );
  await user.type(screen.getByRole('textbox', { name: 'Message' }), 'Review the plan{Enter}');
  await waitFor(() =>
    expect(calls[1]).toEqual({
      kind: 'post',
      lead,
      targets: [{ kind: 'member', session: added }],
      step: {
        kind: 'user',
        config: {
          coordinate: true,
          limit: 3,
          members: [{}, {}, {}],
          recruits: [{ profile: 'personal', handoff: false, settings: {} }],
        },
      },
      text: 'Review the plan',
    }),
  );
});

test('new members cannot silently receive a broadcast drafted for the previous roster', async () => {
  const user = userEvent.setup();
  const members = [lead, worker];
  const actions: ChatAction[] = [];
  mockIPC((cmd, args) => {
    switch (cmd) {
      case 'desktop_appearance':
        return 'dark';
      case 'dashboard_read':
        return { ...empty, profiles, sessions: members.map((id) => row(id, 'personal', 'codex')) };
      case 'chat_read':
        return {
          chats: [{ lead, members: [...members], queued: {}, total: 1, updated_ms: 1 }],
          selected:
            (args as { lead?: string }).lead === lead
              ? {
                  lead,
                  total: 1,
                  posts: [],
                  members: members.map((session) => ({
                    session,
                    live: true,
                    settings: {},
                    agents: [],
                    omitted: 0,
                  })),
                }
              : null,
        };
      case 'chat_act':
        actions.push((args as { action: ChatAction }).action);
        return { lead, sessions: members };
      default:
        throw Error(cmd);
    }
  });
  render(App);
  const select = await screen.findByRole('combobox', { name: 'Send to' });
  await user.selectOptions(select, 'everyone');
  const draft = screen.getByRole('textbox', { name: 'Message' });
  await user.type(draft, 'Check the queue');
  members.push('33333333-3333-4333-8333-333333333333');
  await user.click(button('Refresh dashboard'));
  await screen.findByText('Everyone open (3)');
  await user.type(draft, '{Enter}');
  expect(actions).toEqual([]);
  expect(screen.getByText(/Team changed/)).toBeDefined();
  await user.selectOptions(select, 'everyone');
  await user.click(button('Queue'));
  expect(actions[0]).toMatchObject({
    targets: members.map((session) => ({ kind: 'member', session })),
  });
});

test('a late chat read cannot reverse a confirmed local service stop', async () => {
  const user = userEvent.setup();
  let stopped = false;
  let defer = false;
  let release!: () => void;
  const pending = new Promise<void>((resolve) => {
    release = resolve;
  });
  mockIPC(async (cmd) => {
    switch (cmd) {
      case 'desktop_appearance':
        return 'dark';
      case 'dashboard_read':
        if (stopped) throw 'Service stopped';
        return empty;
      case 'chat_read':
        if (defer) await pending;
        return { chats: [], selected: null };
      case 'service_stop':
        stopped = true;
        return true;
      default:
        throw Error(cmd);
    }
  });
  render(App);
  const stop = await screen.findByRole('button', { name: 'Stop local service' });
  defer = true;
  await user.click(button('Refresh dashboard'));
  await user.click(stop);
  await screen.findByRole('button', { name: 'Start local service' });
  release();
  await user.click(button('Light mode'));
  expect(button('Start local service')).toBeDefined();
});
