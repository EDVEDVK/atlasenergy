# ATLAS ENERGY — a live planetary energy + space situation room

**A real-time, server-driven, multi-agent situation room powered by Gemma 4, racing
Cerebras against a local LM Studio model in parallel.**
Built for the Cerebras × Google DeepMind Gemma 4 hackathon. `atlasenergy.com`

ATLAS renders Earth as a 3D "mission control" globe, ingests **many live real-world
feeds** server-side, and turns a swarm of **Gemma-4-31b** agents loose on them in real
time. Every API key lives in a **Rust backend** — the browser is a pure renderer. The
thesis the demo *shows*: this class of real-time, many-agent monitoring is only
practical at **Cerebras inference speed**, and the dashboard proves it with a **live
Cerebras-vs-LM-Studio tokens/sec race** running on the exact same workload.

The flagship concept is the **energy beam**: surplus renewable power (Scotland wind,
NEOM/Gulf solar, …) is routed by an agent up to an **orbital mirror constellation**,
relayed across the globe, and brought down into **datacenter battery receivers** that
then feed the local grid — weather-gated by **real cloud cover**, with every figure
**honestly labelled REAL DATA vs SIMULATION**.

---

## Architecture (final)

```
┌───────────────────────────────────────────────────────────────────────────────┐
│  RUST BACKEND  (axum + tokio, :8001)   — owns ALL keys, data, and agent logic   │
│                                                                                 │
│  LIVE DATA FEEDS (real upstreams)            SERVER-SIDE GEMMA AGENT SWARM       │
│   • USGS all_day.geojson  (quakes)            BEAM-ROUTER  — 6-tool ReAct chain  │
│   • CelesTrak GP catalog  (TLEs → SGP4)       Orbit Monitor                      │
│   • NASA GIBS WMS         (MODIS tiles)       Energy Market Researcher           │
│   • NASA NeoWs            (asteroids)         Mirror Relay Planner               │
│   • NASA DONKI GST        (space weather)     Hub Planner                        │
│   • Carbon Intensity UK   (regional wind%)    Coordinator (5 s synthesis)        │
│   • Elexon BMRS FUELINST  (GB wind/demand MW)                                    │
│   • Open-Meteo            (per-site cloud%)   each agent → strict json_schema    │
│   • OWID/Ember/IEA        (continental TWh)   tools execute REAL server-side fns │
│                                                                                 │
│  LLM CLIENT (OpenAI-compatible)                                                  │
│   parallel mode → fires BOTH Cerebras + LM Studio on every turn;                │
│   returns the PRIMARY (Cerebras) the instant it lands, LM Studio runs in the    │
│   background purely for the live tok/s comparison.   reasoning_effort:"none".    │
│                                                                                 │
│  PUSH:  WebSocket /api/stream/ws  (SSE /api/stream fallback)                     │
└───────────────────────────────────────────────────────────────────────────────┘
                                   │  JSON events
                                   ▼
┌───────────────────────────────────────────────────────────────────────────────┐
│  REACT + VITE FRONTEND (Three.js globe) — pure renderer, no keys, no prompts    │
│  3D globe · debris cloud · energy-beam constellation · provider race · panels   │
└───────────────────────────────────────────────────────────────────────────────┘
```

The browser holds **no API keys, no prompts, no schemas, no data-source URLs**. It
opens one live stream, sends `deploy/stop` controls, and draws what the backend pushes.

---

## Quick start

The backend binds **:8001** (set in `backend/.env`). Two ways to run:

### A. One command — backend + Vite dev server (recommended for dev)

```bash
./run_dev.sh                 # provider auto-detected: parallel if CEREBRAS_API_KEY is set
# Backend:  http://127.0.0.1:8001
# Frontend: http://127.0.0.1:5173   (Vite proxies /api + /healthz → :8001)
```

`run_dev.sh` loads `backend/.env` then root `.env`, frees the ports, starts the Rust
backend, waits for `/healthz`, then starts Vite. First run installs the frontend deps.

### B. Backend-served single origin (recommended for the demo / a clean deploy)

```bash
cd react_app && npm install && npm run build   # emits ../atlas (vite base "./")
cd .. && cargo run --manifest-path backend/Cargo.toml
# open http://localhost:8001/    — backend serves the built app same-origin
```

The backend serves `ATLAS_DIR` (default `atlas/`) and falls back to `atlas/atlas.html`,
so a `vite build` placed in `atlas/` is served by the backend on one origin — no proxy,
no CORS, keys never leave the server.

### The LM Studio switch (Cerebras ↔ local ↔ race)

Set `ATLAS_LLM_PROVIDER` in `backend/.env`, or pass it as the first arg to `run_dev.sh`:

| Mode | What it does |
|---|---|
| `cerebras` | Cloud Gemma-4-31b only (fast, spends Cerebras tokens). Needs `CEREBRAS_API_KEY`. |
| `lmstudio` | **Local only** — your LM Studio `gemma-4-31b-it-mlx`. Zero cloud spend, no key. |
| `parallel` | **The race.** Fires BOTH on every agent turn; returns Cerebras (the `ATLAS_LLM_PRIMARY`) immediately; LM Studio runs in the background to populate the live tok/s comparison. |

```bash
./run_dev.sh lmstudio                 # force local
./run_dev.sh parallel cerebras        # race, Cerebras authoritative (the demo default)
```

LM Studio config: load `gemma-4-31b-it-mlx`, start its server, set
`LMSTUDIO_BASE_URL` (default `http://localhost:1234/v1`; a LAN URL like
`http://192.168.8.82:1234/v1` also works). No API key required.

> Keys (`CEREBRAS_API_KEY`, `NASA_KEY`) live in `backend/.env` (gitignored) and never
> reach the browser. **Rotate the Cerebras key after the event.**

---

## Live data feeds (all real upstreams, honestly labelled)

| Feed | Source | Used for |
|---|---|---|
| **Seismic** | USGS `all_day.geojson` (60 s repull, top 60 by mag) | quake pillars; seismic Perceiver/Planner workload |
| **Orbital** | CelesTrak GP catalog → `sgp4` crate | ~900-object debris cloud; ISS↔debris conjunction screening |
| **Imagery** | NASA GIBS WMS (MODIS Terra true-colour) | one real satellite tile per epicentre → the **vision** agent |
| **Asteroids** | NASA NeoWs | near-Earth-object count / hazardous / closest miss (Coordinator context) |
| **Space weather** | NASA DONKI GST | geomagnetic Kp summary (relay-safety context) |
| **UK grid wind%** | Carbon Intensity API (regional) | Scotland vs London wind share + London carbon intensity |
| **GB grid MW** | Elexon BMRS FUELINST | instantaneous GB wind / total generation (demand proxy) |
| **Site weather** | Open-Meteo (keyless) | per-site **cloud cover %** that gates each beam path |
| **Continental energy** | OWID / Ember / IEA annual CSVs | per-continent generation, demand, renewable & data-center share |

**Honesty framing (kept everywhere in the UI and prompts):**
- The debris catalog is **US Space Force / Space-Track (18th SDS)**, surfaced freely via
  **CelesTrak** — *NASA is not the debris catalog*. NASA's contribution is NeoWs +
  GIBS + DONKI.
- **REAL DATA:** every feed above (grid wind/MW, cloud cover, continental TWh baselines,
  quakes, TLEs, asteroids, space weather, satellite imagery).
- **SIMULATION (explicitly labelled):** the orbital mirrors, the beam, relay geometry,
  the optical link budget / losses, the datacenter receiver batteries, and all transfer
  GW figures. Every simulated payload carries a `scenario_label`; receiver/relay coords
  are real datacenter/Cerebras/source-hub locations, the battery state is modelled.

---

## The server-side Gemma agent swarm

All agents run **in Rust**, call the internal OpenAI-compatible LLM client, and emit
**strict `json_schema`** outputs (no regex parsing). The verified ReAct pattern: gather
with **real tools** (no schema), then conclude with the schema (no tools) — Cerebras
forbids `reasoning` + `json_schema` together, so `reasoning_effort` is always `"none"`.

| Agent | Loop | Tool chain (real server-side tools) | Emits |
|---|---|---|---|
| **BEAM-ROUTER** | energy ~6 s | `get_continental_energy` → `get_grid_state` → `get_weather_conditions` → `plan_constellation` → `compute_link_budget` → `get_receivers` → *(decide)* | routing decision: chosen transmitter/receiver, relays_needed, delivered_mw, loss_pct, clear_sky, beam_active |
| **Orbit Monitor** | orbital ~4 s | `get_orbit_status` (SGP4 conjunctions) | risk level + closest approach + recommended action |
| **Energy Market Researcher** | energy | `get_energy_market` | top continental market + signal |
| **Mirror Relay Planner** | energy | `plan_mirror_relay` | best intercontinental route + beam geometry |
| **Hub Planner** | energy | `get_energy_hubs` | named source/receiver hubs + battery plan |
| **Coordinator** | ~5 s on change | `get_neo_today` | global status NOMINAL/ELEVATED/CRITICAL + one-line headline + ranked board |

A **seismic** Perceiver (vision over the real GIBS tile) → Planner (`get_recent_quakes`)
chain also exists and powers `POST /api/swarm/analyze-quake`; the dashboard surfaces
**ENERGY** and **ORBITAL** as the deployable topics (seismic is force-stopped on load).

The **BEAM-ROUTER** closes the full loop: it reads live grid + continental surplus,
uses **real cloud cover** to pick a clear-sky transmitter and receiver, plans the
orbital mirror constellation for that great-circle path, computes the optical
link-budget losses, then **charges the chosen receiver's battery** from the delivered
power — which dispatches to its local grid. Beam only goes `active` when live UK surplus
**and** a clear-sky path both support it.

---

## The energy-beam concept

```
 9 ground laser providers      36-relay orbital mirror        13 datacenter receivers
 (REAL coords, REAL cloud%)    constellation @ 720 km          (REAL coords, SIM battery)
 Scotland wind ┐               (SIMULATION geometry)           ┌ N. Virginia (Ashburn)
 NEOM / Gulf   ┤   laser UP    ┌──○──○──○──○──○──┐   beam DOWN  ┤ Dallas/Cerebras, Tokyo,
 Sahara solar  ┼──────────────►│  great-circle   │────────────►┤ Singapore, Frankfurt,
 Atacama, …    ┘  clear column │  mirror relays  │  PV → batt  └ Santa Clara/Cerebras, …
                  (gated by    └─────────────────┘   → grid
                   cloud cover)  weather-routed       (charge & dispatch model)
```

- **9 ground providers** — Scotland, Sahara, Atacama, Australia, NEOM, Pilbara, West
  Texas, Qinghai, Ouarzazate (real coords; real Open-Meteo cloud cover gates each).
- **36-relay mirror constellation** — a 720 km shell, each node linked to 2 neighbours,
  rendered on the globe; per-route relay count is computed from the great-circle path.
- **13 datacenter receivers** — real datacenter / Cerebras hub coordinates with a
  simulated battery (charge from delivered beam, dispatch to local grid up to demand).
- **Weather-routed & loss-aware** — atmospheric (two passes), mirror reflectivity per
  hop, beam divergence, and PV conversion all stack into a `delivered_mw` / `loss_pct`;
  cloud ≥80 % blocks a path, ≥30 % degrades it.
- **Honest labels** — the link budget, batteries, relays, and transfer GW are
  SIMULATION; the grid wind/MW, cloud cover, and continental baselines are REAL.

---

## The React dashboard

A Three.js globe plus HUD panels, all server-driven over one live stream:
- **Globe** — geography, ~900-object debris cloud, the static mirror fleet, and the
  live energy-beam constellation (source → relays → receiver) for each active deal.
- **Coordinator board** — global status pill + synthesized headline + RPM / tokens.
- **Operations deck** — deploy/stop **ENERGY** and **ORBITAL**; each card lists its
  agent roster and live tool chains; one **DEPLOY ALL** button.
- **Provider Mesh · Live LLM Race** — Cerebras vs LM Studio lanes with live tok/s + ms.
- **Energy Ops** — active deals/trades + the **cloud gate** (clear/blocked).
- **Live Weather** — per-site cloud cover, clear/blocked counts.
- **Energy Relay Route Book** — continental corridors (real TWh facts) + the receiver
  **battery fleet** (SoC, stored MWh, dispatch).
- **Controls** — DEPLOY/STOP ALL, spin speed, pause (×0 for true orbital motion).

---

## Endpoints

`GET /healthz` · `GET /api/quakes` · `GET /api/tles` · `GET /api/grid` ·
`GET /api/energy/continents` · `GET /api/neo` ·
`GET /api/stream` (SSE) · `GET /api/stream/ws` (WebSocket) ·
`POST /api/swarm {topic, action}` · `POST /api/demo` ·
`POST /api/swarm/analyze-quake`.

See `BUILD_SPEC.md` for the full design and `DEMO_SCRIPT.md` for the 60-second run.
