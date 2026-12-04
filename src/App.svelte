<script lang="ts">
  import { onMount } from "svelte";
  import { SvelteMap } from "svelte/reactivity";
  import BottomBar, { type Activity, type Notice } from "./lib/BottomBar.svelte";
  import DropOverlay, { inspectDrop, type Drop } from "./lib/DropOverlay.svelte";
  import DropZone from "./lib/DropZone.svelte";
  import Menu, { type MenuEntry } from "./lib/Menu.svelte";
  import OwnersDialog from "./lib/OwnersDialog.svelte";
  import SettingsDialog from "./lib/SettingsDialog.svelte";
  import SubnetTable from "./lib/SubnetTable.svelte";
  import Toolbar from "./lib/Toolbar.svelte";
  import UpdateControl from "./lib/UpdateControl.svelte";
  import { plural } from "./lib/format";
  import { ipc, type DragDrop, type FormatSheet, type Owner, type OwnerBook, type RunKind, type WebhookEdit, type RunProgress, type Settings, type SettingsSheet, type SubnetRow } from "./lib/ipc";
  import { View } from "./lib/view.svelte";

  type OpenMenu = { x: number; y: number; label: string; entries: MenuEntry[]; trigger: HTMLElement };

  let rows = $state<SubnetRow[]>([]);
  let loaded = $state(false);
  let sheet = $state<SettingsSheet | null>(null);
  let formats = $state<FormatSheet[]>([]);
  let owners = $state<Owner[]>([]);
  let activity = $state<Activity | null>(null);
  let notice = $state<Notice | null>(null);
  let task = $state<string | null>(null);
  let updating = $state(false);
  let dragged = $state<string[] | null>(null);
  let settingsOpen = $state(false);
  let ownersOpen = $state<{ assign: string[] | null } | null>(null);
  let version = $state("");
  let menu = $state<OpenMenu | null>(null);
  let filterField = $state<HTMLInputElement | null>(null);

  const pending = new SvelteMap<string, number | null>();
  const view = new View(() => rows);
  let runToken = 0;
  let queuedChecks: string[] = [];
  let locating = $state(false);
  let noticeTimer: ReturnType<typeof setTimeout> | undefined;

  const probing = $derived(activity?.kind === "probe");
  const idle = $derived(task === null && !updating);
  const canImport = $derived(idle);
  const canExport = $derived(idle && rows.length > 0);
  const canEdit = $derived(idle && activity === null);
  const probeLabel = $derived(probing ? "Stop" : view.selected.size > 0 ? `Probe ${view.selected.size}` : "Probe all");

  function clearNotice() {
    clearTimeout(noticeTimer);
    notice = null;
  }

  function info(text: string) {
    clearTimeout(noticeTimer);
    notice = { text, tone: "info" };
    noticeTimer = setTimeout(() => (notice = null), 4000);
  }

  function fail(error: unknown) {
    clearTimeout(noticeTimer);
    notice = { text: error instanceof Error ? error.message : String(error), tone: "error" };
  }

  function merge(next: SubnetRow[]) {
    const byCidr = new Map(next.map((row) => [row.cidr, row]));
    rows = rows.map((row) => byCidr.get(row.cidr) ?? row);
  }

  async function act(label: string, work: () => Promise<void>) {
    task = label;
    clearNotice();
    try {
      await work();
    } catch (error) {
      fail(error);
    } finally {
      task = null;
    }
  }

  async function start(kind: RunKind, cidrs: string[] | null) {
    if (activity && (kind === "check" || activity.kind === "probe")) {
      return;
    }
    const scoped = cidrs ? rows.filter((row) => cidrs.includes(row.cidr)) : rows;
    if (scoped.length === 0) {
      return;
    }
    const token = ++runToken;
    pending.clear();
    for (const row of scoped) {
      pending.set(row.cidr, row.probe?.at ?? null);
    }
    activity = {
      kind,
      done: 0,
      total: kind === "check" ? scoped.length : scoped.reduce((sum, row) => sum + row.quantity, 0),
      etaSeconds: null,
    };
    if (notice?.tone === "error") {
      clearNotice();
    }
    try {
      const summary = await (kind === "check" ? ipc.check(cidrs) : ipc.probe(cidrs));
      if (token === runToken) {
        merge(summary.rows);
        const verb = kind === "check" ? "Check" : "Probe";
        if (summary.stopped) {
          info(`${verb} stopped`);
        } else if (kind === "probe" || notice === null) {
          info(`${verb === "Check" ? "Checked" : "Probed"} ${plural(summary.rows.length, "subnet", "subnets")}`);
        }
      }
    } catch (error) {
      if (token === runToken) {
        fail(error);
      }
    } finally {
      if (token === runToken) {
        activity = null;
        pending.clear();
        runQueuedChecks();
      }
    }
  }

  function runQueuedChecks() {
    const known = new Set(rows.map((row) => row.cidr));
    const next = queuedChecks.filter((cidr) => known.has(cidr));
    queuedChecks = [];
    if (next.length > 0 && sheet?.current.autoCheck) {
      void start("check", next);
    }
  }

  function located(next: SubnetRow[]) {
    merge(next);
    locating = false;
  }

  function progress(update: RunProgress) {
    merge(update.rows);
    if (activity?.kind !== update.kind) {
      return;
    }
    activity = { kind: update.kind, done: update.done, total: update.total, etaSeconds: update.etaSeconds };
    for (const row of update.rows) {
      if (update.kind === "check" || (row.probe?.at ?? null) !== pending.get(row.cidr)) {
        pending.delete(row.cidr);
      }
    }
  }

  async function stop() {
    try {
      await ipc.stop();
    } catch (error) {
      fail(error);
    }
  }

  function probeOrStop() {
    if (probing) {
      void stop();
    } else {
      void start("probe", view.scope);
    }
  }

  async function importPaths(paths: string[]) {
    if (!canImport || paths.length === 0) {
      return;
    }
    let fresh: string[] = [];
    await act(`Importing ${plural(paths.length, "file", "files")}`, async () => {
      const report = await ipc.importPaths(paths);
      rows = report.rows;
      locating = report.locating;
      fresh = [...report.added, ...report.grown];
      const parts = [plural(report.added.length, "subnet added", "subnets added")];
      if (report.grown.length > 0) {
        parts.push(`${report.grown.length} grown`);
      }
      if (report.skipped > 0) {
        parts.push(plural(report.skipped, "line skipped", "lines skipped"));
      }
      info(parts.join(" · "));
    });
    if (fresh.length === 0 || !sheet?.current.autoCheck) {
      return;
    }
    if (activity === null) {
      void start("check", fresh);
    } else {
      queuedChecks = [...new Set([...queuedChecks, ...fresh])];
    }
  }

  async function openFiles() {
    if (!canImport) {
      return;
    }
    try {
      const paths = await ipc.pickFiles();
      if (paths) {
        await importPaths(paths);
      }
    } catch (error) {
      fail(error);
    }
  }

  async function exportAs(format: FormatSheet, cidrs: string[] | null) {
    const path = await ipc.pickDestination(format).catch(fail);
    if (path) {
      await act(`Exporting ${format.label}`, async () => {
        const exported = await ipc.export(format.format, path, cidrs);
        info(`Exported ${plural(exported.proxies, "proxy", "proxies")} to ${exported.file}`);
      });
    }
  }

  async function remove(cidrs: string[]) {
    await act(`Removing ${plural(cidrs.length, "subnet", "subnets")}`, async () => {
      rows = await ipc.remove(cidrs);
      view.retain(rows);
      info(`Removed ${plural(cidrs.length, "subnet", "subnets")}`);
    });
  }

  async function setTags(cidr: string, tags: string[]) {
    try {
      const stored = await ipc.setTags(cidr, tags);
      rows = rows.map((row) => (row.cidr === cidr ? { ...row, tags: stored } : row));
    } catch (error) {
      fail(error);
    }
  }

  function applyOwners(book: OwnerBook) {
    owners = book.owners;
    merge(book.rows);
  }

  async function assignOwner(cidrs: string[], owner: string | null) {
    try {
      applyOwners(await ipc.assignOwner(cidrs, owner));
    } catch (error) {
      fail(error);
    }
  }

  async function ownerChange(work: () => Promise<OwnerBook>): Promise<string | null> {
    try {
      applyOwners(await work());
      return null;
    } catch (error) {
      return error instanceof Error ? error.message : String(error);
    }
  }

  function addOwner(name: string, webhook: string | null): Promise<string | null> {
    const assign = ownersOpen?.assign ?? null;
    return ownerChange(async () => {
      const book = await ipc.addOwner(name, webhook);
      return assign ? ipc.assignOwner(assign, name) : book;
    });
  }

  function editOwner(current: string, name: string, webhook: WebhookEdit): Promise<string | null> {
    return ownerChange(() => ipc.editOwner(current, name, webhook));
  }

  function deleteOwner(name: string): Promise<string | null> {
    return ownerChange(() => ipc.deleteOwner(name));
  }

  function openOwners(assign: string[] | null) {
    clearNotice();
    menu = null;
    ownersOpen = { assign };
  }

  function openOwnerMenu(scope: string[], x: number, y: number, trigger: HTMLElement) {
    const current = new Set(rows.filter((row) => scope.includes(row.cidr)).map((row) => row.owner));
    const shared = current.size === 1 ? [...current][0] : undefined;
    menu = {
      x,
      y,
      label: scope.length > 1 ? `Owner of ${plural(scope.length, "subnet", "subnets")}` : `Owner of ${scope[0]}`,
      trigger,
      entries: [
        ...owners.map((owner): MenuEntry => ({
          label: owner.name === shared ? `${owner.name} ✓` : owner.name,
          tone: "plain",
          disabled: owner.name === shared,
          act: () => void assignOwner(scope, owner.name),
        })),
        {
          label: "No owner",
          tone: "plain",
          disabled: shared === null,
          act: () => void assignOwner(scope, null),
        },
        { label: "New owner…", tone: "plain", disabled: false, act: () => openOwners(scope) },
      ],
    };
  }

  async function saveSettings(next: Settings): Promise<string | null> {
    try {
      const current = await ipc.saveSettings(next);
      sheet = sheet && { ...sheet, current };
      info("Settings saved");
      return null;
    } catch (error) {
      return error instanceof Error ? error.message : String(error);
    }
  }

  function openSettings() {
    if (canEdit) {
      clearNotice();
      settingsOpen = true;
    } else if (activity) {
      info(`Settings open when the ${activity.kind} ends`);
    }
  }

  function openExportMenu(trigger: HTMLElement) {
    const bounds = trigger.getBoundingClientRect();
    const scope = view.scope;
    menu = {
      x: bounds.left,
      y: bounds.bottom + 4,
      label: "Export",
      trigger,
      entries: formats.map((format) => ({
        label: format.label,
        tone: "plain",
        disabled: !canExport,
        act: () => void exportAs(format, scope),
      })),
    };
  }

  function openRowMenu(cidr: string, x: number, y: number, trigger: HTMLElement) {
    const scope = view.menuScope(cidr);
    const many = scope.length > 1;
    menu = {
      x,
      y,
      label: many ? plural(scope.length, "subnet", "subnets") : cidr,
      trigger,
      entries: [
        { label: "Check", tone: "plain", disabled: !canEdit, act: () => void start("check", scope) },
        { label: "Probe", tone: "plain", disabled: !idle || probing, act: () => void start("probe", scope) },
        ...formats.map((format): MenuEntry => ({
          label: `Export ${format.label}`,
          tone: "plain",
          disabled: !canExport,
          act: () => void exportAs(format, scope),
        })),
        { label: "Owner…", tone: "plain", disabled: false, act: () => openOwnerMenu(scope, x, y, trigger) },
        {
          label: many ? `Remove ${plural(scope.length, "subnet", "subnets")}` : "Remove",
          tone: "danger",
          disabled: !canEdit,
          act: () => void remove(scope),
        },
      ],
    };
  }

  const blocker = $derived(task ?? (updating ? "Updating" : null));
  const drop = $derived<Drop | null>(dragged && inspectDrop(dragged, blocker));

  function drag(event: DragDrop) {
    if (event.kind === "enter") {
      dragged = event.paths;
    } else if (event.kind === "leave") {
      dragged = null;
    } else if (event.kind === "drop") {
      const verdict = inspectDrop(event.paths, blocker);
      dragged = null;
      if (verdict.refusal) {
        info(verdict.refusal);
      } else {
        void importPaths(event.paths);
      }
    }
  }

  function keydown(event: KeyboardEvent) {
    if (settingsOpen || ownersOpen || menu) {
      return;
    }
    const modified = event.metaKey || event.ctrlKey;
    const key = event.key.toLowerCase();
    const typing = event.target instanceof HTMLInputElement;
    if (modified && key === ",") {
      event.preventDefault();
      openSettings();
    } else if (modified && key === "o") {
      event.preventDefault();
      void openFiles();
    } else if (modified && key === "f") {
      event.preventDefault();
      filterField?.focus();
      filterField?.select();
    } else if (modified && key === "a" && !typing) {
      event.preventDefault();
      view.selectFiltered();
    } else if (key === "escape" && view.selected.size > 0) {
      view.clearSelection();
    }
  }

  async function load() {
    try {
      const [stored, saved, exportable, book] = await Promise.all([ipc.rows(), ipc.settings(), ipc.exportFormats(), ipc.owners()]);
      rows = stored;
      owners = book.owners;
      sheet = saved;
      formats = exportable;
      loaded = true;
      if (saved.current.autoCheck && stored.length > 0) {
        void start("check", null);
      }
    } catch (error) {
      loaded = true;
      fail(error);
    }
  }

  onMount(() => {
    let disposed = false;
    const stops: (() => void)[] = [];
    function keep(stop: () => void) {
      if (disposed) {
        stop();
      } else {
        stops.push(stop);
      }
    }
    void Promise.all([ipc.onProgress(progress).then(keep), ipc.onLocated(located).then(keep), ipc.onDragDrop(drag).then(keep)])
      .catch(fail)
      .then(load);
    ipc.version().then((value) => (version = value), () => {});
    return () => {
      disposed = true;
      clearTimeout(noticeTimer);
      for (const stop of stops) {
        stop();
      }
    };
  });
</script>

<svelte:window onkeydown={keydown} />

<main>
  <Toolbar
    total={rows.length}
    selected={view.selected.size}
    query={view.query}
    bind:filterField
    {canImport}
    {canExport}
    {probeLabel}
    canProbe={probing || (idle && rows.length > 0)}
    onClear={() => view.clearSelection()}
    onQuery={(query) => view.setQuery(query)}
    onOpen={() => void openFiles()}
    onExport={openExportMenu}
    onProbe={probeOrStop}
  />
  {#if drop}
    <DropOverlay {drop} />
  {/if}
  <div class="content">
    {#if loaded && rows.length === 0}
      <DropZone disabled={!canImport} onOpen={() => void openFiles()} />
    {:else if loaded}
      <SubnetTable {view} checking={(cidr) => pending.has(cidr)} onMenu={openRowMenu} onOwner={(cidr, x, y, trigger) => openOwnerMenu(view.menuScope(cidr), x, y, trigger)} onTags={(cidr, tags) => void setTags(cidr, tags)} />
      {#if view.ordered.length === 0}
        <div class="no-match">
          <p>{view.query.trim() ? `No subnets match "${view.query.trim()}"` : `No ${view.status} subnets`}</p>
          <button type="button" class="button" onclick={() => view.clearFilter()}>Clear filter</button>
        </div>
      {/if}
    {/if}
  </div>
  <BottomBar
    {activity}
    task={task ?? (locating ? "Locating countries" : null)}
    {notice}
    tally={rows.length > 0 ? view.tally : null}
    status={view.status}
    range={view.ordered.length > 0 ? view.range : null}
    canPrevious={view.currentPage > 0}
    canNext={view.currentPage < view.pageCount - 1}
    canSettings={canEdit}
    {version}
    onStatus={(status) => view.toggleStatus(status)}
    onStop={() => void stop()}
    onPrevious={() => view.previousPage()}
    onNext={() => view.nextPage()}
    onSettings={openSettings}
    onOwners={() => openOwners(null)}
    onRepository={() => void ipc.openRepository().catch(fail)}
  >
    {#snippet update()}
      <UpdateControl
        disabled={activity !== null || task !== null}
        onBusy={(value) => (updating = value)}
        onInfo={info}
        onError={fail}
      />
    {/snippet}
  </BottomBar>
  {#if ownersOpen}
    <OwnersDialog
      {owners}
      adding={ownersOpen.assign !== null}
      onAdd={addOwner}
      onEdit={editOwner}
      onDelete={deleteOwner}
      onClose={() => (ownersOpen = null)}
    />
  {/if}
  {#if settingsOpen && sheet}
    <SettingsDialog {sheet} onSave={saveSettings} onClose={() => (settingsOpen = false)} />
  {/if}
  {#if menu}
    <Menu x={menu.x} y={menu.y} label={menu.label} entries={menu.entries} trigger={menu.trigger} onDismiss={() => (menu = null)} />
  {/if}
</main>

<style>
  main {
    display: flex;
    flex-direction: column;
    height: 100%;
  }

  .content {
    position: relative;
    display: flex;
    flex: 1;
    flex-direction: column;
    min-height: 0;
    overflow: hidden;
  }

  .no-match {
    position: absolute;
    inset: var(--height-head) 0 0;
    display: flex;
    flex-direction: column;
    align-items: center;
    justify-content: center;
    gap: 12px;
    color: var(--color-muted);
  }

  .no-match p {
    margin: 0;
  }
</style>
