<script module lang="ts">
  // A consistent stroke grid keeps the interface legible without network assets.
  const paths = {
    fit: 'M8 4H4v4m12-4h4v4M4 16v4h4m12-4v4h-4M9 9h6v6H9z',
    minus: 'M5 12h14',
    sliders:
      'M3 7h4m4 0h10M3 17h10m4 0h4M7 7a2 2 0 1 0 4 0 2 2 0 1 0-4 0m6 10a2 2 0 1 0 4 0 2 2 0 1 0-4 0',
    map: 'M2 9h6v6H2zm14-6h6v6h-6zm0 12h6v6h-6zM8 12h2q2 0 2-3t2-3h2m-8 6h2q2 0 2 3t2 3h2',
    sidebar: 'M3 4h18v16H3zM9 4v16',
    copy: 'M9 9h12v12H9zM5 15H3V3h12v2',
    link: 'm10 14 4-4m-6 1-3 3a4.2 4.2 0 1 0 6 6l3-3m2-4 3-3a4.2 4.2 0 1 0-6-6l-3 3',
    power: 'M12 2v10M6 5a9 9 0 1 0 12 0',
    plus: 'M12 5v14M5 12h14',
    sun: 'M17 12a5 5 0 1 1-10 0a5 5 0 1 1 10 0ZM12 2v2m0 16v2M2 12h2m16 0h2M5 5l1.5 1.5m11 11L19 19M5 19l1.5-1.5m11-11L19 5',
    moon: 'M20.7 14A9 9 0 0 1 10 3.3 9 9 0 1 0 20.7 14Z',
    plug: 'M9 3v5m6-5v5M5 8h14M7 8v4a5 5 0 0 0 10 0V8M12 17v4',
    network: 'M4 16h5v5H4zm11 0h5v5h-5zM9 3h6v5H9zm3 5v4m-5.5 4v-4h11v4',
    send: 'M12 20V4m-7 7 7-7 7 7',
    external: 'M14 4h6v6m0-6L9 15m0-9H5a1 1 0 0 0-1 1v12a1 1 0 0 0 1 1h12a1 1 0 0 0 1-1v-4',
    back: 'm11 5-7 7 7 7m-7-7h16',
    lead: 'm3 6 5 5 4-7 4 7 5-5-2 11H5Zm3 14h12',
    cpu: 'M5 5h14v14H5Zm4 4h6v6H9ZM9 2v3m6-3v3M9 19v3m6-3v3M2 9h3m-3 6h3m14-6h3m-3 6h3',
    spark: 'M12 3c0 5-4 9-9 9 5 0 9 4 9 9 0-5 4-9 9-9-5 0-9-4-9-9Z',
    quote: 'M4 13h6v6H4v-7c0-4 2-6 5-7m5 8h6v6h-6v-7c0-4 2-6 5-7',
    bolt: 'M13 2 4 14h7l-1 8 10-13h-8Z',
    branch:
      'M6 6v12M6 14h6a6 6 0 0 0 6-6V6M3 4a3 3 0 1 0 6 0a3 3 0 1 0-6 0M15 4a3 3 0 1 0 6 0a3 3 0 1 0-6 0M3 20a3 3 0 1 0 6 0a3 3 0 1 0-6 0',
    people:
      'M3 20v-1a6 6 0 0 1 12 0v1M5 7a4 4 0 1 0 8 0a4 4 0 1 0-8 0M17 4a4 4 0 0 1 0 7m0 3a6 6 0 0 1 4 6',
    search: 'M3 10a7 7 0 1 0 14 0a7 7 0 1 0-14 0M15 15l6 6',
    close: 'M6 6l12 12M18 6 6 18',
    down: 'm6 9 6 6 6-6',
    chevron: 'm9 6 6 6-6 6',
    refresh: 'M21 5v6h-6M3 19v-6h6M20.5 11A8.5 8.5 0 0 0 5 7M3.5 13A8.5 8.5 0 0 0 19 17',
    activity: 'M2 12h5l3-8 4 16 3-8h5',
    timeline: 'M5 5h.01M5 12h.01M5 19h.01M10 5h10M10 12h10M10 19h10',
    task: 'M5 3h14a2 2 0 0 1 2 2v14a2 2 0 0 1-2 2H5a2 2 0 0 1-2-2V5a2 2 0 0 1 2-2Zm3 9 3 3 5-6',
    message: 'M5 4h14a2 2 0 0 1 2 2v10a2 2 0 0 1-2 2H9l-6 3V6a2 2 0 0 1 2-2Zm2 5h10M7 13h6',
    lock: 'M6 10h12a2 2 0 0 1 2 2v7a2 2 0 0 1-2 2H6a2 2 0 0 1-2-2v-7a2 2 0 0 1 2-2ZM8 10V7a4 4 0 0 1 8 0v3m-4 4v3',
    check: 'm4 12 5 5L20 6',
    error: 'M2 12a10 10 0 1 0 20 0a10 10 0 1 0-20 0m10-5v6m0 4h.01',
    folder: 'M3 6a2 2 0 0 1 2-2h4l3 3h7a2 2 0 0 1 2 2v9a2 2 0 0 1-2 2H5a2 2 0 0 1-2-2ZM3 10h18',
    diff: 'M3 4h18v16H3ZM12 4v16M5.5 12h4m5 0h4m-2-2v4',
    arrow: 'M4 12h15m-6-6 6 6-6 6',
    steer: 'm3 4 18 8-18 8 3-8Zm3 8h15',
    stop: 'M5 5h14v14H5Z',
    pause: 'M5 4h4v16H5zM15 4h4v16h-4z',
    resume: 'M6 4l13 8-13 8z',
    cancel: 'M2 12a10 10 0 1 0 20 0a10 10 0 1 0-20 0M5 5l14 14',
    panel: 'M3 4h18v16H3ZM14 4v16',
    clock: 'M2 12a10 10 0 1 0 20 0a10 10 0 1 0-20 0m10-6v6l4 2',
  };
  export type IconName = keyof typeof paths;
</script>

<script lang="ts">
  let { name, size = 16 }: { name: IconName; size?: number } = $props();
</script>

<svg
  width={size}
  height={size}
  viewBox="0 0 24 24"
  aria-hidden="true"
  fill="none"
  stroke="currentColor"
  stroke-width="1.8"
  stroke-linecap="round"
  stroke-linejoin="round"
>
  <path d={paths[name]} />
</svg>
