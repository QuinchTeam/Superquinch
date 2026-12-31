<script lang="ts">
  import HarnessMark from './HarnessMark.svelte';
  import Icon from './Icon.svelte';
  import { messageIssue } from './presentation';

  let {
    profile,
    brief,
    submitted,
    disabled = false,
    open,
    report,
  }: {
    profile: string;
    brief: string;
    submitted?: boolean;
    disabled?: boolean;
    open: () => Promise<void>;
    report: (text: string) => Promise<void>;
  } = $props();

  const progress = {
    open: 'Requesting a terminal…',
    copy: 'Copying the brief…',
    report: 'Submitting the report…',
  };
  type Action = keyof typeof progress;
  const id = $props.id();
  let source: HTMLTextAreaElement;

  // A replacement brief or account must not inherit another worker's draft
  // or a late completion from its terminal or clipboard request.
  function localState(profile: string, brief: string) {
    const state = $state({
      profile,
      brief,
      draft: '',
      sent: false,
      pending: '',
      note: '',
      problem: '',
    });
    return state;
  }
  // Polling replaces the surrounding record. Compare its primitive values
  // before creating fresh local state so an unchanged brief keeps its draft.
  const account = $derived(profile);
  const assignment = $derived(brief);
  const card = $derived(localState(account, assignment));
  // A refreshed receipt can reopen this card after withdrawal or restart.
  const done = $derived(submitted ?? card.sent);
  const locked = $derived(disabled || done || !!card.pending);
  const issue = $derived(messageIssue(card.draft));
  const canSend = $derived(!locked && !!card.draft.trim() && !issue);

  async function act(action: Action) {
    if (locked || (action === 'report' && !canSend) || (action === 'copy' && !brief)) return;
    const current = card;
    current.pending = action;
    current.note = progress[action];
    current.problem = '';
    try {
      if (action === 'copy') {
        await navigator.clipboard.writeText(current.brief);
        current.note = 'Brief copied. Paste it into Claude Code.';
      } else if (action === 'open') {
        await open();
        current.note = 'Terminal launch requested. Paste the brief into Claude Code.';
      } else {
        await report(current.draft);
        current.sent = true;
        current.draft = '';
      }
    } catch {
      if (action === 'copy' && current === card && source?.isConnected) {
        source.focus();
        source.select();
        current.problem = 'Clipboard unavailable. Copy the selected brief manually.';
      } else if (action === 'open') {
        current.problem = 'Could not open Claude Code. Check this account in Harnesses.';
      } else if (action === 'report') {
        current.problem = 'Delivery was not confirmed. Check the chat before trying again.';
      }
    } finally {
      current.pending = '';
    }
  }
</script>

<section class="handoff" aria-label={`Claude Code worker · ${card.profile}`}>
  <div class="row">
    <div class="identity">
      <HarnessMark provider="claude" />
      <div>
        <strong>{card.profile}</strong>
        <p>Claude Code · Manual handoff</p>
      </div>
    </div>
    {#if done}
      <p role="status" class="sent"><Icon name="check" />Report submitted to lead</p>
    {:else}
      <button type="button" disabled={locked} onclick={() => act('open')}>
        Open Claude Code<Icon name="external" size={14} />
      </button>
    {/if}
  </div>
  <div>
    <div class="row">
      <label for={id}>Worker brief</label>
      {#if !done}
        <button class="link" type="button" disabled={locked || !brief} onclick={() => act('copy')}>
          Copy brief
        </button>
      {/if}
    </div>
    <textarea
      {id}
      bind:this={source}
      class="plain"
      readonly
      spellcheck="false"
      value={card.brief}
      rows={2}></textarea>
  </div>
  {#if !done}
    <textarea
      aria-label="Report for lead"
      aria-invalid={!!issue}
      aria-describedby={id + '-help'}
      rows={2}
      placeholder="Paste or write a report for the lead…"
      autocomplete="off"
      spellcheck="false"
      disabled={disabled || card.pending === 'report'}
      bind:value={card.draft}></textarea>
    <div class="row">
      <p id={id + '-help'} class={{ problem: !!issue }} role={issue ? 'alert' : undefined}>
        {issue || 'Only the report you submit goes to the lead.'}
      </p>
      <button class="primary" type="button" disabled={!canSend} onclick={() => act('report')}>
        Send report to lead<Icon name="send" size={14} />
      </button>
    </div>
    {#if card.problem}
      <p class="problem" role="alert">{card.problem}</p>
    {:else if card.note}
      <p role="status">{card.note}</p>
    {/if}
  {/if}
</section>

<style>
  .handoff {
    display: grid;
    grid-template-columns: minmax(0, 1fr);
    gap: 10px;
    margin-top: 14px;
    padding: 14px 16px;
    border: 1px solid var(--line);
    border-radius: 12px;
    background: var(--tint);
    overflow-wrap: anywhere;
  }
  .row,
  .identity,
  .sent {
    display: flex;
    align-items: center;
    gap: 8px;
  }
  .row {
    justify-content: space-between;
    flex-wrap: wrap;
  }
  .identity {
    min-width: 0;
    line-height: 1.4;
  }
  label,
  p,
  .link {
    font-size: 0.86rem;
  }
  label {
    font-weight: 600;
  }
  p {
    color: var(--muted);
  }
  textarea {
    min-width: 0;
    background: var(--surface);
    font-size: 0.95rem;
    line-height: 1.5;
  }
  textarea[readonly] {
    margin-top: 3px;
    background: var(--paper);
    border-color: var(--line);
    user-select: text;
    field-sizing: content;
    max-height: 10rem;
  }
  .problem {
    color: var(--danger);
  }
  .sent {
    color: var(--accent);
  }
</style>
