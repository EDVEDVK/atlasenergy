//! `GET /api/quakes` — live USGS feed (top 60 by magnitude), served from the
//! cache that a background task refreshes every 60s.

use axum::{extract::State, http::StatusCode, response::IntoResponse, Json};
use serde_json::json;

use crate::data;
use crate::state::SharedState;

/// Handle `GET /api/quakes`.
pub async fn quakes(State(state): State<SharedState>) -> impl IntoResponse {
    // Refresh on first access if the background task hasn't populated yet.
    let needs_init = { state.quakes_cache.lock().await.is_none() };
    if needs_init {
        data::refresh_quakes(&state).await;
    }

    let cache = state.quakes_cache.lock().await;
    match cache.as_ref() {
        Some(snap) => {
            let payload = data::quakes_payload(snap.src, snap.generated, &snap.features);
            (StatusCode::OK, Json(payload)).into_response()
        }
        None => (
            StatusCode::OK,
            Json(json!({ "src": "SNAPSHOT", "generated": 0, "features": [] })),
        )
            .into_response(),
    }
}
