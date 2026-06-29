use axum::{
    extract::{
        ws::{Message, WebSocket, WebSocketUpgrade},
        Query, State,
    },
    http::StatusCode,
    response::IntoResponse,
    Json,
};
use serde::Deserialize;
use serde_json::{json, Value};

use crate::persistence::{EnergyDealRecord, EventRecord};
use crate::state::SharedState;

#[derive(Deserialize)]
pub struct HistoryQuery {
    limit: Option<usize>,
}

pub async fn ws(State(state): State<SharedState>, ws: WebSocketUpgrade) -> impl IntoResponse {
    ws.on_upgrade(move |socket| websocket_client(socket, state))
}

pub async fn websocket(state: State<SharedState>, upgrade: WebSocketUpgrade) -> impl IntoResponse {
    ws(state, upgrade).await
}

pub async fn history(
    State(state): State<SharedState>,
    Query(query): Query<HistoryQuery>,
) -> impl IntoResponse {
    let limit = limit(query.limit);
    let messages = state
        .event_store
        .recent_messages(limit)
        .await
        .unwrap_or_default();
    let energy_deals = state
        .event_store
        .recent_energy_deals(limit)
        .await
        .unwrap_or_default();
    history_response(json!({
        "messages": messages,
        "energy_deals": energy_deals,
    }))
}

pub async fn event_history(
    State(state): State<SharedState>,
    Query(query): Query<HistoryQuery>,
) -> impl IntoResponse {
    match state.event_store.recent_events(limit(query.limit)).await {
        Ok(items) => history_response(json!({ "items": items })),
        Err(err) => error_response(err),
    }
}

pub async fn message_history(
    State(state): State<SharedState>,
    Query(query): Query<HistoryQuery>,
) -> impl IntoResponse {
    match state.event_store.recent_messages(limit(query.limit)).await {
        Ok(items) => history_response(json!({ "items": items })),
        Err(err) => error_response(err),
    }
}

pub async fn energy_deal_history(
    State(state): State<SharedState>,
    Query(query): Query<HistoryQuery>,
) -> impl IntoResponse {
    match state
        .event_store
        .recent_energy_deals(limit(query.limit))
        .await
    {
        Ok(items) => history_response(json!({ "items": items })),
        Err(err) => error_response(err),
    }
}

pub(crate) fn history_snapshot(
    messages: Vec<EventRecord>,
    energy_deals: Vec<EnergyDealRecord>,
) -> Value {
    json!({
        "type": "history",
        "messages": messages,
        "energy_deals": energy_deals,
    })
}

async fn websocket_client(mut socket: WebSocket, state: SharedState) {
    let mut rx = state.tx.subscribe();

    let messages = match state.event_store.recent_messages(60).await {
        Ok(messages) => messages,
        Err(err) => {
            tracing::warn!(error = %err, "failed to read WebSocket message history");
            Vec::new()
        }
    };
    let energy_deals = match state.event_store.recent_energy_deals(80).await {
        Ok(energy_deals) => energy_deals,
        Err(err) => {
            tracing::warn!(error = %err, "failed to read WebSocket energy deal history");
            Vec::new()
        }
    };
    if socket
        .send(Message::Text(
            history_snapshot(messages, energy_deals).to_string(),
        ))
        .await
        .is_err()
    {
        return;
    }

    loop {
        tokio::select! {
            received = rx.recv() => {
                let Ok(value) = received else {
                    break;
                };
                if socket.send(Message::Text(value.to_string())).await.is_err() {
                    break;
                }
            }
            inbound = socket.recv() => {
                match inbound {
                    Some(Ok(Message::Close(_))) | None => break,
                    Some(Ok(_)) => {}
                    Some(Err(_)) => break,
                }
            }
        }
    }
}

fn history_response(value: Value) -> axum::response::Response {
    (StatusCode::OK, Json(value)).into_response()
}

fn error_response(err: anyhow::Error) -> axum::response::Response {
    (
        StatusCode::INTERNAL_SERVER_ERROR,
        Json(json!({ "error": err.to_string() })),
    )
        .into_response()
}

fn limit(limit: Option<usize>) -> usize {
    limit.unwrap_or(50).clamp(1, 200)
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn websocket_history_snapshot_wraps_recent_messages_and_energy_deals() {
        let messages = vec![EventRecord::from_payload(
            42,
            "2026-06-29T12:00:00Z".to_string(),
            json!({"type": "coordinator", "headline": "Energy route stable"}),
        )];
        let energy_deals = vec![EnergyDealRecord {
            id: 9,
            event_id: 42,
            ts: "2026-06-29T12:00:00Z".to_string(),
            deal_type: "route_book".to_string(),
            continent: Some("Europe".to_string()),
            source_name: Some("Dogger Bank".to_string()),
            receiver_name: Some("Montreal Hydro-Quebec data center battery receiver".to_string()),
            receiver_continent: Some("North America".to_string()),
            transferable_gw: Some(22.5),
            delivered_mw: None,
            estimated_mw: None,
            payload: json!({"source_name": "Dogger Bank"}),
        }];

        let snapshot = history_snapshot(messages, energy_deals);

        assert_eq!(
            snapshot.get("type").and_then(|v| v.as_str()),
            Some("history")
        );
        let items = snapshot
            .get("messages")
            .and_then(|v| v.as_array())
            .expect("history messages");
        assert_eq!(items.len(), 1);
        assert_eq!(items[0].get("id").and_then(|v| v.as_i64()), Some(42));
        let deals = snapshot
            .get("energy_deals")
            .and_then(|v| v.as_array())
            .expect("history energy deals");
        assert_eq!(deals.len(), 1);
        assert_eq!(
            deals[0].get("receiver_name").and_then(|v| v.as_str()),
            Some("Montreal Hydro-Quebec data center battery receiver")
        );
    }
}
