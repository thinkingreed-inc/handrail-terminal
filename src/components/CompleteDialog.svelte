<script lang="ts">
  // ステップの完了・手順外の記録（仕様書 §5.4）。本体へ送る内容を確認してから送る
  import { store } from '../lib/store.svelte';
  const c = $derived(store.complete);
</script>

{#if c}
  <div class="modal-backdrop" role="presentation">
    <div class="modal wide" role="dialog" aria-label="ステップの記録">
      <header>{c.step.order}. {c.step.title || c.step.description.split('\n')[0]} — 本体に記録</header>
      <div class="body">
        <label class="row"><input type="checkbox" bind:checked={c.complete} /> 完了にする</label>
        <div class="field">
          <div class="label">
            結果（Step.result）
            <span class="muted">実行 {c.records.length} 件。送る前に、秘密の変数の値やパスワードらしきものは *** に置き換えます</span>
          </div>
          <textarea rows="10" bind:value={c.result} placeholder="（結果なし）"></textarea>
          {#if c.step.result}
            <div class="mode">
              本体にすでに結果があります:
              <label><input type="radio" bind:group={c.mode} value="append" /> 後ろに追記</label>
              <label><input type="radio" bind:group={c.mode} value="replace" /> 置き換え</label>
            </div>
          {/if}
        </div>
        <label class="row"><input type="checkbox" bind:checked={c.irregular} /> イレギュラー（手順外の作業）として記録する</label>
        {#if c.irregular}
          <div class="field">
            <div class="label">実際に実行したコマンド</div>
            <textarea rows="3" bind:value={c.executedCommand}></textarea>
            <div class="label">メモ</div>
            <textarea rows="2" bind:value={c.irregularNote}></textarea>
          </div>
        {/if}
        {#if store.queue.blocked}
          <p class="warn">いまは本体に接続できません。送信は端末に溜めておき、接続できしだい送ります。</p>
        {/if}
      </div>
      <footer>
        <button onclick={() => (store.complete = null)}>キャンセル</button>
        <button class="primary" onclick={() => store.submitComplete()} disabled={!c.complete && !c.irregular && !c.result.trim()}>本体に記録</button>
      </footer>
    </div>
  </div>
{/if}

<style>
  .wide {
    width: min(860px, calc(100vw - 32px));
  }
  .row {
    display: flex;
    gap: 6px;
    align-items: center;
    margin: 6px 0;
  }
  .field {
    margin: 6px 0 10px 22px;
  }
  .label {
    margin: 6px 0 4px;
    font-weight: 600;
  }
  .label .muted {
    font-weight: normal;
    font-size: 12px;
    margin-left: 8px;
  }
  textarea {
    width: 100%;
  }
  .mode {
    display: flex;
    gap: 12px;
    font-size: 12px;
    margin-top: 4px;
  }
  .warn {
    color: var(--warn);
  }
</style>
