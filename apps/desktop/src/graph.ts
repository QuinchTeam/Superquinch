import type { Agent, Conversation, Delivery, Member, Session } from './native';
import { agentTree, label } from './presentation';

export interface Point {
  x: number;
  y: number;
}
export interface Camera extends Point {
  scale: number;
}
export interface Vertex {
  id: string;
  owner: string;
  parent?: string;
  uncertain?: boolean;
  kind: 'lead' | 'worker' | 'child';
  name: string;
  role: string;
  provider: string;
  profile: string;
  model?: string;
  task: string | null;
  index?: number;
  state: string;
  flow: 'out' | 'back' | null;
  reviewed?: number;
  branch: number;
}

function nativeState(agent: Agent, live: boolean) {
  switch (agent.status) {
    case 'running':
    case 'started':
    case 'interacted':
    case 'inProgress':
      return live ? 'Active' : 'Last seen';
    case 'pendingInit':
    case 'pending':
      return live ? 'Starting' : 'Last seen';
    case 'requires_action':
      return live ? 'Needs input' : 'Last seen';
    case 'completed':
      return 'Done';
    case 'errored':
    case 'failed':
      return 'Failed';
    case 'notFound':
      return 'Missing';
    case 'shutdown':
    case 'killed':
      return 'Stopped';
    default:
      return label(agent.status) || 'Unknown';
  }
}

function harnessState(
  member: Member,
  session: Session | undefined,
  fresh: boolean,
  delivery?: Delivery,
) {
  if (!fresh) return 'Last seen';
  if (member.approval) return 'Approval';
  if (member.live) return 'Active';
  // Chat and the session monitor refresh separately. A newer completion
  // can settle the running task only when both reports identify it.
  if (session?.state === 'running') {
    if (!session.task || session.task !== delivery?.task) return 'Updating';
  } else if (session && session.state !== 'idle') return label(session.state);
  if (session?.queued || delivery?.status === 'queued') return 'Queued';
  switch (delivery?.status) {
    case 'completed':
      return 'Done';
    case 'subagents_incomplete':
      return 'Partial';
    case 'failed':
    case 'disconnected':
    case 'interrupted':
    case 'withdrawn':
    case 'unsent':
      return label(delivery.status);
    default:
      if (session?.state === 'running') return 'Updating';
      return session ? 'Idle' : 'Unknown';
  }
}

// Only the latest page describes current traffic. A direct message to a worker
// isn't an assignment. A review must refer to that exact delegation round.
export function diagram(room: Conversation, sessions: Session[], fresh: boolean, latest = true) {
  const nodes: Vertex[] = [];
  const posts = latest ? room.posts.slice().reverse() : [];
  const reviews = posts.filter((p) => p.step?.kind === 'review');
  room.members.forEach((m, i) => {
    const session = sessions.find((s) => s.id === m.session);
    const lead = m.session === room.lead;
    const role = lead ? 'Lead' : 'Worker ' + i;
    const match = (d: Delivery) => d.session === m.session && (!m.task || m.task === d.task);
    const post = posts.find((p) => p.deliveries.some(match));
    const delivery = post?.deliveries.find(match);
    const state = harnessState(m, session, fresh, delivery);
    let flow: Vertex['flow'] = null;
    let reviewed: number | undefined;
    if (!lead && fresh && post?.step?.kind === 'assignment') {
      if (state === 'Active' && delivery?.status === 'running') flow = 'out';
      const source = post.step.source;
      const review = reviews.find((p) => p.step?.kind === 'review' && p.step.source === source);
      const receipt = review?.deliveries.find((d) => d.session === room.lead);
      if (state === 'Done' || state === 'Partial') {
        if (
          receipt?.status === 'running' &&
          room.members[0]?.live &&
          receipt.task === room.members[0].task
        )
          flow = 'back';
        if (flow === 'back' || receipt?.status === 'completed') reviewed = review?.offset;
      }
    }
    const task = m.task ?? delivery?.task ?? null;
    const identity = {
      owner: m.session,
      profile: session?.profile ?? '',
      provider: session?.provider ?? '',
      role,
      branch: i,
      task,
    };
    nodes.push({
      ...identity,
      id: m.session,
      parent: lead ? undefined : room.lead,
      kind: lead ? 'lead' : 'worker',
      name: role,
      model: m.settings.model,
      state,
      flow,
      reviewed,
    });

    // Host indices are per observation, never global. Walking parents first
    // also cuts broken cycles without attaching children to another session.
    const known = new Map<number, string>();
    for (const { agent } of agentTree(m.agents)) {
      const id = m.session + ':' + (task ?? '') + ':' + agent.index;
      const parent = agent.parent === 0 ? m.session : known.get(agent.parent ?? -1);
      const status = nativeState(agent, m.live && fresh);
      nodes.push({
        ...identity,
        id,
        parent: parent ?? m.session,
        uncertain: !parent,
        kind: 'child',
        name: 'Subagent ' + agent.index,
        index: agent.index,
        model: agent.settings.model,
        state: status,
        flow: latest && status === 'Active' ? 'out' : null,
      });
      known.set(agent.index, id);
    }
  });
  return nodes;
}

export type Placed = Vertex & Point & { w: number; h: number; small?: boolean };
export interface Chart {
  nodes: Placed[];
  vertical: boolean;
}
const size = {
  lead: { w: 180, h: 108 },
  worker: { w: 160, h: 98 },
  child: { w: 138, h: 70 },
};

// Grow two trees outwards. The cross-axis span includes every descendant,
// so siblings stay disjoint even when only one worker has a deep subtree.
export function chart(
  vertices: Vertex[],
  vertical: boolean,
  density: 'normal' | 'tight' | 'small' = 'normal',
): Chart {
  const compact = density !== 'normal';
  const small = density === 'small';
  const nodes = vertices.map((v) => ({
    ...v,
    ...(small && v.kind === 'child' ? { w: 106, h: 33, small: true } : size[v.kind]),
    x: 0,
    y: 0,
  }));
  const lead = nodes[0];
  if (!lead) return { nodes, vertical };
  const children = new Map<string, Placed[]>();
  for (const node of nodes) {
    if (!node.parent) continue;
    if (!children.has(node.parent)) children.set(node.parent, []);
    children.get(node.parent)!.push(node);
  }
  const depth = (n: Placed) => (vertical ? n.h : n.w);
  const gap = small
    ? 8
    : vertical
      ? compact
        ? 16
        : 22
      : nodes.length > 13
        ? 24
        : compact
          ? 40
          : 52;
  const distance = vertical ? (compact ? 36 : 58) : compact ? 44 : 76;
  const spans = new Map<string, number>();
  function total(row: Placed[]): number {
    return row.reduce((sum, n) => sum + span(n), 0) + Math.max(0, row.length - 1) * gap;
  }
  function span(n: Placed): number {
    const measured = spans.get(n.id);
    if (measured) return measured;
    const result = Math.max(vertical ? n.w : n.h, total(children.get(n.id) ?? []));
    spans.set(n.id, result);
    return result;
  }
  function place(parent: Placed, row: Placed[], sign: number) {
    let cross = (vertical ? parent.x : parent.y) - total(row) / 2;
    for (const n of row) {
      const main =
        (vertical ? parent.y : parent.x) + sign * ((depth(parent) + depth(n)) / 2 + distance);
      const mid = cross + span(n) / 2;
      n.x = vertical ? mid : main;
      n.y = vertical ? main : mid;
      cross += span(n) + gap;
      place(n, children.get(n.id) ?? [], sign);
    }
  }
  const branches = children.get(lead.id) ?? [];
  const left: Placed[] = [],
    right: Placed[] = [];
  for (const node of branches.filter((n) => n.kind === 'worker'))
    (node.branch % 2 ? left : right).push(node);
  for (const node of branches.filter((n) => n.kind === 'child'))
    (total(left) <= total(right) ? left : right).push(node);
  place(lead, left, -1);
  place(lead, right, 1);
  return { nodes, vertical };
}

export function fit(graph: Chart, width: number, height: number): Camera {
  if (!graph.nodes.length) return { scale: 1, x: width / 2, y: height / 2 };
  const left = Math.min(...graph.nodes.map((n) => n.x - n.w / 2));
  const top = Math.min(...graph.nodes.map((n) => n.y - n.h / 2));
  const right = Math.max(...graph.nodes.map((n) => n.x + n.w / 2));
  const bottom = Math.max(...graph.nodes.map((n) => n.y + n.h / 2));
  const scale = Math.max(
    0.05,
    Math.min(1.17, (width - 40) / (right - left), (height - 40) / (bottom - top)),
  );
  // Anchor the lead in the middle where space allows. Shift just enough to
  // keep an asymmetric team's outermost nodes in view.
  const center = (extent: number, min: number, max: number) =>
    Math.max(20 - min * scale, Math.min(extent / 2, extent - 20 - max * scale));
  return { scale, x: center(width, left, right), y: center(height, top, bottom) };
}

// Keep the larger labels when either orientation can accommodate them.
export function automatic(vertices: Vertex[], width: number, height: number, vertical?: boolean) {
  for (const density of ['normal', 'tight', 'small'] as const) {
    const wide = chart(vertices, false, density);
    const tall = chart(vertices, true, density);
    const wideScale = fit(wide, width, height).scale,
      tallScale = fit(tall, width, height).scale;
    const useTall = vertical ?? tallScale > wideScale * 1.08;
    const scale = useTall ? tallScale : wideScale;
    if (
      density === 'small' ||
      (density === 'normal' ? scale >= 0.9 : scale >= 0.64 || vertices.length < 12)
    )
      return useTall ? tall : wide;
  }
  return chart(vertices, false);
}

export function zoomAt(camera: Camera, scale: number, x: number, y: number): Camera {
  scale = Math.min(2.4, Math.max(0.05, scale));
  return {
    scale,
    x: x - ((x - camera.x) * scale) / camera.scale,
    y: y - ((y - camera.y) * scale) / camera.scale,
  };
}

export function resizeChat(width: number, chosen?: number) {
  return Math.round(Math.max(320, Math.min(width - 360, chosen ?? Math.min(width * 0.315, 540))));
}

export function connector(parent: Placed, child: Placed, vertical: boolean) {
  const dx = child.x - parent.x;
  const dy = child.y - parent.y;
  // Keep the auto layout's shared ports even at the outermost branches.
  // Switch sides when a node is dragged past its parent.
  const across = Math.abs(dx) > (child.w + parent.w) / 2;
  const down = Math.abs(dy) > (child.h + parent.h) / 2;
  const upright = vertical ? down || !across : !across && down;
  const hx = upright ? 0 : Math.sign(dx) / 2;
  const hy = upright ? Math.sign(dy) / 2 : 0;
  const start = { x: parent.x + parent.w * hx, y: parent.y + parent.h * hy };
  const end = { x: child.x - child.w * hx, y: child.y - child.h * hy };
  const mx = (start.x + end.x) / 2,
    my = (start.y + end.y) / 2;
  const controls = upright ? [start.x, my, end.x, my] : [mx, start.y, mx, end.y];
  const path =
    'M' + start.x + ' ' + start.y + ' C' + controls.join(' ') + ' ' + end.x + ' ' + end.y;
  const angle =
    (Math.atan2((end.y - start.y) * (upright ? 1 : 2), (end.x - start.x) * (upright ? 2 : 1)) *
      180) /
    Math.PI;
  return { start, end, path, mx, my, angle };
}
