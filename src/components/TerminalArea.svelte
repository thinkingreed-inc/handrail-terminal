<script lang="ts">
  import { store } from '../lib/store.svelte';
  import TerminalView from './TerminalView.svelte';
</script>

<div class="area">
  <div class="tabs" role="tablist">
    {#each store.terms as t (t.key)}
      <div class="tab" class:active={t.key === store.activeKey} class:exited={t.exited} role="tab" tabindex="0" aria-selected={t.key === store.activeKey}
        onclick={() => (store.activeKey = t.key)} onkeydown={(e) => e.key === 'Enter' && (store.activeKey = t.key)}>
        {#if t.clientSessionId && store.recording !== 'off'}<span class="rec" title="記録の対象">●</span>{/if}
        <span class="name" title="{t.title}{t.integration ? '（コマンドを自動で区切ります）' : '（コマンドの区切りは手動）'}">{t.title}</span>
        {#if store.recording !== 'off' && !t.exited}
          <label class="excl" title="この端末を記録の対象から外す">
            <input type="checkbox" checked={t.excluded} onclick={(e) => e.stopPropagation()} onchange={(e) => store.setExcluded(t, e.currentTarget.checked)} />対象外
          </label>
        {/if}
        <button class="ghost close" title="閉じる" onclick={(e) => { e.stopPropagation(); void store.closeTerminal(t.key); }}>×</button>
      </div>
    {/each}
  </div>
  <div class="views" style:background={store.terms.length ? store.terminalTheme.theme.background : null}>
    {#each store.terms as t (t.key)}
      <TerminalView term={t} active={t.key === store.activeKey} />
    {/each}
    {#if store.terms.length === 0}
      <div class="empty">
        <p>「＋ 新しい端末」から PowerShell・WSL・SSH の接続先を選んでください。</p>
        <div class="quick">
          {#each store.shells.slice(0, 4) as s (s.id)}
            <button onclick={() => store.openTerminal({ type: 'shell', shellId: s.id })}>{s.name}</button>
          {/each}
        </div>
      </div>
    {/if}
  </div>
</div>

<style>
  .area {
    display: flex;
    flex-direction: column;
    height: 100%;
    min-height: 0;
  }
  .tabs {
    display: flex;
    gap: 2px;
    padding: 4px 6px 0;
    background: var(--panel-2);
    border-bottom: 1px solid var(--border);
    overflow-x: auto;
    flex: none;
  }
  .tab {
    display: flex;
    align-items: center;
    gap: 6px;
    padding: 4px 6px 4px 10px;
    border: 1px solid transparent;
    border-bottom: none;
    border-radius: 6px 6px 0 0;
    cursor: pointer;
    max-width: 280px;
    white-space: nowrap;
  }
  .tab.active {
    background: var(--term-bg);
    border-color: var(--border);
  }
  .tab.exited .name {
    color: var(--muted);
    text-decoration: line-through;
  }
  .name {
    overflow: hidden;
    text-overflow: ellipsis;
  }
  .rec {
    color: var(--rec);
  }
  .excl {
    font-size: 11px;
    color: var(--muted);
    display: flex;
    align-items: center;
    gap: 2px;
  }
  .close {
    padding: 0 4px;
  }
  .views {
    flex: 1;
    position: relative;
    min-height: 0;
    background: var(--term-bg);
  }
  .empty {
    padding: 32px;
    text-align: center;
    color: var(--muted);
  }
  .quick {
    display: flex;
    gap: 8px;
    justify-content: center;
    flex-wrap: wrap;
  }
</style>
