//! ATLAS backend — secure same-origin server for the planetary situation room.
//!
//! Responsibilities:
//!   1. Keep ALL API keys server-side (Cerebras, NASA). No key reaches the browser.
//!   2. Serve the frontend (`atlas/atlas.html`) same-origin.
//!   3. Proxy agent calls to configured LLM backends with key injection.
//!   4. Expose real UK grid data, continental energy baselines, and NASA NeoWs.

mod agents;
mod beam_physics;
mod cerebras;
mod config;
mod data;
mod gibs;
mod governor;
mod handlers;
mod persistence;
mod receivers;
mod state;
mod swarm;
mod tools;
mod weather;

use std::net::SocketAddr;
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::time::Duration;
use std::{collections::HashSet, env};

use axum::{
    routing::{get, post},
    Router,
};
use tower_http::{
    cors::CorsLayer,
    services::{ServeDir, ServeFile},
    trace::TraceLayer,
};
use tracing_subscriber::{layer::SubscriberExt, util::SubscriberInitExt, EnvFilter};

use config::Config;
use state::AppState;

#[tokio::main]
async fn main() -> anyhow::Result<()> {
    load_env_stack();

    // Tracing: env-filter, default `info`. Governor/cache notes log at `debug`.
    tracing_subscriber::registry()
        .with(
            EnvFilter::try_from_default_env()
                .unwrap_or_else(|_| EnvFilter::new("info,atlas_backend=info")),
        )
        .with(tracing_subscriber::fmt::layer())
        .init();

    let config = Config::from_env();
    let llm_targets = config
        .active_targets()
        .iter()
        .map(|target| format!("{}:{}", target.name, target.model))
        .collect::<Vec<_>>()
        .join(",");
    tracing::info!(
        llm_mode = %config.llm_provider_name(),
        llm_primary = %config.primary_backend_name(),
        llm_targets = %llm_targets,
        llm_configured = config.llm_configured(),
        atlas_dir = %config.atlas_dir,
        port = config.port,
        "ATLAS backend configuration loaded"
    );

    // Shared HTTP client (rustls, no OpenSSL). 180s timeout so a slow local
    // LM Studio comparison call can finish instead of erroring at 30s; fast
    // Cerebras + data-feed calls still return fast (this is only a ceiling).
    let http = reqwest::Client::builder()
        .timeout(Duration::from_secs(180))
        .build()?;

    let port = config.port;
    let atlas_dir = PathBuf::from(&config.atlas_dir);
    let index_file = atlas_dir.join("atlas.html");

    let state = Arc::new(AppState::new(config, http));
    swarm::spawn_loops(state.clone());

    // Static serving: serve ATLAS_DIR, and make `/` resolve to atlas.html via a
    // ServeDir fallback to the index file.
    let static_service = ServeDir::new(&atlas_dir)
        .append_index_html_on_directories(true)
        .fallback(ServeFile::new(&index_file));

    let app = Router::new()
        .route("/healthz", get(handlers::health::healthz))
        .route("/api/agent", post(handlers::agent::agent))
        .route("/api/swarm", post(handlers::control::swarm))
        .route("/api/swarm/analyze-quake", post(swarm::analyze_quake))
        .route("/api/demo", post(handlers::control::demo))
        .route("/api/live", get(handlers::live::websocket))
        .route("/api/stream/ws", get(handlers::live::websocket))
        .route("/api/history", get(handlers::live::history))
        .route("/api/quakes", get(handlers::quakes::quakes))
        .route("/api/tles", get(handlers::tles::tles))
        .route("/api/stream", get(handlers::stream::stream))
        .route("/api/ws", get(handlers::live::ws))
        .route("/api/history/events", get(handlers::live::event_history))
        .route(
            "/api/history/messages",
            get(handlers::live::message_history),
        )
        .route(
            "/api/history/energy-deals",
            get(handlers::live::energy_deal_history),
        )
        .route("/api/grid", get(handlers::grid::grid))
        .route(
            "/api/energy/continents",
            get(handlers::energy::continental_energy),
        )
        .route("/api/neo", get(handlers::neo::neo))
        // `/` -> atlas.html explicitly, plus serve any other static asset.
        .route_service("/", ServeFile::new(&index_file))
        .fallback_service(static_service)
        .layer(CorsLayer::permissive())
        .layer(TraceLayer::new_for_http())
        .with_state(state);

    let addr = SocketAddr::from(([0, 0, 0, 0], port));
    let listener = tokio::net::TcpListener::bind(addr).await?;
    tracing::info!("ATLAS backend listening on http://{addr}/  (open http://localhost:{port}/)");

    axum::serve(listener, app).await?;
    Ok(())
}

fn load_env_stack() {
    let original_env = env::vars().map(|(key, _)| key).collect::<HashSet<_>>();
    let backend_dir = PathBuf::from(env!("CARGO_MANIFEST_DIR"));
    let root_dir = backend_dir.parent().unwrap_or(&backend_dir);

    load_env_files(
        [backend_dir.join(".env"), root_dir.join(".env")],
        &original_env,
        |key, value| env::set_var(key, value),
    );
}

fn load_env_files(
    paths: impl IntoIterator<Item = impl AsRef<Path>>,
    original_env: &HashSet<String>,
    mut set_env: impl FnMut(String, String),
) {
    for path in paths {
        let path = path.as_ref();
        if !path.exists() {
            continue;
        }
        let Ok(iter) = dotenvy::from_path_iter(path) else {
            continue;
        };
        for item in iter.flatten() {
            let (key, value) = item;
            if !original_env.contains(&key) {
                set_env(key, value);
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::collections::HashMap;
    use std::fs;
    use std::time::{SystemTime, UNIX_EPOCH};

    #[test]
    fn env_stack_loads_backend_then_root_without_overwriting_original_env() {
        let temp_dir = env::temp_dir().join(format!(
            "atlas-env-stack-{}",
            SystemTime::now()
                .duration_since(UNIX_EPOCH)
                .expect("system clock before unix epoch")
                .as_nanos()
        ));
        let backend_dir = temp_dir.join("backend");
        fs::create_dir_all(&backend_dir).expect("create temp backend dir");

        let backend_env = backend_dir.join(".env");
        let root_env = temp_dir.join(".env");
        fs::write(
            &backend_env,
            "FROM_BACKEND=backend\nSHARED=root-should-win\nREAL_OS=backend-ignored\n",
        )
        .expect("write backend env");
        fs::write(
            &root_env,
            "FROM_ROOT=root\nSHARED=root\nREAL_OS=root-ignored\n",
        )
        .expect("write root env");

        let original_env = HashSet::from(["REAL_OS".to_string()]);
        let mut loaded = HashMap::new();
        load_env_files([backend_env, root_env], &original_env, |key, value| {
            loaded.insert(key, value);
        });

        assert_eq!(loaded.get("FROM_BACKEND"), Some(&"backend".to_string()));
        assert_eq!(loaded.get("FROM_ROOT"), Some(&"root".to_string()));
        assert_eq!(loaded.get("SHARED"), Some(&"root".to_string()));
        assert_eq!(loaded.get("REAL_OS"), None);

        fs::remove_dir_all(temp_dir).expect("remove temp env stack dir");
    }
}
