<script lang="ts">
  // 新しい端末: ローカルのシェル（WSL を含む）と、.ssh/config の接続先（仕様書 §8.2）
  import { store } from '../lib/store.svelte';
  import type { SshEntry, Target } from '../lib/api';
  import { api } from '../lib/api';

  let open = $state(false);
  let direct = $state('');
  let directSource = $state('');

  const groups = $derived.by(() => {
    const m = new Map<string, { label: string; hosts: SshEntry[] }>();
    for (const h of store.sshHosts) {
      if (!m.has(h.source)) m.set(h.source, { label: h.sourceLabel, hosts: [] });
      m.get(h.source)?.hosts.push(h);
    }
    return [...m.entries()];
  });
  const pinned = $derived(store.settings?.pinnedHosts ?? []);
  const pinnedHosts = $derived(store.sshHosts.filter((h) => pinned.includes(`${h.source}|${h.alias}`)));
  const sources = $derived(groups.map(([s, g]) => ({ value: s, label: g.label })));

  function toggle() {
    open = !open;
    if (open) {
      void store.loadSshHosts();
      if (!directSource) directSource = navigator.userAgent.includes('Windows') ? 'windows' : 'local';
    }
  }

  function launch(t: Target) {
    open = false;
    void store.openTerminal(t);
  }

  function describe(h: SshEntry) {
    const host = h.hostName ?? h.alias;
    const user = h.user ? `${h.user}@` : '';
    const port = h.port ? `:${h.port}` : '';
    return `${user}${host}${port}${h.proxyJump ? ` via ${h.proxyJump}` : ''}`;
  }

  async function togglePin(h: SshEntry, e: Event) {
    e.stopPropagation();
    if (!store.settings) return;
    const key = `${h.source}|${h.alias}`;
    const s = $state.snapshot(store.settings);
    s.pinnedHosts = s.pinnedHosts.includes(key) ? s.pinnedHosts.filter((x) => x !== key) : [...s.pinnedHosts, key];
    store.settings = await api.setSettings(s);
  }

  function connectDirect() {
    const host = direct.trim();
    if (!host) return;
    launch({ type: 'ssh', source: directSource, host });
    direct = '';
  }
</script>

<div class="wrap">
  <button onclick={toggle} aria-expanded={open}>＋ 新しい端末 ▾</button>
  {#if open}
    <div class="backdrop" role="presentation" onclick={() => (open = false)}></div>
    <div class="menu" role="menu">
      <div class="section">シェル</div>
      {#each store.shells as s (s.id)}
        <button class="item" role="menuitem" onclick={() => launch({ type: 'shell', shellId: s.id })}>
          {s.name}
          {#if s.integration === 'none'}<span class="muted small">（コマンドの区切りは手動）</span>{/if}
        </button>
      {/each}
      {#if pinnedHosts.length > 0}
        <div class="section">ピン留め</div>
        {#each pinnedHosts as h (h.source + h.alias)}
          <button class="item" role="menuitem" onclick={() => launch({ type: 'ssh', source: h.source, host: h.alias })}>
            ★ {h.alias} <span class="muted small">{describe(h)} — {h.sourceLabel}</span>
          </button>
        {/each}
      {/if}
      {#each groups as [source, g] (source)}
        <div class="section">SSH（{g.label}）</div>
        {#each g.hosts as h (h.alias)}
          <div class="row">
            <button class="item" role="menuitem" onclick={() => launch({ type: 'ssh', source, host: h.alias })}>
              {h.alias} <span class="muted small">{describe(h)}</span>
            </button>
            <button class="ghost pin" title="ピン留め" onclick={(e) => togglePin(h, e)}>{pinned.includes(`${source}|${h.alias}`) ? '★' : '☆'}</button>
          </div>
        {/each}
      {/each}
      {#if store.sshLoading}
        <div class="muted pad">.ssh/config を読み込んでいます…</div>
      {:else if groups.length === 0}
        <div class="muted pad">.ssh/config に接続先がありません</div>
      {/if}
      <div class="section">SSH（ホストを直接入力）</div>
      <form class="direct" onsubmit={(e) => { e.preventDefault(); connectDirect(); }}>
        <input placeholder="user@host" bind:value={direct} />
        {#if sources.length > 1 || navigator.userAgent.includes('Windows')}
          <select bind:value={directSource}>
            {#if navigator.userAgent.includes('Windows')}
              <option value="windows">Windows の ssh</option>
              {#each store.shells.filter((s) => s.distro) as s (s.id)}
                <option value="wsl:{s.distro}">WSL: {s.distro} の ssh</option>
              {/each}
            {:else}
              <option value="local">ssh</option>
            {/if}
          </select>
        {/if}
        <button type="submit" class="primary" disabled={!direct.trim()}>接続</button>
      </form>
    </div>
  {/if}
</div>

<style>
  .wrap {
    position: relative;
  }
  .backdrop {
    position: fixed;
    inset: 0;
    z-index: 20;
  }
  .menu {
    position: absolute;
    top: calc(100% + 4px);
    left: 0;
    z-index: 21;
    background: var(--panel);
    border: 1px solid var(--border);
    border-radius: 8px;
    box-shadow: var(--shadow);
    width: 420px;
    max-height: 70vh;
    overflow: auto;
    padding: 6px;
  }
  .section {
    font-size: 11px;
    color: var(--muted);
    padding: 8px 8px 2px;
  }
  .row {
    display: flex;
  }
  .item {
    display: block;
    width: 100%;
    text-align: left;
    background: transparent;
    border: none;
    padding: 5px 8px;
    border-radius: 4px;
    overflow: hidden;
    text-overflow: ellipsis;
  }
  .item:hover {
    background: var(--panel-2);
  }
  .pin {
    flex: none;
  }
  .small {
    font-size: 11px;
  }
  .pad {
    padding: 6px 8px;
  }
  .direct {
    display: flex;
    gap: 6px;
    padding: 4px 8px 8px;
  }
  .direct input {
    flex: 1;
    min-width: 0;
  }
</style>
