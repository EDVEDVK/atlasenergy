//! Shared application state, wrapped in an `Arc` and handed to every handler and
//! every swarm task.

use std::collections::{HashMap, HashSet, VecDeque};
use std::sync::Arc;
use std::time::Instant;

use serde_json::{json, Value};
use tokio::sync::{broadcast, Mutex};

use crate::config::{Config, LlmBackend};
use crate::governor::UsageMeter;
use crate::persistence::EventStore;

/// A cached upstream payload with the instant it was computed.
pub struct Cached<T> {
    pub value: T,
    pub fetched_at: Instant,
}

/// One earthquake feature (top-60, deduped) from the cached USGS feed.
#[derive(Clone)]
pub struct QuakeFeature {
    pub id: String,
    pub mag: f64,
    pub place: String,
    pub lon: f64,
    pub lat: f64,
    pub depth: f64,
}

/// A cached quakes snapshot (source + features + when fetched).
pub struct QuakesSnapshot {
    pub src: &'static str,
    pub generated: i64,
    pub features: Vec<QuakeFeature>,
}

/// A raw TLE (for the frontend / `/api/tles`).
#[derive(Clone)]
pub struct Tle {
    pub name: String,
    pub l1: String,
    pub l2: String,
}

/// A raw orbital group (id, type, color, raw TLEs) for `/api/tles`.
pub struct TleGroup {
    pub id: String,
    pub kind: String,
    pub color: [f64; 3],
    pub tles: Vec<Tle>,
}

/// Parsed orbital elements kept for conjunction screening (sgp4).
#[derive(Default)]
pub struct OrbitalElements {
    pub stations: Vec<sgp4::Elements>,
    pub debris: Vec<sgp4::Elements>,
}

/// One coordinator board entry (a finding from any topic).
#[derive(Clone)]
pub struct Finding {
    pub label: String, // "SEISMIC" | "ORBITAL" | "ENERGY"
    pub sev: i64,      // severity rank used for ordering
    pub headline: String,
}

/// Per-provider telemetry for the visual provider mesh and status panels.
#[derive(Clone, Default)]
pub struct ProviderUsage {
    pub calls: u64,
    pub errors: u64,
    pub total_ms: u64,
    pub last_ms: Option<u64>,
    pub last_tps: Option<u64>,
    pub last_tokens: Option<u64>,
    pub last_error: Option<String>,
}

/// Mutable swarm runtime state (active flags, queue, coordinator findings).
#[derive(Default)]
pub struct SwarmState {
    pub seismic_active: bool,
    pub orbital_active: bool,
    pub energy_active: bool,
    /// New quakes awaiting seismic analysis (deduped by id elsewhere).
    pub seismic_queue: VecDeque<QuakeFeature>,
    /// All quake ids ever enqueued, to dedupe.
    pub seen_quakes: HashSet<String>,
    /// Latest finding per topic for the coordinator board (keyed by label).
    pub findings: std::collections::HashMap<String, Finding>,
    /// Set whenever a finding is recorded; coordinator clears it.
    pub coord_dirty: bool,
}

/// Application-wide state shared across all requests and swarm tasks.
pub struct AppState {
    pub config: Config,
    /// Single shared HTTP client (connection pooling, sane timeout).
    pub http: reqwest::Client,
    /// Read-only usage meter (NEVER throttles; for /healthz, meter events, logs).
    pub usage: UsageMeter,

    /// `/api/quakes` snapshot (refreshed every 60s by a background task).
    pub quakes_cache: Mutex<Option<QuakesSnapshot>>,
    /// `/api/tles` cache (~1h TTL), computed JSON value.
    pub tles_cache: Mutex<Option<Cached<Value>>>,
    /// `/api/grid` cache (~30s TTL), computed JSON value.
    pub grid_cache: Mutex<Option<Cached<Value>>>,
    /// `/api/energy/continents` cache (~6h TTL), computed JSON value.
    pub continental_energy_cache: Mutex<Option<Cached<Value>>>,
    /// `/api/neo` summary cache (~1h TTL).
    pub neo_cache: Mutex<Option<Cached<Value>>>,
    /// Per-provider LLM timing and throughput telemetry.
    pub provider_usage: Mutex<HashMap<String, ProviderUsage>>,

    /// Parsed station/debris elements for conjunction screening.
    pub orbital: Mutex<OrbitalElements>,
    /// Mutable swarm runtime (active flags, queue, coordinator findings).
    pub swarm: Mutex<SwarmState>,
    /// Receiver battery fleet (SIMULATION) — DOWN-link side of the beam scenario.
    pub receivers: Mutex<Vec<crate::receivers::Receiver>>,

    /// SSE fan-out: every swarm event is broadcast here. Cloneable sender.
    pub tx: broadcast::Sender<Value>,
    /// SQLite history for events, UI messages, and energy deals.
    pub event_store: EventStore,
}

/// Convenient alias for the `Arc`-wrapped state used by axum and tasks.
pub type SharedState = Arc<AppState>;

impl AppState {
    pub fn new(config: Config, http: reqwest::Client) -> Self {
        let (tx, _rx) = broadcast::channel::<Value>(1024);
        let event_store = EventStore::from_env().unwrap_or_else(|err| {
            tracing::warn!(error = %err, "falling back to in-memory event store");
            EventStore::memory().expect("in-memory event store")
        });
        Self {
            config,
            http,
            usage: UsageMeter::new(),
            quakes_cache: Mutex::new(None),
            tles_cache: Mutex::new(None),
            grid_cache: Mutex::new(None),
            continental_energy_cache: Mutex::new(None),
            neo_cache: Mutex::new(None),
            provider_usage: Mutex::new(HashMap::new()),
            orbital: Mutex::new(OrbitalElements::default()),
            swarm: Mutex::new(SwarmState::default()),
            receivers: Mutex::new(crate::receivers::default_fleet()),
            tx,
            event_store,
        }
    }
}

pub async fn record_provider_success(
    state: &SharedState,
    provider: &'static str,
    ms: u64,
    tps: Option<u64>,
    tokens: u64,
) {
    let mut usage = state.provider_usage.lock().await;
    let entry = usage.entry(provider.to_string()).or_default();
    entry.calls += 1;
    entry.total_ms += ms;
    entry.last_ms = Some(ms);
    entry.last_tps = tps;
    entry.last_tokens = Some(tokens);
    entry.last_error = None;
}

pub async fn record_provider_error(
    state: &SharedState,
    provider: &'static str,
    ms: u64,
    error: String,
) {
    let mut usage = state.provider_usage.lock().await;
    let entry = usage.entry(provider.to_string()).or_default();
    entry.errors += 1;
    entry.last_ms = Some(ms);
    entry.last_error = Some(error);
}

pub async fn provider_statuses(state: &SharedState) -> Vec<Value> {
    let usage = state.provider_usage.lock().await;
    let selected = state.config.active_targets();
    [LlmBackend::Cerebras, LlmBackend::LmStudio]
        .into_iter()
        .map(|backend| {
            let target = state.config.target(backend);
            let stats = usage.get(target.name);
            let configured = match backend {
                LlmBackend::Cerebras => state.config.cerebras_configured(),
                LlmBackend::LmStudio => state.config.lmstudio_configured(),
            };
            let calls = stats.map(|s| s.calls).unwrap_or(0);
            let errors = stats.map(|s| s.errors).unwrap_or(0);
            let avg_ms = stats.and_then(|s| {
                if s.calls > 0 {
                    Some(s.total_ms / s.calls)
                } else {
                    None
                }
            });
            json!({
                "provider": target.name,
                "model": target.model,
                "url": target.url,
                "configured": configured,
                "selected": selected.iter().any(|item| item.backend == backend),
                "primary": state.config.primary_backend() == backend,
                "calls": calls,
                "errors": errors,
                "avg_ms": avg_ms,
                "last_ms": stats.and_then(|s| s.last_ms),
                "last_tps": stats.and_then(|s| s.last_tps),
                "last_tokens": stats.and_then(|s| s.last_tokens),
                "last_error": stats.and_then(|s| s.last_error.clone()),
            })
        })
        .collect()
}
