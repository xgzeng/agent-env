//! Background MCP server availability monitor shared by Desktop and TUI.
//!
//! Probes are view-triggered (no idle polling timer), deduplicated per server ID
//! and [`Connection`] fingerprint, bounded to [`DEFAULT_CONCURRENCY`] concurrent
//! connections on a single lazily spawned Tokio runtime thread, and streamed back
//! individually as each probe completes.

use std::collections::{BTreeMap, BTreeSet};
use std::sync::Arc;
use std::sync::mpsc::{self, Receiver, Sender};
use std::thread;
use std::time::{Duration, Instant};

use tokio::sync::{Semaphore, mpsc as tokio_mpsc};

use super::probe::{self, ProbeOutcome};
use crate::registry::{Connection, McpServer};

/// Default maximum number of MCP servers probed concurrently in the background.
pub const DEFAULT_CONCURRENCY: usize = 4;

/// Default freshness window before re-entering a view automatically re-probes a server.
pub const DEFAULT_TTL: Duration = Duration::from_secs(60);

/// Custom synchronous probe callback used in deterministic tests.
pub type ProberFn = Arc<dyn Fn(McpServer, Duration) -> ProbeOutcome + Send + Sync>;

/// Tuning parameters for [`HealthMonitor`].
#[derive(Debug, Clone, Copy)]
pub struct MonitorConfig {
    /// Per-server probe timeout.
    pub timeout: Duration,
    /// Maximum number of concurrent in-flight probes.
    pub concurrency: usize,
    /// Duration a completed probe remains fresh for view-triggered checks.
    pub ttl: Duration,
}

impl Default for MonitorConfig {
    fn default() -> Self {
        Self {
            timeout: probe::DEFAULT_TIMEOUT,
            concurrency: DEFAULT_CONCURRENCY,
            ttl: DEFAULT_TTL,
        }
    }
}

/// High-level availability state derived from a [`HealthEntry`].
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Availability {
    /// A live probe is queued or currently running.
    Checking,
    /// The latest probe completed its MCP handshake successfully.
    Available,
    /// The latest probe failed or timed out.
    Unavailable,
}

/// Cached availability state for a single MCP server.
#[derive(Debug, Clone)]
pub struct HealthEntry {
    /// Connection fingerprint that this entry corresponds to.
    pub connection: Connection,
    /// Whether a probe for this connection is currently queued or running.
    pub checking: bool,
    /// Latest completed probe outcome for this connection, if any.
    pub outcome: Option<ProbeOutcome>,
    /// Timestamp when `outcome` was recorded.
    pub checked_at: Option<Instant>,
    generation: u64,
}

impl HealthEntry {
    /// Returns the coarse UI availability status for this entry.
    #[must_use]
    pub fn availability(&self) -> Availability {
        if self.checking {
            Availability::Checking
        } else if self.outcome.as_ref().is_some_and(|outcome| outcome.ok) {
            Availability::Available
        } else {
            Availability::Unavailable
        }
    }

    /// Returns whether this entry is still fresh for `connection` at `now`.
    #[must_use]
    pub fn is_fresh(&self, connection: &Connection, ttl: Duration, now: Instant) -> bool {
        if self.connection != *connection {
            return false;
        }
        if self.checking {
            return true;
        }
        self.checked_at
            .is_some_and(|checked_at| now.saturating_duration_since(checked_at) < ttl)
    }

    /// Returns a single-line human-readable summary suitable for tooltips and status bars.
    #[must_use]
    pub fn summary_line(&self) -> String {
        if self.checking {
            return "Checking server availability…".to_owned();
        }
        match &self.outcome {
            Some(outcome) => collapse_whitespace(&outcome.message),
            None => "Availability unknown.".to_owned(),
        }
    }
}

struct ProbeRequest {
    id: String,
    server: McpServer,
    generation: u64,
}

struct ProbeFinished {
    id: String,
    generation: u64,
    outcome: ProbeOutcome,
}

/// Non-blocking background MCP server availability tracker.
pub struct HealthMonitor {
    config: MonitorConfig,
    prober: Option<ProberFn>,
    entries: BTreeMap<String, HealthEntry>,
    next_gen: u64,
    cmd_tx: Option<tokio_mpsc::UnboundedSender<ProbeRequest>>,
    result_tx: Sender<ProbeFinished>,
    result_rx: Receiver<ProbeFinished>,
}

impl Default for HealthMonitor {
    fn default() -> Self {
        Self::new(MonitorConfig::default())
    }
}

impl HealthMonitor {
    /// Creates a new monitor using live `rmcp` probes via [`probe::check_server_async`].
    #[must_use]
    pub fn new(config: MonitorConfig) -> Self {
        Self::build(config, None)
    }

    /// Creates a new monitor using an injected synchronous prober (for deterministic tests).
    #[must_use]
    pub fn with_prober(config: MonitorConfig, prober: ProberFn) -> Self {
        Self::build(config, Some(prober))
    }

    fn build(config: MonitorConfig, prober: Option<ProberFn>) -> Self {
        let (result_tx, result_rx) = mpsc::channel();
        Self {
            config: MonitorConfig {
                concurrency: config.concurrency.max(1),
                ..config
            },
            prober,
            entries: BTreeMap::new(),
            next_gen: 0,
            cmd_tx: None,
            result_tx,
            result_rx,
        }
    }

    /// Queues background probes for any server in `targets` that is uncached, stale, or changed.
    ///
    /// Returns `true` if at least one new probe was scheduled.
    pub fn ensure_checked<'a>(
        &mut self,
        targets: impl IntoIterator<Item = (&'a str, &'a McpServer)>,
    ) -> bool {
        self.schedule(targets, false)
    }

    /// Force-queues background probes for `targets`, bypassing the freshness TTL.
    ///
    /// Already in-flight probes with the exact same [`Connection`] are still deduplicated.
    /// Returns `true` if at least one new probe was scheduled.
    pub fn force_check<'a>(
        &mut self,
        targets: impl IntoIterator<Item = (&'a str, &'a McpServer)>,
    ) -> bool {
        self.schedule(targets, true)
    }

    fn schedule<'a>(
        &mut self,
        targets: impl IntoIterator<Item = (&'a str, &'a McpServer)>,
        force: bool,
    ) -> bool {
        let now = Instant::now();
        let mut scheduled = false;

        for (id, server) in targets {
            let should_skip = self.entries.get(id).is_some_and(|entry| {
                if force {
                    entry.checking && entry.connection == server.connection
                } else {
                    entry.is_fresh(&server.connection, self.config.ttl, now)
                }
            });
            if should_skip {
                continue;
            }

            self.next_gen += 1;
            let generation = self.next_gen;
            let prior_outcome = self
                .entries
                .get(id)
                .filter(|entry| entry.connection == server.connection)
                .and_then(|entry| entry.outcome.clone());

            self.entries.insert(
                id.to_owned(),
                HealthEntry {
                    connection: server.connection.clone(),
                    checking: true,
                    outcome: prior_outcome,
                    checked_at: None,
                    generation,
                },
            );

            self.ensure_worker();
            if let Some(tx) = &self.cmd_tx {
                let req = ProbeRequest {
                    id: id.to_owned(),
                    server: server.clone(),
                    generation,
                };
                if tx.send(req).is_err() {
                    if let Some(entry) = self.entries.get_mut(id) {
                        entry.checking = false;
                        entry.outcome = Some(ProbeOutcome::failed(
                            "Background probe worker is unavailable.",
                            Duration::ZERO,
                        ));
                        entry.checked_at = Some(now);
                    }
                    self.cmd_tx = None;
                }
            }
            scheduled = true;
        }

        scheduled
    }

    /// Records a completed outcome (e.g., from manual `Check` or `Inspect`) into the cache.
    pub fn record_outcome(&mut self, id: &str, connection: Connection, outcome: ProbeOutcome) {
        self.next_gen += 1;
        let generation = self.next_gen;
        self.entries.insert(
            id.to_owned(),
            HealthEntry {
                connection,
                checking: false,
                outcome: Some(outcome),
                checked_at: Some(Instant::now()),
                generation,
            },
        );
    }

    /// Drains all completed probe results without blocking.
    ///
    /// Returns `true` if any tracked server's state changed.
    pub fn drain(&mut self) -> bool {
        let mut changed = false;
        let now = Instant::now();
        while let Ok(finished) = self.result_rx.try_recv() {
            let Some(entry) = self.entries.get_mut(&finished.id) else {
                continue;
            };
            if entry.generation != finished.generation {
                continue;
            }
            entry.checking = false;
            entry.outcome = Some(finished.outcome);
            entry.checked_at = Some(now);
            changed = true;
        }
        changed
    }

    /// Returns the cached health entry for `id` only if its [`Connection`] matches `current`.
    #[must_use]
    pub fn get(&self, id: &str, current: &Connection) -> Option<&HealthEntry> {
        self.entries
            .get(id)
            .filter(|entry| entry.connection == *current)
    }

    /// Returns whether any tracked server currently has a probe queued or in flight.
    #[must_use]
    pub fn is_busy(&self) -> bool {
        self.entries.values().any(|entry| entry.checking)
    }

    /// Returns whether any server in `ids` is currently checking.
    #[must_use]
    pub fn any_checking<'a>(&self, ids: impl IntoIterator<Item = &'a str>) -> bool {
        ids.into_iter()
            .any(|id| self.entries.get(id).is_some_and(|entry| entry.checking))
    }

    /// Removes the cached entry for `id`, discarding any in-flight completion for it.
    pub fn invalidate(&mut self, id: &str) {
        self.entries.remove(id);
    }

    /// Drops cached entries whose IDs are no longer present in `keep_ids`.
    pub fn prune(&mut self, keep_ids: &BTreeSet<String>) {
        self.entries.retain(|id, _| keep_ids.contains(id));
    }

    fn ensure_worker(&mut self) {
        if self.cmd_tx.is_some() {
            return;
        }
        let (cmd_tx, cmd_rx) = tokio_mpsc::unbounded_channel();
        let result_tx = self.result_tx.clone();
        let config = self.config;
        let prober = self.prober.clone();
        let spawn_result = thread::Builder::new()
            .name("mcp-health-monitor".into())
            .spawn(move || run_worker(cmd_rx, result_tx, config, prober));
        if spawn_result.is_ok() {
            self.cmd_tx = Some(cmd_tx);
        }
    }
}

fn run_worker(
    mut cmd_rx: tokio_mpsc::UnboundedReceiver<ProbeRequest>,
    result_tx: Sender<ProbeFinished>,
    config: MonitorConfig,
    prober: Option<ProberFn>,
) {
    let runtime = match tokio::runtime::Builder::new_current_thread()
        .enable_all()
        .build()
    {
        Ok(rt) => rt,
        Err(err) => {
            let message = format!("Failed to initialize async runtime: {err}");
            while let Ok(req) = cmd_rx.try_recv() {
                let _ = result_tx.send(ProbeFinished {
                    id: req.id,
                    generation: req.generation,
                    outcome: ProbeOutcome::failed(message.clone(), Duration::ZERO),
                });
            }
            return;
        }
    };

    runtime.block_on(async move {
        let semaphore = Arc::new(Semaphore::new(config.concurrency));
        let mut tasks = tokio::task::JoinSet::new();

        while let Some(req) = cmd_rx.recv().await {
            while tasks.try_join_next().is_some() {}

            let permit_pool = Arc::clone(&semaphore);
            let tx = result_tx.clone();
            let prober = prober.clone();
            let timeout = config.timeout;

            tasks.spawn(async move {
                let Ok(_permit) = permit_pool.acquire_owned().await else {
                    return;
                };
                let outcome = match prober {
                    Some(func) => {
                        let server = req.server;
                        match tokio::task::spawn_blocking(move || func(server, timeout)).await {
                            Ok(outcome) => outcome,
                            Err(err) => ProbeOutcome::failed(
                                format!("Probe task failed: {err}"),
                                Duration::ZERO,
                            ),
                        }
                    }
                    None => probe::check_server_async(&req.server, timeout).await,
                };
                let _ = tx.send(ProbeFinished {
                    id: req.id,
                    generation: req.generation,
                    outcome,
                });
            });
        }

        tasks.abort_all();
    });

    runtime.shutdown_timeout(Duration::from_millis(200));
}

fn collapse_whitespace(text: &str) -> String {
    text.split_whitespace().collect::<Vec<_>>().join(" ")
}

#[cfg(test)]
mod tests {
    use std::collections::BTreeMap;
    use std::sync::atomic::{AtomicUsize, Ordering};

    use super::*;

    fn stdio_server(command: &str) -> McpServer {
        McpServer {
            name: command.to_owned(),
            description: None,
            connection: Connection::Stdio {
                command: command.to_owned(),
                args: Vec::new(),
                env: BTreeMap::new(),
            },
        }
    }

    fn wait_until_idle(monitor: &mut HealthMonitor, limit: Duration) {
        let deadline = Instant::now() + limit;
        while monitor.is_busy() {
            monitor.drain();
            if !monitor.is_busy() {
                break;
            }
            assert!(Instant::now() < deadline, "monitor did not become idle");
            thread::sleep(Duration::from_millis(10));
        }
        monitor.drain();
    }

    #[test]
    fn ensure_checked_deduplicates_and_caches_within_ttl() {
        let calls = Arc::new(AtomicUsize::new(0));
        let calls_clone = Arc::clone(&calls);
        let prober: ProberFn = Arc::new(move |server, _| {
            calls_clone.fetch_add(1, Ordering::SeqCst);
            ProbeOutcome::connected(
                Some(server.name),
                Some("1.0".into()),
                Some(2),
                Duration::from_millis(5),
            )
        });

        let mut monitor = HealthMonitor::with_prober(
            MonitorConfig {
                timeout: Duration::from_secs(2),
                concurrency: 2,
                ttl: Duration::from_secs(60),
            },
            prober,
        );

        let srv = stdio_server("echo-mcp");
        assert!(monitor.ensure_checked([("s1", &srv)]));
        // Immediate duplicate while checking is ignored.
        assert!(!monitor.ensure_checked([("s1", &srv)]));
        assert!(monitor.is_busy());

        wait_until_idle(&mut monitor, Duration::from_secs(2));
        assert_eq!(calls.load(Ordering::SeqCst), 1);

        let entry = monitor
            .get("s1", &srv.connection)
            .expect("cached health entry");
        assert_eq!(entry.availability(), Availability::Available);
        assert!(entry.summary_line().contains("echo-mcp"));

        // Re-requesting within TTL does not probe again.
        assert!(!monitor.ensure_checked([("s1", &srv)]));
        assert_eq!(calls.load(Ordering::SeqCst), 1);

        // force_check bypasses TTL.
        assert!(monitor.force_check([("s1", &srv)]));
        wait_until_idle(&mut monitor, Duration::from_secs(2));
        assert_eq!(calls.load(Ordering::SeqCst), 2);
    }

    #[test]
    fn connection_change_invalidates_entry_and_ignores_stale_completion() {
        let (gate_tx, gate_rx) = mpsc::channel::<()>();
        let gate_rx = Arc::new(std::sync::Mutex::new(gate_rx));
        let prober: ProberFn = Arc::new(move |server, _| {
            if let Connection::Stdio { command, .. } = &server.connection
                && command == "slow-v1"
            {
                let _ = gate_rx.lock().unwrap().recv_timeout(Duration::from_secs(2));
                return ProbeOutcome::failed("stale v1 failure", Duration::from_millis(50));
            }
            ProbeOutcome::connected(Some("v2".into()), None, None, Duration::from_millis(1))
        });

        let mut monitor = HealthMonitor::with_prober(
            MonitorConfig {
                timeout: Duration::from_secs(2),
                concurrency: 4,
                ttl: Duration::from_secs(60),
            },
            prober,
        );

        let v1 = stdio_server("slow-v1");
        let v2 = stdio_server("fast-v2");

        assert!(monitor.ensure_checked([("s1", &v1)]));
        // Supersede with new connection before v1 completes.
        assert!(monitor.ensure_checked([("s1", &v2)]));
        assert!(monitor.get("s1", &v1.connection).is_none());

        wait_until_idle(&mut monitor, Duration::from_secs(2));
        let entry = monitor.get("s1", &v2.connection).expect("v2 outcome");
        assert_eq!(entry.availability(), Availability::Available);

        // Release v1 and confirm its stale failure does not overwrite v2.
        let _ = gate_tx.send(());
        thread::sleep(Duration::from_millis(40));
        assert!(!monitor.drain());
        let entry = monitor.get("s1", &v2.connection).expect("v2 still intact");
        assert_eq!(entry.availability(), Availability::Available);
    }

    #[test]
    fn concurrency_is_bounded_and_fast_results_stream_incrementally() {
        let active = Arc::new(AtomicUsize::new(0));
        let peak = Arc::new(AtomicUsize::new(0));
        let active_clone = Arc::clone(&active);
        let peak_clone = Arc::clone(&peak);

        let prober: ProberFn = Arc::new(move |server, _| {
            let now_active = active_clone.fetch_add(1, Ordering::SeqCst) + 1;
            peak_clone.fetch_max(now_active, Ordering::SeqCst);
            let delay = if server.name == "fast" {
                Duration::from_millis(5)
            } else {
                Duration::from_millis(80)
            };
            thread::sleep(delay);
            active_clone.fetch_sub(1, Ordering::SeqCst);
            ProbeOutcome::connected(Some(server.name), None, None, delay)
        });

        let mut monitor = HealthMonitor::with_prober(
            MonitorConfig {
                timeout: Duration::from_secs(2),
                concurrency: 2,
                ttl: Duration::from_secs(60),
            },
            prober,
        );

        let fast = stdio_server("fast");
        let slow: Vec<_> = (0..5)
            .map(|i| (format!("slow-{i}"), stdio_server("slow")))
            .collect();

        let mut targets: Vec<(&str, &McpServer)> = vec![("fast", &fast)];
        targets.extend(slow.iter().map(|(id, srv)| (id.as_str(), srv)));
        assert!(monitor.ensure_checked(targets));

        // Fast server should complete before all slow servers finish.
        let deadline = Instant::now() + Duration::from_secs(2);
        let mut saw_fast_while_busy = false;
        while monitor.is_busy() {
            monitor.drain();
            if monitor
                .get("fast", &fast.connection)
                .is_some_and(|e| e.availability() == Availability::Available)
                && monitor.is_busy()
            {
                saw_fast_while_busy = true;
                break;
            }
            assert!(
                Instant::now() < deadline,
                "timed out waiting for fast probe"
            );
            thread::sleep(Duration::from_millis(5));
        }
        assert!(
            saw_fast_while_busy,
            "fast probe should stream while slow probes are still running"
        );

        wait_until_idle(&mut monitor, Duration::from_secs(2));
        assert!(
            peak.load(Ordering::SeqCst) <= 2,
            "peak concurrency exceeded limit: {}",
            peak.load(Ordering::SeqCst)
        );
    }

    #[test]
    fn record_outcome_prune_and_invalidate_behave_cleanly() {
        let mut monitor = HealthMonitor::default();
        let s1 = stdio_server("s1");
        let s2 = stdio_server("s2");

        monitor.record_outcome(
            "s1",
            s1.connection.clone(),
            ProbeOutcome::connected(Some("s1".into()), None, Some(1), Duration::from_millis(12)),
        );
        monitor.record_outcome(
            "s2",
            s2.connection.clone(),
            ProbeOutcome::failed("boom", Duration::from_millis(3)),
        );

        assert_eq!(
            monitor
                .get("s1", &s1.connection)
                .map(HealthEntry::availability),
            Some(Availability::Available)
        );
        assert_eq!(
            monitor
                .get("s2", &s2.connection)
                .map(HealthEntry::availability),
            Some(Availability::Unavailable)
        );

        monitor.invalidate("s1");
        assert!(monitor.get("s1", &s1.connection).is_none());

        monitor.prune(&BTreeSet::new());
        assert!(monitor.get("s2", &s2.connection).is_none());
    }
}
