//! Control endpoints:
//!   * `POST /api/swarm` {topic, action} — toggle a topic's server-side loop.
//!   * `POST /api/demo`               — inject one synthetic major coastal quake.

use axum::{extract::State, http::StatusCode, response::IntoResponse, Json};
use serde::Deserialize;
use serde_json::json;

use crate::state::SharedState;
use crate::swarm;

#[derive(Deserialize)]
pub struct SwarmReq {
    pub topic: String,
    pub action: String,
}

/// Handle `POST /api/swarm`. Flips the per-topic active flag; the already-running
/// loop picks the change up on its next iteration. Re-emits `hello` to clients.
pub async fn swarm(
    State(state): State<SharedState>,
    Json(req): Json<SwarmReq>,
) -> impl IntoResponse {
    let topic = req.topic.as_str();
    let active = matches!(req.action.as_str(), "deploy");

    if !matches!(topic, "seismic" | "orbital" | "energy") {
        return (
            StatusCode::BAD_REQUEST,
            Json(json!({ "ok": false, "error": "unknown topic" })),
        )
            .into_response();
    }
    if !matches!(req.action.as_str(), "deploy" | "stop") {
        return (
            StatusCode::BAD_REQUEST,
            Json(json!({ "ok": false, "error": "unknown action" })),
        )
            .into_response();
    }

    {
        let mut sw = state.swarm.lock().await;
        match topic {
            "seismic" => sw.seismic_active = active,
            "orbital" => sw.orbital_active = active,
            "energy" => sw.energy_active = active,
            _ => {}
        }
    }

    // Let connected renderers update their topic badges.
    {
        let sw = state.swarm.lock().await;
        swarm::emit(
            &state,
            json!({
                "type": "hello",
                "topics": {
                    "seismic": sw.seismic_active,
                    "orbital": sw.orbital_active,
                    "energy": sw.energy_active,
                },
                "online": state.config.llm_configured(),
            }),
        );
        swarm::emit(
            &state,
            swarm::agent_roster_event(swarm::TopicActivity {
                seismic_active: sw.seismic_active,
                orbital_active: sw.orbital_active,
                energy_active: sw.energy_active,
            }),
        );
    }

    (
        StatusCode::OK,
        Json(json!({ "ok": true, "topic": topic, "active": active })),
    )
        .into_response()
}

/// Handle `POST /api/demo`. Injects ONE synthetic major coastal quake.
pub async fn demo(State(state): State<SharedState>) -> impl IntoResponse {
    swarm::inject_demo_quake(&state).await;
    (StatusCode::OK, Json(json!({ "ok": true })))
}
