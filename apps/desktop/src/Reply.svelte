<script lang="ts">
  import { replyBlocks, type Inline } from './reply';

  let { body }: { body: string } = $props();
  const blocks = $derived(replyBlocks(body));
</script>

{#snippet inline(parts: Inline[])}
  {#each parts as part, index (index)}
    {#if typeof part === 'string'}
      {part}
    {:else if part.kind === 'code'}
      <code>{part.text}</code>
    {:else if part.kind === 'strong'}
      <strong>{@render inline(part.parts)}</strong>
    {:else}
      <em>{@render inline(part.parts)}</em>
    {/if}
  {/each}
{/snippet}

{#snippet items(rows: Inline[][])}
  {#each rows as parts, index (index)}
    <li>{@render inline(parts)}</li>
  {/each}
{/snippet}

{#if blocks}
  <div class="reply">
    {#each blocks as block, index (index)}
      {#if block.kind === 'code'}
        <pre><code>{block.text}</code></pre>
      {:else if block.kind === 'list'}
        {#if block.start === null}
          <ul>{@render items(block.items)}</ul>
        {:else}
          <ol start={block.start}>{@render items(block.items)}</ol>
        {/if}
      {:else if block.kind === 'heading'}
        <!-- Reply headings are sections beneath the chat title. -->
        <h2>{@render inline(block.parts)}</h2>
      {:else}
        <p>{@render inline(block.parts)}</p>
      {/if}
    {/each}
  </div>
{:else}
  <p class="plain">{body}</p>
{/if}

<style>
  .reply {
    display: grid;
    grid-template-columns: minmax(0, 1fr);
    gap: 0.65em;
    tab-size: 2;
    user-select: text;
  }
  h2,
  p,
  li,
  pre {
    white-space: pre-wrap;
    unicode-bidi: plaintext;
  }
  h2 {
    font-size: 1.1em;
    line-height: 1.4;
  }
  h2:not(:first-child) {
    margin-top: 0.5em;
  }
  ul {
    padding-inline-start: 1.4em;
    list-style: disc;
  }
  ol {
    padding-inline-start: 2em;
    list-style: decimal;
  }
  li + li {
    margin-top: 0.22em;
  }
  li::marker {
    color: var(--muted);
  }
  code {
    font-size: 0.9em;
    background: var(--hover);
    padding: 0.1em 0.32em;
    border-radius: 4px;
    -webkit-box-decoration-break: clone;
    box-decoration-break: clone;
  }
  pre {
    padding: 0.75rem 1rem;
    background: var(--tint);
    border: 1px solid var(--line);
    border-radius: 9px;
  }
  pre code {
    padding: 0;
    background: none;
    font-size: inherit;
  }
</style>
