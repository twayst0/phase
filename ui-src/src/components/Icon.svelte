<script lang="ts">
  // 20×20 line icons, 1.6 px strokes, round caps (drawn in currentColor).
  let { name, size = 18 }: { name: string; size?: number } = $props();
  const P: Record<string, string> = {
    up: 'M10 15.5V4.8M5.2 9.4 10 4.6l4.8 4.8',
    check: 'M4.6 10.4l3.5 3.4 7.3-7.6',
    x: 'M5.5 5.5l9 9M14.5 5.5l-9 9',
    chev: 'M6 8l4 4 4-4',
    chevup: 'M6 12l4-4 4 4',
    gear: 'M10 7.3a2.7 2.7 0 1 0 0 5.4 2.7 2.7 0 0 0 0-5.4zM10 2.8v1.8M10 15.4v1.8M17.2 10h-1.8M4.6 10H2.8M15.1 4.9l-1.3 1.3M6.2 13.8l-1.3 1.3M15.1 15.1l-1.3-1.3M6.2 6.2 4.9 4.9',
    click: 'M8 3.4v3M3.4 8h3M4.8 4.8l2 2M9.2 9.2l6.3 2.6-2.7 1 -1 2.7z',
    type: 'M6.5 5h7M10 5v10M7.8 15h4.4',
    key: 'M3.5 6.5h13v7h-13zM7 10h6',
    scroll: 'M6.5 8 10 4.5 13.5 8M6.5 12 10 15.5l3.5-3.5',
    drag: 'M10 3.5v13M3.5 10h13M8 5.5l2-2 2 2M8 14.5l2 2 2-2M5.5 8l-2 2 2 2M14.5 8l2 2-2 2',
    app: 'M3.5 5h13v10.5h-13zM3.5 8h13',
    wait: 'M10 5.2V10l3 2M10 16.5a6.5 6.5 0 1 0 0-13 6.5 6.5 0 0 0 0 13z',
    spark: 'M10 3.5c.5 3.4 3.1 6 6.5 6.5-3.4.5-6 3.1-6.5 6.5-.5-3.4-3.1-6-6.5-6.5 3.4-.5 6-3.1 6.5-6.5z',
    clip: 'M7 4.5h6v2H7zM6 5.5H4.5v11h11v-11H14',
    plug: 'M7 3.5v4M13 3.5v4M5.5 7.5h9v2.5a4.5 4.5 0 0 1-9 0zM10 14.5v2.5',
    download: 'M10 3.8v9M6 9l4 4 4-4M4.5 16.2h11',
    mic: 'M10 3.4a2.6 2.6 0 0 0-2.6 2.6v4a2.6 2.6 0 0 0 5.2 0V6A2.6 2.6 0 0 0 10 3.4zM5.4 9.6a4.6 4.6 0 0 0 9.2 0M10 14.2v2.4',
    speaker: 'M4 8h2.4L10 4.8v10.4L6.4 12H4zM12.7 7.8a3.2 3.2 0 0 1 0 4.4M14.9 5.7a6.2 6.2 0 0 1 0 8.6',
    play: 'M7 5.2v9.6l7.6-4.8z',
    info: 'M10 9.2v4.6M10 6.4v.2M10 16.6a6.6 6.6 0 1 0 0-13.2 6.6 6.6 0 0 0 0 13.2z',
    warn: 'M10 4.2 17 16H3zM10 8.6v3.4M10 14v.1',
    shield: 'M10 3.2 15.8 5.4v4.2c0 3.5-2.5 6.1-5.8 7.2-3.3-1.1-5.8-3.7-5.8-7.2V5.4z',
    refresh: 'M15.6 8.2A5.9 5.9 0 0 0 4.9 6.9M4.4 11.8a5.9 5.9 0 0 0 10.7 1.3M4.6 3.9v3.2h3.2M15.4 16.1v-3.2h-3.2',
    sliders: 'M3.8 6.2h7.4M14.6 6.2h1.6M3.8 13.8h1.8M9 13.8h7.2M12.9 4.4v3.6M7.3 12v3.6',
    eye: 'M2.8 10S5.4 5 10 5s7.2 5 7.2 5-2.6 5-7.2 5-7.2-5-7.2-5zM10 12.2a2.2 2.2 0 1 0 0-4.4 2.2 2.2 0 0 0 0 4.4z',
    bolt: 'M11.2 2.8 5.2 11h4.4l-.8 6.2 6-8.2h-4.4z',
    bot: 'M6 7.5h8a2 2 0 0 1 2 2v4a2 2 0 0 1-2 2H6a2 2 0 0 1-2-2v-4a2 2 0 0 1 2-2zM10 4.2v3.3M7.8 11.3v.2M12.2 11.3v.2',
    term: 'M3.5 4.8h13v10.4h-13zM6.6 8.6l2 1.6-2 1.6M10.6 12.2h3',
    gauge: 'M4 13.8a6.2 6.2 0 1 1 12 0M10 13.6l3-4.2',
    note: 'M5 3.8h7.2L15.4 7v9.2H5zM12 3.8V7.2h3.4M7.6 10.2h5M7.6 13h3.4',
    trash: 'M4.4 6.2h11.2M8 6V4.2h4V6M5.8 6.2l.7 10h7l.7-10M8.6 9v4.4M11.4 9v4.4',
    camera: 'M3.4 7.4a1.4 1.4 0 0 1 1.4-1.4h1.9l1.1-1.8h4.4l1.1 1.8h1.9a1.4 1.4 0 0 1 1.4 1.4v6.6a1.4 1.4 0 0 1-1.4 1.4H4.8a1.4 1.4 0 0 1-1.4-1.4zM10 13a2.6 2.6 0 1 0 0-5.2 2.6 2.6 0 0 0 0 5.2z',
    think: 'M6.6 12.6a3.6 3.6 0 0 1 .2-7.2 3.9 3.9 0 0 1 7.1 1.1 3.1 3.1 0 0 1-.5 6.1zM7.4 15.3v.1M5.6 17.1v.1',

  };
  const ICON: Record<string, string> = {
    click: 'click', double_click: 'click', right_click: 'click', move: 'click', hover: 'click', drag: 'drag', type: 'type',
    key: 'key', scroll: 'scroll', wait: 'wait', focus: 'app', launch: 'app', window: 'app', clipboard: 'clip', highlight: 'spark',
    look: 'eye', session: 'bolt', ask: 'info', answer: 'info', done: 'check', draw: 'spark', capture: 'camera', rest: 'mic',
  };
  let d = $derived(P[name] ?? P[ICON[name] ?? 'spark']);
</script>

<svg class="ic" width={size} height={size} viewBox="0 0 20 20" aria-hidden="true"><path d={d} /></svg>

<style>
  .ic { display: block; flex: none; fill: none; stroke: currentColor; stroke-width: 1.6; stroke-linecap: round; stroke-linejoin: round; }
</style>
