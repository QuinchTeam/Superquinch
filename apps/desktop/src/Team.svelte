<script lang="ts">
  import { tick } from 'svelte';
  import AgentMap from './AgentMap.svelte';
  import { diagram, type Vertex } from './graph';
  import ClaudeSession from './ClaudeSession.svelte';
  import { setup } from './native';
  import type { Studio } from './studio.svelte';
  import type { Conversation, Settings, TeamConfig } from './native';
  import WorkerAccess from './WorkerAccess.svelte';
  import TurnControls from './TurnControls.svelte';
  import { label, tone, agentTree } from './presentation';
  import HarnessMark, { providerName } from './HarnessMark.svelte';
  import Icon from './Icon.svelte';

  let {
    studio,
    config = $bindable(),
    room,
    message,
    add,
    showChat,
  }: {
    studio: Studio;
    config?: TeamConfig;
    room: Conversation;
    message: (id: string) => void;
    add: (profile: string) => void;
    showChat?: () => void;
  } = $props();
  const connected = $derived(studio.desk.connected && !studio.readError && !studio.serviceBusy);
  const latest = $derived(
    studio.before === null && (!room.total || room.posts.at(-1)?.offset === room.total - 1),
  );
  const vertices = $derived(diagram(room, studio.sessions, connected, latest));
  const workers = $derived(room.members.length - 1);
  const agents = $derived(vertices.length - room.members.length);
  let panel = $state<string>();
  let opposite = $state(false);
  let source: HTMLButtonElement | undefined;
  let close = $state<HTMLButtonElement>();
  let settingsButton: HTMLButtonElement;
  const selected = $derived(vertices.find((n) => n.id === panel));
  const all = $derived(panel === 'all');
  const child = $derived(selected?.kind === 'child' ? selected : undefined);
  const report = $derived(
    child &&
      room.members
        .find((m) => m.session === child?.owner)
        ?.agents.find((a) => a.index === child?.index),
  );
  function hide(restore = false) {
    panel = undefined;
    if (restore) (source?.isConnected ? source : settingsButton)?.focus();
  }
  function display(id: string, button: HTMLButtonElement) {
    if (panel === id) {
      hide(true);
      return;
    }
    const anchor = button.getBoundingClientRect();
    const bounds = button.closest('.map-stage')?.getBoundingClientRect();
    opposite = !!bounds && anchor.left + anchor.width / 2 > bounds.left + bounds.width / 2 + 12;
    source = button;
    panel = id;
    void tick().then(() => close?.focus({ preventScroll: true }));
  }
  function select(node: Vertex, button: HTMLButtonElement) {
    display(node.id, button);
  }
  $effect(() => {
    if (panel && !all && !selected) hide(true);
  });
  const scope = $derived(studio.current?.scope);
  const leader = $derived(studio.sessions.find((s) => s.id === room.lead));
  const coordinate = $derived(leader?.provider === 'codex');
  const accounts = $derived(
    scope
      ? [...studio.profiles, ...studio.direct]
      : studio.profiles.filter((p) => p.name === leader?.profile),
  );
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

<svelte:window
  onkeydown={(e) => {
    if (e.key === 'Escape' && panel && !e.defaultPrevented) hide(true);
  }}
/>
<aside class="team" aria-label="Live team">
  <div class="team-heading">
    <h2><Icon name="map" size={18} /><span class="map-title">Team map</span></h2>
    <span class="team-live">
      {#if !connected}Last known team
      {:else}{workers}
        {workers === 1 ? 'worker' : 'workers'} · {agents}
        {agents === 1 ? 'subagent' : 'subagents'}{/if}
    </span>
    <span class="heading-space"></span>
    {#if room.members.length < 8 || (coordinate && scope && studio.direct.length)}
      <label class="picker-button add-worker">
        <Icon name="plus" size={14} />Add worker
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
            <option value={p.name} disabled={room.members.length >= 8}>
              {p.name} · {providerName(p.provider)}
            </option>
          {/each}
          {#if coordinate && scope}
            {#each studio.direct as p (p.name)}
              <option value={p.name} disabled={config?.recruits.some((r) => r.profile === p.name)}>
                {p.name} · Claude Code (handoff)
              </option>
            {/each}
          {/if}
        </select>
      </label>
    {/if}
    <button
      class="icon-button"
      aria-label="Team settings"
      title="Team settings"
      bind:this={settingsButton}
      aria-expanded={all}
      aria-controls={all ? 'team-drawer' : undefined}
      onclick={(e) => display('all', e.currentTarget)}
    >
      <Icon name="sliders" size={18} />
    </button>
    {#if showChat}<button
        class="open-chat"
        onclick={showChat}
        aria-label="Show chat"
        title="Show chat"
      >
        <Icon name="message" /><span>Chat</span>
      </button>{/if}
  </div>
  <div class="map-stage">
    <AgentMap
      {vertices}
      current={connected && latest}
      selected={selected?.id}
      {select}
      dismiss={() => hide()}
      bind:paused={studio.pauseMotion}
    />
    {#if all || selected}
      <section
        class={['team-drawer', { opposite: opposite && !all }]}
        id="team-drawer"
        aria-label={all ? 'Team settings' : selected?.name + ' details'}
      >
        <div class="drawer-title">
          <h2>
            {all
              ? 'Team settings'
              : child
                ? child.role + ' · ' + child.name
                : selected?.name + ' details'}
          </h2>
          <button
            class="icon-button"
            aria-label="Close details"
            title="Close details (Esc)"
            bind:this={close}
            onclick={() => hide(true)}
          >
            <Icon name="close" />
          </button>
        </div>
        {#key panel}
          <div class="team-scroll">
            {#if child && report}
              <div class="agent-card">
                <div class="subtree-label">
                  <Icon name="branch" size={15} />{child.role} · {providerName(child.provider)} · {child.profile}
                </div>
                <div class="agent-state">
                  <span class="dot {tone(report.status)}"></span>Last reported · {label(
                    report.status,
                  )}
                </div>
                {@render reported(report.settings)}
                <p class="team-note">
                  {child.uncertain
                    ? 'Parent unknown'
                    : report.parent === 0
                      ? 'Under ' + child.role
                      : 'Under subagent ' + report.parent}
                </p>
                <button
                  class="link inspect-link"
                  onclick={() => {
                    panel = child?.owner;
                    close?.focus();
                  }}
                >
                  View {child.role}<Icon name="chevron" size={14} />
                </button>
              </div>
              <p class="team-note">
                This subagent is managed by its harness. Send instructions to {child.role}.
              </p>
            {:else}
              {#if all}
                <div class="folder-label" title={project.label}>
                  <Icon name="folder" size={14} /><span dir="auto">{project.label}</span>
                </div>
                {#if coordinate && config}
                  <label class="auto-switch">
                    <input
                      type="checkbox"
                      disabled={!studio.ready}
                      bind:checked={config.coordinate}
                    />
                    Automatic delegation
                  </label>
                  {#if config.coordinate}
                    <WorkerAccess bind:config {accounts} disabled={!studio.ready} />
                  {/if}
                {/if}
              {/if}
              <ol class="team-tree" aria-label="Team sessions">
                {#each room.members as member, index (member.session)}
                  {#if all || selected?.owner === member.session}
                    {const id = $derived(member.session)}
                    {const row = $derived(studio.sessions.find((s) => s.id === id))}
                    {const queued = $derived(studio.current?.queued[id] ?? 0)}
                    {const lead = $derived(room.lead === id)}
                    {const role = $derived(lead ? 'Lead' : `Worker ${index}`)}
                    {const harness = $derived(providerName(row?.provider ?? '') || 'Harness')}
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
                      <div
                        class={[
                          'agent-card',
                          { livecard: member.live, 'needs-review': member.approval },
                        ]}
                      >
                        <div class="agent-identity">
                          <HarnessMark provider={row?.provider ?? ''} />
                          <div>
                            <span class="role">{role} · {harness}</span>
                            <strong title={id}>{row?.profile ?? id.slice(0, 8)}</strong>
                          </div>
                          <button
                            class="icon-button"
                            aria-label={`Message ${row?.profile} · ${role}`}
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
                          <div class="tool-label">
                            <Icon name="activity" size={13} />{member.activity}
                          </div>
                        {/if}
                        {#if config && row}
                          <TurnControls
                            scope={role}
                            profile={row.profile}
                            provider={row.provider}
                            lead={lead && coordinate}
                            disabled={!studio.ready}
                            bind:settings={config.members[index]}
                          />
                        {/if}
                        <details class="usage">
                          <summary>
                            {member.live ? 'Live details' : 'Last reported details'}
                          </summary>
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
                        {#if member.agents.length}
                          <div class="agent-subtree">
                            <div class="subtree-label">
                              <Icon name="branch" size={14} />
                              {member.live ? 'Reported by' : 'Last reported by'}
                              {harness} · {member.agents.length}
                            </div>
                            <ul aria-label={`${role} · ${harness} subagents`}>
                              {#each agentTree(member.agents) as { agent, depth } (agent.index)}
                                <li class={['subagent', { nested: depth > 1, deep: depth > 2 }]}>
                                  <div class="subagent-name">
                                    <strong>Subagent {agent.index}</strong>
                                    <span>{label(agent.status)}</span>
                                  </div>
                                  {#if agent.parent === null}<small>Parent unknown</small>
                                  {:else if agent.parent > 0}<small>
                                      Under subagent {agent.parent}
                                    </small>{/if}
                                  {@render reported(agent.settings)}
                                </li>
                              {/each}
                            </ul>
                          </div>
                        {:else if !lead && row?.provider === 'codex'}
                          <div class="agent-subtree">
                            <div class="subtree-label">
                              <Icon name="branch" size={14} />
                              {member.live
                                ? 'No subagents reported yet'
                                : 'No subagents reported by Codex'}
                            </div>
                          </div>
                        {/if}
                        {#if member.omitted}<small>
                            {member.omitted} observations omitted
                          </small>{/if}
                      </div>
                    </li>
                  {/if}
                {/each}
              </ol>
              {#if all}
                {#if coordinate && config?.coordinate}
                  {#each config.recruits.filter((r) => r.handoff) as r (r.profile)}
                    <div class="manual-member">
                      <HarnessMark provider="claude" />
                      <span>
                        <strong>{r.profile}</strong><small>Claude Code · Manual handoff</small>
                      </span>
                    </div>
                  {/each}
                {/if}
                {#if studio.direct.length && project.canShare}
                  <details class="direct-in-team">
                    <summary>Open folder in Claude Code</summary>
                    {#key room.lead}<ClaudeSession {studio} lead={room.lead} />{/key}
                  </details>
                {/if}
                <p class="team-note">
                  Each harness reports its own subagents. Missing settings stay unknown.
                </p>
              {:else}
                <button
                  class="link more-settings"
                  onclick={() => {
                    panel = 'all';
                    close?.focus();
                  }}
                >
                  <Icon name="sliders" />Team settings
                </button>
              {/if}
            {/if}
          </div>
        {/key}
      </section>
    {/if}
  </div>
</aside>
