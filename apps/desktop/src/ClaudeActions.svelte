<script lang="ts">
  import { setup, type ClaudeIntent } from './native';
  import type { Studio } from './studio.svelte';
  import { failure } from './dashboard.svelte';
  import Icon from './Icon.svelte';
  import TurnControls from './TurnControls.svelte';
  import { claudeSettings, type Preference } from './preferences';

  let {
    studio,
    name,
    access = false,
    selection = null,
    lead = null,
  }: {
    studio: Studio;
    name: string;
    access?: boolean;
    selection?: string | null;
    lead?: string | null;
  } = $props();

  let settings = $state<Preference>({});
  let pending = $state(false);
  let problem = $state('');
  let result = $state('');
  const disabled = $derived(pending || !name || studio.locked || !studio.ready);

  async function open(operation: ClaudeIntent) {
    if (disabled) return;
    pending = true;
    studio.connecting = true;
    result = '';
    problem = '';
    try {
      const status = await setup.claude(
        name,
        operation,
        selection,
        lead,
        access ? undefined : claudeSettings(settings),
      );
      if (operation === 'check') {
        if (status === true) result = 'Signed in';
        else
          problem =
            'Subscription sign-in was not confirmed. Finish signing in through Claude Code.';
      } else {
        result =
          operation === 'sign_in'
            ? 'Finish sign-in in Claude Code, then choose Check sign-in.'
            : 'Terminal launch requested. Continue in Claude Code.';
      }
    } catch (error) {
      problem = failure(error, 'Could not open Claude Code. Check your saved account.');
    } finally {
      studio.connecting = false;
      pending = false;
    }
  }
</script>

<div class="direct-actions">
  {#if !access}<TurnControls profile={name} provider="claude" {disabled} bind:settings />{/if}
  <div class="form-actions">
    {#if access}
      <button type="button" class="primary" {disabled} onclick={() => open('sign_in')}>
        Sign in with Claude Code<Icon name="external" />
      </button>
      <button type="button" {disabled} onclick={() => open('check')}>Check sign-in</button>
    {:else}
      {#if !lead}<button type="button" {disabled} onclick={() => open('resume')}>
          Resume session
        </button>{/if}
      <button type="button" class="primary" {disabled} onclick={() => open('new')}>
        Open Claude Code<Icon name="external" />
      </button>
    {/if}
  </div>
  {#if pending}<p role="status" class="hint">Waiting for Claude Code…</p>
  {:else if problem}<p role="alert" class="setup-error">{problem}</p>
  {:else if result}<p role="status" class="hint">{result}</p>{/if}
</div>
