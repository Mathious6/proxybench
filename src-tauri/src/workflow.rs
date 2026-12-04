use std::collections::{BTreeSet, HashMap};
use std::net::Ipv4Addr;
use std::time::{Duration, Instant};

use crate::clock;
use crate::country;
use crate::health::Status;
use crate::inventory::{Bucket, Stamp};
use crate::probe;
use crate::run::{self, Ending, Limits, Progress, Workload};
use crate::sample;
use crate::state::AppState;
use crate::subnet::Subnet;
use crate::wire::{RunKind, RunProgress, RunSummary, SubnetRow};

const PROGRESS_INTERVAL: Duration = Duration::from_millis(100);

pub trait RunObserver: Sync {
    fn progress(&self, progress: RunProgress);

    fn finished(&self, _report: &RunReport) {}
}

impl<F: Fn(RunProgress) + Sync> RunObserver for F {
    fn progress(&self, progress: RunProgress) {
        self(progress)
    }
}

#[derive(Clone, Debug, PartialEq)]
pub struct RunReport {
    pub kind: RunKind,
    pub stopped: bool,
    pub changes: Vec<HealthChange>,
}

#[derive(Clone, Debug, PartialEq)]
pub struct HealthChange {
    pub subnet: Subnet,
    pub from: Option<Status>,
    pub to: Status,
}

pub async fn check(
    state: &AppState,
    cidrs: Option<Vec<String>>,
    observer: &impl RunObserver,
) -> Result<RunSummary, String> {
    let guard = state.slot.begin_check()?;
    let settings = state.settings()?;
    let buckets = state.inventory()?.scope(cidrs)?;
    let workloads = buckets
        .iter()
        .map(|bucket| Workload {
            subnet: bucket.subnet,
            proxies: sample::evenly(&bucket.proxies, settings.check_sample),
        })
        .collect();
    let target = settings.target.clone();
    let timeout = settings.timeout();
    let mut pace = Pace::new(state, RunKind::Check, &buckets, observer);
    let ending = run::schedule(
        workloads,
        Limits::from(&settings),
        guard.cancel.clone(),
        move |proxy| {
            let target = target.clone();
            async move { probe::check(&proxy, &target, timeout).await }
        },
        |progress| pace.record(progress),
    )
    .await;
    summarize(state, RunKind::Check, &buckets, ending, observer)
}

pub async fn probe(
    state: &AppState,
    cidrs: Option<Vec<String>>,
    observer: &impl RunObserver,
) -> Result<RunSummary, String> {
    let guard = state.slot.begin_probe().await?;
    let settings = state.settings()?;
    let buckets = state.inventory()?.scope(cidrs)?;
    if buckets.is_empty() {
        return Err("Import proxies before probing.".into());
    }
    let workloads = buckets
        .iter()
        .map(|bucket| Workload {
            subnet: bucket.subnet,
            proxies: bucket.proxies.clone(),
        })
        .collect();
    let target = settings.target.clone();
    let timeout = settings.timeout();
    let tls = probe::connector();
    let mut pace = Pace::new(state, RunKind::Probe, &buckets, observer);
    let ending = run::schedule(
        workloads,
        Limits::from(&settings),
        guard.cancel.clone(),
        move |proxy| {
            let target = target.clone();
            let tls = tls.clone();
            async move { probe::measure(&proxy, &target, &tls, timeout).await }
        },
        |progress| pace.record(progress),
    )
    .await;
    summarize(state, RunKind::Probe, &buckets, ending, observer)
}

pub async fn locate(state: &AppState, hosts: Vec<Ipv4Addr>) -> Result<Vec<SubnetRow>, String> {
    let countries = tauri::async_runtime::spawn_blocking(move || country::lookup(&hosts))
        .await
        .map_err(|err| err.to_string())?;
    state.update_inventory(|inventory| inventory.record_countries(&countries))?;
    state.rows()
}

struct Pace<'a, O: RunObserver> {
    state: &'a AppState,
    kind: RunKind,
    stamps: HashMap<Subnet, Stamp>,
    observer: &'a O,
    dirty: BTreeSet<Subnet>,
    last: Option<Instant>,
}

impl<'a, O: RunObserver> Pace<'a, O> {
    fn new(state: &'a AppState, kind: RunKind, scope: &[Bucket], observer: &'a O) -> Self {
        Self {
            state,
            kind,
            stamps: scope
                .iter()
                .map(|bucket| (bucket.subnet, bucket.stamp()))
                .collect(),
            observer,
            dirty: BTreeSet::new(),
            last: None,
        }
    }

    fn record(&mut self, progress: Progress) {
        let at = clock::now_ms();
        let Some(stamp) = self.stamps.get(&progress.subnet).copied() else {
            return;
        };
        let Ok(mut inventory) = self.state.inventory() else {
            return;
        };
        match self.kind {
            RunKind::Check => inventory.record_check(stamp, progress.tally.health(at)),
            RunKind::Probe => {
                inventory.record_probe(stamp, progress.tally.probe(at), progress.tally.health(at))
            }
        }
        drop(inventory);
        self.dirty.insert(progress.subnet);
        let due = self
            .last
            .is_none_or(|last| last.elapsed() >= PROGRESS_INTERVAL);
        if due || progress.done == progress.total {
            self.flush(&progress);
        }
    }

    fn flush(&mut self, progress: &Progress) {
        let rows = {
            let (Ok(inventory), Ok(tags)) = (self.state.inventory(), self.state.tags()) else {
                return;
            };
            self.dirty
                .iter()
                .filter_map(|subnet| inventory.get(*subnet))
                .map(|bucket| SubnetRow::new(bucket, &tags))
                .collect()
        };
        self.dirty.clear();
        self.last = Some(Instant::now());
        self.observer.progress(RunProgress {
            kind: self.kind,
            done: progress.done,
            total: progress.total,
            eta_seconds: progress.eta_seconds,
            rows,
        });
    }
}

fn summarize(
    state: &AppState,
    kind: RunKind,
    scope: &[Bucket],
    ending: Ending,
    observer: &impl RunObserver,
) -> Result<RunSummary, String> {
    state.persist_inventory()?;
    let inventory = state.inventory()?;
    let tags = state.tags()?;
    let mut rows = Vec::new();
    let mut changes = Vec::new();
    for before in scope {
        let Some(after) = inventory.get(before.subnet) else {
            continue;
        };
        rows.push(SubnetRow::new(after, &tags));
        if after.revision != before.revision {
            continue;
        }
        let from = before.health.map(|health| health.status);
        if let Some(to) = after.health.map(|health| health.status) {
            if from != Some(to) {
                changes.push(HealthChange {
                    subnet: before.subnet,
                    from,
                    to,
                });
            }
        }
    }
    let stopped = ending == Ending::Stopped;
    observer.finished(&RunReport {
        kind,
        stopped,
        changes,
    });
    Ok(RunSummary {
        kind,
        stopped,
        rows,
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::net::Ipv4Addr;
    use std::sync::Mutex;
    use std::time::Duration;

    use tokio::io::{AsyncReadExt, AsyncWriteExt};
    use tokio::net::TcpListener;

    use crate::health::Status;
    use crate::proxy::ProxyLine;
    use crate::settings::Settings;
    use crate::subnet::Group;
    use crate::subnet::Subnet;

    fn temp_state() -> (std::path::PathBuf, AppState) {
        let dir = std::env::temp_dir().join(format!(
            "proxybench-workflow-{}-{}",
            std::process::id(),
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .unwrap()
                .as_nanos()
        ));
        let state = AppState::open(&dir).unwrap();
        let settings: Settings = serde_json::from_str(
            r#"{"target":"https://localhost/","timeoutSeconds":2,"checkSample":2}"#,
        )
        .unwrap();
        state.replace_settings(settings).unwrap();
        (dir, state)
    }

    fn local_proxy(port: u16) -> ProxyLine {
        ProxyLine {
            host: Ipv4Addr::LOCALHOST,
            port,
            username: "user".into(),
            password: "pass".into(),
            source: format!("127.0.0.1:{port}:user:pass"),
        }
    }

    fn stock(state: &AppState, ports: &[u16]) {
        let group = Group {
            subnet: Subnet::from_host(Ipv4Addr::LOCALHOST),
            proxies: ports.iter().map(|port| local_proxy(*port)).collect(),
        };
        state
            .update_inventory(|inventory| inventory.merge(vec![group]))
            .unwrap();
    }

    async fn serve_connect(listener: TcpListener, reply: &'static [u8]) {
        loop {
            let (mut stream, _) = listener.accept().await.unwrap();
            tokio::spawn(async move {
                let mut seen = Vec::new();
                let mut byte = [0u8; 1];
                while !seen.ends_with(b"\r\n\r\n") {
                    if stream.read_exact(&mut byte).await.is_err() {
                        return;
                    }
                    seen.push(byte[0]);
                }
                let _ = stream.write_all(reply).await;
                let mut rest = Vec::new();
                let _ = stream.read_to_end(&mut rest).await;
            });
        }
    }

    async fn proxy_port(reply: &'static [u8]) -> u16 {
        let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let port = listener.local_addr().unwrap().port();
        tokio::spawn(serve_connect(listener, reply));
        port
    }

    #[tokio::test]
    async fn check_marks_a_subnet_alive_and_emits_each_updated_row() {
        let (dir, state) = temp_state();
        let ports = [
            proxy_port(b"HTTP/1.1 200 Connection Established\r\n\r\n").await,
            proxy_port(b"HTTP/1.1 200 Connection Established\r\n\r\n").await,
            proxy_port(b"HTTP/1.1 200 Connection Established\r\n\r\n").await,
        ];
        stock(&state, &ports);
        let events = Mutex::new(Vec::new());
        let summary = check(&state, None, &|progress| {
            events.lock().unwrap().push(progress)
        })
        .await
        .unwrap();
        assert!(!summary.stopped);
        assert_eq!(summary.kind, RunKind::Check);
        assert_eq!(summary.rows.len(), 1);
        let health = summary.rows[0].health.unwrap();
        assert_eq!(
            (health.status, health.ok, health.tested),
            (Status::Alive, 2, 2)
        );
        assert!(summary.rows[0].probe.is_none());
        let events = events.lock().unwrap();
        assert_eq!(events.len(), 2);
        assert_eq!(events[0].rows[0].health.unwrap().tested, 1);
        assert_eq!((events[1].done, events[1].total), (2, 2));
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[tokio::test]
    async fn progress_is_coalesced_and_ends_on_the_last_sample() {
        let (dir, state) = temp_state();
        let settings: Settings = serde_json::from_str(
            r#"{"target":"https://localhost/","timeoutSeconds":2,"checkSample":10}"#,
        )
        .unwrap();
        state.replace_settings(settings).unwrap();
        let mut ports = Vec::new();
        for _ in 0..10 {
            ports.push(proxy_port(b"HTTP/1.1 200 Connection Established\r\n\r\n").await);
        }
        stock(&state, &ports);
        let events = Mutex::new(Vec::new());
        check(&state, None, &|progress| {
            events.lock().unwrap().push(progress)
        })
        .await
        .unwrap();
        let events = events.lock().unwrap();
        assert!(events.len() < 10, "{} events", events.len());
        let last = events.last().unwrap();
        assert_eq!((last.done, last.total), (10, 10));
        assert_eq!(last.rows[0].health.unwrap().tested, 10);
        let _ = std::fs::remove_dir_all(&dir);
    }

    struct Reports(Mutex<Vec<RunReport>>);

    impl RunObserver for Reports {
        fn progress(&self, _progress: RunProgress) {}

        fn finished(&self, report: &RunReport) {
            self.0.lock().unwrap().push(report.clone());
        }
    }

    #[tokio::test]
    async fn finished_reports_health_changes_only() {
        let (dir, state) = temp_state();
        let port = proxy_port(b"HTTP/1.1 200 Connection Established\r\n\r\n").await;
        stock(&state, &[port]);
        let reports = Reports(Mutex::new(Vec::new()));
        check(&state, None, &reports).await.unwrap();
        check(&state, None, &reports).await.unwrap();
        let reports = reports.0.into_inner().unwrap();
        let subnet = Subnet::from_host(Ipv4Addr::LOCALHOST);
        assert_eq!(
            reports[0].changes,
            vec![HealthChange {
                subnet,
                from: None,
                to: Status::Alive
            }]
        );
        assert!(reports[1].changes.is_empty());
        assert_eq!(
            (reports[1].kind, reports[1].stopped),
            (RunKind::Check, false)
        );
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[tokio::test]
    async fn results_for_a_subnet_that_grows_during_a_run_are_dropped() {
        let (dir, state) = temp_state();
        let slow = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let port = slow.local_addr().unwrap().port();
        tokio::spawn(async move {
            let (mut stream, _) = slow.accept().await.unwrap();
            tokio::time::sleep(Duration::from_millis(300)).await;
            let _ = stream
                .write_all(b"HTTP/1.1 200 Connection Established\r\n\r\n")
                .await;
            let mut rest = Vec::new();
            let _ = stream.read_to_end(&mut rest).await;
        });
        stock(&state, &[port]);
        let grow = async {
            tokio::time::sleep(Duration::from_millis(50)).await;
            stock(&state, &[port + 1]);
        };
        let reports = Reports(Mutex::new(Vec::new()));
        let (summary, _) = tokio::join!(check(&state, None, &reports), grow);
        let summary = summary.unwrap();
        assert_eq!(summary.rows[0].quantity, 2);
        assert_eq!(summary.rows[0].health, None);
        assert!(reports.0.into_inner().unwrap()[0].changes.is_empty());
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[tokio::test]
    async fn check_marks_a_subnet_dead_when_connect_is_refused() {
        let (dir, state) = temp_state();
        let port = proxy_port(b"HTTP/1.1 407 Proxy Authentication Required\r\n\r\n").await;
        stock(&state, &[port]);
        let summary = check(&state, None, &|_| {}).await.unwrap();
        assert_eq!(summary.rows[0].health.unwrap().status, Status::Dead);
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[tokio::test]
    async fn stop_ends_a_check_promptly_and_keeps_previous_results() {
        let (dir, state) = temp_state();
        let silent = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let port = silent.local_addr().unwrap().port();
        tokio::spawn(async move {
            let mut held = Vec::new();
            loop {
                held.push(silent.accept().await.unwrap());
            }
        });
        stock(&state, &[port]);
        let subnet = Subnet::from_host(Ipv4Addr::LOCALHOST);
        let earlier = crate::health::Health::new(1, 1, crate::failure::Failures::default(), 5);
        state
            .update_inventory(|inventory| {
                inventory.record_check(
                    Stamp {
                        subnet,
                        revision: 0,
                    },
                    earlier,
                )
            })
            .unwrap();
        let stopper = async {
            tokio::time::sleep(Duration::from_millis(100)).await;
            state.slot.stop();
        };
        let started = std::time::Instant::now();
        let (summary, _) = tokio::join!(check(&state, None, &|_| {}), stopper);
        let summary = summary.unwrap();
        assert!(started.elapsed() < Duration::from_secs(1));
        assert!(summary.stopped);
        assert_eq!(summary.rows[0].health, Some(earlier));
        assert!(state.slot.begin_check().is_ok());
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[tokio::test]
    async fn check_on_an_empty_inventory_returns_no_rows() {
        let (dir, state) = temp_state();
        let summary = check(&state, None, &|_| {}).await.unwrap();
        assert!(summary.rows.is_empty());
        assert!(!summary.stopped);
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[tokio::test]
    async fn probe_without_proxies_asks_for_an_import() {
        let (dir, state) = temp_state();
        let err = probe(&state, None, &|_| {}).await.err().unwrap();
        assert_eq!(err, "Import proxies before probing.");
        let _ = std::fs::remove_dir_all(&dir);
    }
}
