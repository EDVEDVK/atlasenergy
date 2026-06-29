//! NASA GIBS satellite imagery — one regional tile per epicentre, base64-encoded
//! into a `data:image/jpeg;base64,...` URI for the multimodal Perceiver agent.
//!
//! Real upstream only: GIBS WMS GetMap (MODIS Terra true-colour). We try the
//! last few even days back (cloud/availability), skipping tiny (<1500 byte)
//! responses, exactly like the verified frontend `fetchTile`.

use base64::Engine;

const LAYER: &str = "MODIS_Terra_CorrectedReflectance_TrueColor";
const HALF_DEG: f64 = 3.0;
const TILE_PX: u32 = 384;

fn clamp(v: f64, lo: f64, hi: f64) -> f64 {
    v.max(lo).min(hi)
}

/// Build a GIBS WMS GetMap URL for a region centred on (lat, lon) at `date`.
fn gibs_url(lat: f64, lon: f64, date: &str) -> String {
    let min_lat = clamp(lat - HALF_DEG, -90.0, 90.0);
    let max_lat = clamp(lat + HALF_DEG, -90.0, 90.0);
    let min_lon = lon - HALF_DEG;
    let max_lon = lon + HALF_DEG;
    format!(
        "https://gibs.earthdata.nasa.gov/wms/epsg4326/best/wms.cgi?SERVICE=WMS&REQUEST=GetMap\
         &VERSION=1.3.0&LAYERS={LAYER}&CRS=EPSG:4326\
         &BBOX={min_lat},{min_lon},{max_lat},{max_lon}&WIDTH={TILE_PX}&HEIGHT={TILE_PX}\
         &FORMAT=image/jpeg&TIME={date}"
    )
}

/// The last `n` even days back from today (step back 2 days each).
fn recent_dates(n: i64) -> Vec<String> {
    let now = chrono::Utc::now();
    (1..=n)
        .map(|i| {
            (now - chrono::Duration::days(i * 2))
                .format("%Y-%m-%d")
                .to_string()
        })
        .collect()
}

/// Fetch a real satellite tile for (lat, lon). Returns `(data_uri, date)`.
/// `None` if every candidate date returned nothing usable.
pub async fn fetch_tile(http: &reqwest::Client, lat: f64, lon: f64) -> Option<(String, String)> {
    for date in recent_dates(4) {
        let url = gibs_url(lat, lon, &date);
        let resp = match http.get(&url).send().await {
            Ok(r) if r.status().is_success() => r,
            _ => continue,
        };
        let bytes = match resp.bytes().await {
            Ok(b) => b,
            Err(_) => continue,
        };
        if bytes.len() < 1500 {
            continue; // skip empty/black tiles
        }
        let b64 = base64::engine::general_purpose::STANDARD.encode(&bytes);
        let data_uri = format!("data:image/jpeg;base64,{b64}");
        return Some((data_uri, date));
    }
    None
}
