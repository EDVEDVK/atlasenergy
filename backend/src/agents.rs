//! The agent swarm — prompts + strict json_schemas, ported from the frontend and
//! now living ONLY in Rust. Agents use the internal OpenAI-compatible client,
//! with strict json_schema output and server-side tool execution.

use serde_json::{json, Value};

use crate::cerebras::{self, Schema};
use crate::state::{QuakeFeature, SharedState};
use crate::tools;

// ----------------------------- Schemas --------------------------------------

fn perception_schema() -> Schema {
    Schema {
        name: "perception",
        schema: json!({
            "type": "object",
            "properties": {
                "terrain": { "type":"string", "enum":["coastal","mountainous","plains","urban","forest","desert","mixed","ocean"] },
                "coastline_proximity": { "type":"string", "enum":["on_coast","near_coast","inland"] },
                "built_up_density": { "type":"string", "enum":["dense_urban","suburban","rural","uninhabited"] },
                "cloud_cover": { "type":"boolean" },
                "tsunami_exposure": { "type":"string", "enum":["high","moderate","low","none"] },
                "observation": { "type":"string" }
            },
            "required": ["terrain","coastline_proximity","built_up_density","cloud_cover","tsunami_exposure","observation"],
            "additionalProperties": false
        }),
    }
}

fn plan_schema() -> Schema {
    Schema {
        name: "response_plan",
        schema: json!({
            "type": "object",
            "properties": {
                "severity": { "type":"integer" },
                "priority": { "type":"integer" },
                "tsunami_alert": { "type":"string", "enum":["watch","advisory","none"] },
                "headline": { "type":"string" },
                "recommended_action": { "type":"string" },
                "resources": { "type":"string" }
            },
            "required": ["severity","priority","tsunami_alert","headline","recommended_action","resources"],
            "additionalProperties": false
        }),
    }
}

fn grid_schema() -> Schema {
    Schema {
        name: "grid_dispatch",
        schema: json!({
            "type": "object",
            "properties": {
                // --- Existing fields the frontend already consumes (unchanged). ---
                "beam_active": { "type":"boolean" },
                "surplus_region": { "type":"string" },
                "route_to": { "type":"string" },
                "estimated_mw": { "type":"integer" },
                "urgency": { "type":"string", "enum":["high","medium","low"] },
                "headline": { "type":"string" },
                "rationale": { "type":"string" },
                // --- BEAM-ROUTER additions (simulation routing decision). ---
                "chosen_transmitter": { "type":"string" },
                "chosen_receiver": { "type":"string" },
                "relays_needed": { "type":"integer" },
                "delivered_mw": { "type":"number" },
                "loss_pct": { "type":"number" },
                "clear_sky": { "type":"boolean" }
            },
            "required": [
                "beam_active","surplus_region","route_to","estimated_mw","urgency","headline","rationale",
                "chosen_transmitter","chosen_receiver","relays_needed","delivered_mw","loss_pct","clear_sky"
            ],
            "additionalProperties": false
        }),
    }
}

fn coordinator_schema() -> Schema {
    Schema {
        name: "situation",
        schema: json!({
            "type": "object",
            "properties": {
                "global_status": { "type":"string", "enum":["NOMINAL","ELEVATED","CRITICAL"] },
                "headline": { "type":"string" }
            },
            "required": ["global_status","headline"],
            "additionalProperties": false
        }),
    }
}

fn orbit_monitor_schema() -> Schema {
    Schema {
        name: "orbit_monitor",
        schema: json!({
            "type": "object",
            "properties": {
                "status": { "type": "string", "enum": ["NOMINAL", "ELEVATED", "CRITICAL"] },
                "risk_level": { "type": "string", "enum": ["critical", "high", "moderate", "low"] },
                "headline": { "type": "string" },
                "closest_object": { "type": "string" },
                "recommended_action": { "type": "string" },
                "details": { "type": "string" }
            },
            "required": ["status", "risk_level", "headline", "closest_object", "recommended_action", "details"],
            "additionalProperties": false
        }),
    }
}

fn mirror_relay_schema() -> Schema {
    Schema {
        name: "mirror_relay_plan",
        schema: json!({
            "type": "object",
            "properties": {
                "headline": { "type": "string" },
                "primary_route": { "type": "string" },
                "mirror_count": { "type": "integer" },
                "beam_geometry": { "type": "string" },
                "recommended_action": { "type": "string" },
                "details": { "type": "string" }
            },
            "required": ["headline", "primary_route", "mirror_count", "beam_geometry", "recommended_action", "details"],
            "additionalProperties": false
        }),
    }
}

fn energy_market_schema() -> Schema {
    Schema {
        name: "energy_market_research",
        schema: json!({
            "type": "object",
            "properties": {
                "headline": { "type": "string" },
                "top_market": { "type": "string" },
                "market_signal": { "type": "string" },
                "recommended_action": { "type": "string" },
                "details": { "type": "string" }
            },
            "required": ["headline", "top_market", "market_signal", "recommended_action", "details"],
            "additionalProperties": false
        }),
    }
}

fn hub_plan_schema() -> Schema {
    Schema {
        name: "hub_plan",
        schema: json!({
            "type": "object",
            "properties": {
                "headline": { "type": "string" },
                "source_hub": { "type": "string" },
                "receiver_hub": { "type": "string" },
                "battery_plan": { "type": "string" },
                "recommended_action": { "type": "string" },
                "details": { "type": "string" }
            },
            "required": ["headline", "source_hub", "receiver_hub", "battery_plan", "recommended_action", "details"],
            "additionalProperties": false
        }),
    }
}

// ----------------------------- Agents ---------------------------------------

/// PERCEIVER — vision agent. Multimodal user message (text + image_url data URI).
pub async fn perceive(
    state: &SharedState,
    q: &QuakeFeature,
    data_uri: &str,
) -> anyhow::Result<(Value, u64, Option<u64>)> {
    let system = "You are PERCEIVER, a vision agent in a disaster-response swarm. \
        You receive a real satellite image of an earthquake-affected region. Report only what the \
        imagery and coordinates support: terrain, coastline proximity, how built-up the area is, \
        whether cloud cover limits assessment, and tsunami exposure. Be concrete and terse.";
    let text = format!(
        "Satellite tile of region around M{:.1} quake at {}. Epicentre {:.2}, {:.2}, depth {} km. Assess.",
        q.mag, q.place, q.lat, q.lon, q.depth
    );
    let messages = json!([
        { "role": "system", "content": system },
        { "role": "user", "content": [
            { "type": "text", "text": text },
            { "type": "image_url", "image_url": { "url": data_uri } }
        ]}
    ]);
    cerebras::structured(state, messages, &perception_schema(), 220).await
}

/// PLANNER — triage agent. Calls `get_recent_quakes` for nearby context.
pub async fn plan(
    state: &SharedState,
    q: &QuakeFeature,
    perception: &Value,
) -> anyhow::Result<(Value, u64, Option<u64>)> {
    let system = "You are PLANNER, the triage agent in a disaster-response swarm. \
        Given an earthquake's parameters and the Perceiver's satellite observation, output a concise \
        response plan. severity: 1 minimal..5 catastrophic. priority: 0..100 (higher=more urgent) \
        weighing magnitude, shallow depth, population density and coastal/tsunami exposure. \
        headline <=8 words. recommended_action one terse imperative sentence. resources terse list. \
        Call get_recent_quakes before writing the final plan.";
    let obs = if perception.is_null() {
        "{\"note\":\"no satellite imagery available — assess from parameters only\"}".to_string()
    } else {
        perception.to_string()
    };
    let user = format!(
        "Quake: M{:.1}, depth {} km, {} ({:.2}, {:.2}). Perceiver observation: {}",
        q.mag, q.depth, q.place, q.lat, q.lon, obs
    );
    let tools_arr = tools::tool_specs(&["get_recent_quakes"]);
    cerebras::react(
        state,
        system,
        &user,
        &tools_arr,
        &plan_schema(),
        260,
        3,
        |name, args| async move { tools::run_tool(state, &name, args).await },
    )
    .await
}

/// ORBIT-MONITOR — uses SGP4-derived orbit status.
pub async fn monitor_orbits(state: &SharedState) -> anyhow::Result<(Value, u64, Option<u64>)> {
    let system = "You are ORBIT-MONITOR for ATLAS ENERGY. Call get_orbit_status, then summarize \
        whether relay mirror operations are clear of crewed-station/debris conjunction risk. Be concise.";
    let user = "Assess current orbital safety for mirror relay operations using threshold 40 km.";
    let tools_arr = tools::tool_specs(&["get_orbit_status"]);
    cerebras::react(
        state,
        system,
        user,
        &tools_arr,
        &orbit_monitor_schema(),
        220,
        2,
        |name, args| async move { tools::run_tool(state, &name, args).await },
    )
    .await
}

/// MIRROR-RELAY-PLANNER — uses planned straight-line mirror relay geometry.
pub async fn plan_mirror_relays(state: &SharedState) -> anyhow::Result<(Value, u64, Option<u64>)> {
    let system = "You are MIRROR-RELAY-PLANNER for ATLAS ENERGY. Call plan_mirror_relay. \
        Select the strongest intercontinental route and describe straight optical segments: source \
        laser to mirror relay satellites to receiver. Do not invent unprovided coordinates.";
    let user = "Plan up to six mirror relay routes for the current continental energy corridor set.";
    let tools_arr = tools::tool_specs(&["plan_mirror_relay"]);
    cerebras::react(
        state,
        system,
        user,
        &tools_arr,
        &mirror_relay_schema(),
        240,
        2,
        |name, args| async move { tools::run_tool(state, &name, args).await },
    )
    .await
}

/// ENERGY-MARKET-RESEARCHER — ranks demand/export signals.
pub async fn research_energy_markets(
    state: &SharedState,
) -> anyhow::Result<(Value, u64, Option<u64>)> {
    let system = "You are ENERGY-MARKET-RESEARCHER for ATLAS ENERGY. Call get_energy_market. \
        Rank the market signal for where energy is needed or can be exported for AI data-center demand.";
    let user = "Research the top six continental energy markets using current grid and baseline data.";
    let tools_arr = tools::tool_specs(&["get_energy_market"]);
    cerebras::react(
        state,
        system,
        user,
        &tools_arr,
        &energy_market_schema(),
        220,
        2,
        |name, args| async move { tools::run_tool(state, &name, args).await },
    )
    .await
}

/// HUB-PLANNER — returns named send/receive hubs and battery plan.
pub async fn plan_energy_hubs(state: &SharedState) -> anyhow::Result<(Value, u64, Option<u64>)> {
    let system = "You are HUB-PLANNER for ATLAS ENERGY. Call get_energy_hubs. \
        Select named source and receiver hubs for intercontinental relay and mention the battery/receiver plan.";
    let user = "Plan the top named source and receiver hubs for ATLAS intercontinental exchange.";
    let tools_arr = tools::tool_specs(&["get_energy_hubs"]);
    cerebras::react(
        state,
        system,
        user,
        &tools_arr,
        &hub_plan_schema(),
        220,
        2,
        |name, args| async move { tools::run_tool(state, &name, args).await },
    )
    .await
}

/// BEAM-ROUTER (formerly GRID-DISPATCHER) — closes the full ground-to-orbit-to-grid loop.
/// Monitors global supply/demand surplus, uses live weather to pick a clear-sky
/// transmitter and receiver, plans the orbital mirror relay constellation, computes
/// transfer losses, and charges the receiver battery that feeds the local grid.
pub async fn dispatch_grid(state: &SharedState) -> anyhow::Result<(Value, u64, Option<u64>)> {
    let system = "You are BEAM-ROUTER in an energy-balancing swarm that beams surplus power from \
        ground lasers UP to an orbital MIRROR CONSTELLATION, which relays it across the globe and \
        DOWN into receiver datacenter batteries that then feed the local grid. Scotland frequently \
        produces surplus wind power (often curtailed) while London runs on gas with high carbon \
        intensity. Procedure: (1) call get_grid_state and get_continental_energy to read live \
        supply/demand surplus; (2) call get_weather_conditions and pick a CLEAR-SKY transmitter site \
        (and prefer a clear-sky receiver) — a beam needs a clear column to pass through; (3) call \
        plan_constellation for the chosen transmitter→receiver great-circle path to get relays_needed; \
        (4) call compute_link_budget for that path (passing the real cloud cover and relay hops) to get \
        delivered_mw and loss_pct; (5) call get_receivers and choose the receiver whose battery should \
        charge from the delivered power and dispatch to its local grid. Set chosen_transmitter and \
        chosen_receiver to the named sites you picked; relays_needed from plan_constellation; \
        delivered_mw and loss_pct from compute_link_budget; clear_sky true only if the chosen \
        transmitter column is clear. The receiver battery charge is computed by the simulation from \
        delivered_mw — you do not report it. HONEST FRAMING: continental electricity baselines and \
        weather are REAL DATA; orbital \
        mirrors, the beam, relays, link budget, batteries, and transfer GW are clearly-labelled \
        SIMULATION. Only set beam_active true when the live UK grid surplus AND a clear-sky path \
        support it.";
    let user = "Read live grid, continental energy, and weather; pick a clear-sky transmitter and \
        receiver; plan the relay constellation; compute transfer losses; charge the receiver battery; \
        then decide the routing action now.";
    let tools_arr = tools::tool_specs(&[
        "get_continental_energy",
        "get_grid_state",
        "get_weather_conditions",
        "compute_link_budget",
        "plan_constellation",
        "get_receivers",
    ]);
    cerebras::react(
        state,
        system,
        user,
        &tools_arr,
        &grid_schema(),
        420,
        6,
        |name, args| async move { tools::run_tool(state, &name, args).await },
    )
    .await
}

/// COORDINATOR — synthesises the global situation from active findings.
pub async fn coordinate(
    state: &SharedState,
    active_summary: &str,
) -> anyhow::Result<(Value, u64, Option<u64>)> {
    let system = "You are COORDINATOR of a planetary situation-awareness swarm. Given the current \
        active findings across topics with severities, call get_neo_today once to include near-Earth \
        object context, then decide the overall global_status \
        (NOMINAL/ELEVATED/CRITICAL) and write a single calm one-line headline for operators.";
    let user = format!("Active findings:\n{active_summary}");
    let tools_arr = tools::tool_specs(&["get_neo_today"]);
    cerebras::react(
        state,
        system,
        &user,
        &tools_arr,
        &coordinator_schema(),
        180,
        2,
        |name, args| async move { tools::run_tool(state, &name, args).await },
    )
    .await
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn atlas_energy_role_schemas_are_strict() {
        for schema in [
            orbit_monitor_schema(),
            mirror_relay_schema(),
            energy_market_schema(),
            hub_plan_schema(),
        ] {
            assert_eq!(schema.schema["type"], "object");
            assert_eq!(schema.schema["additionalProperties"], false);
            assert!(
                schema.schema["required"]
                    .as_array()
                    .expect("required array")
                    .len()
                    >= 4
            );
        }
    }
}
