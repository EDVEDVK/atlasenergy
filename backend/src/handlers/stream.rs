//! `GET /api/stream` — Server-Sent Events. On connect we send `hello` + the
//! latest `quakes` + a `meter`, then fan out every swarm event from the shared
//! broadcast channel. Each event is `data: {json}\n\n`.

use std::convert::Infallible;

use axum::{
    extract::State,
    response::sse::{Event, KeepAlive, Sse},
};
use futures::stream::{self, Stream, StreamExt};
use serde_json::{json, Value};
use tokio_stream::wrappers::BroadcastStream;

use crate::state::SharedState;
use crate::{data, swarm};

/// Handle `GET /api/stream`.
pub async fn stream(
    State(state): State<SharedState>,
) -> Sse<impl Stream<Item = Result<Event, Infallible>>> {
    // Subscribe BEFORE building the priming events so nothing is missed.
    let rx = state.tx.subscribe();

    // ---- Priming events (sent once, on connect) ----
    let mut priming: Vec<Value> = Vec::new();

    // hello — current topic active flags.
    {
        let sw = state.swarm.lock().await;
        priming.push(json!({
            "type": "hello",
            "topics": {
                "seismic": sw.seismic_active,
                "orbital": sw.orbital_active,
                "energy": sw.energy_active,
            },
            "online": state.config.llm_configured(),
        }));
        priming.push(swarm::agent_roster_event(swarm::TopicActivity {
            seismic_active: sw.seismic_active,
            orbital_active: sw.orbital_active,
            energy_active: sw.energy_active,
        }));
    }

    // quakes — latest cached snapshot (init if empty).
    {
        let needs_init = { state.quakes_cache.lock().await.is_none() };
        if needs_init {
            data::refresh_quakes(&state).await;
        }
        let cache = state.quakes_cache.lock().await;
        if let Some(snap) = cache.as_ref() {
            let feats: Vec<Value> = snap
                .features
                .iter()
                .map(|f| {
                    json!({
                        "id": f.id, "mag": f.mag, "place": f.place,
                        "lon": f.lon, "lat": f.lat, "depth": f.depth,
                    })
                })
                .collect();
            priming.push(json!({
                "type": "quakes", "src": snap.src,
                "generated": snap.generated, "features": feats,
            }));
        }
    }

    // meter — current usage snapshot.
    {
        let m = state.usage.snapshot().await;
        let providers = crate::state::provider_statuses(&state).await;
        priming.push(json!({
            "type": "meter",
            "calls": m.total_requests,
            "tokens": m.total_tokens,
            "rpm": m.reqs_last_60s,
            "providers": providers,
            "online": state.config.llm_configured(),
        }));
    }

    {
        let messages = state
            .event_store
            .recent_messages(60)
            .await
            .unwrap_or_default()
            .into_iter()
            .map(|record| record.to_json())
            .collect::<Vec<_>>();
        let deals = state
            .event_store
            .recent_energy_deals(80)
            .await
            .unwrap_or_default()
            .into_iter()
            .map(|record| record.to_json())
            .collect::<Vec<_>>();
        priming.push(json!({
            "type": "history",
            "messages": messages,
            "energy_deals": deals,
        }));
    }

    let priming_stream = stream::iter(priming.into_iter().map(|v| Ok(value_to_event(&v))));

    // ---- Live fan-out from the broadcast channel ----
    let live_stream = BroadcastStream::new(rx).filter_map(|res| async move {
        match res {
            Ok(v) => Some(Ok(value_to_event(&v))),
            // Lagged: drop the error and continue (we never block the producer).
            Err(_) => None,
        }
    });

    let merged = priming_stream.chain(live_stream);

    Sse::new(merged).keep_alive(KeepAlive::default())
}

/// Serialize a JSON value into an SSE data event.
fn value_to_event(v: &Value) -> Event {
    Event::default().data(v.to_string())
}
