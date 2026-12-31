<script lang="ts">
  import type { Studio } from './studio.svelte';
  import HarnessMark, { providerName } from './HarnessMark.svelte';
  import Icon from './Icon.svelte';
  import { messageIssue } from './presentation';
  import { brief } from './planning';
  import { setup, type ProjectChoice } from './native';
  import { failure } from './dashboard.svelte';
  import ClaudeActions from './ClaudeActions.svelte';
  import TurnControls from './TurnControls.svelte';
  import WorkerAccess from './WorkerAccess.svelte';
  import {
    defaults,
    grant,
    initialTeam,
    memberLimit,
    settingsIssue,
    snapshot,
    step,
  } from './coordination';

  let { studio }: { studio: Studio } = $props();
  const profiles = $derived(studio.profiles);
  const accounts = $derived([...profiles, ...studio.direct]);
  const lead = $derived(studio.directName || studio.preferred || accounts[0]?.name || '');
  const account = $derived(accounts.find((p) => p.name === lead));
  const direct = $derived(account?.provider === 'claude');
  const coordinator = $derived(account?.provider === 'codex');
  let config = $derived(studio.assembly?.name === lead ? studio.assembly.config : undefined);
  const team = $derived(
    [lead, ...studio.workers].map((name) => profiles.find((p) => p.name === name)),
  );
  const approved = $derived(config?.recruits.map((item) => item.profile) ?? []);
  const manual = $derived(config?.recruits.some((item) => item.handoff));
  let plan = $state(false);
  const planning = $derived(plan && team.length > 1 && !!studio.objective.trim());
  const automatic = $derived(coordinator && !planning);
  const text = $derived(
    planning ? brief(team.length - 1) + '\n\n' + studio.objective : studio.objective,
  );
  const title = $derived(studio.title.trim());
  const issue = $derived(messageIssue(title) || messageIssue(text) || settingsIssue(config));
  const enabled = $derived(
    studio.ready &&
      !studio.locked &&
      !direct &&
      config &&
      team.every(Boolean) &&
      !issue &&
      (!automatic || approved.length),
  );
  $effect(() => {
    if (direct || !account || studio.assembly?.name === lead) return;
    studio.assembly = { name: lead, config: initialTeam(account) };
    studio.workers = [];
  });
  function selectLead(name: string) {
    plan = false;
    if (studio.direct.some((p) => p.name === name)) studio.directName = name;
    else {
      studio.directName = '';
      studio.preferred = name;
    }
  }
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

  function add(event: Event & { currentTarget: HTMLSelectElement }) {
    const profile = event.currentTarget.value;
    event.currentTarget.value = '';
    if (!profile || !config) return;
    const handoff = studio.direct.some((p) => p.name === profile);
    if (coordinator && !approved.includes(profile)) {
      if (memberLimit(config)) {
        studio.problem = 'Select up to eight accounts in Worker access.';
        return;
      }
      grant(config, profile, handoff);
    }
    if (!handoff && studio.workers.length < 7) {
      studio.workers.push(profile);
      config.members.push(defaults(config, profile));
    }
  }

  function remove(i: number) {
    const [name] = studio.workers.splice(i, 1);
    if (!config || !name) return;
    config.members.splice(i + 1, 1);
    if (name !== lead && !studio.workers.includes(name)) {
      config.recruits = config.recruits.filter((p) => p.profile !== name);
    }
  }

  function removeHandoff(profile: string) {
    if (config) config.recruits = config.recruits.filter((r) => r.profile !== profile);
  }

  async function start() {
    if (!enabled || !config) return;
    const selection = snapshot(config, [lead, ...studio.workers]);
    if (planning) {
      selection.coordinate = false;
      selection.recruits = [];
    }
    const sent = await studio.post(
      {
        kind: 'post',
        lead: null,
        ...(title ? { title } : {}),
        targets: [lead, ...studio.workers].map((profile, i) => ({
          kind: (planning || automatic) && text.trim() && i > 0 ? 'join' : 'spawn',
          profile,
        })),
        text: text.trim() ? text : null,
        ...step(selection, coordinator),
      },
      folder?.id,
    );
    if (sent) {
      studio.title = '';
      studio.objective = '';
      studio.workers = [];
      studio.assembly = undefined;
    }
  }
</script>

<section class="launch-stage">
  <div class="new-session">
    <div class="intro">
      <img src="/mark.svg" alt="" width="55" height="55" />
      <h1>What should we work on?</h1>
      <p>
        {direct
          ? 'Continue in Claude Code with your personal or work subscription.'
          : coordinator
            ? 'Describe the goal. Your lead assigns workers and brings their answers back.'
            : 'Choose a harness and add workers for a second perspective.'}
      </p>
    </div>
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

      <div class="team-picker">
        <div class="lead-choice">
          {#if account}<HarnessMark provider={account.provider} />{/if}
          <label class="inline-picker">
            <span>{direct ? 'Account' : 'Lead'}</span>
            <select
              aria-label={profiles.length ? 'Lead harness' : 'Claude Code account'}
              value={lead}
              disabled={studio.locked}
              onchange={(e) => selectLead(e.currentTarget.value)}
            >
              {#each accounts as p (p.name)}
                <option value={p.name}>
                  {p.name} · {providerName(p.provider)}{p.provider === 'claude'
                    ? ' (interactive)'
                    : ''}
                </option>
              {/each}
            </select>
          </label>
        </div>
        {#if !direct && config}
          <label class="picker-button">
            <Icon name="plus" />Add worker
            <select aria-label="Add worker" disabled={!studio.ready} onchange={add}>
              <option value="" disabled selected>Select a harness</option>
              {#each profiles as p (p.name)}
                <option disabled={studio.workers.length >= 7} value={p.name}>
                  {p.name} · {providerName(p.provider)}
                </option>
              {/each}
              {#if coordinator}
                {#each studio.direct as p (p.name)}
                  <option disabled={approved.includes(p.name)} value={p.name}>
                    {p.name} · Claude Code (handoff)
                  </option>
                {/each}
              {/if}
            </select>
          </label>
        {/if}
      </div>
      {#if direct}
        <p class="hint">
          Claude Code handles subscription prompts and approvals in its own window. Choose a Codex
          lead to include Claude as a worker.
        </p>
        {#key lead}<ClaudeActions {studio} name={lead} selection={folder?.id} />{/key}
      {:else if config}
        <form
          onsubmit={(e) => {
            e.preventDefault();
            void start();
          }}
        >
          {#key lead}<TurnControls
              scope="Lead"
              profile={lead}
              provider={account?.provider ?? ''}
              lead={coordinator}
              disabled={studio.posting}
              bind:settings={config.members[0]}
            />{/key}
          {#if coordinator}
            <WorkerAccess {accounts} bind:config disabled={studio.posting} />
          {/if}
          {#if manual}
            <ul class="handoff-list" aria-label="Claude handoffs">
              {#each config.recruits.filter((r) => r.handoff) as r (r.profile)}
                <li class="worker-row">
                  <HarnessMark provider="claude" />
                  <span>{r.profile} <small>Claude Code · Manual handoff</small></span>
                  <button
                    type="button"
                    class="icon-button"
                    aria-label={'Remove handoff for ' + r.profile}
                    disabled={studio.posting}
                    onclick={() => removeHandoff(r.profile)}
                  >
                    <Icon name="close" size={14} />
                  </button>
                </li>
              {/each}
            </ul>
          {/if}
          {#if studio.workers.length}
            <ul class="worker-settings" aria-label="Selected workers">
              {#each studio.workers as name, i (i)}
                <li>
                  <div class="worker-row">
                    <HarnessMark provider={team[i + 1]?.provider ?? ''} />
                    <span>{name} <small>Worker {i + 1}</small></span>
                    <button
                      type="button"
                      class="icon-button"
                      aria-label={`Remove worker ${i + 1}`}
                      disabled={studio.posting}
                      onclick={() => remove(i)}
                    >
                      <Icon name="close" size={14} />
                    </button>
                  </div>
                  {#key name}<TurnControls
                      scope={'Worker ' + (i + 1)}
                      profile={name}
                      provider={team[i + 1]?.provider ?? ''}
                      disabled={studio.posting}
                      bind:settings={config.members[i + 1]}
                    />{/key}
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
                  {coordinator ? 'Auto-delegate' : 'Everyone'}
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
                <Icon name="people" />{automatic
                  ? 'Lead coordinates'
                  : team.length === 1 || planning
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
            {#if automatic && !approved.length}
              Choose at least one account under Worker access.
            {:else if !studio.objective.trim()}
              An empty chat starts no provider turns.
            {:else if automatic}
              Up to {config.limit} assignments · {approved.join(', ')}. {manual
                ? 'Claude handoffs need your input. '
                : ''}Provider limits apply.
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
