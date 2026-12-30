<script module lang="ts">
  // A consistent stroke grid keeps the interface legible without network assets.
  const paths = {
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
