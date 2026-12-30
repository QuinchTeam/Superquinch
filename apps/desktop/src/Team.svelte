<script lang="ts">
  import ClaudeSession from './ClaudeSession.svelte';
  import { setup } from './native';
  import type { Studio } from './studio.svelte';
  import type { Conversation, Settings } from './native';
  import { label, tone, agentTree } from './presentation';
  import HarnessMark, { providerName } from './HarnessMark.svelte';
  import Icon from './Icon.svelte';

  let {
    studio,
    room,
    message,
    add,
  }: {
    studio: Studio;
    room: Conversation;
    message: (id: string) => void;
    add: (profile: string) => void;
  } = $props();
  const live = $derived(room.members.filter((m) => m.live).length);
  const scope = $derived(studio.current?.scope);
  let project = $state<{ label: string; canShare: boolean }>({
    label: 'Original project',
    canShare: false,
  });
  $effect(() => {
    let active = true;
    project = { label: scope ? 'Checking folder…' : 'Original project', canShare: false };
    if (scope) {
      void setup
        .folder(scope)
        .then((path) => {
          if (active) project = { label: path ?? 'No project', canShare: !!path };
        })
        .catch(() => {
          if (active) project = { label: 'Folder unavailable', canShare: false };
        });
    }
    return () => {
      active = false;
    };
  });
</script>

{#snippet reported(settings: Settings)}
  <div class="model-line">
    <span>{settings.model || 'Model unknown'}</span>
    {#if settings.reasoning_effort}<span class="effort">{settings.reasoning_effort}</span>{/if}
  </div>
  {#if settings.fast_mode || settings.service_tier}
    <div class="speed-line">
      <Icon name="bolt" size={13} />
      {#if settings.fast_mode}<span>Fast · {settings.fast_mode}</span>{/if}
      {#if settings.service_tier}<span>Tier · {settings.service_tier}</span>{/if}
    </div>
  {/if}
{/snippet}

<aside class="team" aria-label="Live team">
  <div class="team-heading">
    <h2><Icon name="network" size={17} />Team <span>{room.members.length}</span></h2>
    <span class="team-live">{live ? `${live} live` : 'No live turns'}</span>
  </div>
  <div class="team-scroll">
    <div class="folder-label" title={project.label}>
      <Icon name="folder" size={14} /><span dir="auto">{project.label}</span>
    </div>
    <ol class="team-tree">
      {#each room.members as member, index (member.session)}
        {const id = $derived(member.session)}
        {const row = $derived(studio.sessions.find((s) => s.id === id))}
        {const queued = $derived(studio.current?.queued[id] ?? 0)}
        {const lead = $derived(room.lead === id)}
        {const state = $derived(
          member.approval
            ? 'waiting_for_approval'
            : member.live
              ? 'running'
              : row?.state === 'running'
                ? 'updating'
                : (row?.state ?? 'unknown'),
        )}
        <li class={['team-node', { lead }]}>
          <div class={['agent-card', { livecard: member.live, 'needs-review': member.approval }]}>
            <div class="agent-identity">
              <HarnessMark provider={row?.provider ?? ''} />
              <div>
                <span class="role">
                  {lead ? 'Lead' : `Worker ${index}`} · {providerName(row?.provider ?? '')}
                </span>
                <strong title={id}>{row?.profile ?? id.slice(0, 8)}</strong>
              </div>
              <button
                class="icon-button"
                aria-label={`Message ${row?.profile} · ${lead ? 'Lead' : 'Worker ' + index}`}
                title="Message this agent"
                onclick={() => message(id)}
                disabled={!studio.ready || !['idle', 'running'].includes(state)}
              >
                <Icon name="message" />
              </button>
            </div>
            <div class="agent-state">
              <span class="dot {tone(state)}"></span>{label(state)}
              {#if queued}<span>· {queued} queued</span>{/if}
            </div>
            {@render reported(member.settings)}
            {#if member.live && member.activity}
              <div class="tool-label"><Icon name="activity" size={13} />{member.activity}</div>
            {/if}
            <details class="usage">
              <summary>{member.live ? 'Live details' : 'Last reported details'}</summary>
              <dl>
                <dt>Reasoning</dt>
                <dd>{member.settings.reasoning_effort ?? 'Unknown'}</dd>
                <dt>Speed / fast</dt>
                <dd>{member.settings.fast_mode ?? 'Unknown'}</dd>
                <dt>Service tier</dt>
                <dd>{member.settings.service_tier ?? 'Unknown'}</dd>
                <dt>Input tokens</dt>
                <dd>{member.input ?? 'Unknown'}</dd>
                <dt>Output tokens</dt>
                <dd>{member.output ?? 'Unknown'}</dd>
              </dl>
            </details>
            <button
              class="link inspect-link"
              disabled={studio.locked}
              onclick={() => studio.navigate('inspect', id)}
            >
              {member.approval ? 'View approval' : 'Session details'}<Icon
                name="chevron"
                size={13}
              />
            </button>
          </div>
          {#if member.agents.length}
            <div class="agent-subtree">
              <span class="subtree-label">
                {member.live ? 'Reported subagents' : 'Last observed subagents'}
              </span>
              {#each agentTree(member.agents) as { agent, depth } (agent.index)}
                <div class={['subagent', { nested: depth > 1, deep: depth > 2 }]}>
                  <strong><Icon name="branch" size={14} />Subagent {agent.index}</strong>
                  <span>{label(agent.status)}</span>
                  {#if agent.parent === null}<small>Parent unknown</small>
                  {:else if agent.parent > 0}<small>Under subagent {agent.parent}</small>{/if}
                  {@render reported(agent.settings)}
                </div>
              {/each}
            </div>
          {/if}
          {#if member.omitted}<small>{member.omitted} observations omitted</small>{/if}
        </li>
      {/each}
    </ol>
    {#if room.members.length < 8}
      <label class="picker-button add-worker">
        <Icon name="plus" />Add worker
        <select
          aria-label="Add worker"
          disabled={!studio.ready}
          onchange={(event) => {
            const profile = event.currentTarget.value;
            event.currentTarget.value = '';
            if (profile) add(profile);
          }}
        >
          <option value="" disabled selected>Start a new harness session</option>
          {#each studio.profiles as p (p.name)}
            <option value={p.name}>{p.name} · {providerName(p.provider)}</option>
          {/each}
        </select>
      </label>
    {/if}
    {#if studio.direct.length && project.canShare}
      <details class="direct-in-team">
        <summary>Open folder in Claude Code</summary>
        {#key room.lead}<ClaudeSession {studio} lead={room.lead} />{/key}
      </details>
    {/if}
    <p class="team-note">Native subagents appear when reported. Missing settings stay unknown.</p>
  </div>
</aside>
