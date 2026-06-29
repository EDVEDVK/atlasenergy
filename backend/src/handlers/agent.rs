//! `POST /api/agent` — key-injection OpenAI-compatible LLM proxy.
//!
//! SECURITY: this is the whole reason the backend exists. The Cerebras API key
//! and optional LM Studio token live ONLY in the server process environment and
//! are attached here as Bearer tokens. The browser never sees them.
//!
//! NON-BLOCKING: per the deployment model the browser controls spend via a
//! START/STOP control, so this handler forwards every request IMMEDIATELY. There
//! is no throttling, queueing, or rejection on rate grounds. We only *observe*
//! usage (for `/healthz`/logs) and pass through upstream `x-ratelimit-*`
//! response headers so the frontend can display real limits without us enforcing
//! anything.

use std::sync::atomic::{AtomicBool, Ordering};
use std::time::Instant;

use axum::{
    body::Body,
    extract::State,
    http::{header, HeaderName, StatusCode},
    response::{IntoResponse, Response},
    Json,
};
use serde_json::{json, Value};

use crate::config::LlmTarget;
use crate::state::{record_provider_error, record_provider_success, SharedState};

static AGENT_COMPARISON_INFLIGHT: AtomicBool = AtomicBool::new(false);
const PARALLEL_COMPARISON_FAILURE_MESSAGE: &str =
    "parallel comparison LLM call failed; primary response was not blocked";

struct UpstreamResponse {
    status: StatusCode,
    headers: Vec<(HeaderName, String)>,
    bytes: Vec<u8>,
}

struct ParallelTargets {
    primary: LlmTarget,
    comparison: LlmTarget,
}

fn split_primary_and_comparison(
    primary_backend: crate::config::LlmBackend,
    first: &LlmTarget,
    second: &LlmTarget,
) -> ParallelTargets {
    if first.backend == primary_backend {
        ParallelTargets {
            primary: first.clone(),
            comparison: second.clone(),
        }
    } else {
        ParallelTargets {
            primary: second.clone(),
            comparison: first.clone(),
        }
    }
}

fn spawn_comparison_request(
    state: SharedState,
    comparison: LlmTarget,
    primary_name: &'static str,
    body: Value,
) {
    if AGENT_COMPARISON_INFLIGHT
        .compare_exchange(false, true, Ordering::AcqRel, Ordering::Acquire)
        .is_err()
    {
        tracing::debug!(
            primary = primary_name,
            comparison = comparison.name,
            "parallel comparison already running; primary response continues immediately"
        );
        return;
    }

    tokio::spawn(async move {
        let comparison_name = comparison.name;
        if let Err(err) = forward_to_target(&state, comparison, &body).await {
            tracing::warn!(
                primary = primary_name,
                comparison = comparison_name,
                error = %err,
                PARALLEL_COMPARISON_FAILURE_MESSAGE
            );
        }
        AGENT_COMPARISON_INFLIGHT.store(false, Ordering::Release);
    });
}

/// Build a JSON error response with a given status code.
fn err(status: StatusCode, message: &str) -> Response {
    (status, Json(json!({ "error": message }))).into_response()
}

async fn forward_to_target(
    state: &SharedState,
    target: LlmTarget,
    body: &Value,
) -> Result<UpstreamResponse, String> {
    let mut outbound = body.clone();
    let Some(obj) = outbound.as_object_mut() else {
        return Err("request body must be a JSON object".to_string());
    };
    obj.insert("model".to_string(), Value::String(target.model.clone()));
    if !target.supports_reasoning_effort {
        obj.remove("reasoning_effort");
    }

    state.usage.note_request().await;

    let t0 = Instant::now();
    let mut request = state
        .http
        .post(&target.url)
        .header(header::CONTENT_TYPE, "application/json")
        .json(&outbound);
    if let Some(api_key) = target.api_key.as_ref() {
        request = request.header(header::AUTHORIZATION, format!("Bearer {api_key}"));
    }

    let resp = request.send().await.map_err(|e| {
        let ms = t0.elapsed().as_millis() as u64;
        let state = state.clone();
        let provider = target.name;
        let msg = e.to_string();
        tokio::spawn(async move {
            record_provider_error(&state, provider, ms, msg).await;
        });
        format!("upstream request to {} failed: {e}", target.name)
    })?;
    let status = resp.status();

    // Capture upstream rate-limit headers so the browser can DISPLAY real usage.
    // We do not act on them — purely informational pass-through.
    let mut passthrough_headers: Vec<(HeaderName, String)> = Vec::new();
    for (name, value) in resp.headers().iter() {
        let n = name.as_str();
        if n.starts_with("x-ratelimit") || n == "retry-after" {
            if let Ok(v) = value.to_str() {
                passthrough_headers.push((name.clone(), v.to_string()));
            }
        }
    }

    let bytes = resp
        .bytes()
        .await
        .map_err(|e| format!("failed reading {} response: {e}", target.name))?
        .to_vec();
    let ms = t0.elapsed().as_millis() as u64;

    // Best-effort: record actual `usage.total_tokens` for the display meter.
    if let Ok(v) = serde_json::from_slice::<Value>(&bytes) {
        let total = v
            .get("usage")
            .and_then(|u| u.get("total_tokens"))
            .and_then(|t| t.as_u64())
            .unwrap_or(0);
        if total > 0 {
            state.usage.record_tokens(total).await;
        }
        let completion_tokens = v
            .get("usage")
            .and_then(|u| u.get("completion_tokens"))
            .and_then(|t| t.as_f64());
        let tps = {
            let completion_time = v
                .get("time_info")
                .and_then(|t| t.get("completion_time"))
                .and_then(|t| t.as_f64());
            match (completion_time, completion_tokens) {
                (Some(seconds), Some(tokens)) if seconds > 0.0 => {
                    Some((tokens / seconds).round() as u64)
                }
                (_, Some(tokens)) if ms > 0 => Some((tokens / (ms as f64 / 1000.0)).round() as u64),
                _ => None,
            }
        };
        if status.is_success() {
            record_provider_success(state, target.name, ms, tps, total).await;
        } else {
            let detail = v
                .get("error")
                .and_then(|e| e.get("message"))
                .and_then(|m| m.as_str())
                .unwrap_or("upstream returned non-success status")
                .to_string();
            record_provider_error(state, target.name, ms, detail).await;
        }
    }

    Ok(UpstreamResponse {
        status,
        headers: passthrough_headers,
        bytes,
    })
}

fn upstream_response(upstream: UpstreamResponse) -> Response {
    let mut response = Response::builder()
        .status(upstream.status)
        .header(header::CONTENT_TYPE, "application/json");
    for (name, value) in upstream.headers {
        response = response.header(name, value);
    }
    response
        .body(Body::from(upstream.bytes))
        .unwrap_or_else(|_| {
            err(
                StatusCode::INTERNAL_SERVER_ERROR,
                "failed to build response",
            )
        })
}

/// Handle `POST /api/agent`.
///
/// `body` is a partial Chat Completions request (at least `messages`,
/// optionally `max_tokens`, `reasoning_effort`, `response_format`). It contains
/// NO `model` and NO auth — we inject both here.
pub async fn agent(State(state): State<SharedState>, Json(body): Json<Value>) -> Response {
    // 1. Refuse if the selected mode is not configured.
    if !state.config.llm_configured() {
        return err(
            StatusCode::SERVICE_UNAVAILABLE,
            "selected LLM mode is not configured on the server; /api/agent is disabled.",
        );
    }

    if !body.is_object() {
        return err(
            StatusCode::BAD_REQUEST,
            "request body must be a JSON object (a partial Chat Completions request).",
        );
    }

    // 2. Forward immediately. In parallel mode the configured primary response
    // is the only response path. The comparison provider is fired in the
    // background for telemetry and never delays the primary.
    let targets = state.config.active_targets();
    match targets.as_slice() {
        [target] => match forward_to_target(&state, target.clone(), &body).await {
            Ok(upstream) => upstream_response(upstream),
            Err(e) => {
                tracing::warn!(error = %e, "upstream request failed");
                err(StatusCode::BAD_GATEWAY, &e)
            }
        },
        [first, second] => {
            let targets =
                split_primary_and_comparison(state.config.primary_backend(), first, second);
            spawn_comparison_request(
                state.clone(),
                targets.comparison,
                targets.primary.name,
                body.clone(),
            );

            match forward_to_target(&state, targets.primary.clone(), &body).await {
                Ok(upstream) => upstream_response(upstream),
                Err(e) => {
                    tracing::warn!(
                        primary = targets.primary.name,
                        error = %e,
                        "parallel primary LLM call failed"
                    );
                    err(StatusCode::BAD_GATEWAY, &e)
                }
            }
        }
        _ => err(StatusCode::SERVICE_UNAVAILABLE, "no LLM targets configured"),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::io::{Read, Write};
    use std::net::TcpListener;
    use std::sync::{mpsc, Arc};
    use std::time::Duration;

    use crate::config::{Config, LlmBackend, LlmMode};
    use crate::state::AppState;

    fn chat_response(content: &str) -> String {
        serde_json::json!({
            "choices": [{ "message": { "content": content } }],
            "usage": { "total_tokens": 3, "completion_tokens": 1 }
        })
        .to_string()
    }

    fn spawn_chat_server(delay: Duration, response_body: String) -> (String, mpsc::Receiver<()>) {
        let listener = TcpListener::bind("127.0.0.1:0").expect("bind test server");
        let addr = listener.local_addr().expect("test server addr");
        let (tx, rx) = mpsc::channel();

        std::thread::spawn(move || {
            let (mut stream, _) = listener.accept().expect("accept test request");
            let _ = tx.send(());
            let mut buf = [0_u8; 4096];
            let _ = stream.read(&mut buf);
            std::thread::sleep(delay);
            let response = format!(
                "HTTP/1.1 200 OK\r\ncontent-type: application/json\r\ncontent-length: {}\r\nconnection: close\r\n\r\n{}",
                response_body.len(),
                response_body
            );
            stream
                .write_all(response.as_bytes())
                .expect("write test response");
        });

        (format!("http://{addr}/v1/chat/completions"), rx)
    }

    fn parallel_config(cerebras_url: String, lmstudio_url: String) -> Config {
        Config {
            llm_mode: LlmMode::Parallel,
            llm_primary: LlmBackend::Cerebras,
            cerebras_api_key: Some("test-cerebras-key".to_string()),
            lmstudio_api_key: None,
            cerebras_model: "cerebras-test-model".to_string(),
            cerebras_url,
            lmstudio_model: "lmstudio-test-model".to_string(),
            lmstudio_url,
            nasa_key: "DEMO_KEY".to_string(),
            port: 0,
            atlas_dir: "atlas".to_string(),
        }
    }

    fn fake_target(backend: LlmBackend, name: &'static str) -> LlmTarget {
        LlmTarget {
            backend,
            name,
            model: format!("{name}-model"),
            url: format!("http://{name}.test/v1/chat/completions"),
            api_key: None,
            supports_reasoning_effort: backend == LlmBackend::Cerebras,
        }
    }

    #[test]
    fn parallel_target_split_labels_non_primary_as_comparison() {
        let cerebras = fake_target(LlmBackend::Cerebras, "cerebras");
        let lmstudio = fake_target(LlmBackend::LmStudio, "lmstudio");

        let targets = split_primary_and_comparison(LlmBackend::Cerebras, &cerebras, &lmstudio);

        assert_eq!(targets.primary.name, "cerebras");
        assert_eq!(targets.comparison.name, "lmstudio");
        assert!(!PARALLEL_COMPARISON_FAILURE_MESSAGE.contains(concat!("sec", "ondary")));
    }

    #[tokio::test(flavor = "multi_thread", worker_threads = 2)]
    async fn api_agent_returns_cerebras_primary_without_waiting_for_lmstudio_comparison() {
        AGENT_COMPARISON_INFLIGHT.store(false, Ordering::Release);
        let (cerebras_url, cerebras_hits) =
            spawn_chat_server(Duration::ZERO, chat_response("primary"));
        let (lmstudio_url, lmstudio_hits) =
            spawn_chat_server(Duration::from_millis(1_000), chat_response("comparison"));
        let state = Arc::new(AppState::new(
            parallel_config(cerebras_url, lmstudio_url),
            reqwest::Client::new(),
        ));

        let started = Instant::now();
        let response = agent(
            State(state),
            Json(serde_json::json!({
                "messages": [{ "role": "user", "content": "hello" }],
                "max_tokens": 16
            })),
        )
        .await;
        let elapsed = started.elapsed();

        assert_eq!(response.status(), StatusCode::OK);
        let bytes = axum::body::to_bytes(response.into_body(), usize::MAX)
            .await
            .expect("read response body");
        let body: Value = serde_json::from_slice(&bytes).expect("json response body");
        assert_eq!(body["choices"][0]["message"]["content"], "primary");
        assert!(
            elapsed < Duration::from_millis(700),
            "primary response waited {elapsed:?} for comparison target"
        );
        cerebras_hits
            .recv_timeout(Duration::from_millis(200))
            .expect("cerebras primary called");
        lmstudio_hits
            .recv_timeout(Duration::from_millis(700))
            .expect("lmstudio comparison called in background");
        tokio::time::sleep(Duration::from_millis(1_100)).await;
        AGENT_COMPARISON_INFLIGHT.store(false, Ordering::Release);
    }
}
