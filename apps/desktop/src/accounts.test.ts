import { clearMocks, mockIPC } from '@tauri-apps/api/mocks';
import { cleanup, render, screen, within } from '@testing-library/svelte';
import userEvent from '@testing-library/user-event';
import { afterEach, expect, test } from 'vitest';
import { checkStructure } from './accessibility.test-support';
import App from './App.svelte';
import type { Proposal } from './native';

afterEach(() => {
  cleanup();
  clearMocks();
});

const button = (name: string | RegExp) => screen.findByRole('button', { name });
const userAccount = (name: string) => ({
  name,
  provider: 'claude',
  binary: '/tools/claude',
  direct: true,
});
const inventory = [userAccount('claude-personal'), userAccount('claude-work')];

function launch(accounts = [...inventory], team = true) {
  const user = userEvent.setup();
  const commands: { cmd: string; args: unknown }[] = [];
  let proposal: Proposal;
  mockIPC((cmd, args) => {
    commands.push({ cmd, args });
    switch (cmd) {
      case 'desktop_appearance':
        return 'dark';
      case 'dashboard_read':
        return {
          brand: 'Superquinch',
          pid: 23,
          cursor: 1,
          profiles: team
            ? [
                { name: 'main', provider: 'codex' },
                { name: 'google', provider: 'antigravity' },
                { name: 'prior', provider: 'claude' },
              ]
            : [],
          sessions: [],
          events: [],
          selected: null,
          earlier: false,
        };
      case 'chat_read':
        return { chats: [], selected: null };
      case 'chat_act':
        throw 'Synthetic transport error';
      case 'harness_models':
        return [
          { id: 'verified-model', efforts: ['low', 'high'], tiers: ['priority'], is_default: true },
        ];
      case 'project_pick':
        return { id: 'choice-1', path: '/work/my app' };
      case 'harness_configured':
        return [...accounts];
      case 'harness_scan':
        return {
          providers: [
            { provider: 'claude', candidates: [{ path: '/tools/claude', kind: 'file' }] },
          ],
        };
      case 'harness_review':
        proposal = (args as { proposal: Proposal }).proposal;
        return {
          ...proposal,
          id: 'review',
          resolved_binary: proposal.binary,
          expected_version: '2.1.353',
          sha256: '1'.repeat(64),
        };
      case 'harness_connect':
        accounts.push(userAccount(proposal.name));
        return { ...proposal, version: '2.1.353', sha256: '1'.repeat(64) };
      case 'claude_open':
        return (args as { operation: string }).operation === 'check' ? true : null;
      default:
        throw Error(cmd);
    }
  });
  render(App);
  return { user, calls: (cmd: string) => commands.filter((c) => c.cmd === cmd).map((c) => c.args) };
}

test('personal and work Claude sign-ins use only their native accounts and no project or key fields', async () => {
  const { user, calls } = launch([], false);
  await user.click(await button('Connect Claude Code'));
  await screen.findByDisplayValue('claude-personal');
  expect(screen.queryByText(/api key|profile home|project folder/i)).toBeNull();
  await user.click(await button('Review connection'));
  await user.click(await button('Trust and connect'));
  await user.click(await button('Sign in with Claude Code'));
  expect(screen.queryByText('Signed in')).toBeNull();
  await user.click(await button('Check sign-in'));
  await screen.findByText('Signed in');
  expect(calls('claude_open')).toEqual(
    ['sign_in', 'check'].map((operation) => ({
      name: 'claude-personal',
      operation,
      selection: null,
      lead: null,
    })),
  );
  await user.click(await button('Another harness'));
  await user.click(await button('Add Claude Code account'));
  await screen.findByDisplayValue('claude-work');
  await user.click(await button('Review connection'));
  await user.click(await button('Trust and connect'));
  expect(calls('harness_review')).toEqual(
    inventory.map(({ name, binary, provider }) => ({ proposal: { name, binary, provider } })),
  );
  expect(calls('harness_login')).toEqual([]);
  expect(calls('chat_act')).toEqual([]);
  await user.click((await screen.findAllByRole('button', { name: 'New session' })).at(-1)!);
  const select = await screen.findByRole('combobox', { name: 'Claude Code account' });
  expect((select as HTMLSelectElement).value).toBe('claude-work');
  expect(screen.queryByLabelText('Lead harness')).toBeNull();
  await checkStructure();
});

test('native launch binds the selected folder without forwarding any team chat draft', async () => {
  const { user, calls } = launch();
  await user.type(await screen.findByLabelText('Objective'), 'Private team draft');
  expect(screen.queryByRole('option', { name: /prior/i })).toBeNull();
  expect(screen.queryByRole('button', { name: 'Team chat' })).toBeNull();
  expect(screen.getByRole('option', { name: /claude-work.*handoff/ })).toBeDefined();
  await user.selectOptions(screen.getByLabelText('Lead harness'), 'claude-work');
  await user.click(await button('Choose folder'));
  await screen.findByText('/work/my app');
  await user.click(await button('Open Claude Code'));
  await user.click(await button('Resume session'));
  expect(calls('claude_open')).toEqual(
    ['new', 'resume'].map((operation) => ({
      name: 'claude-work',
      operation,
      selection: 'choice-1',
      lead: null,
    })),
  );
  expect(calls('chat_act')).toEqual([]);
  await user.selectOptions(screen.getByLabelText('Lead harness'), 'main');
  expect(screen.getByDisplayValue('Private team draft')).toBeDefined();
});

test('chat uses a native folder token only at creation and permits clearing it', async () => {
  const { user, calls } = launch();
  await user.click(await button('Choose folder'));
  await user.click(await button('Start session'));
  const action = {
    kind: 'post',
    lead: null,
    step: {
      kind: 'user',
      config: {
        coordinate: true,
        limit: 3,
        members: [{}],
        recruits: [{ profile: 'main', handoff: false, settings: {} }],
      },
    },
    targets: [{ kind: 'spawn', profile: 'main' }],
    text: null,
  };
  expect(calls('chat_act')).toEqual([{ action, selection: 'choice-1' }]);
  await user.click(await button('Remove folder'));
  await user.click(await button('Start session'));
  expect(calls('chat_act')[1]).toEqual({ action });
  expect(calls('claude_open')).toEqual([]);
});

test.each([null, '/work/approved'])(
  'only an explicit project can open in a separate Claude terminal (%s)',
  async (folder) => {
    const lead = 'demo';
    const user = userEvent.setup();
    let terminal: unknown;
    mockIPC((cmd, args) => {
      switch (cmd) {
        case 'desktop_appearance':
          return 'dark';
        case 'harness_configured':
          return inventory;
        case 'dashboard_read':
          return {
            brand: 'Superquinch',
            pid: 2,
            cursor: 1,
            profiles: [{ name: 'primary', provider: 'codex' }],
            sessions: [
              {
                id: lead,
                profile: 'primary',
                provider: 'codex',
                state: 'idle',
                running: false,
                depth: 0,
              },
            ],
            selected: null,
            events: [],
            earlier: false,
          };
        case 'chat_read':
          return {
            chats: [
              { lead, scope: 'a'.repeat(64), total: 1, members: [lead], queued: {}, updated_ms: 0 },
            ],
            selected:
              (args as { lead: string }).lead === lead
                ? {
                    lead,
                    members: [
                      {
                        session: lead,
                        live: false,
                        approval: false,
                        settings: {},
                        agents: [],
                        omitted: 0,
                      },
                    ],
                    posts: [],
                    total: 0,
                  }
                : null,
          };
        case 'project_name':
          return folder;
        case 'claude_open':
          terminal = args;
          return null;
        default:
          throw Error(cmd);
      }
    });
    render(App);
    await user.click(await button('Team settings'));
    await screen.findByText(folder ?? 'No project');
    const detail = screen.queryByText('Open folder in Claude Code');
    if (!folder) {
      expect(detail).toBeNull();
    } else {
      await user.click(detail!);
      await user.selectOptions(await screen.findByLabelText('Claude Code account'), 'claude-work');
      await user.click(await button('Open Claude Code'));
      expect(terminal).toEqual({ name: 'claude-work', operation: 'new', selection: null, lead });
    }
  },
);

test('the lead receives the objective, workers join silently and only selected accounts enter the grant', async () => {
  const { user, calls } = launch();
  const objective = await screen.findByLabelText('Objective');
  expect(calls('harness_models')).toEqual([]);
  await user.click(screen.getByLabelText('Model & settings for Lead · main'));
  await user.click(await button('Load models'));
  await user.selectOptions(
    await screen.findByRole('combobox', { name: 'Model' }),
    'verified-model',
  );
  await user.selectOptions(screen.getByRole('combobox', { name: 'Reasoning effort' }), 'high');
  await user.selectOptions(screen.getByRole('combobox', { name: 'Speed' }), 'fast');
  expect(calls('harness_models')).toEqual([{ profile: 'main', provider: 'codex' }]);
  const picker = screen.getByLabelText('Add worker');
  for (const account of ['main', 'google', 'claude-personal'])
    await user.selectOptions(picker, account);
  const selected = within(screen.getByLabelText('Selected workers'));
  await user.click(selected.getByLabelText('Model & settings for Worker 1 · main'));
  await user.selectOptions(selected.getByRole('combobox', { name: 'Subagents' }), 'off');
  await user.click(screen.getByText('Worker access'));
  await user.selectOptions(screen.getByRole('combobox', { name: 'Tasks per request' }), '4');
  await user.click(screen.getByLabelText('Model & settings for Claude handoff · claude-personal'));
  await user.selectOptions(screen.getByRole('combobox', { name: 'Subagent model' }), 'haiku');
  await user.type(objective, 'Ask the team to review this change.');
  await checkStructure();
  await user.click(await button('Start session'));
  expect(calls('chat_act')).toEqual([
    {
      action: {
        kind: 'post',
        lead: null,
        text: 'Ask the team to review this change.',
        targets: [
          { kind: 'spawn', profile: 'main' },
          { kind: 'join', profile: 'main' },
          { kind: 'join', profile: 'google' },
        ],
        step: {
          kind: 'user',
          config: {
            coordinate: true,
            limit: 4,
            members: [
              { model: 'verified-model', effort: 'high', speed: 'fast' },
              { subagents: 'off' },
              {},
            ],
            recruits: [
              { profile: 'main', handoff: false, settings: {} },
              { profile: 'google', handoff: false, settings: {} },
              { profile: 'claude-personal', handoff: true, settings: { subagent_model: 'haiku' } },
            ],
          },
        },
      },
    },
  ]);
  expect(calls('claude_open')).toEqual([]);
});
