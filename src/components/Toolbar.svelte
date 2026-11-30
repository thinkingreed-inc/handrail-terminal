<script lang="ts">
  import { store } from '../lib/store.svelte';
  import NewTerminalMenu from './NewTerminalMenu.svelte';

  let { onTogglePanel, panelCollapsed }: { onTogglePanel: () => void; panelCollapsed: boolean } = $props();

  const queueLabel = $derived.by(() => {
    const q = store.queue;
    if (q.failed > 0) return { text: `送信失敗 ${q.failed}`, kind: 'danger' };
    if (q.pending === 0) return null;
    const why: Record<string, string> = {
      network: '接続できません',
      ip_forbidden: 'この場所からは送れません',
      not_logged_in: '未承認',
      not_configured: '本体が未設定',
      disabled: '本体で無効',
      rate_limited: '混雑',
      server: '本体のエラー',
    };
    return { text: `未送信 ${q.pending}${q.blocked ? `（${why[q.blocked] ?? q.blocked}）` : ''}`, kind: q.blocked ? 'warn' : '' };
  });
</script>

<div class="toolbar">
  <button class="ghost" title={panelCollapsed ? '手順パネルを開く' : '手順パネルを閉じる'} onclick={onTogglePanel}>☰</button>
  <button onclick={() => (store.pickerOpen = true)} disabled={store.recording !== 'off' && !!store.procedure}>手順を開く</button>
  <NewTerminalMenu />
  {#if store.recording === 'off'}
    <button class="rec" onclick={() => store.startRecording()} title="記録開始（{navigator.userAgent.includes('Mac') ? '⌘' : 'Ctrl'}+Shift+R）">● 記録開始</button>
  {/if}
  <span class="spacer"></span>
  {#if queueLabel}
    <button class="badge {queueLabel.kind}" title={store.queue.message ?? ''} onclick={() => (store.view = 'settings')}>{queueLabel.text}</button>
  {/if}
  {#if store.auth?.loggedIn}
    <span class="badge ok" title={store.auth.origin}>{store.auth.user?.name ?? store.auth.user?.username} / {store.auth.device?.name}</span>
  {:else}
    <button class="badge warn" onclick={() => (store.view = 'settings')}>本体に未承認</button>
  {/if}
  <button onclick={() => (store.view = 'logs')}>ログ一覧</button>
  <button onclick={() => (store.view = 'settings')}>設定</button>
</div>

<style>
  .toolbar {
    display: flex;
    align-items: center;
    gap: 8px;
    padding: 6px 10px;
    background: var(--panel);
    border-bottom: 1px solid var(--border);
    flex: none;
  }
  .spacer {
    flex: 1;
  }
  .rec {
    color: var(--rec);
    border-color: var(--rec);
    font-weight: 600;
  }
  button.badge {
    padding: 0 8px;
    line-height: 20px;
    background: transparent;
  }
</style>
