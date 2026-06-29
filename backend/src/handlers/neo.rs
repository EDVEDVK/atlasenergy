//! `GET /api/neo` — SUMMARY of NASA NeoWs (near-Earth objects).
//!
//! Real upstream only: https://api.nasa.gov/neo/rest/v1/feed (NASA_KEY stays
//! server-side). Returns `{count, hazardous, closest_km}`, cached ~1h.

use std::time::{Duration, Instant};

use axum::{extract::State, http::StatusCode, response::IntoResponse, Json};
use serde_json::Value;

use crate::data;
use crate::state::{Cached, SharedState};

/// Cache TTL for the NeoWs summary.
const TTL: Duration = Duration::from_secs(3600);

/// Handle `GET /api/neo`.
pub async fn neo(State(state): State<SharedState>) -> impl IntoResponse {
    let value = summary_or_cached(&state).await;
    (StatusCode::OK, Json(value)).into_response()
}

/// Return the cached NeoWs summary if fresh, else recompute, cache, and return.
/// Shared by the `/api/neo` endpoint and the `get_neo_today` agent tool.
pub async fn summary_or_cached(state: &SharedState) -> Value {
    {
        let cache = state.neo_cache.lock().await;
        if let Some(c) = cache.as_ref() {
            if c.fetched_at.elapsed() < TTL {
                tracing::debug!("/api/neo served from cache");
                return c.value.clone();
            }
        }
    }

    let summary = data::fetch_neo_summary(&state.http, &state.config.nasa_key).await;

    {
        let mut cache = state.neo_cache.lock().await;
        *cache = Some(Cached {
            value: summary.clone(),
            fetched_at: Instant::now(),
        });
    }

    summary
}
