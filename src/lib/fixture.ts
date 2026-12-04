import {
  REPOSITORY,
  type Backend,
  type FormatSheet,
  type Health,
  type HealthStatus,
  type Probe,
  type RunKind,
  type RunProgress,
  type RunSummary,
  type Limits,
  type NumericSetting,
  type OwnerBook,
  type Settings,
  type SubnetRow,
} from "./ipc";

type Run = { kind: RunKind; stopped: boolean; finished: Promise<RunSummary> };

const DEFAULTS: Settings = {
  target: "https://cp.cloudflare.com/generate_204",
  inFlight: 128,
  startsPerSecond: 20,
  timeoutSeconds: 5,
  autoCheck: true,
  checkSample: 2,
};

const FORMATS: FormatSheet[] = [
  { format: "text", label: "TXT files", destination: { kind: "folder" } },
  { format: "aycd", label: "AYCD JSON", destination: { kind: "file", extension: "json", defaultName: "proxybench-aycd.json" } },
];

const LIMITS: Limits = {
  inFlight: { min: 8, max: 1024 },
  startsPerSecond: { min: 1, max: 500 },
  timeoutSeconds: { min: 1, max: 30 },
  checkSample: { min: 1, max: 10 },
};

const LABELS: Record<NumericSetting, string> = {
  inFlight: "In flight",
  startsPerSecond: "Starts per second",
  timeoutSeconds: "Timeout seconds",
  checkSample: "Check sample",
};

function validateSettings(next: Settings): string | null {
  for (const key of Object.keys(LIMITS) as NumericSetting[]) {
    const { min, max } = LIMITS[key];
    if (!Number.isInteger(next[key]) || next[key] < min || next[key] > max) {
      return `${LABELS[key]} must be between ${min} and ${max}.`;
    }
  }
  try {
    const url = new URL(next.target.trim());
    if (url.protocol !== "https:" || !url.hostname) {
      return "Enter an HTTPS URL.";
    }
    if (url.username || url.password) {
      return "The target URL must not include credentials.";
    }
  } catch {
    return "Enter an HTTPS URL.";
  }
  return null;
}

const PROBED_AT = Date.UTC(2026, 9, 28, 14, 30);
const COUNTRIES = ["US", "GB", "DE", "NL", "FR", "CA", "JP", "SG", null];
type FixtureOwner = { name: string; webhookHost: string | null };

const OWNERS: FixtureOwner[] = [
  { name: "owner-a", webhookHost: "hooks.example.com" },
  { name: "owner-b", webhookHost: null },
];

const TAGS = [["residential"], ["mobile", "eu"], [], ["checkout"], [], ["backup"], ["stable", "us"], [], ["retail"]];

function cidrAt(index: number): string {
  if (index < 30) {
    return `198.18.${index * 7}.0/24`;
  }
  if (index < 33) {
    return `198.19.${(index - 30) * 11}.0/24`;
  }
  return ["192.0.2.0/24", "198.51.100.0/24", "203.0.113.0/24"][index - 33];
}

function quality(cidr: string): number {
  const seed = cidr.split("").reduce((sum, char) => (sum * 31 + char.charCodeAt(0)) % 9973, 7);
  const band = seed % 10;
  if (band < 6) {
    return 0.86 + (seed % 14) / 100;
  }
  if (band < 8) {
    return 0.35 + (seed % 40) / 100;
  }
  return 0;
}

function latency(cidr: string): number {
  const seed = cidr.split("").reduce((sum, char) => (sum * 37 + char.charCodeAt(0)) % 7919, 3);
  return [140, 210, 320, 460, 720, 1680][seed % 6] + (seed % 50);
}

function status(ok: number, tested: number): HealthStatus {
  if (ok === 0) {
    return "dead";
  }
  return ok / tested >= 0.8 ? "alive" : "partial";
}

function measure(row: SubnetRow, at: number): Probe {
  const tested = row.quantity;
  const ok = Math.round(tested * quality(row.cidr));
  const base = latency(row.cidr);
  const alive = ok > 0;
  return {
    at,
    ok,
    tested,
    connectP50: alive ? base : null,
    connectP95: alive ? Math.round(base * 1.6) : null,
    ttfbP50: alive ? base + 160 : null,
    ttfbP95: alive ? Math.round((base + 160) * 1.7) : null,
  };
}

function health(ok: number, tested: number, at: number): Health {
  const failed = tested - ok;
  const timeout = Math.ceil(failed / 2);
  const failures = failed === 0 ? {} : { timeout, closed: failed - timeout };
  return { status: status(ok, tested), ok, tested, failures, at };
}

function sampleHealth(row: SubnetRow, sample: number, at: number): Health {
  const tested = Math.min(sample, row.quantity);
  return health(Math.round(tested * quality(row.cidr)), tested, at);
}

function seedRows(): SubnetRow[] {
  return Array.from({ length: 36 }, (_, index) => {
    const cidr = cidrAt(index);
    const row: SubnetRow = {
      cidr,
      country: COUNTRIES[index % COUNTRIES.length],
      quantity: 12 + ((index * 37) % 240),
      owner: index % 3 === 2 ? null : OWNERS[index % 3].name,
      tags: TAGS[index % TAGS.length],
      health: null,
      probe: null,
    };
    if (index % 4 !== 3) {
      row.probe = measure(row, PROBED_AT - index * 3_600_000);
      row.health = health(row.probe.ok, row.probe.tested, row.probe.at);
    }
    return row;
  });
}

function sleep(ms: number): Promise<void> {
  return new Promise((resolve) => setTimeout(resolve, ms));
}

function copy<T>(value: T): T {
  return structuredClone(value);
}

export function fixtureBackend(): Backend {
  const params = new URLSearchParams(window.location.search);
  let rows: SubnetRow[] = params.get("empty") === "1" ? [] : seedRows();
  let owners: FixtureOwner[] = params.get("empty") === "1" ? [] : copy(OWNERS);
  let settings: Settings = { ...DEFAULTS };
  let imports = 0;
  let active: Run | null = null;
  const listeners = new Set<(progress: RunProgress) => void>();
  const located = new Set<(rows: SubnetRow[]) => void>();

  function scope(cidrs: string[] | null): SubnetRow[] {
    return cidrs ? rows.filter((row) => cidrs.includes(row.cidr)) : rows;
  }

  function ownerBook(): OwnerBook {
    const sorted = [...owners].sort((a, b) => a.name.toLowerCase().localeCompare(b.name.toLowerCase()));
    return copy({
      owners: sorted.map((owner) => ({ ...owner, subnets: rows.filter((row) => row.owner === owner.name).length })),
      rows,
    });
  }

  function ownerNamed(name: string): FixtureOwner {
    const found = owners.find((owner) => owner.name.toLowerCase() === name.trim().toLowerCase());
    if (!found) {
      throw "That owner no longer exists.";
    }
    return found;
  }

  function cleanName(raw: string, current: FixtureOwner | null): string {
    const name = raw.trim();
    if (!name || name.length > 32) {
      throw "Owner names are at most 32 printable characters.";
    }
    if (owners.some((owner) => owner !== current && owner.name.toLowerCase() === name.toLowerCase())) {
      throw `An owner named ${name} already exists.`;
    }
    return name;
  }

  function webhookHost(url: string): string {
    try {
      const parsed = new URL(url.trim());
      if (parsed.protocol === "https:" && parsed.hostname && !parsed.username) {
        return parsed.hostname;
      }
    } catch {}
    throw "Enter an HTTPS webhook URL.";
  }

  function replace(next: SubnetRow) {
    rows = rows.map((row) => (row.cidr === next.cidr ? next : row));
  }

  function emit(progress: RunProgress) {
    for (const listener of listeners) {
      listener(copy(progress));
    }
  }

  function start(kind: RunKind, work: (run: Run) => Promise<SubnetRow[]>): Promise<RunSummary> {
    const run: Run = { kind, stopped: false, finished: Promise.resolve({ kind, stopped: false, rows: [] }) };
    run.finished = work(run)
      .then((done) => ({ kind, stopped: run.stopped, rows: copy(done) }))
      .finally(() => {
        if (active === run) {
          active = null;
        }
      });
    active = run;
    return run.finished;
  }

  async function check(cidrs: string[] | null): Promise<RunSummary> {
    if (active) {
      throw "A run is already in progress.";
    }
    const targets = scope(cidrs).map((row) => row.cidr);
    return start("check", async (run) => {
      const done: SubnetRow[] = [];
      const begun = Date.now();
      for (const cidr of targets) {
        await sleep(90);
        if (run.stopped) {
          break;
        }
        const row = rows.find((candidate) => candidate.cidr === cidr);
        if (!row) {
          continue;
        }
        const next = { ...row, health: sampleHealth(row, settings.checkSample, Date.now()) };
        replace(next);
        done.push(next);
        const rate = done.length / ((Date.now() - begun) / 1000);
        emit({ kind: "check", done: done.length, total: targets.length, etaSeconds: Math.round((targets.length - done.length) / rate), rows: [next] });
      }
      return done;
    });
  }

  async function probe(cidrs: string[] | null): Promise<RunSummary> {
    if (active?.kind === "probe") {
      throw "A probe is already running.";
    }
    if (active) {
      active.stopped = true;
      await active.finished;
    }
    const targets = scope(cidrs).map((row) => row.cidr);
    const total = scope(cidrs).reduce((sum, row) => sum + row.quantity, 0);
    return start("probe", async (run) => {
      const done: SubnetRow[] = [];
      let proxies = 0;
      const begun = Date.now();
      for (const cidr of targets) {
        const row = rows.find((candidate) => candidate.cidr === cidr);
        if (!row) {
          continue;
        }
        await sleep(40 + row.quantity);
        if (run.stopped) {
          break;
        }
        const measured = measure(row, Date.now());
        const next: SubnetRow = {
          ...row,
          country: row.country ?? "US",
          probe: measured,
          health: health(measured.ok, measured.tested, measured.at),
        };
        replace(next);
        done.push(next);
        proxies += row.quantity;
        const rate = proxies / ((Date.now() - begun) / 1000);
        emit({ kind: "probe", done: proxies, total, etaSeconds: Math.round((total - proxies) / rate), rows: [next] });
      }
      return done;
    });
  }

  return {
    rows: async () => copy(rows),
    importPaths: async (paths) => {
      await sleep(200);
      imports += 1;
      const added = [`198.19.${100 + imports * 2}.0/24`, `198.19.${101 + imports * 2}.0/24`];
      const grown = rows.length > 0 ? [rows[imports % rows.length].cidr] : [];
      rows = rows.map((row) => (grown.includes(row.cidr) ? { ...row, quantity: row.quantity + 10, health: null, probe: null } : row));
      rows = [...rows, ...added.map((cidr) => ({ cidr, country: null, quantity: 24 + paths.length, owner: null, tags: [], health: null, probe: null }))];
      setTimeout(() => {
        rows = rows.map((row) => (added.includes(row.cidr) ? { ...row, country: "NL" } : row));
        for (const listener of located) {
          listener(copy(rows));
        }
      }, 1500);
      return { rows: copy(rows), added, grown, skipped: 3, locating: true };
    },
    setTags: async (cidr, tags) => {
      const clean: string[] = [];
      for (const tag of tags.map((value) => value.trim()).filter(Boolean)) {
        if (!clean.some((kept) => kept.toLowerCase() === tag.toLowerCase())) {
          clean.push(tag);
        }
      }
      rows = rows.map((row) => (row.cidr === cidr ? { ...row, tags: clean } : row));
      return clean;
    },
    remove: async (cidrs) => {
      if (active) {
        throw "Stop the run before removing subnets.";
      }
      rows = rows.filter((row) => !cidrs.includes(row.cidr));
      return copy(rows);
    },
    owners: async () => ownerBook(),
    addOwner: async (raw, webhook) => {
      const name = cleanName(raw, null);
      const host = webhook?.trim() ? webhookHost(webhook) : null;
      owners = [...owners, { name, webhookHost: host }];
      return ownerBook();
    },
    editOwner: async (current, raw, webhook) => {
      const owner = ownerNamed(current);
      const name = cleanName(raw, owner);
      const host = webhook.kind === "keep" ? owner.webhookHost : webhook.kind === "clear" ? null : webhookHost(webhook.url);
      rows = rows.map((row) => (row.owner === owner.name ? { ...row, owner: name } : row));
      owners = owners.map((item) => (item === owner ? { name, webhookHost: host } : item));
      return ownerBook();
    },
    deleteOwner: async (name) => {
      const owner = ownerNamed(name);
      owners = owners.filter((item) => item !== owner);
      rows = rows.map((row) => (row.owner === owner.name ? { ...row, owner: null } : row));
      return ownerBook();
    },
    assignOwner: async (cidrs, name) => {
      const owner = name === null ? null : ownerNamed(name).name;
      rows = rows.map((row) => (cidrs.includes(row.cidr) ? { ...row, owner } : row));
      return ownerBook();
    },
    settings: async () => copy({ current: settings, defaults: DEFAULTS, limits: LIMITS }),
    saveSettings: async (next) => {
      await sleep(120);
      const error = validateSettings(next);
      if (error) {
        throw error;
      }
      settings = { ...next, target: next.target.trim() };
      return { ...settings };
    },
    check,
    probe,
    stop: async () => {
      if (active) {
        active.stopped = true;
      }
    },
    exportFormats: async () => copy(FORMATS),
    export: async (format, _path, cidrs) => {
      await sleep(150);
      const scoped = scope(cidrs);
      const proxies = scoped.reduce((sum, row) => sum + row.quantity, 0);
      const file = format === "aycd" ? "proxybench-aycd.json" : scoped.length === 1 ? `${scoped[0].cidr.replace("/", "_")}.txt` : "bundle.zip";
      return { proxies, file };
    },
    onProgress: async (handler) => {
      listeners.add(handler);
      return () => listeners.delete(handler);
    },
    onLocated: async (handler) => {
      located.add(handler);
      return () => located.delete(handler);
    },
    onDragDrop: async (handler) => {
      let depth = 0;
      const enter = (event: DragEvent) => {
        event.preventDefault();
        depth += 1;
        if (depth === 1) {
          const items = [...(event.dataTransfer?.items ?? [])];
          handler({ kind: "enter", paths: items.map((item, index) => (item.type === "text/plain" ? `list-${index}.txt` : `file-${index}.${item.type.split("/")[1] || "bin"}`)) });
        }
      };
      const over = (event: DragEvent) => {
        event.preventDefault();
        handler({ kind: "over" });
      };
      const leave = () => {
        depth = Math.max(0, depth - 1);
        if (depth === 0) {
          handler({ kind: "leave" });
        }
      };
      const drop = (event: DragEvent) => {
        event.preventDefault();
        depth = 0;
        handler({ kind: "drop", paths: [...(event.dataTransfer?.files ?? [])].map((file) => file.name) });
      };
      window.addEventListener("dragenter", enter);
      window.addEventListener("dragover", over);
      window.addEventListener("dragleave", leave);
      window.addEventListener("drop", drop);
      return () => {
        window.removeEventListener("dragenter", enter);
        window.removeEventListener("dragover", over);
        window.removeEventListener("dragleave", leave);
        window.removeEventListener("drop", drop);
      };
    },
    pickFiles: async () => ["proxies.txt"],
    pickDestination: async (sheet) => (sheet.destination.kind === "file" ? sheet.destination.defaultName : "exports"),
    version: async () => __APP_VERSION__,
    openRepository: async () => {
      window.open(REPOSITORY, "_blank", "noopener");
    },
    findUpdate: async () => {
      await sleep(400);
      return null;
    },
  };
}
