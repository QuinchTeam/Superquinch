import { clearMocks, mockIPC } from '@tauri-apps/api/mocks';
import { cleanup, render, screen, waitFor, within } from '@testing-library/svelte';
import userEvent from '@testing-library/user-event';
import { afterEach, expect, test } from 'vitest';
import App from './App.svelte';
import { checkStructure } from './accessibility.test-support';

afterEach(() => {
  cleanup();
  clearMocks();
});

const lead = '11111111-1111-4111-8111-111111111111';
const worker = '22222222-2222-4222-8222-222222222222';
const button = (name: string | RegExp) => screen.getByRole('button', { name });

function session({
  folder = null,
  history = false,
  closed = false,
  manual = false,
  shortfall = false,
}: {
  folder?: string | null;
  history?: boolean;
  closed?: boolean;
  manual?: boolean;
  shortfall?: boolean;
} = {}) {
  const user = userEvent.setup();
  const traces: { cmd: string; args: unknown }[] = [];
  const profiles = [
    { name: 'main', provider: 'codex' },
    { name: 'google', provider: 'antigravity' },
  ];
  const members = [lead, worker];
  const config = manual
    ? { coordinate: false, limit: 2, members: [{}, { model: 'former-model' }], recruits: [] }
    : {
        coordinate: true,
        limit: 2,
        members: [{ effort: 'high' }, {}],
        recruits: [
          { profile: 'main', handoff: false, settings: {} },
          {
            profile: 'personal',
            handoff: true,
            settings: { model: 'sonnet', subagent_model: 'haiku' },
          },
        ],
      };
  const replies = (session: string, body: string) => [
    {
      session,
      spawned: false,
      status: 'completed',
      body,
      task: 'task',
      ...(session === worker && shortfall
        ? {
            status: 'subagents_incomplete',
            subagents: { started: 0, completed: 0, required: 4 },
          }
        : {}),
    },
  ];
  const handoff = {
    offset: 1,
    created_ms: 2,
    step: { kind: 'handoff', source: 0, profile: 'personal' },
    text: 'Private assignment. Check the budget.',
    deliveries: [],
  };
  const entries = [
    {
      offset: 0,
      created_ms: 1,
      step: { kind: 'user' },
      text: 'Review.',
      deliveries: replies(lead, 'Prepared 2 worker assignments.'),
    },
    handoff,
    {
      offset: 2,
      created_ms: 3,
      step: { kind: 'assignment', source: 0 },
      text: 'Check totals.',
      deliveries: replies(worker, '### Totals\n\n**Seven** units.'),
    },
    {
      offset: 3,
      created_ms: 4,
      step: { kind: 'review', source: 0 },
      text: '{"worker_reports":["internal output"]}',
      deliveries: replies(lead, 'A partial report.'),
    },
  ];
  const total = history ? 10 : entries.length;
  let submitted = false;
  mockIPC((cmd, args) => {
    traces.push({ cmd, args: JSON.parse(JSON.stringify(args ?? {})) });
    switch (cmd) {
      case 'desktop_appearance':
        return 'dark';
      case 'harness_configured':
        return [
          ...profiles,
          { name: 'personal', provider: 'claude', direct: true },
          { name: 'work', provider: 'claude', direct: true },
        ];
      case 'dashboard_read':
        return {
          brand: 'Superquinch',
          pid: 7,
          cursor: 17,
          profiles,
          selected: null,
          earlier: false,
          events: [],
          sessions: members.map((id, i) => ({
            id,
            ...profiles[0],
            profile: 'main',
            ...(manual && !i ? { provider: 'antigravity', profile: 'google' } : {}),
            state: i ? (closed ? 'completed' : 'running') : 'idle',
          })),
        };
      case 'project_name':
        return folder;
      case 'chat_read': {
        const selection = args as { lead: string | null; before: number | null };
        const posts = manual
          ? []
          : history
            ? selection.before === 2
              ? entries.slice(0, 2)
              : [{ ...entries[3], offset: 9 }]
            : entries;
        return {
          chats: [
            {
              lead,
              scope: 'scope',
              title: 'Totals review',
              members,
              total,
              queued: {},
              updated_ms: 4,
            },
          ],
          selected:
            selection.lead === lead
              ? {
                  lead,
                  total,
                  posts,
                  team: {
                    config,
                    reported: submitted ? [1] : [],
                    pending: submitted || manual ? [] : [1],
                  },
                  members: members.map((session, i) => ({
                    session,
                    live: !!i && !closed,
                    settings: { model: 'observed' },
                    agents: [],
                    omitted: 0,
                  })),
                }
              : null,
        };
      }
      case 'claude_open':
        return null;
      case 'chat_act': {
        const { action } = args as { action: { step?: { kind: string } } };
        if (action.step?.kind === 'report') submitted = true;
        return { lead, sessions: [lead] };
      }
      default:
        throw Error(cmd);
    }
  });
  render(App);
  return {
    user,
    config,
    calls: (name: string) => traces.filter((r) => r.cmd === name).map((r) => r.args),
  };
}

test('a handoff launches only the selected native account and returns only a user-supplied report', async () => {
  const { user, calls } = session({ folder: '/work/lunar' });
  const draft = await screen.findByLabelText('Report for lead');
  expect(calls('claude_open')).toEqual([]);
  expect(screen.queryByText(/internal output/)).toBeNull();
  expect(screen.getByRole('heading', { name: 'Totals' })).toBeTruthy();
  expect(screen.getByText('Seven').tagName).toBe('STRONG');
  await checkStructure();
  const card = within(screen.getByRole('region', { name: 'Claude Code worker · personal' }));
  await user.click(card.getByRole('button', { name: 'Open Claude Code' }));
  expect(calls('claude_open')).toEqual([
    {
      name: 'personal',
      operation: 'new',
      selection: null,
      lead,
      settings: { model: 'sonnet', subagentModel: 'haiku' },
    },
  ]);
  expect(calls('chat_act')).toEqual([]);
  await user.type(draft, 'The budget is balanced.');
  await user.click(button('Send report to lead'));
  expect(calls('chat_act')).toEqual([
    {
      action: {
        kind: 'post',
        lead,
        targets: [{ kind: 'member', session: lead }],
        text: 'The budget is balanced.',
        step: { kind: 'report', assignment: 1 },
      },
    },
  ]);
  expect(await screen.findByText('Report submitted to lead')).toBeTruthy();
});

test('an older unanswered handoff stays reachable and a projectless chat forwards no folder', async () => {
  const { user, calls } = session({ history: true });
  await user.click(await screen.findByRole('button', { name: /Review earlier Claude handoff/ }));
  await screen.findByLabelText('Report for lead');
  expect(calls('chat_read')).toContainEqual({ lead, before: 2 });
  await user.click(button('Open Claude Code'));
  expect(calls('claude_open')).toEqual([
    expect.objectContaining({ name: 'personal', lead: null, selection: null }),
  ]);
  expect(calls('chat_act')).toEqual([]);
});

test('a worker shortfall stays attached to the answer and its quote when settings change', async () => {
  const { user, calls } = session({ shortfall: true });
  const label = '0 of 4 required subagents completed · 0 started';
  expect(await screen.findByText(label)).toBeTruthy();
  expect(screen.getByText('Subagents incomplete').classList.contains('attention')).toBe(true);
  expect(screen.getByText('Seven').tagName).toBe('STRONG');
  await user.click(await screen.findByRole('button', { name: /^Worker 1 · Codex/ }));
  await user.click(screen.getByLabelText('Model & settings for Worker 1 · main'));
  await user.selectOptions(screen.getByRole('combobox', { name: 'Subagents' }), '2');
  expect(screen.getByText(label)).toBeTruthy();
  await user.click(button('Quote for lead'));
  expect((screen.getByLabelText('Message') as HTMLTextAreaElement).value).toContain(label);
  expect(calls('chat_act')).toEqual([]);
});

test('a required subagent count travels with the intended worker only', async () => {
  const { user, config, calls } = session();
  await user.click(await screen.findByRole('button', { name: /^Worker 1 · Codex/ }));
  await user.click(await screen.findByLabelText('Model & settings for Worker 1 · main'));
  await user.selectOptions(screen.getByRole('combobox', { name: 'Subagents' }), '4');
  await user.click(button('Message main · Worker 1'));
  await user.type(screen.getByLabelText('Message'), 'Four checks.');
  await user.click(button('Queue'));
  expect(calls('chat_act')).toEqual([
    {
      action: {
        kind: 'post',
        lead,
        targets: [{ kind: 'member', session: worker }],
        text: 'Four checks.',
        step: {
          kind: 'user',
          config: { ...config, members: [{ effort: 'high' }, { subagents: { require: 4 } }] },
        },
      },
    },
  ]);
});

test('a member keeps its own next-turn settings while a busy worker receives a queued update', async () => {
  const { user, config, calls } = session();
  await user.click(await screen.findByRole('button', { name: /^Worker 1 · Codex/ }));
  await user.click(await screen.findByLabelText('Model & settings for Worker 1 · main'));
  await user.type(screen.getByRole('textbox', { name: 'Model ID' }), 'new-model');
  await user.selectOptions(screen.getByRole('combobox', { name: 'Reasoning effort' }), 'low');
  await user.selectOptions(screen.getByRole('combobox', { name: 'Subagents' }), 'off');
  await user.click(button('Message main · Worker 1'));
  await user.type(screen.getByLabelText('Message'), 'One more check.');
  await user.click(button('Queue'));
  expect(calls('chat_act')).toEqual([
    {
      action: {
        kind: 'post',
        lead,
        targets: [{ kind: 'member', session: worker }],
        text: 'One more check.',
        step: {
          kind: 'user',
          config: {
            ...config,
            members: [{ effort: 'high' }, { model: 'new-model', effort: 'low', subagents: 'off' }],
          },
        },
      },
    },
  ]);
  await waitFor(() =>
    expect(screen.getByText('Requested · new-model · Low · Subagents off')).toBeTruthy(),
  );
  await user.click(screen.getByRole('button', { name: 'Team settings', expanded: false }));
  expect(screen.getAllByText('observed')).toHaveLength(2);
  expect(calls('claude_open')).toHaveLength(0);
});

test('quoting a worker requests a summary for one turn, even after editing the draft', async () => {
  const { user, calls } = session({ closed: true });
  await user.click(await screen.findByRole('button', { name: 'Quote for lead' }));
  expect(screen.queryByRole('option', { name: /Everyone open/ })).toBeNull();
  expect(calls('chat_act')).toEqual([]);
  await user.type(screen.getByLabelText('Message'), ' Check consistency.');
  expect(screen.getByText(/Summary only/)).toBeTruthy();
  await user.click(button('Send'));
  expect(calls('chat_act')).toEqual([
    {
      action: expect.objectContaining({
        step: expect.objectContaining({ kind: 'user', summary_only: true }),
        text: expect.stringContaining('Seven'),
        targets: [{ kind: 'member', session: lead }],
      }),
    },
  ]);
  await user.type(screen.getByLabelText('Message'), 'Follow up.');
  await user.click(button('Send'));
  expect(calls('chat_act')[1]).toEqual({
    action: expect.objectContaining({
      step: { kind: 'user', config: expect.objectContaining({ coordinate: true }) },
    }),
  });
});

test('resetting the last custom preference in a manually routed chat replaces the prior snapshot', async () => {
  const { user, calls } = session({ manual: true });
  await user.click(await screen.findByRole('button', { name: /^Worker 1 · Codex/ }));
  await user.click(await screen.findByLabelText('former-model for Worker 1 · main'));
  await user.click(button('Reset settings'));
  await user.type(screen.getByLabelText('Message'), 'One update.');
  await user.click(button('Send'));
  expect(calls('chat_act')).toEqual([
    {
      action: {
        kind: 'post',
        lead,
        text: 'One update.',
        targets: [{ kind: 'member', session: lead }],
        step: {
          kind: 'user',
          config: { coordinate: false, limit: 2, members: [{}, {}], recruits: [] },
        },
      },
    },
  ]);
});

test('a mistyped custom model never sends a turn using only its valid prefix', async () => {
  const { user, calls } = session();
  await user.click(await screen.findByRole('button', { name: /^Worker 1 · Codex/ }));
  await user.click(await screen.findByLabelText('Model & settings for Worker 1 · main'));
  const field = screen.getByRole('textbox', { name: 'Model ID' });
  await user.type(field, 'custom/bad');
  await user.click(button('Message main · Worker 1'));
  await user.type(screen.getByLabelText('Message'), 'Check again.{Enter}');
  expect(calls('chat_act')).toEqual([]);
  expect(screen.getByText(/Fix the model ID for Worker 1/)).toBeTruthy();
  await user.clear(field);
  await user.type(field, 'custom-ok');
  await user.click(button('Queue'));
  expect(calls('chat_act')).toHaveLength(1);
});
