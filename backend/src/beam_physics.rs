//! ATLAS beam physics — **SIMULATION ONLY** (clearly-labelled per house rules).
//!
//! This module contains *no* network access and *no* live data. Every value it
//! produces is a deterministic, closed-form physics estimate for the **fictional**
//! ATLAS orbital-mirror power-relay scenario: ground lasers beam surplus power UP,
//! an orbital MIRROR CONSTELLATION relays it across the globe, and it comes DOWN
//! into receiver datacenters. None of this is real metered power — it is a
//! transparent toy model used to drive the visualization and agent reasoning.
//!
//! All outputs here are SIMULATION. Real continental energy and real UK grid
//! state come from other modules (`handlers::energy`, `handlers::grid`); this
//! file only models the *beam link budget* and *constellation geometry*.
//!
//! Two public entry points:
//!   * [`compute_link_budget`] — end-to-end optical link budget for one beam path.
//!   * [`plan_constellation`]   — how many relay mirrors a great-circle path needs.

use serde_json::{json, Value};

/// Mean Earth radius (km). Used for great-circle distance and line-of-sight arcs.
const EARTH_RADIUS_KM: f64 = 6371.0;

/// Great-circle distance in km between two `(lat, lon)` points (degrees) via the
/// haversine formula. **SIMULATION input geometry** (the points themselves come
/// from scenario hub coordinates, not from a live tracker).
fn haversine_km(a: (f64, f64), b: (f64, f64)) -> f64 {
    let (lat1, lon1) = (a.0.to_radians(), a.1.to_radians());
    let (lat2, lon2) = (b.0.to_radians(), b.1.to_radians());
    let dlat = lat2 - lat1;
    let dlon = lon2 - lon1;
    let h = (dlat / 2.0).sin().powi(2)
        + lat1.cos() * lat2.cos() * (dlon / 2.0).sin().powi(2);
    2.0 * EARTH_RADIUS_KM * h.sqrt().clamp(0.0, 1.0).asin()
}

/// Atmospheric transmittance for a single vertical pass through the column.
///
/// **SIMULATION.** Clear-air baseline 0.85, degraded by cloud cover. Cloud is a
/// percentage in `[0, 100]`; the `1.5` exponent makes thick cloud bite harder
/// than a naive linear term. Clamped to `[0, 1]`.
fn pass_transmittance(cloud_pct: f64) -> f64 {
    let cloud = cloud_pct.clamp(0.0, 100.0);
    (0.85 * (1.0 - cloud / 100.0).powf(1.5)).clamp(0.0, 1.0)
}

/// Compute the full **SIMULATION** optical link budget for one beam path.
///
/// The chain of multiplicative loss factors:
///   1. **Atmospheric transmittance** — two passes: UP through the cloud column
///      over `tx`, then DOWN through the column over `rx`.
///   2. **Mirror transmittance** — each relay mirror reflects at 0.97, applied
///      `hops` times (`0.97^hops`).
///   3. **Divergence / free-space factor** — beam spreads with distance; modelled
///      as `clamp(1 - distance_km/120000, 0.4, 0.95)`.
///   4. **PV conversion efficiency** — 0.45 at the receiver photovoltaics.
///
/// `delivered_fraction` is the product of all four; `delivered_mw` scales the
/// `input_mw` ground-laser power by that fraction. `feasible` is a coarse flag:
/// the link delivers more than 5% of the input.
///
/// **PV semantics:** `delivered_mw` is the ELECTRICAL power delivered into the
/// receiver battery — i.e. AFTER the ~0.45 photovoltaic conversion at the
/// receiver. It is the physically usable energy the battery stores, not the
/// optical beam power.
///
/// Every field in the returned JSON is SIMULATION.
pub fn compute_link_budget(
    tx: (f64, f64),
    rx: (f64, f64),
    hops: u32,
    cloud_tx_pct: f64,
    cloud_rx_pct: f64,
    input_mw: f64,
) -> Value {
    let distance_km = haversine_km(tx, rx);

    // (1) Two atmospheric passes: up at the transmitter, down at the receiver.
    let atm_up = pass_transmittance(cloud_tx_pct);
    let atm_down = pass_transmittance(cloud_rx_pct);
    let atmospheric_transmittance = atm_up * atm_down;

    // (2) Mirror reflectivity compounded over every hop.
    let mirror_transmittance = 0.97_f64.powi(hops as i32);

    // (3) Beam-divergence / free-space spreading as a function of distance.
    let divergence_factor = (1.0 - distance_km / 120_000.0).clamp(0.4, 0.95);

    // (4) Receiver photovoltaic conversion efficiency.
    let conversion_efficiency = 0.45_f64;

    let delivered_fraction = atmospheric_transmittance
        * mirror_transmittance
        * divergence_factor
        * conversion_efficiency;

    let delivered_mw = input_mw * delivered_fraction;
    let loss_pct = (1.0 - delivered_fraction) * 100.0;

    json!({
        "distance_km": distance_km,
        "atmospheric_transmittance": atmospheric_transmittance,
        "mirror_transmittance": mirror_transmittance,
        "divergence_factor": divergence_factor,
        "conversion_efficiency": conversion_efficiency,
        "delivered_fraction": delivered_fraction,
        "delivered_mw": delivered_mw,
        "loss_pct": loss_pct,
        "feasible": delivered_fraction > 0.05,
    })
}

/// Plan the **SIMULATION** mirror constellation for a great-circle beam path.
///
/// A single relay at altitude `h` can see a ground arc bounded by the tangent
/// line-of-sight to the horizon on each side:
///
/// ```text
/// single_relay_reach_km ≈ 2 * R * acos( R / (R + h) )     // R = 6371 km
/// ```
///
/// `relays_needed = max(1, ceil(distance_km / single_relay_reach_km))`, and the
/// number of optical `hops` is `relays_needed + 1` (one UP leg from the ground
/// transmitter, the inter-relay legs, and one DOWN leg to the receiver).
///
/// Every field in the returned JSON is SIMULATION geometry.
pub fn plan_constellation(tx: (f64, f64), rx: (f64, f64), relay_alt_km: f64) -> Value {
    let distance_km = haversine_km(tx, rx);

    // Tangent line-of-sight half-arc, doubled for both sides of the relay.
    let alt = relay_alt_km.max(0.0);
    let ratio = (EARTH_RADIUS_KM / (EARTH_RADIUS_KM + alt)).clamp(-1.0, 1.0);
    let single_relay_reach_km = 2.0 * EARTH_RADIUS_KM * ratio.acos();

    let relays_needed = if single_relay_reach_km <= 0.0 {
        1
    } else {
        (distance_km / single_relay_reach_km).ceil().max(1.0) as u32
    };
    let hops = relays_needed + 1;

    let note = format!(
        "SIMULATION: {} relay mirror(s) at {:.0} km altitude bridge a {:.0} km great-circle path \
         (each relay reaches ~{:.0} km of ground arc); {} optical hops including up and down legs.",
        relays_needed, alt, distance_km, single_relay_reach_km, hops
    );

    json!({
        "distance_km": distance_km,
        "relay_altitude_km": alt,
        "single_relay_reach_km": single_relay_reach_km,
        "relays_needed": relays_needed,
        "hops": hops,
        "note": note,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    // Reference scenario coordinates (lat, lon).
    const LONDON: (f64, f64) = (51.5074, -0.1278);
    const NEW_YORK: (f64, f64) = (40.7128, -74.0060);
    const PARIS: (f64, f64) = (48.8566, 2.3522);

    #[test]
    fn haversine_london_new_york_is_about_5570_km() {
        let d = haversine_km(LONDON, NEW_YORK);
        // Real great-circle LHR↔JFK ≈ 5570 km.
        assert!((d - 5570.0).abs() < 60.0, "distance was {d}");
    }

    #[test]
    fn haversine_same_point_is_zero() {
        assert!(haversine_km(LONDON, LONDON) < 1e-6);
    }

    #[test]
    fn pass_transmittance_clear_sky_is_baseline() {
        assert!((pass_transmittance(0.0) - 0.85).abs() < 1e-9);
    }

    #[test]
    fn pass_transmittance_full_cloud_is_zero() {
        assert!(pass_transmittance(100.0).abs() < 1e-9);
    }

    #[test]
    fn link_budget_clear_sky_is_feasible_and_lossy() {
        let v = compute_link_budget(LONDON, NEW_YORK, 2, 0.0, 0.0, 1000.0);
        let frac = v["delivered_fraction"].as_f64().unwrap();
        // Even on a clear day the PV + divergence + mirrors lose most of it,
        // but it should still clear the 5% feasibility bar.
        assert!(frac > 0.05, "fraction {frac} should be feasible");
        assert!(frac < 0.45, "fraction {frac} cannot exceed PV ceiling");
        assert_eq!(v["feasible"].as_bool().unwrap(), true);

        let delivered = v["delivered_mw"].as_f64().unwrap();
        assert!((delivered - 1000.0 * frac).abs() < 1e-6);

        let loss = v["loss_pct"].as_f64().unwrap();
        assert!((loss - (1.0 - frac) * 100.0).abs() < 1e-6);
    }

    #[test]
    fn link_budget_heavy_cloud_kills_the_link() {
        let v = compute_link_budget(LONDON, NEW_YORK, 4, 95.0, 95.0, 1000.0);
        assert_eq!(v["feasible"].as_bool().unwrap(), false);
        assert!(v["delivered_fraction"].as_f64().unwrap() < 0.05);
    }

    #[test]
    fn more_hops_means_more_mirror_loss() {
        let few = compute_link_budget(LONDON, NEW_YORK, 1, 0.0, 0.0, 1000.0);
        let many = compute_link_budget(LONDON, NEW_YORK, 8, 0.0, 0.0, 1000.0);
        assert!(
            many["mirror_transmittance"].as_f64().unwrap()
                < few["mirror_transmittance"].as_f64().unwrap()
        );
    }

    #[test]
    fn constellation_london_new_york_needs_more_than_one_relay() {
        // LEO-ish relay altitude; the transatlantic arc exceeds one relay's reach.
        let v = plan_constellation(LONDON, NEW_YORK, 550.0);
        let relays = v["relays_needed"].as_u64().unwrap();
        assert!(relays > 1, "expected >1 relay, got {relays}");
        assert_eq!(v["hops"].as_u64().unwrap(), relays + 1);
    }

    #[test]
    fn constellation_short_hop_needs_one_relay() {
        // London↔Paris (~340 km) fits comfortably under one relay's ground arc.
        let v = plan_constellation(LONDON, PARIS, 550.0);
        assert_eq!(v["relays_needed"].as_u64().unwrap(), 1);
        assert_eq!(v["hops"].as_u64().unwrap(), 2);
    }

    #[test]
    fn higher_altitude_reaches_further() {
        let low = plan_constellation(LONDON, NEW_YORK, 400.0);
        let high = plan_constellation(LONDON, NEW_YORK, 2000.0);
        assert!(
            high["single_relay_reach_km"].as_f64().unwrap()
                > low["single_relay_reach_km"].as_f64().unwrap()
        );
    }
}
