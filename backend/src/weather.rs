//! Live weather + space-weather data for the ATLAS swarm.
//!
//! Two REAL-data async helpers, both safe to expose as agent tools:
//!  - [`get_weather_conditions`] — Open-Meteo (keyless) multi-site cloud cover,
//!    which gates whether a ground laser has a clear column to beam through.
//!  - [`get_space_weather`] — NASA DONKI geomagnetic storms (uses the
//!    server-side `nasa_key`), summarising recent Kp activity.
//!
//! HOUSE RULES: every upstream here is REAL (Open-Meteo + NASA DONKI). These
//! are DATA, not mocks. On any upstream/parse failure we return a JSON object
//! carrying an `"error"` field — we never panic and never fabricate values.
//! Mirrors the reqwest + serde_json + chrono style used in `data.rs`.

use serde_json::{json, Value};

use crate::state::SharedState;

// ============================================================================
// WEATHER CONDITIONS (Open-Meteo — keyless, multi-site current cloud cover)
// ============================================================================

/// Cloud cover (%) below this is treated as a "clear" beam column.
pub const CLEAR_CLOUD_THRESHOLD: f64 = 30.0;
/// Cloud cover (%) at/above this is treated as blocking beam operations.
pub const BLOCKING_CLOUD_THRESHOLD: f64 = 80.0;

/// Fetch live current cloud cover for one or more ground sites from Open-Meteo.
///
/// `sites` is a slice of `(name, lat, lon)`. Latitudes/longitudes are sent as
/// comma-separated lists; Open-Meteo returns a JSON **array** when multiple
/// coordinates are requested and a single **object** for exactly one. Both
/// shapes are normalised here.
///
/// Returns:
/// ```jsonc
/// { "sites": [ { "name", "lat", "lon", "cloud_cover_pct": <num|null>,
///                "clear": <bool> } ], "source": "open-meteo" }
/// ```
/// `clear` is `cloud_cover_pct < 30`. On any upstream/parse error returns
/// `{ "error": "...", "source": "open-meteo" }`.
pub async fn get_weather_conditions(state: &SharedState, sites: &[(&str, f64, f64)]) -> Value {
    if sites.is_empty() {
        return json!({ "sites": [], "source": "open-meteo" });
    }

    let lats = sites
        .iter()
        .map(|(_, lat, _)| lat.to_string())
        .collect::<Vec<_>>()
        .join(",");
    let lons = sites
        .iter()
        .map(|(_, _, lon)| lon.to_string())
        .collect::<Vec<_>>()
        .join(",");
    let url = format!(
        "https://api.open-meteo.com/v1/forecast?latitude={lats}&longitude={lons}&current=cloud_cover"
    );

    let body: Value = match state.http.get(&url).send().await {
        Ok(r) if r.status().is_success() => match r.json::<Value>().await {
            Ok(v) => v,
            Err(e) => {
                return json!({
                    "error": format!("open-meteo decode failed: {e}"),
                    "source": "open-meteo"
                });
            }
        },
        Ok(r) => {
            return json!({
                "error": format!("open-meteo HTTP {}", r.status().as_u16()),
                "source": "open-meteo"
            });
        }
        Err(e) => {
            return json!({
                "error": format!("open-meteo request failed: {e}"),
                "source": "open-meteo"
            });
        }
    };

    // Multi-coord → JSON array; single-coord → JSON object. Normalise to a slice.
    let owned;
    let entries: &[Value] = if let Some(arr) = body.as_array() {
        arr
    } else {
        owned = vec![body];
        &owned
    };

    // Pull cloud cover from the matching entry by index; tolerate length drift.
    let out: Vec<Value> = sites
        .iter()
        .enumerate()
        .map(|(i, (name, lat, lon))| {
            let cloud = entries.get(i).and_then(|e| {
                e.get("current")
                    .and_then(|c| c.get("cloud_cover"))
                    .and_then(|v| v.as_f64())
            });
            json!({
                "name": name,
                "lat": lat,
                "lon": lon,
                "cloud_cover_pct": cloud,
                "clear": cloud.map(|c| c < CLEAR_CLOUD_THRESHOLD).unwrap_or(false),
            })
        })
        .collect();

    json!({ "sites": out, "source": "open-meteo" })
}

// ============================================================================
// SPACE WEATHER (NASA DONKI geomagnetic storms — last 7 days)
// ============================================================================

/// Kp threshold at/above which we classify activity as a geomagnetic "storm".
const STORM_KP: f64 = 5.0;
/// Kp threshold at/above which we classify activity as "active".
const ACTIVE_KP: f64 = 4.0;

/// Fetch the last 7 days of geomagnetic storms from NASA DONKI (GST).
///
/// Uses the server-side `state.config.nasa_key`. Summarises every `allKpIndex`
/// entry across the returned storms into:
/// ```jsonc
/// { "recent_storms": <int>, "max_kp": <f64|null>,
///   "level": "quiet" | "active" | "storm" }
/// ```
/// `level` is derived from `max_kp`: `>= 5` storm, `>= 4` active, else quiet.
/// On any upstream/parse error returns `{ "error": "..." }`.
pub async fn get_space_weather(state: &SharedState) -> Value {
    let end = chrono::Utc::now();
    let start = end - chrono::Duration::days(7);
    let start_date = start.format("%Y-%m-%d").to_string();
    let end_date = end.format("%Y-%m-%d").to_string();
    let key = &state.config.nasa_key;
    let url = format!(
        "https://api.nasa.gov/DONKI/GST?startDate={start_date}&endDate={end_date}&api_key={key}"
    );

    let body: Value = match state.http.get(&url).send().await {
        Ok(r) if r.status().is_success() => match r.json::<Value>().await {
            Ok(v) => v,
            Err(e) => return json!({ "error": format!("DONKI GST decode failed: {e}") }),
        },
        Ok(r) => return json!({ "error": format!("DONKI GST HTTP {}", r.status().as_u16()) }),
        Err(e) => return json!({ "error": format!("DONKI GST request failed: {e}") }),
    };

    let storms = match body.as_array() {
        Some(a) => a,
        // DONKI returns `[]` when quiet; a non-array means an unexpected payload.
        None => return json!({ "error": "DONKI GST returned a non-array payload" }),
    };

    // Highest Kp across every `kpIndex` entry of every storm in the window.
    let max_kp = storms
        .iter()
        .filter_map(|s| s.get("allKpIndex").and_then(|k| k.as_array()))
        .flatten()
        .filter_map(|e| e.get("kpIndex").and_then(|v| v.as_f64()))
        .fold(None::<f64>, |acc, v| Some(acc.map_or(v, |a| a.max(v))));

    let level = match max_kp {
        Some(kp) if kp >= STORM_KP => "storm",
        Some(kp) if kp >= ACTIVE_KP => "active",
        _ => "quiet",
    };

    json!({
        "recent_storms": storms.len(),
        "max_kp": max_kp,
        "level": level,
    })
}
