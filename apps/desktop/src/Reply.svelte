<script lang="ts">
  import type { Token, Tokens } from 'marked';
  import { builtins, prose, reference, replyBlocks } from './reply';
  import CopyText from './CopyText.svelte';
  import SourceLink from './SourceLink.svelte';

  let { body }: { body: string } = $props();
  const blocks = $derived(replyBlocks(body));
  function scrollable(element: HTMLElement) {
    if (typeof ResizeObserver === 'undefined') return;
    const observer = new ResizeObserver(() => {
      // Only add a keyboard stop when this region actually scrolls.
      if (element.scrollWidth > element.clientWidth) element.tabIndex = 0;
      else element.removeAttribute('tabindex');
    });
    observer.observe(element);
    if (element.firstElementChild) observer.observe(element.firstElementChild);
    return () => observer.disconnect();
  }
</script>

{#snippet items(rows: Tokens.ListItem[])}
  {#each rows as item, index (index)}
    <li class={{ task: item.task }}>{@render content(item.tokens)}</li>
  {/each}
{/snippet}

{#snippet content(nodes: Token[])}
  {#each builtins(nodes) as node, index (index)}
    {#if node.type === 'paragraph'}
      <p>{@render content(node.tokens)}</p>
    {:else if node.type === 'heading'}
      <!-- Reply headings are sections beneath the chat title. -->
      <h2 class={{ major: node.depth <= 2, minor: node.depth >= 4 }}>
        {@render content(node.tokens)}
      </h2>
    {:else if node.type === 'table'}
      <div class="table-scroll" role="region" aria-label="Reply table" {@attach scrollable}>
        <table>
          <thead>
            <tr>
              {#each node.header as cell, i (i)}<th scope="col" class={cell.align}>
                  {@render content(cell.tokens)}
                </th>{/each}
            </tr>
          </thead>
          <tbody>
            {#each node.rows as row, j (j)}
              <tr>
                {#each row as cell, i (i)}<td class={cell.align}>
                    {@render content(cell.tokens)}
                  </td>{/each}
              </tr>
            {/each}
          </tbody>
        </table>
      </div>
    {:else if node.type === 'list'}
      {#if node.ordered}
        <ol start={Number(node.start)}>{@render items(node.items)}</ol>
      {:else}
        <ul>{@render items(node.items)}</ul>
      {/if}
    {:else if node.type === 'checkbox'}
      <input
        type="checkbox"
        checked={node.checked}
        disabled
        aria-label={node.checked ? 'Done' : 'To do'}
      />
    {:else if node.type === 'blockquote'}
      <blockquote>{@render content(node.tokens)}</blockquote>
    {:else if node.type === 'hr'}
      <hr />
    {:else if node.type === 'br' || (node.type === 'html' && /^<br\s*\/?>$/i.test(node.raw.trim()))}
      <br />
    {:else if node.type === 'code'}
      {#if !node.text && !node.raw.includes('\n')}
        <p>{node.raw}</p>
      {:else}
        <div class="code-block">
          <div class="code-bar">
            <span>{node.lang?.split(/\s/, 1)[0] || 'Code'}</span><CopyText
              text={node.text}
              label="Copy code"
            />
          </div>
          <pre {@attach scrollable}><code>{node.text}</code></pre>
        </div>
      {/if}
    {:else if node.type === 'codespan'}
      <code>{node.text}</code>
    {:else if node.type === 'strong'}
      <strong>{@render content(node.tokens)}</strong>
    {:else if node.type === 'em'}
      <em>{@render content(node.tokens)}</em>
    {:else if node.type === 'del'}
      <del>{@render content(node.tokens)}</del>
    {:else if node.type === 'link'}
      {const url = $derived(reference(node.autolink ? node.href : prose(node.href)))}
      {#if url}
        <SourceLink {url}>
          {#if node.text}{@render content(node.tokens)}{:else}{url.caption}{/if}
        </SourceLink>
      {:else}
        {node.raw}
      {/if}
    {:else if node.type === 'text' && node.tokens}
      {@render content(node.tokens)}
    {:else if node.type === 'text' || node.type === 'escape'}
      {prose(node.text)}
    {:else if node.type === 'html' || node.type === 'image'}
      {node.raw}
    {/if}
  {/each}
{/snippet}

{#if blocks}
  <div class="reply">{@render content(blocks)}</div>
{:else}
  <p class="plain">{body}</p>
{/if}

<style>
  .reply,
  blockquote {
    display: grid;
    grid-template-columns: minmax(0, 1fr);
    gap: 0.68em;
    min-width: 0;
    tab-size: 2;
    user-select: text;
  }
  h2,
  p,
  li,
  td,
  th {
    white-space: pre-wrap;
    unicode-bidi: plaintext;
  }
  h2 {
    font-size: 1.08em;
    line-height: 1.4;
  }
  h2.major {
    font-size: 1.16em;
  }
  h2.minor {
    font-size: 1em;
  }
  h2:not(:first-child) {
    margin-top: 0.43em;
  }
  ul {
    padding-inline-start: 1.35em;
    list-style: disc;
  }
  ol {
    padding-inline-start: 1.8em;
    list-style: decimal;
  }
  li + li,
  li > :is(ul, ol, p, blockquote, .code-block, .table-scroll):not(:first-child) {
    margin-top: 0.32em;
  }
  li::marker {
    color: var(--muted);
  }
  li ul {
    list-style: circle;
  }
  li.task {
    list-style: none;
  }
  li.task input {
    vertical-align: -0.12em;
    width: 1em;
    height: 1em;
    margin: 0 0.4em 0 -1.35em;
    accent-color: var(--accent);
  }
  blockquote {
    margin: 0;
    border-left: 2px solid var(--accent);
    padding: 0.15em 0 0.15em 0.9em;
    color: var(--muted);
  }
  hr {
    margin: 0.4em 0;
    border: 0;
    border-top: 1px solid var(--border);
  }
  code {
    font-size: 0.91em;
    background: var(--hover);
    padding: 0.12em 0.32em;
    border-radius: 4px;
    -webkit-box-decoration-break: clone;
    box-decoration-break: clone;
  }
  .code-block,
  .table-scroll {
    min-width: 0;
    max-width: 100%;
    border: 1px solid var(--border);
    border-radius: 9px;
    overflow: hidden;
  }
  .code-block {
    background: var(--rail);
  }
  .code-bar {
    display: flex;
    align-items: center;
    justify-content: space-between;
    gap: 6px;
    padding: 4px 7px 4px 12px;
    background: var(--tint);
    border-bottom: 1px solid var(--line);
    font-size: 0.83rem;
    color: var(--muted);
  }
  pre {
    padding: 0.7rem 0.9rem;
    overflow: auto;
    white-space: pre;
    direction: ltr;
    overscroll-behavior-x: contain;
  }
  pre code {
    padding: 0;
    background: none;
    font-size: inherit;
  }
  .table-scroll {
    overflow: auto;
    overscroll-behavior-x: contain;
  }
  table {
    border-collapse: collapse;
    width: 100%;
    font-size: 0.925em;
    line-height: 1.45;
    font-variant-numeric: tabular-nums;
  }
  td,
  th {
    min-width: 6.2em;
    padding: 0.56em 0.8em;
    text-align: start;
    vertical-align: top;
    white-space: normal;
    overflow-wrap: break-word;
    word-break: normal;
  }
  th {
    background: var(--hover);
    font-weight: 620;
  }
  td {
    border-top: 1px solid var(--line);
  }
  tr:nth-child(even) {
    background: var(--tint);
  }
  .center {
    text-align: center;
  }
  .right {
    text-align: right;
  }
  .left {
    text-align: left;
  }
</style>
