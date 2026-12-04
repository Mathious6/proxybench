<script lang="ts">
  import { onMount, tick } from "svelte";
  import { plural } from "./format";
  import type { Owner, WebhookEdit } from "./ipc";

  type Draft = { current: Owner | null; name: string; webhook: string; clear: boolean };

  let {
    owners,
    adding,
    onAdd,
    onEdit,
    onDelete,
    onClose,
  }: {
    owners: Owner[];
    adding: boolean;
    onAdd: (name: string, webhook: string | null) => Promise<string | null>;
    onEdit: (current: string, name: string, webhook: WebhookEdit) => Promise<string | null>;
    onDelete: (name: string) => Promise<string | null>;
    onClose: () => void;
  } = $props();

  let dialog = $state<HTMLDialogElement | null>(null);
  let nameInput = $state<HTMLInputElement | null>(null);
  let draft = $state<Draft | null>(null);
  let confirming = $state<string | null>(null);
  let saving = $state(false);
  let failure = $state<string | null>(null);

  onMount(() => {
    dialog?.showModal();
    if (adding) {
      void open(null);
    }
  });

  async function open(owner: Owner | null) {
    draft = { current: owner, name: owner?.name ?? "", webhook: "", clear: false };
    confirming = null;
    failure = null;
    await tick();
    nameInput?.focus();
  }

  function webhookEdit(current: Draft): WebhookEdit {
    if (current.webhook.trim()) {
      return { kind: "set", url: current.webhook.trim() };
    }
    return current.clear ? { kind: "clear" } : { kind: "keep" };
  }

  async function run(work: () => Promise<string | null>): Promise<boolean> {
    saving = true;
    failure = await work();
    saving = false;
    return failure === null;
  }

  async function submit(event: SubmitEvent) {
    event.preventDefault();
    const current = draft;
    if (!current || saving || !current.name.trim()) {
      return;
    }
    const saved = await run(() =>
      current.current
        ? onEdit(current.current.name, current.name.trim(), webhookEdit(current))
        : onAdd(current.name.trim(), current.webhook.trim() || null),
    );
    if (saved) {
      if (adding && !current.current) {
        dialog?.close();
      } else {
        draft = null;
      }
    }
  }

  async function remove(owner: Owner) {
    if (owner.subnets > 0 && confirming !== owner.name) {
      confirming = owner.name;
      return;
    }
    if (await run(() => onDelete(owner.name))) {
      confirming = null;
      if (draft?.current?.name === owner.name) {
        draft = null;
      }
    }
  }
</script>

<dialog
  bind:this={dialog}
  aria-labelledby="owners-title"
  oncancel={(event) => {
    if (saving) {
      event.preventDefault();
    }
  }}
  onclose={onClose}
>
  <h2 id="owners-title">Owners</h2>

  {#if owners.length > 0}
    <ul class="group">
      {#each owners as owner (owner.name)}
        <li class="row" class:editing={draft?.current?.name === owner.name}>
          <span class="name" title={owner.name}>{owner.name}</span>
          <span class="meta">{plural(owner.subnets, "subnet", "subnets")}</span>
          <span class="meta hook" title={owner.webhookHost ? `Webhook for ${owner.webhookHost}` : undefined}>{owner.webhookHost ?? "No webhook"}</span>
          <span class="actions">
            <button type="button" class="link" disabled={saving} onclick={() => void open(owner)}>Edit</button>
            <button type="button" class="link danger" disabled={saving} onclick={() => void remove(owner)}>
              {confirming === owner.name ? `Unassign ${plural(owner.subnets, "subnet", "subnets")} and delete` : "Delete"}
            </button>
          </span>
        </li>
      {/each}
    </ul>
  {:else if !draft}
    <p class="empty">No owners yet. Add one, then assign it from a row's menu or its Owner cell.</p>
  {/if}

  {#if draft}
    <form class="group editor" onsubmit={submit} novalidate>
      <label class="field-row">
        <span>Name</span>
        <input bind:this={nameInput} class="field" maxlength="32" autocomplete="off" spellcheck="false" placeholder="owner-a" bind:value={draft.name} />
      </label>
      <label class="field-row">
        <span>Webhook</span>
        <input
          class="field"
          type="url"
          autocomplete="off"
          spellcheck="false"
          placeholder={draft.current?.webhookHost && !draft.clear ? `Saved for ${draft.current.webhookHost}, hidden` : "https://"}
          bind:value={draft.webhook}
          oninput={() => draft && (draft.clear = false)}
        />
        {#if draft.current?.webhookHost && !draft.clear && !draft.webhook}
          <button type="button" class="link" onclick={() => draft && (draft.clear = true)}>Clear</button>
        {/if}
      </label>
      <p class="hint">Stored on this computer for notifications. Nothing is sent yet.</p>
      <div class="editor-actions">
        <button type="button" class="button" disabled={saving} onclick={() => (adding && !draft?.current ? dialog?.close() : (draft = null))}>Cancel</button>
        <button type="submit" class="button primary" disabled={saving || !draft.name.trim()}>{draft.current ? "Save" : "Add"}</button>
      </div>
    </form>
  {/if}

  <footer>
    {#if !draft}
      <button type="button" class="link" disabled={saving} onclick={() => void open(null)}>Add owner</button>
    {/if}
    {#if failure}
      <p class="failure" title={failure} role="alert"><span class="dot" aria-hidden="true"></span><span class="failure-text">{failure}</span></p>
    {/if}
    <button type="button" class="button close" disabled={saving} onclick={() => dialog?.close()}>Done</button>
  </footer>
</dialog>

<style>
  .group {
    margin: 0;
    padding: 0;
    border: 1px solid var(--color-line);
    border-radius: var(--radius-control);
    list-style: none;
  }

  .group + .group {
    margin-top: 12px;
  }

  .row {
    display: grid;
    grid-template-columns: minmax(0, 1fr) 72px 168px auto;
    align-items: center;
    column-gap: 12px;
    min-height: var(--height-row);
    padding: 0 12px;
    font-size: var(--text-xs);
  }

  .row + .row {
    border-top: 1px solid var(--color-line);
  }

  .row.editing {
    background: var(--color-raised);
  }

  .name,
  .hook {
    overflow: hidden;
    text-overflow: ellipsis;
    white-space: nowrap;
  }

  .meta {
    color: var(--color-faint);
  }

  .actions {
    display: flex;
    gap: 12px;
    justify-content: flex-end;
  }

  .danger:hover:not(:disabled) {
    color: var(--color-bad);
  }

  .empty,
  .hint {
    margin: 0;
    color: var(--color-faint);
    font-size: var(--text-xs);
  }

  .editor {
    display: grid;
    gap: 8px;
    padding: 12px;
  }

  .field-row {
    display: grid;
    grid-template-columns: 72px minmax(0, 1fr) auto;
    align-items: center;
    column-gap: 12px;
    font-size: var(--text-xs);
  }

  .field-row > .field:last-child {
    grid-column: 2 / 4;
  }

  .hint {
    padding-left: 84px;
    font-size: var(--text-2xs);
  }

  .editor-actions {
    display: flex;
    gap: 8px;
    justify-content: flex-end;
  }

  footer {
    display: flex;
    align-items: center;
    gap: 12px;
    margin-top: 16px;
  }

  .close {
    margin-left: auto;
  }
</style>
