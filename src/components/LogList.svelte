<script lang="ts">
  // ログ一覧（仕様書 §7.5）: 絞り込み・全文検索・再生・削除
  import { onDestroy, onMount } from 'svelte';
  import { listen, type UnlistenFn } from '@tauri-apps/api/event';
  import { revealItemInDir } from '@tauri-apps/plugin-opener';
  import { api, errorMessage, type LogEntry } from '../lib/api';
  import { formatBytes } from '../lib/procedure';
  import { store } from '../lib/store.svelte';
  import ReplayView from './ReplayView.svelte';

  let logs = $state<LogEntry[]>([]);
  let filter = $state('');
  let fullText = $state('');
  let fullTextHits = $state<string[] | null>(null);
  let searching = $state(false);
  let selected = $state<Record<string, boolean>>({});
  let replay = $state<LogEntry | null>(null);
  let usage = $state<{ totalBytes: number; warnBytes: number; dir: string } | null>(null);
  let unlisten: UnlistenFn | undefined;

  async function load() {
    logs = await api.logsList();
    usage = await api.logsUsage();
    const ids = new Set(logs.map((l) => l.id));
    for (const k of Object.keys(selected)) if (!ids.has(k)) delete selected[k];
  }

  const shown = $derived.by(() => {
    const f = filter.trim().toLowerCase();
    return logs.filter((l) => {
      if (fullTextHits && !fullTextHits.includes(l.id)) return false;
      if (!f) return true;
      return [l.target, l.kind, l.procedureTitle ?? '', l.note ?? ''].some((x) => x.toLowerCase().includes(f));
    });
  });
  const selectedIds = $derived(Object.keys(selected).filter((k) => selected[k]));
  const allSelected = $derived(shown.length > 0 && shown.every((l) => selected[l.id]));

  async function runFullText() {
    if (!fullText.trim()) {
      fullTextHits = null;
      return;
    }
    searching = true;
    try {
      fullTextHits = await api.logsSearch(fullText);
    } finally {
      searching = false;
    }
  }

  function toggleAll() {
    const v = !allSelected;
    for (const l of shown) if (l.status === 'closed') selected[l.id] = v;
  }

  async function remove() {
    const targets = logs.filter((l) => selectedIds.includes(l.id));
    if (targets.length === 0) return;
    if (targets.some((l) => l.status === 'open')) {
      store.toast('書き込み中（端末が開いている）のログは削除できません', 'error');
      return;
    }
    const size = targets.reduce((a, l) => a + l.sizeBytes, 0);
    const recorded = targets.filter((l) => l.recorded && !l.uploaded).length;
    const warn = recorded > 0 ? `\n\n⚠ うち ${recorded} 件は本体に記録した作業のログです。本体には全文ログを送っていません。削除すると、作業の全文は残りません。` : '';
    const v = await store.ask('ログの削除', `${targets.length} 件（${formatBytes(size)}）を削除します。削除したファイルはごみ箱に移ります。${warn}`, [
      { label: 'キャンセル', value: 'cancel' },
      { label: '削除する', value: 'delete', kind: 'danger' },
    ]);
    if (v !== 'delete') return;
    try {
      const n = await api.logsDelete(targets.map((l) => l.id));
      store.toast(`${n} 件のログを削除しました`, 'success');
      selected = {};
      await load();
    } catch (e) {
      store.toast(errorMessage(e), 'error');
    }
  }

  async function reveal(l: LogEntry) {
    try {
      await revealItemInDir(await api.logsPath(l.id));
    } catch (e) {
      store.toast(errorMessage(e), 'error');
    }
  }

  async function editNote(l: LogEntry) {
    const note = prompt('メモ', l.note ?? '');
    if (note === null) return;
    await api.logsSetNote(l.id, note);
    await load();
  }

  function when(ms: number) {
    return new Date(ms).toLocaleString();
  }
  function dur(l: LogEntry) {
    if (!l.endedAt) return '書き込み中';
    const m = Math.round((l.endedAt - l.startedAt) / 60000);
    return m < 1 ? '1 分未満' : `${m} 分`;
  }

  onMount(async () => {
    await load();
    unlisten = await listen('logs-changed', () => void load());
  });
  onDestroy(() => unlisten?.());
</script>

<div class="modal-backdrop" role="presentation">
  <div class="modal full" role="dialog" aria-label="ログ一覧">
    <header>
      ログ一覧
      {#if usage}<span class="muted small">合計 {formatBytes(usage.totalBytes)}{usage.warnBytes > 0 && usage.totalBytes > usage.warnBytes ? '（上限の目安を超えています）' : ''} — {usage.dir}</span>{/if}
    </header>
    {#if replay}
      <ReplayView entry={replay} onClose={() => (replay = null)} />
    {:else}
      <div class="filters">
        <input placeholder="接続先・手順・メモで絞り込み" bind:value={filter} />
        <form onsubmit={(e) => { e.preventDefault(); void runFullText(); }}>
          <input placeholder="出力の全文検索" bind:value={fullText} />
          <button type="submit" disabled={searching}>{searching ? '検索中…' : '検索'}</button>
          {#if fullTextHits}<button type="button" onclick={() => { fullText = ''; fullTextHits = null; }}>解除（{fullTextHits.length} 件）</button>{/if}
        </form>
        <span class="spacer"></span>
        <button class="danger" disabled={selectedIds.length === 0} onclick={remove}>選択した {selectedIds.length} 件を削除</button>
      </div>
      <div class="table">
        <table>
          <thead>
            <tr>
              <th><input type="checkbox" checked={allSelected} onchange={toggleAll} aria-label="すべて選択" /></th>
              <th>開始</th>
              <th>接続先</th>
              <th>時間</th>
              <th>手順</th>
              <th>サイズ</th>
              <th>状態</th>
              <th></th>
            </tr>
          </thead>
          <tbody>
            {#each shown as l (l.id)}
              <tr>
                <td><input type="checkbox" bind:checked={selected[l.id]} disabled={l.status === 'open'} aria-label="選択" /></td>
                <td class="nowrap">{when(l.startedAt)}</td>
                <td><span class="badge">{l.kind}</span> {l.target}{#if l.note}<div class="muted small">{l.note}</div>{/if}</td>
                <td class="nowrap">{dur(l)}</td>
                <td>{l.procedureTitle ?? ''}</td>
                <td class="nowrap">{formatBytes(l.sizeBytes)}</td>
                <td class="nowrap">
                  {#if l.status === 'open'}<span class="badge ok">書き込み中</span>{/if}
                  {#if l.recorded}<span class="badge danger">記録</span>{/if}
                  {#if l.uploaded}<span class="badge ok">送信済み</span>{/if}
                  {#if l.abnormal}<span class="badge warn">異常終了</span>{/if}
                </td>
                <td class="nowrap">
                  <button onclick={() => (replay = l)}>再生</button>
                  <button class="ghost" onclick={() => editNote(l)}>メモ</button>
                  <button class="ghost" onclick={() => reveal(l)}>場所</button>
                </td>
              </tr>
            {/each}
            {#if shown.length === 0}
              <tr><td colspan="8" class="muted center">ログがありません</td></tr>
            {/if}
          </tbody>
        </table>
      </div>
    {/if}
    <footer>
      <button onclick={() => (store.view = 'main')}>閉じる</button>
    </footer>
  </div>
</div>

<style>
  .full {
    width: calc(100vw - 48px);
    height: calc(100vh - 48px);
  }
  .small {
    font-size: 12px;
    font-weight: normal;
    margin-left: 8px;
  }
  .filters {
    display: flex;
    gap: 8px;
    padding: 10px 16px;
    align-items: center;
    flex-wrap: wrap;
  }
  .filters form {
    display: flex;
    gap: 6px;
  }
  .spacer {
    flex: 1;
  }
  .table {
    flex: 1;
    overflow: auto;
    padding: 0 16px;
  }
  table {
    width: 100%;
    border-collapse: collapse;
  }
  th,
  td {
    text-align: left;
    padding: 6px 8px;
    border-bottom: 1px solid var(--border);
    vertical-align: top;
  }
  th {
    position: sticky;
    top: 0;
    background: var(--panel);
    font-weight: 600;
  }
  .nowrap {
    white-space: nowrap;
  }
  .center {
    text-align: center;
    padding: 24px;
  }
</style>
