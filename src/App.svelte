<script lang="ts">
  import { applyAppPalette } from './lib/terminalThemes';
  import { onMount } from 'svelte';
  import { store } from './lib/store.svelte';
  import RecordingBar from './components/RecordingBar.svelte';
  import Toolbar from './components/Toolbar.svelte';
  import ProcedurePanel from './components/ProcedurePanel.svelte';
  import TerminalArea from './components/TerminalArea.svelte';
  import ProcedurePicker from './components/ProcedurePicker.svelte';
  import LogList from './components/LogList.svelte';
  import SettingsView from './components/SettingsView.svelte';
  import Dialog from './components/Dialog.svelte';
  import CompleteDialog from './components/CompleteDialog.svelte';
  import Toasts from './components/Toasts.svelte';
  import { isMac } from './lib/store.svelte';

  let panelWidth = $state(420);
  let panelCollapsed = $state(false);
  let dragging = false;

  try {
    const w = Number(localStorage.getItem('panelWidth'));
    if (w >= 240 && w <= 900) panelWidth = w;
  } catch {
    // 保存できない環境では既定の幅
  }

  function startDrag(e: PointerEvent) {
    dragging = true;
    (e.target as HTMLElement).setPointerCapture(e.pointerId);
  }
  function onDrag(e: PointerEvent) {
    if (!dragging) return;
    panelWidth = Math.min(900, Math.max(240, e.clientX));
  }
  function endDrag() {
    dragging = false;
    try {
      localStorage.setItem('panelWidth', String(panelWidth));
    } catch {
      // 無視
    }
  }

  function onKey(e: KeyboardEvent) {
    const mod = isMac ? e.metaKey : e.ctrlKey;
    if (mod && e.shiftKey && e.key.toLowerCase() === 'r') {
      e.preventDefault();
      if (store.recording === 'off') void store.startRecording();
      else void store.stopRecording();
    }
  }

  // 配色はアプリ全体に当てる（設定画面で選んでいる途中のものも見せる）
  $effect(() => {
    applyAppPalette(store.terminalTheme);
  });

  onMount(() => {
    const media = window.matchMedia('(prefers-color-scheme: dark)');
    const sync = () => (store.systemDark = media.matches);
    sync();
    media.addEventListener('change', sync);
    void store.init();
    return () => media.removeEventListener('change', sync);
  });
</script>

<svelte:window onkeydown={onKey} />

<div class="app">
  <RecordingBar />
  <Toolbar onTogglePanel={() => (panelCollapsed = !panelCollapsed)} {panelCollapsed} />
  {#if store.clientTooOld}
    <div class="notice">
      このバージョン（{store.appVersion}）は本体に受け付けられません。{store.clientTooOld} 以上に更新してください（作業記録の送信は止まっています。ローカルの記録は続きます）。
      <button onclick={() => store.checkForUpdate(true)}>アップデートを確認</button>
    </div>
  {/if}
  <main>
    {#if !panelCollapsed}
      <aside style:width="{panelWidth}px">
        <ProcedurePanel />
      </aside>
      <div class="splitter" role="separator" aria-orientation="vertical" onpointerdown={startDrag} onpointermove={onDrag} onpointerup={endDrag}></div>
    {/if}
    <section class="terms">
      <TerminalArea />
    </section>
  </main>
</div>

{#if store.pickerOpen}
  <ProcedurePicker />
{/if}
{#if store.view === 'logs'}
  <LogList />
{/if}
{#if store.view === 'settings'}
  <SettingsView />
{/if}
{#if store.complete}
  <CompleteDialog />
{/if}
{#if store.dialog}
  <Dialog />
{/if}
<Toasts />

<style>
  .app {
    display: flex;
    flex-direction: column;
    height: 100%;
  }
  main {
    flex: 1;
    display: flex;
    min-height: 0;
  }
  aside {
    flex: none;
    background: var(--panel);
    border-right: 1px solid var(--border);
    min-width: 240px;
    display: flex;
    flex-direction: column;
    min-height: 0;
  }
  .splitter {
    width: 5px;
    margin-left: -3px;
    cursor: col-resize;
    z-index: 2;
  }
  .splitter:hover {
    background: var(--accent);
  }
  .terms {
    flex: 1;
    min-width: 0;
    display: flex;
    flex-direction: column;
  }
  .notice {
    background: var(--warn);
    color: #fff;
    padding: 6px 12px;
    display: flex;
    gap: 12px;
    align-items: center;
  }
</style>
