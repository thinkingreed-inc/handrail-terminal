<script lang="ts">
  import { store } from '../lib/store.svelte';
  const d = $derived(store.dialog);
</script>

{#if d}
  <div class="modal-backdrop" role="presentation" onkeydown={(e) => e.key === 'Escape' && d.resolve(null)}>
    <div class="modal" role="alertdialog" aria-label={d.title}>
      <header>{d.title}</header>
      <div class="body">
        <p class="text">{d.body}</p>
        {#if d.detail}<pre class="detail">{d.detail}</pre>{/if}
      </div>
      <footer>
        {#each d.buttons as b, i (b.value)}
          <!-- svelte-ignore a11y_autofocus -->
          <button class={b.kind ?? ''} onclick={() => d.resolve(b.value)} autofocus={i === 0}>{b.label}</button>
        {/each}
      </footer>
    </div>
  </div>
{/if}

<style>
  .text {
    white-space: pre-wrap;
    margin: 0;
  }
  .detail {
    margin-top: 10px;
    padding: 8px;
    background: var(--term-bg);
    border: 1px solid var(--border);
    border-radius: 6px;
    white-space: pre-wrap;
    word-break: break-all;
    max-height: 240px;
    overflow: auto;
  }
</style>
