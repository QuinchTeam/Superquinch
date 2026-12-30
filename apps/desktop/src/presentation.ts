import type { Session } from './native';

export function label(value: string): string {
  const words = value.replaceAll('_', ' ');
  return words.charAt(0).toUpperCase() + words.slice(1);
}

export function tone(value: string) {
  if (['running', 'completed', 'tool', 'check'].includes(value)) return 'positive';
  if (['failed', 'disconnected', 'error'].includes(value)) return 'negative';
  if (['waiting_for_approval', 'waiting_for_input', 'rate_limited', 'approval'].includes(value))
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
