import { expect, test } from 'vitest';
import type { Agent, Conversation, Delivery, Member, Session } from './native';
import { automatic, chart, diagram, fit, resizeChat, zoomAt } from './graph';

const child = (index: number, parent: number | null = 0, status = 'completed'): Agent => ({
  index,
  parent,
  status,
  settings: { model: 'small' },
});
function member(session: string, agents: Agent[] = [], live = false): Member {
  return {
    session,
    live,
    agents,
    task: session + '-task',
    approval: false,
    settings: {},
    omitted: 0,
    activity: null,
    input: null,
    output: null,
    preview: null,
  };
}
function room(...members: Member[]): Conversation {
  return { lead: 'lead', members: [member('lead'), ...members], posts: [], total: 0 };
}
const sessions = ['lead', 'a', 'b'].map((id): Session => ({
  id,
  state: 'idle',
  profile: 'main',
  provider: 'codex',
  parent: null,
  depth: 0,
  running: false,
  pending: false,
  task: null,
  queued: 0,
  editor: false,
}));
const delivery = (m: Member, status: Delivery['status']): Delivery => ({
  session: m.session,
  spawned: false,
  task: m.task,
  body: null,
  status,
});
const reports = () => [child(1), child(2, null), child(3), child(4)];

test('two independent sets of four form a balanced map around the lead at both aspect ratios', () => {
  const nodes = diagram(room(member('a', reports()), member('b', reports())), sessions, true);
  expect(nodes).toHaveLength(11);
  expect(new Set(nodes.map((n) => n.id)).size).toBe(11);
  for (const id of ['a', 'b']) {
    const children = nodes.filter((n) => n.parent === id);
    expect(children).toHaveLength(4);
    expect(children[1]?.uncertain).toBe(true);
    expect(children.every((n) => n.state === 'Done')).toBe(true);
  }
  for (const vertical of [true, false]) {
    const graph = chart(nodes, vertical);
    expect(graph.nodes[0]).toMatchObject({ x: 0, y: 0 });
    const view = fit(graph, 1000, 700);
    expect(view.x).toBeCloseTo(500);
    expect(view.y).toBeCloseTo(350);
    for (const node of graph.nodes) {
      expect(Math.abs(view.x + node.x * view.scale - 500) + (node.w * view.scale) / 2).toBeLessThan(
        500,
      );
      expect(Math.abs(view.y + node.y * view.scale - 350) + (node.h * view.scale) / 2).toBeLessThan(
        350,
      );
    }
  }
});

test('group by reporting session, preserve native nesting, and break malformed cycles', () => {
  const data = room(
    member('a', [child(1, 2), child(2, 1), child(3, 2), child(4, 42)]),
    member('b', reports()),
  );
  data.members[0]!.agents = [child(1, 0), child(2, 1)];
  const nodes = diagram(data, sessions, true);
  expect(nodes.filter((n) => n.owner === 'lead')[2]?.parent).toBe(nodes[1]?.id);
  const underA = nodes.filter((n) => n.owner === 'a');
  expect(underA[3]?.parent).toBe(underA[2]?.id);
  expect(underA[4]).toMatchObject({ parent: 'a', uncertain: true });
  for (const vertical of [true, false]) {
    const layout = chart(nodes, vertical).nodes;
    expect(layout).toHaveLength(nodes.length);
    for (const n of layout)
      for (const other of layout)
        if (n !== other)
          expect(
            Math.abs(n.x - other.x) >= (n.w + other.w) / 2 ||
              Math.abs(n.y - other.y) >= (n.h + other.h) / 2,
          ).toBe(true);
  }
});

test('only live assignments and matching reviews show directional activity', () => {
  const a = member('a', [child(1, 0, 'running')], true);
  const data = room(a, member('b'));
  const lead = data.members[0]!;
  const job = {
    offset: 1,
    created_ms: 1,
    text: null,
    step: { kind: 'assignment' as const, source: 0 },
    deliveries: [delivery(a, 'running')],
  };
  data.posts = [job];
  const states = () => diagram(data, sessions, true);
  expect(states()[1]).toMatchObject({ state: 'Active', flow: 'out' });
  expect(states()[2]).toMatchObject({ state: 'Active', flow: 'out' });
  expect(states()[3]).toMatchObject({ state: 'Idle', flow: null });
  a.approval = true;
  expect(states()[1]).toMatchObject({ state: 'Approval', flow: null });
  a.approval = false;
  data.posts = [{ ...job, step: { kind: 'user' } }];
  expect(states()[1]?.flow).toBeNull();
  a.live = false;
  lead.live = true;
  job.deliveries = [delivery(a, 'completed')];
  data.posts = [
    job,
    {
      offset: 2,
      created_ms: 2,
      text: null,
      step: { kind: 'review', source: 0 },
      deliveries: [delivery(lead, 'running')],
    },
  ];
  expect(states()[1]).toMatchObject({ state: 'Done', flow: 'back' });
  expect(states()[2]).toMatchObject({ state: 'Last seen', flow: null });
  expect(diagram(data, sessions, false).every((n) => n.state !== 'Active' && !n.flow)).toBe(true);
  data.posts[1]!.step = { kind: 'review', source: 9 };
  expect(states()[1]?.flow).toBeNull();
  job.deliveries = [delivery(a, 'subagents_incomplete')];
  expect(states()[1]?.state).toBe('Partial');
  a.task = 'another-task';
  expect(states()[1]?.state).toBe('Idle');
});

test('a chat receipt can settle the same task before the session monitor refreshes', () => {
  const worker = member('a');
  const data = room(worker);
  const lead = data.members[0]!;
  lead.live = true;
  const completed = delivery(worker, 'completed');
  worker.task = null;
  data.posts = [
    {
      offset: 1,
      created_ms: 1,
      step: { kind: 'assignment', source: 0 },
      text: null,
      deliveries: [completed],
    },
    {
      offset: 2,
      created_ms: 2,
      step: { kind: 'review', source: 0 },
      text: null,
      deliveries: [delivery(lead, 'running')],
    },
  ];
  const state = (task: string | null) =>
    diagram(data, [{ ...sessions[1]!, state: 'running', running: true, task }], true)[1];
  expect(state('a-task')).toMatchObject({ state: 'Done', flow: 'back' });
  expect(state('another-task')).toMatchObject({ state: 'Updating', flow: null });
  expect(state(null)).toMatchObject({ state: 'Updating', flow: null });
  completed.status = 'running';
  expect(state('a-task')).toMatchObject({ state: 'Updating', flow: null });
});

test('zoom holds the point under the cursor and chat width leaves the map usable', () => {
  const before = { x: 320, y: 300, scale: 0.9 };
  const next = zoomAt(before, 1.4, 123, 231);
  expect((123 - next.x) / next.scale).toBeCloseTo((123 - before.x) / before.scale);
  expect((231 - next.y) / next.scale).toBeCloseTo((231 - before.y) / before.scale);
  expect(resizeChat(1200, 100)).toBe(320);
  expect(resizeChat(1200, 500)).toBe(500);
  expect(resizeChat(1200, 2000)).toBeLessThanOrEqual(840);
});

test('a crowded seven-worker team keeps every child visible and independently addressable on the map', () => {
  const workers = Array.from({ length: 7 }, (_, i) => member('worker' + i, reports()));
  const graph = automatic(diagram(room(...workers), sessions, true), 700, 460);
  expect(graph.nodes.filter((n) => n.small)).toHaveLength(28);
  expect(graph.nodes).toHaveLength(36);
  expect(fit(graph, 700, 460).scale).toBeGreaterThan(0.62);
  expect(
    automatic(diagram(room(...workers.slice(0, 2)), sessions, true), 700, 460).nodes.some(
      (n) => n.small,
    ),
  ).toBe(false);
});
