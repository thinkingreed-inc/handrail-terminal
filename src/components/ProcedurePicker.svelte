<script lang="ts">
  import { onMount } from 'svelte';
  import { api, errorMessage, type ProcedureSummary } from '../lib/api';
  import { store } from '../lib/store.svelte';

  let q = $state('');
  let items = $state<ProcedureSummary[]>([]);
  let loading = $state(false);
  let error = $state<string | null>(null);
  let timer: ReturnType<typeof setTimeout> | undefined;

  async function load() {
    loading = true;
    error = null;
    try {
      items = (await api.listProcedures(q)).procedures;
    } catch (e) {
      error = errorMessage(e);
      items = [];
    } finally {
      loading = false;
    }
  }

  function onInput() {
    clearTimeout(timer);
    timer = setTimeout(load, 300);
  }

  onMount(load);
</script>

<div class="modal-backdrop" role="presentation" onclick={(e) => e.target === e.currentTarget && (store.pickerOpen = false)}>
  <div class="modal" role="dialog" aria-label="手順を開く">
    <header>手順を開く</header>
    <div class="body">
      <!-- svelte-ignore a11y_autofocus -->
      <input class="search" placeholder="タイトルで検索" bind:value={q} oninput={onInput} autofocus />
      <p class="muted small">レビュー済み・作業中の手順だけが表示されます。</p>
      {#if error}
        <p class="error">{error}</p>
        {#if !store.auth?.loggedIn}
          <button class="primary" onclick={() => { store.pickerOpen = false; store.view = 'settings'; }}>設定を開いて承認する</button>
        {/if}
      {:else if loading && items.length === 0}
        <p class="muted">読み込んでいます…</p>
      {:else if items.length === 0}
        <p class="muted">該当する手順がありません。</p>
      {:else}
        <ul>
          {#each items as p (p.id)}
            <li>
              <button class="item" onclick={() => store.openProcedure(p.id)}>
                <span class="t">{p.title}</span>
                <span class="badge" class:ok={p.status === 'IN_PROGRESS'}>{p.status === 'IN_PROGRESS' ? '作業中' : 'レビュー済み'}</span>
                <span class="muted small">{p.executionDate ? new Date(p.executionDate).toLocaleDateString() : ''} {p.authorName ?? ''}</span>
              </button>
            </li>
          {/each}
        </ul>
      {/if}
    </div>
    <footer>
      <button onclick={() => (store.pickerOpen = false)}>閉じる</button>
    </footer>
  </div>
</div>

<style>
  .search {
    width: 100%;
  }
  .small {
    font-size: 12px;
  }
  .error {
    color: var(--danger);
  }
  ul {
    list-style: none;
    padding: 0;
    margin: 0;
  }
  .item {
    display: flex;
    gap: 8px;
    align-items: center;
    width: 100%;
    text-align: left;
    background: transparent;
    border: none;
    border-radius: 6px;
    padding: 8px;
  }
  .item:hover {
    background: var(--panel-2);
  }
  .t {
    flex: 1;
    min-width: 0;
    overflow: hidden;
    text-overflow: ellipsis;
    font-weight: 600;
  }
</style>
