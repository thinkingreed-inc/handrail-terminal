<script lang="ts">
  // 記録中は赤、一時停止中は黄のバーを最上部に出す（仕様書 §6.2）。非表示にはできない
  import { onDestroy } from 'svelte';
  import { store } from '../lib/store.svelte';

  let now = $state(Date.now());
  const timer = setInterval(() => (now = Date.now()), 1000);
  onDestroy(() => clearInterval(timer));

  const elapsed = $derived.by(() => {
    if (!store.recordingStartedAt) return '00:00:00';
    const s = Math.max(0, Math.floor((now - store.recordingStartedAt) / 1000));
    const pad = (n: number) => String(n).padStart(2, '0');
    return `${pad(Math.floor(s / 3600))}:${pad(Math.floor((s % 3600) / 60))}:${pad(s % 60)}`;
  });
  const targets = $derived(store.terms.filter((t) => t.clientSessionId).length);
</script>

{#if store.recording !== 'off'}
  <div class="bar" class:paused={store.recording === 'paused'} role="status" aria-live="polite">
    <span class="dot"></span>
    <strong>{store.recording === 'paused' ? '一時停止中' : '記録中'}</strong>
    <span class="title">手順: {store.procedure?.title ?? ''}</span>
    <span class="time">{elapsed}</span>
    <span class="meta">対象の端末 {targets}</span>
    {#if store.queue.pending > 0}
      <span class="meta">未送信 {store.queue.pending}{store.queue.blocked ? '（接続待ち）' : ''}</span>
    {/if}
    <span class="spacer"></span>
    {#if store.recording === 'on'}
      <button onclick={() => store.pauseRecording()}>一時停止</button>
    {:else}
      <button onclick={() => store.resumeRecording()}>再開</button>
    {/if}
    <button onclick={() => store.stopRecording()}>記録終了</button>
  </div>
{/if}

<style>
  .bar {
    display: flex;
    align-items: center;
    gap: 12px;
    height: 30px;
    padding: 0 12px;
    background: var(--rec);
    color: #fff;
    flex: none;
  }
  .bar.paused {
    background: var(--pause);
  }
  .dot {
    width: 10px;
    height: 10px;
    border-radius: 50%;
    background: #fff;
    animation: blink 1.2s infinite;
  }
  .paused .dot {
    animation: none;
  }
  @keyframes blink {
    50% {
      opacity: 0.2;
    }
  }
  .title {
    overflow: hidden;
    text-overflow: ellipsis;
    white-space: nowrap;
    max-width: 40vw;
  }
  .time {
    font-variant-numeric: tabular-nums;
  }
  .meta {
    opacity: 0.9;
    font-size: 12px;
  }
  .spacer {
    flex: 1;
  }
  button {
    background: rgba(255, 255, 255, 0.15);
    border-color: rgba(255, 255, 255, 0.5);
    color: #fff;
    padding: 1px 10px;
  }
</style>
