//! Lightweight, NON-BLOCKING usage meter.
//!
//! IMPORTANT: This intentionally does NOT throttle, gate, queue, or reject any
//! request. The browser owns spend via a START/STOP control, so the backend must
//! forward every `/api/agent` call immediately with zero added latency.
//!
//! All this type does is keep a sliding 60-second tally of accepted requests and
//! observed tokens, purely so `/healthz` and the logs can show real usage. The
//! authoritative rate limits live on the Cerebras side and are surfaced to the
//! browser by passing through the upstream `x-ratelimit-*` response headers (see
//! the agent handler) — we never enforce them here.

use std::collections::VecDeque;
use std::time::{Duration, Instant};

use serde::Serialize;
use tokio::sync::Mutex;

/// Sliding window length for the read-only usage tally.
const WINDOW: Duration = Duration::from_secs(60);

/// Internal mutable state.
#[derive(Default)]
struct Inner {
    reqs: VecDeque<Instant>,
    toks: VecDeque<(Instant, u64)>,
    total_reqs: u64,
    total_tokens: u64,
}

impl Inner {
    fn prune(&mut self, now: Instant) {
        while let Some(&t) = self.reqs.front() {
            if now.duration_since(t) >= WINDOW {
                self.reqs.pop_front();
            } else {
                break;
            }
        }
        while let Some(&(t, _)) = self.toks.front() {
            if now.duration_since(t) >= WINDOW {
                self.toks.pop_front();
            } else {
                break;
            }
        }
    }
}

/// A point-in-time snapshot of usage, safe to serialize into `/healthz`.
#[derive(Serialize, Clone, Copy, Debug)]
pub struct UsageSnapshot {
    /// Requests accepted in the last 60s.
    pub reqs_last_60s: usize,
    /// Tokens observed in the last 60s.
    pub tokens_last_60s: u64,
    /// Lifetime request count since process start.
    pub total_requests: u64,
    /// Lifetime token count since process start.
    pub total_tokens: u64,
}

/// Read-only usage meter. Never blocks, delays, or rejects a request.
pub struct UsageMeter {
    inner: Mutex<Inner>,
}

impl UsageMeter {
    pub fn new() -> Self {
        Self {
            inner: Mutex::new(Inner::default()),
        }
    }

    /// Record that a request was forwarded. Returns immediately; never delays.
    pub async fn note_request(&self) {
        let now = Instant::now();
        let mut g = self.inner.lock().await;
        g.prune(now);
        g.reqs.push_back(now);
        g.total_reqs += 1;
    }

    /// Record observed token usage from a completed call (for display only).
    pub async fn record_tokens(&self, actual: u64) {
        let now = Instant::now();
        let mut g = self.inner.lock().await;
        g.prune(now);
        g.toks.push_back((now, actual));
        g.total_tokens += actual;
    }

    /// Snapshot current usage for `/healthz` and logs.
    pub async fn snapshot(&self) -> UsageSnapshot {
        let now = Instant::now();
        let mut g = self.inner.lock().await;
        g.prune(now);
        UsageSnapshot {
            reqs_last_60s: g.reqs.len(),
            tokens_last_60s: g.toks.iter().map(|&(_, n)| n).sum(),
            total_requests: g.total_reqs,
            total_tokens: g.total_tokens,
        }
    }
}

impl Default for UsageMeter {
    fn default() -> Self {
        Self::new()
    }
}
