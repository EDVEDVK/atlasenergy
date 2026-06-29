//! `GET /api/grid` — REAL UK grid data, fetched server-side, cached ~30s.
//!
//! Data sources (REAL upstream APIs only — no synthetic/mock values):
//!   a. Carbon Intensity (regional):  https://api.carbonintensity.org.uk/regional
//!      -> per-region carbon intensity forecast + wind% of generation mix.
//!   b. Elexon BMRS FUELINST:         https://data.elexon.co.uk/bmrs/api/v1/datasets/FUELINST
//!      -> instantaneous generation by fuel type (MW) for the latest settlement
//!         period -> GB wind MW and total generation (demand proxy).
//!
//! If Elexon fails, the MW fields are returned as null and the carbon-intensity
//! derived fields are still served. We never fabricate numbers.

use std::time::{Duration, Instant};

use axum::{extract::State, http::StatusCode, response::IntoResponse, Json};
use serde_json::{json, Value};

use crate::state::{Cached, SharedState};

/// Cache TTL for the computed grid snapshot.
const TTL: Duration = Duration::from_secs(30);

const CARBON_URL: &str = "https://api.carbonintensity.org.uk/regional";
const ELEXON_URL: &str = "https://data.elexon.co.uk/bmrs/api/v1/datasets/FUELINST?format=json";

/// Handle `GET /api/grid`.
pub async fn grid(State(state): State<SharedState>) -> impl IntoResponse {
    let value = compute_or_cached(&state).await;
    (StatusCode::OK, Json(value)).into_response()
}

/// Return the cached grid snapshot if fresh, else recompute, cache, and return.
/// Shared by the `/api/grid` endpoint and the `get_grid_state` agent tool.
pub async fn compute_or_cached(state: &SharedState) -> Value {
    {
        let cache = state.grid_cache.lock().await;
        if let Some(c) = cache.as_ref() {
            if c.fetched_at.elapsed() < TTL {
                tracing::debug!("/api/grid served from cache");
                return c.value.clone();
            }
        }
    }

    let computed = compute_grid(&state.http).await;

    {
        let mut cache = state.grid_cache.lock().await;
        *cache = Some(Cached {
            value: computed.clone(),
            fetched_at: Instant::now(),
        });
    }

    computed
}

/// Wind percentage + carbon intensity for a single named region.
#[derive(Default, Clone, Copy)]
struct RegionStat {
    wind_pct: Option<f64>,
    intensity: Option<f64>,
}

/// Pull a region's `intensity.forecast` and wind% out of the Carbon Intensity
/// `data[0].regions` array, matched by `shortname`.
fn region_stat(regions: &[Value], shortname: &str) -> RegionStat {
    let Some(region) = regions
        .iter()
        .find(|r| r.get("shortname").and_then(|s| s.as_str()) == Some(shortname))
    else {
        return RegionStat::default();
    };

    let intensity = region
        .get("intensity")
        .and_then(|i| i.get("forecast"))
        .and_then(|f| f.as_f64());

    let wind_pct = region
        .get("generationmix")
        .and_then(|g| g.as_array())
        .and_then(|mix| {
            mix.iter()
                .find(|e| e.get("fuel").and_then(|f| f.as_str()) == Some("wind"))
                .and_then(|e| e.get("perc"))
                .and_then(|p| p.as_f64())
        });

    RegionStat {
        wind_pct,
        intensity,
    }
}

/// Fetch both upstreams and compute the grid snapshot. Carbon Intensity is the
/// primary source; Elexon is best-effort.
async fn compute_grid(http: &reqwest::Client) -> Value {
    let ts = chrono::Utc::now().to_rfc3339();

    // --- a. Carbon Intensity (regional) ---
    let (north, south, scotland_region, london) = match fetch_carbon(http).await {
        Some(regions) => {
            let north = region_stat(&regions, "North Scotland");
            let south = region_stat(&regions, "South Scotland");
            // "Scotland" region may or may not be present depending on API version.
            let scotland = regions
                .iter()
                .any(|r| r.get("shortname").and_then(|s| s.as_str()) == Some("Scotland"))
                .then(|| region_stat(&regions, "Scotland"));
            let london = region_stat(&regions, "London");
            (north, south, scotland, london)
        }
        None => {
            tracing::warn!("carbon intensity fetch failed");
            (
                RegionStat::default(),
                RegionStat::default(),
                None,
                RegionStat::default(),
            )
        }
    };

    // Scotland wind%: prefer an explicit "Scotland" region, else average N+S.
    let scotland_wind_pct = match scotland_region.and_then(|s| s.wind_pct) {
        Some(v) => Some(v),
        None => match (north.wind_pct, south.wind_pct) {
            (Some(n), Some(s)) => Some((n + s) / 2.0),
            (Some(n), None) => Some(n),
            (None, Some(s)) => Some(s),
            (None, None) => None,
        },
    };

    // --- b. Elexon FUELINST (best-effort) ---
    let (gb_wind_mw, gb_demand_mw) = match fetch_elexon(http).await {
        Some((wind, demand)) => (Some(wind), Some(demand)),
        None => {
            tracing::warn!("elexon FUELINST fetch failed; MW fields will be null");
            (None, None)
        }
    };

    // --- excess estimate (ILLUSTRATIVE) ---
    // This is NOT a metered curtailment figure. It is an illustrative heuristic:
    // when Scottish wind share is high, a fraction of GB wind output is treated
    // as a notional "curtailable Scottish surplus". Honest label, not a meter.
    let excess_estimate_mw = match (gb_wind_mw, scotland_wind_pct) {
        (Some(wind), Some(scot_pct)) => Some((wind * (scot_pct / 100.0) * 0.15).round()),
        _ => None,
    };

    json!({
        "ts": ts,
        "north_scotland_wind_pct": north.wind_pct,
        "south_scotland_wind_pct": south.wind_pct,
        "scotland_wind_pct": scotland_wind_pct,
        "london_wind_pct": london.wind_pct,
        "london_intensity": london.intensity,
        "gb_demand_mw": gb_demand_mw,
        "gb_wind_mw": gb_wind_mw,
        "excess_estimate_mw": excess_estimate_mw,
    })
}

/// Fetch and return the `data[0].regions` array from Carbon Intensity.
async fn fetch_carbon(http: &reqwest::Client) -> Option<Vec<Value>> {
    let resp = http.get(CARBON_URL).send().await.ok()?;
    if !resp.status().is_success() {
        return None;
    }
    let body: Value = resp.json().await.ok()?;
    body.get("data")?
        .as_array()?
        .first()?
        .get("regions")?
        .as_array()
        .cloned()
}

/// Fetch Elexon FUELINST, find the latest settlement period, and return
/// `(gb_wind_mw, gb_demand_mw)` where demand is total generation (a proxy).
async fn fetch_elexon(http: &reqwest::Client) -> Option<(f64, f64)> {
    let resp = http.get(ELEXON_URL).send().await.ok()?;
    if !resp.status().is_success() {
        return None;
    }
    let body: Value = resp.json().await.ok()?;
    let data = body.get("data")?.as_array()?;
    if data.is_empty() {
        return None;
    }

    // Find the most recent settlement period by max startTime (ISO-8601 strings
    // sort lexicographically in chronological order).
    let latest_start = data
        .iter()
        .filter_map(|e| e.get("startTime").and_then(|s| s.as_str()))
        .max()?
        .to_string();

    let mut gb_wind_mw = 0.0_f64;
    let mut gb_demand_mw = 0.0_f64;

    for entry in data {
        let Some(start) = entry.get("startTime").and_then(|s| s.as_str()) else {
            continue;
        };
        if start != latest_start {
            continue;
        }
        let gen = entry
            .get("generation")
            .and_then(|g| g.as_f64())
            .unwrap_or(0.0);
        gb_demand_mw += gen;

        let fuel = entry.get("fuelType").and_then(|f| f.as_str()).unwrap_or("");
        if fuel.to_uppercase().contains("WIND") {
            gb_wind_mw += gen;
        }
    }

    Some((gb_wind_mw, gb_demand_mw))
}
