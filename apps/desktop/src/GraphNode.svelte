<script lang="ts">
  import type { Placed } from './graph';
  import Icon from './Icon.svelte';
  import HarnessMark, { providerName } from './HarnessMark.svelte';

  let {
    node,
    selected,
    select,
    reveal,
    move,
    reports,
  }: {
    node: Placed;
    selected: boolean;
    reports?: string;
    select: (node: Placed, button: HTMLButtonElement) => void;
    reveal: (node: Placed) => void;
    move: (node: Placed, event: KeyboardEvent) => void;
  } = $props();
  const child = $derived(node.kind === 'child');
  const lead = $derived(node.kind === 'lead');
  const active = $derived(node.state === 'Active');
  const done = $derived(node.state === 'Done');
  const attention = $derived(
    ['Partial', 'Approval', 'Queued', 'Starting', 'Waiting for input', 'Needs input'].includes(
      node.state,
    ),
  );
  const failed = $derived(
    ['Failed', 'Disconnected', 'Interrupted', 'Unsent', 'Missing'].includes(node.state),
  );
  const provider = $derived(providerName(node.provider) || 'Harness');
  const description = $derived(
    [
      child ? node.role : '',
      node.name,
      provider,
      node.profile,
      node.state,
      node.model,
      reports,
      node.uncertain ? 'Parent unknown' : '',
    ]
      .filter(Boolean)
      .join(' · '),
  );
</script>

<button
  class={[
    'graph-node',
    node.kind,
    { small: node.small, active, done, attention, failed, selected },
  ]}
  data-node={node.id}
  data-branch={node.branch}
  data-state={node.state}
  aria-label={description}
  aria-expanded={selected}
  aria-controls={selected ? 'team-drawer' : undefined}
  aria-describedby="map-help"
  title={description}
  style:width={node.w + 'px'}
  style:height={node.h + 'px'}
  style:transform={'translate(' + (node.x - node.w / 2) + 'px,' + (node.y - node.h / 2) + 'px)'}
  onclick={(e) => select(node, e.currentTarget)}
  onfocus={(e) => {
    if (e.currentTarget.matches(':focus-visible')) reveal(node);
  }}
  onkeydown={(e) => move(node, e)}
>
  {#if active}
    <svg class="orbit" width={node.w} height={node.h} aria-hidden="true">
      <rect
        pathLength="100"
        x="0.5"
        y="0.5"
        width={node.w - 1}
        height={node.h - 1}
        rx={node.small ? 9 : child ? 12 : 16}
      />
    </svg>
  {/if}
  {#if node.small}
    <strong class="index">#{node.index}</strong>
  {:else}
    <span class="identity">
      {#if child}
        <span class="spark"><Icon name="spark" size={16} /></span>
      {:else}
        <HarnessMark provider={node.provider} />
      {/if}
      <span class="node-title">
        <strong>
          {#if lead}<Icon name="lead" size={15} />{/if}{node.name}
        </strong>
        {#if !child}<span>{reports ?? provider}</span>{/if}
      </span>
    </span>
  {/if}
  <span class="node-state">
    {#if done}<Icon name="check" size={15} />
    {:else if attention || failed}<Icon
        name={node.state === 'Queued' ? 'clock' : 'error'}
        size={14}
      />
    {:else}<span class="signal"></span>{/if}
    <span class="state-label">{node.state}</span>
  </span>
</button>

<style>
  .graph-node {
    position: absolute;
    top: 0;
    left: 0;
    flex-direction: column;
    align-items: stretch;
    justify-content: center;
    padding: 12px 15px;
    gap: 11px;
    border-radius: 16px;
    text-align: start;
    background: linear-gradient(
      155deg,
      color-mix(in srgb, var(--branch) 5%, var(--surface)),
      var(--surface)
    );
    border: 1px solid color-mix(in srgb, var(--branch) 37%, var(--line));
    box-shadow:
      0 5px 12px #0002,
      0 2px 5px #0001;
    cursor: grab;
    line-height: 1.2;
    touch-action: none;
    user-select: none;
    -webkit-user-select: none;
  }
  .graph-node.lead {
    background: linear-gradient(
      145deg,
      color-mix(in srgb, var(--accent) 14%, var(--surface)),
      var(--surface)
    );
    border-color: var(--accent);
    box-shadow:
      0 0 0 5px color-mix(in srgb, var(--accent) 7%, transparent),
      0 6px 22px #0002;
    padding: 13px 19px;
  }
  .graph-node.child {
    background: var(--tint);
    gap: 8px;
    padding: 10px 12px;
    border-radius: 12px;
  }
  .identity,
  .node-state,
  .node-title strong {
    display: flex;
    align-items: center;
  }
  .identity {
    gap: 10px;
  }
  .identity :global(.harness-mark) {
    width: 36px;
    height: 36px;
    border-radius: 11px;
  }
  .lead .identity :global(.harness-mark) {
    width: 40px;
    height: 40px;
    border-radius: 12px;
  }
  .node-title {
    min-width: 0;
  }
  .node-title strong {
    gap: 5px;
    font-size: 1.1rem;
    letter-spacing: -0.018em;
    white-space: nowrap;
  }
  .node-title > span {
    display: block;
    overflow: hidden;
    white-space: nowrap;
    text-overflow: ellipsis;
    color: var(--muted);
    font-size: 0.87rem;
    font-weight: 480;
    margin-top: 3px;
  }
  .lead strong {
    color: var(--accent);
    font-size: 1.2rem;
  }
  .child strong {
    font-size: 1.04rem;
  }
  .child .identity {
    gap: 7px;
  }
  .spark {
    display: flex;
    color: var(--branch);
  }
  .node-state {
    gap: 6px;
    font-size: 0.96rem;
    font-weight: 550;
    color: var(--muted);
  }
  .signal {
    width: 7px;
    height: 7px;
    border-radius: 100%;
    margin-inline: 3px;
    background: currentColor;
  }
  .child .node-state {
    font-size: 0.92rem;
    padding-left: 23px;
  }
  .graph-node.small {
    flex-direction: row;
    align-items: center;
    justify-content: flex-start;
    gap: 8px;
    border-radius: 9px;
    padding: 0 9px;
    min-height: 0;
  }
  .small .index {
    color: var(--branch);
    font-size: 0.9rem;
  }
  .small .node-state {
    padding: 0;
    min-width: 0;
    gap: 4px;
  }
  .small .state-label {
    white-space: nowrap;
    overflow: hidden;
    text-overflow: ellipsis;
  }
  .done .node-state :global(svg) {
    color: var(--accent);
  }
  .active .node-state {
    color: var(--accent);
  }
  .active .signal {
    box-shadow:
      0 0 0 4px color-mix(in srgb, var(--accent) 12%, transparent),
      0 0 9px var(--accent);
  }
  .graph-node.active {
    border-color: color-mix(in srgb, var(--accent) 60%, var(--border));
    box-shadow:
      0 0 24px color-mix(in srgb, var(--accent) 12%, transparent),
      0 4px 9px #0002;
  }
  .attention .node-state {
    color: var(--warn);
  }
  .attention.graph-node {
    border-color: var(--warn);
  }
  .failed .node-state {
    color: var(--danger);
  }
  .failed.graph-node {
    border-color: var(--danger);
  }
  .graph-node:hover:not(:disabled),
  .graph-node.selected {
    background: color-mix(in srgb, var(--branch) 9%, var(--surface));
    border-color: var(--branch);
    box-shadow:
      0 0 0 3px color-mix(in srgb, var(--branch) 14%, transparent),
      var(--shadow);
    z-index: 1;
  }
  .graph-node:active {
    cursor: grabbing;
  }
  .orbit {
    position: absolute;
    top: -1px;
    left: -1px;
    overflow: visible;
    fill: none;
    stroke: var(--accent);
    stroke-width: 2.5px;
    stroke-linecap: round;
    stroke-dasharray: 22 78;
    filter: drop-shadow(0 0 3px var(--accent));
    pointer-events: none;
  }
  @media (prefers-reduced-motion: no-preference) {
    .orbit rect {
      animation: orbit 2.8s linear infinite;
      animation-play-state: var(--motion, running);
    }
    @keyframes orbit {
      to {
        stroke-dashoffset: -100;
      }
    }
  }
</style>
