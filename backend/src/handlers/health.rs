//! `GET /healthz` — liveness + non-secret config readout.

use axum::{extract::State, Json};
use serde_json::{json, Value};

use crate::state::{provider_statuses, SharedState};

/// Returns liveness, non-secret LLM config status, and read-only usage.
pub async fn healthz(State(state): State<SharedState>) -> Json<Value> {
    let usage = state.usage.snapshot().await;
    let targets = provider_statuses(&state).await;
    Json(json!({
        "status": "ok",
        "cerebras_key_present": state.config.cerebras_key_present(),
        "lmstudio_configured": state.config.lmstudio_configured(),
        "llm_configured": state.config.llm_configured(),
        "llm_provider": state.config.llm_provider_name(),
        "llm_primary": state.config.primary_backend_name(),
        "llm_targets": targets,
        "model": state.config.llm_model(),
        "llm_url": state.config.llm_url(),
        "usage": usage,
    }))
}
