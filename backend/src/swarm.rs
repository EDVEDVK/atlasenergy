//! Swarm runtime: topic loops (seismic / orbital / energy / coordinator), the
//! broadcast helpers that fan out SSE events, and the meter event.
//!
//! Loops are spawned once at startup and run forever, but each iteration first
//! checks its topic's `active` flag and no-ops (sleeping) when inactive. The
//! `/api/swarm` control just flips the flag.

use axum::{extract::State, http::StatusCode, response::IntoResponse, Json};
use serde::{Deserialize, Serialize};
use serde_json::{json, Value};
use std::time::{Duration, Instant};

use crate::state::{Finding, QuakeFeature, SharedState};
use crate::{agents, gibs, tools};

#[derive(Debug, Deserialize)]
pub struct QuakeAnalysisRequest {
    pub id: Option<String>,
    pub mag: f64,
    pub place: String,
    pub lat: f64,
    pub lon: f64,
    pub depth_km: f64,
    pub image_data_uri: Option<String>,
}

#[derive(Debug, Serialize)]
struct QuakeAnalysisResponse {
    id: String,
    perception: Value,
    plan: Value,
    metrics: Vec<Value>,
    tile_date: Option<String>,
}

/// One-shot seismic analysis used by the React renderer. The browser sends only
/// quake context; the backend owns tile fetch, prompts, schemas, and LLM calls.
pub async fn analyze_quake(
    State(state): State<SharedState>,
    Json(req): Json<QuakeAnalysisRequest>,
) -> impl IntoResponse {
    if !state.config.llm_configured() {
        return (
            StatusCode::SERVICE_UNAVAILABLE,
            Json(json!({ "error": "selected LLM backend is not configured" })),
        )
            .into_response();
    }

    let Some(q) = quake_feature_from_request(&req) else {
        return (
            StatusCode::BAD_REQUEST,
            Json(json!({ "error": "invalid quake payload" })),
        )
            .into_response();
    };

    let (data_uri, tile_date) = match req.image_data_uri.as_ref() {
        Some(uri) if uri.starts_with("data:image/") => (Some(uri.clone()), None),
        _ => gibs::fetch_tile(&state.http, q.lat, q.lon)
            .await
            .map(|(uri, date)| (Some(uri), Some(date)))
            .unwrap_or((None, None)),
    };

    let mut metrics = Vec::new();
    let perception = match data_uri.as_deref() {
        Some(uri) => match agents::perceive(&state, &q, uri).await {
            Ok((value, ms, tps)) => {
                metrics.push(json!({ "role": "Perceiver", "ms": ms, "tps": tps }));
                value
            }
            Err(e) => {
                tracing::warn!(error = %e, "one-shot perceiver failed");
                Value::Null
            }
        },
        None => Value::Null,
    };

    let plan = match agents::plan(&state, &q, &perception).await {
        Ok((value, ms, tps)) => {
            metrics.push(json!({ "role": "Planner", "ms": ms, "tps": tps }));
            value
        }
        Err(e) => {
            tracing::warn!(error = %e, "one-shot planner failed");
            return (
                StatusCode::BAD_GATEWAY,
                Json(json!({ "error": format!("planner failed: {e}") })),
            )
                .into_response();
        }
    };

    Json(QuakeAnalysisResponse {
        id: q.id,
        perception,
        plan,
        metrics,
        tile_date,
    })
    .into_response()
}

fn quake_feature_from_request(req: &QuakeAnalysisRequest) -> Option<QuakeFeature> {
    if !req.mag.is_finite()
        || !req.lat.is_finite()
        || !req.lon.is_finite()
        || !req.depth_km.is_finite()
        || !(-90.0..=90.0).contains(&req.lat)
        || !(-180.0..=180.0).contains(&req.lon)
        || req.place.trim().is_empty()
    {
        return None;
    }

    Some(QuakeFeature {
        id: req
            .id
            .clone()
            .unwrap_or_else(|| format!("ad-hoc-{}", chrono::Utc::now().timestamp_millis())),
        mag: req.mag,
        place: req.place.trim().to_string(),
        lon: req.lon,
        lat: req.lat,
        depth: req.depth_km,
    })
}

/// Broadcast a JSON event to all SSE subscribers (ignored if none connected).
pub fn emit(state: &SharedState, event: Value) {
    state.event_store.record(event.clone());
    let _ = state.tx.send(event);
}

/// Broadcast the live usage meter (calls / tokens / per-minute requests).
pub async fn broadcast_meter(state: &SharedState) {
    let snap = state.usage.snapshot().await;
    let providers = crate::state::provider_statuses(state).await;
    emit(
        state,
        json!({
            "type": "meter",
            "calls": snap.total_requests,
            "tokens": snap.total_tokens,
            "rpm": snap.reqs_last_60s,
            "providers": providers,
            "online": state.config.llm_configured(),
        }),
    );
}

/// Record a finding into the coordinator board and mark it dirty.
async fn record_finding(state: &SharedState, label: &str, sev: i64, headline: &str) {
    let mut sw = state.swarm.lock().await;
    sw.findings.insert(
        label.to_string(),
        Finding {
            label: label.to_string(),
            sev,
            headline: headline.to_string(),
        },
    );
    sw.coord_dirty = true;
}

#[derive(Clone, Copy)]
struct AgentRole {
    id: &'static str,
    role: &'static str,
    agent_name: &'static str,
    topic: &'static str,
    tools_used: &'static [&'static str],
    tool_chain: &'static [&'static str],
}

pub struct TopicActivity {
    pub seismic_active: bool,
    pub orbital_active: bool,
    pub energy_active: bool,
}

const ORBIT_MONITOR: AgentRole = AgentRole {
    id: "orbit-monitor",
    role: "Orbit Monitor",
    agent_name: "ATLAS Orbit Monitor",
    topic: "orbital",
    tools_used: &["get_orbit_status"],
    tool_chain: &["get_orbit_status", "monitor_orbits"],
};

const MIRROR_RELAY_PLANNER: AgentRole = AgentRole {
    id: "mirror-relay-planner",
    role: "Mirror Relay Planner",
    agent_name: "ATLAS Mirror Relay Planner",
    topic: "energy",
    tools_used: &["plan_mirror_relay"],
    tool_chain: &["plan_mirror_relay", "plan_mirror_relays"],
};

const ENERGY_MARKET_RESEARCHER: AgentRole = AgentRole {
    id: "energy-market-researcher",
    role: "Energy Market Researcher",
    agent_name: "ATLAS Energy Market Researcher",
    topic: "energy",
    tools_used: &["get_energy_market"],
    tool_chain: &["get_energy_market", "research_energy_markets"],
};

const HUB_PLANNER: AgentRole = AgentRole {
    id: "hub-planner",
    role: "Hub Planner",
    agent_name: "ATLAS Hub Planner",
    topic: "energy",
    tools_used: &["get_energy_hubs"],
    tool_chain: &["get_energy_hubs", "plan_energy_hubs"],
};

const GRID_DISPATCHER: AgentRole = AgentRole {
    id: "beam-router",
    role: "Beam Router",
    agent_name: "ATLAS Beam Router",
    topic: "energy",
    tools_used: &[
        "get_continental_energy",
        "get_grid_state",
        "get_weather_conditions",
        "compute_link_budget",
        "plan_constellation",
        "get_receivers",
    ],
    tool_chain: &[
        "get_continental_energy",
        "get_grid_state",
        "get_weather_conditions",
        "plan_constellation",
        "compute_link_budget",
        "get_receivers",
        "dispatch_grid",
    ],
};

const COORDINATOR: AgentRole = AgentRole {
    id: "coordinator",
    role: "Coordinator",
    agent_name: "ATLAS Coordinator",
    topic: "coordinator",
    tools_used: &["get_neo_today"],
    tool_chain: &["get_neo_today", "coordinate"],
};

fn finding_event(topic: &str, role: &AgentRole, status: &str, item: Value) -> Value {
    let mut item = item.as_object().cloned().unwrap_or_default();
    item.insert("role".to_string(), json!(role.role));
    item.insert("agent_name".to_string(), json!(role.agent_name));
    item.insert("status".to_string(), json!(status));
    item.insert("tools_used".to_string(), json!(role.tools_used));
    item.insert("tool_chain".to_string(), json!(role.tool_chain));

    json!({
        "type": "finding",
        "topic": topic,
        "role": role.role,
        "agent_name": role.agent_name,
        "status": status,
        "tools_used": role.tools_used,
        "tool_chain": role.tool_chain,
        "item": Value::Object(item),
    })
}

pub fn agent_roster_event(activity: TopicActivity) -> Value {
    let roles = [
        ORBIT_MONITOR,
        MIRROR_RELAY_PLANNER,
        ENERGY_MARKET_RESEARCHER,
        HUB_PLANNER,
        GRID_DISPATCHER,
        COORDINATOR,
    ];
    let agents = roles
        .iter()
        .map(|role| {
            let active = match role.topic {
                "seismic" => activity.seismic_active,
                "orbital" => activity.orbital_active,
                "energy" => activity.energy_active,
                // The coordinator synthesises every topic, so it is active whenever
                // any monitored topic is.
                "coordinator" => {
                    activity.seismic_active || activity.orbital_active || activity.energy_active
                }
                _ => false,
            };
            json!({
                "id": role.id,
                "role": role.role,
                "agent_name": role.agent_name,
                "topic": role.topic,
                "status": if active { "active" } else { "stopped" },
                "tools_used": role.tools_used,
                "tool_chain": role.tool_chain,
            })
        })
        .collect::<Vec<_>>();
    json!({ "type": "agent_roster", "agents": agents })
}

fn strongest_energy_hub(continental: &Value) -> Option<EnergyHubSnapshot> {
    let continents = continental.get("continents")?.as_array()?;
    continents
        .iter()
        .filter_map(|item| {
            let transferable_gw = item.get("simulation_transferable_gw")?.as_f64()?;
            let receiver = item.get("receiver");
            Some(EnergyHubSnapshot {
                continent: item
                    .get("continent")
                    .or_else(|| item.get("name"))?
                    .as_str()?
                    .to_string(),
                source_name: item.get("source_name")?.as_str()?.to_string(),
                receiver_name: receiver
                    .and_then(|r| r.get("name"))
                    .or_else(|| item.get("receiver_name"))?
                    .as_str()?
                    .to_string(),
                transferable_gw,
            })
        })
        .max_by(|a, b| {
            a.transferable_gw
                .partial_cmp(&b.transferable_gw)
                .unwrap_or(std::cmp::Ordering::Equal)
        })
}

struct EnergyHubSnapshot {
    continent: String,
    source_name: String,
    receiver_name: String,
    transferable_gw: f64,
}

/// Spawn every topic loop. Called once from `main`.
pub fn spawn_loops(state: SharedState) {
    tokio::spawn(seismic_loop(state.clone()));
    tokio::spawn(orbital_loop(state.clone()));
    tokio::spawn(energy_loop(state.clone()));
    tokio::spawn(coordinator_loop(state));
}

// ----------------------------- SEISMIC --------------------------------------
// Event-driven: drains the work queue, pacing ~1 quake / 1800ms. For each:
// emit dispatch → fetch tile → Perceiver → Planner → emit finding → coordinator.
async fn seismic_loop(state: SharedState) {
    loop {
        let active = { state.swarm.lock().await.seismic_active };
        if !active || !state.config.llm_configured() {
            tokio::time::sleep(Duration::from_millis(500)).await;
            continue;
        }

        // Pull the next quake off the queue (top-mag first).
        let next = {
            let mut sw = state.swarm.lock().await;
            // Keep the queue ordered by magnitude so we analyse the biggest first.
            sw.seismic_queue.make_contiguous().sort_by(|a, b| {
                b.mag
                    .partial_cmp(&a.mag)
                    .unwrap_or(std::cmp::Ordering::Equal)
            });
            sw.seismic_queue.pop_front()
        };
        let Some(q) = next else {
            tokio::time::sleep(Duration::from_millis(800)).await;
            continue;
        };

        // dispatch — frontend launches a drone + scan ring.
        emit(
            &state,
            json!({
                "type": "dispatch", "topic": "seismic", "id": q.id,
                "lat": q.lat, "lon": q.lon, "mag": q.mag, "place": q.place,
            }),
        );

        // Fetch a real GIBS satellite tile (base64 data URI) for the Perceiver.
        let tile = gibs::fetch_tile(&state.http, q.lat, q.lon).await;
        let (data_uri, tile_date) = match &tile {
            Some((u, d)) => (Some(u.clone()), Some(d.clone())),
            None => (None, None),
        };

        // Perceiver (vision) → Planner (triage). Both strict JSON.
        let mut total_ms: u64 = 0;
        let mut tps: Option<u64> = None;

        let perception = match &data_uri {
            Some(uri) => match agents::perceive(&state, &q, uri).await {
                Ok((p, ms, t)) => {
                    total_ms += ms;
                    if t.is_some() {
                        tps = t;
                    }
                    p
                }
                Err(e) => {
                    tracing::warn!(error = %e, "perceiver failed");
                    Value::Null
                }
            },
            None => Value::Null,
        };

        let plan = match agents::plan(&state, &q, &perception).await {
            Ok((p, ms, t)) => {
                total_ms += ms;
                if t.is_some() {
                    tps = t;
                }
                p
            }
            Err(e) => {
                tracing::warn!(error = %e, "planner failed");
                Value::Null
            }
        };

        let severity = plan.get("severity").and_then(|s| s.as_i64()).unwrap_or(1);
        let priority = plan
            .get("priority")
            .and_then(|p| p.as_i64())
            .unwrap_or((q.mag * 12.0) as i64);
        let headline = plan
            .get("headline")
            .and_then(|h| h.as_str())
            .unwrap_or("assessment pending")
            .to_string();
        let action = plan
            .get("recommended_action")
            .and_then(|a| a.as_str())
            .unwrap_or("")
            .to_string();

        emit(
            &state,
            json!({
                "type": "finding", "topic": "seismic",
                "item": {
                    "id": q.id, "mag": q.mag, "place": q.place, "lat": q.lat, "lon": q.lon,
                    "severity": severity, "priority": priority,
                    "headline": headline, "action": action,
                    "perception": perception,
                    "tile": data_uri, "tile_date": tile_date,
                    "ms": total_ms, "tps": tps,
                }
            }),
        );

        record_finding(&state, "SEISMIC", severity, &headline).await;

        tokio::time::sleep(Duration::from_millis(1800)).await;
    }
}

// ----------------------------- ORBITAL --------------------------------------
// Loop ~9s: compute conjunctions, run ConjunctionScreener, emit finding + conjunctions.
async fn orbital_loop(state: SharedState) {
    loop {
        let active = { state.swarm.lock().await.orbital_active };
        if !active || !state.config.llm_configured() {
            tokio::time::sleep(Duration::from_millis(500)).await;
            continue;
        }

        let conj = tools::compute_conjunctions(&state, 40.0).await;
        let approaches = conj
            .get("approaches")
            .and_then(|a| a.as_array())
            .cloned()
            .unwrap_or_default();

        // Drive the red link lines on the frontend.
        let pretty: Vec<Value> = approaches
            .iter()
            .map(|a| {
                json!({
                    "asset": a.get("asset"),
                    "object": a.get("object"),
                    "distance_km": a.get("distance_km"),
                })
            })
            .collect();
        emit(
            &state,
            json!({ "type": "conjunctions", "approaches": pretty }),
        );

        let closest_km = conj.get("closest_km").and_then(|c| c.as_f64());
        let Some(closest_km) = closest_km else {
            tokio::time::sleep(Duration::from_secs(4)).await;
            continue;
        };

        match agents::monitor_orbits(&state).await {
            Ok((j, ms, tps)) => {
                let risk = j
                    .get("risk_level")
                    .and_then(|r| r.as_str())
                    .unwrap_or("low")
                    .to_string();
                let headline = j
                    .get("headline")
                    .and_then(|h| h.as_str())
                    .unwrap_or("")
                    .to_string();
                let rec = j
                    .get("recommended_action")
                    .and_then(|a| a.as_str())
                    .unwrap_or("")
                    .to_string();
                let first = approaches.first();
                let asset = first
                    .and_then(|a| a.get("asset"))
                    .and_then(|s| s.as_str())
                    .unwrap_or("ISS (ZARYA)")
                    .to_string();
                let object = first
                    .and_then(|a| a.get("object"))
                    .and_then(|s| s.as_str())
                    .unwrap_or("")
                    .to_string();

                emit(
                    &state,
                    finding_event(
                        "orbital",
                        &ORBIT_MONITOR,
                        "complete",
                        json!({
                            "risk_level": risk, "headline": headline,
                            "recommended_action": rec, "details": j.get("details").cloned().unwrap_or(Value::Null),
                            "closest_km": closest_km, "asset": asset, "object": object,
                            "ms": ms, "tps": tps,
                        }),
                    ),
                );
                record_finding(&state, "ORBITAL", risk_sev(&risk), &headline).await;
            }
            Err(e) => tracing::warn!(error = %e, "orbit monitor failed"),
        }

        tokio::time::sleep(Duration::from_secs(4)).await;
    }
}

fn risk_sev(level: &str) -> i64 {
    match level {
        "critical" => 5,
        "high" => 4,
        "moderate" => 3,
        _ => 2,
    }
}

// ----------------------------- ENERGY ---------------------------------------
// Loop ~12s: read grid, run GridDispatcher, emit finding + grid (beam).
async fn energy_loop(state: SharedState) {
    loop {
        let active = { state.swarm.lock().await.energy_active };
        if !active || !state.config.llm_configured() {
            tokio::time::sleep(Duration::from_millis(500)).await;
            continue;
        }

        // Wall-clock start of this iteration's real work; used to derive the
        // battery integration step (dt_hours) from measured elapsed time rather
        // than a hard-coded constant, since the loop pacing is 6s sleep + variable
        // sequential LLM latency, not a fixed 12s.
        let iter_start = Instant::now();

        let grid = tools::get_grid_state(&state).await;
        let scotland_wind_pct = grid
            .get("scotland_wind_pct")
            .cloned()
            .unwrap_or(Value::Null);
        let london_intensity = grid.get("london_intensity").cloned().unwrap_or(Value::Null);
        let continental = tools::get_continental_energy(&state).await;
        let continents = continental
            .get("continents")
            .cloned()
            .unwrap_or_else(|| json!([]));
        let active_deals = build_active_energy_deals(&state, &continental).await;
        emit(
            &state,
            json!({
                "type": "energy_deals",
                "topic": "energy",
                "active_deals": active_deals,
                "deals": active_deals,
            }),
        );
        if let Some(hub) = strongest_energy_hub(&continental) {
            emit(
                &state,
                finding_event(
                    "energy",
                    &HUB_PLANNER,
                    "tool-ready",
                    json!({
                        "headline": format!("{} → {}", hub.continent, hub.receiver_name),
                        "details": format!("{} can stage {:.1} simulation GW to {}", hub.source_name, hub.transferable_gw, hub.receiver_name),
                        "source_hub": hub.source_name,
                        "receiver_hub": hub.receiver_name,
                        "transferable_gw": hub.transferable_gw,
                    }),
                ),
            );
        }

        match agents::plan_mirror_relays(&state).await {
            Ok((j, ms, tps)) => {
                let headline = j
                    .get("headline")
                    .and_then(|h| h.as_str())
                    .unwrap_or("Mirror relay plan ready")
                    .to_string();
                emit(
                    &state,
                    finding_event(
                        "energy",
                        &MIRROR_RELAY_PLANNER,
                        "complete",
                        json!({
                            "headline": headline,
                            "details": j.get("details").cloned().unwrap_or(Value::Null),
                            "recommended_action": j.get("recommended_action").cloned().unwrap_or(Value::Null),
                            "primary_route": j.get("primary_route").cloned().unwrap_or(Value::Null),
                            "beam_geometry": j.get("beam_geometry").cloned().unwrap_or(Value::Null),
                            "ms": ms, "tps": tps,
                        }),
                    ),
                );
            }
            Err(e) => tracing::warn!(error = %e, "mirror relay planner failed"),
        }

        match agents::research_energy_markets(&state).await {
            Ok((j, ms, tps)) => {
                let headline = j
                    .get("headline")
                    .and_then(|h| h.as_str())
                    .unwrap_or("Energy market ranked")
                    .to_string();
                emit(
                    &state,
                    finding_event(
                        "energy",
                        &ENERGY_MARKET_RESEARCHER,
                        "complete",
                        json!({
                            "headline": headline,
                            "details": j.get("details").cloned().unwrap_or(Value::Null),
                            "recommended_action": j.get("recommended_action").cloned().unwrap_or(Value::Null),
                            "top_market": j.get("top_market").cloned().unwrap_or(Value::Null),
                            "market_signal": j.get("market_signal").cloned().unwrap_or(Value::Null),
                            "ms": ms, "tps": tps,
                        }),
                    ),
                );
            }
            Err(e) => tracing::warn!(error = %e, "energy market researcher failed"),
        }

        match agents::plan_energy_hubs(&state).await {
            Ok((j, ms, tps)) => {
                let headline = j
                    .get("headline")
                    .and_then(|h| h.as_str())
                    .unwrap_or("Hub plan ready")
                    .to_string();
                emit(
                    &state,
                    finding_event(
                        "energy",
                        &HUB_PLANNER,
                        "complete",
                        json!({
                            "headline": headline,
                            "details": j.get("details").cloned().unwrap_or(Value::Null),
                            "recommended_action": j.get("recommended_action").cloned().unwrap_or(Value::Null),
                            "source_hub": j.get("source_hub").cloned().unwrap_or(Value::Null),
                            "receiver_hub": j.get("receiver_hub").cloned().unwrap_or(Value::Null),
                            "battery_plan": j.get("battery_plan").cloned().unwrap_or(Value::Null),
                            "ms": ms, "tps": tps,
                        }),
                    ),
                );
            }
            Err(e) => tracing::warn!(error = %e, "hub planner failed"),
        }

        match agents::dispatch_grid(&state).await {
            Ok((j, ms, tps)) => {
                let beam_active = j
                    .get("beam_active")
                    .and_then(|b| b.as_bool())
                    .unwrap_or(false);
                let estimated_mw = j.get("estimated_mw").and_then(|m| m.as_i64()).unwrap_or(0);
                let urgency = j
                    .get("urgency")
                    .and_then(|u| u.as_str())
                    .unwrap_or("low")
                    .to_string();
                let headline = j
                    .get("headline")
                    .and_then(|h| h.as_str())
                    .unwrap_or("")
                    .to_string();
                let rationale = j
                    .get("rationale")
                    .and_then(|r| r.as_str())
                    .unwrap_or("")
                    .to_string();

                // BEAM-ROUTER additions (SIMULATION routing decision).
                let chosen_transmitter = j
                    .get("chosen_transmitter")
                    .and_then(|v| v.as_str())
                    .unwrap_or("")
                    .to_string();
                let chosen_receiver = j
                    .get("chosen_receiver")
                    .and_then(|v| v.as_str())
                    .unwrap_or("")
                    .to_string();
                let relays_needed = j.get("relays_needed").and_then(|v| v.as_i64()).unwrap_or(0);
                let delivered_mw = j
                    .get("delivered_mw")
                    .and_then(|v| v.as_f64())
                    .unwrap_or(0.0);
                let loss_pct = j.get("loss_pct").and_then(|v| v.as_f64()).unwrap_or(0.0);
                let clear_sky = j
                    .get("clear_sky")
                    .and_then(|v| v.as_bool())
                    .unwrap_or(false);

                // Charge the chosen receiver battery (SIMULATION) from delivered power,
                // which then dispatches to its local grid. dt_hours is the measured
                // wall-clock elapsed time of this iteration (≈ 6s sleep + sequential
                // LLM latency), so the charge/dispatch integral matches real cadence.
                let (receiver_battery_soc, receiver_dispatched_mw) = if beam_active
                    && delivered_mw > 0.0
                {
                    let dt_hours = iter_start.elapsed().as_secs_f64() / 3600.0;
                    let mut fleet = state.receivers.lock().await;
                    // Match the LLM's chosen receiver by name; fall back to the first site.
                    let idx = fleet
                        .iter()
                        .position(|r| r.name == chosen_receiver)
                        .unwrap_or(0);
                    let report = if let Some(r) = fleet.get_mut(idx) {
                        // `delivered_mw` is already post-PV ELECTRICAL power (after the
                        // ~0.45 photovoltaic conversion), i.e. the usable energy stored.
                        crate::receivers::charge_and_dispatch(r, delivered_mw, dt_hours)
                    } else {
                        Value::Null
                    };
                    let snapshot = crate::receivers::get_receivers(&fleet);
                    drop(fleet); // release lock before emit/.await
                    let soc = report.get("battery_soc").and_then(|v| v.as_f64());
                    let dispatched = report.get("dispatched_to_grid_mw").and_then(|v| v.as_f64());
                    emit(
                        &state,
                        json!({
                            "type": "receivers",
                            "beam_active": beam_active,
                            "delivered_mw": delivered_mw,
                            "chosen_receiver": chosen_receiver,
                            "dispatch": report,
                            "fleet": snapshot,
                        }),
                    );
                    (soc, dispatched)
                } else {
                    (None, None)
                };

                emit(
                    &state,
                    finding_event(
                        "energy",
                        &GRID_DISPATCHER,
                        "complete",
                        json!({
                            "urgency": urgency, "headline": headline, "rationale": rationale,
                            "details": rationale,
                            "estimated_mw": estimated_mw, "beam_active": beam_active,
                            "scotland_wind_pct": scotland_wind_pct,
                            "london_intensity": london_intensity,
                            // ADDITIVE BEAM-ROUTER fields (existing shape preserved above).
                            "chosen_transmitter": chosen_transmitter,
                            "chosen_receiver": chosen_receiver,
                            "relays_needed": relays_needed,
                            "delivered_mw": delivered_mw,
                            "loss_pct": loss_pct,
                            "clear_sky": clear_sky,
                            "receiver_battery_soc": receiver_battery_soc,
                            "receiver_dispatched_mw": receiver_dispatched_mw,
                            "ms": ms, "tps": tps,
                        }),
                    ),
                );
                // Drive the Scotland→relay→London beam visual.
                emit(
                    &state,
                    json!({
                        "type": "grid", "beam_active": beam_active,
                        "scotland_wind_pct": scotland_wind_pct,
                        "london_intensity": london_intensity,
                        "estimated_mw": estimated_mw,
                    }),
                );
                emit(
                    &state,
                    json!({
                        "type": "energy",
                        "continents": continents,
                        "active_deals": active_deals,
                        "total_simulation_transferable_gw": continental
                            .get("total_simulation_transferable_gw")
                            .cloned()
                            .unwrap_or(Value::Null),
                    }),
                );
                record_finding(&state, "ENERGY", urgency_sev(&urgency), &headline).await;
            }
            Err(e) => tracing::warn!(error = %e, "grid dispatcher failed"),
        }

        tokio::time::sleep(Duration::from_secs(6)).await;
    }
}

fn urgency_sev(level: &str) -> i64 {
    match level {
        "high" => 4,
        "medium" => 3,
        _ => 2,
    }
}

async fn build_active_energy_deals(state: &SharedState, continental: &Value) -> Vec<Value> {
    let mut routes = continental
        .get("continents")
        .and_then(|v| v.as_array())
        .cloned()
        .unwrap_or_default();
    routes.sort_by(|a, b| {
        let a_gw = a
            .get("simulation_transferable_gw")
            .and_then(|v| v.as_f64())
            .unwrap_or(0.0);
        let b_gw = b
            .get("simulation_transferable_gw")
            .and_then(|v| v.as_f64())
            .unwrap_or(0.0);
        b_gw.partial_cmp(&a_gw).unwrap_or(std::cmp::Ordering::Equal)
    });

    let selected = routes
        .into_iter()
        .filter(|route| {
            let receiver = route.get("receiver");
            receiver.is_some()
                && route.get("lat").and_then(|v| v.as_f64()).is_some()
                && route.get("lon").and_then(|v| v.as_f64()).is_some()
                && receiver
                    .and_then(|r| r.get("lat"))
                    .and_then(|v| v.as_f64())
                    .is_some()
                && receiver
                    .and_then(|r| r.get("lon"))
                    .and_then(|v| v.as_f64())
                    .is_some()
        })
        .take(4)
        .collect::<Vec<_>>();
    if selected.is_empty() {
        return Vec::new();
    }

    // Build the weather-site list and record, per selected route, the actual
    // indices of its source/receiver entries in that list. Capturing the indices
    // in the same pass that pushes the sites removes the latent dual-invariant
    // where the consumer below recomputed `route_index * 2`: if a route ever
    // contributes a different number of sites (e.g. a missing receiver lat/lon
    // were the `selected` filter loosened), the stride math would silently
    // mismatch every later route's cloud cover to the wrong site.
    let mut owned_sites = Vec::new();
    let mut route_weather_idx: Vec<(Option<usize>, Option<usize>)> = Vec::with_capacity(selected.len());
    for route in &selected {
        let receiver = route.get("receiver").unwrap_or(&Value::Null);
        let source_name = route
            .get("source_name")
            .and_then(|v| v.as_str())
            .unwrap_or("source");
        let receiver_name = receiver
            .get("name")
            .and_then(|v| v.as_str())
            .unwrap_or("receiver");
        let source_idx = if let (Some(lat), Some(lon)) = (
            route.get("lat").and_then(|v| v.as_f64()),
            route.get("lon").and_then(|v| v.as_f64()),
        ) {
            owned_sites.push((format!("{source_name} transmitter"), lat, lon));
            Some(owned_sites.len() - 1)
        } else {
            None
        };
        let receiver_idx = if let (Some(lat), Some(lon)) = (
            receiver.get("lat").and_then(|v| v.as_f64()),
            receiver.get("lon").and_then(|v| v.as_f64()),
        ) {
            owned_sites.push((format!("{receiver_name} receiver"), lat, lon));
            Some(owned_sites.len() - 1)
        } else {
            None
        };
        route_weather_idx.push((source_idx, receiver_idx));
    }

    let site_refs = owned_sites
        .iter()
        .map(|(name, lat, lon)| (name.as_str(), *lat, *lon))
        .collect::<Vec<_>>();
    let weather = crate::weather::get_weather_conditions(state, &site_refs).await;
    let weather_sites = weather
        .get("sites")
        .and_then(|v| v.as_array())
        .cloned()
        .unwrap_or_default();

    selected
        .iter()
        .enumerate()
        .filter_map(|(route_index, route)| {
            let receiver = route.get("receiver")?;
            let source_lat = route.get("lat")?.as_f64()?;
            let source_lon = route.get("lon")?.as_f64()?;
            let receiver_lat = receiver.get("lat")?.as_f64()?;
            let receiver_lon = receiver.get("lon")?.as_f64()?;
            let (source_idx, receiver_idx) = route_weather_idx
                .get(route_index)
                .copied()
                .unwrap_or((None, None));
            let source_cloud = source_idx
                .and_then(|i| weather_sites.get(i))
                .and_then(site_cloud_cover_pct);
            let receiver_cloud = receiver_idx
                .and_then(|i| weather_sites.get(i))
                .and_then(site_cloud_cover_pct);
            let input_mw = route
                .get("receiver")
                .and_then(|r| r.get("target_load_mw"))
                .and_then(|v| v.as_f64())
                .or_else(|| {
                    route.get("simulation_transferable_gw")
                        .and_then(|v| v.as_f64())
                        .map(|gw| (gw * 1000.0).min(1_200.0))
                })
                .unwrap_or(300.0)
                .max(50.0);
            let constellation = crate::beam_physics::plan_constellation(
                (source_lat, source_lon),
                (receiver_lat, receiver_lon),
                720.0,
            );
            // plan_constellation always emits `hops`; this fallback is defensive.
            // Aligned with the compute_link_budget tool default (tools.rs) so both
            // paths assume the same hop count if the field is ever absent.
            let hops = constellation
                .get("hops")
                .and_then(|v| v.as_u64())
                .unwrap_or(2) as u32;
            let budget = crate::beam_physics::compute_link_budget(
                (source_lat, source_lon),
                (receiver_lat, receiver_lon),
                hops,
                source_cloud.unwrap_or(0.0),
                receiver_cloud.unwrap_or(0.0),
                input_mw,
            );
            let delivered_mw = budget
                .get("delivered_mw")
                .and_then(|v| v.as_f64())
                .unwrap_or(0.0);
            let gate = deal_weather_gate(source_cloud, receiver_cloud, delivered_mw);
            let source_name = route
                .get("source_name")
                .and_then(|v| v.as_str())
                .unwrap_or("source");
            let receiver_name = receiver
                .get("name")
                .and_then(|v| v.as_str())
                .unwrap_or("receiver");
            Some(json!({
                "id": route.get("id").and_then(|v| v.as_str()).unwrap_or("route"),
                "route_id": route.get("id").and_then(|v| v.as_str()).unwrap_or("route"),
                "status": gate.status,
                "delivered_mw": round_json(delivered_mw),
                "transferable_gw": route.get("simulation_transferable_gw").and_then(|v| v.as_f64()).map(round_json),
                "source": {
                    "name": source_name,
                    "continent": route.get("continent").cloned().unwrap_or(Value::Null),
                    "lat": source_lat,
                    "lon": source_lon,
                    "producer_signal": route.get("producer_signal").cloned().unwrap_or(Value::Null),
                },
                "receiver": {
                    "name": receiver_name,
                    "continent": receiver.get("continent").or_else(|| route.get("destination_continent")).cloned().unwrap_or(Value::Null),
                    "lat": receiver_lat,
                    "lon": receiver_lon,
                    "consumer_signal": receiver.get("consumer_signal").or_else(|| route.get("consumer_signal")).cloned().unwrap_or(Value::Null),
                    "target_load_mw": receiver.get("target_load_mw").cloned().unwrap_or(Value::Null),
                    "battery_gwh": receiver.get("battery_gwh").cloned().unwrap_or(Value::Null),
                },
                "cloud_cover": {
                    "source_pct": gate.source_cloud.map(round_json),
                    "receiver_pct": gate.receiver_cloud.map(round_json),
                    "max_pct": gate.max_cloud.map(round_json),
                    "available": gate.max_cloud.is_some(),
                    "clear": gate.clear,
                    "blocked": gate.blocked,
                    "status": gate.status,
                },
                "weather": {
                    "transmitter": source_name,
                    "receiver": receiver_name,
                    "source": weather.get("source").cloned().unwrap_or_else(|| json!("open-meteo")),
                    "error": weather.get("error").cloned().unwrap_or(Value::Null),
                    "cloud_cover_pct": gate.max_cloud.map(round_json),
                    "source_cloud_cover_pct": gate.source_cloud.map(round_json),
                    "receiver_cloud_cover_pct": gate.receiver_cloud.map(round_json),
                    "available": gate.max_cloud.is_some(),
                    "status": gate.status,
                    "clear": gate.clear,
                    "beam_active": gate.beam_active,
                    "delivered_mw": round_json(delivered_mw),
                    "loss_pct": budget.get("loss_pct").and_then(|v| v.as_f64()).map(round_json),
                },
                "beam": {
                    "constellation": constellation,
                    "link_budget": budget,
                },
                "deal": {
                    "id": route.get("id").and_then(|v| v.as_str()).unwrap_or("route"),
                    "name": format!("{} -> {}", source_name, receiver_name),
                    "route": format!("{} -> {}", route.get("continent").and_then(|v| v.as_str()).unwrap_or("source"), receiver.get("continent").or_else(|| route.get("destination_continent")).and_then(|v| v.as_str()).unwrap_or("receiver")),
                    "status": gate.status,
                    "delivered_mw": round_json(delivered_mw),
                },
                "trade": {
                    "id": format!("trade-{}", route.get("id").and_then(|v| v.as_str()).unwrap_or("route")),
                    "name": "Intercontinental beam trade",
                    "route": format!("{} -> {}", source_name, receiver_name),
                    "status": gate.status,
                    "delivered_mw": round_json(delivered_mw),
                },
            }))
        })
        .collect()
}

#[derive(Debug, Clone, Copy, PartialEq)]
struct DealWeatherGate {
    source_cloud: Option<f64>,
    receiver_cloud: Option<f64>,
    max_cloud: Option<f64>,
    status: &'static str,
    clear: Option<bool>,
    blocked: bool,
    beam_active: bool,
}

fn site_cloud_cover_pct(site: &Value) -> Option<f64> {
    site.get("cloud_cover_pct")
        .and_then(|v| v.as_f64())
        .filter(|v| v.is_finite())
        .map(|v| v.clamp(0.0, 100.0))
}

fn deal_weather_gate(
    source_cloud: Option<f64>,
    receiver_cloud: Option<f64>,
    delivered_mw: f64,
) -> DealWeatherGate {
    let max_cloud = match (source_cloud, receiver_cloud) {
        (Some(source), Some(receiver)) => Some(source.max(receiver)),
        (Some(source), None) => Some(source),
        (None, Some(receiver)) => Some(receiver),
        (None, None) => None,
    };
    let (status, clear, blocked) = match max_cloud {
        Some(cloud) if cloud >= crate::weather::BLOCKING_CLOUD_THRESHOLD => {
            ("cloud_blocked", Some(false), true)
        }
        Some(cloud) if cloud >= crate::weather::CLEAR_CLOUD_THRESHOLD => {
            ("degraded", Some(false), false)
        }
        Some(_) => ("clear", Some(true), false),
        None => ("weather_unavailable", None, false),
    };

    DealWeatherGate {
        source_cloud,
        receiver_cloud,
        max_cloud,
        status,
        clear,
        blocked,
        beam_active: delivered_mw >= 5.0 && !blocked,
    }
}

fn round_json(value: f64) -> f64 {
    (value * 100.0).round() / 100.0
}

// --------------------------- COORDINATOR ------------------------------------
// ~5s when findings changed: synthesise global status + ranked board.
async fn coordinator_loop(state: SharedState) {
    loop {
        tokio::time::sleep(Duration::from_secs(5)).await;

        let (dirty, any_active, mut findings) = {
            let sw = state.swarm.lock().await;
            let any = sw.seismic_active || sw.orbital_active || sw.energy_active;
            let f: Vec<Finding> = sw.findings.values().cloned().collect();
            (sw.coord_dirty, any, f)
        };
        if !dirty || !any_active || findings.is_empty() || !state.config.llm_configured() {
            continue;
        }
        {
            let mut sw = state.swarm.lock().await;
            sw.coord_dirty = false;
        }

        findings.sort_by(|a, b| b.sev.cmp(&a.sev));
        let summary = findings
            .iter()
            .map(|f| format!("{} — SEV{}: {}", f.label, f.sev, f.headline))
            .collect::<Vec<_>>()
            .join("\n");

        match agents::coordinate(&state, &summary).await {
            Ok((j, _ms, _tps)) => {
                let status = j
                    .get("global_status")
                    .and_then(|s| s.as_str())
                    .unwrap_or("NOMINAL")
                    .to_string();
                let headline = j
                    .get("headline")
                    .and_then(|h| h.as_str())
                    .unwrap_or("")
                    .to_string();
                let ranked: Vec<Value> = findings
                    .iter()
                    .take(4)
                    .map(|f| json!({ "label": f.label, "sev": f.sev, "headline": f.headline }))
                    .collect();
                emit(
                    &state,
                    json!({
                        "type": "coordinator", "status": status,
                        "headline": headline, "ranked": ranked,
                    }),
                );
            }
            Err(e) => tracing::warn!(error = %e, "coordinator failed"),
        }
    }
}

// --------------------------- DEMO INJECTION ---------------------------------
/// Push one synthetic major coastal quake into the seismic work queue.
pub async fn inject_demo_quake(state: &SharedState) {
    use crate::state::QuakeFeature;
    // A few real-ish coastal epicentres; pick one pseudo-randomly by time.
    let coasts: &[(&str, f64, f64)] = &[
        ("off the coast of central Chile (SYNTHETIC)", -71.6, -33.4),
        ("near the coast of Honshu, Japan (SYNTHETIC)", 141.9, 38.3),
        ("offshore Oaxaca, Mexico (SYNTHETIC)", -96.2, 15.8),
        ("Sumatra, Indonesia coast (SYNTHETIC)", 99.8, 0.2),
        ("Kermadec Islands, New Zealand (SYNTHETIC)", -177.9, -30.2),
    ];
    let now = chrono::Utc::now().timestamp_millis();
    let idx = (now as usize / 137) % coasts.len();
    let (place, lon, lat) = coasts[idx];
    // Magnitude 6.2–7.8.
    let mag = 6.2 + ((now % 1600) as f64) / 1000.0;
    let q = QuakeFeature {
        id: format!("synthetic-{now}"),
        mag: (mag * 10.0).round() / 10.0,
        place: place.to_string(),
        lon,
        lat,
        depth: 10.0,
    };
    let mut sw = state.swarm.lock().await;
    sw.seen_quakes.insert(q.id.clone());
    sw.seismic_queue.push_back(q);
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn finding_event_repeats_agent_metadata_on_event_and_item() {
        let event = finding_event(
            "energy",
            &GRID_DISPATCHER,
            "complete",
            json!({ "headline": "Route surplus wind", "urgency": "medium" }),
        );

        assert_eq!(event.get("type").and_then(|v| v.as_str()), Some("finding"));
        assert_eq!(event.get("topic").and_then(|v| v.as_str()), Some("energy"));
        assert_eq!(
            event.get("role").and_then(|v| v.as_str()),
            Some("Beam Router")
        );
        assert_eq!(
            event.get("agent_name").and_then(|v| v.as_str()),
            Some("ATLAS Beam Router")
        );
        assert_eq!(
            event.get("status").and_then(|v| v.as_str()),
            Some("complete")
        );
        assert_eq!(
            event
                .get("tools_used")
                .and_then(|v| v.as_array())
                .and_then(|tools| tools.first())
                .and_then(|v| v.as_str()),
            Some("get_continental_energy")
        );

        let item = event.get("item").expect("finding includes item");
        assert_eq!(
            item.get("role").and_then(|v| v.as_str()),
            Some("Beam Router")
        );
        assert_eq!(
            item.get("tool_chain")
                .and_then(|v| v.as_array())
                .and_then(|chain| chain.last())
                .and_then(|v| v.as_str()),
            Some("dispatch_grid")
        );
        assert_eq!(
            item.get("headline").and_then(|v| v.as_str()),
            Some("Route surplus wind")
        );
    }

    #[test]
    fn agent_roster_event_reports_orbital_energy_and_coordinator_roles() {
        let roster = agent_roster_event(TopicActivity {
            seismic_active: false,
            orbital_active: true,
            energy_active: false,
        });

        assert_eq!(
            roster.get("type").and_then(|v| v.as_str()),
            Some("agent_roster")
        );
        let agents = roster
            .get("agents")
            .and_then(|v| v.as_array())
            .expect("agents array");
        let roles: Vec<&str> = agents
            .iter()
            .filter_map(|agent| agent.get("role").and_then(|v| v.as_str()))
            .collect();

        assert!(roles.contains(&"Orbit Monitor"));
        assert!(roles.contains(&"Mirror Relay Planner"));
        assert!(roles.contains(&"Energy Market Researcher"));
        assert!(roles.contains(&"Hub Planner"));
        assert!(roles.contains(&"Beam Router"));
        assert!(roles.contains(&"Coordinator"));
        assert!(!roles.iter().any(|role| role.contains("Seismic")));

        let orbit_monitor = agents
            .iter()
            .find(|agent| agent.get("role").and_then(|v| v.as_str()) == Some("Orbit Monitor"))
            .expect("orbit monitor role");
        assert_eq!(
            orbit_monitor.get("status").and_then(|v| v.as_str()),
            Some("active")
        );

        let beam_router = agents
            .iter()
            .find(|agent| agent.get("role").and_then(|v| v.as_str()) == Some("Beam Router"))
            .expect("beam router role");
        assert_eq!(
            beam_router.get("status").and_then(|v| v.as_str()),
            Some("stopped")
        );
    }

    #[test]
    fn strongest_energy_hub_picks_highest_transferable_continent() {
        let continental = json!({
            "continents": [
                {
                    "name": "Europe",
                    "source_name": "Dogger Bank",
                    "receiver_name": "Montreal Hydro-Quebec data center battery receiver",
                    "simulation_transferable_gw": 22.5
                },
                {
                    "name": "Asia",
                    "source_name": "Tengger Desert Solar Park export node",
                    "receiver_name": "Ashburn/Northern Virginia data center battery receiver",
                    "simulation_transferable_gw": 41.25
                }
            ]
        });

        let hub = strongest_energy_hub(&continental).expect("hub snapshot");

        assert_eq!(hub.continent, "Asia");
        assert_eq!(hub.source_name, "Tengger Desert Solar Park export node");
        assert_eq!(
            hub.receiver_name,
            "Ashburn/Northern Virginia data center battery receiver"
        );
        assert_eq!(hub.transferable_gw, 41.25);
    }

    #[test]
    fn swarm_backend_has_no_banned_receiver_fixture() {
        let source = include_str!("swarm.rs");
        let stale_receiver = concat!("Johannes", "burg");

        assert!(!source.contains(stale_receiver));
    }

    #[test]
    fn deal_weather_gate_degrades_from_available_cloud_cover() {
        let gate = deal_weather_gate(Some(12.0), Some(64.0), 140.0);

        assert_eq!(gate.max_cloud, Some(64.0));
        assert_eq!(gate.status, "degraded");
        assert_eq!(gate.clear, Some(false));
        assert!(!gate.blocked);
        assert!(gate.beam_active);
    }

    #[test]
    fn deal_weather_gate_blocks_from_available_heavy_cloud_cover() {
        let gate = deal_weather_gate(Some(10.0), Some(86.0), 140.0);

        assert_eq!(gate.max_cloud, Some(86.0));
        assert_eq!(gate.status, "cloud_blocked");
        assert_eq!(gate.clear, Some(false));
        assert!(gate.blocked);
        assert!(!gate.beam_active);
    }

    #[test]
    fn deal_weather_gate_keeps_missing_weather_explicit() {
        let gate = deal_weather_gate(None, None, 140.0);

        assert_eq!(gate.max_cloud, None);
        assert_eq!(gate.status, "weather_unavailable");
        assert_eq!(gate.clear, None);
        assert!(!gate.blocked);
        assert!(gate.beam_active);
    }

    #[test]
    fn quake_feature_from_request_accepts_valid_payload() {
        let req = QuakeAnalysisRequest {
            id: Some("q1".to_string()),
            mag: 6.4,
            place: "San Francisco Bay".to_string(),
            lat: 37.8,
            lon: -122.3,
            depth_km: 12.0,
            image_data_uri: None,
        };

        let feature = quake_feature_from_request(&req).expect("valid quake");

        assert_eq!(feature.id, "q1");
        assert_eq!(feature.place, "San Francisco Bay");
        assert_eq!(feature.depth, 12.0);
    }

    #[test]
    fn quake_feature_from_request_rejects_bad_coordinates() {
        let req = QuakeAnalysisRequest {
            id: None,
            mag: 6.4,
            place: "Bad".to_string(),
            lat: 100.0,
            lon: -122.3,
            depth_km: 12.0,
            image_data_uri: None,
        };

        assert!(quake_feature_from_request(&req).is_none());
    }
}
