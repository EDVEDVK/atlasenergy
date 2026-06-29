//! Receiver battery fleet — SIMULATION (explicitly labelled).
//!
//! These are the DOWN-link side of the ATLAS scenario: ground laser surplus is
//! relayed by the orbital mirror constellation and "delivered" to datacenter
//! receiver sites, whose batteries store it and then feed the local grid.
//!
//! ## What is real vs. simulation
//!   * The site coordinates are REAL datacenter / Cerebras hub locations.
//!   * Everything else here — `demand_mw`, `battery_capacity_mwh`, `battery_soc`,
//!     delivered energy, and grid dispatch — is SIMULATION. There is no metered
//!     beam, no real battery, and no real grid feed. The `scenario_label` field
//!     marks every payload so the UI and agents never overclaim.
//!
//! The model is a simple energy bucket per receiver:
//!   1. `charge_and_dispatch` adds `delivered_mw * dt_hours` MWh into the battery,
//!      capped at `battery_capacity_mwh`.
//!   2. It then dispatches to the local grid up to `demand_mw * dt_hours` MWh,
//!      limited by whatever is stored, and lowers the state-of-charge.
//!   3. `battery_soc` (0..1) is recomputed from stored energy / capacity.

use serde_json::{json, Value};

/// Explicit simulation marker attached to every receiver payload.
const SCENARIO_LABEL: &str = "fictional_atlas_receiver_battery";

/// A single receiver datacenter site with a (simulated) grid battery.
///
/// `lat`/`lon` are real site coordinates; `demand_mw`, `battery_capacity_mwh`,
/// and `battery_soc` are SIMULATION fields for the ATLAS scenario.
#[derive(Clone, Debug)]
pub struct Receiver {
    /// Human-readable site name (e.g. "N. Virginia (Ashburn)").
    pub name: String,
    /// Real site latitude (degrees).
    pub lat: f64,
    /// Real site longitude (degrees).
    pub lon: f64,
    /// SIMULATION: local datacenter load the battery aims to serve (MW).
    pub demand_mw: f64,
    /// SIMULATION: usable battery energy capacity (MWh).
    pub battery_capacity_mwh: f64,
    /// SIMULATION: current state of charge, 0.0..=1.0.
    pub battery_soc: f64,
}

/// Default receiver fleet — real datacenter / Cerebras coordinates with
/// plausible (SIMULATION) demand and battery sizing. Batteries start ~30%
/// charged so the model has headroom in both directions.
pub fn default_fleet() -> Vec<Receiver> {
    vec![
        Receiver {
            name: "N. Virginia (Ashburn)".to_string(),
            lat: 39.0,
            lon: -77.5,
            demand_mw: 900.0,
            battery_capacity_mwh: 1_800.0,
            battery_soc: 0.30,
        },
        Receiver {
            name: "Phoenix".to_string(),
            lat: 33.4,
            lon: -112.0,
            demand_mw: 450.0,
            battery_capacity_mwh: 900.0,
            battery_soc: 0.30,
        },
        Receiver {
            name: "Dallas / Cerebras".to_string(),
            lat: 32.8,
            lon: -96.8,
            demand_mw: 600.0,
            battery_capacity_mwh: 1_200.0,
            battery_soc: 0.30,
        },
        Receiver {
            name: "Dublin".to_string(),
            lat: 53.3,
            lon: -6.25,
            demand_mw: 300.0,
            battery_capacity_mwh: 600.0,
            battery_soc: 0.30,
        },
        Receiver {
            name: "Singapore".to_string(),
            lat: 1.35,
            lon: 103.8,
            demand_mw: 500.0,
            battery_capacity_mwh: 1_000.0,
            battery_soc: 0.30,
        },
        Receiver {
            name: "Santa Clara / Cerebras".to_string(),
            lat: 37.6,
            lon: -121.3,
            demand_mw: 400.0,
            battery_capacity_mwh: 800.0,
            battery_soc: 0.30,
        },
        Receiver {
            name: "Frankfurt (DE-CIX)".to_string(),
            lat: 50.1,
            lon: 8.7,
            demand_mw: 650.0,
            battery_capacity_mwh: 1_300.0,
            battery_soc: 0.30,
        },
        Receiver {
            name: "Tokyo".to_string(),
            lat: 35.7,
            lon: 139.7,
            demand_mw: 700.0,
            battery_capacity_mwh: 1_400.0,
            battery_soc: 0.30,
        },
        Receiver {
            name: "Oregon (Boardman)".to_string(),
            lat: 45.8,
            lon: -119.7,
            demand_mw: 550.0,
            battery_capacity_mwh: 1_100.0,
            battery_soc: 0.30,
        },
        Receiver {
            name: "Mumbai".to_string(),
            lat: 19.1,
            lon: 72.9,
            demand_mw: 500.0,
            battery_capacity_mwh: 1_000.0,
            battery_soc: 0.30,
        },
        Receiver {
            name: "São Paulo".to_string(),
            lat: -23.5,
            lon: -46.6,
            demand_mw: 400.0,
            battery_capacity_mwh: 800.0,
            battery_soc: 0.30,
        },
        Receiver {
            name: "London (Slough)".to_string(),
            lat: 51.5,
            lon: -0.6,
            demand_mw: 600.0,
            battery_capacity_mwh: 1_200.0,
            battery_soc: 0.30,
        },
        Receiver {
            name: "Council Bluffs, Iowa".to_string(),
            lat: 41.2,
            lon: -95.9,
            demand_mw: 750.0,
            battery_capacity_mwh: 1_500.0,
            battery_soc: 0.30,
        },
    ]
}

/// Snapshot the fleet as JSON for the `get_receivers` tool / API.
///
/// Every site carries `scenario_label` so consumers know the battery state is
/// SIMULATION, while `lat`/`lon` are real coordinates.
pub fn get_receivers(receivers: &[Receiver]) -> Value {
    let sites: Vec<Value> = receivers
        .iter()
        .map(|r| {
            json!({
                "name": r.name,
                "scenario_label": SCENARIO_LABEL,
                "lat": r.lat,
                "lon": r.lon,
                "demand_mw": round2(r.demand_mw),
                "battery_soc": round3(r.battery_soc),
                "battery_capacity_mwh": round2(r.battery_capacity_mwh),
                "stored_mwh": round2(r.battery_soc * r.battery_capacity_mwh),
            })
        })
        .collect();
    json!({
        "scenario_label": SCENARIO_LABEL,
        "note": "Receiver battery fleet is SIMULATION; site coordinates are real datacenter/Cerebras locations.",
        "count": sites.len(),
        "receivers": sites,
    })
}

/// SIMULATION: charge the receiver battery with delivered beam energy, then
/// dispatch stored energy to the local grid up to demand, and update SoC.
///
/// * `delivered_mw`  — power "delivered" by the relay over the step (MW).
/// * `dt_hours`      — length of the step in hours (e.g. 12s ≈ 0.00333 h).
///
/// Energy in  = `delivered_mw * dt_hours` MWh, charged into the battery and
/// capped at `battery_capacity_mwh`. Energy out = up to `demand_mw * dt_hours`
/// MWh, limited by what is stored. Returns the per-step report; values are
/// SIMULATION.
pub fn charge_and_dispatch(r: &mut Receiver, delivered_mw: f64, dt_hours: f64) -> Value {
    let capacity = r.battery_capacity_mwh.max(0.0);
    let dt = dt_hours.max(0.0);

    // Current stored energy (MWh), clamped into [0, capacity].
    let stored_before = (r.battery_soc.clamp(0.0, 1.0)) * capacity;

    // --- Charge: add delivered energy, cap at capacity. ---
    let delivered_mwh = delivered_mw.max(0.0) * dt;
    let headroom = (capacity - stored_before).max(0.0);
    let charged_mwh = delivered_mwh.min(headroom);
    let stored_after_charge = stored_before + charged_mwh;

    // --- Dispatch: serve local demand from stored energy. ---
    let demand_mwh = r.demand_mw.max(0.0) * dt;
    let dispatched_mwh = demand_mwh.min(stored_after_charge);
    let stored_final = stored_after_charge - dispatched_mwh;

    // Average power dispatched to the grid over the step (MW).
    let dispatched_to_grid_mw = if dt > 0.0 {
        dispatched_mwh / dt
    } else {
        0.0
    };

    // Update state of charge.
    r.battery_soc = if capacity > 0.0 {
        (stored_final / capacity).clamp(0.0, 1.0)
    } else {
        0.0
    };

    json!({
        "name": r.name,
        "scenario_label": SCENARIO_LABEL,
        "charged_mwh": round2(charged_mwh),
        "dispatched_to_grid_mw": round2(dispatched_to_grid_mw),
        "battery_soc": round3(r.battery_soc),
    })
}

/// Round to 2 decimals (matches the rounding style used elsewhere in the crate).
fn round2(v: f64) -> f64 {
    (v * 100.0).round() / 100.0
}

/// Round to 3 decimals (SoC keeps a little more precision).
fn round3(v: f64) -> f64 {
    (v * 1000.0).round() / 1000.0
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn default_fleet_has_thirteen_real_sites() {
        let fleet = default_fleet();
        assert_eq!(fleet.len(), 13);
        // SoC must always be a valid fraction.
        for r in &fleet {
            assert!((0.0..=1.0).contains(&r.battery_soc));
            assert!(r.battery_capacity_mwh > 0.0);
            assert!(r.demand_mw > 0.0);
        }
        assert_eq!(fleet[0].name, "N. Virginia (Ashburn)");
        assert_eq!(fleet[2].name, "Dallas / Cerebras");
    }

    #[test]
    fn get_receivers_labels_simulation() {
        let v = get_receivers(&default_fleet());
        assert_eq!(v["scenario_label"], SCENARIO_LABEL);
        assert_eq!(v["count"], 13);
        let first = &v["receivers"][0];
        assert_eq!(first["scenario_label"], SCENARIO_LABEL);
        assert!(first["lat"].is_number());
        assert!(first["battery_soc"].is_number());
    }

    #[test]
    fn charge_is_capped_at_capacity() {
        let mut r = Receiver {
            name: "Test".to_string(),
            lat: 0.0,
            lon: 0.0,
            demand_mw: 0.0, // no dispatch, so we observe pure charging
            battery_capacity_mwh: 100.0,
            battery_soc: 0.9, // 90 MWh stored, 10 MWh headroom
        };
        // Try to push 50 MWh in one step (1000 MW * 0.05 h).
        let out = charge_and_dispatch(&mut r, 1000.0, 0.05);
        // Only 10 MWh fits.
        assert_eq!(out["charged_mwh"], json!(10.0));
        assert_eq!(out["dispatched_to_grid_mw"], json!(0.0));
        assert!((r.battery_soc - 1.0).abs() < 1e-9);
    }

    #[test]
    fn dispatch_is_limited_by_demand_and_storage() {
        let mut r = Receiver {
            name: "Test".to_string(),
            lat: 0.0,
            lon: 0.0,
            demand_mw: 200.0,
            battery_capacity_mwh: 1_000.0,
            battery_soc: 0.0, // empty
        };
        // Deliver 400 MW for 1 hour → 400 MWh in; demand 200 MWh out.
        let out = charge_and_dispatch(&mut r, 400.0, 1.0);
        assert_eq!(out["charged_mwh"], json!(400.0));
        // Dispatch limited to demand (200 MW avg over 1h).
        assert_eq!(out["dispatched_to_grid_mw"], json!(200.0));
        // 400 - 200 = 200 MWh stored → SoC 0.2.
        assert_eq!(out["battery_soc"], json!(0.2));
    }
}
