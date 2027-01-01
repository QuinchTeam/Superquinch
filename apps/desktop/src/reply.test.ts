import { afterEach, expect, test } from 'vitest';
import { clearMocks, mockIPC } from '@tauri-apps/api/mocks';
import { cleanup, render, screen } from '@testing-library/svelte';
import userEvent from '@testing-library/user-event';
import { checkStructure } from './accessibility.test-support';
import App from './App.svelte';
import Reply from './Reply.svelte';

afterEach(() => {
  cleanup();
  clearMocks();
});

test('chat formats the worker reply while keeping the prompt and editable quote literal', async () => {
  const user = userEvent.setup();
  const prompt = '### Check **this**';
  const body =
    '### 🟢 Worker 1\n\n**Question:** Which file?\n**Answer:** `src/main.rs` is *ready*.';
  const lead = 'lead';
  const members = [lead, 'worker'];
  const sessions = members.map((id) => ({
    id,
    profile: id,
    provider: 'codex',
    state: 'idle',
  }));
  const selected = {
    lead,
    total: 1,
    members: members.map((session) => ({ session, settings: {}, agents: [] })),
    posts: [
      {
        offset: 0,
        created_ms: 1,
        text: prompt,
        deliveries: [{ session: 'worker', status: 'completed', body }],
      },
    ],
  };
  mockIPC((cmd, args) => {
    switch (cmd) {
      case 'desktop_appearance':
        return 'dark';
      case 'harness_configured':
        return [];
      case 'dashboard_read':
        return { cursor: 1, sessions, profiles: [], events: [] };
      case 'chat_read':
        return {
          chats: [{ lead, members, queued: {}, title: 'Review' }],
          selected: (args as { lead: string }).lead === lead ? selected : null,
        };
      default:
        throw Error(cmd);
    }
  });
  render(App);
  await screen.findByText(prompt);
  expect(screen.getByRole('heading', { name: '🟢 Worker 1' })).toBeDefined();
  expect(screen.getByText('Question:', { selector: 'strong' })).toBeDefined();
  expect(screen.getByText('Answer:', { selector: 'strong' })).toBeDefined();
  expect(screen.getByText('src/main.rs', { selector: 'code' })).toBeDefined();
  expect(screen.getByText('ready', { selector: 'em' })).toBeDefined();
  expect(screen.getByText('Answer:').closest('p')?.textContent).toBe(
    'Question: Which file?\nAnswer: src/main.rs is ready.',
  );
  await checkStructure();
  await user.click(screen.getByRole('button', { name: 'Quote for lead' }));
  const draft = screen.getByRole<HTMLTextAreaElement>('textbox', { name: 'Message' });
  expect(draft.value).toContain(
    body
      .split('\n')
      .map((line) => '> ' + line)
      .join('\n'),
  );
});

test('separates paragraphs and lists, and preserves whitespace and punctuation around spans', () => {
  const body = [
    'Check `file_name`, then **review `main`**.',
    'Next line.',
    '',
    'Another paragraph.',
    '- __First__ entry',
    '- _Second_ entry',
    '3. Third',
    '4. Fourth',
  ].join('\r\n');
  const { container } = render(Reply, { body });
  const paragraphs = container.querySelectorAll('p');
  expect([...paragraphs].map((p) => p.textContent)).toEqual([
    'Check file_name, then review main.\nNext line.',
    'Another paragraph.',
  ]);
  expect(container.querySelector('strong code')?.textContent).toBe('main');
  expect(screen.getAllByRole('list')).toHaveLength(2);
  expect(screen.getAllByRole('listitem').map((item) => item.textContent)).toEqual([
    'First entry',
    'Second entry',
    'Third',
    'Fourth',
  ]);
  expect(container.querySelector('ol')?.start).toBe(3);
});

test('never loads images, activates links or interprets markup, even in code or emphasis', () => {
  const content =
    '<img src="https://example.invalid/pixel"> [read](file:///tmp/example) ![a](https://example.invalid)';
  const script = '<script>example()</script>';
  const { container } = render(Reply, {
    body: [content, '', '**' + script + '**', '', '```html', content, '```'].join('\n'),
  });
  expect(container.querySelector('img, a, script, [src], [href]')).toBeNull();
  expect(container.querySelector('p')?.textContent).toBe(content);
  expect(container.querySelector('strong')?.textContent).toBe(script);
  expect(container.querySelector('pre code')?.textContent).toBe(content);
});

test('updates a partial reply without reinterpreting fenced code or dropping unmatched markers', async () => {
  const { container, rerender } = render(Reply, { body: 'foo_bar_baz **in progress' });
  expect(container.querySelector('p')?.textContent).toBe('foo_bar_baz **in progress');
  const snippet = '  ### Header\n\n**literal**\n```';
  const preview = 'foo_bar_baz **complete**\n````md\n' + snippet;
  await rerender({ body: preview });
  expect(container.querySelector('strong')?.textContent).toBe('complete');
  expect(container.querySelector('pre code')?.textContent).toBe(snippet);
  await rerender({ body: preview + '\n````\n# Result' });
  expect(container.querySelector('pre code')?.textContent).toBe(snippet);
  expect(screen.getByRole('heading', { name: 'Result' })).toBeDefined();
});

test('keeps single-line snippets and unfinished fence markers visible', async () => {
  const { container, rerender } = render(Reply, { body: '```run this```\nNext line' });
  expect(container.querySelector('code')?.textContent).toBe('run this');
  expect(container.querySelector('p')?.textContent).toBe('run this\nNext line');
  await rerender({ body: '```rust' });
  expect(container.textContent?.trim()).toBe('```rust');
});

test('excessive size and marker counts fall back to one complete, literal paragraph', async () => {
  const long = '# ' + 'x'.repeat(32 * 1024);
  const dense = '- **item**\n'.repeat(1100);
  const { container, rerender } = render(Reply, { body: long });
  expect(container.querySelector('p')?.textContent).toBe(long);
  await rerender({ body: dense });
  expect(container.querySelector('p')?.textContent).toBe(dense);
  expect(container.querySelector('li, strong')).toBeNull();
});

test('the delegation comparison renders a real, aligned table inside the chat width', async () => {
  const body = [
    '### Delegation performance',
    '| Metric | Previous run | Current run |',
    '|---|---:|---:|',
    '| Answers received | 8/8 | 8/8 |',
    '| Subagents reported | 4/8, unverified | **8/8, host-confirmed** |',
    '| Direct worker answers | 4 | 0 reported |',
    '| Agreement across questions | 100% | 100% |',
    '',
    '**Delegation shortfall:** None.',
  ].join('\n');
  const { container } = render(Reply, { body });
  const table = screen.getByRole('table');
  expect(table.querySelectorAll('tbody tr')).toHaveLength(4);
  expect(screen.getAllByRole('columnheader').map((c) => c.textContent)).toEqual([
    'Metric',
    'Previous run',
    'Current run',
  ]);
  expect(table.querySelector('td:last-child')?.classList.contains('right')).toBe(true);
  expect(table.querySelector('strong')?.textContent).toBe('8/8, host-confirmed');
  expect(container.querySelector('p')?.textContent).toBe('Delegation shortfall: None.');
  expect(table.textContent).not.toContain('|');
  await checkStructure();
});

test('nested agent output keeps tasks, quotes, rules, escaped pipes and source titles', async () => {
  const body = [
    '> **Review**',
    '> - [x] ~~Draft~~',
    '> - [ ] Verify',
    '>   - Check `report.md`',
    '',
    'Source | Result',
    ':--- | :---:',
    'A \\| B | *ready*',
    '',
    '---',
    '',
    '[NASA](https://science.nasa.gov/moon/moon-illusion/) and [Weather][nws].',
    '',
    '[nws]: https://www.weather.gov/safety/lightning-science-thunder',
  ].join('\n');
  const { container } = render(Reply, { body });
  expect(container.querySelector('blockquote del')?.textContent).toBe('Draft');
  expect(container.querySelectorAll('input[type=checkbox]:disabled')).toHaveLength(2);
  expect(container.querySelector('li li code')?.textContent).toBe('report.md');
  expect(container.querySelector('tbody td')?.textContent).toBe('A | B');
  expect(container.querySelector('hr')).not.toBeNull();
  expect(container.querySelector('iframe,a,img,[src],[href],script')).toBeNull();
  const user = userEvent.setup();
  await user.click(screen.getByRole('button', { name: /NASA/ }));
  expect(screen.getByText('https://science.nasa.gov/moon/moon-illusion/')).toBeTruthy();
  expect(screen.getByRole('button', { name: /Weather/ })).toBeTruthy();
});

test('partial tables become structured only when complete enough and literal code stays code', async () => {
  const { container, rerender } = render(Reply, { body: 'A | B\n|--' });
  expect(container.querySelector('table')).toBeNull();
  await rerender({ body: 'A | B\n|--|--|\n1 | 2\n\n```text\nA | B\n--|--\n```' });
  expect(container.querySelectorAll('table')).toHaveLength(1);
  expect(container.querySelector('pre code')?.textContent).toBe('A | B\n--|--');
});

test('preserves soft-wrapped sources, file references, and line breaks in agent tables', async () => {
  const user = userEvent.setup();
  const { container } = render(Reply, {
    body: [
      'Source [NASA]',
      '(https://science.nasa.gov/moon/moon-illusion/) with a [change](src/map.ts#L15).',
      '',
      'Step | What changed',
      '---|---',
      '1 | Alpha<br/>Beta &rarr; Gamma',
      '',
      '\u0060[NASA]\u0060 and \u0060<br/>\u0060',
    ].join('\n'),
  });
  expect(screen.getByRole('button', { name: 'NASA' })).toBeTruthy();
  await user.click(screen.getByRole('button', { name: 'change' }));
  expect(screen.getByText('src/map.ts#L15')).toBeTruthy();
  expect(container.querySelector('td br')).toBeTruthy();
  expect(container.querySelector('td:last-child')?.textContent).toBe('AlphaBeta → Gamma');
  expect(screen.getByText('<br/>', { selector: 'code' })).toBeTruthy();
  expect(container.querySelector('a,img,iframe,[href],[src]')).toBeNull();
});
