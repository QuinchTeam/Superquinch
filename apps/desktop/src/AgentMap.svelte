<script lang="ts">
  import { onDestroy, tick } from 'svelte';
  import { SvelteMap } from 'svelte/reactivity';
  import {
    automatic,
    connector,
    fit,
    zoomAt,
    type Camera,
    type Placed,
    type Point,
    type Vertex,
  } from './graph';
  import GraphNode from './GraphNode.svelte';
  import Icon from './Icon.svelte';

  let {
    vertices,
    selected,
    select,
    dismiss,
    current = true,
    paused = $bindable(false),
  }: {
    vertices: Vertex[];
    selected?: string;
    select: (node: Placed, button: HTMLButtonElement) => void;
    dismiss: () => void;
    current?: boolean;
    paused?: boolean;
  } = $props();
  let width = $state(960),
    height = $state(660);
  function measure(element: HTMLElement) {
    if (typeof ResizeObserver === 'undefined') return;
    const observer = new ResizeObserver(([box]) => {
      if (!box?.contentRect.width || !box.contentRect.height) return;
      const { width: w, height: h } = box.contentRect;
      if (custom)
        custom = { ...custom, x: custom.x + (w - width) / 2, y: custom.y + (h - height) / 2 };
      width = w;
      height = h;
    });
    observer.observe(element);
    return () => observer.disconnect();
  }
  let canvas: HTMLDivElement;
  let custom = $state.raw<Camera>();
  let positions = $state.raw<Record<string, Point>>({});
  let fixedAxis = $state<boolean>();
  let overview = $state(false);
  const children = $derived(vertices.filter((n) => n.kind === 'child'));
  const visible = $derived(overview ? vertices.filter((n) => n.kind !== 'child') : vertices);
  function summary(id: string) {
    if (!overview) return;
    const reports = children.filter((n) => n.owner === id);
    if (!reports.length) return;
    const busy = reports.filter((n) => n.state === 'Active').length;
    if (busy) return busy + ' of ' + reports.length + ' active';
    return reports.length + (reports.length === 1 ? ' subagent' : ' subagents');
  }
  function toggleChildren() {
    if (children.some((n) => n.id === selected)) dismiss();
    overview = !overview;
    reset();
  }
  const space = $derived(Math.max(1, height - 56));
  const graph = $derived(automatic(visible, width, space, fixedAxis));
  const camera = $derived(custom ?? fit(graph, width, space));
  const nodes = $derived(graph.nodes.map((n) => ({ ...n, ...positions[n.id] })));
  const edges = $derived.by(() => {
    const byId = new Map(nodes.map((n) => [n.id, n]));
    return nodes.flatMap((n) => {
      const parent = n.parent && byId.get(n.parent);
      return parent ? [{ node: n, ...connector(parent, n, graph.vertical) }] : [];
    });
  });
  const active = $derived(vertices.filter((n) => n.state === 'Active').length);
  const approvals = $derived(nodes.filter((n) => n.state === 'Approval'));
  const uncertain = $derived(nodes.some((n) => n.uncertain));

  // A poll may catch a complete review between two frames. Show its return
  // once, independent of the next poll. Never replay history on first load.
  let previous = new Map<string, Vertex>();
  const returning = new SvelteMap<string, ReturnType<typeof setTimeout>>();
  function stop(id: string) {
    clearTimeout(returning.get(id));
    returning.delete(id);
  }
  onDestroy(() => returning.forEach(clearTimeout));
  $effect(() => {
    const next = new Map((current ? vertices : []).map((n) => [n.id, n]));
    for (const id of returning.keys()) {
      const node = next.get(id);
      if (
        !node ||
        node.task !== previous.get(id)?.task ||
        !['Done', 'Partial'].includes(node.state)
      )
        stop(id);
    }
    for (const node of next.values()) {
      const last = previous.get(node.id);
      if (!last || last.task !== node.task) continue;
      const child = node.kind === 'child' && node.state === 'Done' && last.state === 'Active';
      const fastReview = node.reviewed !== undefined && last.reviewed === undefined && !node.flow;
      if (child || fastReview) {
        stop(node.id);
        returning.set(
          node.id,
          setTimeout(() => stop(node.id), 1600),
        );
      }
    }
    previous = next;
  });

  function reset() {
    custom = undefined;
    fixedAxis = undefined;
    positions = {};
  }
  function setView(next: Camera) {
    fixedAxis = graph.vertical;
    custom = next;
  }
  function zoom(factor: number, x = width / 2, y = space / 2) {
    setView(zoomAt(camera, camera.scale * factor, x, y));
  }
  function reveal(n: Placed) {
    if (!width || !height) return;
    const { x, y, scale } = camera;
    const px = x + n.x * scale,
      py = y + n.y * scale;
    if (
      px < (n.w * scale) / 2 + 5 ||
      py < (n.h * scale) / 2 + 5 ||
      px > width - (n.w * scale) / 2 - 5 ||
      py > space - (n.h * scale) / 2 - 5
    ) {
      setView({ scale, x: width / 2 - n.x * scale, y: space / 2 - n.y * scale });
    }
  }
  function move(n: Placed, e: KeyboardEvent) {
    const step = e.shiftKey ? 40 : 12;
    const dx = e.key === 'ArrowLeft' ? -step : e.key === 'ArrowRight' ? step : 0;
    const dy = e.key === 'ArrowUp' ? -step : e.key === 'ArrowDown' ? step : 0;
    if (dx || dy) {
      e.preventDefault();
      setView(camera);
      const next = { ...n, x: n.x + dx, y: n.y + dy };
      positions = { ...positions, [n.id]: { x: next.x, y: next.y } };
      reveal(next);
    } else if (e.key === '+' || e.key === '=') zoom(1.2);
    else if (e.key === '-') zoom(1 / 1.2);
    else if (e.key === '0') reset();
  }

  type Drag = { pointer: number; start: Point; view: Camera; node?: Placed; target: HTMLElement };
  let drag: Drag | undefined;
  let moved = $state(false);
  function start(e: PointerEvent) {
    if (e.isPrimary === false || e.button !== 0) return;
    const button = (e.target as Element).closest<HTMLButtonElement>('[data-node]');
    const target = button ?? canvas;
    drag = {
      pointer: e.pointerId,
      start: { x: e.clientX, y: e.clientY },
      view: camera,
      node: button ? nodes.find((n) => n.id === button.dataset.node) : undefined,
      target,
    };
    moved = false;
    target.setPointerCapture?.(e.pointerId);
  }
  function pan(e: PointerEvent) {
    if (!drag || e.pointerId !== drag.pointer) return;
    const { node, view, start } = drag;
    const dx = e.clientX - start.x,
      dy = e.clientY - start.y;
    if (!moved && Math.hypot(dx, dy) < 4) return;
    moved = true;
    if (node) {
      setView(view);
      positions = {
        ...positions,
        [node.id]: { x: node.x + dx / view.scale, y: node.y + dy / view.scale },
      };
    } else setView({ ...view, x: view.x + dx, y: view.y + dy });
  }
  function finish(e: PointerEvent) {
    if (!drag || drag.pointer !== e.pointerId) return;
    if (!moved && !drag.node && e.type === 'pointerup') dismiss();
    drag.target.releasePointerCapture?.(e.pointerId);
    drag = undefined;
    // Browsers send click after pointerup on the capture target.
    if (moved)
      setTimeout(() => {
        moved = false;
      }, 0);
  }
  function wheel(e: WheelEvent) {
    e.preventDefault();
    const rect = canvas.getBoundingClientRect();
    const factor = Math.exp(
      -Math.max(-100, Math.min(100, e.deltaY * (e.deltaMode ? 16 : 1))) * 0.002,
    );
    zoom(factor, e.clientX - rect.left, e.clientY - rect.top);
  }
  function focusApproval() {
    const node = approvals[0];
    const button = Array.from(canvas.querySelectorAll<HTMLButtonElement>('[data-node]')).find(
      (b) => b.dataset.node === node?.id,
    );
    if (node && button) {
      reveal(node);
      void tick().then(() => select(node, button));
    }
  }
</script>

<div class={['map', { paused }]} {@attach measure}>
  <span class="sr" id="map-help">
    Select for details. Drag the background to pan. Arrow keys move the focused node. Plus and minus
    zoom. Zero restores layout.
  </span>
  <div
    class={['canvas', { moving: moved }]}
    role="group"
    aria-label="Team map"
    bind:this={canvas}
    style:background-position={camera.x + 'px ' + camera.y + 'px'}
    onpointerdown={start}
    onpointermove={pan}
    onpointerup={finish}
    onpointercancel={finish}
    onwheel={wheel}
  >
    <div
      class="world"
      style:transform={'translate(' +
        camera.x +
        'px,' +
        camera.y +
        'px) scale(' +
        camera.scale +
        ')'}
    >
      <svg class="wires" width="1" height="1" aria-hidden="true">
        {#each edges as edge (edge.node.id)}
          {const node = $derived(edge.node)}
          {const flow = $derived(node.flow ?? (returning.has(node.id) ? 'back' : null))}
          <g
            data-branch={node.branch}
            data-flow={flow}
            class={[
              'wire',
              {
                uncertain: node.uncertain,
                highlight: selected === node.id || selected === node.parent,
              },
            ]}
          >
            <path d={edge.path} class="track" />
            {#if flow}
              <path d={edge.path} class="stream" />
              <path
                d="M-4-4 1 0-4 4"
                class="direction"
                transform={'translate(' +
                  edge.mx +
                  ' ' +
                  edge.my +
                  ') rotate(' +
                  (edge.angle + (flow === 'back' ? 180 : 0)) +
                  ')'}
              />
            {/if}
          </g>
        {/each}
      </svg>
      {#each nodes as node (node.id)}
        <GraphNode
          {node}
          reports={summary(node.id)}
          selected={selected === node.id}
          select={(n, b) => {
            if (!moved) select(n, b);
          }}
          {move}
          {reveal}
        />
      {/each}
      <svg class="wires sockets" width="1" height="1" aria-hidden="true">
        {#each edges as edge (edge.node.id)}
          <g data-branch={edge.node.branch}>
            <circle cx={edge.start.x} cy={edge.start.y} r="4.8" />
            <circle cx={edge.end.x} cy={edge.end.y} r="4.8" />
          </g>
        {/each}
      </svg>
    </div>
  </div>
  <div class="map-foot">
    <div class="map-tools" role="group" aria-label="Map controls">
      <button
        aria-label="Zoom out"
        title="Zoom out"
        disabled={camera.scale <= 0.05}
        onclick={() => zoom(1 / 1.2)}
      >
        <Icon name="minus" />
      </button>
      <button
        class="scale"
        aria-label="Actual size"
        title="Actual size"
        onclick={() => zoom(1 / camera.scale)}
      >
        {Math.round(camera.scale * 100)}%
      </button>
      <button
        aria-label="Zoom in"
        title="Zoom in"
        disabled={camera.scale >= 2.4}
        onclick={() => zoom(1.2)}
      >
        <Icon name="plus" />
      </button>
      <span class="divide"></span>
      <button aria-label="Fit team to view" title="Fit team and reset positions" onclick={reset}>
        <Icon name="fit" size={18} />
      </button>
      {#if children.length}
        <button
          class={['layers', { overview }]}
          aria-label={overview ? 'Show subagents' : 'Hide subagents'}
          title={overview ? 'Show subagents' : 'Hide subagents'}
          onclick={toggleChildren}
        >
          <Icon name="branch" />
        </button>
      {/if}
      <button
        class="motion"
        aria-label={paused ? 'Resume animation' : 'Pause animation'}
        title={paused ? 'Resume animation' : 'Pause animation'}
        onclick={() => (paused = !paused)}
      >
        <Icon name={paused ? 'resume' : 'pause'} />
      </button>
    </div>
    {#if approvals.length}
      <button class="approval" onclick={focusApproval}>
        <Icon name="lock" size={14} />{approvals.length} pending
      </button>
    {:else}
      {#if uncertain}<span
          class="uncertain-key"
          title="The harness reported this subagent without a known parent."
        >
          <i></i>Parent unknown
        </span>{/if}
      <span class="active-count">
        <span class={['dot', { positive: active }]}></span>{active} active
      </span>
    {/if}
  </div>
</div>

<style>
  .map {
    --blue: #8cb8ff;
    --violet: #bea2ff;
    --gold: #f2b47e;
    --aqua: #69d4e6;
    --grid: #2c343f;
    --field: #10141a;
    flex: 1;
    min-width: 0;
    min-height: 0;
    position: relative;
    background: var(--field);
    container-type: inline-size;
  }
  :global(.shell[data-theme='light']) .map {
    --blue: #346dc2;
    --violet: #7947cd;
    --gold: #a35410;
    --aqua: #157287;
    --grid: #d1d9e2;
    --field: #f7f9fc;
  }
  .paused {
    --motion: paused;
  }
  .world :global([data-branch]) {
    --branch: var(--accent);
  }
  .world :global([data-branch='1']),
  .world :global([data-branch='5']) {
    --branch: var(--blue);
  }
  .world :global([data-branch='2']),
  .world :global([data-branch='6']) {
    --branch: var(--violet);
  }
  .world :global([data-branch='3']),
  .world :global([data-branch='7']) {
    --branch: var(--gold);
  }
  .world :global([data-branch='4']) {
    --branch: var(--aqua);
  }
  .canvas {
    position: absolute;
    inset: 0;
    overflow: clip;
    cursor: grab;
    user-select: none;
    -webkit-user-select: none;
    touch-action: none;
    background-image: radial-gradient(circle, var(--grid) 0.85px, transparent 1px);
    background-size: 22px 22px;
  }
  .canvas.moving {
    cursor: grabbing;
  }
  .world {
    position: absolute;
    top: 0;
    left: 0;
    transform-origin: 0 0;
  }
  .wires {
    position: absolute;
    top: 0;
    left: 0;
    overflow: visible;
    pointer-events: none;
    fill: none;
    stroke-linecap: round;
  }
  .wire {
    stroke: var(--branch);
    stroke-width: 1.8px;
  }
  .track {
    opacity: 0.66;
  }
  .uncertain .track {
    stroke-dasharray: 3 5;
  }
  .wire.highlight .track {
    opacity: 1;
    stroke-width: 2.5;
  }
  .wire[data-flow] .track {
    stroke: var(--accent);
    opacity: 0.3;
  }
  .stream {
    stroke: var(--accent);
    stroke-width: 2.5;
    stroke-dasharray: 7 8;
  }
  .direction {
    stroke: var(--accent);
    stroke-width: 2.8;
    stroke-linejoin: round;
  }
  .sockets {
    z-index: 2;
    stroke: var(--field);
    stroke-width: 1.6;
    fill: var(--branch);
  }
  .sockets circle {
    fill: var(--branch);
  }
  .map-foot {
    position: absolute;
    left: 18px;
    right: 20px;
    bottom: 16px;
    display: flex;
    gap: 17px;
    align-items: center;
    pointer-events: none;
    font-size: 0.84rem;
    color: var(--muted);
  }
  .map-tools,
  .active-count,
  .uncertain-key {
    display: flex;
    align-items: center;
    gap: 7px;
    background: var(--field);
    pointer-events: auto;
  }
  .uncertain-key i {
    width: 18px;
    border-top: 2px dashed var(--muted);
  }
  .active-count,
  .uncertain-key {
    white-space: nowrap;
    border-radius: 6px;
    padding: 4px;
  }
  .map-tools {
    border: 1px solid var(--border);
    border-radius: 11px;
    gap: 1px;
    background: var(--tint);
    box-shadow: var(--shadow);
    padding: 3px;
    margin-right: auto;
  }
  .map-tools button {
    background: transparent;
    color: var(--muted);
    padding: 5px;
    min-width: 32px;
    min-height: 32px;
    border: 0;
  }
  .map-tools button:hover:not(:disabled) {
    background: var(--hover);
    color: var(--ink);
  }
  .map-tools .layers.overview {
    background: var(--soft);
    color: var(--accent);
  }
  .map-tools .scale {
    font:
      550 0.87rem ui-monospace,
      monospace;
    min-width: 49px;
    color: var(--ink);
  }
  .divide {
    height: 18px;
    width: 1px;
    background: var(--border);
    margin-inline: 3px;
  }
  .approval {
    pointer-events: auto;
    color: var(--warn);
    background: var(--attention);
  }
  @container (max-width:520px) {
    .uncertain-key {
      display: none;
    }
  }
  @container (max-width:400px) {
    .active-count {
      display: none;
    }
    .map-foot {
      left: 8px;
      right: 8px;
      gap: 5px;
    }
    .approval {
      padding-inline: 6px;
    }
  }
  @container (max-width:390px) {
    .map-tools .scale {
      display: none;
    }
  }
  @media (prefers-reduced-motion: no-preference) {
    .stream {
      animation: transfer 0.8s linear infinite;
      animation-play-state: var(--motion, running);
    }
    .wire[data-flow='back'] .stream {
      animation-direction: reverse;
    }
    @keyframes transfer {
      to {
        stroke-dashoffset: -30;
      }
    }
  }
  @media (prefers-reduced-motion: reduce) {
    .motion {
      display: none;
    }
  }
</style>
