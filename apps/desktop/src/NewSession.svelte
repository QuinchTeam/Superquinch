<script lang="ts">
  import type { Studio } from './studio.svelte';
  import HarnessMark, { providerName } from './HarnessMark.svelte';
  import Icon from './Icon.svelte';
  import { messageIssue } from './presentation';
  import { brief } from './planning';
  import { setup, type ProjectChoice } from './native';
  import { failure } from './dashboard.svelte';
  import ClaudeSession from './ClaudeSession.svelte';

  let { studio }: { studio: Studio } = $props();
  const profiles = $derived(studio.profiles);
  const direct = $derived(!!studio.direct.length && (!profiles.length || !!studio.directName));
  let folder = $state.raw<ProjectChoice | null>(null);
  async function choose() {
    if (studio.locked) return;
    studio.connecting = true;
    studio.problem = '';
    try {
      folder = (await setup.chooseFolder()) ?? folder;
    } catch (error) {
      studio.problem = failure(error, 'Could not choose this folder.');
    } finally {
      studio.connecting = false;
    }
  }
  const lead = $derived(studio.preferred || profiles[0]?.name || '');
  const team = $derived(
    [lead, ...studio.workers].map((name) => profiles.find((p) => p.name === name)),
  );
  let plan = $state(false);
  const planning = $derived(plan && team.length > 1 && !!studio.objective.trim());
  const text = $derived(
    planning ? brief(team.length - 1) + '\n\n' + studio.objective : studio.objective,
  );
  const title = $derived(studio.title.trim());
  const issue = $derived(messageIssue(title) || messageIssue(text));
  const enabled = $derived(
    studio.ready && !studio.locked && !direct && team.every(Boolean) && !issue,
  );
  function add(event: Event & { currentTarget: HTMLSelectElement }) {
    const profile = event.currentTarget.value;
    if (profile && studio.workers.length < 7) studio.workers.push(profile);
    event.currentTarget.value = '';
  }
  async function start() {
    if (!enabled) return;
    const sent = await studio.post(
      {
        kind: 'post',
        lead: null,
        ...(title ? { title } : {}),
        targets: [lead, ...studio.workers].map((profile, i) => ({
          kind: planning && i > 0 ? 'join' : 'spawn',
          profile,
        })),
        text: text.trim() ? text : null,
      },
      folder?.id,
    );
    if (sent) {
      studio.title = '';
      studio.objective = '';
      studio.workers = [];
    }
  }
</script>

<section class="launch-stage">
  <div class="new-session">
    <div class="intro">
      <img src="/mark.svg" alt="" width="55" height="55" />
      <h1>{direct ? 'Open Claude Code' : 'What should we work on?'}</h1>
      <p>
        {direct
          ? 'Choose your personal or work account. Claude Code opens in its own window.'
          : 'Choose a lead. Add workers for a second perspective or a separate task.'}
      </p>
    </div>
    {#if studio.direct.length && profiles.length}
      <div class="start-mode session-mode">
        <div role="group" aria-label="Session type">
          <button
            type="button"
            aria-pressed={!direct}
            disabled={studio.locked}
            onclick={() => (studio.directName = '')}
          >
            Team chat
          </button>
          <button
            type="button"
            aria-pressed={direct}
            disabled={studio.locked}
            onclick={() => (studio.directName = studio.direct[0]?.name ?? '')}
          >
            Claude Code
          </button>
        </div>
      </div>
    {/if}
    <div class="new-form">
      <div class="folder-choice">
        <Icon name="folder" />
        <span dir="auto" title={folder?.path}>{folder?.path ?? 'No project'}</span>
        <button type="button" disabled={studio.locked} class="link" onclick={choose}>
          {folder ? 'Change folder' : 'Choose folder'}
        </button>
        {#if folder}
          <button
            type="button"
            class="icon-button"
            aria-label="Remove folder"
            disabled={studio.locked}
            onclick={() => (folder = null)}
          >
            <Icon name="close" size={15} />
          </button>
        {/if}
      </div>
      {#if direct}
        <ClaudeSession {studio} selection={folder?.id} />
      {:else}
        <form
          onsubmit={(e) => {
            e.preventDefault();
            void start();
          }}
        >
          <div class="team-picker">
            <div class="lead-choice">
              {#if team[0]}<HarnessMark provider={team[0].provider} />{/if}
              <label class="inline-picker">
                <span>Lead</span>
                <select
                  aria-label="Lead harness"
                  value={lead}
                  disabled={!studio.ready}
                  onchange={(e) => (studio.preferred = e.currentTarget.value)}
                >
                  {#each profiles as p (p.name)}
                    <option value={p.name}>{p.name} · {providerName(p.provider)}</option>
                  {/each}
                </select>
              </label>
            </div>
            <label class="picker-button">
              <Icon name="plus" />Add worker
              <select
                aria-label="Add worker"
                disabled={!studio.ready || studio.workers.length >= 7}
                onchange={add}
              >
                <option value="" disabled selected>Select a harness</option>
                {#each profiles as p (p.name)}
                  <option value={p.name}>{p.name} · {providerName(p.provider)}</option>
                {/each}
              </select>
            </label>
          </div>
          {#if studio.workers.length}
            <ul class="worker-chips" aria-label="Selected workers">
              {#each studio.workers as name, i (i)}
                <li>
                  <HarnessMark provider={team[i + 1]?.provider ?? ''} />
                  <span>{name} <small>Worker {i + 1}</small></span>
                  <button
                    type="button"
                    class="icon-button"
                    aria-label={`Remove worker ${i + 1}`}
                    disabled={studio.posting}
                    onclick={() => studio.workers.splice(i, 1)}
                  >
                    <Icon name="close" size={14} />
                  </button>
                </li>
              {/each}
            </ul>
            <div class="start-mode">
              <span>First turn</span>
              <div role="group" aria-label="First turn">
                <button
                  type="button"
                  aria-pressed={!plan}
                  disabled={studio.posting}
                  onclick={() => (plan = false)}
                >
                  Everyone
                </button>
                <button
                  type="button"
                  aria-pressed={plan}
                  disabled={studio.posting}
                  onclick={() => (plan = true)}
                >
                  <Icon name="lead" size={14} />Lead plans first
                </button>
              </div>
            </div>
            {#if plan}
              <details class="planning-note">
                <summary>Review the planning instructions sent with your objective</summary>
                <p>{brief(team.length - 1)}</p>
              </details>
            {/if}
          {/if}
          <input
            class="session-name"
            aria-label="Session name"
            placeholder="Session name (optional)"
            maxlength="64"
            autocomplete="off"
            bind:value={studio.title}
            disabled={studio.posting}
          />
          <div class="compose-panel">
            <textarea
              bind:value={studio.objective}
              rows="4"
              aria-label="Objective"
              disabled={studio.posting}
              placeholder="Describe your objective, or start with an empty chat…"
              onkeydown={(e) => {
                if (e.key === 'Enter' && !e.shiftKey && !e.isComposing) {
                  e.preventDefault();
                  void start();
                }
              }}></textarea>
            <div class="compose-bar">
              <span>
                <Icon name="people" />{team.length === 1 || planning
                  ? 'Lead only'
                  : `All ${team.length} sessions`}
              </span>
              <button type="submit" class="primary" disabled={!enabled}>
                {studio.posting ? 'Starting…' : 'Start session'}<Icon name="arrow" size={17} />
              </button>
            </div>
          </div>
          {#if issue}<p class="invalid" role="alert">{issue}</p>{/if}
          <p class="sent-note">
            <Icon name="lock" size={14} />
            {#if !studio.objective.trim()}
              An empty chat starts no provider turns.
            {:else if planning}
              Only the lead runs. Review each assignment before sending it. Provider charges may
              apply.
            {:else if team.length > 1}
              Each selection receives this objective separately. Provider charges may apply.
            {:else}
              Your chosen harness receives this objective. Provider charges may apply.
            {/if}
          </p>
        </form>
      {/if}
    </div>
    <button
      class="link other-harness"
      onclick={() => studio.navigate('harnesses')}
      disabled={studio.locked}
    >
      <Icon name="plug" />Connect another harness
    </button>
  </div>
</section>
