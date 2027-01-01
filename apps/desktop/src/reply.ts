import { Lexer, type MarkedToken, type Token } from 'marked';

// Use the lexer alone, without extensions or an HTML renderer. Only the Svelte
// template decides which elements exist. No provider data becomes a DOM tag.
export function builtins(tokens: Token[]): MarkedToken[] {
  return tokens as MarkedToken[];
}

// Some assistants wrap a citation immediately after its label. Only fold a
// plain label around a URL the lexer has already identified. Code, escaped
// punctuation and arbitrary multi-line text must retain their literal form.
function joinCitations(tokens: MarkedToken[]) {
  for (let i = 1; i + 1 < tokens.length; i++) {
    const link = tokens[i],
      left = tokens[i - 1],
      right = tokens[i + 1];
    if (
      link?.type !== 'link' ||
      !link.autolink ||
      !/^https?:\/\//i.test(link.raw) ||
      left?.type !== 'text' ||
      left.tokens ||
      right?.type !== 'text' ||
      right.tokens ||
      !right.text.startsWith(')')
    )
      continue;
    const match = /\[([^[\]\n]{1,160})\][ \t]*\n[ \t]*\($/.exec(left.text);
    if (!match?.[1] || left.text[match.index - 1] === '!') continue;
    left.text = left.text.slice(0, match.index);
    right.text = right.text.slice(1);
    link.text = match[1];
    link.tokens = [{ type: 'text', text: link.text, raw: link.text }];
  }
}

// Bound both scanning and generated DOM across a page of replies. Larger
// or unusually dense messages stay readable as a single literal paragraph.
function fits(tokens: Token[], budget: { left: number }, depth = 0): boolean {
  if (depth > 16 || (budget.left -= tokens.length) < 0) return false;
  joinCitations(builtins(tokens));
  const children = (list: Token[]) => fits(list, budget, depth + 1);
  for (const token of builtins(tokens)) {
    if (token.type === 'table') {
      if ((budget.left -= (token.rows.length + 1) * token.header.length) < 0) return false;
      for (const row of [token.header, ...token.rows])
        if (!row.every((cell) => children(cell.tokens))) return false;
    } else if (token.type === 'list') {
      if (!children(token.items)) return false;
    } else if ('tokens' in token && token.tokens && !children(token.tokens)) return false;
  }
  return true;
}

export function replyBlocks(body: string) {
  if (body.length > 32 * 1024 || (body.match(/[\r\n]|`+|\*+|_+|~+|[>|[\]]/g)?.length ?? 0) > 1024)
    return null;
  // Ragged GFM rows expand to the width of the header. Reject pathological
  // dimensions before the lexer allocates the rectangular table.
  if (body.split('\n').some((line) => line.split('|', 50).length === 50)) return null;
  try {
    const tokens = Lexer.lex(body, { gfm: true });
    return fits(tokens, { left: 2304 }) ? tokens : null;
  } catch {
    return null;
  }
}

const symbols: Record<string, string> = {
  amp: '&',
  lt: '<',
  gt: '>',
  quot: '"',
  apos: "'",
  nbsp: '\u00a0',
  mdash: '—',
  ndash: '–',
  hellip: '…',
  copy: '©',
  times: '×',
  divide: '÷',
  le: '≤',
  ge: '≥',
  ne: '≠',
  rarr: '→',
  larr: '←',
  harr: '↔',
  plusmn: '±',
  deg: '°',
  bull: '•',
  check: '✓',
  alpha: 'α',
  beta: 'β',
  pi: 'π',
};
export function prose(text: string) {
  return text.replace(
    /&(#[0-9]{1,7}|#[xX][\da-fA-F]{1,6}|[a-zA-Z]{2,12});/g,
    (match, key: string) => {
      if (!key.startsWith('#')) return Object.hasOwn(symbols, key) ? symbols[key]! : match;
      const code = Number(key.slice(1).replace(/^x/i, '0x'));
      if (code > 0x10ffff) return match;
      const c = String.fromCodePoint(code);
      return /[\p{Cc}\p{Cs}\p{Bidi_Control}]/u.test(c) ? match : c;
    },
  );
}

// References can be inspected and copied. No file access or navigation.
export interface Reference {
  href: string;
  caption: string;
  file: boolean;
}
export function reference(href: string): Reference | null {
  if (!href || /[\p{Cc}\p{Bidi_Control}]/u.test(href)) return null;
  if (!/^https?:\/\/[^/\s]/i.test(href)) {
    const file =
      /^(?:[a-z]:[\\/]|\/(?!\/)|\.{1,2}\/|~\/|#|[\w@.-]+\/|[\w.-]+\.\w+(?:#|:\d|$))/i.test(href);
    return file ? { href, caption: href, file: true } : null;
  }
  if (/[\s\\]/u.test(href)) return null;
  try {
    const url = new URL(href);
    return !url.username && !url.password
      ? { href: url.href, caption: url.hostname, file: false }
      : null;
  } catch {
    return null;
  }
}
