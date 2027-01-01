<script lang="ts">
  import Icon from './Icon.svelte';
  let { text, label }: { text: string; label: string } = $props();
  let note = $state('');
  let timer: ReturnType<typeof setTimeout> | undefined;
  $effect(() => {
    const content = text;
    if (content) note = '';
    return () => clearTimeout(timer);
  });
  async function copy() {
    const content = text;
    let result: string;
    try {
      await navigator.clipboard.writeText(content);
      result = 'Copied';
    } catch {
      result = 'Select text to copy';
    }
    if (text !== content) return;
    clearTimeout(timer);
    note = result;
    timer = setTimeout(() => (note = ''), 2200);
  }
</script>

<button class="copy" type="button" aria-label={label} title={label} onclick={copy}>
  <Icon name={note === 'Copied' ? 'check' : 'copy'} size={13} />
  <span aria-live="polite">{note || 'Copy'}</span>
</button>

<style>
  .copy {
    min-height: 25px;
    padding: 2px 6px;
    gap: 5px;
    background: transparent;
    border-color: transparent;
    color: var(--muted);
    font-size: 0.78rem;
  }
  .copy:hover:not(:disabled) {
    color: var(--ink);
    background: var(--hover);
  }
</style>
