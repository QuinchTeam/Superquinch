<script lang="ts">
  import type { Snippet } from 'svelte';
  import type { Reference } from './reply';
  import CopyText from './CopyText.svelte';
  import Icon from './Icon.svelte';
  let { url, children }: { url: Reference; children: Snippet } = $props();
  let expanded = $state<string>();
  const open = $derived(expanded === url.href);
</script>

<button
  type="button"
  class="source"
  aria-expanded={open}
  title={(url.file ? 'Show path · ' : 'Show address · ') + url.caption}
  onclick={() => (expanded = open ? undefined : url.href)}
>
  {@render children()}<Icon name="link" size={12} />
</button>{#if open}<span class="address">
    <bdi dir="ltr">{url.href}</bdi>
    <CopyText text={url.href} label={url.file ? 'Copy path' : 'Copy source URL'} />
  </span>{/if}

<style>
  .source,
  .source:hover:not(:disabled) {
    display: inline;
    padding: 0;
    min-height: 0;
    background: none;
    border: none;
    border-radius: 2px;
    font: inherit;
    font-weight: 540;
    color: var(--accent);
    text-align: inherit;
    overflow-wrap: anywhere;
    text-decoration: underline;
    text-underline-offset: 3px;
    text-decoration-color: color-mix(in srgb, var(--accent) 50%, transparent);
    user-select: text;
  }
  .source:hover:not(:disabled) {
    text-decoration-color: currentColor;
  }
  .source :global(svg) {
    vertical-align: -1px;
    margin-left: 3px;
  }
  .address {
    display: block;
    border: 1px solid var(--border);
    border-radius: 7px;
    margin: 0.35rem 0;
    padding: 5px 9px;
    background: var(--tint);
    font-size: 0.9rem;
    color: var(--muted);
    overflow-wrap: anywhere;
  }
</style>
