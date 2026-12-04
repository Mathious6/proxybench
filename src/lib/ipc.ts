import { getVersion } from "@tauri-apps/api/app";
import { invoke } from "@tauri-apps/api/core";
import { listen } from "@tauri-apps/api/event";
import { getCurrentWebview } from "@tauri-apps/api/webview";
import { open, save } from "@tauri-apps/plugin-dialog";
import { openUrl } from "@tauri-apps/plugin-opener";
import { relaunch } from "@tauri-apps/plugin-process";
import { check as checkUpdate } from "@tauri-apps/plugin-updater";
import { fixtureBackend } from "./fixture";

export type HealthStatus = "alive" | "partial" | "dead";

export type Failure = "unreachable" | "closed" | "auth" | "rejected" | "timeout" | "tls" | "origin";

export type Health = {
  status: HealthStatus;
  ok: number;
  tested: number;
  failures: Partial<Record<Failure, number>>;
  at: number;
};

export type Probe = {
  at: number;
  ok: number;
  tested: number;
  connectP50: number | null;
  connectP95: number | null;
  ttfbP50: number | null;
  ttfbP95: number | null;
};

export type SubnetRow = {
  cidr: string;
  country: string | null;
  quantity: number;
  owner: string | null;
  tags: string[];
  health: Health | null;
  probe: Probe | null;
};

export type Owner = { name: string; webhookHost: string | null; subnets: number };

export type OwnerBook = { owners: Owner[]; rows: SubnetRow[] };

export type WebhookEdit = { kind: "keep" } | { kind: "clear" } | { kind: "set"; url: string };

export type Settings = {
  target: string;
  inFlight: number;
  startsPerSecond: number;
  timeoutSeconds: number;
  autoCheck: boolean;
  checkSample: number;
};

export type NumericSetting = "inFlight" | "startsPerSecond" | "timeoutSeconds" | "checkSample";

export type Bounds = { min: number; max: number };

export type Limits = Record<NumericSetting, Bounds>;

export type SettingsSheet = {
  current: Settings;
  defaults: Settings;
  limits: Limits;
};

export type ImportReport = {
  rows: SubnetRow[];
  added: string[];
  grown: string[];
  skipped: number;
  locating: boolean;
};

export type RunKind = "check" | "probe";

export type RunProgress = {
  kind: RunKind;
  done: number;
  total: number;
  etaSeconds: number | null;
  rows: SubnetRow[];
};

export type RunSummary = {
  kind: RunKind;
  stopped: boolean;
  rows: SubnetRow[];
};

export type ExportFormat = "text" | "aycd";

export type Destination = { kind: "folder" } | { kind: "file"; extension: string; defaultName: string };

export type FormatSheet = { format: ExportFormat; label: string; destination: Destination };

export type Exported = { proxies: number; file: string };

export type DragDrop = { kind: "enter"; paths: string[] } | { kind: "over" } | { kind: "leave" } | { kind: "drop"; paths: string[] };

export type AvailableUpdate = {
  version: string;
  install: (onProgress: (fraction: number | null) => void) => Promise<void>;
};

export type Backend = {
  rows: () => Promise<SubnetRow[]>;
  importPaths: (paths: string[]) => Promise<ImportReport>;
  setTags: (cidr: string, tags: string[]) => Promise<string[]>;
  remove: (cidrs: string[]) => Promise<SubnetRow[]>;
  owners: () => Promise<OwnerBook>;
  addOwner: (name: string, webhook: string | null) => Promise<OwnerBook>;
  editOwner: (current: string, name: string, webhook: WebhookEdit) => Promise<OwnerBook>;
  deleteOwner: (name: string) => Promise<OwnerBook>;
  assignOwner: (cidrs: string[], owner: string | null) => Promise<OwnerBook>;
  settings: () => Promise<SettingsSheet>;
  saveSettings: (settings: Settings) => Promise<Settings>;
  check: (cidrs: string[] | null) => Promise<RunSummary>;
  probe: (cidrs: string[] | null) => Promise<RunSummary>;
  stop: () => Promise<void>;
  exportFormats: () => Promise<FormatSheet[]>;
  export: (format: ExportFormat, path: string, cidrs: string[] | null) => Promise<Exported>;
  onProgress: (handler: (progress: RunProgress) => void) => Promise<() => void>;
  onLocated: (handler: (rows: SubnetRow[]) => void) => Promise<() => void>;
  onDragDrop: (handler: (event: DragDrop) => void) => Promise<() => void>;
  pickFiles: () => Promise<string[] | null>;
  pickDestination: (sheet: FormatSheet) => Promise<string | null>;
  version: () => Promise<string>;
  openRepository: () => Promise<void>;
  findUpdate: () => Promise<AvailableUpdate | null>;
};

export const REPOSITORY = "https://github.com/Mathious6/proxybench";

const tauriBackend: Backend = {
  rows: () => invoke("rows"),
  importPaths: (paths) => invoke("import_paths", { paths }),
  setTags: (cidr, tags) => invoke("set_tags", { cidr, tags }),
  remove: (cidrs) => invoke("remove", { cidrs }),
  owners: () => invoke("owners"),
  addOwner: (name, webhook) => invoke("add_owner", { name, webhook }),
  editOwner: (current, name, webhook) => invoke("edit_owner", { current, name, webhook }),
  deleteOwner: (name) => invoke("delete_owner", { name }),
  assignOwner: (cidrs, owner) => invoke("assign_owner", { cidrs, owner }),
  settings: () => invoke("settings"),
  saveSettings: (settings) => invoke("save_settings", { settings }),
  check: (cidrs) => invoke("check", { cidrs }),
  probe: (cidrs) => invoke("probe", { cidrs }),
  stop: () => invoke("stop"),
  exportFormats: () => invoke("export_formats"),
  export: (format, path, cidrs) => invoke("export", { format, path, cidrs }),
  onProgress: (handler) => listen<RunProgress>("run-progress", (event) => handler(event.payload)),
  onLocated: (handler) => listen<SubnetRow[]>("countries-located", (event) => handler(event.payload)),
  onDragDrop: (handler) =>
    getCurrentWebview().onDragDropEvent((event) => {
      const payload = event.payload;
      if (payload.type === "enter") {
        handler({ kind: "enter", paths: payload.paths });
      } else if (payload.type === "drop") {
        handler({ kind: "drop", paths: payload.paths });
      } else if (payload.type === "leave") {
        handler({ kind: "leave" });
      } else {
        handler({ kind: "over" });
      }
    }),
  pickFiles: async () => {
    const picked = await open({ multiple: true, filters: [{ name: "Proxy lists", extensions: ["txt"] }] });
    if (picked === null) {
      return null;
    }
    return Array.isArray(picked) ? picked : [picked];
  },
  pickDestination: async ({ label, destination }) => {
    if (destination.kind === "file") {
      return save({
        title: `Export ${label}`,
        defaultPath: destination.defaultName,
        filters: [{ name: label, extensions: [destination.extension] }],
      });
    }
    const picked = await open({ directory: true, title: `Export ${label}` });
    return Array.isArray(picked) ? (picked[0] ?? null) : picked;
  },
  version: () => getVersion(),
  openRepository: () => openUrl(REPOSITORY),
  findUpdate: async () => {
    const update = await checkUpdate({ timeout: 30_000 });
    if (!update) {
      return null;
    }
    return {
      version: update.version,
      install: async (onProgress) => {
        let downloaded = 0;
        let total: number | null = null;
        await update.downloadAndInstall(
          (event) => {
            if (event.event === "Started") {
              total = event.data.contentLength ?? null;
            } else if (event.event === "Progress") {
              downloaded += event.data.chunkLength;
            } else {
              downloaded = total ?? downloaded;
            }
            onProgress(total ? Math.min(1, downloaded / total) : null);
          },
          { timeout: 10 * 60 * 1000 },
        );
        await relaunch();
      },
    };
  },
};

export const ipc: Backend = "__TAURI_INTERNALS__" in window ? tauriBackend : fixtureBackend();
