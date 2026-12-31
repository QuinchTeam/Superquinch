// Only these passive elements can be produced. Links, images and HTML stay text.
export type Inline =
  string | { kind: 'code'; text: string } | { kind: 'strong' | 'em'; parts: Inline[] };

type Block =
  | { kind: 'paragraph' | 'heading'; parts: Inline[] }
  | { kind: 'list'; start: number | null; items: Inline[][] }
  | { kind: 'code'; text: string };

// Scan each line once. A delimiter can only close the most recent opening.
// Keep unmatched markers visible while a reply is still arriving.
function inline(line: string): Inline[] {
  const stack: { marker: string; parent: Inline[] }[] = [];
  let parts: Inline[] = [];
  let from = 0;
  for (const { 0: marker, 2: code, index } of line.matchAll(/(`{1,3})([^`]+)\1|\*+|_+/g)) {
    const end = index + marker.length;
    const before = line[index - 1] ?? ' ';
    const after = line[end] ?? ' ';
    const close = stack.at(-1)?.marker === marker && !/\s/.test(before) && !/\w/.test(after);
    if (
      !code &&
      !close &&
      (marker.length > 2 || stack.length >= 2 || /\w/.test(before) || /\s/.test(after))
    )
      continue;

    if (from < index) parts.push(line.slice(from, index));
    if (code) {
      parts.push({ kind: 'code', text: code });
    } else if (close) {
      const { parent } = stack.pop()!;
      parent.push({ kind: marker.length === 2 ? 'strong' : 'em', parts });
      parts = parent;
    } else {
      stack.push({ marker, parent: parts });
      parts = [];
    }
    from = end;
  }
  if (from < line.length) parts.push(line.slice(from));
  while (stack.length) {
    const { marker, parent } = stack.pop()!;
    parent.push(marker, ...parts);
    parts = parent;
  }
  return parts;
}

export function replyBlocks(body: string): Block[] | null {
  // Bound both scanning and generated DOM across a page of replies. Larger
  // or unusually dense messages stay readable as a single literal paragraph.
  if (body.length > 32 * 1024 || (body.match(/[\r\n]|`+|\*+|_+/g)?.length ?? 0) > 1024) return null;

  const lines = body.split(/\r\n?|\n/);
  const blocks: Block[] = [];
  for (let i = 0; i < lines.length; i++) {
    const line = lines[i]!;
    if (!line.trim()) continue;
    const fence = /^ {0,3}(`{3,}|~{3,})(?:[ \t]*[\w.+#-]+)?[ \t]*$/.exec(line)?.[1];
    if (fence && i + 1 < lines.length) {
      const start = i + 1;
      while (++i < lines.length) {
        const end = lines[i]!.trim();
        if (end.startsWith(fence) && /^(`+|~+)$/.test(end)) break;
      }
      blocks.push({ kind: 'code', text: lines.slice(start, i).join('\n') });
      continue;
    }

    const previous = lines[i - 1]?.trim() ? blocks.at(-1) : undefined;
    const heading = /^ {0,3}#{1,6}[ \t]+(.+)$/s.exec(line);
    const item = /^ {0,3}(?:[-*+]|(\d{1,3})[.)])[ \t]+(.+)$/s.exec(line);
    if (heading) {
      blocks.push({ kind: 'heading', parts: inline(heading[1]!) });
    } else if (item) {
      const start = item[1] ? Number(item[1]) : null;
      const parts = inline(item[2]!);
      if (previous?.kind === 'list' && (previous.start === null) === (start === null))
        previous.items.push(parts);
      else blocks.push({ kind: 'list', start, items: [parts] });
    } else if (previous?.kind === 'paragraph') {
      previous.parts.push('\n', ...inline(line));
    } else {
      blocks.push({ kind: 'paragraph', parts: inline(line) });
    }
  }
  return blocks;
}
