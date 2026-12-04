<script lang="ts" module>
  export type Drop = { importable: number; ignored: number; refusal: string | null };

  const LIST = /\.txt$/i;
  const EXTENSION = /\.[^/\\]+$/;

  export function inspectDrop(paths: string[], busy: string | null): Drop {
    const importable = paths.filter((path) => LIST.test(path) || !EXTENSION.test(path)).length;
    const ignored = paths.length - importable;
    if (busy) {
      return { importable, ignored, refusal: `${busy}… drop again when it is done` };
    }
    if (importable === 0) {
      return { importable, ignored, refusal: "Only .txt files and folders can be imported" };
    }
    return { importable, ignored, refusal: null };
  }
</script>

<script lang="ts">
  import { plural } from "./format";

  let { drop }: { drop: Drop } = $props();
</script>

<div class="overlay" class:refused={drop.refusal !== null} role="status">
  {#if drop.refusal}
    <p class="title">{drop.refusal}</p>
  {:else}
    <p class="title">Drop to import</p>
    <p class="detail">
      {plural(drop.importable, "file or folder", "files or folders")}{#if drop.ignored > 0}&nbsp;· {drop.ignored} ignored{/if}
    </p>
  {/if}
</div>

<style>
  .overlay {
    position: fixed;
    inset: 8px;
    z-index: 10;
    display: flex;
    flex-direction: column;
    align-items: center;
    justify-content: center;
    gap: 4px;
    border: 1px dashed var(--color-accent);
    border-radius: var(--radius-control);
    background: rgb(16 16 16 / 0.92);
    pointer-events: none;
  }

  .refused {
    border-color: var(--color-faint);
  }

  p {
    margin: 0;
  }

  .title {
    color: var(--color-text);
  }

  .refused .title {
    color: var(--color-muted);
  }

  .detail {
    color: var(--color-faint);
    font-size: var(--text-xs);
  }
</style>
