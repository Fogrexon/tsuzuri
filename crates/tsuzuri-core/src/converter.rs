//! Pluggable Kana-to-Kanji conversion engine trait and implementations.
//!
//! Implementations included in the vertical slice:
//! 1. [`FixedDummyEngine`]: Zero-network offline deterministic engine for tests & fallback.
//! 2. [`LocalLlamaEngine`]: OpenAI-compatible `POST /v1/chat/completions` client intended
//!    for a local `llama.cpp` sidecar or a user-configured remote OpenAI-compatible endpoint.
//!
//! IMPORTANT: Neither endpoint URL nor model name is hardcoded anywhere in this crate.

use std::fmt;
use std::time::Duration;

use serde::{Deserialize, Serialize};
use thiserror::Error;

use crate::romaji::hiragana_to_katakana;

/// Input to a conversion engine.
#[derive(Debug, Clone, PartialEq)]
pub struct ConversionRequest {
    /// Hiragana reading produced by the weighted lattice DP.
    pub reading: String,
    /// Optional preceding committed text for contextual conversion.
    pub left_context: String,
    /// Maximum number of candidates to return.
    pub max_candidates: usize,
    /// Raw romaji input, populated ONLY when the lattice DP cost > 0.0 (SPEC.md §3.4).
    /// On the clean path (`cost == 0.0`), this is `None` so zero extra prompt work occurs.
    pub raw_romaji: Option<String>,
    /// Best romaji DP cost (`0.0` for clean exact input).
    pub romaji_cost: f32,
}

impl ConversionRequest {
    pub fn new(reading: impl Into<String>) -> Self {
        Self {
            reading: reading.into(),
            left_context: String::new(),
            max_candidates: 5,
            raw_romaji: None,
            romaji_cost: 0.0,
        }
    }
}

/// A single conversion candidate.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ConversionCandidate {
    pub text: String,
    pub annotation: Option<String>,
}

impl ConversionCandidate {
    pub fn new(text: impl Into<String>) -> Self {
        Self {
            text: text.into(),
            annotation: None,
        }
    }

    pub fn with_annotation(text: impl Into<String>, annotation: impl Into<String>) -> Self {
        Self {
            text: text.into(),
            annotation: Some(annotation.into()),
        }
    }
}

/// Output returned by a conversion engine.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ConversionResult {
    pub candidates: Vec<ConversionCandidate>,
    pub engine_name: String,
}

/// Errors produced by conversion engines.
#[derive(Debug, Error)]
pub enum ConversionError {
    #[error("invalid engine configuration: {0}")]
    InvalidConfig(String),
    #[error("HTTP request to {endpoint} (model={model}) failed: {message}")]
    Transport {
        endpoint: String,
        model: String,
        message: String,
    },
    #[error("unexpected response from {endpoint} (model={model}): {message}")]
    InvalidResponse {
        endpoint: String,
        model: String,
        message: String,
    },
    #[error("engine {engine} returned zero candidates")]
    EmptyCandidates { engine: String },
}

/// Pluggable conversion engine trait (`FixedDummy`, `LocalLlama`, future Mozc/Zenzai).
pub trait ConversionEngine: Send + Sync {
    fn name(&self) -> &str;

    /// Whether this engine transmits readings to an external (non-loopback) network host.
    fn is_remote(&self) -> bool {
        false
    }

    fn convert(&self, req: &ConversionRequest) -> Result<ConversionResult, ConversionError>;
}

// ---------------------------------------------------------------------------
// 1. FixedDummyEngine (offline, deterministic, zero network)
// ---------------------------------------------------------------------------

const DUMMY_DICTIONARY: &[(&str, &[&str])] = &[
    ("にほんご", &["日本語", "にほんご", "ニホンゴ"]),
    ("にほんごにゅうりょく", &["日本語入力", "にほんごにゅうりょく"]),
    ("つづり", &["綴り", "つづり", "ツヅリ"]),
    ("つずり", &["綴り", "つづり", "つずり", "ツヅリ"]),
    ("かんじへんかん", &["漢字変換", "感じ変換", "かんじへんかん"]),
    ("へんかん", &["変換", "返還", "へんかん"]),
    ("こんにちは", &["こんにちは", "今日は", "コンニチハ"]),
    ("おはよう", &["おはよう", "お早う"]),
    ("おはようございます", &["おはようございます", "お早うございます"]),
    ("ありがとう", &["ありがとう", "有難う"]),
    ("ありがとうございます", &["ありがとうございます", "有難うございます"]),
    ("きょう", &["今日", "きょう", "京", "強"]),
    ("きょうはいいおてんき", &["今日はいいお天気", "きょうはいいおてんき"]),
    ("きょうはいいてんき", &["今日はいい天気", "きょうはいいてんき"]),
    ("てんき", &["天気", "転機", "電気"]),
    ("せかい", &["世界", "せかい"]),
    ("てすと", &["テスト", "てすと"]),
    ("にゅうりょく", &["入力", "にゅうりょく"]),
    ("ろーまじ", &["ローマ字", "ろーまじ"]),
    ("ひらがな", &["ひらがな", "平仮名", "ヒラガナ"]),
    ("かたかな", &["カタカナ", "片仮名", "かたかな"]),
];

/// Fixed offline dummy conversion engine for testing and unconfigured fallback.
#[derive(Debug, Default, Clone)]
pub struct FixedDummyEngine;

impl FixedDummyEngine {
    pub fn new() -> Self {
        Self
    }
}

impl ConversionEngine for FixedDummyEngine {
    fn name(&self) -> &str {
        "FixedDummy"
    }

    fn convert(&self, req: &ConversionRequest) -> Result<ConversionResult, ConversionError> {
        let max = req.max_candidates.max(1);
        let mut candidates: Vec<ConversionCandidate> = Vec::new();

        if let Some((_, entries)) = DUMMY_DICTIONARY
            .iter()
            .find(|(reading, _)| *reading == req.reading)
        {
            for &word in *entries {
                if !candidates.iter().any(|c| c.text == word) {
                    candidates.push(ConversionCandidate::with_annotation(word, "dummy"));
                }
            }
        }

        // Always include the raw hiragana reading and katakana variant if not already present.
        if !req.reading.is_empty() && !candidates.iter().any(|c| c.text == req.reading) {
            candidates.push(ConversionCandidate::with_annotation(
                req.reading.clone(),
                "hiragana",
            ));
        }

        let katakana = hiragana_to_katakana(&req.reading);
        if !katakana.is_empty() && !candidates.iter().any(|c| c.text == katakana) {
            candidates.push(ConversionCandidate::with_annotation(katakana, "katakana"));
        }

        candidates.truncate(max);

        if candidates.is_empty() {
            return Err(ConversionError::EmptyCandidates {
                engine: self.name().to_string(),
            });
        }

        Ok(ConversionResult {
            candidates,
            engine_name: self.name().to_string(),
        })
    }
}

// ---------------------------------------------------------------------------
// 2. LocalLlamaEngine (OpenAI-compatible /v1/chat/completions client)
// ---------------------------------------------------------------------------

/// Prompt / API wire format used by [`LocalLlamaEngine`].
///
/// Configured explicitly via `tsuzuri.toml` (`engine.prompt_format`) or
/// `TSUZURI_PROMPT_FORMAT`. Neither model name nor endpoint URL is hardcoded.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum PromptFormat {
    /// Standard OpenAI-compatible `POST /v1/chat/completions` with JSON Schema constraints.
    #[default]
    Chat,
    /// karukan / jinen-v2 / zenz-v3.2 special-token completion format (`POST /v1/completions`):
    /// `\u{EE02}<left_context>\u{EE00}<katakana_reading>\u{EE01}`
    JinenZenz,
}

/// Configuration for [`LocalLlamaEngine`].
///
/// Neither `endpoint` nor `model` has a hardcoded default; both must be
/// supplied explicitly by configuration file or environment variables.
#[derive(Clone, PartialEq)]
pub struct OpenAiCompatibleConfig {
    pub endpoint: String,
    pub model: String,
    pub api_key: Option<String>,
    pub timeout_ms: u64,
    pub temperature: f32,
    pub max_tokens: u32,
    pub is_remote: bool,
    pub prompt_format: PromptFormat,
}

impl fmt::Debug for OpenAiCompatibleConfig {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("OpenAiCompatibleConfig")
            .field("endpoint", &self.endpoint)
            .field("model", &self.model)
            .field(
                "api_key",
                &self.api_key.as_ref().map(|_| "[REDACTED]"),
            )
            .field("timeout_ms", &self.timeout_ms)
            .field("temperature", &self.temperature)
            .field("max_tokens", &self.max_tokens)
            .field("is_remote", &self.is_remote)
            .field("prompt_format", &self.prompt_format)
            .finish()
    }
}

/// OpenAI-compatible conversion engine client (`POST /v1/chat/completions` or `POST /v1/completions`).
///
/// Designed for a resident local `llama.cpp` sidecar (zero startup cost,
/// KV prefix cache, JSON schema constrained output or karukan/jinen/zenz
/// special-token completion format) and also usable with any user-configured
/// OpenAI-compatible remote endpoint.
///
/// Per SPEC.md §3.4 & §8, the Hiragana reading in [`ConversionRequest::reading`]
/// is deterministically converted to Katakana via [`hiragana_to_katakana`] before
/// building the model payload.
pub struct LocalLlamaEngine {
    config: OpenAiCompatibleConfig,
    completions_url: String,
    agent: ureq::Agent,
}

impl fmt::Debug for LocalLlamaEngine {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("LocalLlamaEngine")
            .field("config", &self.config)
            .field("completions_url", &self.completions_url)
            .finish()
    }
}

/// Normalizes a user-provided base URL into a `/v1/chat/completions` URL.
pub fn normalize_completions_url(endpoint: &str) -> String {
    normalize_endpoint_url(endpoint, PromptFormat::Chat)
}

/// Normalizes a user-provided base URL for the selected [`PromptFormat`].
pub fn normalize_endpoint_url(endpoint: &str, format: PromptFormat) -> String {
    let trimmed = endpoint.trim().trim_end_matches('/');
    match format {
        PromptFormat::Chat => {
            if trimmed.ends_with("/v1/chat/completions") || trimmed.ends_with("/chat/completions") {
                trimmed.to_string()
            } else if trimmed.ends_with("/v1") {
                format!("{trimmed}/chat/completions")
            } else {
                format!("{trimmed}/v1/chat/completions")
            }
        }
        PromptFormat::JinenZenz => {
            if trimmed.ends_with("/v1/completions") || trimmed.ends_with("/completions") {
                trimmed.to_string()
            } else if trimmed.ends_with("/v1") {
                format!("{trimmed}/completions")
            } else {
                format!("{trimmed}/v1/completions")
            }
        }
    }
}

#[derive(Debug, Serialize)]
struct ChatCompletionsRequest<'a> {
    model: &'a str,
    temperature: f32,
    max_tokens: u32,
    messages: Vec<ChatMessage<'a>>,
    response_format: ResponseFormat<'a>,
}

#[derive(Debug, Serialize)]
struct TextCompletionsRequest<'a> {
    model: &'a str,
    prompt: String,
    temperature: f32,
    max_tokens: u32,
    stop: &'static [&'static str],
}

#[derive(Debug, Deserialize)]
struct TextCompletionsResponse {
    choices: Vec<TextChoice>,
}

#[derive(Debug, Deserialize)]
struct TextChoice {
    text: Option<String>,
}

#[derive(Debug, Serialize)]
struct ChatMessage<'a> {
    role: &'a str,
    content: String,
}

#[derive(Debug, Serialize)]
struct ResponseFormat<'a> {
    #[serde(rename = "type")]
    kind: &'a str,
    json_schema: JsonSchemaSpec<'a>,
}

#[derive(Debug, Serialize)]
struct JsonSchemaSpec<'a> {
    name: &'a str,
    strict: bool,
    schema: serde_json::Value,
}

#[derive(Debug, Deserialize)]
struct ChatCompletionsResponse {
    choices: Vec<ChatChoice>,
}

#[derive(Debug, Deserialize)]
struct ChatChoice {
    message: ChatChoiceMessage,
}

#[derive(Debug, Deserialize)]
struct ChatChoiceMessage {
    content: Option<String>,
}

#[derive(Debug, Deserialize)]
struct StructuredCandidates {
    candidates: Vec<String>,
}

const SYSTEM_PROMPT: &str = "あなたは日本語IMEのかな漢字変換エンジンです。\
与えられたカタカナの読み（および直前の文脈）を自然な日本語表記に変換し、\
もっとも適切な候補を優先順でJSONオブジェクト {\"candidates\": [\"候補1\", \"候補2\", ...]} のみで返してください。\
説明や余計なテキストは出力しないでください。";

/// Special token markers used by karukan / jinen-v2 / zenz-v3.2 models.
pub const JINEN_ZENZ_INPUT_TAG: char = '\u{EE00}';
pub const JINEN_ZENZ_OUTPUT_TAG: char = '\u{EE01}';
pub const JINEN_ZENZ_CONTEXT_TAG: char = '\u{EE02}';

const JINEN_ZENZ_STOP_TOKENS: &[&str] = &["\u{EE00}", "\u{EE01}", "\u{EE02}", "\n"];

/// Builds a karukan / jinen-v2 / zenz-v3.2 special-token completion prompt from a [`ConversionRequest`].
///
/// Format:
/// - Clean (`romaji_cost == 0.0` / `raw_romaji == None`):
///   - with left context: `\u{EE02}<left_context>\u{EE00}<katakana_reading>\u{EE01}`
///   - without left context: `\u{EE00}<katakana_reading>\u{EE01}`
/// - Suspicious (`romaji_cost > 0.0` and `raw_romaji == Some(raw)`):
///   - attaches `[raw:<raw>]` in the `\u{EE02}` context prefix while keeping `\u{EE00}<katakana_reading>\u{EE01}` intact.
pub fn build_jinen_zenz_prompt(req: &ConversionRequest) -> String {
    let katakana_reading = hiragana_to_katakana(&req.reading);
    let suspicious_raw = req
        .raw_romaji
        .as_deref()
        .filter(|s| !s.is_empty() && req.romaji_cost > 0.0);

    let mut prompt = String::with_capacity(req.left_context.len() + katakana_reading.len() + 16);
    match (req.left_context.is_empty(), suspicious_raw) {
        (true, None) => {}
        (false, None) => {
            prompt.push(JINEN_ZENZ_CONTEXT_TAG);
            prompt.push_str(&req.left_context);
        }
        (true, Some(raw)) => {
            prompt.push(JINEN_ZENZ_CONTEXT_TAG);
            prompt.push_str("[raw:");
            prompt.push_str(raw);
            prompt.push(']');
        }
        (false, Some(raw)) => {
            prompt.push(JINEN_ZENZ_CONTEXT_TAG);
            prompt.push_str(&req.left_context);
            prompt.push_str("[raw:");
            prompt.push_str(raw);
            prompt.push(']');
        }
    }
    prompt.push(JINEN_ZENZ_INPUT_TAG);
    prompt.push_str(&katakana_reading);
    prompt.push(JINEN_ZENZ_OUTPUT_TAG);
    prompt
}

impl LocalLlamaEngine {
    pub fn new(config: OpenAiCompatibleConfig) -> Result<Self, ConversionError> {
        if config.endpoint.trim().is_empty() {
            return Err(ConversionError::InvalidConfig(
                "endpoint must not be empty".to_string(),
            ));
        }
        if config.model.trim().is_empty() {
            return Err(ConversionError::InvalidConfig(
                "model must not be empty".to_string(),
            ));
        }

        let completions_url = normalize_endpoint_url(&config.endpoint, config.prompt_format);
        let timeout = Duration::from_millis(config.timeout_ms.max(100));
        let agent = ureq::AgentBuilder::new()
            .timeout_connect(timeout)
            .timeout_read(timeout)
            .timeout_write(timeout)
            .build();

        Ok(Self {
            config,
            completions_url,
            agent,
        })
    }

    pub fn completions_url(&self) -> &str {
        &self.completions_url
    }

    pub fn config(&self) -> &OpenAiCompatibleConfig {
        &self.config
    }

    fn build_request_body(&self, req: &ConversionRequest) -> ChatCompletionsRequest<'_> {
        let max_candidates = req.max_candidates.max(1);
        // SPEC.md §3.4 & §8: Deterministically convert Hiragana reading to Katakana before sending to model.
        let katakana_reading = hiragana_to_katakana(&req.reading);
        let mut user_prompt = if req.left_context.is_empty() {
            format!("読み: {katakana_reading}\n最大候補数: {max_candidates}")
        } else {
            format!(
                "直前の文脈: {}\n読み: {katakana_reading}\n最大候補数: {max_candidates}",
                req.left_context
            )
        };

        // SPEC.md §3.4: Only attach raw romaji & correction hint when DP cost > 0.0.
        // Clean (cost == 0.0) path avoids extra tokens and keeps normal latency unaffected.
        if let Some(ref raw) = req.raw_romaji {
            if !raw.is_empty() && req.romaji_cost > 0.0 {
                user_prompt.push_str(&format!(
                    "\n生ローマ字: {raw}\n注意: ひらがなに小さな誤りがあるかもしれない。文脈で直して自然な日本語候補を返してください。"
                ));
            }
        }

        let schema = serde_json::json!({
            "type": "object",
            "properties": {
                "candidates": {
                    "type": "array",
                    "items": { "type": "string" },
                    "minItems": 1,
                    "maxItems": max_candidates
                }
            },
            "required": ["candidates"],
            "additionalProperties": false
        });

        ChatCompletionsRequest {
            model: &self.config.model,
            temperature: self.config.temperature,
            max_tokens: self.config.max_tokens,
            messages: vec![
                ChatMessage {
                    role: "system",
                    content: SYSTEM_PROMPT.to_string(),
                },
                ChatMessage {
                    role: "user",
                    content: user_prompt,
                },
            ],
            response_format: ResponseFormat {
                kind: "json_schema",
                json_schema: JsonSchemaSpec {
                    name: "tsuzuri_candidates",
                    strict: true,
                    schema,
                },
            },
        }
    }
    fn build_jinen_zenz_request_body(&self, req: &ConversionRequest) -> TextCompletionsRequest<'_> {
        TextCompletionsRequest {
            model: &self.config.model,
            prompt: build_jinen_zenz_prompt(req),
            temperature: self.config.temperature,
            max_tokens: self.config.max_tokens,
            stop: JINEN_ZENZ_STOP_TOKENS,
        }
    }
}

/// Parses jinen-v2 / zenz-v3.2 raw completion text into candidate strings.
pub fn parse_jinen_zenz_output(text: &str, max_candidates: usize) -> Vec<String> {
    let cleaned = text
        .replace(
            [
                JINEN_ZENZ_INPUT_TAG,
                JINEN_ZENZ_OUTPUT_TAG,
                JINEN_ZENZ_CONTEXT_TAG,
            ],
            "",
        );
    let mut out = Vec::new();
    for line in cleaned.lines() {
        let trimmed = line.trim();
        if !trimmed.is_empty() && !out.iter().any(|existing: &String| existing == trimmed) {
            out.push(trimmed.to_string());
            if out.len() >= max_candidates.max(1) {
                break;
            }
        }
    }
    out
}

/// Parses model output content (JSON schema object, fenced JSON, or newline-separated fallback).
pub fn parse_candidates_content(content: &str, max_candidates: usize) -> Vec<String> {
    let trimmed = content.trim();
    if trimmed.is_empty() {
        return Vec::new();
    }

    // Strip optional ```json ... ``` code fences.
    let unfenced = if let Some(rest) = trimmed.strip_prefix("```") {
        let rest = rest
            .strip_prefix("json")
            .or_else(|| rest.strip_prefix("JSON"))
            .unwrap_or(rest);
        rest.trim().strip_suffix("```").unwrap_or(rest).trim()
    } else {
        trimmed
    };

    let raw_list: Vec<String> =
        if let Ok(parsed) = serde_json::from_str::<StructuredCandidates>(unfenced) {
            parsed.candidates
        } else if let Ok(array) = serde_json::from_str::<Vec<String>>(unfenced) {
            array
        } else {
            unfenced
                .lines()
                .map(|line| {
                    line.trim()
                        .trim_start_matches(['-', '*', '・', ' '])
                        .trim()
                        .to_string()
                })
                .filter(|s| !s.is_empty())
                .collect()
        };

    let mut deduped = Vec::new();
    for item in raw_list {
        let cleaned = item.trim().to_string();
        if !cleaned.is_empty() && !deduped.contains(&cleaned) {
            deduped.push(cleaned);
            if deduped.len() >= max_candidates.max(1) {
                break;
            }
        }
    }
    deduped
}

impl ConversionEngine for LocalLlamaEngine {
    fn name(&self) -> &str {
        if self.config.is_remote {
            "RemoteOpenAI"
        } else {
            "LocalLlama"
        }
    }

    fn is_remote(&self) -> bool {
        self.config.is_remote
    }

    fn convert(&self, req: &ConversionRequest) -> Result<ConversionResult, ConversionError> {
        let mut request = self
            .agent
            .post(&self.completions_url)
            .set("Content-Type", "application/json");

        if let Some(ref key) = self.config.api_key {
            if !key.trim().is_empty() {
                request = request.set("Authorization", &format!("Bearer {}", key.trim()));
            }
        }

        let payload = match self.config.prompt_format {
            PromptFormat::Chat => {
                let body = self.build_request_body(req);
                serde_json::to_value(&body)
            }
            PromptFormat::JinenZenz => {
                let body = self.build_jinen_zenz_request_body(req);
                serde_json::to_value(&body)
            }
        }
        .map_err(|e| ConversionError::InvalidConfig(format!("failed to serialize request: {e}")))?;

        let response = request
            .send_json(payload)
            .map_err(|err| ConversionError::Transport {
                endpoint: self.completions_url.clone(),
                model: self.config.model.clone(),
                message: err.to_string(),
            })?;

        let texts = match self.config.prompt_format {
            PromptFormat::Chat => {
                let parsed: ChatCompletionsResponse =
                    response
                        .into_json()
                        .map_err(|err| ConversionError::InvalidResponse {
                            endpoint: self.completions_url.clone(),
                            model: self.config.model.clone(),
                            message: err.to_string(),
                        })?;

                let content = parsed
                    .choices
                    .into_iter()
                    .next()
                    .and_then(|c| c.message.content)
                    .unwrap_or_default();

                parse_candidates_content(&content, req.max_candidates)
            }
            PromptFormat::JinenZenz => {
                let parsed: TextCompletionsResponse =
                    response
                        .into_json()
                        .map_err(|err| ConversionError::InvalidResponse {
                            endpoint: self.completions_url.clone(),
                            model: self.config.model.clone(),
                            message: err.to_string(),
                        })?;

                let content = parsed
                    .choices
                    .into_iter()
                    .next()
                    .and_then(|c| c.text)
                    .unwrap_or_default();

                parse_jinen_zenz_output(&content, req.max_candidates)
            }
        };

        if texts.is_empty() {
            return Err(ConversionError::EmptyCandidates {
                engine: format!("{} ({})", self.name(), self.config.model),
            });
        }

        let candidates = texts.into_iter().map(ConversionCandidate::new).collect();
        Ok(ConversionResult {
            candidates,
            engine_name: self.name().to_string(),
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn fixed_dummy_converts_known_and_unknown_readings() {
        let engine = FixedDummyEngine::new();
        let known = engine
            .convert(&ConversionRequest::new("にほんご"))
            .expect("dummy should convert");
        assert_eq!(known.candidates[0].text, "日本語");
        assert_eq!(known.engine_name, "FixedDummy");

        let unknown = engine
            .convert(&ConversionRequest::new("おためし"))
            .expect("dummy should return hiragana/katakana");
        assert_eq!(unknown.candidates[0].text, "おためし");
        assert_eq!(unknown.candidates[1].text, "オタメシ");
    }

    #[test]
    fn local_llama_rejects_empty_endpoint_or_model() {
        let empty_ep = OpenAiCompatibleConfig {
            endpoint: "".into(),
            model: "test-model".into(),
            api_key: None,
            timeout_ms: 1000,
            temperature: 0.0,
            max_tokens: 64,
            is_remote: false,
            prompt_format: PromptFormat::Chat,
        };
        assert!(matches!(
            LocalLlamaEngine::new(empty_ep),
            Err(ConversionError::InvalidConfig(_))
        ));

        let empty_model = OpenAiCompatibleConfig {
            endpoint: "http://127.0.0.1:8080".into(),
            model: "   ".into(),
            api_key: None,
            timeout_ms: 1000,
            temperature: 0.0,
            max_tokens: 64,
            is_remote: false,
            prompt_format: PromptFormat::Chat,
        };
        assert!(matches!(
            LocalLlamaEngine::new(empty_model),
            Err(ConversionError::InvalidConfig(_))
        ));
    }

    #[test]
    fn completions_url_normalization() {
        assert_eq!(
            normalize_completions_url("http://127.0.0.1:8080"),
            "http://127.0.0.1:8080/v1/chat/completions"
        );
        assert_eq!(
            normalize_completions_url("http://127.0.0.1:8080/"),
            "http://127.0.0.1:8080/v1/chat/completions"
        );
        assert_eq!(
            normalize_completions_url("http://127.0.0.1:8080/v1"),
            "http://127.0.0.1:8080/v1/chat/completions"
        );
        assert_eq!(
            normalize_completions_url("http://127.0.0.1:8080/v1/chat/completions"),
            "http://127.0.0.1:8080/v1/chat/completions"
        );
        assert_eq!(
            normalize_endpoint_url("http://127.0.0.1:8080", PromptFormat::JinenZenz),
            "http://127.0.0.1:8080/v1/completions"
        );
        assert_eq!(
            normalize_endpoint_url("http://127.0.0.1:8080/v1", PromptFormat::JinenZenz),
            "http://127.0.0.1:8080/v1/completions"
        );
    }

    #[test]
    fn parse_candidates_handles_json_fenced_and_lines() {
        assert_eq!(
            parse_candidates_content(r#"{"candidates":["日本語","にほんご","日本語"]}"#, 5),
            vec!["日本語", "にほんご"]
        );
        assert_eq!(
            parse_candidates_content("```json\n{\"candidates\": [\"綴り\"]}\n```", 5),
            vec!["綴り"]
        );
        assert_eq!(
            parse_candidates_content("- 漢字変換\n- 感じ変換\n", 5),
            vec!["漢字変換", "感じ変換"]
        );
        assert!(parse_candidates_content("   ", 5).is_empty());
    }

    #[test]
    fn api_key_is_redacted_in_debug() {
        let cfg = OpenAiCompatibleConfig {
            endpoint: "http://127.0.0.1:8080".into(),
            model: "local-test".into(),
            api_key: Some("sk-super-secret-value".into()),
            timeout_ms: 1000,
            temperature: 0.0,
            max_tokens: 64,
            is_remote: false,
            prompt_format: PromptFormat::Chat,
        };
        let rendered = format!("{cfg:?}");
        assert!(!rendered.contains("sk-super-secret-value"));
        assert!(rendered.contains("[REDACTED]"));
    }

    #[test]
    fn local_llama_roundtrip_against_mock_http_server() {
        use std::io::{Read, Write};
        use std::net::TcpListener;
        use std::thread;

        let listener = TcpListener::bind("127.0.0.1:0").expect("bind loopback");
        let addr = listener.local_addr().expect("local addr");

        let server = thread::spawn(move || {
            use std::io::{BufRead, BufReader};
            let (stream, _) = listener.accept().expect("accept");
            let mut reader = BufReader::new(stream.try_clone().expect("clone stream"));

            let mut header_block = String::new();
            let mut content_length: usize = 0;
            loop {
                let mut line = String::new();
                reader.read_line(&mut line).expect("read header line");
                if line == "\r\n" || line.is_empty() {
                    break;
                }
                if let Some((k, v)) = line.split_once(':') {
                    if k.eq_ignore_ascii_case("content-length") {
                        content_length = v.trim().parse().unwrap_or(0);
                    }
                }
                header_block.push_str(&line);
            }

            let mut body_bytes = vec![0u8; content_length];
            reader.read_exact(&mut body_bytes).expect("read request body");
            let body_str = String::from_utf8_lossy(&body_bytes).to_string();

            assert!(header_block.starts_with("POST /v1/chat/completions HTTP/1.1"));
            assert!(header_block.contains("Authorization: Bearer test-token-123"));
            assert!(body_str.contains("\"model\":\"mock-gguf\""));
            // Reading sent to the model MUST be Katakana (SPEC.md §3.4 & §8).
            assert!(body_str.contains("ニホンゴ"));
            assert!(!body_str.contains("読み: にほんご"));

            let body = r#"{"choices":[{"message":{"content":"{\"candidates\":[\"日本語\",\"にほんご\"]}"}}]}"#;
            let resp = format!(
                "HTTP/1.1 200 OK\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{}",
                body.len(),
                body
            );
            let mut writer = stream;
            writer.write_all(resp.as_bytes()).expect("write response");
            writer.flush().expect("flush response");
        });

        let engine = LocalLlamaEngine::new(OpenAiCompatibleConfig {
            endpoint: format!("http://{addr}"),
            model: "mock-gguf".into(),
            api_key: Some("test-token-123".into()),
            timeout_ms: 3000,
            temperature: 0.0,
            max_tokens: 64,
            is_remote: false,
            prompt_format: PromptFormat::Chat,
        })
        .expect("construct engine");

        let res = engine
            .convert(&ConversionRequest {
                reading: "にほんご".into(),
                left_context: "きょうは".into(),
                max_candidates: 3,
                raw_romaji: None,
                romaji_cost: 0.0,
            })
            .expect("convert via mock server");

        server.join().expect("server thread");

        assert_eq!(res.engine_name, "LocalLlama");
        assert_eq!(res.candidates.len(), 2);
        assert_eq!(res.candidates[0].text, "日本語");
        assert_eq!(res.candidates[1].text, "にほんご");
    }

    #[test]
    fn local_llama_jinen_zenz_roundtrip_and_katakana_tokens() {
        use std::io::{BufRead, BufReader, Read, Write};
        use std::net::TcpListener;
        use std::thread;

        let listener = TcpListener::bind("127.0.0.1:0").expect("bind loopback");
        let addr = listener.local_addr().expect("local addr");

        let server = thread::spawn(move || {
            let (stream, _) = listener.accept().expect("accept");
            let mut reader = BufReader::new(stream.try_clone().expect("clone stream"));

            let mut header_block = String::new();
            let mut content_length: usize = 0;
            loop {
                let mut line = String::new();
                reader.read_line(&mut line).expect("read header line");
                if line == "\r\n" || line.is_empty() {
                    break;
                }
                if let Some((k, v)) = line.split_once(':') {
                    if k.eq_ignore_ascii_case("content-length") {
                        content_length = v.trim().parse().unwrap_or(0);
                    }
                }
                header_block.push_str(&line);
            }

            let mut body_bytes = vec![0u8; content_length];
            reader.read_exact(&mut body_bytes).expect("read request body");
            let payload: serde_json::Value =
                serde_json::from_slice(&body_bytes).expect("valid json payload");

            assert!(header_block.starts_with("POST /v1/completions HTTP/1.1"));
            assert_eq!(payload["model"], "mock-jinen");
            assert_eq!(
                payload["prompt"],
                "\u{EE02}今日は\u{EE00}ニホンゴ\u{EE01}"
            );

            let body = r#"{"choices":[{"text":"日本語"}]}"#;
            let resp = format!(
                "HTTP/1.1 200 OK\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{}",
                body.len(),
                body
            );
            let mut writer = stream;
            writer.write_all(resp.as_bytes()).expect("write response");
            writer.flush().expect("flush response");
        });

        let engine = LocalLlamaEngine::new(OpenAiCompatibleConfig {
            endpoint: format!("http://{addr}"),
            model: "mock-jinen".into(),
            api_key: None,
            timeout_ms: 3000,
            temperature: 0.0,
            max_tokens: 64,
            is_remote: false,
            prompt_format: PromptFormat::JinenZenz,
        })
        .expect("construct jinen_zenz engine");

        let res = engine
            .convert(&ConversionRequest {
                reading: "にほんご".into(),
                left_context: "今日は".into(),
                max_candidates: 3,
                raw_romaji: None,
                romaji_cost: 0.0,
            })
            .expect("convert via jinen_zenz mock server");

        server.join().expect("server thread");

        assert_eq!(res.candidates.len(), 1);
        assert_eq!(res.candidates[0].text, "日本語");
    }

    #[test]
    fn prompt_uses_katakana_reading_and_includes_raw_romaji_only_when_suspicious() {
        let engine = LocalLlamaEngine::new(OpenAiCompatibleConfig {
            endpoint: "http://127.0.0.1:8080".into(),
            model: "local-test".into(),
            api_key: None,
            timeout_ms: 1000,
            temperature: 0.0,
            max_tokens: 64,
            is_remote: false,
            prompt_format: PromptFormat::Chat,
        })
        .expect("construct engine");

        // Clean path (cost == 0.0): reading is converted to Katakana; no raw romaji or typo hint.
        let clean_body = engine.build_request_body(&ConversionRequest::new("にほんご"));
        let clean_user = &clean_body.messages[1].content;
        assert!(clean_user.contains("読み: ニホンゴ"));
        assert!(!clean_user.contains("読み: にほんご"));
        assert!(!clean_user.contains("生ローマ字"));
        assert!(!clean_user.contains("ひらがなに小さな誤りがあるかもしれない"));

        // Suspicious path (cost > 0.0): reading is Katakana AND raw romaji + correction hint are attached,
        // while keeping the identical json_schema response_format.
        let typo_req = ConversionRequest {
            reading: "にほんご".into(),
            left_context: String::new(),
            max_candidates: 3,
            raw_romaji: Some("nihongp".into()),
            romaji_cost: 1.0,
        };
        let typo_body = engine.build_request_body(&typo_req);
        let typo_user = &typo_body.messages[1].content;
        assert!(typo_user.contains("読み: ニホンゴ"));
        assert!(typo_user.contains("生ローマ字: nihongp"));
        assert!(typo_user.contains("ひらがなに小さな誤りがあるかもしれない。文脈で直して"));
        assert_eq!(clean_body.response_format.kind, typo_body.response_format.kind);
        assert_eq!(
            clean_body.response_format.json_schema.name,
            typo_body.response_format.json_schema.name
        );

        // Jinen/Zenz special-token prompt format:
        // Clean without left context -> \u{EE00}ニホンゴ\u{EE01} (no raw_romaji)
        let jz_clean = build_jinen_zenz_prompt(&ConversionRequest::new("にほんご"));
        assert_eq!(jz_clean, "\u{EE00}ニホンゴ\u{EE01}");
        assert!(!jz_clean.contains("nihongp"));

        // Clean with left context -> \u{EE02}今日は\u{EE00}ニホンゴ\u{EE01}
        let jz_ctx = build_jinen_zenz_prompt(&ConversionRequest {
            reading: "にほんご".into(),
            left_context: "今日は".into(),
            max_candidates: 3,
            raw_romaji: None,
            romaji_cost: 0.0,
        });
        assert_eq!(jz_ctx, "\u{EE02}今日は\u{EE00}ニホンゴ\u{EE01}");

        // Suspicious -> includes raw_romaji in context prefix, keeps \u{EE00}ニホンゴ\u{EE01}
        let jz_typo = build_jinen_zenz_prompt(&typo_req);
        assert_eq!(jz_typo, "\u{EE02}[raw:nihongp]\u{EE00}ニホンゴ\u{EE01}");
    }
}
