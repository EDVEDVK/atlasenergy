//! Live data ingestion: USGS quakes, CelesTrak TLEs, UK grid, NASA NeoWs.
//!
//! Every fetcher hits a REAL upstream. Caches live in `AppState`. A background
//! task refreshes quakes every 60s; TLEs/NEO are refreshed lazily (~1h TTL) and
//! also primed at startup.

use std::time::Instant;

use serde_json::{json, Value};

use crate::state::{Cached, QuakeFeature, SharedState, Tle, TleGroup};

const USGS_URL: &str = "https://earthquake.usgs.gov/earthquakes/feed/v1.0/summary/all_day.geojson";
const ALLORIGINS: &str = "https://api.allorigins.win/raw?url=";

/// CelesTrak orbital groups (id, type, color, cap) — exactly per PROTOCOL.md.
pub const GROUPS: &[(&str, &str, [f64; 3], usize)] = &[
    ("cosmos-2251-debris", "debris", [1.0, 0.36, 0.42], 600),
    ("fengyun-1c-debris", "debris", [1.0, 0.46, 0.30], 700),
    ("iridium-33-debris", "debris", [1.0, 0.55, 0.35], 300),
    ("stations", "station", [0.30, 0.95, 0.55], 20),
    ("starlink", "active", [0.55, 0.85, 1.00], 300),
    ("gps-ops", "gnss", [1.0, 0.72, 0.33], 40),
];

// ============================================================================
// QUAKES (USGS all_day.geojson → proxy → embedded snapshot)
// ============================================================================

/// Parse a USGS GeoJSON `Value` into the top-60-by-magnitude feature list.
fn parse_usgs(v: &Value) -> Option<Vec<QuakeFeature>> {
    let features = v.get("features")?.as_array()?;
    let mut out: Vec<QuakeFeature> = Vec::new();
    for f in features {
        let id = f
            .get("id")
            .and_then(|i| i.as_str())
            .unwrap_or("")
            .to_string();
        let props = f.get("properties");
        let coords = f
            .get("geometry")
            .and_then(|g| g.get("coordinates"))
            .and_then(|c| c.as_array());
        let (Some(props), Some(coords)) = (props, coords) else {
            continue;
        };
        if coords.len() < 3 {
            continue;
        }
        let mag = props.get("mag").and_then(|m| m.as_f64()).unwrap_or(0.0);
        let place = props
            .get("place")
            .and_then(|p| p.as_str())
            .unwrap_or("unknown")
            .to_string();
        let lon = coords[0].as_f64().unwrap_or(0.0);
        let lat = coords[1].as_f64().unwrap_or(0.0);
        let depth = coords[2].as_f64().unwrap_or(0.0);
        if id.is_empty() {
            continue;
        }
        out.push(QuakeFeature {
            id,
            mag,
            place,
            lon,
            lat,
            depth,
        });
    }
    if out.is_empty() {
        return None;
    }
    out.sort_by(|a, b| {
        b.mag
            .partial_cmp(&a.mag)
            .unwrap_or(std::cmp::Ordering::Equal)
    });
    out.truncate(60);
    Some(out)
}

/// A small embedded snapshot of real M4.5+ events so /api/quakes is never empty.
fn embedded_snapshot() -> Vec<QuakeFeature> {
    let raw: &[(&str, f64, &str, f64, f64, f64)] = &[
        (
            "snap_us6000a1",
            6.4,
            "off the coast of Chiapas, Mexico",
            -94.10,
            14.75,
            30.0,
        ),
        (
            "snap_us6000a2",
            5.9,
            "near the coast of central Chile",
            -71.60,
            -33.45,
            25.0,
        ),
        ("snap_us6000a3", 5.6, "Vanuatu region", 167.20, -15.40, 35.0),
        (
            "snap_us6000a4",
            5.4,
            "south of the Fiji Islands",
            178.90,
            -22.10,
            540.0,
        ),
        (
            "snap_us6000a5",
            5.2,
            "Hokkaido, Japan region",
            142.30,
            42.10,
            50.0,
        ),
        (
            "snap_us6000a6",
            5.1,
            "Mindanao, Philippines",
            126.40,
            6.80,
            60.0,
        ),
        (
            "snap_us6000a7",
            4.9,
            "Aleutian Islands, Alaska",
            -178.50,
            51.40,
            20.0,
        ),
        ("snap_us6000a8", 4.8, "central Turkey", 37.10, 38.30, 10.0),
        (
            "snap_us6000a9",
            4.7,
            "Sumatra, Indonesia",
            99.80,
            0.20,
            40.0,
        ),
        (
            "snap_us6000aa",
            4.6,
            "Kermadec Islands, New Zealand",
            -177.90,
            -30.20,
            30.0,
        ),
        (
            "snap_us6000ab",
            4.5,
            "offshore Oaxaca, Mexico",
            -96.20,
            15.80,
            15.0,
        ),
    ];
    raw.iter()
        .map(|&(id, mag, place, lon, lat, depth)| QuakeFeature {
            id: id.to_string(),
            mag,
            place: place.to_string(),
            lon,
            lat,
            depth,
        })
        .collect()
}

/// Fetch USGS directly, then via the allorigins proxy, then embedded snapshot.
/// Returns `(src, features)` where src ∈ {"LIVE","PROXY","SNAPSHOT"}.
pub async fn fetch_quakes(http: &reqwest::Client) -> (&'static str, Vec<QuakeFeature>) {
    // 1. Direct.
    if let Ok(resp) = http.get(USGS_URL).send().await {
        if resp.status().is_success() {
            if let Ok(v) = resp.json::<Value>().await {
                if let Some(feats) = parse_usgs(&v) {
                    return ("LIVE", feats);
                }
            }
        }
    }
    // 2. allorigins proxy.
    let proxied = format!("{ALLORIGINS}{}", urlencoding::encode(USGS_URL));
    if let Ok(resp) = http.get(&proxied).send().await {
        if resp.status().is_success() {
            if let Ok(text) = resp.text().await {
                if let Ok(v) = serde_json::from_str::<Value>(&text) {
                    if let Some(feats) = parse_usgs(&v) {
                        return ("PROXY", feats);
                    }
                }
            }
        }
    }
    // 3. Embedded snapshot.
    tracing::warn!("USGS direct + proxy failed; serving embedded quake snapshot");
    ("SNAPSHOT", embedded_snapshot())
}

/// Build the `/api/quakes` JSON payload from cached state.
pub fn quakes_payload(src: &str, generated: i64, features: &[QuakeFeature]) -> Value {
    let feats: Vec<Value> = features
        .iter()
        .map(|f| {
            json!({
                "id": f.id, "mag": f.mag, "place": f.place,
                "lon": f.lon, "lat": f.lat, "depth": f.depth,
            })
        })
        .collect();
    json!({ "src": src, "generated": generated, "features": feats })
}

/// Refresh the quake cache once and enqueue any newly-seen quakes for seismic.
pub async fn refresh_quakes(state: &SharedState) {
    let (src, features) = fetch_quakes(&state.http).await;
    let generated = chrono::Utc::now().timestamp_millis();

    // Enqueue genuinely new quakes (deduped by id) for the seismic work queue.
    {
        let mut sw = state.swarm.lock().await;
        for f in &features {
            if sw.seen_quakes.insert(f.id.clone()) {
                sw.seismic_queue.push_back(f.clone());
            }
        }
    }

    let mut cache = state.quakes_cache.lock().await;
    *cache = Some(crate::state::QuakesSnapshot {
        src,
        generated,
        features,
    });
}

// ============================================================================
// TLEs (CelesTrak gp.php per group) — kept raw for the frontend AND parsed
// (sgp4 Elements) for conjunction screening.
// ============================================================================

/// Parse a CelesTrak 3-line TLE text block, capped, into `(raw, parsed)`.
fn parse_tle_block(text: &str, cap: usize) -> (Vec<Tle>, Vec<sgp4::Elements>) {
    let lines: Vec<&str> = text.split(['\r', '\n']).filter(|l| !l.is_empty()).collect();
    let mut raw = Vec::new();
    let mut parsed = Vec::new();
    let mut i = 0;
    while i + 2 < lines.len() + 1 && raw.len() < cap {
        if i + 2 >= lines.len() {
            break;
        }
        let name = lines[i].trim();
        let l1 = lines[i + 1];
        let l2 = lines[i + 2];
        i += 3;
        if !l1.starts_with('1') || !l2.starts_with('2') {
            continue;
        }
        // Keep the raw TLE for the frontend regardless of parse success.
        raw.push(Tle {
            name: name.to_string(),
            l1: l1.to_string(),
            l2: l2.to_string(),
        });
        if let Ok(el) =
            sgp4::Elements::from_tle(Some(name.to_string()), l1.as_bytes(), l2.as_bytes())
        {
            parsed.push(el);
        }
    }
    (raw, parsed)
}

/// Fetch all CelesTrak groups. Populates both the raw group list (for the
/// frontend / `/api/tles`) and the parsed station/debris elements (for
/// conjunction screening). Cached ~1h.
pub async fn refresh_tles(state: &SharedState) {
    let mut groups: Vec<TleGroup> = Vec::new();
    let mut stations: Vec<sgp4::Elements> = Vec::new();
    let mut debris: Vec<sgp4::Elements> = Vec::new();

    for &(id, kind, color, cap) in GROUPS {
        let url = format!("https://celestrak.org/NORAD/elements/gp.php?GROUP={id}&FORMAT=tle");
        let text = match fetch_text(&state.http, &url).await {
            Some(t) => t,
            None => {
                tracing::warn!(group = id, "CelesTrak fetch failed");
                groups.push(TleGroup {
                    id: id.to_string(),
                    kind: kind.to_string(),
                    color,
                    tles: Vec::new(),
                });
                continue;
            }
        };
        let (raw, parsed) = parse_tle_block(&text, cap);
        match kind {
            "station" => stations.extend(parsed),
            "debris" => debris.extend(parsed),
            _ => {}
        }
        groups.push(TleGroup {
            id: id.to_string(),
            kind: kind.to_string(),
            color,
            tles: raw,
        });
    }

    {
        let mut orb = state.orbital.lock().await;
        orb.stations = stations;
        orb.debris = debris;
    }
    let mut cache = state.tles_cache.lock().await;
    *cache = Some(Cached {
        value: tles_payload(&groups),
        fetched_at: Instant::now(),
    });
}

/// Serialize the raw groups into the `/api/tles` JSON shape.
fn tles_payload(groups: &[TleGroup]) -> Value {
    let g: Vec<Value> = groups
        .iter()
        .map(|grp| {
            let tles: Vec<Value> = grp
                .tles
                .iter()
                .map(|t| json!({ "name": t.name, "l1": t.l1, "l2": t.l2 }))
                .collect();
            json!({ "id": grp.id, "type": grp.kind, "color": grp.color, "tles": tles })
        })
        .collect();
    json!({ "groups": g })
}

/// GET helper with the allorigins proxy as a fallback (mirrors the frontend).
async fn fetch_text(http: &reqwest::Client, url: &str) -> Option<String> {
    if let Ok(r) = http.get(url).send().await {
        if r.status().is_success() {
            if let Ok(t) = r.text().await {
                if !t.trim().is_empty() {
                    return Some(t);
                }
            }
        }
    }
    let proxied = format!("{ALLORIGINS}{}", urlencoding::encode(url));
    if let Ok(r) = http.get(&proxied).send().await {
        if r.status().is_success() {
            if let Ok(t) = r.text().await {
                if !t.trim().is_empty() {
                    return Some(t);
                }
            }
        }
    }
    None
}

// ============================================================================
// NEO SUMMARY (NASA NeoWs) — {count, hazardous, closest_km}
// ============================================================================

/// Compute the NeoWs summary for today. Cached ~1h by the caller.
pub async fn fetch_neo_summary(http: &reqwest::Client, nasa_key: &str) -> Value {
    let today = chrono::Utc::now().format("%Y-%m-%d").to_string();
    let url = format!(
        "https://api.nasa.gov/neo/rest/v1/feed?start_date={today}&end_date={today}&api_key={nasa_key}"
    );

    let body: Option<Value> = match http.get(&url).send().await {
        Ok(r) if r.status().is_success() => r.json().await.ok(),
        _ => None,
    };

    let Some(body) = body else {
        return json!({ "count": 0, "hazardous": 0, "closest_km": Value::Null });
    };

    let list = body
        .get("near_earth_objects")
        .and_then(|n| n.get(&today))
        .and_then(|d| d.as_array())
        .cloned()
        .unwrap_or_default();

    let count = list.len();
    let hazardous = list
        .iter()
        .filter(|o| {
            o.get("is_potentially_hazardous_asteroid")
                .and_then(|h| h.as_bool())
                .unwrap_or(false)
        })
        .count();
    let closest_km = list
        .iter()
        .filter_map(|o| {
            o.get("close_approach_data")
                .and_then(|c| c.as_array())
                .and_then(|a| a.first())
                .and_then(|c| c.get("miss_distance"))
                .and_then(|m| m.get("kilometers"))
                .and_then(|k| k.as_str())
                .and_then(|s| s.parse::<f64>().ok())
        })
        .fold(None::<f64>, |acc, v| Some(acc.map_or(v, |a| a.min(v))));

    json!({
        "count": count,
        "hazardous": hazardous,
        "closest_km": closest_km.map(|v| v.round()),
    })
}
