//! `GET /api/tles` — CelesTrak orbital groups (raw TLEs) for the frontend, plus
//! parsed elements kept server-side for conjunction screening. Cached ~1h.

use std::time::Duration;

use axum::{extract::State, http::StatusCode, response::IntoResponse, Json};
use serde_json::json;

use crate::data;
use crate::state::SharedState;

const TTL: Duration = Duration::from_secs(3600);

/// Handle `GET /api/tles`.
pub async fn tles(State(state): State<SharedState>) -> impl IntoResponse {
    let fresh = {
        let cache = state.tles_cache.lock().await;
        cache
            .as_ref()
            .map(|c| c.fetched_at.elapsed() < TTL)
            .unwrap_or(false)
    };
    if !fresh {
        data::refresh_tles(&state).await;
    }

    let cache = state.tles_cache.lock().await;
    match cache.as_ref() {
        Some(c) => (StatusCode::OK, Json(c.value.clone())).into_response(),
        None => (StatusCode::OK, Json(json!({ "groups": [] }))).into_response(),
    }
}
