//! Configuration loading and engine construction.
//!
//! No endpoint URL or model name is hardcoded in Tsuzuri. All remote/local LLM
//! connection details come from a config file (`tsuzuri.toml` / `TSUZURI_CONFIG`)
//! or environment variables (`TSUZURI_ENDPOINT`, `TSUZURI_MODEL`, `TSUZURI_API_KEY`).
//! If either endpoint or model is omitted, [`build_engine`] logs a notice and
//! falls back to [`FixedDummyEngine`].

use std::env;
use std::fmt;
use std::fs;
use std::path::{Path, PathBuf};

use serde::{Deserialize, Serialize};
use thiserror::Error;
use tracing::{info, warn};

use crate::converter::{
    ConversionEngine, FixedDummyEngine, LocalLlamaEngine, OpenAiCompatibleConfig, PromptFormat,
};
use crate::learning::{default_learning_dict_path, LearningDictionary};
use crate::sidecar::SidecarConfig;
use crate::updater::UpdateConfig;

#[derive(Debug, Error)]
pub enum ConfigError {
    #[error("failed to read config file {path}: {source}")]
    Io {
        path: PathBuf,
        #[source]
        source: std::io::Error,
    },
    #[error("failed to parse TOML config {path}: {source}")]
    Parse {
        path: PathBuf,
        #[source]
        source: toml::de::Error,
    },
    #[error("failed to serialize TOML config: {0}")]
    Serialize(String),
}

/// Returns the default user-directory path for `tsuzuri.toml`
/// (matching [`default_learning_dict_path`]):
/// - Windows: `%APPDATA%\tsuzuri\tsuzuri.toml`
/// - Unix/Linux: `$XDG_CONFIG_HOME/tsuzuri/tsuzuri.toml` (fallback `$HOME/.config/tsuzuri/tsuzuri.toml`)
pub fn default_config_path() -> Option<PathBuf> {
    #[cfg(windows)]
    {
        if let Ok(appdata) = env::var("APPDATA") {
            if !appdata.trim().is_empty() {
                return Some(PathBuf::from(appdata).join("tsuzuri").join("tsuzuri.toml"));
            }
        }
        if let Ok(local) = env::var("LOCALAPPDATA") {
            if !local.trim().is_empty() {
                return Some(PathBuf::from(local).join("tsuzuri").join("tsuzuri.toml"));
            }
        }
        if let Ok(profile) = env::var("USERPROFILE") {
            if !profile.trim().is_empty() {
                return Some(PathBuf::from(profile).join(".tsuzuri").join("tsuzuri.toml"));
            }
        }
        None
    }

    #[cfg(not(windows))]
    {
        if let Ok(xdg) = env::var("XDG_CONFIG_HOME") {
            if !xdg.trim().is_empty() {
                return Some(PathBuf::from(xdg).join("tsuzuri").join("tsuzuri.toml"));
            }
        }
        if let Ok(home) = env::var("HOME") {
            if !home.trim().is_empty() {
                return Some(
                    PathBuf::from(home)
                        .join(".config")
                        .join("tsuzuri")
                        .join("tsuzuri.toml"),
                );
            }
        }
        None
    }
}

/// How `Enter` behaves while in the `Composing` (hiragana) phase.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, Default)]
#[serde(rename_all = "snake_case")]
pub enum EnterBehavior {
    /// Convert the composed hiragana via the active `ConversionEngine` and commit candidate 0.
    #[default]
    ConvertAndCommit,
    /// Commit the composed hiragana directly without invoking the conversion engine.
    CommitHiragana,
}

/// Top-level Tsuzuri configuration.
#[derive(Debug, Clone, Default, Serialize, Deserialize)]
#[serde(default)]
pub struct TsuzuriConfig {
    pub engine: EngineConfig,
    pub input: InputConfig,
    pub learning: LearningConfig,
    pub sidecar: SidecarConfig,
    pub update: UpdateConfig,
    pub test: TestHookConfig,
}

/// Test-only Windows hook configuration (all disabled by default).
#[derive(Debug, Clone, Default, Serialize, Deserialize)]
#[serde(default)]
pub struct TestHookConfig {
    /// Accept external `LLKHF_INJECTED` keystrokes (self-emitted `SendInput` is still excluded).
    pub accept_injected: bool,
    /// Enable JSONL key sequence and `SendInput` trace output.
    pub trace_enabled: bool,
    /// Optional path for the JSONL trace log (defaults to stderr when `trace_enabled = true`).
    pub trace_log_path: Option<PathBuf>,
}

/// Learning dictionary configuration (SPEC.md §3.5).
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(default)]
pub struct LearningConfig {
    /// Enable recording and prioritizing committed `(romaji -> Japanese)` pairs.
    pub enabled: bool,
    /// Optional custom path for `learning.json` (defaults to OS user data directory).
    pub path: Option<PathBuf>,
}

impl Default for LearningConfig {
    fn default() -> Self {
        Self {
            enabled: true,
            path: None,
        }
    }
}

/// Conversion engine configuration. Endpoint and model intentionally default to `None`.
#[derive(Clone, Serialize, Deserialize)]
#[serde(default)]
pub struct EngineConfig {
    pub endpoint: Option<String>,
    pub model: Option<String>,
    pub api_key: Option<String>,
    pub timeout_ms: u64,
    pub temperature: f32,
    pub max_tokens: u32,
    pub prompt_format: PromptFormat,
    /// Whether to pass previously committed text (`left_context`, e.g. `\uEE02...`)
    /// to the conversion engine. Defaults to `false` because left-context-free
    /// fine-tuned models (`zenz-v3.2-small-tsuzuri-typo`) echo prior text when
    /// `\uEE02` is populated. Enable (`true`) only for models trained with left context.
    pub use_left_context: bool,
}

impl Default for EngineConfig {
    fn default() -> Self {
        Self {
            endpoint: None,
            model: None,
            api_key: None,
            timeout_ms: 5000,
            temperature: 0.0,
            max_tokens: 128,
            prompt_format: PromptFormat::Chat,
            use_left_context: false,
        }
    }
}

impl fmt::Debug for EngineConfig {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("EngineConfig")
            .field("endpoint", &self.endpoint)
            .field("model", &self.model)
            .field("api_key", &self.api_key.as_ref().map(|_| "[REDACTED]"))
            .field("timeout_ms", &self.timeout_ms)
            .field("temperature", &self.temperature)
            .field("max_tokens", &self.max_tokens)
            .field("prompt_format", &self.prompt_format)
            .field("use_left_context", &self.use_left_context)
            .finish()
    }
}

fn default_true() -> bool {
    true
}

/// Input/state-machine behavior configuration.
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(default)]
pub struct InputConfig {
    pub enter_behavior: EnterBehavior,
    pub max_candidates: usize,
    /// Whether to include direct ASCII / English word candidates in conversion
    /// (and prioritize dictionary English words). Defaults to `true`.
    #[serde(default = "default_true")]
    pub english_candidates: bool,
}

impl Default for InputConfig {
    fn default() -> Self {
        Self {
            enter_behavior: EnterBehavior::ConvertAndCommit,
            max_candidates: 5,
            english_candidates: true,
        }
    }
}

fn non_empty(opt: Option<String>) -> Option<String> {
    opt.and_then(|s| {
        let trimmed = s.trim();
        if trimmed.is_empty() {
            None
        } else {
            Some(trimmed.to_string())
        }
    })
}

impl TsuzuriConfig {
    /// Loads configuration from an optional file path (or `TSUZURI_CONFIG` / `./tsuzuri.toml`)
    /// and applies `TSUZURI_*` environment variable overrides.
    pub fn load(explicit_path: Option<&Path>) -> Result<Self, ConfigError> {
        let file_path = if let Some(p) = explicit_path {
            Some(p.to_path_buf())
        } else if let Ok(env_path) = env::var("TSUZURI_CONFIG") {
            let trimmed = env_path.trim();
            if trimmed.is_empty() {
                None
            } else {
                Some(PathBuf::from(trimmed))
            }
        } else {
            let local = PathBuf::from("tsuzuri.toml");
            if local.exists() {
                Some(local)
            } else {
                default_config_path().filter(|p| p.exists())
            }
        };

        let mut cfg = if let Some(path) = file_path {
            let raw = fs::read_to_string(&path).map_err(|source| ConfigError::Io {
                path: path.clone(),
                source,
            })?;
            toml::from_str::<TsuzuriConfig>(&raw).map_err(|source| ConfigError::Parse {
                path,
                source,
            })?
        } else {
            TsuzuriConfig::default()
        };

        cfg.apply_env_overrides();
        Ok(cfg)
    }

    /// Parses configuration directly from a TOML string (useful in tests).
    pub fn from_toml_str(raw: &str) -> Result<Self, toml::de::Error> {
        let mut cfg: TsuzuriConfig = toml::from_str(raw)?;
        cfg.engine.endpoint = non_empty(cfg.engine.endpoint);
        cfg.engine.model = non_empty(cfg.engine.model);
        cfg.engine.api_key = non_empty(cfg.engine.api_key);
        Ok(cfg)
    }

    /// Serializes this configuration into a human-readable TOML string.
    pub fn to_toml_string(&self) -> Result<String, ConfigError> {
        toml::to_string_pretty(self).map_err(|e| ConfigError::Serialize(e.to_string()))
    }

    /// Atomically saves this configuration to `path` (creating parent directories as needed).
    pub fn save_to_path(&self, path: &Path) -> Result<(), ConfigError> {
        if let Some(parent) = path.parent() {
            if !parent.as_os_str().is_empty() {
                fs::create_dir_all(parent).map_err(|source| ConfigError::Io {
                    path: parent.to_path_buf(),
                    source,
                })?;
            }
        }
        let body = self.to_toml_string()?;
        let tmp = path.with_extension("toml.tmp");
        fs::write(&tmp, body).map_err(|source| ConfigError::Io {
            path: tmp.clone(),
            source,
        })?;
        fs::rename(&tmp, path).map_err(|source| {
            let _ = fs::remove_file(&tmp);
            ConfigError::Io {
                path: path.to_path_buf(),
                source,
            }
        })?;
        Ok(())
    }

    fn apply_env_overrides(&mut self) {
        self.engine.endpoint = non_empty(self.engine.endpoint.take());
        self.engine.model = non_empty(self.engine.model.take());
        self.engine.api_key = non_empty(self.engine.api_key.take());

        if let Ok(v) = env::var("TSUZURI_ENDPOINT") {
            if let Some(clean) = non_empty(Some(v)) {
                self.engine.endpoint = Some(clean);
            }
        }
        if let Ok(v) = env::var("TSUZURI_MODEL") {
            if let Some(clean) = non_empty(Some(v)) {
                self.engine.model = Some(clean);
            }
        }
        if let Ok(v) = env::var("TSUZURI_API_KEY") {
            if let Some(clean) = non_empty(Some(v)) {
                self.engine.api_key = Some(clean);
            }
        }
        if let Ok(v) = env::var("TSUZURI_TIMEOUT_MS") {
            if let Ok(parsed) = v.trim().parse::<u64>() {
                self.engine.timeout_ms = parsed;
            }
        }
        if let Ok(v) = env::var("TSUZURI_TEMPERATURE") {
            if let Ok(parsed) = v.trim().parse::<f32>() {
                self.engine.temperature = parsed;
            }
        }
        if let Ok(v) = env::var("TSUZURI_MAX_TOKENS") {
            if let Ok(parsed) = v.trim().parse::<u32>() {
                self.engine.max_tokens = parsed;
            }
        }
        if let Ok(v) = env::var("TSUZURI_PROMPT_FORMAT") {
            match v.trim().to_ascii_lowercase().as_str() {
                "chat" => self.engine.prompt_format = PromptFormat::Chat,
                "jinen_zenz" | "jinen" | "zenz" => {
                    self.engine.prompt_format = PromptFormat::JinenZenz
                }
                _ => {}
            }
        }
        if let Ok(v) = env::var("TSUZURI_USE_LEFT_CONTEXT") {
            match v.trim().to_ascii_lowercase().as_str() {
                "1" | "true" | "yes" | "on" => self.engine.use_left_context = true,
                "0" | "false" | "no" | "off" => self.engine.use_left_context = false,
                _ => {}
            }
        }
        if let Ok(v) = env::var("TSUZURI_ENTER_BEHAVIOR") {
            match v.trim().to_ascii_lowercase().as_str() {
                "convert_and_commit" => self.input.enter_behavior = EnterBehavior::ConvertAndCommit,
                "commit_hiragana" => self.input.enter_behavior = EnterBehavior::CommitHiragana,
                _ => {}
            }
        }
        if let Ok(v) = env::var("TSUZURI_ENGLISH_CANDIDATES") {
            match v.trim().to_ascii_lowercase().as_str() {
                "1" | "true" | "yes" | "on" => self.input.english_candidates = true,
                "0" | "false" | "no" | "off" => self.input.english_candidates = false,
                _ => {}
            }
        }
        if let Ok(v) = env::var("TSUZURI_LEARNING_ENABLED") {
            match v.trim().to_ascii_lowercase().as_str() {
                "0" | "false" | "no" | "off" => self.learning.enabled = false,
                "1" | "true" | "yes" | "on" => self.learning.enabled = true,
                _ => {}
            }
        }
        if let Ok(v) = env::var("TSUZURI_LEARNING_PATH") {
            let trimmed = v.trim();
            if !trimmed.is_empty() {
                self.learning.path = Some(PathBuf::from(trimmed));
            }
        }
        if let Ok(v) = env::var("TSUZURI_TEST_ACCEPT_INJECTED") {
            match v.trim().to_ascii_lowercase().as_str() {
                "1" | "true" | "yes" | "on" => self.test.accept_injected = true,
                "0" | "false" | "no" | "off" => self.test.accept_injected = false,
                _ => {}
            }
        }
        if let Ok(v) = env::var("TSUZURI_TEST_TRACE") {
            match v.trim().to_ascii_lowercase().as_str() {
                "1" | "true" | "yes" | "on" => self.test.trace_enabled = true,
                "0" | "false" | "no" | "off" => self.test.trace_enabled = false,
                _ => {}
            }
        }
        if let Ok(v) = env::var("TSUZURI_TEST_TRACE_LOG") {
            let trimmed = v.trim();
            if !trimmed.is_empty() {
                self.test.trace_log_path = Some(PathBuf::from(trimmed));
                self.test.trace_enabled = true;
            }
        }
        if let Ok(v) = env::var("TSUZURI_SIDECAR_ENABLED") {
            match v.trim().to_ascii_lowercase().as_str() {
                "1" | "true" | "yes" | "on" => self.sidecar.enabled = true,
                "0" | "false" | "no" | "off" => self.sidecar.enabled = false,
                _ => {}
            }
        }
        if let Ok(v) = env::var("TSUZURI_SIDECAR_BIN") {
            let trimmed = v.trim();
            if !trimmed.is_empty() {
                self.sidecar.binary_path = Some(PathBuf::from(trimmed));
            }
        }
        if let Ok(v) = env::var("TSUZURI_SIDECAR_MODEL_PATH") {
            let trimmed = v.trim();
            if !trimmed.is_empty() {
                self.sidecar.model_path = Some(PathBuf::from(trimmed));
            }
        }
        if let Ok(v) = env::var("TSUZURI_SIDECAR_MODEL_URL") {
            if let Some(clean) = non_empty(Some(v)) {
                self.sidecar.model_download_url = Some(clean);
            }
        }
        if let Ok(v) = env::var("TSUZURI_SIDECAR_MODEL_SHA256") {
            if let Some(clean) = non_empty(Some(v)) {
                self.sidecar.model_sha256 = Some(clean);
            }
        }
        if let Ok(v) = env::var("TSUZURI_SIDECAR_HOST") {
            if let Some(clean) = non_empty(Some(v)) {
                self.sidecar.host = clean;
            }
        }
        if let Ok(v) = env::var("TSUZURI_SIDECAR_PORT") {
            if let Ok(parsed) = v.trim().parse::<u16>() {
                self.sidecar.port = parsed;
            }
        }
        if let Ok(v) = env::var("TSUZURI_UPDATE_AUTO_CHECK") {
            match v.trim().to_ascii_lowercase().as_str() {
                "1" | "true" | "yes" | "on" => self.update.auto_check = true,
                "0" | "false" | "no" | "off" => self.update.auto_check = false,
                _ => {}
            }
        }
        if let Ok(v) = env::var("TSUZURI_UPDATE_AUTO_APPLY") {
            match v.trim().to_ascii_lowercase().as_str() {
                "1" | "true" | "yes" | "on" => self.update.auto_apply = true,
                "0" | "false" | "no" | "off" => self.update.auto_apply = false,
                _ => {}
            }
        }
        if let Ok(v) = env::var("TSUZURI_UPDATE_MANIFEST_URL") {
            if let Some(clean) = non_empty(Some(v)) {
                self.update.manifest_url = Some(clean);
            }
        }
        if let Ok(v) = env::var("TSUZURI_UPDATE_PUBLIC_KEY") {
            if let Some(clean) = non_empty(Some(v)) {
                self.update.public_key_override = Some(clean);
            }
        }
    }
}

/// Returns `true` if `endpoint` points to a non-loopback host.
///
/// Remote endpoints receive user readings/context over the network, so callers
/// and UI layers MUST notify users that keystrokes are transmitted externally.
pub fn is_remote_endpoint(endpoint: &str) -> bool {
    let trimmed = endpoint.trim();
    let without_scheme = trimmed
        .strip_prefix("http://")
        .or_else(|| trimmed.strip_prefix("https://"))
        .unwrap_or(trimmed);

    // Strip path/query/fragment.
    let authority = without_scheme
        .split(['/', '?', '#'])
        .next()
        .unwrap_or("");

    // Strip userinfo if present.
    let host_port = authority
        .rsplit('@')
        .next()
        .unwrap_or(authority);

    let host = if let Some(rest) = host_port.strip_prefix('[') {
        // IPv6 literal like [::1]:8080
        rest.split(']').next().unwrap_or("")
    } else {
        host_port.split(':').next().unwrap_or("")
    };

    !matches!(
        host.to_ascii_lowercase().as_str(),
        "localhost" | "127.0.0.1" | "::1" | "0.0.0.0"
    )
}

/// Builds a [`ConversionEngine`] from configuration.
///
/// Falls back to [`FixedDummyEngine`] with a clear log message when either
/// `engine.endpoint` or `engine.model` is not configured.
pub fn build_engine(cfg: &TsuzuriConfig) -> Box<dyn ConversionEngine> {
    let endpoint = non_empty(cfg.engine.endpoint.clone());
    let model = non_empty(cfg.engine.model.clone());

    match (endpoint, model) {
        (Some(ep), Some(mdl)) => {
            let remote = is_remote_endpoint(&ep);
            if remote {
                warn!(
                    endpoint = %ep,
                    model = %mdl,
                    "リモートエンドポイントが設定されています。リモート使用時は打鍵内容（読み・文脈）が外部サーバーへ送信されます。"
                );
            } else {
                info!(
                    endpoint = %ep,
                    model = %mdl,
                    "ローカル OpenAI 互換エンドポイント（llama.cpp サイドカー想定）で変換エンジンを初期化します。"
                );
            }

            let engine_cfg = OpenAiCompatibleConfig {
                endpoint: ep,
                model: mdl,
                api_key: non_empty(cfg.engine.api_key.clone()),
                timeout_ms: cfg.engine.timeout_ms,
                temperature: cfg.engine.temperature,
                max_tokens: cfg.engine.max_tokens,
                is_remote: remote,
                prompt_format: cfg.engine.prompt_format,
            };

            match LocalLlamaEngine::new(engine_cfg) {
                Ok(engine) => Box::new(engine),
                Err(err) => {
                    warn!(
                        error = %err,
                        "変換エンジンの初期化に失敗したため FixedDummy へフォールバックします。"
                    );
                    Box::new(FixedDummyEngine::new())
                }
            }
        }
        (ep, mdl) => {
            warn!(
                has_endpoint = ep.is_some(),
                has_model = mdl.is_some(),
                "エンドポイントまたはモデル名が未設定のため、オフラインの FixedDummy エンジンにフォールバックします（TSUZURI_ENDPOINT / TSUZURI_MODEL または tsuzuri.toml で設定可能）。"
            );
            Box::new(FixedDummyEngine::new())
        }
    }
}

/// Builds a [`LearningDictionary`] from configuration.
///
/// Defaults to the user's OS data directory (`default_learning_dict_path`) unless
/// disabled via `learning.enabled = false` or `TSUZURI_LEARNING_ENABLED=false`.
pub fn build_learning_dictionary(cfg: &TsuzuriConfig) -> LearningDictionary {
    if !cfg.learning.enabled {
        info!("学習辞書は設定により無効化されています。");
        return LearningDictionary::disabled();
    }
    let path = cfg
        .learning
        .path
        .clone()
        .or_else(default_learning_dict_path);
    match path {
        Some(p) => {
            info!(path = %p.display(), "ユーザー学習辞書を初期化します。");
            LearningDictionary::open_or_create(p)
        }
        None => {
            warn!("ユーザーディレクトリを取得できないため学習辞書をメモリ内モードで動作させます。");
            LearningDictionary::in_memory()
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn default_config_has_no_hardcoded_endpoint_or_model() {
        let cfg = TsuzuriConfig::default();
        assert!(cfg.engine.endpoint.is_none());
        assert!(cfg.engine.model.is_none());
        assert!(!cfg.engine.use_left_context);
        assert!(cfg.input.english_candidates);
        assert!(!cfg.test.accept_injected);
        assert!(!cfg.test.trace_enabled);
        assert!(cfg.test.trace_log_path.is_none());
        let engine = build_engine(&cfg);
        assert_eq!(engine.name(), "FixedDummy");
        assert!(!engine.is_remote());
    }

    #[test]
    fn use_left_context_defaults_to_false_when_omitted_and_can_be_enabled() {
        // Existing tsuzuri.toml without `use_left_context` MUST default to false.
        let legacy_cfg = TsuzuriConfig::from_toml_str(
            r#"
            [engine]
            endpoint = "http://127.0.0.1:18080"
            model = "zenz-v3.2-small-tsuzuri-typo"
            prompt_format = "jinen_zenz"
            "#,
        )
        .expect("parse legacy toml");
        assert!(!legacy_cfg.engine.use_left_context);

        let enabled_cfg = TsuzuriConfig::from_toml_str(
            r#"
            [engine]
            use_left_context = true
            "#,
        )
        .expect("parse enabled toml");
        assert!(enabled_cfg.engine.use_left_context);
        assert!(enabled_cfg.input.english_candidates);

        let eng_off = TsuzuriConfig::from_toml_str(
            r#"
            [input]
            english_candidates = false
            "#,
        )
        .expect("parse english_candidates=false toml");
        assert!(!eng_off.input.english_candidates);
    }

    #[test]
    fn detects_local_vs_remote_endpoints() {
        assert!(!is_remote_endpoint("http://127.0.0.1:8080"));
        assert!(!is_remote_endpoint("http://localhost:8080/v1"));
        assert!(!is_remote_endpoint("http://[::1]:8080"));
        assert!(is_remote_endpoint("https://api.example.invalid/v1"));
        assert!(is_remote_endpoint("http://192.168.1.50:8080"));
    }

    #[test]
    fn parses_toml_and_builds_local_or_remote_engine() {
        let local_cfg = TsuzuriConfig::from_toml_str(
            r#"
            [engine]
            endpoint = "http://127.0.0.1:8080"
            model = "local-gguf"
            prompt_format = "jinen_zenz"
            [input]
            enter_behavior = "commit_hiragana"
            max_candidates = 3
            "#,
        )
        .expect("parse local toml");
        assert_eq!(local_cfg.engine.prompt_format, PromptFormat::JinenZenz);
        assert_eq!(local_cfg.input.enter_behavior, EnterBehavior::CommitHiragana);
        assert_eq!(local_cfg.input.max_candidates, 3);
        let local_engine = build_engine(&local_cfg);
        assert_eq!(local_engine.name(), "LocalLlama");
        assert!(!local_engine.is_remote());

        let remote_cfg = TsuzuriConfig::from_toml_str(
            r#"
            [engine]
            endpoint = "https://example.invalid/v1"
            model = "custom-model"
            "#,
        )
        .expect("parse remote toml");
        let remote_engine = build_engine(&remote_cfg);
        assert_eq!(remote_engine.name(), "RemoteOpenAI");
        assert!(remote_engine.is_remote());
    }

    #[test]
    fn empty_toml_values_fallback_to_fixed_dummy() {
        let cfg = TsuzuriConfig::from_toml_str(
            r#"
            [engine]
            endpoint = ""
            model = ""
            [learning]
            enabled = false
            "#,
        )
        .expect("parse empty toml");
        let engine = build_engine(&cfg);
        assert_eq!(engine.name(), "FixedDummy");
        let dict = build_learning_dictionary(&cfg);
        assert!(!dict.is_enabled());
    }
}
