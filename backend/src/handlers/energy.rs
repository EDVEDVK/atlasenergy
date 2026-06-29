//! `GET /api/energy/continents` — continental/regional electricity baseline plus
//! explicitly fictional named exchange sites for the ATLAS energy scenario.
//!
//! Real upstream data:
//!   * OWID/Ember annual electricity demand and generation by continent/region.
//!   * OWID/Ember annual generation by source for renewable-share estimates.
//!   * OWID/IEA data-center share of electricity demand by broad region.
//!
//! The orbital laser/mirror transfer fields and exchange assets are simulation
//! fields, not real metered surplus or infrastructure. They are derived from
//! real annual baselines and named that way so the UI and agents do not
//! overclaim.

use std::collections::HashMap;
use std::time::{Duration, Instant};

use axum::{Json, extract::State, http::StatusCode, response::IntoResponse};
use serde_json::{Value, json};

use crate::state::{Cached, SharedState};

const TTL: Duration = Duration::from_secs(6 * 60 * 60);

const DEMAND_URL: &str = "https://ourworldindata.org/grapher/electricity-demand.csv";
const GENERATION_URL: &str = "https://ourworldindata.org/grapher/electricity-generation.csv";
const MIX_URL: &str = "https://ourworldindata.org/grapher/electricity-prod-source-stacked.csv";
const DATA_CENTER_SHARE_URL: &str =
    "https://ourworldindata.org/grapher/data-centers-share-electricity-demand.csv";
const SCENARIO_LABEL: &str = "fictional_atlas_intercontinental_exchange";

#[derive(Clone, Copy)]
struct ContinentConfig {
    id: &'static str,
    name: &'static str,
    entity: &'static str,
    data_center_entity: &'static str,
    source_name: &'static str,
    producer_signal: &'static str,
    lat: f64,
    lon: f64,
    destination_continent: &'static str,
    receiver_name: &'static str,
    consumer_signal: &'static str,
    receiver_lat: f64,
    receiver_lon: f64,
    target_load_mw: u64,
    battery_gwh: f64,
}

#[derive(Clone, Copy, Default)]
struct AnnualValue {
    year: i32,
    value: f64,
}

#[derive(Clone, Copy, Default)]
struct GenerationMix {
    year: i32,
    renewable_twh: f64,
    nuclear_twh: f64,
    fossil_twh: f64,
}

const CONTINENTS: &[ContinentConfig] = &[
    ContinentConfig {
        id: "africa",
        name: "Africa",
        entity: "Africa",
        data_center_entity: "Africa (IEA)",
        source_name: "Noor Ouarzazate III Sahara/North Africa solar source hub",
        producer_signal: "Sahara solar thermal and PV export",
        lat: 31.0623,
        lon: -6.8704,
        destination_continent: "Europe",
        receiver_name: "Frankfurt Rhine-Main data center receiver market",
        consumer_signal: "Rhine-Main data centers and German manufacturing load",
        receiver_lat: 50.1109,
        receiver_lon: 8.6821,
        target_load_mw: 320,
        battery_gwh: 8.0,
    },
    ContinentConfig {
        id: "asia",
        name: "Asia",
        entity: "Asia",
        data_center_entity: "Asia Pacific (IEA)",
        source_name: "Tengger/Gobi Desert Asia solar source hub",
        producer_signal: "Gobi desert utility solar export",
        lat: 37.5620,
        lon: 105.0413,
        destination_continent: "North America",
        receiver_name: "Ashburn/Northern Virginia data center receiver market",
        consumer_signal: "Northern Virginia AI and cloud data-center load",
        receiver_lat: 39.0438,
        receiver_lon: -77.4874,
        target_load_mw: 1_200,
        battery_gwh: 28.0,
    },
    ContinentConfig {
        id: "middle-east",
        name: "Middle East",
        entity: "Middle East (Ember)",
        data_center_entity: "Middle East (IEA)",
        source_name: "Al Dhafra Abu Dhabi Gulf solar source hub",
        producer_signal: "Gulf desert solar export",
        lat: 24.1329472,
        lon: 54.5519417,
        destination_continent: "Europe",
        receiver_name: "Rotterdam Maasvlakte port and industrial receiver market",
        consumer_signal: "Rotterdam port, Dutch grid, and EU industrial electrification",
        receiver_lat: 51.955384,
        receiver_lon: 4.017122,
        target_load_mw: 700,
        battery_gwh: 18.0,
    },
    ContinentConfig {
        id: "europe",
        name: "Europe",
        entity: "Europe",
        data_center_entity: "Europe (IEA)",
        source_name: "Dogger Bank North Sea offshore wind source hub",
        producer_signal: "North Sea offshore wind export",
        lat: 54.5820,
        lon: -1.2350,
        destination_continent: "North America",
        receiver_name: "Montreal Hydro-Quebec data center receiver market",
        consumer_signal: "Quebec data-center and electrified manufacturing load",
        receiver_lat: 45.5017,
        receiver_lon: -73.5673,
        target_load_mw: 850,
        battery_gwh: 24.0,
    },
    ContinentConfig {
        id: "north-america",
        name: "North America",
        entity: "North America",
        data_center_entity: "North America (IEA)",
        source_name: "Copper Mountain US Southwest desert solar source hub",
        producer_signal: "US Southwest desert solar export",
        lat: 35.7900,
        lon: -114.9800,
        destination_continent: "Asia",
        receiver_name: "Tokyo Bay semiconductor and data center receiver market",
        consumer_signal: "Japan semiconductor, robotics, and urban data-center load",
        receiver_lat: 35.6762,
        receiver_lon: 139.6503,
        target_load_mw: 1_800,
        battery_gwh: 36.0,
    },
    ContinentConfig {
        id: "south-america",
        name: "South America",
        entity: "South America",
        data_center_entity: "Central and South America (IEA)",
        source_name: "Cerro Dominador Atacama solar source hub",
        producer_signal: "Atacama desert solar thermal export",
        lat: -22.77191,
        lon: -69.47994,
        destination_continent: "North America",
        receiver_name: "Dallas/Texas AI data center receiver market",
        consumer_signal: "Texas AI data centers, fabs, and industrial load",
        receiver_lat: 32.7767,
        receiver_lon: -96.7970,
        target_load_mw: 450,
        battery_gwh: 12.0,
    },
    ContinentConfig {
        id: "oceania",
        name: "Oceania",
        entity: "Oceania",
        data_center_entity: "Asia Pacific (IEA)",
        source_name: "Chichester Hub Pilbara Australian desert solar source hub",
        producer_signal: "Pilbara desert solar and mining microgrid export",
        lat: -22.4192,
        lon: 119.7469,
        destination_continent: "Asia",
        receiver_name: "Singapore cloud and data center receiver market",
        consumer_signal: "Singapore cloud, port, and advanced manufacturing load",
        receiver_lat: 1.3521,
        receiver_lon: 103.8198,
        target_load_mw: 360,
        battery_gwh: 9.0,
    },
];

/// Handle `GET /api/energy/continents`.
pub async fn continental_energy(State(state): State<SharedState>) -> impl IntoResponse {
    let value = continental_or_cached(&state).await;
    (StatusCode::OK, Json(value)).into_response()
}

/// Return the cached continental snapshot if fresh, else recompute it.
pub async fn continental_or_cached(state: &SharedState) -> Value {
    {
        let cache = state.continental_energy_cache.lock().await;
        if let Some(c) = cache.as_ref() {
            if c.fetched_at.elapsed() < TTL {
                tracing::debug!("/api/energy/continents served from cache");
                return c.value.clone();
            }
        }
    }

    let computed = compute_continental_energy(&state.http).await;

    {
        let mut cache = state.continental_energy_cache.lock().await;
        *cache = Some(Cached {
            value: computed.clone(),
            fetched_at: Instant::now(),
        });
    }

    computed
}

async fn compute_continental_energy(http: &reqwest::Client) -> Value {
    let demand = fetch_single_series(http, DEMAND_URL)
        .await
        .unwrap_or_default();
    let generation = fetch_single_series(http, GENERATION_URL)
        .await
        .unwrap_or_default();
    let mix = fetch_mix_series(http).await.unwrap_or_default();
    let data_center_share = fetch_single_series(http, DATA_CENTER_SHARE_URL)
        .await
        .unwrap_or_default();

    let continents = build_continent_payload(&demand, &generation, &mix, &data_center_share);
    let total_transferable_gw = continents
        .iter()
        .filter_map(|c| c.get("simulation_transferable_gw").and_then(|v| v.as_f64()))
        .sum::<f64>();

    json!({
        "ts": chrono::Utc::now().to_rfc3339(),
        "source": {
            "electricity": "OWID/Ember annual electricity demand, generation, and source mix",
            "data_centers": "OWID/IEA data-center share of electricity demand",
            "urls": [DEMAND_URL, GENERATION_URL, MIX_URL, DATA_CENTER_SHARE_URL],
        },
        "scenario_label": SCENARIO_LABEL,
        "method": "Real annual continent/region data; simulation_transferable_gw = max(net_generation_balance_twh, 0) + 1.5% of renewable_generation_twh, converted from TWh/year to average GW. Export nodes, receivers, transfer links, target loads, and batteries are fictional ATLAS scenario assets.",
        "total_simulation_transferable_gw": round2(total_transferable_gw),
        "continents": continents,
    })
}

fn build_continent_payload(
    demand: &HashMap<String, AnnualValue>,
    generation: &HashMap<String, AnnualValue>,
    mix: &HashMap<String, GenerationMix>,
    data_center_share: &HashMap<String, AnnualValue>,
) -> Vec<Value> {
    CONTINENTS
        .iter()
        .map(|cfg| {
            let demand_v = demand.get(cfg.entity).copied();
            let generation_v = generation.get(cfg.entity).copied();
            let mix_v = mix.get(cfg.entity).copied();
            let dc_share = data_center_share
                .get(cfg.data_center_entity)
                .copied()
                .or_else(|| data_center_share.get("World").copied());

            let demand_twh = demand_v.map(|v| v.value);
            let generation_twh = generation_v.map(|v| v.value);
            let net_balance_twh = match (generation_twh, demand_twh) {
                (Some(g), Some(d)) => Some(g - d),
                _ => None,
            };
            let renewable_twh = mix_v.map(|m| m.renewable_twh);
            let renewable_share_pct = match (renewable_twh, generation_twh) {
                (Some(r), Some(g)) if g > 0.0 => Some((r / g) * 100.0),
                _ => None,
            };
            let fossil_share_pct = match (mix_v, generation_twh) {
                (Some(m), Some(g)) if g > 0.0 => Some((m.fossil_twh / g) * 100.0),
                _ => None,
            };
            let simulation_transferable_twh =
                estimate_transferable_twh(net_balance_twh, renewable_twh);
            let simulation_transferable_gw = simulation_transferable_twh.map(|twh| twh / 8.76);
            let year = [
                demand_v.map(|v| v.year),
                generation_v.map(|v| v.year),
                mix_v.map(|v| v.year),
            ]
            .into_iter()
            .flatten()
            .min();

            json!({
                "id": cfg.id,
                "continent": cfg.name,
                "scenario_label": SCENARIO_LABEL,
                "source_name": cfg.source_name,
                "producer_signal": cfg.producer_signal,
                "lat": cfg.lat,
                "lon": cfg.lon,
                "destination_continent": cfg.destination_continent,
                "consumer_signal": cfg.consumer_signal,
                "year": year,
                "generation_twh": generation_twh.map(round2),
                "demand_twh": demand_twh.map(round2),
                "net_generation_balance_twh": net_balance_twh.map(round2),
                "renewable_generation_twh": renewable_twh.map(round2),
                "renewable_share_pct": renewable_share_pct.map(round1),
                "fossil_share_pct": fossil_share_pct.map(round1),
                "nuclear_twh": mix_v.map(|m| round2(m.nuclear_twh)),
                "data_center_share_pct": dc_share.map(|v| round2(v.value)),
                "data_center_share_year": dc_share.map(|v| v.year),
                "simulation_transferable_twh": simulation_transferable_twh.map(round2),
                "simulation_transferable_gw": simulation_transferable_gw.map(round2),
                "receiver": {
                    "name": cfg.receiver_name,
                    "scenario_label": SCENARIO_LABEL,
                    "continent": cfg.destination_continent,
                    "consumer_signal": cfg.consumer_signal,
                    "lat": cfg.receiver_lat,
                    "lon": cfg.receiver_lon,
                    "target_load_mw": cfg.target_load_mw,
                    "battery_gwh": cfg.battery_gwh,
                },
            })
        })
        .collect()
}

fn estimate_transferable_twh(
    net_balance_twh: Option<f64>,
    renewable_twh: Option<f64>,
) -> Option<f64> {
    let balance = net_balance_twh?;
    let renewable = renewable_twh?;
    Some((balance.max(0.0) + renewable * 0.015).max(0.0))
}

async fn fetch_single_series(
    http: &reqwest::Client,
    url: &str,
) -> Option<HashMap<String, AnnualValue>> {
    let text = http.get(url).send().await.ok()?.text().await.ok()?;
    parse_single_series(&text)
}

fn parse_single_series(text: &str) -> Option<HashMap<String, AnnualValue>> {
    let mut reader = csv::Reader::from_reader(text.as_bytes());
    let mut out: HashMap<String, AnnualValue> = HashMap::new();
    for row in reader.records().flatten() {
        let entity = row.get(0)?.to_string();
        let year = row.get(2)?.parse::<i32>().ok()?;
        let value = row.get(3)?.parse::<f64>().ok()?;
        update_latest(&mut out, entity, AnnualValue { year, value });
    }
    Some(out)
}

async fn fetch_mix_series(http: &reqwest::Client) -> Option<HashMap<String, GenerationMix>> {
    let text = http.get(MIX_URL).send().await.ok()?.text().await.ok()?;
    parse_mix_series(&text)
}

fn parse_mix_series(text: &str) -> Option<HashMap<String, GenerationMix>> {
    let mut reader = csv::Reader::from_reader(text.as_bytes());
    let headers = reader.headers().ok()?.clone();
    let idx = |name: &str| headers.iter().position(|h| h == name);
    let other_idx = idx("Other renewables")?;
    let bio_idx = idx("Bioenergy")?;
    let solar_idx = idx("Solar")?;
    let wind_idx = idx("Wind")?;
    let hydro_idx = idx("Hydropower")?;
    let nuclear_idx = idx("Nuclear")?;
    let oil_idx = idx("Oil")?;
    let gas_idx = idx("Gas")?;
    let coal_idx = idx("Coal")?;

    let mut out: HashMap<String, GenerationMix> = HashMap::new();
    for row in reader.records().flatten() {
        let entity = row.get(0)?.to_string();
        let year = row.get(2)?.parse::<i32>().ok()?;
        let renewable_twh = parse_cell(&row, other_idx)
            + parse_cell(&row, bio_idx)
            + parse_cell(&row, solar_idx)
            + parse_cell(&row, wind_idx)
            + parse_cell(&row, hydro_idx);
        let fossil_twh =
            parse_cell(&row, oil_idx) + parse_cell(&row, gas_idx) + parse_cell(&row, coal_idx);
        let nuclear_twh = parse_cell(&row, nuclear_idx);
        update_latest_mix(
            &mut out,
            entity,
            GenerationMix {
                year,
                renewable_twh,
                nuclear_twh,
                fossil_twh,
            },
        );
    }
    Some(out)
}

fn parse_cell(row: &csv::StringRecord, idx: usize) -> f64 {
    row.get(idx)
        .and_then(|v| v.parse::<f64>().ok())
        .unwrap_or(0.0)
}

fn update_latest(map: &mut HashMap<String, AnnualValue>, key: String, value: AnnualValue) {
    if map
        .get(&key)
        .map(|existing| value.year > existing.year)
        .unwrap_or(true)
    {
        map.insert(key, value);
    }
}

fn update_latest_mix(map: &mut HashMap<String, GenerationMix>, key: String, value: GenerationMix) {
    if map
        .get(&key)
        .map(|existing| value.year > existing.year)
        .unwrap_or(true)
    {
        map.insert(key, value);
    }
}

fn round1(value: f64) -> f64 {
    (value * 10.0).round() / 10.0
}

fn round2(value: f64) -> f64 {
    (value * 100.0).round() / 100.0
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_latest_single_series_value() {
        let data = "Entity,Code,Year,Electricity demand\nEurope,OWID_EUR,2023,10\nEurope,OWID_EUR,2024,12\n";
        let parsed = parse_single_series(data).expect("valid csv");
        let europe = parsed.get("Europe").expect("Europe row");

        assert_eq!(europe.year, 2024);
        assert_eq!(europe.value, 12.0);
    }

    #[test]
    fn transferable_estimate_uses_positive_balance_and_renewables() {
        let estimate = estimate_transferable_twh(Some(-5.0), Some(100.0));

        assert_eq!(estimate, Some(1.5));
    }

    #[test]
    fn scenario_routes_use_intercontinental_named_point_assets() {
        let expected = [
            (
                "africa",
                "Noor Ouarzazate III Sahara/North Africa solar source hub",
                31.0623,
                -6.8704,
                "Europe",
                "Frankfurt Rhine-Main data center receiver market",
                50.1109,
                8.6821,
            ),
            (
                "asia",
                "Tengger/Gobi Desert Asia solar source hub",
                37.5620,
                105.0413,
                "North America",
                "Ashburn/Northern Virginia data center receiver market",
                39.0438,
                -77.4874,
            ),
            (
                "europe",
                "Dogger Bank North Sea offshore wind source hub",
                54.5820,
                -1.2350,
                "North America",
                "Montreal Hydro-Quebec data center receiver market",
                45.5017,
                -73.5673,
            ),
            (
                "north-america",
                "Copper Mountain US Southwest desert solar source hub",
                35.7900,
                -114.9800,
                "Asia",
                "Tokyo Bay semiconductor and data center receiver market",
                35.6762,
                139.6503,
            ),
            (
                "south-america",
                "Cerro Dominador Atacama solar source hub",
                -22.77191,
                -69.47994,
                "North America",
                "Dallas/Texas AI data center receiver market",
                32.7767,
                -96.7970,
            ),
            (
                "oceania",
                "Chichester Hub Pilbara Australian desert solar source hub",
                -22.4192,
                119.7469,
                "Asia",
                "Singapore cloud and data center receiver market",
                1.3521,
                103.8198,
            ),
            (
                "middle-east",
                "Al Dhafra Abu Dhabi Gulf solar source hub",
                24.1329472,
                54.5519417,
                "Europe",
                "Rotterdam Maasvlakte port and industrial receiver market",
                51.955384,
                4.017122,
            ),
        ];

        for (
            id,
            source_name,
            lat,
            lon,
            destination_continent,
            receiver_name,
            receiver_lat,
            receiver_lon,
        ) in expected
        {
            let cfg = CONTINENTS
                .iter()
                .find(|cfg| cfg.id == id)
                .expect("scenario config");

            assert_eq!(cfg.source_name, source_name);
            assert_close(cfg.lat, lat);
            assert_close(cfg.lon, lon);
            assert_eq!(cfg.destination_continent, destination_continent);
            assert_ne!(cfg.name, cfg.destination_continent);
            assert_eq!(cfg.receiver_name, receiver_name);
            assert_close(cfg.receiver_lat, receiver_lat);
            assert_close(cfg.receiver_lon, receiver_lon);
        }
    }

    #[test]
    fn scenario_does_not_route_european_wind_exports_to_africa() {
        let europe = CONTINENTS
            .iter()
            .find(|cfg| cfg.id == "europe")
            .expect("Europe scenario route");

        assert_ne!(europe.destination_continent, "Africa");
        assert!(!europe.receiver_name.contains(concat!("Johannes", "burg")));
    }

    #[test]
    fn scenario_routes_include_desert_solar_producers_and_market_consumers() {
        let routes = CONTINENTS
            .iter()
            .map(|cfg| {
                (
                    cfg.id,
                    cfg.source_name,
                    cfg.producer_signal,
                    cfg.consumer_signal,
                )
            })
            .collect::<Vec<_>>();

        assert!(routes.iter().any(|(id, source, producer, consumer)| {
            *id == "africa"
                && source.contains("Noor")
                && producer.contains("Sahara")
                && consumer.contains("manufacturing")
        }));
        assert!(routes.iter().any(|(id, source, producer, consumer)| {
            *id == "middle-east"
                && source.contains("Al Dhafra")
                && producer.contains("Gulf desert solar")
                && consumer.contains("industrial")
        }));
        assert!(routes.iter().any(|(id, source, producer, consumer)| {
            *id == "north-america"
                && source.contains("Copper Mountain")
                && producer.contains("US Southwest desert solar")
                && consumer.contains("semiconductor")
        }));
        assert!(routes.iter().any(|(id, source, producer, consumer)| {
            *id == "oceania"
                && source.contains("Pilbara")
                && producer.contains("Pilbara desert solar")
                && consumer.contains("advanced manufacturing")
        }));
        assert!(routes.iter().any(|(id, source, producer, consumer)| {
            *id == "asia"
                && source.contains("Tengger")
                && producer.contains("Gobi")
                && consumer.contains("Northern Virginia")
        }));
        assert!(routes.iter().any(|(id, source, producer, consumer)| {
            *id == "south-america"
                && source.contains("Atacama")
                && producer.contains("Atacama")
                && consumer.contains("Texas")
        }));
        assert!(routes.iter().any(|(id, source, producer, consumer)| {
            *id == "europe"
                && source.contains("Dogger Bank")
                && producer.contains("North Sea")
                && consumer.contains("Quebec")
        }));
    }

    #[test]
    fn scenario_route_names_identify_source_hubs_and_receiver_markets() {
        for cfg in CONTINENTS {
            assert!(
                cfg.source_name.contains("source hub"),
                "{} source name should identify a source hub: {}",
                cfg.id,
                cfg.source_name
            );
            assert!(
                cfg.receiver_name.contains("receiver market")
                    || cfg.receiver_name.contains("data center"),
                "{} receiver name should identify a receiver market or data center: {}",
                cfg.id,
                cfg.receiver_name
            );
        }
    }

    #[test]
    fn middle_east_payload_uses_ember_iea_baselines_and_fictional_assets() {
        let mut demand = HashMap::new();
        demand.insert(
            "Middle East (Ember)".to_string(),
            AnnualValue {
                year: 2025,
                value: 1_581.74,
            },
        );
        let mut generation = HashMap::new();
        generation.insert(
            "Middle East (Ember)".to_string(),
            AnnualValue {
                year: 2025,
                value: 1_581.74,
            },
        );
        let mut mix = HashMap::new();
        mix.insert(
            "Middle East (Ember)".to_string(),
            GenerationMix {
                year: 2025,
                renewable_twh: 80.28,
                nuclear_twh: 47.98,
                fossil_twh: 1_453.48,
            },
        );
        let mut data_center_share = HashMap::new();
        data_center_share.insert(
            "Middle East (IEA)".to_string(),
            AnnualValue {
                year: 2025,
                value: 0.28470466,
            },
        );

        let payload = build_continent_payload(&demand, &generation, &mix, &data_center_share);
        let middle_east = payload
            .iter()
            .find(|continent| continent["id"] == "middle-east")
            .expect("Middle East route");

        assert_eq!(middle_east["continent"], "Middle East");
        assert_eq!(
            middle_east["scenario_label"],
            "fictional_atlas_intercontinental_exchange"
        );
        assert_eq!(
            middle_east["source_name"],
            "Al Dhafra Abu Dhabi Gulf solar source hub"
        );
        assert_eq!(middle_east["producer_signal"], "Gulf desert solar export");
        assert_eq!(middle_east["destination_continent"], "Europe");
        assert_eq!(
            middle_east["consumer_signal"],
            "Rotterdam port, Dutch grid, and EU industrial electrification"
        );
        assert_eq!(middle_east["receiver"]["continent"], "Europe");
        assert_eq!(
            middle_east["receiver"]["consumer_signal"],
            "Rotterdam port, Dutch grid, and EU industrial electrification"
        );
        assert_eq!(
            middle_east["receiver"]["scenario_label"],
            "fictional_atlas_intercontinental_exchange"
        );
        assert_eq!(middle_east["year"], 2025);
        assert_eq!(middle_east["generation_twh"], 1_581.74);
        assert_eq!(middle_east["demand_twh"], 1_581.74);
        assert_eq!(middle_east["renewable_generation_twh"], 80.28);
        assert_eq!(middle_east["data_center_share_pct"], 0.28);
        assert_eq!(middle_east["data_center_share_year"], 2025);
    }

    #[test]
    fn continent_payload_labels_exchange_links_as_fictional_scenario() {
        let payload = build_continent_payload(
            &HashMap::new(),
            &HashMap::new(),
            &HashMap::new(),
            &HashMap::new(),
        );
        let africa = payload
            .iter()
            .find(|continent| continent["id"] == "africa")
            .expect("Africa route");

        assert_eq!(
            africa["scenario_label"],
            "fictional_atlas_intercontinental_exchange"
        );
        assert_eq!(
            africa["receiver"]["scenario_label"],
            "fictional_atlas_intercontinental_exchange"
        );
    }

    fn assert_close(actual: f64, expected: f64) {
        assert!(
            (actual - expected).abs() < 0.000_01,
            "{actual} should be close to {expected}"
        );
    }
}
