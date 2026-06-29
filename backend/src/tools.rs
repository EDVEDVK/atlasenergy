//! Real, server-side agent tools (no mocks). Each reads live cached data:
//!   * get_recent_quakes  → cached USGS features
//!   * get_grid_state     → same data as /api/grid
//!   * get_continental_energy → same data as /api/energy/continents
//!   * get_conjunctions   → sgp4-propagated ISS↔debris distances (km)
//!   * get_neo_today      → NASA NeoWs summary
//!
//! `tool_specs(names)` builds the verified OpenAI-compatible function-calling
//! tool array.

use serde_json::{json, Value};

use crate::state::SharedState;

/// Build the OpenAI-compatible `tools` array for the named tools.
pub fn tool_specs(names: &[&str]) -> Value {
    let specs: Vec<Value> = names.iter().filter_map(|n| spec(n)).collect();
    Value::Array(specs)
}

/// One tool's `{type:"function", function:{...}}` spec.
fn spec(name: &str) -> Option<Value> {
    let (description, parameters) = match name {
        "get_recent_quakes" => (
            "List recent earthquakes from the live USGS feed, filtered by minimum magnitude.",
            json!({ "type":"object",
                "properties": { "min_magnitude": { "type":"number" } },
                "required": ["min_magnitude"], "additionalProperties": false }),
        ),
        "get_grid_state" => (
            "Live UK grid state: Scotland vs London wind share (%), London carbon intensity (gCO2/kWh), and GB wind/demand (MW).",
            json!({ "type":"object", "properties": {}, "additionalProperties": false }),
        ),
        "get_continental_energy" => (
            "Continental annual electricity baseline from OWID/Ember/IEA plus fictional orbital receiver/battery assets for scenario planning. Use this for global surplus routing context; simulation fields are labelled.",
            json!({ "type":"object", "properties": {}, "additionalProperties": false }),
        ),
        "get_conjunctions" => (
            "Compute current close approaches (km) between crewed stations (ISS) and tracked debris from live orbital elements (SGP4).",
            json!({ "type":"object",
                "properties": { "threshold_km": { "type":"number" } },
                "required": ["threshold_km"], "additionalProperties": false }),
        ),
        "get_orbit_status" => (
            "Summarize live orbital monitoring state from cached TLEs and SGP4 conjunction screening.",
            json!({ "type":"object",
                "properties": { "threshold_km": { "type":"number" } },
                "required": ["threshold_km"], "additionalProperties": false }),
        ),
        "plan_mirror_relay" => (
            "Plan straight-line orbital mirror relay routes from named source hubs to receiver hubs using current energy corridor data, including producer and consumer signals.",
            json!({ "type":"object",
                "properties": { "max_routes": { "type":"integer" } },
                "required": ["max_routes"], "additionalProperties": false }),
        ),
        "get_energy_market" => (
            "Rank continental energy markets using real annual electricity baselines, data-center share signal, current UK grid context, and producer/consumer route signals.",
            json!({ "type":"object",
                "properties": { "max_markets": { "type":"integer" } },
                "required": ["max_markets"], "additionalProperties": false }),
        ),
        "get_energy_hubs" => (
            "Return named ATLAS scenario source and receiver hubs for intercontinental energy exchange, including producer and consumer signals.",
            json!({ "type":"object",
                "properties": { "max_hubs": { "type":"integer" } },
                "required": ["max_hubs"], "additionalProperties": false }),
        ),
        "get_neo_today" => (
            "Today's near-Earth asteroid summary from NASA NeoWs: count, hazardous count, and closest miss distance (km).",
            json!({ "type":"object", "properties": {}, "additionalProperties": false }),
        ),
        "get_weather_conditions" => (
            "REAL live cloud cover (%) per ground laser site from Open-Meteo (keyless). \
             Returns sites[] with cloud_cover_pct and clear (cloud<30) — gates whether a \
             site has a clear column to beam through. This is DATA.",
            json!({ "type":"object", "properties": {}, "additionalProperties": false }),
        ),
        "get_space_weather" => (
            "REAL geomagnetic storm summary for the last 7 days from NASA DONKI (GST): \
             recent_storms, max_kp, and level (quiet|active|storm). This is DATA.",
            json!({ "type":"object", "properties": {}, "additionalProperties": false }),
        ),
        "compute_link_budget" => (
            "SIMULATION: optical link budget for one ground-laser→orbital-mirror→receiver beam path. \
             Returns delivered_mw, delivered_fraction, per-stage losses, and a feasibility flag. \
             Beam/mirror/PV physics are clearly-labelled simulation, not metered power.",
            json!({ "type":"object",
                "properties": {
                    "tx_lat": { "type":"number" }, "tx_lon": { "type":"number" },
                    "rx_lat": { "type":"number" }, "rx_lon": { "type":"number" },
                    "hops": { "type":"integer" },
                    "cloud_tx_pct": { "type":"number" }, "cloud_rx_pct": { "type":"number" },
                    "input_mw": { "type":"number" }
                },
                "required": ["tx_lat","tx_lon","rx_lat","rx_lon","hops","cloud_tx_pct","cloud_rx_pct","input_mw"],
                "additionalProperties": false }),
        ),
        "plan_constellation" => (
            "SIMULATION: how many orbital mirror relays a great-circle beam path needs at a given relay \
             altitude, plus optical hop count and single-relay ground reach. Geometry only; clearly-labelled simulation.",
            json!({ "type":"object",
                "properties": {
                    "tx_lat": { "type":"number" }, "tx_lon": { "type":"number" },
                    "rx_lat": { "type":"number" }, "rx_lon": { "type":"number" },
                    "relay_alt_km": { "type":"number" }
                },
                "required": ["tx_lat","tx_lon","rx_lat","rx_lon","relay_alt_km"],
                "additionalProperties": false }),
        ),
        "get_receivers" => (
            "ATLAS receiver datacenter fleet (SIMULATION battery state) at real datacenter/Cerebras \
             coordinates: per-site demand (MW), battery capacity (MWh), and current state-of-charge. \
             Battery values are simulation; coordinates are real.",
            json!({ "type":"object", "properties": {}, "additionalProperties": false }),
        ),
        _ => return None,
    };
    Some(json!({
        "type": "function",
        "function": { "name": name, "description": description, "parameters": parameters }
    }))
}

/// Execute a named tool with `args`. Always returns JSON (never errors out).
pub async fn run_tool(state: &SharedState, name: &str, args: Value) -> Value {
    match name {
        "get_recent_quakes" => {
            let min = args
                .get("min_magnitude")
                .and_then(|m| m.as_f64())
                .unwrap_or(0.0);
            get_recent_quakes(state, min).await
        }
        "get_grid_state" => get_grid_state(state).await,
        "get_continental_energy" => get_continental_energy(state).await,
        "get_conjunctions" => {
            let thr = args
                .get("threshold_km")
                .and_then(|t| t.as_f64())
                .unwrap_or(50.0);
            compute_conjunctions(state, thr).await
        }
        "get_orbit_status" => {
            let thr = args
                .get("threshold_km")
                .and_then(|t| t.as_f64())
                .unwrap_or(40.0);
            let conjunctions = compute_conjunctions(state, thr).await;
            let orbital = state.orbital.lock().await;
            build_orbit_status(orbital.stations.len(), orbital.debris.len(), &conjunctions)
        }
        "plan_mirror_relay" => {
            let max = args.get("max_routes").and_then(|v| v.as_u64()).unwrap_or(6) as usize;
            let grid = get_grid_state(state).await;
            let continental = get_continental_energy(state).await;
            build_mirror_relay_plan(&grid, &continental, max)
        }
        "get_energy_market" => {
            let max = args
                .get("max_markets")
                .and_then(|v| v.as_u64())
                .unwrap_or(6) as usize;
            let grid = get_grid_state(state).await;
            let continental = get_continental_energy(state).await;
            build_energy_market_snapshot(&grid, &continental, max)
        }
        "get_energy_hubs" => {
            let max = args.get("max_hubs").and_then(|v| v.as_u64()).unwrap_or(12) as usize;
            let continental = get_continental_energy(state).await;
            build_energy_hub_snapshot(&continental, max)
        }
        "get_neo_today" => get_neo_today(state).await,
        "get_weather_conditions" => {
            // Fixed roster of ATLAS ground laser sites (REAL coordinates).
            let sites: &[(&str, f64, f64)] = &[
                ("Scotland Hub", 56.49, -4.20),
                ("Sahara Source", 23.42, 25.66),
                ("Atacama Source", -23.44, -68.20),
                ("Australia Source", -25.34, 131.04),
                ("NEOM Solar Hub", 28.0, 35.2),
                ("Pilbara Solar Export", -22.5, 118.6),
                ("West Texas Wind Hub", 31.9, -102.0),
                ("Qinghai Plateau Solar Base", 36.3, 98.5),
                ("Ouarzazate Noor CSP", 31.0, -6.9),
            ];
            crate::weather::get_weather_conditions(state, sites).await
        }
        "get_space_weather" => crate::weather::get_space_weather(state).await,
        "compute_link_budget" => {
            let f = |k: &str, d: f64| args.get(k).and_then(|v| v.as_f64()).unwrap_or(d);
            let hops = args.get("hops").and_then(|v| v.as_u64()).unwrap_or(2) as u32;
            crate::beam_physics::compute_link_budget(
                (f("tx_lat", 51.5074), f("tx_lon", -0.1278)),
                (f("rx_lat", 40.7128), f("rx_lon", -74.0060)),
                hops,
                f("cloud_tx_pct", 0.0),
                f("cloud_rx_pct", 0.0),
                f("input_mw", 1000.0),
            )
        }
        "plan_constellation" => {
            let f = |k: &str, d: f64| args.get(k).and_then(|v| v.as_f64()).unwrap_or(d);
            crate::beam_physics::plan_constellation(
                (f("tx_lat", 51.5074), f("tx_lon", -0.1278)),
                (f("rx_lat", 40.7128), f("rx_lon", -74.0060)),
                f("relay_alt_km", 550.0),
            )
        }
        "get_receivers" => {
            let fleet = state.receivers.lock().await;
            crate::receivers::get_receivers(&fleet)
        }
        _ => json!({ "error": "unknown tool" }),
    }
}

/// Recent quakes from the cached USGS features, filtered + top 12 by magnitude.
async fn get_recent_quakes(state: &SharedState, min_magnitude: f64) -> Value {
    let cache = state.quakes_cache.lock().await;
    let Some(snap) = cache.as_ref() else {
        return json!({ "count": 0, "quakes": [] });
    };
    let mut list: Vec<&crate::state::QuakeFeature> = snap
        .features
        .iter()
        .filter(|q| q.mag >= min_magnitude)
        .collect();
    list.sort_by(|a, b| {
        b.mag
            .partial_cmp(&a.mag)
            .unwrap_or(std::cmp::Ordering::Equal)
    });
    let quakes: Vec<Value> = list
        .iter()
        .take(12)
        .map(|q| {
            json!({
                "mag": q.mag, "place": q.place,
                "lat": (q.lat * 100.0).round() / 100.0,
                "lon": (q.lon * 100.0).round() / 100.0,
                "depth_km": q.depth,
            })
        })
        .collect();
    json!({ "count": quakes.len(), "quakes": quakes })
}

/// Live UK grid state — identical data to `/api/grid`.
pub async fn get_grid_state(state: &SharedState) -> Value {
    crate::handlers::grid::compute_or_cached(state).await
}

/// Continental electricity baseline + scenario receiver assets.
pub async fn get_continental_energy(state: &SharedState) -> Value {
    crate::handlers::energy::continental_or_cached(state).await
}

/// NASA NeoWs summary (cached ~1h).
async fn get_neo_today(state: &SharedState) -> Value {
    crate::handlers::neo::summary_or_cached(state).await
}

// ----------------------------------------------------------------------------
// Conjunction screening (SGP4): propagate cached station/debris elements to NOW
// and compute 3D ECI distances. Returns the closest 8 approaches.
// ----------------------------------------------------------------------------

/// Propagate one element set to `now` and return its ECI position [x,y,z] (km).
fn propagate_now(el: &sgp4::Elements, now: &chrono::NaiveDateTime) -> Option<[f64; 3]> {
    let constants = sgp4::Constants::from_elements(el).ok()?;
    let mse = el.datetime_to_minutes_since_epoch(now).ok()?;
    let pred = constants.propagate(mse).ok()?;
    Some(pred.position)
}

/// Compute ISS↔debris conjunctions on the cached TLEs at the current instant.
pub async fn compute_conjunctions(state: &SharedState, threshold_km: f64) -> Value {
    let now = chrono::Utc::now().naive_utc();
    let orb = state.orbital.lock().await;

    // Propagate stations and debris once.
    let stations: Vec<(String, [f64; 3])> = orb
        .stations
        .iter()
        .filter_map(|el| {
            let name = el.object_name.clone().unwrap_or_else(|| "STATION".into());
            propagate_now(el, &now).map(|p| (name, p))
        })
        .collect();
    let debris: Vec<(String, [f64; 3])> = orb
        .debris
        .iter()
        .filter_map(|el| {
            let name = el.object_name.clone().unwrap_or_else(|| "DEBRIS".into());
            propagate_now(el, &now).map(|p| (name, p))
        })
        .collect();

    let mut approaches: Vec<(String, String, f64, bool)> = Vec::new();
    for (sname, sp) in &stations {
        for (dname, dp) in &debris {
            let dx = sp[0] - dp[0];
            let dy = sp[1] - dp[1];
            let dz = sp[2] - dp[2];
            let dist = (dx * dx + dy * dy + dz * dz).sqrt();
            approaches.push((
                sname.clone(),
                dname.clone(),
                (dist * 10.0).round() / 10.0,
                dist < threshold_km,
            ));
        }
    }
    approaches.sort_by(|a, b| a.2.partial_cmp(&b.2).unwrap_or(std::cmp::Ordering::Equal));

    let screened = approaches.len();
    let under = approaches.iter().filter(|a| a.3).count();
    let closest_km = approaches.first().map(|a| a.2);

    let top: Vec<Value> = approaches
        .iter()
        .take(8)
        .map(|(asset, object, dist, under)| {
            json!({
                "asset": asset, "object": object,
                "distance_km": dist, "under_threshold": under,
            })
        })
        .collect();

    json!({
        "threshold_km": threshold_km,
        "screened": screened,
        "under_threshold": under,
        "closest_km": closest_km,
        "approaches": top,
    })
}

fn build_orbit_status(station_count: usize, debris_count: usize, conjunctions: &Value) -> Value {
    let closest_km = conjunctions.get("closest_km").and_then(|v| v.as_f64());
    let under_threshold = conjunctions
        .get("under_threshold")
        .and_then(|v| v.as_u64())
        .unwrap_or(0);
    let first = conjunctions
        .get("approaches")
        .and_then(|v| v.as_array())
        .and_then(|items| items.first());
    let risk_level = match closest_km {
        Some(km) if km <= 10.0 => "critical",
        Some(km) if km <= 40.0 || under_threshold > 0 => "high",
        Some(km) if km <= 100.0 => "moderate",
        _ => "low",
    };
    let status = match risk_level {
        "critical" => "CRITICAL",
        "high" | "moderate" => "ELEVATED",
        _ => "NOMINAL",
    };

    json!({
        "status": status,
        "risk_level": risk_level,
        "station_count": station_count,
        "debris_count": debris_count,
        "screened": conjunctions.get("screened").cloned().unwrap_or(Value::Null),
        "threshold_km": conjunctions.get("threshold_km").cloned().unwrap_or(Value::Null),
        "closest_km": closest_km,
        "closest_asset": first
            .and_then(|item| item.get("asset"))
            .and_then(|v| v.as_str())
            .unwrap_or("none"),
        "closest_object": first
            .and_then(|item| item.get("object"))
            .and_then(|v| v.as_str())
            .unwrap_or("none"),
        "approaches": conjunctions.get("approaches").cloned().unwrap_or_else(|| json!([])),
    })
}

fn build_mirror_relay_plan(grid: &Value, continental: &Value, max_routes: usize) -> Value {
    let scotland_wind = number(grid, "scotland_wind_pct").unwrap_or(0.0);
    let london_intensity = number(grid, "london_intensity").unwrap_or(0.0);
    let excess_mw = number(grid, "excess_estimate_mw").unwrap_or(0.0).max(0.0);
    let beam_active = scotland_wind >= 60.0 && london_intensity >= 140.0 && excess_mw >= 100.0;
    let routes = ranked_continents(continental)
        .into_iter()
        .take(max_routes.max(1))
        .map(|item| {
            let receiver = item.get("receiver").unwrap_or(&Value::Null);
            let consumer_signal = route_consumer_signal(item, receiver);
            let transferable_gw = number(item, "simulation_transferable_gw").unwrap_or(0.0);
            json!({
                "id": text(item, "id"),
                "continent": text(item, "continent"),
                "source_continent": text(item, "continent"),
                "source_name": text(item, "source_name"),
                "producer_signal": text(item, "producer_signal"),
                "destination_continent": text(item, "destination_continent"),
                "receiver_name": text(receiver, "name"),
                "consumer_signal": consumer_signal,
                "year": field(item, "year"),
                "generation_twh": field(item, "generation_twh"),
                "demand_twh": field(item, "demand_twh"),
                "net_generation_balance_twh": field(item, "net_generation_balance_twh"),
                "renewable_share_pct": field(item, "renewable_share_pct"),
                "data_center_share_pct": field(item, "data_center_share_pct"),
                "simulation_transferable_gw": field(item, "simulation_transferable_gw"),
                "transferable_gw": transferable_gw,
                "target_load_mw": field(receiver, "target_load_mw"),
                "battery_gwh": field(receiver, "battery_gwh"),
                "lat": field(item, "lat"),
                "lon": field(item, "lon"),
                "source": { "lat": number(item, "lat"), "lon": number(item, "lon") },
                "receiver": {
                    "name": text(receiver, "name"),
                    "continent": text(receiver, "continent"),
                    "lat": number(receiver, "lat"),
                    "lon": number(receiver, "lon"),
                    "consumer_signal": consumer_signal.clone(),
                    "target_load_mw": field(receiver, "target_load_mw"),
                    "battery_gwh": field(receiver, "battery_gwh"),
                },
                "relay_satellites": 3,
                "beam_geometry": "source -> mirror relay -> mirror relay -> mirror relay -> receiver",
            })
        })
        .collect::<Vec<_>>();

    json!({
        "beam_active": beam_active,
        "uk_relay": {
            "source": "Scotland wind export",
            "receiver": "London demand pocket",
            "scotland_wind_pct": scotland_wind,
            "london_intensity": london_intensity,
            "recommended_transfer_mw": excess_mw.round() as i64,
        },
        "routes": routes,
        "scenario_label": continental.get("scenario_label").cloned().unwrap_or(Value::Null),
    })
}

fn build_energy_market_snapshot(grid: &Value, continental: &Value, max_markets: usize) -> Value {
    let markets = ranked_continents(continental)
        .into_iter()
        .take(max_markets.max(1))
        .map(|item| {
            let receiver = item.get("receiver").unwrap_or(&Value::Null);
            let dc_share = number(item, "data_center_share_pct").unwrap_or(0.0);
            let transfer_gw = number(item, "simulation_transferable_gw").unwrap_or(0.0);
            let market_signal = if dc_share >= 4.0 || transfer_gw >= 100.0 {
                "export_datacenter_growth"
            } else if number(item, "renewable_share_pct").unwrap_or(0.0) >= 35.0 {
                "renewable_export"
            } else {
                "watch"
            };
            json!({
                "id": text(item, "id"),
                "continent": text(item, "continent"),
                "market_signal": market_signal,
                "producer_signal": text(item, "producer_signal"),
                "consumer_signal": route_consumer_signal(item, receiver),
                "transferable_gw": transfer_gw,
                "data_center_share_pct": dc_share,
                "renewable_share_pct": number(item, "renewable_share_pct"),
                "demand_twh": number(item, "demand_twh"),
                "generation_twh": number(item, "generation_twh"),
            })
        })
        .collect::<Vec<_>>();

    json!({
        "markets": markets,
        "uk_grid_context": {
            "scotland_wind_pct": number(grid, "scotland_wind_pct"),
            "london_intensity": number(grid, "london_intensity"),
            "excess_estimate_mw": number(grid, "excess_estimate_mw"),
        }
    })
}

fn build_energy_hub_snapshot(continental: &Value, max_hubs: usize) -> Value {
    let hubs = ranked_continents(continental)
        .into_iter()
        .take(max_hubs.max(1))
        .map(|item| {
            let receiver = item.get("receiver").cloned().unwrap_or_else(|| json!({}));
            json!({
                "id": text(item, "id"),
                "continent": text(item, "continent"),
                "source_name": text(item, "source_name"),
                "producer_signal": text(item, "producer_signal"),
                "source": { "lat": number(item, "lat"), "lon": number(item, "lon") },
                "destination_continent": text(item, "destination_continent"),
                "consumer_signal": route_consumer_signal(item, &receiver),
                "receiver": receiver,
                "transferable_gw": number(item, "simulation_transferable_gw").unwrap_or(0.0),
            })
        })
        .collect::<Vec<_>>();

    json!({
        "scenario_label": continental.get("scenario_label").cloned().unwrap_or(Value::Null),
        "hubs": hubs,
    })
}

fn ranked_continents(continental: &Value) -> Vec<&Value> {
    let mut continents = continental
        .get("continents")
        .and_then(|v| v.as_array())
        .map(|items| items.iter().collect::<Vec<_>>())
        .unwrap_or_default();
    continents.sort_by(|a, b| {
        number(b, "simulation_transferable_gw")
            .unwrap_or(0.0)
            .partial_cmp(&number(a, "simulation_transferable_gw").unwrap_or(0.0))
            .unwrap_or(std::cmp::Ordering::Equal)
    });
    continents
}

fn number(value: &Value, key: &str) -> Option<f64> {
    value.get(key).and_then(|v| v.as_f64())
}

fn text(value: &Value, key: &str) -> String {
    value
        .get(key)
        .and_then(|v| v.as_str())
        .unwrap_or("")
        .to_string()
}

fn field(value: &Value, key: &str) -> Value {
    value.get(key).cloned().unwrap_or(Value::Null)
}

fn route_consumer_signal(item: &Value, receiver: &Value) -> String {
    let direct = text(item, "consumer_signal");
    if direct.is_empty() {
        text(receiver, "consumer_signal")
    } else {
        direct
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn tool_specs_emit_native_function_call_shape() {
        let specs = tool_specs(&[
            "get_recent_quakes",
            "get_grid_state",
            "get_continental_energy",
            "get_conjunctions",
            "get_orbit_status",
            "plan_mirror_relay",
            "get_energy_market",
            "get_energy_hubs",
            "get_neo_today",
            "get_weather_conditions",
            "get_space_weather",
            "compute_link_budget",
            "plan_constellation",
            "get_receivers",
        ]);

        let arr = specs.as_array().expect("tools must be an array");
        assert_eq!(arr.len(), 14);

        let names: Vec<&str> = arr
            .iter()
            .map(|spec| {
                assert_eq!(spec.get("type").and_then(|v| v.as_str()), Some("function"));
                let function = spec.get("function").expect("tool has function block");
                assert!(function
                    .get("description")
                    .and_then(|v| v.as_str())
                    .is_some());
                assert!(function
                    .get("parameters")
                    .and_then(|v| v.as_object())
                    .is_some());
                function
                    .get("name")
                    .and_then(|v| v.as_str())
                    .expect("tool has function name")
            })
            .collect();

        assert_eq!(
            names,
            vec![
                "get_recent_quakes",
                "get_grid_state",
                "get_continental_energy",
                "get_conjunctions",
                "get_orbit_status",
                "plan_mirror_relay",
                "get_energy_market",
                "get_energy_hubs",
                "get_neo_today",
                "get_weather_conditions",
                "get_space_weather",
                "compute_link_budget",
                "plan_constellation",
                "get_receivers"
            ]
        );
    }

    #[test]
    fn tool_specs_omit_unknown_tools() {
        let specs = tool_specs(&["get_grid_state", "not_real"]);

        let arr = specs.as_array().expect("tools must be an array");
        assert_eq!(arr.len(), 1);
        assert_eq!(
            arr[0]
                .get("function")
                .and_then(|f| f.get("name"))
                .and_then(|v| v.as_str()),
            Some("get_grid_state")
        );
    }

    #[test]
    fn tool_specs_expose_atlas_energy_native_schemas() {
        let specs = tool_specs(&[
            "get_orbit_status",
            "plan_mirror_relay",
            "get_energy_market",
            "get_energy_hubs",
            "compute_link_budget",
            "plan_constellation",
        ]);
        let arr = specs.as_array().expect("tools must be an array");

        assert_required_args(arr, "get_orbit_status", &["threshold_km"]);
        assert_required_args(arr, "plan_mirror_relay", &["max_routes"]);
        assert_required_args(arr, "get_energy_market", &["max_markets"]);
        assert_required_args(arr, "get_energy_hubs", &["max_hubs"]);
        assert_required_args(
            arr,
            "compute_link_budget",
            &[
                "tx_lat",
                "tx_lon",
                "rx_lat",
                "rx_lon",
                "hops",
                "cloud_tx_pct",
                "cloud_rx_pct",
                "input_mw",
            ],
        );
        assert_required_args(
            arr,
            "plan_constellation",
            &["tx_lat", "tx_lon", "rx_lat", "rx_lon", "relay_alt_km"],
        );
    }

    #[test]
    fn orbit_status_marks_close_approach_as_critical() {
        let conjunctions = json!({
            "threshold_km": 40.0,
            "screened": 24,
            "under_threshold": 1,
            "closest_km": 8.4,
            "approaches": [{
                "asset": "ISS (ZARYA)",
                "object": "COSMOS 2251 DEB",
                "distance_km": 8.4,
                "under_threshold": true
            }]
        });

        let status = build_orbit_status(2, 12, &conjunctions);

        assert_eq!(status["status"], "CRITICAL");
        assert_eq!(status["risk_level"], "critical");
        assert_eq!(status["closest_asset"], "ISS (ZARYA)");
        assert_eq!(status["closest_object"], "COSMOS 2251 DEB");
    }

    #[test]
    fn mirror_relay_plan_activates_on_windy_scotland_and_high_london_intensity() {
        let grid = sample_grid(72.0, 168.0, 950.0);
        let continental = sample_continental_energy();

        let plan = build_mirror_relay_plan(&grid, &continental, 1);

        assert_eq!(plan["beam_active"], true);
        assert_eq!(plan["uk_relay"]["recommended_transfer_mw"], 950);
        assert_eq!(plan["routes"][0]["id"], "asia");
        assert_eq!(plan["routes"][0]["continent"], "Asia");
        assert_eq!(plan["routes"][0]["lat"], 37.5620);
        assert_eq!(plan["routes"][0]["lon"], 105.0413);
        assert_eq!(
            plan["routes"][0]["receiver_name"],
            "Ashburn/Northern Virginia data center battery receiver"
        );
        assert_eq!(
            plan["routes"][0]["receiver"]["name"],
            "Ashburn/Northern Virginia data center battery receiver"
        );
        assert_eq!(
            plan["routes"][0]["producer_signal"],
            "Gobi desert utility solar export"
        );
        assert_eq!(
            plan["routes"][0]["consumer_signal"],
            "Northern Virginia AI and cloud data-center load"
        );
        assert_eq!(plan["routes"][0]["generation_twh"], 13_500.0);
        assert_eq!(plan["routes"][0]["demand_twh"], 13_400.0);
        assert_eq!(plan["routes"][0]["net_generation_balance_twh"], 100.0);
        assert_eq!(plan["routes"][0]["data_center_share_pct"], 6.4);
        assert_eq!(plan["routes"][0]["simulation_transferable_gw"], 420.0);
        assert_eq!(plan["routes"][0]["target_load_mw"], 1200);
        assert_eq!(plan["routes"][0]["battery_gwh"], 28.0);
    }

    #[test]
    fn energy_market_ranks_transferable_capacity_and_data_center_signal() {
        let grid = sample_grid(40.0, 95.0, 120.0);
        let continental = sample_continental_energy();

        let market = build_energy_market_snapshot(&grid, &continental, 2);

        assert_eq!(market["markets"][0]["id"], "asia");
        assert_eq!(
            market["markets"][0]["market_signal"],
            "export_datacenter_growth"
        );
        assert_eq!(
            market["markets"][0]["producer_signal"],
            "Gobi desert utility solar export"
        );
        assert_eq!(
            market["markets"][0]["consumer_signal"],
            "Northern Virginia AI and cloud data-center load"
        );
        assert_eq!(market["markets"][1]["id"], "north-america");
        assert_eq!(market["uk_grid_context"]["london_intensity"], 95.0);
    }

    #[test]
    fn energy_hub_plan_preserves_named_receiver_assets() {
        let hubs = build_energy_hub_snapshot(&sample_continental_energy(), 1);

        assert_eq!(
            hubs["hubs"][0]["source_name"],
            "Tengger Desert Solar Park export node"
        );
        assert_eq!(
            hubs["hubs"][0]["receiver"]["name"],
            "Ashburn/Northern Virginia data center battery receiver"
        );
        assert_eq!(
            hubs["hubs"][0]["producer_signal"],
            "Gobi desert utility solar export"
        );
        assert_eq!(
            hubs["hubs"][0]["consumer_signal"],
            "Northern Virginia AI and cloud data-center load"
        );
        assert_eq!(hubs["hubs"][0]["receiver"]["target_load_mw"], 1200);
    }

    fn assert_required_args(specs: &[Value], name: &str, expected: &[&str]) {
        let spec = specs
            .iter()
            .find(|spec| {
                spec.get("function")
                    .and_then(|f| f.get("name"))
                    .and_then(|v| v.as_str())
                    == Some(name)
            })
            .expect("tool spec exists");
        let params = &spec["function"]["parameters"];
        assert_eq!(params["additionalProperties"], false);
        let required: Vec<&str> = params["required"]
            .as_array()
            .expect("required args array")
            .iter()
            .map(|value| value.as_str().expect("required arg is string"))
            .collect();
        assert_eq!(required, expected);
    }

    fn sample_grid(
        scotland_wind_pct: f64,
        london_intensity: f64,
        excess_estimate_mw: f64,
    ) -> Value {
        json!({
            "ts": "2026-06-29T12:00:00Z",
            "scotland_wind_pct": scotland_wind_pct,
            "london_intensity": london_intensity,
            "gb_wind_mw": 8_400.0,
            "gb_demand_mw": 30_500.0,
            "excess_estimate_mw": excess_estimate_mw
        })
    }

    fn sample_continental_energy() -> Value {
        json!({
            "scenario_label": "fictional_atlas_intercontinental_exchange",
            "total_simulation_transferable_gw": 650.0,
            "continents": [
                {
                    "id": "north-america",
                    "continent": "North America",
                    "source_name": "Copper Mountain Solar Nevada Mojave export node",
                    "producer_signal": "US Southwest desert solar export",
                    "lat": 35.7900,
                    "lon": -114.9800,
                    "destination_continent": "Asia",
                    "consumer_signal": "Japan semiconductor, robotics, and urban data-center load",
                    "generation_twh": 6_200.0,
                    "demand_twh": 6_100.0,
                    "net_generation_balance_twh": 100.0,
                    "renewable_share_pct": 31.0,
                    "fossil_share_pct": 58.0,
                    "data_center_share_pct": 4.2,
                    "simulation_transferable_gw": 180.0,
                    "receiver": {
                        "name": "Tokyo Bay semiconductor/manufacturing battery receiver",
                        "continent": "Asia",
                        "consumer_signal": "Japan semiconductor, robotics, and urban data-center load",
                        "lat": 35.6762,
                        "lon": 139.6503,
                        "target_load_mw": 1400,
                        "battery_gwh": 32.0
                    }
                },
                {
                    "id": "asia",
                    "continent": "Asia",
                    "source_name": "Tengger Desert Solar Park export node",
                    "producer_signal": "Gobi desert utility solar export",
                    "lat": 37.5620,
                    "lon": 105.0413,
                    "destination_continent": "North America",
                    "consumer_signal": "Northern Virginia AI and cloud data-center load",
                    "generation_twh": 13_500.0,
                    "demand_twh": 13_400.0,
                    "net_generation_balance_twh": 100.0,
                    "renewable_share_pct": 35.0,
                    "fossil_share_pct": 55.0,
                    "data_center_share_pct": 6.4,
                    "simulation_transferable_gw": 420.0,
                    "receiver": {
                        "name": "Ashburn/Northern Virginia data center battery receiver",
                        "continent": "North America",
                        "consumer_signal": "Northern Virginia AI and cloud data-center load",
                        "lat": 39.0438,
                        "lon": -77.4874,
                        "target_load_mw": 1200,
                        "battery_gwh": 28.0
                    }
                },
                {
                    "id": "europe",
                    "continent": "Europe",
                    "source_name": "Dogger Bank Teesside grid landing export node",
                    "producer_signal": "North Sea offshore wind export",
                    "lat": 54.5820,
                    "lon": -1.2350,
                    "destination_continent": "North America",
                    "consumer_signal": "Quebec data-center and electrified manufacturing load",
                    "generation_twh": 3_900.0,
                    "demand_twh": 3_940.0,
                    "net_generation_balance_twh": -40.0,
                    "renewable_share_pct": 42.0,
                    "fossil_share_pct": 34.0,
                    "data_center_share_pct": 2.1,
                    "simulation_transferable_gw": 50.0,
                    "receiver": {
                        "name": "Montreal Hydro-Quebec data center battery receiver",
                        "continent": "North America",
                        "consumer_signal": "Quebec data-center and electrified manufacturing load",
                        "lat": 45.5017,
                        "lon": -73.5673,
                        "target_load_mw": 850,
                        "battery_gwh": 24.0
                    }
                }
            ]
        })
    }
}
