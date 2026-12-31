import { afterEach, expect, test } from 'vitest';
import { cleanup, render, screen, within } from '@testing-library/svelte';
import userEvent from '@testing-library/user-event';
import { mockIPC, clearMocks } from '@tauri-apps/api/mocks';
import { checkStructure } from './accessibility.test-support';
import App from './App.svelte';

afterEach(() => {
  cleanup();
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
  expect(leadReports.queryByRole('button')).toBeNull();
  expect(workerReports.queryByRole('button')).toBeNull();
  expect(team.getAllByRole('button', { name: /^Message / })).toHaveLength(3);
  await checkStructure();
});
