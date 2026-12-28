//! Platform-independent settings form model, validation, privacy warnings, and
//! TOML persistence helpers for the Tsuzuri Settings window.
//!
//! IMPORTANT:
//! - No default endpoint URL, model name, or download URL is ever hardcoded into
//!   `TsuzuriConfig`. Empty form fields remain `None` (falling back to `FixedDummy`
//!   or explicit sidecar config errors).
//! - API keys are never written to logs and are redacted in `Debug` output.

use std::fmt;
use std::path::{Path, PathBuf};

use tsuzuri_core::{
    default_config_path, is_remote_endpoint, ConfigError, EnterBehavior, PromptFormat,
    TsuzuriConfig,
};

/// Remote-endpoint privacy notice displayed in the Settings UI.
pub const REMOTE_PRIVACY_WARNING: &str =
    "注意: リモートエンドポイント（外部 URL）設定時は、打鍵内容（読み・文脈）が外部サーバーへ送信されます。未設定時はオフライン FixedDummy で動作します。";

/// Reference-only model guidance text shown in the Settings window (never auto-filled as defaults).
pub const RECOMMENDED_MODEL_HINT: &str =
    "推奨例: zenz-v3.2-small-tsuzuri-typo (Q8_0 GGUF, 98,973,216B, sha256: 6cab42967311391b77b2327ebe52179ee5e4d1fd8e98f3e9fdb1f836aa8e6b04) / フォールバック例: jinen-v2-small (Q8_0)。private Release URL は認証なし DL 不可のため取得先 URL は手動設定してください。";

/// Formats the Settings window title bar including the current app version.
pub fn format_settings_window_title(version: &str) -> String {
    format!("Tsuzuri 設定 — v{version}")
}

/// Formats the prominent version header label shown at the top of the Settings window.
pub fn format_settings_version_label(version: &str) -> String {
    format!("バージョン: v{version}")
}

/// Formats the system tray icon tooltip (`NOTIFYICONDATAW.szTip`, max 127 UTF-16 chars).
pub fn format_tray_tooltip(version: &str) -> String {
    format!("Tsuzuri v{version} 日本語入力（右クリックで設定・更新・切替・終了）")
}

/// Formats the top disabled version header item in the system tray context menu.
pub fn format_tray_version_menu_item(version: &str) -> String {
    format!("Tsuzuri v{version}")
}

/// Editable string/bool fields corresponding 1-to-1 with the Win32 Settings window controls.
#[derive(Clone, PartialEq, Eq)]
pub struct SettingsFormData {
    // Engine (OpenAI-compatible)
    pub endpoint: String,
    pub model: String,
    pub prompt_format: PromptFormat,
    pub api_key: String,
    pub timeout_ms: String,
    // Sidecar (local llama.cpp)
    pub sidecar_enabled: bool,
    pub sidecar_binary_path: String,
    pub sidecar_model_path: String,
    pub sidecar_model_url: String,
    pub sidecar_model_sha256: String,
    pub sidecar_host: String,
    pub sidecar_port: String,
    pub sidecar_extra_args: String,
    // Input & Learning
    pub enter_behavior: EnterBehavior,
    pub learning_enabled: bool,
    // Auto-update
    pub update_auto_check: bool,
    pub update_auto_apply: bool,
}

impl fmt::Debug for SettingsFormData {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("SettingsFormData")
            .field("endpoint", &self.endpoint)
            .field("model", &self.model)
            .field("prompt_format", &self.prompt_format)
            .field(
                "api_key",
                &if self.api_key.is_empty() {
                    ""
                } else {
                    "[REDACTED]"
                },
            )
            .field("timeout_ms", &self.timeout_ms)
            .field("sidecar_enabled", &self.sidecar_enabled)
            .field("sidecar_binary_path", &self.sidecar_binary_path)
            .field("sidecar_model_path", &self.sidecar_model_path)
            .field("sidecar_model_url", &self.sidecar_model_url)
            .field("sidecar_model_sha256", &self.sidecar_model_sha256)
            .field("sidecar_host", &self.sidecar_host)
            .field("sidecar_port", &self.sidecar_port)
            .field("enter_behavior", &self.enter_behavior)
            .field("learning_enabled", &self.learning_enabled)
            .field("update_auto_check", &self.update_auto_check)
            .field("update_auto_apply", &self.update_auto_apply)
            .finish()
    }
}

fn opt_str(s: &str) -> Option<String> {
    let t = s.trim();
    if t.is_empty() {
        None
    } else {
        Some(t.to_string())
    }
}

fn opt_path(s: &str) -> Option<PathBuf> {
    opt_str(s).map(PathBuf::from)
}

impl SettingsFormData {
    pub fn from_config(cfg: &TsuzuriConfig) -> Self {
        Self {
            endpoint: cfg.engine.endpoint.clone().unwrap_or_default(),
            model: cfg.engine.model.clone().unwrap_or_default(),
            prompt_format: cfg.engine.prompt_format,
            api_key: cfg.engine.api_key.clone().unwrap_or_default(),
            timeout_ms: cfg.engine.timeout_ms.to_string(),
            sidecar_enabled: cfg.sidecar.enabled,
            sidecar_binary_path: cfg
                .sidecar
                .binary_path
                .as_ref()
                .map(|p| p.display().to_string())
                .unwrap_or_default(),
            sidecar_model_path: cfg
                .sidecar
                .model_path
                .as_ref()
                .map(|p| p.display().to_string())
                .unwrap_or_default(),
            sidecar_model_url: cfg.sidecar.model_download_url.clone().unwrap_or_default(),
            sidecar_model_sha256: cfg.sidecar.model_sha256.clone().unwrap_or_default(),
            sidecar_host: cfg.sidecar.host.clone(),
            sidecar_port: if cfg.sidecar.port == 0 {
                String::new()
            } else {
                cfg.sidecar.port.to_string()
            },
            sidecar_extra_args: cfg.sidecar.extra_args.join(" "),
            enter_behavior: cfg.input.enter_behavior,
            learning_enabled: cfg.learning.enabled,
            update_auto_check: cfg.update.auto_check,
            update_auto_apply: cfg.update.auto_apply,
        }
    }

    /// Returns `true` when the currently entered endpoint targets a non-loopback remote host.
    pub fn is_remote_selected(&self) -> bool {
        let ep = self.endpoint.trim();
        !ep.is_empty() && is_remote_endpoint(ep)
    }

    /// Validates form inputs and produces an updated [`TsuzuriConfig`] preserving
    /// unrelated sections (`test`, `input.max_candidates`, etc.).
    pub fn apply_to_config(&self, base: &TsuzuriConfig) -> Result<TsuzuriConfig, String> {
        let mut out = base.clone();

        out.engine.endpoint = opt_str(&self.endpoint);
        out.engine.model = opt_str(&self.model);
        out.engine.prompt_format = self.prompt_format;
        out.engine.api_key = opt_str(&self.api_key);

        let timeout_trimmed = self.timeout_ms.trim();
        if !timeout_trimmed.is_empty() {
            out.engine.timeout_ms = timeout_trimmed
                .parse::<u64>()
                .map_err(|_| format!("タイムアウト値が不正です: '{timeout_trimmed}'"))?;
        }

        out.sidecar.enabled = self.sidecar_enabled;
        out.sidecar.binary_path = opt_path(&self.sidecar_binary_path);
        out.sidecar.model_path = opt_path(&self.sidecar_model_path);
        out.sidecar.model_download_url = opt_str(&self.sidecar_model_url);
        out.sidecar.model_sha256 = opt_str(&self.sidecar_model_sha256);

        let host_trimmed = self.sidecar_host.trim();
        out.sidecar.host = if host_trimmed.is_empty() {
            "127.0.0.1".to_string()
        } else {
            host_trimmed.to_string()
        };

        let port_trimmed = self.sidecar_port.trim();
        out.sidecar.port = if port_trimmed.is_empty() {
            0
        } else {
            port_trimmed
                .parse::<u16>()
                .map_err(|_| format!("サイドカーポート番号が不正です: '{port_trimmed}'"))?
        };

        out.sidecar.extra_args = self
            .sidecar_extra_args
            .split_whitespace()
            .map(str::to_string)
            .collect();

        out.input.enter_behavior = self.enter_behavior;
        out.learning.enabled = self.learning_enabled;
        out.update.auto_check = self.update_auto_check;
        out.update.auto_apply = self.update_auto_apply;

        Ok(out)
    }
}

/// Resolves the target config file path used by the Settings UI:
/// explicit override -> `%APPDATA%\tsuzuri\tsuzuri.toml` (or XDG equivalent) -> `./tsuzuri.toml`.
pub fn resolve_settings_save_path(explicit: Option<&Path>) -> PathBuf {
    if let Some(p) = explicit {
        return p.to_path_buf();
    }
    default_config_path().unwrap_or_else(|| PathBuf::from("tsuzuri.toml"))
}

/// Validates and saves form settings into `target_path`.
pub fn save_settings_form(
    form: &SettingsFormData,
    base: &TsuzuriConfig,
    target_path: &Path,
) -> Result<TsuzuriConfig, String> {
    let updated = form.apply_to_config(base)?;
    updated
        .save_to_path(target_path)
        .map_err(|e: ConfigError| e.to_string())?;
    Ok(updated)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn default_form_has_no_hardcoded_endpoint_or_model() {
        let cfg = TsuzuriConfig::default();
        let form = SettingsFormData::from_config(&cfg);
        assert!(form.endpoint.is_empty());
        assert!(form.model.is_empty());
        assert!(form.sidecar_model_path.is_empty());
        assert!(form.sidecar_model_url.is_empty());
        assert!(!form.is_remote_selected());
        assert!(form.update_auto_check);
        assert!(!form.update_auto_apply);
    }

    #[test]
    fn roundtrips_form_to_toml_file_and_detects_remote_privacy_warning() {
        let unique = format!(
            "tsuzuri_settings_test_{}_{}.toml",
            std::process::id(),
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .unwrap()
                .as_nanos()
        );
        let path = std::env::temp_dir().join(unique);

        let base = TsuzuriConfig::default();
        let mut form = SettingsFormData::from_config(&base);
        form.endpoint = "https://remote.example.invalid/v1".into();
        form.model = "custom-model".into();
        form.prompt_format = PromptFormat::JinenZenz;
        form.api_key = "sk-test-redact-me".into();
        form.sidecar_enabled = true;
        form.sidecar_port = "18080".into();
        form.sidecar_extra_args = "--ctx-size 512 -ngl 99".into();
        form.learning_enabled = false;
        form.update_auto_check = false;
        form.update_auto_apply = true;

        assert!(form.is_remote_selected());
        let dbg_str = format!("{form:?}");
        assert!(!dbg_str.contains("sk-test-redact-me"));
        assert!(dbg_str.contains("[REDACTED]"));

        save_settings_form(&form, &base, &path).expect("save form");
        let reloaded = TsuzuriConfig::load(Some(&path)).expect("reload saved toml");

        assert_eq!(
            reloaded.engine.endpoint.as_deref(),
            Some("https://remote.example.invalid/v1")
        );
        assert_eq!(reloaded.engine.model.as_deref(), Some("custom-model"));
        assert_eq!(reloaded.engine.prompt_format, PromptFormat::JinenZenz);
        assert!(reloaded.sidecar.enabled);
        assert_eq!(reloaded.sidecar.port, 18080);
        assert_eq!(reloaded.sidecar.extra_args, vec!["--ctx-size", "512", "-ngl", "99"]);
        assert!(!reloaded.learning.enabled);
        assert!(!reloaded.update.auto_check);
        assert!(reloaded.update.auto_apply);

        let _ = std::fs::remove_file(&path);
    }

    #[test]
    fn rejects_invalid_port_and_timeout() {
        let base = TsuzuriConfig::default();
        let mut form = SettingsFormData::from_config(&base);
        form.sidecar_port = "not-a-port".into();
        assert!(form.apply_to_config(&base).is_err());

        form.sidecar_port = "18080".into();
        form.timeout_ms = "abc".into();
        assert!(form.apply_to_config(&base).is_err());
    }

    #[test]
    fn version_display_strings_include_current_version_and_fit_tray_tooltip_limit() {
        let ver = tsuzuri_core::CURRENT_APP_VERSION;
        let title = format_settings_window_title(ver);
        let label = format_settings_version_label(ver);
        let tip = format_tray_tooltip(ver);
        let menu = format_tray_version_menu_item(ver);

        assert_eq!(title, format!("Tsuzuri 設定 — v{ver}"));
        assert_eq!(label, format!("バージョン: v{ver}"));
        assert!(tip.starts_with(&format!("Tsuzuri v{ver}")));
        assert!(
            tip.encode_utf16().count() < 128,
            "NOTIFYICONDATAW.szTip must fit within 127 UTF-16 code units"
        );
        assert_eq!(menu, format!("Tsuzuri v{ver}"));
    }
}
