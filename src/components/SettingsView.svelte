<script lang="ts">
  import { onDestroy } from 'svelte';
  import { api, type Settings } from '../lib/api';
  import { store } from '../lib/store.svelte';
  import { DEFAULT_THEME, AUTO_THEME, resolveTerminalTheme, TERMINAL_THEMES } from '../lib/terminalThemes';

  // svelte-ignore state_referenced_locally
  let s = $state<Settings>(structuredClone($state.snapshot(store.settings) as Settings));
  // svelte-ignore state_referenced_locally
  let patterns = $state(s.maskPatterns.join('\n'));
  let saving = $state(false);

  async function save() {
    saving = true;
    const next = { ...$state.snapshot(s), maskPatterns: patterns.split('\n').map((x) => x.trim()).filter(Boolean) } as Settings;
    const ok = await store.saveSettings(next);
    saving = false;
    if (ok && store.settings) s = structuredClone($state.snapshot(store.settings) as Settings);
  }

  async function retryFailed() {
    const n = await api.queueRetryFailed();
    store.toast(`${n} 件を送り直します`);
  }
  async function discardFailed() {
    const v = await store.ask('送信失敗の破棄', `送れなかった ${store.queue.failed} 件を破棄します（本体には送られません。ローカルのログは残ります）。`, [
      { label: 'キャンセル', value: 'cancel' },
      { label: '破棄する', value: 'discard', kind: 'danger' },
    ]);
    if (v !== 'discard') return;
    await api.queueDiscardFailed();
    store.queue = await api.queueStatus();
  }

  // 選んだ配色は、保存前でも開いている端末で見られるようにする（閉じたら元に戻す）
  $effect(() => {
    store.previewTheme = s.terminalTheme ?? DEFAULT_THEME;
  });
  onDestroy(() => (store.previewTheme = null));
  const preview = $derived(resolveTerminalTheme(s.terminalTheme, store.systemDark).theme);
  const swatches = $derived([preview.black, preview.red, preview.green, preview.yellow, preview.blue, preview.magenta, preview.cyan, preview.white]);

  const serverChanged = $derived(store.settings?.serverUrl !== s.serverUrl);
</script>

<div class="modal-backdrop" role="presentation">
  <div class="modal" role="dialog" aria-label="設定">
    <header>設定</header>
    <div class="body">
      <h3>本体（作業履歴アプリ）</h3>
      <label class="field">
        <span>URL</span>
        <input placeholder="https://handrail.example.com" bind:value={s.serverUrl} />
      </label>
      {#if serverChanged && store.auth?.loggedIn}
        <p class="warn">URL を変えると、今の本体の承認（この PC に保存したトークン）は消えます。</p>
      {/if}
      <div class="auth">
        {#if !store.auth?.configured}
          <span class="muted">URL を保存すると、この端末を本体に承認できます。</span>
        {:else if store.auth.loggedIn}
          <span class="badge ok">承認済み</span>
          <span>{store.auth.user?.name ?? store.auth.user?.username}（{store.auth.user?.username}）/ 端末名 {store.auth.device?.name}</span>
          <span class="muted small">権限: {store.auth.device?.scopes.includes('exec:write') ? '読み取りと記録' : '読み取りのみ'}</span>
          <button onclick={() => store.logout()}>承認を解除</button>
        {:else if store.loginInProgress}
          <span>ブラウザで本体の承認画面を開きました。承認すると自動で戻ります（5 分まで待ちます）。</span>
          <button onclick={() => api.authCancel()}>キャンセル</button>
        {:else}
          <span class="badge warn">未承認</span>
          <button class="primary" onclick={() => store.login()} disabled={serverChanged}>ブラウザで承認する</button>
          <span class="muted small">本体にログインし、パスワード（と 2 段階認証）を入れ直して承認します。</span>
        {/if}
      </div>

      <h3>送信</h3>
      <p class="small">
        未送信 {store.queue.pending} 件 / 送信失敗 {store.queue.failed} 件
        {#if store.queue.message}<span class="warn">（{store.queue.message}）</span>{/if}
      </p>
      {#if store.queue.failed > 0}
        <button onclick={retryFailed}>送信失敗を送り直す</button>
        <button onclick={discardFailed}>送信失敗を破棄</button>
      {/if}
      <label class="check"><input type="checkbox" bind:checked={s.uploadFullLog} /> 記録した端末の全文ログも本体にアップロードする（端末を閉じたとき）</label>
      <label class="field">
        <span>マスキングの追加規則（正規表現、1 行に 1 つ）</span>
        <textarea rows="3" bind:value={patterns} placeholder={'例: \\d{3}-\\d{4}-\\d{4}'}></textarea>
      </label>
      <p class="muted small">
        本体へ送るコマンド・出力・結果は、手順の秘密扱いの変数（名前に PASSWORD・SECRET・TOKEN などを含む）の値や、秘密鍵・password= の値などを *** に置き換えてから送ります。完全ではないので、画面に秘密情報を表示しないよう注意してください。ローカルのログはマスキングしません。
      </p>

      <h3>コマンドの区切り</h3>
      <label class="check"><input type="checkbox" bind:checked={s.integrationLocal} /> ローカルのシェル（PowerShell・WSL・zsh・bash）にシェル統合を入れて、コマンドと終了コードを正確に区切る</label>
      <label class="field">
        <span>シェル統合がないとき（SSH 先など）にプロンプトとみなす行（正規表現）</span>
        <input bind:value={s.promptRegex} />
      </label>
      <label class="field inline">
        <span>無出力でプロンプトとみなすまでの秒数</span>
        <input type="number" min="0.5" max="30" step="0.5" bind:value={s.idleSeconds} />
      </label>
      <label class="check"><input type="checkbox" bind:checked={s.confirmDangerous} /> 危険なコマンド（静的チェックで重大と判定されたもの）を実行する前に確認する</label>

      <h3>ログ</h3>
      <label class="field">
        <span>保存先（空欄で既定の場所）</span>
        <input bind:value={s.logDir} placeholder="既定: データフォルダの logs" />
      </label>
      <label class="field inline">
        <span>保持期間（日、0 で無期限。本体に記録したものは消しません）</span>
        <input type="number" min="0" max="3650" bind:value={s.retentionDays} />
      </label>
      <label class="field inline">
        <span>合計サイズの警告（GB）</span>
        <input type="number" min="0" max="1000" bind:value={s.diskWarnGb} />
      </label>

      <h3>表示・アップデート</h3>
      <label class="field inline">
        <span>配色（アプリ全体と端末）</span>
        <select bind:value={s.terminalTheme}>
          {#each TERMINAL_THEMES as t (t.id)}
            <option value={t.id}>{t.label}{t.id === DEFAULT_THEME ? '（既定）' : ''}</option>
          {/each}
          <option value={AUTO_THEME}>OS に合わせる（ライト / ダーク）</option>
        </select>
      </label>
      <div class="theme-preview" style:background={preview.background} style:color={preview.foreground} aria-hidden="true">
        <div><span style:color={preview.green}>user@server</span>:<span style:color={preview.blue}>~/work</span>$ ls -l</div>
        <div><span style:color={preview.red}>error</span> <span style:color={preview.yellow}>warning</span> <span style:color={preview.cyan}>info</span> <span style:color={preview.magenta}>debug</span></div>
        <div class="swatches">
          {#each swatches as c, i (i)}<span style:background={c}></span>{/each}
        </div>
      </div>
      <label class="field inline">
        <span>文字の大きさ</span>
        <input type="number" min="9" max="32" bind:value={s.fontSize} />
      </label>
      <label class="check"><input type="checkbox" bind:checked={s.autoUpdate} /> 起動時にアップデートを確認する</label>
      <p class="small">
        バージョン {store.appVersion}
        <button onclick={() => store.checkForUpdate(true)}>アップデートを確認</button>
      </p>
    </div>
    <footer>
      <button onclick={() => (store.view = 'main')}>閉じる</button>
      <button class="primary" onclick={save} disabled={saving}>保存</button>
    </footer>
  </div>
</div>

<style>
  .theme-preview {
    font-family: 'Cascadia Mono', Menlo, Consolas, 'Noto Sans Mono CJK JP', monospace;
    font-size: 12px;
    line-height: 1.6;
    padding: 8px 10px;
    margin: 0 0 8px;
    border: 1px solid var(--border);
    border-radius: 6px;
  }
  .swatches {
    display: flex;
    gap: 4px;
    margin-top: 4px;
  }
  .swatches span {
    width: 18px;
    height: 12px;
    border-radius: 2px;
  }
  h3 {
    font-size: 13px;
    margin: 16px 0 6px;
    border-bottom: 1px solid var(--border);
    padding-bottom: 4px;
  }
  h3:first-child {
    margin-top: 0;
  }
  .field {
    display: flex;
    flex-direction: column;
    gap: 4px;
    margin: 6px 0;
  }
  .field.inline {
    flex-direction: row;
    align-items: center;
    justify-content: space-between;
  }
  .field.inline input {
    width: 100px;
  }
  .check {
    display: flex;
    gap: 6px;
    align-items: flex-start;
    margin: 6px 0;
  }
  .auth {
    display: flex;
    gap: 8px;
    align-items: center;
    flex-wrap: wrap;
    margin: 6px 0;
  }
  .small {
    font-size: 12px;
  }
  .warn {
    color: var(--warn);
  }
</style>
