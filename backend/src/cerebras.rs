//! Internal OpenAI-compatible LLM client — server-side agent calls.
//!
//! Cerebras remains the default provider, but local testing can target LM Studio
//! by selecting `ATLAS_LLM_PROVIDER=lmstudio`. `ATLAS_LLM_PROVIDER=parallel`
//! sends each LLM turn to both providers and uses `ATLAS_LLM_PRIMARY` as the
//! authoritative response source.
//!
//! Rules (verified against Cerebras + the frontend):
//!   * `reasoning_effort` is ALWAYS `"none"` (reasoning is incompatible with
//!     json_schema on Cerebras).
//!   * `response_format` (json_schema) and `tools` are NEVER sent in the same
//!     request. The ReAct loop gathers with tools, then concludes with a schema.
//!
//! The meter is updated after every call (informational only — never throttles).

use std::sync::atomic::{AtomicBool, Ordering};
use std::time::Instant;

use serde_json::{json, Value};

use crate::config::LlmTarget;
use crate::state::{record_provider_error, record_provider_success, SharedState};

/// Guards the background comparison target call in `parallel` mode so a slow
/// provider (e.g. LM Studio at ~30 s/call) cannot pile up unbounded background
/// tasks while the fast primary fires repeatedly. Only one comparison call in
/// flight.
static COMPARISON_INFLIGHT: AtomicBool = AtomicBool::new(false);

const PARALLEL_COMPARISON_FAILURE_MESSAGE: &str =
    "parallel comparison LLM call failed; primary response was not blocked";

/// Result of a single OpenAI-compatible LLM call.
#[derive(Default, Clone)]
pub struct CallResult {
    /// The assistant `message` object verbatim (content + any tool_calls).
    pub message: Value,
    /// `content` string of the assistant message (may be empty when tool-calling).
    pub content: String,
    /// Wall-clock latency of this call, milliseconds.
    pub ms: u64,
    /// Tokens-per-second from provider timing metadata, when available.
    pub tps: Option<u64>,
}

/// A strict json_schema response_format payload.
pub struct Schema {
    pub name: &'static str,
    pub schema: Value,
}

fn build_body(
    target: &LlmTarget,
    messages: &Value,
    max_tokens: u32,
    tools: Option<&Value>,
    schema: Option<&Schema>,
) -> Value {
    let mut body = json!({
        "model": target.model,
        "max_tokens": max_tokens,
        "messages": messages,
    });
    if target.supports_reasoning_effort {
        // Cerebras-specific: reasoning is incompatible with json_schema, so keep it off.
        body["reasoning_effort"] = json!("none");
    }

    if let Some(t) = tools {
        body["tools"] = t.clone();
        body["tool_choice"] = json!("auto");
    }
    if let Some(s) = schema {
        body["response_format"] = json!({
            "type": "json_schema",
            "json_schema": { "name": s.name, "strict": true, "schema": s.schema }
        });
    }
    body
}

async fn call_target(
    state: &SharedState,
    target: LlmTarget,
    messages: &Value,
    max_tokens: u32,
    tools: Option<&Value>,
    schema: Option<&Schema>,
) -> anyhow::Result<CallResult> {
    let body = build_body(&target, messages, max_tokens, tools, schema);

    // Record the request for the read-only meter. Never blocks/throttles.
    state.usage.note_request().await;

    let t0 = Instant::now();
    let mut request = state
        .http
        .post(&target.url)
        .header(reqwest::header::CONTENT_TYPE, "application/json")
        .json(&body);
    if let Some(api_key) = target.api_key.as_ref() {
        request = request.header(reqwest::header::AUTHORIZATION, format!("Bearer {api_key}"));
    }
    let resp = match request.send().await {
        Ok(resp) => resp,
        Err(err) => {
            let ms = t0.elapsed().as_millis() as u64;
            record_provider_error(state, target.name, ms, err.to_string()).await;
            return Err(err.into());
        }
    };

    let status = resp.status();
    let v: Value = resp.json().await?;
    let ms = t0.elapsed().as_millis() as u64;

    if !status.is_success() {
        let detail = v
            .get("error")
            .and_then(|e| e.get("message"))
            .and_then(|m| m.as_str())
            .unwrap_or("unknown error");
        record_provider_error(state, target.name, ms, detail.to_string()).await;
        anyhow::bail!("{} returned {status}: {detail}", target.name);
    }

    let usage = v.get("usage").cloned().unwrap_or(Value::Null);
    let total_tokens = usage
        .get("total_tokens")
        .and_then(|t| t.as_u64())
        .unwrap_or(0);

    // Best-effort throughput (tokens/sec) from provider timing metadata.
    let completion_tokens = usage.get("completion_tokens").and_then(|c| c.as_f64());
    let tps = {
        let ct = v
            .get("time_info")
            .and_then(|t| t.get("completion_time"))
            .and_then(|c| c.as_f64());
        match (ct, completion_tokens) {
            (Some(ct), Some(comp)) if ct > 0.0 => Some((comp / ct).round() as u64),
            (_, Some(comp)) if ms > 0 => Some((comp / (ms as f64 / 1000.0)).round() as u64),
            _ => None,
        }
    };

    let message = v
        .get("choices")
        .and_then(|c| c.as_array())
        .and_then(|a| a.first())
        .and_then(|c| c.get("message"))
        .cloned()
        .unwrap_or(Value::Null);
    let content = message
        .get("content")
        .and_then(|c| c.as_str())
        .unwrap_or("")
        .to_string();

    // Meter: record tokens, then broadcast a `meter` event to the SSE clients.
    state.usage.record_tokens(total_tokens).await;
    record_provider_success(state, target.name, ms, tps, total_tokens).await;
    crate::swarm::broadcast_meter(state).await;

    Ok(CallResult {
        message,
        content,
        ms,
        tps,
    })
}

/// One raw OpenAI-compatible LLM call. `tools` and `schema` are mutually
/// exclusive — callers must not pass both (the ReAct loop enforces this).
async fn call(
    state: &SharedState,
    messages: &Value,
    max_tokens: u32,
    tools: Option<&Value>,
    schema: Option<&Schema>,
) -> anyhow::Result<CallResult> {
    if !state.config.llm_configured() {
        anyhow::bail!(
            "{} LLM backend is not configured",
            state.config.llm_provider_name()
        );
    }

    let targets = state.config.active_targets();
    match targets.as_slice() {
        [target] => call_target(state, target.clone(), messages, max_tokens, tools, schema).await,
        [first, second] => {
            // Identify the configured PRIMARY (its result is what the swarm uses)
            // vs the comparison target (background telemetry only).
            let primary_backend = state.config.primary_backend();
            let (primary_target, comparison_target) = if first.backend == primary_backend {
                (first.clone(), second.clone())
            } else {
                (second.clone(), first.clone())
            };

            // Fire the comparison target in the background ONLY to keep provider
            // comparison telemetry fresh. We NEVER await it, so a slow provider
            // (LM Studio at ~30 s/call) can't bottleneck the swarm. Skip if one
            // is already in flight so slow calls don't pile up.
            if COMPARISON_INFLIGHT
                .compare_exchange(false, true, Ordering::AcqRel, Ordering::Acquire)
                .is_ok()
            {
                let primary_name = primary_target.name;
                let comparison_name = comparison_target.name;
                let bg_state = state.clone();
                let bg_messages = messages.clone();
                let bg_tools = tools.cloned();
                let bg_schema = schema.map(|s| Schema {
                    name: s.name,
                    schema: s.schema.clone(),
                });
                tokio::spawn(async move {
                    // call_target records this provider's own stats on completion.
                    if let Err(err) = call_target(
                        &bg_state,
                        comparison_target,
                        &bg_messages,
                        max_tokens,
                        bg_tools.as_ref(),
                        bg_schema.as_ref(),
                    )
                    .await
                    {
                        tracing::warn!(
                            primary = primary_name,
                            comparison = comparison_name,
                            error = %err,
                            PARALLEL_COMPARISON_FAILURE_MESSAGE
                        );
                    }
                    COMPARISON_INFLIGHT.store(false, Ordering::Release);
                });
            } else {
                tracing::debug!(
                    primary = primary_target.name,
                    comparison = comparison_target.name,
                    "parallel comparison already running; primary response continues immediately"
                );
            }

            // Return the PRIMARY result the instant it lands (Cerebras speed).
            call_target(state, primary_target, messages, max_tokens, tools, schema).await
        }
        _ => anyhow::bail!("no LLM targets configured"),
    }
}

/// A single structured (json_schema, NO tools) call. Returns the parsed JSON
/// object plus timing metadata.
pub async fn structured(
    state: &SharedState,
    messages: Value,
    schema: &Schema,
    max_tokens: u32,
) -> anyhow::Result<(Value, u64, Option<u64>)> {
    let res = call(state, &messages, max_tokens, None, Some(schema)).await?;
    let parsed: Value = serde_json::from_str(&res.content)
        .map_err(|e| anyhow::anyhow!("agent did not return valid JSON: {e}"))?;
    Ok((parsed, res.ms, res.tps))
}

/// The verified ReAct tool loop:
///   1. Call the configured LLM target(s) WITH tools (no schema). If the
///      authoritative response returns tool_calls, execute
///      the REAL tools, append role:"tool" results, and loop (max `max_rounds`).
///   2. Then one final call WITH the json_schema response_format (NO tools) to
///      produce the structured output.
///
/// `run_tool(name, args)` executes a real server-side tool and returns JSON.
pub async fn react<F, Fut>(
    state: &SharedState,
    system: &str,
    user: &str,
    tools: &Value,
    schema: &Schema,
    max_tokens: u32,
    max_rounds: usize,
    mut run_tool: F,
) -> anyhow::Result<(Value, u64, Option<u64>)>
where
    F: FnMut(String, Value) -> Fut,
    Fut: std::future::Future<Output = Value>,
{
    let mut messages = json!([
        { "role": "system", "content": system },
        { "role": "user", "content": user },
    ]);
    let arr = messages
        .as_array_mut()
        .expect("messages is an array we just built");

    let mut total_ms: u64 = 0;
    let mut last_tps: Option<u64> = None;

    for _ in 0..max_rounds {
        let res = call(state, &Value::Array(arr.clone()), 220, Some(tools), None).await?;
        total_ms += res.ms;
        if res.tps.is_some() {
            last_tps = res.tps;
        }

        let tool_calls = res
            .message
            .get("tool_calls")
            .and_then(|t| t.as_array())
            .cloned();

        match tool_calls {
            Some(calls) if !calls.is_empty() => {
                // Echo the assistant turn (with its tool_calls) into the history.
                arr.push(res.message.clone());
                for tc in &calls {
                    let name = tc
                        .get("function")
                        .and_then(|f| f.get("name"))
                        .and_then(|n| n.as_str())
                        .unwrap_or("")
                        .to_string();
                    let args: Value = tc
                        .get("function")
                        .and_then(|f| f.get("arguments"))
                        .and_then(|a| a.as_str())
                        .and_then(|s| serde_json::from_str(s).ok())
                        .unwrap_or_else(|| json!({}));
                    let id = tc.get("id").and_then(|i| i.as_str()).unwrap_or("");

                    let result = run_tool(name.clone(), args).await;
                    let mut content = result.to_string();
                    content.truncate(3500);
                    arr.push(json!({
                        "role": "tool",
                        "tool_call_id": id,
                        "content": content,
                    }));
                }
            }
            _ => {
                // No tool calls — record the assistant turn and break to conclude.
                arr.push(json!({
                    "role": "assistant",
                    "content": res.content,
                }));
                break;
            }
        }
    }

    // Conclude in strict JSON (NO tools alongside the schema).
    arr.push(json!({
        "role": "user",
        "content": "Using the tool results above, output your final structured assessment now.",
    }));
    let (parsed, ms, tps) =
        structured(state, Value::Array(arr.clone()), schema, max_tokens).await?;
    total_ms += ms;
    if tps.is_some() {
        last_tps = tps;
    }
    Ok((parsed, total_ms, last_tps))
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
            "usage": { "total_tokens": 5, "completion_tokens": 1 }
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

    #[test]
    fn parallel_internal_client_uses_comparison_wording() {
        let source = include_str!("cerebras.rs");

        assert!(source.contains("comparison"));
        assert!(!source.contains(concat!("sec", "ondary")));
    }

    #[tokio::test(flavor = "multi_thread", worker_threads = 2)]
    async fn structured_returns_cerebras_primary_without_waiting_for_lmstudio_comparison() {
        COMPARISON_INFLIGHT.store(false, Ordering::Release);
        let (cerebras_url, cerebras_hits) =
            spawn_chat_server(Duration::ZERO, chat_response(r#"{"ok":true}"#));
        let (lmstudio_url, lmstudio_hits) = spawn_chat_server(
            Duration::from_millis(1_000),
            chat_response(r#"{"ok":false}"#),
        );
        let state = Arc::new(AppState::new(
            parallel_config(cerebras_url, lmstudio_url),
            reqwest::Client::new(),
        ));
        let schema = Schema {
            name: "test_result",
            schema: serde_json::json!({
                "type": "object",
                "properties": { "ok": { "type": "boolean" } },
                "required": ["ok"],
                "additionalProperties": false
            }),
        };
        let messages = serde_json::json!([{ "role": "user", "content": "hello" }]);

        let started = Instant::now();
        let (parsed, _, _) = structured(&state, messages, &schema, 16)
            .await
            .expect("structured primary result");
        let elapsed = started.elapsed();

        assert_eq!(parsed["ok"], true);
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
        COMPARISON_INFLIGHT.store(false, Ordering::Release);
    }
}
