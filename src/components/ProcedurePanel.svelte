<script lang="ts">
  // 手順パネル（仕様書 §3.1）。編集は本体で行うので読み取り専用
  import { store, type ExecRecord } from '../lib/store.svelte';
  import { isSecretName, nextStep } from '../lib/procedure';
  import type { Step } from '../lib/api';

  const p = $derived(store.procedure);
  const steps = $derived(p ? [...p.steps].sort((a, b) => a.order - b.order) : []);
  const current = $derived(p ? nextStep(p, (s) => s.isCompleted) : null);
  const liveTerms = $derived(store.terms.filter((t) => !t.exited));
  let openRollback = $state<Record<string, boolean>>({});
  let showVars = $state(false);

  const statusLabel: Record<string, string> = {
    CREATING: '作成中',
    REVIEW_REQUESTED: 'レビュー依頼中',
    REVIEWED: 'レビュー済み',
    IN_PROGRESS: '作業中',
    COMPLETED: '完了',
    CONFIRMED: '確認済み',
  };

  function stepTitle(s: Step) {
    return s.title?.trim() || s.description.split('\n')[0] || `ステップ ${s.order}`;
  }

  function lastRecord(stepId: string): ExecRecord | undefined {
    return store.stepRecords(stepId).at(-1);
  }

  function setTarget(stepId: string, v: string) {
    if (v === '') delete store.stepTargets[stepId];
    else store.stepTargets[stepId] = Number(v);
  }

  function short(s: string | null, n = 60) {
    if (!s) return '';
    const one = s.replace(/\s+/g, ' ');
    return one.length > n ? `${one.slice(0, n)}…` : one;
  }
</script>

<div class="panel">
  {#if !p}
    <div class="empty">
      <p>手順を開くと、ここに手順書が表示されます。</p>
      <button class="primary" onclick={() => (store.pickerOpen = true)}>手順を開く</button>
      <p class="muted">手順を開かずに端末だけ使うこともできます。端末の内容は常にローカルに記録されます。</p>
    </div>
  {:else}
    <header>
      <div class="title" title={p.title}>{p.title}</div>
      <div class="meta">
        <span class="badge">{statusLabel[p.status] ?? p.status}</span>
        {#if p.executionDate}<span class="muted">作業日 {new Date(p.executionDate).toLocaleDateString()}</span>{/if}
        <span class="spacer"></span>
        <button class="ghost" title="本体から読み直す" onclick={() => store.reloadProcedure()} disabled={store.procedureLoading}>↻</button>
        <button class="ghost" title="手順を閉じる" onclick={() => store.closeProcedure()} disabled={store.recording !== 'off'}>✕</button>
      </div>
    </header>
    <ol class="steps">
      {#each steps as s (s.id)}
        {@const rec = lastRecord(s.id)}
        {@const findings = store.findings(s.id)}
        {@const target = store.targetTermFor(s.id)}
        <li class:done={s.isCompleted} class:current={current?.id === s.id} class:disabled={s.isDisabled}>
          <div class="head">
            <span class="mark">{s.isCompleted ? '✔' : current?.id === s.id ? '▶' : ''}</span>
            <span class="order">{s.order}.</span>
            <span class="stitle">{stepTitle(s)}</span>
            {#if s.isIrregular}<span class="badge warn">手順外あり</span>{/if}
            {#if s.isDisabled}<span class="badge">無効</span>{/if}
          </div>
          {#if s.description && s.title}
            <div class="desc">{s.description}</div>
          {/if}
          {#each findings as f (f.ruleId + f.title)}
            <div class="finding" class:serious={f.severity === 'CRITICAL' || f.severity === 'HIGH'} title={f.detail}>⚠ {f.title}</div>
          {/each}
          {#if s.command.trim()}
            <pre class="cmd">{store.expanded(s)}</pre>
            {#if !s.isDisabled}
              <div class="actions">
                <button class="primary" onclick={() => store.runStep(s, true)} disabled={!target}>▶ 実行</button>
                <button onclick={() => store.runStep(s, false)} disabled={!target}>⎘ 貼付のみ</button>
                <button onclick={() => store.openComplete(s, false)} disabled={s.isCompleted}>✔ 完了</button>
                <button onclick={() => store.openComplete(s, true)}>⚠ 手順外</button>
              </div>
              <div class="target">
                送り先:
                <select value={store.stepTargets[s.id] !== undefined ? String(store.stepTargets[s.id]) : ''} onchange={(e) => setTarget(s.id, e.currentTarget.value)}>
                  <option value="">アクティブな端末{store.activeTerm ? `（${store.activeTerm.title}）` : '（なし）'}</option>
                  {#each liveTerms as t (t.key)}
                    <option value={String(t.key)}>{t.title}</option>
                  {/each}
                </select>
              </div>
            {/if}
          {:else if !s.isDisabled}
            <div class="actions">
              <button onclick={() => store.openComplete(s, false)} disabled={s.isCompleted}>✔ 完了</button>
            </div>
          {/if}
          {#if rec}
            <div class="rec" title={rec.output}>
              {rec.exitCode === null ? '・' : rec.exitCode === 0 ? '✓' : '✗'} {short(rec.command, 40)}
              {#if rec.exitCode !== null && rec.exitCode !== 0}<span class="badge danger">終了コード {rec.exitCode}</span>{/if}
              <span class="muted">{store.stepRecords(s.id).length} 件の実行</span>
            </div>
          {/if}
          {#if s.rollbackCommand || s.rollbackDescription}
            <button class="ghost link" onclick={() => (openRollback[s.id] = !openRollback[s.id])}>{openRollback[s.id] ? '▾' : '▸'} 戻し手順</button>
            {#if openRollback[s.id]}
              <div class="rollback">
                {#if s.rollbackDescription}<div class="desc">{s.rollbackDescription}</div>{/if}
                {#if s.rollbackCommand}<pre class="cmd">{s.rollbackCommand}</pre>{/if}
              </div>
            {/if}
          {/if}
        </li>
      {/each}
    </ol>

    <footer>
      {#if store.unassigned.length > 0}
        <details open>
          <summary>未割当の実行 {store.unassigned.length} 件</summary>
          <ul class="unassigned">
            {#each store.unassigned as r (r.key)}
              <li>
                <code title={r.output}>{short(r.command, 50) || '（コマンド不明）'}</code>
                <select onchange={(e) => store.assign(r, e.currentTarget.value || null)}>
                  <option value="">手順外として残す</option>
                  {#each steps as s (s.id)}
                    <option value={s.id}>{s.order}. {short(stepTitle(s), 24)}</option>
                  {/each}
                </select>
              </li>
            {/each}
          </ul>
        </details>
      {/if}
      {#if p.variables && Object.keys(p.variables).length > 0}
        <button class="ghost link" onclick={() => (showVars = !showVars)}>{showVars ? '▾' : '▸'} 変数 {Object.keys(p.variables).length} 件</button>
        {#if showVars}
          <table class="vars">
            <tbody>
              {#each Object.entries(p.variables) as [k, v] (k)}
                <tr><th>{k}</th><td>{isSecretName(k) ? '••••••' : String(v)}</td></tr>
              {/each}
            </tbody>
          </table>
        {/if}
      {/if}
    </footer>
  {/if}
</div>

<style>
  .panel {
    display: flex;
    flex-direction: column;
    height: 100%;
    min-height: 0;
  }
  .empty {
    padding: 24px;
    text-align: center;
  }
  header {
    padding: 10px 12px;
    border-bottom: 1px solid var(--border);
  }
  .title {
    font-weight: 600;
    font-size: 14px;
    overflow: hidden;
    text-overflow: ellipsis;
    white-space: nowrap;
  }
  .meta {
    display: flex;
    gap: 8px;
    align-items: center;
    margin-top: 4px;
  }
  .spacer {
    flex: 1;
  }
  .steps {
    list-style: none;
    margin: 0;
    padding: 6px;
    overflow: auto;
    flex: 1;
  }
  .steps > li {
    border: 1px solid transparent;
    border-radius: 8px;
    padding: 8px;
    margin-bottom: 4px;
  }
  .steps > li.current {
    border-color: var(--accent);
    background: color-mix(in srgb, var(--accent) 6%, transparent);
  }
  .steps > li.done .stitle {
    color: var(--muted);
  }
  .steps > li.disabled {
    opacity: 0.55;
  }
  .head {
    display: flex;
    gap: 6px;
    align-items: baseline;
  }
  .mark {
    width: 14px;
    color: var(--ok);
    flex: none;
  }
  .current .mark {
    color: var(--accent);
  }
  .order {
    color: var(--muted);
    flex: none;
  }
  .stitle {
    font-weight: 600;
    flex: 1;
    min-width: 0;
  }
  .desc {
    margin: 4px 0 0 20px;
    white-space: pre-wrap;
    color: var(--muted);
  }
  .cmd {
    margin: 6px 0 0 20px;
    padding: 6px 8px;
    background: var(--term-bg);
    border: 1px solid var(--border);
    border-radius: 6px;
    white-space: pre-wrap;
    word-break: break-all;
    max-height: 160px;
    overflow: auto;
  }
  .actions {
    display: flex;
    flex-wrap: wrap;
    gap: 6px;
    margin: 6px 0 0 20px;
  }
  .target {
    margin: 4px 0 0 20px;
    font-size: 12px;
    color: var(--muted);
  }
  .target select {
    font-size: 12px;
    padding: 1px 4px;
    max-width: 260px;
  }
  .finding {
    margin: 4px 0 0 20px;
    font-size: 12px;
    color: var(--warn);
  }
  .finding.serious {
    color: var(--danger);
    font-weight: 600;
  }
  .rec {
    margin: 4px 0 0 20px;
    font-size: 12px;
    display: flex;
    gap: 6px;
    align-items: center;
    font-family: var(--mono);
  }
  .link {
    margin: 4px 0 0 14px;
    padding: 0 6px;
    font-size: 12px;
    color: var(--muted);
  }
  .rollback {
    margin-left: 6px;
  }
  footer {
    border-top: 1px solid var(--border);
    padding: 6px 10px;
    max-height: 40%;
    overflow: auto;
  }
  summary {
    cursor: pointer;
    font-weight: 600;
    color: var(--warn);
  }
  .unassigned {
    list-style: none;
    padding: 0;
    margin: 6px 0;
  }
  .unassigned li {
    display: flex;
    gap: 6px;
    align-items: center;
    margin-bottom: 4px;
  }
  .unassigned code {
    flex: 1;
    min-width: 0;
    overflow: hidden;
    text-overflow: ellipsis;
    white-space: nowrap;
  }
  .unassigned select {
    font-size: 12px;
    max-width: 180px;
  }
  .vars {
    font-size: 12px;
    margin: 4px 0 4px 14px;
    border-collapse: collapse;
  }
  .vars th {
    text-align: left;
    padding-right: 12px;
    font-family: var(--mono);
    font-weight: normal;
    color: var(--muted);
  }
  .vars td {
    font-family: var(--mono);
  }
</style>
