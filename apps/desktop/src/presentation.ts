import type { Session } from './native';

export function label(value: string): string {
  const words = value.replaceAll('_', ' ');
  return words.charAt(0).toUpperCase() + words.slice(1);
}

export function tone(value: string) {
  if (['running', 'completed', 'tool', 'check'].includes(value)) return 'positive';
  if (['failed', 'disconnected', 'error'].includes(value)) return 'negative';
  if (
    [
      'waiting_for_approval',
      'waiting_for_input',
      'rate_limited',
      'approval',
      'subagents_incomplete',
    ].includes(value)
  )
    return 'attention';
  return 'neutral';
}

export function matches(sessions: Session[], query: string) {
  const term = query.trim().toLowerCase();
  if (!term) return sessions;
  const visible = new Set<string>();
  // The host emits parents first. Keep every ancestor of a matching row.
  for (let i = sessions.length - 1; i >= 0; i--) {
    const s = sessions[i];
    if (
      s &&
      (visible.has(s.id) ||
        [s.id, s.profile, s.provider, label(s.state), s.task].some((part) =>
          part?.toLowerCase().includes(term),
        ))
    ) {
      visible.add(s.id);
      if (s.parent) visible.add(s.parent);
    }
  }
  return sessions.filter((s) => visible.has(s.id));
}

export function subtree(sessions: Session[], id: string) {
  const included = new Set([id]);
  return sessions.filter((item) => {
    if (item.parent && included.has(item.parent)) included.add(item.id);
    return included.has(item.id);
  });
}

export function steeringError(text: string) {
  if (!text.trim()) return 'Enter a direction.';
  if (new TextEncoder().encode(text).byteLength > 4096) return 'Use at most 4,096 UTF-8 bytes.';
  if (
    [...text].some(
      (char) => char.charCodeAt(0) < 32 || (char.charCodeAt(0) >= 127 && char.charCodeAt(0) <= 159),
    )
  ) {
    return 'Use one line without control characters.';
  }
  return '';
}

export function messageIssue(text: string) {
  if (new TextEncoder().encode(text).length > 4096)
    return 'Messages can contain up to 4,096 UTF-8 bytes.';
  if (
    [...text].some((c) => {
      const n = c.codePointAt(0)!;
      return (
        (n < 32 && ![9, 10, 13].includes(n)) ||
        (n >= 127 && n <= 159) ||
        (n >= 0xd800 && n <= 0xdfff) ||
        /\p{Bidi_Control}/u.test(c)
      );
    })
  )
    return 'Remove control characters before sending.';
  return '';
}

export function agentTree(agents: import('./native').Agent[]) {
  const visited = new Set<number>();
  const rows: { agent: import('./native').Agent; depth: number }[] = [];
  function emit(agent: import('./native').Agent, depth: number) {
    if (visited.has(agent.index)) return;
    visited.add(agent.index);
    rows.push({ agent, depth });
    for (const child of agents) if (child.parent === agent.index) emit(child, depth + 1);
  }
  for (const agent of agents) if (agent.parent === 0 || agent.parent === null) emit(agent, 1);
  for (const agent of agents) emit(agent, 1);
  return rows;
}
