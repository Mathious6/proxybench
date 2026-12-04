<script lang="ts">
  let {
    disabled,
    onOpen,
  }: {
    disabled: boolean;
    onOpen: () => void;
  } = $props();
</script>

<section class="zone" aria-label="Import proxies">
  <p class="title">Drop .txt files or a folder</p>
  <p class="format">host:port:user:pass</p>
  <button type="button" class="button" {disabled} onclick={onOpen}>Open files</button>
</section>

<style>
  .zone {
    display: flex;
    flex: 1;
    flex-direction: column;
    align-items: center;
    justify-content: center;
    gap: 4px;
    margin: var(--gutter);
    border: 1px dashed var(--color-edge);
    border-radius: var(--radius-control);
  }

  p {
    margin: 0;
  }

  .title {
    color: var(--color-text);
  }

  .format {
    margin-bottom: 16px;
    color: var(--color-faint);
    font-size: var(--text-xs);
  }
</style>
