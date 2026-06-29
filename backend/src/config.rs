//! Runtime configuration, read exclusively from environment variables.
//!
//! SECURITY: No API key is ever hardcoded. `CEREBRAS_API_KEY` (and `NASA_KEY`)
//! are read from the process environment at startup and never leave the server.

use std::env;

/// Concrete LLM backend. Both providers use OpenAI-compatible chat completions.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum LlmBackend {
    Cerebras,
    LmStudio,
}

/// Runtime LLM mode. `Parallel` sends each LLM turn to both configured backends.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum LlmMode {
    Cerebras,
    LmStudio,
    Parallel,
}

/// Fully-resolved OpenAI-compatible chat completions target.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct LlmTarget {
    pub backend: LlmBackend,
    pub name: &'static str,
    pub model: String,
    pub url: String,
    pub api_key: Option<String>,
    pub supports_reasoning_effort: bool,
}

/// All tunable settings for the backend. Cloned cheaply into shared state.
#[derive(Clone, Debug)]
pub struct Config {
    /// Which OpenAI-compatible backend mode powers the server-side agent harness.
    pub llm_mode: LlmMode,
    /// Response source in `parallel` mode. Both are still called.
    pub llm_primary: LlmBackend,
    /// Cerebras API key. `None` disables Cerebras-backed calls.
    pub cerebras_api_key: Option<String>,
    /// Optional LM Studio API token. LM Studio does not require auth by default.
    pub lmstudio_api_key: Option<String>,
    /// Model name injected into every `/api/agent` request.
    pub cerebras_model: String,
    /// Cerebras Chat Completions endpoint.
    pub cerebras_url: String,
    /// Local LM Studio model id.
    pub lmstudio_model: String,
    /// LM Studio OpenAI-compatible Chat Completions endpoint.
    pub lmstudio_url: String,
    /// NASA NeoWs key (defaults to the public, rate-limited `DEMO_KEY`).
    pub nasa_key: String,
    /// TCP port to bind.
    pub port: u16,
    /// Directory containing `atlas.html`, resolved relative to the working dir.
    pub atlas_dir: String,
}

impl Config {
    /// Build configuration from the environment, applying documented defaults.
    pub fn from_env() -> Self {
        Self::from_lookup(|name| env::var(name).ok())
    }

    fn from_lookup(mut get: impl FnMut(&str) -> Option<String>) -> Self {
        let provider_raw = get("ATLAS_LLM_PROVIDER")
            .or_else(|| get("LLM_PROVIDER"))
            .unwrap_or_else(|| "cerebras".to_string());
        let llm_mode = match provider_raw.trim().to_ascii_lowercase().as_str() {
            "lmstudio" | "lm-studio" | "local" => LlmMode::LmStudio,
            "parallel" | "both" | "dual" => LlmMode::Parallel,
            _ => LlmMode::Cerebras,
        };
        let primary_raw = get("ATLAS_LLM_PRIMARY")
            .or_else(|| get("LLM_PRIMARY"))
            .unwrap_or_else(|| "cerebras".to_string());
        let llm_primary = match primary_raw.trim().to_ascii_lowercase().as_str() {
            "lmstudio" | "lm-studio" | "local" => LlmBackend::LmStudio,
            _ => LlmBackend::Cerebras,
        };

        let cerebras_api_key = get("CEREBRAS_API_KEY").filter(|k| !k.trim().is_empty());
        let lmstudio_api_key = get("LMSTUDIO_API_KEY")
            .or_else(|| get("LM_STUDIO_API_KEY"))
            .filter(|k| !k.trim().is_empty());

        let cerebras_model = get("CEREBRAS_MODEL").unwrap_or_else(|| "gemma-4-31b".to_string());

        let cerebras_url = get("CEREBRAS_URL")
            .unwrap_or_else(|| "https://api.cerebras.ai/v1/chat/completions".to_string());

        let lmstudio_model =
            get("LMSTUDIO_MODEL").unwrap_or_else(|| "gemma-4-31b-it-mlx".to_string());

        let lmstudio_url = get("LMSTUDIO_URL").unwrap_or_else(|| {
            let base = get("LMSTUDIO_BASE_URL")
                .or_else(|| get("LM_STUDIO_BASE_URL"))
                .unwrap_or_else(|| "http://localhost:1234/v1".to_string());
            chat_completions_url(&base)
        });

        let nasa_key = get("NASA_KEY").unwrap_or_else(|| "DEMO_KEY".to_string());

        let port = get("PORT")
            .and_then(|p| p.parse::<u16>().ok())
            .unwrap_or(8000);

        let atlas_dir = get("ATLAS_DIR").unwrap_or_else(|| "atlas".to_string());

        Self {
            llm_mode,
            llm_primary,
            cerebras_api_key,
            lmstudio_api_key,
            cerebras_model,
            cerebras_url,
            lmstudio_model,
            lmstudio_url,
            nasa_key,
            port,
            atlas_dir,
        }
    }

    /// Backwards-compatible literal Cerebras-key flag surfaced via `/healthz`.
    pub fn cerebras_key_present(&self) -> bool {
        self.cerebras_configured()
    }

    pub fn cerebras_configured(&self) -> bool {
        self.cerebras_api_key.is_some()
    }

    pub fn lmstudio_configured(&self) -> bool {
        true
    }

    /// Whether the selected LLM mode is usable from configuration alone.
    pub fn llm_configured(&self) -> bool {
        match self.llm_mode {
            LlmMode::Cerebras => self.cerebras_configured(),
            LlmMode::LmStudio => self.lmstudio_configured(),
            LlmMode::Parallel => self.cerebras_configured() && self.lmstudio_configured(),
        }
    }

    pub fn llm_provider_name(&self) -> &'static str {
        match self.llm_mode {
            LlmMode::Cerebras => "cerebras",
            LlmMode::LmStudio => "lmstudio",
            LlmMode::Parallel => "parallel",
        }
    }

    pub fn primary_backend_name(&self) -> &'static str {
        self.backend_name(self.primary_backend())
    }

    pub fn backend_name(&self, backend: LlmBackend) -> &'static str {
        match backend {
            LlmBackend::Cerebras => "cerebras",
            LlmBackend::LmStudio => "lmstudio",
        }
    }

    pub fn primary_backend(&self) -> LlmBackend {
        match self.llm_mode {
            LlmMode::Cerebras => LlmBackend::Cerebras,
            LlmMode::LmStudio => LlmBackend::LmStudio,
            LlmMode::Parallel => self.llm_primary,
        }
    }

    pub fn active_targets(&self) -> Vec<LlmTarget> {
        match self.llm_mode {
            LlmMode::Cerebras => vec![self.target(LlmBackend::Cerebras)],
            LlmMode::LmStudio => vec![self.target(LlmBackend::LmStudio)],
            LlmMode::Parallel => vec![
                self.target(LlmBackend::Cerebras),
                self.target(LlmBackend::LmStudio),
            ],
        }
    }

    pub fn target(&self, backend: LlmBackend) -> LlmTarget {
        match backend {
            LlmBackend::Cerebras => LlmTarget {
                backend,
                name: "cerebras",
                model: self.cerebras_model.clone(),
                url: self.cerebras_url.clone(),
                api_key: self.cerebras_api_key.clone(),
                supports_reasoning_effort: true,
            },
            LlmBackend::LmStudio => LlmTarget {
                backend,
                name: "lmstudio",
                model: self.lmstudio_model.clone(),
                url: self.lmstudio_url.clone(),
                api_key: self.lmstudio_api_key.clone(),
                supports_reasoning_effort: false,
            },
        }
    }

    /// Primary model used for status output and legacy code paths.
    pub fn llm_model(&self) -> &str {
        match self.primary_backend() {
            LlmBackend::Cerebras => &self.cerebras_model,
            LlmBackend::LmStudio => &self.lmstudio_model,
        }
    }

    /// Primary URL used for status output and legacy code paths.
    pub fn llm_url(&self) -> &str {
        match self.primary_backend() {
            LlmBackend::Cerebras => &self.cerebras_url,
            LlmBackend::LmStudio => &self.lmstudio_url,
        }
    }
}

fn chat_completions_url(input: &str) -> String {
    let trimmed = input.trim().trim_end_matches('/');
    if trimmed.ends_with("/chat/completions") {
        return trimmed.to_string();
    }
    if trimmed.ends_with("/v1") {
        return format!("{trimmed}/chat/completions");
    }
    format!("{trimmed}/v1/chat/completions")
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn lmstudio_provider_defaults_to_local_openai_compatible_endpoint() {
        let config = Config::from_lookup(|name| match name {
            "ATLAS_LLM_PROVIDER" => Some("lmstudio".to_string()),
            _ => None,
        });

        assert_eq!(config.llm_mode, LlmMode::LmStudio);
        assert!(config.llm_configured());
        assert_eq!(config.llm_model(), "gemma-4-31b-it-mlx");
        assert_eq!(
            config.llm_url(),
            "http://localhost:1234/v1/chat/completions"
        );
        let target = config.target(LlmBackend::LmStudio);
        assert_eq!(target.api_key, None);
        assert!(!target.supports_reasoning_effort);
    }

    #[test]
    fn lmstudio_base_url_derives_chat_completions_endpoint() {
        let config = Config::from_lookup(|name| match name {
            "ATLAS_LLM_PROVIDER" => Some("lmstudio".to_string()),
            "LMSTUDIO_BASE_URL" => Some("http://192.168.8.82:1234/v1".to_string()),
            _ => None,
        });

        assert_eq!(
            config.llm_url(),
            "http://192.168.8.82:1234/v1/chat/completions"
        );
    }

    #[test]
    fn lmstudio_alias_base_url_derives_chat_completions_endpoint() {
        let config = Config::from_lookup(|name| match name {
            "ATLAS_LLM_PROVIDER" => Some("lmstudio".to_string()),
            "LM_STUDIO_BASE_URL" => Some("http://192.168.8.82:1234".to_string()),
            _ => None,
        });

        assert_eq!(
            config.llm_url(),
            "http://192.168.8.82:1234/v1/chat/completions"
        );
    }

    #[test]
    fn lmstudio_url_overrides_base_url_when_present() {
        let config = Config::from_lookup(|name| match name {
            "ATLAS_LLM_PROVIDER" => Some("lmstudio".to_string()),
            "LMSTUDIO_URL" => Some("http://configured:1234/v1/chat/completions".to_string()),
            "LMSTUDIO_BASE_URL" => Some("http://ignored:1234/v1".to_string()),
            _ => None,
        });

        assert_eq!(
            config.llm_url(),
            "http://configured:1234/v1/chat/completions"
        );
    }

    #[test]
    fn cerebras_provider_requires_api_key() {
        let missing = Config::from_lookup(|_| None);
        assert_eq!(missing.llm_mode, LlmMode::Cerebras);
        assert!(!missing.cerebras_key_present());
        assert!(!missing.llm_configured());

        let configured = Config::from_lookup(|name| match name {
            "CEREBRAS_API_KEY" => Some("secret".to_string()),
            _ => None,
        });
        assert!(configured.cerebras_key_present());
        assert!(configured.llm_configured());
    }

    #[test]
    fn parallel_provider_keeps_cerebras_and_lmstudio_targets() {
        let config = Config::from_lookup(|name| match name {
            "ATLAS_LLM_PROVIDER" => Some("parallel".to_string()),
            "ATLAS_LLM_PRIMARY" => Some("lmstudio".to_string()),
            "CEREBRAS_API_KEY" => Some("secret".to_string()),
            _ => None,
        });

        assert_eq!(config.llm_mode, LlmMode::Parallel);
        assert_eq!(config.primary_backend(), LlmBackend::LmStudio);
        assert_eq!(config.llm_provider_name(), "parallel");
        assert_eq!(config.primary_backend_name(), "lmstudio");
        assert_eq!(config.active_targets().len(), 2);
        assert!(config.cerebras_key_present());
        assert!(config.llm_configured());
    }

    #[test]
    fn parallel_provider_requires_cerebras_key_for_both_mode() {
        let config = Config::from_lookup(|name| match name {
            "ATLAS_LLM_PROVIDER" => Some("both".to_string()),
            _ => None,
        });

        assert_eq!(config.llm_mode, LlmMode::Parallel);
        assert!(!config.cerebras_key_present());
        assert!(!config.llm_configured());
    }
}
