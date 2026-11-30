<script lang="ts">
  // ログの再生（xterm.js で asciicast を流す）。マーカーの位置へ移動できる
  import { onDestroy, onMount } from 'svelte';
  import { Terminal } from '@xterm/xterm';
  import { api, errorMessage, type LogEntry } from '../lib/api';
  import { type Cast, type CastEvent, formatDuration, markerLabel, outputUntil, parseCast } from '../lib/cast';

  let { entry, onClose }: { entry: LogEntry; onClose: () => void } = $props();

  let host: HTMLDivElement;
  let term: Terminal;
  let cast = $state<Cast | null>(null);
  let error = $state<string | null>(null);
  let pos = $state(0);
  let playing = $state(false);
  let speed = $state(4);
  let idx = 0;
  let raf = 0;
  let last = 0;

  const markers = $derived((cast?.events.filter((e) => e.kind === 'm') ?? []) as Extract<CastEvent, { kind: 'm' }>[]);

  function seek(t: number) {
    if (!cast) return;
    pause();
    term.reset();
    term.write(outputUntil(cast, t));
    pos = t;
    idx = cast.events.findIndex((e) => e.t > t);
    if (idx < 0) idx = cast.events.length;
  }

  function tick(now: number) {
    if (!cast || !playing) return;
    // 長い無出力は 2 秒に縮める
    const dt = Math.min(((now - last) / 1000) * speed, 2 * speed);
    last = now;
    const next = cast.events[idx];
    pos = next && next.t - pos > 2 ? Math.max(pos + dt, next.t - 2) : pos + dt;
    while (idx < cast.events.length && cast.events[idx].t <= pos) {
      const e = cast.events[idx];
      if (e.kind === 'o') term.write(e.data);
      else if (e.kind === 'r') term.resize(e.cols, e.rows);
      idx++;
    }
    if (idx >= cast.events.length) {
      playing = false;
      pos = cast.duration;
      return;
    }
    raf = requestAnimationFrame(tick);
  }

  function play() {
    if (!cast) return;
    if (idx >= cast.events.length) seek(0);
    playing = true;
    last = performance.now();
    raf = requestAnimationFrame(tick);
  }
  function pause() {
    playing = false;
    cancelAnimationFrame(raf);
  }
  function end() {
    if (cast) {
      seek(cast.duration);
    }
  }

  onMount(async () => {
    const dark = window.matchMedia('(prefers-color-scheme: dark)').matches;
    term = new Terminal({
      fontFamily: "'Cascadia Mono', Menlo, Consolas, 'Noto Sans Mono CJK JP', monospace",
      fontSize: 13,
      scrollback: 20000,
      disableStdin: true,
      theme: dark ? { background: '#191a1d', foreground: '#e3e5e8' } : { background: '#f3f4f6', foreground: '#1f2328' },
    });
    term.open(host);
    try {
      cast = parseCast(await api.logsRead(entry.id));
      if (!cast) {
        error = 'ログを読めませんでした';
        return;
      }
      term.resize(cast.width, cast.height);
      // 開いたら最後の状態を表示する
      end();
    } catch (e) {
      error = errorMessage(e);
    }
  });

  onDestroy(() => {
    cancelAnimationFrame(raf);
    term?.dispose();
  });
</script>

<div class="replay">
  <div class="bar">
    <button onclick={onClose}>← 一覧へ</button>
    <strong>{entry.target}</strong>
    <span class="muted">{new Date(entry.startedAt).toLocaleString()}</span>
    <span class="spacer"></span>
    {#if cast}
      <button onclick={() => seek(0)}>⏮</button>
      {#if playing}<button onclick={pause}>⏸</button>{:else}<button class="primary" onclick={play}>▶ 再生</button>{/if}
      <button onclick={end}>⏭</button>
      <select bind:value={speed} aria-label="速度">
        <option value={1}>1x</option>
        <option value={2}>2x</option>
        <option value={4}>4x</option>
        <option value={16}>16x</option>
      </select>
      <input type="range" min="0" max={cast.duration} step="0.1" value={pos} onchange={(e) => seek(Number(e.currentTarget.value))} aria-label="再生位置" />
      <span class="time">{formatDuration(pos)} / {formatDuration(cast.duration)}</span>
    {/if}
  </div>
  <div class="content">
    <div class="screen" bind:this={host}></div>
    <aside>
      <div class="head">マーカー</div>
      {#if error}<p class="err">{error}</p>{/if}
      {#each markers as m, i (i)}
        <button class="ghost marker" onclick={() => seek(m.t)}>
          <span class="time">{formatDuration(m.t)}</span>
          {markerLabel(m.value)}
        </button>
      {/each}
      {#if cast && markers.length === 0}<p class="muted">マーカーはありません</p>{/if}
    </aside>
  </div>
</div>

<style>
  .replay {
    flex: 1;
    display: flex;
    flex-direction: column;
    min-height: 0;
  }
  .bar {
    display: flex;
    gap: 8px;
    align-items: center;
    padding: 8px 16px;
    border-bottom: 1px solid var(--border);
  }
  .spacer {
    flex: 1;
  }
  .time {
    font-variant-numeric: tabular-nums;
    font-size: 12px;
    color: var(--muted);
  }
  .content {
    flex: 1;
    display: flex;
    min-height: 0;
  }
  .screen {
    flex: 1;
    overflow: auto;
    padding: 8px;
    background: var(--term-bg);
  }
  aside {
    width: 260px;
    border-left: 1px solid var(--border);
    overflow: auto;
    padding: 8px;
  }
  .head {
    font-weight: 600;
    margin-bottom: 6px;
  }
  .marker {
    display: flex;
    gap: 8px;
    width: 100%;
    text-align: left;
  }
  .err {
    color: var(--danger);
  }
</style>
