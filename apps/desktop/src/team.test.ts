import { afterEach, expect, test, vi } from 'vitest';
import { cleanup, render, screen, within } from '@testing-library/svelte';
import userEvent from '@testing-library/user-event';
import { mockIPC, clearMocks } from '@tauri-apps/api/mocks';
import { checkStructure } from './accessibility.test-support';
import App from './App.svelte';
import AgentMap from './AgentMap.svelte';
import type { Vertex } from './graph';
import { tick } from 'svelte';

afterEach(() => {
  cleanup();
  vi.useRealTimers();
  clearMocks();
});

test('expanded session details keep read-only subagents grouped by reporting harness', async () => {
  const user = userEvent.setup();
  const lead = 'lead';
  const ids = [lead, 'reviewer', 'tester'];
  const sessions = ids.map((id, index) => ({
    id,
    profile: id,
    state: index === 1 ? 'running' : 'idle',
    provider: index === 1 ? 'antigravity' : 'codex',
  }));
  const agent = (index: number, parent: number | null, model: string) => ({
    index,
    parent,
    settings: { model },
    status: 'completed',
  });
  const reports = [
    [agent(1, 0, 'first'), agent(2, null, 'unlinked'), agent(3, 1, 'nested')],
    [agent(1, 0, 'separate')],
    [],
  ];
  const members = ids.map((session, i) => ({
    session,
    live: i === 1,
    settings: {},
    agents: reports[i],
  }));
  mockIPC((command, args) => {
    switch (command) {
      case 'desktop_appearance':
        return 'dark';
      case 'dashboard_read':
        return { cursor: 1, profiles: [], sessions, events: [] };
      case 'harness_configured':
        return [];
      case 'chat_read':
        return {
          chats: [{ lead, members: ids, title: 'Team review', queued: {} }],
          selected: (args as { lead: string }).lead === lead ? { lead, members, posts: [] } : null,
        };
      default:
        throw Error(command);
    }
  });
  render(App);
  const team = within(await screen.findByRole('complementary', { name: 'Live team' }));
  const map = within(team.getByRole('group', { name: 'Team map' }));
  expect(map.getAllByRole('button')).toHaveLength(7);
  const worker = map.getByRole('button', { name: /^Worker 1 · Antigravity · reviewer · Active/ });
  await user.click(worker);
  expect(team.getByRole('region', { name: 'Worker 1 details' })).toBeTruthy();
  expect(team.getByRole('button', { name: 'Message reviewer · Worker 1' })).toBeTruthy();
  await user.keyboard('{Escape}');
  expect(document.activeElement).toBe(worker);
  await user.click(map.getByRole('button', { name: /^Lead · Subagent 2/ }));
  const details = within(team.getByRole('region', { name: 'Subagent 2 details' }));
  expect(details.getByText('Parent unknown')).toBeTruthy();
  expect(details.getByText('unlinked')).toBeTruthy();
  expect(details.queryByRole('button', { name: /^Message / })).toBeNull();
  await user.click(team.getByRole('button', { name: 'Team settings' }));
  await user.click(team.getAllByText('Last reported details')[0]!);
  await user.click(team.getByText('Live details'));
  const leadReports = within(team.getByRole('list', { name: 'Lead · Codex subagents' }));
  const workerReports = within(
    team.getByRole('list', { name: 'Worker 1 · Antigravity subagents' }),
  );
  expect(
    leadReports.getAllByRole('listitem').map((li) => li.querySelector('strong')?.textContent),
  ).toEqual(['Subagent 1', 'Subagent 3', 'Subagent 2']);
  expect(leadReports.getByText('nested').closest('li')?.textContent).toContain('Under subagent 1');
  expect(leadReports.getByText('unlinked').closest('li')?.textContent).toContain('Parent unknown');
  expect(leadReports.queryByText('separate')).toBeNull();
  expect(workerReports.getByText('separate')).toBeDefined();
  expect(team.getByText('No subagents reported by Codex')).toBeTruthy();
  expect(team.queryByRole('list', { name: 'Worker 2 · Codex subagents' })).toBeNull();
  expect(leadReports.queryByRole('button')).toBeNull();
  expect(workerReports.queryByRole('button')).toBeNull();
  expect(team.getAllByRole('button', { name: /^Message / })).toHaveLength(3);
  await checkStructure();
  await user.click(team.getByRole('button', { name: 'Close details' }));
  await user.click(team.getByRole('button', { name: 'Hide subagents' }));
  expect(map.getAllByRole('button')).toHaveLength(3);
  expect(map.getByText('3 subagents')).toBeTruthy();
  await user.click(team.getByRole('button', { name: 'Show subagents' }));
  expect(map.getAllByRole('button')).toHaveLength(7);

  const grip = screen.getByRole('slider', { name: 'Chat width' });
  grip.focus();
  await user.keyboard('{Home}{ArrowLeft}');
  expect(grip.getAttribute('aria-valuenow')).toBe('344');
  await user.type(screen.getByLabelText('Message'), 'Keep my draft');
  await user.click(screen.getByRole('button', { name: 'Hide chat' }));
  expect(screen.queryByRole('region', { name: 'Session chat' })).toBeNull();
  await user.click(screen.getByRole('button', { name: 'Show chat' }));
  expect(screen.getByRole<HTMLTextAreaElement>('textbox', { name: 'Message' }).value).toBe(
    'Keep my draft',
  );
  expect(grip.isConnected).toBe(false);
  expect(screen.getByRole('slider', { name: 'Chat width' }).getAttribute('aria-valuenow')).toBe(
    '344',
  );
});

test('a return persists across polls and never replays on opening a finished session', async () => {
  vi.useFakeTimers();
  const lead: Vertex = {
    id: 'lead',
    kind: 'lead',
    owner: 'lead',
    role: 'Lead',
    branch: 0,
    name: 'Lead',
    provider: 'codex',
    profile: 'main',
    task: 'job',
    state: 'Active',
    flow: null,
  };
  const child: Vertex = {
    ...lead,
    kind: 'child',
    id: 'one',
    parent: 'lead',
    name: 'Subagent 1',
    state: 'Done',
  };
  const next = (n: Vertex) => ({ vertices: [lead, { ...n }], select: vi.fn(), dismiss: vi.fn() });
  const { container, rerender } = render(AgentMap, next(child));
  const flow = () => container.querySelector('.wire')?.getAttribute('data-flow');
  expect(flow()).toBeNull();
  await rerender(next({ ...child, state: 'Active', flow: 'out' }));
  expect(flow()).toBe('out');
  await rerender(next(child));
  expect(flow()).toBe('back');
  vi.advanceTimersByTime(800);
  await rerender(next(child));
  expect(flow()).toBe('back');
  vi.advanceTimersByTime(900);
  await tick();
  expect(flow()).toBeNull();
  await rerender(next(child));
  expect(flow()).toBeNull();
});
