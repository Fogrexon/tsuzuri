//! Signed auto-updater core for Tsuzuri (manifest verification, download, backup, and rollback).
//!
//! Contract agreed with `packaging/updater/README.md` (v1):
//! - Default manifest URL: `https://github.com/Fogrexon/tsuzuri/releases/latest/download/latest.json`
//! - Detached manifest signature URL: `<manifest_url>.sig` (standard base64 of 64-byte raw Ed25519
//!   signature over exact `latest.json` bytes including trailing newline).
//! - Manifest JSON schema (v1):
//!   ```json
//!   {
//!     "version": "0.3.0",
//!     "notes": "...",
//!     "pub_date": "2026-12-26T08:00:00Z",
//!     "windows-x86_64": {
//!       "url": "https://github.com/Fogrexon/tsuzuri/releases/download/v0.3.0/Tsuzuri-Setup-0.3.0.exe",
//!       "sha256": "<lowercase 64-char hex>",
//!       "size": 108119594,
//!       "signature": "<standard base64 of 64-byte Ed25519 signature over installer bytes>"
//!     }
//!   }
//!   ```
//! - Verification sequence:
//!   1. Download `latest.json` raw bytes and `latest.json.sig`.
//!   2. Verify `latest.json.sig` against raw `latest.json` bytes using the embedded Ed25519 public key.
//!   3. Parse JSON and compare SemVer (`manifest.version > current_version`).
//!   4. Download installer to `.part`, verify exact byte `size`, lowercase `sha256`, and Ed25519
//!      `windows-x86_64.signature` over the full installer bytes before atomic rename.
//!   5. Back up existing `tsuzuri-win.exe` and `tsuzuri_tsf.dll` before applying `/S` installer;
//!      roll back on failure without touching `%APPDATA%\tsuzuri` user config or learning dictionary.

use std::cmp::Ordering;
use std::collections::HashMap;
use std::fmt;
use std::fs::{self, File};
use std::io::{self, Read, Write};
use std::path::{Path, PathBuf};
use std::time::{Duration, SystemTime, UNIX_EPOCH};

use base64::engine::general_purpose::STANDARD as BASE64_STANDARD;
use base64::Engine as _;
use ed25519_dalek::{Signature, VerifyingKey};
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};
use thiserror::Error;
use tracing::info;

/// Fixed public GitHub Release manifest URL for Tsuzuri auto-updates.
pub const DEFAULT_MANIFEST_URL: &str =
    "https://github.com/Fogrexon/tsuzuri/releases/latest/download/latest.json";

/// Default background update check interval in hours.
pub const DEFAULT_CHECK_INTERVAL_HOURS: u64 = 24;

/// Current Tsuzuri application version from Cargo workspace metadata.
pub const CURRENT_APP_VERSION: &str = env!("CARGO_PKG_VERSION");

/// Embedded Ed25519 public key (raw 32 bytes, standard base64) sourced directly
/// from `packaging/updater/ed25519-public-key.txt` (single source of truth).
pub const EMBEDDED_UPDATE_PUBLIC_KEY_RAW: &str =
    include_str!("../../../packaging/updater/ed25519-public-key.txt");

/// Maximum manifest size accepted over HTTP (1 MiB).
const MAX_MANIFEST_BYTES: usize = 1024 * 1024;
/// Maximum detached signature text size accepted over HTTP (4 KiB).
const MAX_SIG_BYTES: usize = 4096;

/// Auto-update configuration (`[update]` in `tsuzuri.toml`).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct UpdateConfig {
    /// Automatically check for updates in the background at startup and every `check_interval_hours`.
    pub auto_check: bool,
    /// Automatically download and apply verified updates when found (default: `false`, manual apply).
    pub auto_apply: bool,
    /// Optional override for `latest.json` URL (defaults to [`DEFAULT_MANIFEST_URL`]).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub manifest_url: Option<String>,
    /// Periodic check interval in hours (default: 24).
    pub check_interval_hours: u64,
    /// Optional Ed25519 public key override (base64) for local/CI E2E testing only.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub public_key_override: Option<String>,
}

impl Default for UpdateConfig {
    fn default() -> Self {
        Self {
            auto_check: true,
            auto_apply: false,
            manifest_url: None,
            check_interval_hours: DEFAULT_CHECK_INTERVAL_HOURS,
            public_key_override: None,
        }
    }
}

impl UpdateConfig {
    /// Returns the effective manifest URL (configured override or [`DEFAULT_MANIFEST_URL`]).
    pub fn effective_manifest_url(&self) -> &str {
        self.manifest_url
            .as_deref()
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .unwrap_or(DEFAULT_MANIFEST_URL)
    }

    /// Returns the effective check interval (clamped to at least 1 hour).
    pub fn effective_check_interval(&self) -> Duration {
        let hours = self.check_interval_hours.max(1);
        Duration::from_secs(hours.saturating_mul(3600))
    }

    /// Parses and returns the active Ed25519 verifying key (embedded key by default).
    pub fn verifying_key(&self) -> Result<VerifyingKey, UpdateError> {
        let raw = self
            .public_key_override
            .as_deref()
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .unwrap_or(EMBEDDED_UPDATE_PUBLIC_KEY_RAW);
        parse_public_key_b64(raw)
    }
}

/// Errors produced during update checking, verification, download, or backup/rollback.
#[derive(Debug, Error)]
pub enum UpdateError {
    #[error("invalid public key: {0}")]
    InvalidPublicKey(String),
    #[error("invalid Ed25519 signature ({target}): {detail}")]
    InvalidSignature { target: String, detail: String },
    #[error("invalid manifest: {0}")]
    InvalidManifest(String),
    #[error("invalid semver '{0}'")]
    InvalidVersion(String),
    #[error("HTTP request failed for {url}: {message}")]
    Http { url: String, message: String },
    #[error("installer size mismatch: expected {expected} bytes, actual {actual} bytes")]
    SizeMismatch { expected: u64, actual: u64 },
    #[error("installer SHA-256 mismatch: expected {expected}, actual {actual}")]
    ChecksumMismatch { expected: String, actual: String },
    #[error("I/O error for {path}: {source}")]
    Io {
        path: PathBuf,
        #[source]
        source: io::Error,
    },
    #[error("update application failed: {0}")]
    ApplyFailed(String),
}

/// Minimal SemVer value supporting `MAJOR.MINOR.PATCH[-PRERELEASE]` and optional leading `v`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SemVer {
    pub major: u64,
    pub minor: u64,
    pub patch: u64,
    pub pre: Option<String>,
}

impl SemVer {
    pub fn parse(raw: &str) -> Result<Self, UpdateError> {
        let trimmed = raw.trim();
        let without_v = trimmed.strip_prefix('v').unwrap_or(trimmed);
        // Strip optional build metadata (+...)
        let without_build = without_v.split('+').next().unwrap_or("");
        let (core, pre) = match without_build.split_once('-') {
            Some((c, p)) if !p.is_empty() => (c, Some(p.to_string())),
            Some(_) => return Err(UpdateError::InvalidVersion(raw.to_string())),
            None => (without_build, None),
        };
        let mut parts = core.split('.');
        let major = parts
            .next()
            .and_then(|s| s.parse::<u64>().ok())
            .ok_or_else(|| UpdateError::InvalidVersion(raw.to_string()))?;
        let minor = parts
            .next()
            .and_then(|s| s.parse::<u64>().ok())
            .ok_or_else(|| UpdateError::InvalidVersion(raw.to_string()))?;
        let patch = parts
            .next()
            .and_then(|s| s.parse::<u64>().ok())
            .ok_or_else(|| UpdateError::InvalidVersion(raw.to_string()))?;
        if parts.next().is_some() {
            return Err(UpdateError::InvalidVersion(raw.to_string()));
        }
        Ok(Self {
            major,
            minor,
            patch,
            pre,
        })
    }
}

impl Ord for SemVer {
    fn cmp(&self, other: &Self) -> Ordering {
        (self.major, self.minor, self.patch)
            .cmp(&(other.major, other.minor, other.patch))
            .then_with(|| match (&self.pre, &other.pre) {
                (None, None) => Ordering::Equal,
                // Release > prerelease per SemVer 2.0.0
                (None, Some(_)) => Ordering::Greater,
                (Some(_), None) => Ordering::Less,
                (Some(a), Some(b)) => compare_prerelease(a, b),
            })
    }
}

impl PartialOrd for SemVer {
    fn partial_cmp(&self, other: &Self) -> Option<Ordering> {
        Some(self.cmp(other))
    }
}

fn compare_prerelease(a: &str, b: &str) -> Ordering {
    let mut ia = a.split('.');
    let mut ib = b.split('.');
    loop {
        match (ia.next(), ib.next()) {
            (None, None) => return Ordering::Equal,
            (None, Some(_)) => return Ordering::Less,
            (Some(_), None) => return Ordering::Greater,
            (Some(sa), Some(sb)) => {
                let ord = match (sa.parse::<u64>(), sb.parse::<u64>()) {
                    (Ok(na), Ok(nb)) => na.cmp(&nb),
                    (Ok(_), Err(_)) => Ordering::Less,
                    (Err(_), Ok(_)) => Ordering::Greater,
                    (Err(_), Err(_)) => sa.cmp(sb),
                };
                if ord != Ordering::Equal {
                    return ord;
                }
            }
        }
    }
}

/// Returns `true` iff `candidate` is strictly newer than `current` under SemVer 2.0.0.
pub fn is_newer_version(current: &str, candidate: &str) -> Result<bool, UpdateError> {
    let cur = SemVer::parse(current)?;
    let cand = SemVer::parse(candidate)?;
    Ok(cand > cur)
}

/// Single platform installer entry inside `latest.json`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct PlatformArtifact {
    pub url: String,
    pub sha256: String,
    pub size: u64,
    pub signature: String,
    /// Optional expected lowercase SHA-256 hex digest of the installed TSF DLL (`tsuzuri_tsf*.dll`).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub tsf_dll_sha256: Option<String>,
}

/// Auto-update manifest (`latest.json`, schema v1).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct UpdateManifest {
    pub version: String,
    #[serde(default)]
    pub notes: String,
    #[serde(default)]
    pub pub_date: String,
    /// Primary v1 top-level entry (`"windows-x86_64"`).
    #[serde(rename = "windows-x86_64", default)]
    pub windows_x86_64: Option<PlatformArtifact>,
    /// Optional fallback for nested `"platforms": { "windows-x86_64": ... }` manifests.
    #[serde(default)]
    pub platforms: Option<HashMap<String, PlatformArtifact>>,
}

impl UpdateManifest {
    /// Extracts and validates the `windows-x86_64` installer artifact entry.
    pub fn windows_artifact(&self) -> Result<&PlatformArtifact, UpdateError> {
        let art = self
            .windows_x86_64
            .as_ref()
            .or_else(|| self.platforms.as_ref().and_then(|m| m.get("windows-x86_64")))
            .ok_or_else(|| {
                UpdateError::InvalidManifest("missing 'windows-x86_64' artifact entry".to_string())
            })?;

        if art.url.trim().is_empty() {
            return Err(UpdateError::InvalidManifest(
                "windows-x86_64.url must be non-empty".to_string(),
            ));
        }
        let sha = art.sha256.trim();
        if sha.len() != 64 || !sha.bytes().all(|b| b.is_ascii_hexdigit()) {
            return Err(UpdateError::InvalidManifest(
                "windows-x86_64.sha256 must be a 64-character hex digest".to_string(),
            ));
        }
        if art.size == 0 {
            return Err(UpdateError::InvalidManifest(
                "windows-x86_64.size must be > 0".to_string(),
            ));
        }
        if art.signature.trim().is_empty() {
            return Err(UpdateError::InvalidManifest(
                "windows-x86_64.signature must be non-empty".to_string(),
            ));
        }
        Ok(art)
    }
}

/// Verified available update ready for notification and installation.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct AvailableUpdate {
    pub version: String,
    pub notes: String,
    pub pub_date: String,
    pub artifact: PlatformArtifact,
}

/// Result of checking a remote manifest against the running application version.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum UpdateCheckOutcome {
    UpToDate {
        current_version: String,
        latest_version: String,
    },
    UpdateAvailable(AvailableUpdate),
}

/// Shared UI state snapshot representing the updater's current status.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub enum UpdateState {
    #[default]
    Idle,
    Checking,
    UpToDate {
        current_version: String,
        latest_version: String,
        checked_at_epoch_secs: u64,
    },
    Available(AvailableUpdate),
    Downloading {
        version: String,
    },
    Applying {
        version: String,
    },
    Error {
        message: String,
    },
}

impl UpdateState {
    pub fn available_update(&self) -> Option<&AvailableUpdate> {
        match self {
            Self::Available(u) => Some(u),
            _ => None,
        }
    }

    /// Concise Japanese status line for system tray and settings UI,
    /// always displaying the running version alongside the latest check result.
    pub fn summary_line(&self, current_version: &str) -> String {
        match self {
            Self::Idle => format!("現在: v{current_version}（未確認）"),
            Self::Checking => format!("現在: v{current_version}（更新を確認中...）"),
            Self::UpToDate { latest_version, .. } => {
                format!("現在: v{current_version} / 最新: v{latest_version}（最新です）")
            }
            Self::Available(u) => {
                let first_line = u
                    .notes
                    .lines()
                    .map(str::trim)
                    .find(|l| !l.is_empty())
                    .unwrap_or("");
                if first_line.is_empty() {
                    format!("現在: v{current_version} / 最新: v{}（更新あり）", u.version)
                } else {
                    let preview: String = first_line.chars().take(60).collect();
                    format!(
                        "現在: v{current_version} / 最新: v{}（更新あり）— {preview}",
                        u.version
                    )
                }
            }
            Self::Downloading { version } => {
                format!("現在: v{current_version} → v{version} をダウンロード・検証中...")
            }
            Self::Applying { version } => {
                format!("現在: v{current_version} → v{version} を適用中...")
            }
            Self::Error { message } => {
                let preview: String = message.chars().take(80).collect();
                format!("現在: v{current_version} / 更新エラー: {preview}")
            }
        }
    }
}

/// Parses a raw 32-byte Ed25519 public key encoded as standard base64 (ignoring
/// leading/trailing whitespace and `#` comment lines).
pub fn parse_public_key_b64(raw_text: &str) -> Result<VerifyingKey, UpdateError> {
    let key_line = raw_text
        .lines()
        .map(str::trim)
        .find(|line| !line.is_empty() && !line.starts_with('#'))
        .ok_or_else(|| UpdateError::InvalidPublicKey("empty public key text".to_string()))?;

    let decoded = BASE64_STANDARD
        .decode(key_line)
        .map_err(|e| UpdateError::InvalidPublicKey(format!("base64 decode failed: {e}")))?;

    let key_bytes: [u8; 32] = decoded.try_into().map_err(|v: Vec<u8>| {
        UpdateError::InvalidPublicKey(format!(
            "expected 32 raw Ed25519 public key bytes, got {}",
            v.len()
        ))
    })?;

    VerifyingKey::from_bytes(&key_bytes)
        .map_err(|e| UpdateError::InvalidPublicKey(format!("invalid Ed25519 key: {e}")))
}

/// Verifies a standard base64-encoded 64-byte raw Ed25519 signature over `message`
/// using strict RFC 8032 verification (`verify_strict`).
pub fn verify_ed25519_bytes(
    pubkey: &VerifyingKey,
    message: &[u8],
    sig_b64: &str,
    target_label: &str,
) -> Result<(), UpdateError> {
    let cleaned = sig_b64.trim();
    let decoded = BASE64_STANDARD.decode(cleaned).map_err(|e| {
        UpdateError::InvalidSignature {
            target: target_label.to_string(),
            detail: format!("base64 decode failed: {e}"),
        }
    })?;

    let sig_bytes: [u8; 64] = decoded.try_into().map_err(|v: Vec<u8>| {
        UpdateError::InvalidSignature {
            target: target_label.to_string(),
            detail: format!("expected 64 Ed25519 signature bytes, got {}", v.len()),
        }
    })?;

    let signature = Signature::from_bytes(&sig_bytes);
    pubkey
        .verify_strict(message, &signature)
        .map_err(|e| UpdateError::InvalidSignature {
            target: target_label.to_string(),
            detail: e.to_string(),
        })
}

/// Verifies `latest.json.sig` against the exact raw bytes of `latest.json` BEFORE
/// parsing the JSON payload, then validates required manifest fields.
pub fn verify_manifest_and_parse(
    raw_manifest_bytes: &[u8],
    manifest_sig_b64: &str,
    pubkey: &VerifyingKey,
) -> Result<UpdateManifest, UpdateError> {
    verify_ed25519_bytes(pubkey, raw_manifest_bytes, manifest_sig_b64, "latest.json")?;

    let manifest: UpdateManifest = serde_json::from_slice(raw_manifest_bytes)
        .map_err(|e| UpdateError::InvalidManifest(format!("JSON parse failed: {e}")))?;

    // Validate SemVer and windows-x86_64 artifact structure eagerly.
    let _ = SemVer::parse(&manifest.version)?;
    let _ = manifest.windows_artifact()?;
    Ok(manifest)
}

fn hex_lower(bytes: &[u8]) -> String {
    const LUT: &[u8; 16] = b"0123456789abcdef";
    let mut out = String::with_capacity(bytes.len() * 2);
    for &b in bytes {
        out.push(LUT[(b >> 4) as usize] as char);
        out.push(LUT[(b & 0x0F) as usize] as char);
    }
    out
}

/// Verifies an installer file on disk against expected byte `size`, lowercase `sha256`,
/// and Ed25519 `signature` over the exact file bytes.
pub fn verify_installer_file(
    installer_path: &Path,
    artifact: &PlatformArtifact,
    pubkey: &VerifyingKey,
) -> Result<(), UpdateError> {
    let meta = fs::metadata(installer_path).map_err(|source| UpdateError::Io {
        path: installer_path.to_path_buf(),
        source,
    })?;
    let actual_size = meta.len();
    if actual_size != artifact.size {
        return Err(UpdateError::SizeMismatch {
            expected: artifact.size,
            actual: actual_size,
        });
    }

    let bytes = fs::read(installer_path).map_err(|source| UpdateError::Io {
        path: installer_path.to_path_buf(),
        source,
    })?;

    let mut hasher = Sha256::new();
    hasher.update(&bytes);
    let actual_sha = hex_lower(&hasher.finalize());
    let expected_sha = artifact.sha256.trim().to_ascii_lowercase();
    if actual_sha != expected_sha {
        return Err(UpdateError::ChecksumMismatch {
            expected: expected_sha,
            actual: actual_sha,
        });
    }

    verify_ed25519_bytes(pubkey, &bytes, &artifact.signature, "installer")?;
    Ok(())
}

/// Derives the detached signature URL (`<manifest_url>.sig`) while preserving any query string.
pub fn signature_url_for_manifest(manifest_url: &str) -> String {
    match manifest_url.split_once('?') {
        Some((base, query)) => format!("{base}.sig?{query}"),
        None => format!("{manifest_url}.sig"),
    }
}

/// Extracts a safe installer filename from a download URL or falls back to `Tsuzuri-Setup-<ver>.exe`.
pub fn installer_filename_for(version: &str, url: &str) -> String {
    let without_query = url.split('?').next().unwrap_or(url);
    let candidate = without_query.rsplit('/').next().unwrap_or("");
    if !candidate.is_empty()
        && candidate.ends_with(".exe")
        && candidate
            .chars()
            .all(|c| c.is_ascii_alphanumeric() || matches!(c, '.' | '-' | '_'))
    {
        candidate.to_string()
    } else {
        let clean_ver: String = version
            .chars()
            .filter(|c| c.is_ascii_alphanumeric() || matches!(c, '.' | '-' | '_'))
            .collect();
        format!("Tsuzuri-Setup-{clean_ver}.exe")
    }
}

/// HTTP client for checking `latest.json` (+ `latest.json.sig`) and downloading verified installers.
#[derive(Debug, Clone)]
pub struct UpdateClient {
    manifest_url: String,
    public_key: VerifyingKey,
    connect_timeout: Duration,
    read_timeout: Duration,
}

impl UpdateClient {
    pub fn from_config(cfg: &UpdateConfig) -> Result<Self, UpdateError> {
        Ok(Self {
            manifest_url: cfg.effective_manifest_url().to_string(),
            public_key: cfg.verifying_key()?,
            connect_timeout: Duration::from_secs(15),
            read_timeout: Duration::from_secs(300),
        })
    }

    pub fn new(manifest_url: impl Into<String>, public_key: VerifyingKey) -> Self {
        Self {
            manifest_url: manifest_url.into(),
            public_key,
            connect_timeout: Duration::from_secs(15),
            read_timeout: Duration::from_secs(300),
        }
    }

    pub fn manifest_url(&self) -> &str {
        &self.manifest_url
    }

    fn fetch_bounded_bytes(&self, url: &str, max_bytes: usize) -> Result<Vec<u8>, UpdateError> {
        let agent = ureq::AgentBuilder::new()
            .timeout_connect(self.connect_timeout)
            .timeout_read(Duration::from_secs(30))
            .build();
        let resp = agent.get(url).call().map_err(|e| UpdateError::Http {
            url: url.to_string(),
            message: e.to_string(),
        })?;
        let mut reader = resp.into_reader().take((max_bytes + 1) as u64);
        let mut buf = Vec::new();
        reader.read_to_end(&mut buf).map_err(|e| UpdateError::Http {
            url: url.to_string(),
            message: e.to_string(),
        })?;
        if buf.len() > max_bytes {
            return Err(UpdateError::Http {
                url: url.to_string(),
                message: format!("response exceeded limit of {max_bytes} bytes"),
            });
        }
        Ok(buf)
    }

    /// Fetches `latest.json` and `latest.json.sig`, verifies the detached signature BEFORE
    /// parsing JSON, and compares the remote version against `current_version`.
    pub fn check_for_update(&self, current_version: &str) -> Result<UpdateCheckOutcome, UpdateError> {
        let sig_url = signature_url_for_manifest(&self.manifest_url);
        let raw_manifest = self.fetch_bounded_bytes(&self.manifest_url, MAX_MANIFEST_BYTES)?;
        let raw_sig = self.fetch_bounded_bytes(&sig_url, MAX_SIG_BYTES)?;
        let sig_text = String::from_utf8(raw_sig).map_err(|e| UpdateError::InvalidSignature {
            target: "latest.json.sig".to_string(),
            detail: format!("non-UTF8 signature text: {e}"),
        })?;

        let manifest = verify_manifest_and_parse(&raw_manifest, &sig_text, &self.public_key)?;
        let artifact = manifest.windows_artifact()?.clone();

        if is_newer_version(current_version, &manifest.version)? {
            Ok(UpdateCheckOutcome::UpdateAvailable(AvailableUpdate {
                version: manifest.version,
                notes: manifest.notes,
                pub_date: manifest.pub_date,
                artifact,
            }))
        } else {
            Ok(UpdateCheckOutcome::UpToDate {
                current_version: current_version.to_string(),
                latest_version: manifest.version,
            })
        }
    }

    /// Downloads the installer for `update` into `dest_dir`, verifies exact `size`,
    /// `sha256`, and Ed25519 `signature`, and atomically renames it into place.
    /// Any verification or I/O failure deletes the temporary `.part` file.
    pub fn download_verified_installer(
        &self,
        update: &AvailableUpdate,
        dest_dir: &Path,
    ) -> Result<PathBuf, UpdateError> {
        fs::create_dir_all(dest_dir).map_err(|source| UpdateError::Io {
            path: dest_dir.to_path_buf(),
            source,
        })?;

        let file_name = installer_filename_for(&update.version, &update.artifact.url);
        let final_path = dest_dir.join(&file_name);
        let part_path = dest_dir.join(format!("{file_name}.part"));

        let agent = ureq::AgentBuilder::new()
            .timeout_connect(self.connect_timeout)
            .timeout_read(self.read_timeout)
            .build();

        let resp = agent
            .get(&update.artifact.url)
            .call()
            .map_err(|e| UpdateError::Http {
                url: update.artifact.url.clone(),
                message: e.to_string(),
            })?;

        let mut reader = resp.into_reader();
        let mut part_file = File::create(&part_path).map_err(|source| UpdateError::Io {
            path: part_path.clone(),
            source,
        })?;

        let mut buf = [0u8; 64 * 1024];
        let mut written: u64 = 0;
        let max_allowed = update.artifact.size.saturating_add(1);

        loop {
            let n = match reader.read(&mut buf) {
                Ok(0) => break,
                Ok(n) => n,
                Err(e) => {
                    let _ = fs::remove_file(&part_path);
                    return Err(UpdateError::Http {
                        url: update.artifact.url.clone(),
                        message: e.to_string(),
                    });
                }
            };
            written = written.saturating_add(n as u64);
            if written >= max_allowed {
                let _ = fs::remove_file(&part_path);
                return Err(UpdateError::SizeMismatch {
                    expected: update.artifact.size,
                    actual: written,
                });
            }
            if let Err(source) = part_file.write_all(&buf[..n]) {
                let _ = fs::remove_file(&part_path);
                return Err(UpdateError::Io {
                    path: part_path,
                    source,
                });
            }
        }
        if let Err(source) = part_file.flush() {
            let _ = fs::remove_file(&part_path);
            return Err(UpdateError::Io {
                path: part_path,
                source,
            });
        }
        drop(part_file);

        if let Err(err) = verify_installer_file(&part_path, &update.artifact, &self.public_key) {
            let _ = fs::remove_file(&part_path);
            return Err(err);
        }

        if final_path.exists() {
            let _ = fs::remove_file(&final_path);
        }
        fs::rename(&part_path, &final_path).map_err(|source| {
            let _ = fs::remove_file(&part_path);
            UpdateError::Io {
                path: final_path.clone(),
                source,
            }
        })?;

        info!(
            version = %update.version,
            path = %final_path.display(),
            bytes = update.artifact.size,
            "verified update installer downloaded"
        );
        Ok(final_path)
    }
}

/// Binary filenames backed up before applying an update and restored on rollback.
/// User config (`%APPDATA%\tsuzuri\tsuzuri.toml`) and learning dictionary (`learning.json`)
/// live outside `install_dir` and are NEVER touched by backup/rollback.
pub const BACKUP_BINARY_NAMES: &[&str] = &["tsuzuri-win.exe", "tsuzuri_tsf.dll"];

/// Snapshot of backed-up pre-update binaries (`tsuzuri-win.exe`, registered `tsuzuri_tsf*.dll`).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct UpdateBackup {
    pub install_dir: PathBuf,
    pub backup_dir: PathBuf,
    pub backed_up_files: Vec<String>,
    /// Actual registered TSF DLL path prior to the update (from `HKLM\Software\Tsuzuri\TsfDll`
    /// or fallback `<install_dir>\tsuzuri_tsf.dll`).
    pub original_tsf_dll_path: Option<PathBuf>,
    /// SHA-256 hex digest of the backed-up TSF DLL for post-rollback verification.
    pub original_tsf_dll_sha256: Option<String>,
    /// Installed application version prior to the update (for registry restoration on rollback).
    pub previous_version: Option<String>,
}

impl UpdateBackup {
    /// Copies existing Tsuzuri binaries from `install_dir` into `backup_dir` using
    /// `<install_dir>\tsuzuri_tsf.dll` as the default TSF DLL path.
    pub fn create(install_dir: &Path, backup_dir: &Path) -> Result<Self, UpdateError> {
        let default_tsf = install_dir.join("tsuzuri_tsf.dll");
        Self::create_with_context(install_dir, &default_tsf, None, backup_dir)
    }

    /// Copies existing `tsuzuri-win.exe` and the currently registered TSF DLL (`tsf_dll_path`,
    /// which may be versioned such as `tsuzuri_tsf-0.3.1.dll`) into `backup_dir`, recording
    /// its path, SHA-256, and `previous_version` for lock-safe rollback.
    pub fn create_with_context(
        install_dir: &Path,
        tsf_dll_path: &Path,
        previous_version: Option<String>,
        backup_dir: &Path,
    ) -> Result<Self, UpdateError> {
        fs::create_dir_all(backup_dir).map_err(|source| UpdateError::Io {
            path: backup_dir.to_path_buf(),
            source,
        })?;

        let mut backed_up_files = Vec::new();

        let exe_src = install_dir.join("tsuzuri-win.exe");
        if exe_src.exists() {
            let dst = backup_dir.join("tsuzuri-win.exe");
            fs::copy(&exe_src, &dst).map_err(|source| UpdateError::Io { path: dst, source })?;
            backed_up_files.push("tsuzuri-win.exe".to_string());
        }

        let mut original_tsf_dll_path = None;
        let mut original_tsf_dll_sha256 = None;
        if tsf_dll_path.exists() {
            let dst = backup_dir.join("tsuzuri_tsf.dll");
            fs::copy(tsf_dll_path, &dst).map_err(|source| UpdateError::Io {
                path: dst.clone(),
                source,
            })?;
            let bytes = fs::read(&dst).map_err(|source| UpdateError::Io { path: dst, source })?;
            let mut hasher = Sha256::new();
            hasher.update(&bytes);
            original_tsf_dll_sha256 = Some(hex_lower(&hasher.finalize()));
            original_tsf_dll_path = Some(tsf_dll_path.to_path_buf());
            backed_up_files.push("tsuzuri_tsf.dll".to_string());
        }

        Ok(Self {
            install_dir: install_dir.to_path_buf(),
            backup_dir: backup_dir.to_path_buf(),
            backed_up_files,
            original_tsf_dll_path,
            original_tsf_dll_sha256,
            previous_version,
        })
    }

    /// Restores all backed-up binaries directly into `install_dir`.
    pub fn restore(&self) -> Result<Vec<PathBuf>, UpdateError> {
        let mut restored = Vec::new();
        for name in &self.backed_up_files {
            let src = self.backup_dir.join(name);
            if src.exists() {
                let dst = if name == "tsuzuri_tsf.dll" {
                    self.original_tsf_dll_path
                        .clone()
                        .unwrap_or_else(|| self.install_dir.join(name))
                } else {
                    self.install_dir.join(name)
                };
                fs::copy(&src, &dst).map_err(|source| UpdateError::Io {
                    path: dst.clone(),
                    source,
                })?;
                restored.push(dst);
            }
        }
        Ok(restored)
    }

    /// Restores the backed-up TSF DLL using `try_copy`, trying the original registered path
    /// first and falling back to unused `tsuzuri_tsf-rollback-<n>.dll` names when the
    /// original path is locked by another process (e.g. `explorer.exe` / `powershell.exe`).
    pub fn restore_tsf_dll_with_fallback<F>(
        &self,
        mut try_copy: F,
    ) -> Result<PathBuf, UpdateError>
    where
        F: FnMut(&Path, &Path) -> io::Result<()>,
    {
        let backup_tsf = self.backup_dir.join("tsuzuri_tsf.dll");
        if !backup_tsf.exists() {
            return Err(UpdateError::ApplyFailed(
                "バックアップに tsuzuri_tsf.dll が存在しません".to_string(),
            ));
        }

        let preferred = self
            .original_tsf_dll_path
            .clone()
            .unwrap_or_else(|| self.install_dir.join("tsuzuri_tsf.dll"));

        if try_copy(&backup_tsf, &preferred).is_ok() {
            return Ok(preferred);
        }

        let mut last_err = None;
        for n in 1..=99u32 {
            let candidate = self
                .install_dir
                .join(format!("tsuzuri_tsf-rollback-{n}.dll"));
            match try_copy(&backup_tsf, &candidate) {
                Ok(()) => return Ok(candidate),
                Err(e) => last_err = Some((candidate, e)),
            }
        }

        let (path, source) = last_err.unwrap_or_else(|| {
            (
                preferred,
                io::Error::new(io::ErrorKind::Other, "failed to restore TSF DLL"),
            )
        });
        Err(UpdateError::Io { path, source })
    }
}

/// Complete post-install health observation including registered TSF DLL integrity.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PostInstallHealth<'a> {
    pub expected_version: &'a str,
    pub installed_version: Option<&'a str>,
    pub installer_exit_code: i32,
    pub new_app_launched_ok: bool,
    pub registered_tsf_dll_path: Option<&'a str>,
    pub inproc_server32_path: Option<&'a str>,
    pub registered_tsf_dll_sha256: Option<&'a str>,
    pub expected_tsf_dll_sha256: Option<&'a str>,
}

/// Evaluates full post-install health including installer exit code, version match,
/// app launch stability, and registered TSF DLL existence / registration / SHA-256.
pub fn evaluate_post_install_health_ex(h: &PostInstallHealth<'_>) -> RollbackDecision {
    let base = evaluate_post_install_health(
        h.expected_version,
        h.installed_version,
        h.installer_exit_code,
        h.new_app_launched_ok,
    );
    if base != RollbackDecision::Success {
        return base;
    }

    let Some(reg_path) = h.registered_tsf_dll_path.map(str::trim).filter(|s| !s.is_empty()) else {
        return RollbackDecision::Rollback {
            reason: "登録済み TSF DLL パスを確認できませんでした".to_string(),
        };
    };

    let Some(actual_sha) = h
        .registered_tsf_dll_sha256
        .map(|s| s.trim().to_ascii_lowercase())
        .filter(|s| s.len() == 64)
    else {
        return RollbackDecision::Rollback {
            reason: format!(
                "登録済み TSF DLL の実ファイルまたは SHA-256 を確認できませんでした ({reg_path})"
            ),
        };
    };

    if let Some(inproc) = h.inproc_server32_path.map(str::trim).filter(|s| !s.is_empty()) {
        if !inproc.eq_ignore_ascii_case(reg_path) {
            return RollbackDecision::Rollback {
                reason: format!(
                    "TSF DLL 登録パスが不一致です (TsfDll={reg_path}, InprocServer32={inproc})"
                ),
            };
        }
    }

    if let Some(expected_sha) = h
        .expected_tsf_dll_sha256
        .map(|s| s.trim().to_ascii_lowercase())
        .filter(|s| !s.is_empty())
    {
        if actual_sha != expected_sha {
            return RollbackDecision::Rollback {
                reason: format!(
                    "登録済み TSF DLL の SHA-256 が新版と一致しません (expected={expected_sha}, actual={actual_sha})"
                ),
            };
        }
    }

    RollbackDecision::Success
}

/// Post-install verification verdict controlling whether to keep the new version or roll back.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum RollbackDecision {
    Success,
    Rollback { reason: String },
}

impl fmt::Display for RollbackDecision {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Success => write!(f, "success"),
            Self::Rollback { reason } => write!(f, "rollback: {reason}"),
        }
    }
}

/// Pure, OS-independent post-install health evaluation deciding whether rollback is required.
pub fn evaluate_post_install_health(
    expected_version: &str,
    installed_version: Option<&str>,
    installer_exit_code: i32,
    new_app_launched_ok: bool,
) -> RollbackDecision {
    if installer_exit_code != 0 {
        return RollbackDecision::Rollback {
            reason: format!("インストーラが異常終了しました (exit code={installer_exit_code})"),
        };
    }
    match installed_version.map(str::trim) {
        Some(actual) if !actual.is_empty() => {
            let exp_sv = SemVer::parse(expected_version).ok();
            let act_sv = SemVer::parse(actual).ok();
            if exp_sv.is_none() || exp_sv != act_sv {
                return RollbackDecision::Rollback {
                    reason: format!(
                        "インストール済みバージョンが一致しません (expected={expected_version}, actual={actual})"
                    ),
                };
            }
        }
        _ => {
            return RollbackDecision::Rollback {
                reason: format!(
                    "インストール済みバージョンを確認できませんでした (expected={expected_version})"
                ),
            };
        }
    }
    if !new_app_launched_ok {
        return RollbackDecision::Rollback {
            reason: format!("新版 v{expected_version} の起動確認に失敗しました"),
        };
    }
    RollbackDecision::Success
}

/// Parses the stdout of `tsuzuri-win --version` (e.g. `"tsuzuri-win 0.3.1\n"`) into `"0.3.1"`.
pub fn parse_cli_version_output(stdout: &str) -> Option<String> {
    let token = stdout
        .split_whitespace()
        .last()
        .map(str::trim)
        .filter(|s| !s.is_empty())?;
    SemVer::parse(token).ok()?;
    Some(token.strip_prefix('v').unwrap_or(token).to_string())
}

/// Returns current UNIX timestamp in seconds.
pub fn now_epoch_secs() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_secs())
        .unwrap_or(0)
}

#[cfg(test)]
mod tests {
    use super::*;
    use ed25519_dalek::{Signer, SigningKey};
    use std::io::{BufRead, BufReader};
    use std::net::TcpListener;
    use std::thread;

    fn test_signing_key() -> SigningKey {
        // Deterministic test-only seed (NEVER used in production).
        SigningKey::from_bytes(&[0x42u8; 32])
    }

    fn sign_b64(sk: &SigningKey, data: &[u8]) -> String {
        let sig = sk.sign(data);
        BASE64_STANDARD.encode(sig.to_bytes())
    }

    fn sha256_hex(data: &[u8]) -> String {
        let mut h = Sha256::new();
        h.update(data);
        hex_lower(&h.finalize())
    }

    fn unique_temp_dir(label: &str) -> PathBuf {
        let dir = std::env::temp_dir().join(format!(
            "tsuzuri_updater_{label}_{}_{}",
            std::process::id(),
            SystemTime::now()
                .duration_since(UNIX_EPOCH)
                .unwrap()
                .as_nanos()
        ));
        fs::create_dir_all(&dir).unwrap();
        dir
    }

    #[test]
    fn embedded_public_key_matches_release_contract_and_parses() {
        assert_eq!(
            EMBEDDED_UPDATE_PUBLIC_KEY_RAW.trim(),
            "kNkSLJQUf/n70yj7cNzMYWSJdo8NOb5wOurmVC7sYaY="
        );
        let vk = parse_public_key_b64(EMBEDDED_UPDATE_PUBLIC_KEY_RAW).expect("valid embedded key");
        assert_eq!(vk.to_bytes().len(), 32);

        // Comments and blank lines are ignored.
        let with_comments = format!("# comment\n\n  {}  \n", EMBEDDED_UPDATE_PUBLIC_KEY_RAW.trim());
        let vk2 = parse_public_key_b64(&with_comments).expect("valid commented key");
        assert_eq!(vk.to_bytes(), vk2.to_bytes());
    }

    #[test]
    fn semver_parsing_and_comparison_handles_upgrades_downgrades_and_prerelease() {
        assert!(is_newer_version("0.3.0", "0.3.1").unwrap());
        assert!(is_newer_version("0.3.0", "v0.4.0").unwrap());
        assert!(is_newer_version("0.3.1-rc.1", "0.3.1").unwrap());
        assert!(is_newer_version("0.3.1-rc.1", "0.3.1-rc.2").unwrap());
        assert!(!is_newer_version("0.3.0", "0.3.0").unwrap());
        assert!(!is_newer_version("0.3.0", "0.2.9").unwrap());
        assert!(!is_newer_version("0.3.1", "0.3.1-rc.9").unwrap());
        assert!(is_newer_version("0.3.0", "not-a-ver").is_err());

        assert_eq!(
            parse_cli_version_output("tsuzuri-win 0.3.1\n").as_deref(),
            Some("0.3.1")
        );
        assert_eq!(parse_cli_version_output("invalid"), None);
    }

    #[test]
    fn manifest_signature_and_schema_verification_accepts_v1_and_rejects_tampering() {
        let sk = test_signing_key();
        let vk = sk.verifying_key();
        let installer_bytes = b"fake-nsis-installer-payload-v0.3.1";
        let manifest_json = serde_json::json!({
            "version": "0.3.1",
            "notes": "Bug fixes and updater",
            "pub_date": "2026-12-26T08:00:00Z",
            "windows-x86_64": {
                "url": "https://github.com/Fogrexon/tsuzuri/releases/download/v0.3.1/Tsuzuri-Setup-0.3.1.exe",
                "sha256": sha256_hex(installer_bytes),
                "size": installer_bytes.len(),
                "signature": sign_b64(&sk, installer_bytes),
            }
        });
        let raw_bytes = format!("{}\n", serde_json::to_string_pretty(&manifest_json).unwrap())
            .into_bytes();
        let sig_b64 = sign_b64(&sk, &raw_bytes);

        let parsed = verify_manifest_and_parse(&raw_bytes, &sig_b64, &vk).expect("valid manifest");
        assert_eq!(parsed.version, "0.3.1");
        assert_eq!(parsed.windows_artifact().unwrap().size, installer_bytes.len() as u64);

        // Tampering a single byte in manifest MUST fail before JSON parse.
        let mut tampered = raw_bytes.clone();
        tampered[10] ^= 0x01;
        assert!(matches!(
            verify_manifest_and_parse(&tampered, &sig_b64, &vk),
            Err(UpdateError::InvalidSignature { .. })
        ));

        // Wrong public key MUST fail.
        let wrong_vk = SigningKey::from_bytes(&[0x99u8; 32]).verifying_key();
        assert!(matches!(
            verify_manifest_and_parse(&raw_bytes, &sig_b64, &wrong_vk),
            Err(UpdateError::InvalidSignature { .. })
        ));

        // Fallback nested `platforms` schema is also accepted when validly signed.
        let nested_json = serde_json::json!({
            "version": "0.3.2",
            "notes": "nested",
            "pub_date": "2026-12-26T09:00:00Z",
            "platforms": {
                "windows-x86_64": {
                    "url": "https://example.invalid/Tsuzuri-Setup-0.3.2.exe",
                    "sha256": sha256_hex(installer_bytes),
                    "size": installer_bytes.len(),
                    "signature": sign_b64(&sk, installer_bytes),
                }
            }
        });
        let nested_bytes = serde_json::to_vec(&nested_json).unwrap();
        let nested_sig = sign_b64(&sk, &nested_bytes);
        let parsed_nested =
            verify_manifest_and_parse(&nested_bytes, &nested_sig, &vk).expect("valid nested");
        assert_eq!(parsed_nested.windows_artifact().unwrap().url, "https://example.invalid/Tsuzuri-Setup-0.3.2.exe");
    }

    #[test]
    fn installer_verification_checks_size_sha256_and_ed25519_signature() {
        let dir = unique_temp_dir("verify_installer");
        let path = dir.join("Tsuzuri-Setup-0.3.1.exe");
        let sk = test_signing_key();
        let vk = sk.verifying_key();
        let bytes = b"signed-installer-binary-content";
        fs::write(&path, bytes).unwrap();

        let good = PlatformArtifact {
            url: "https://example.invalid/Tsuzuri-Setup-0.3.1.exe".to_string(),
            sha256: sha256_hex(bytes),
            size: bytes.len() as u64,
            signature: sign_b64(&sk, bytes),
            tsf_dll_sha256: None,
        };
        verify_installer_file(&path, &good, &vk).expect("valid installer passes");

        // Size mismatch
        let mut bad_size = good.clone();
        bad_size.size += 1;
        assert!(matches!(
            verify_installer_file(&path, &bad_size, &vk),
            Err(UpdateError::SizeMismatch { .. })
        ));

        // SHA-256 mismatch
        let mut bad_sha = good.clone();
        bad_sha.sha256 = "0".repeat(64);
        assert!(matches!(
            verify_installer_file(&path, &bad_sha, &vk),
            Err(UpdateError::ChecksumMismatch { .. })
        ));

        // Signature mismatch (even when size & sha256 match!)
        let mut bad_sig = good.clone();
        bad_sig.signature = sign_b64(&sk, b"different-bytes");
        assert!(matches!(
            verify_installer_file(&path, &bad_sig, &vk),
            Err(UpdateError::InvalidSignature { .. })
        ));

        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn update_client_roundtrip_check_and_verified_download_against_mock_http() {
        let sk = test_signing_key();
        let vk = sk.verifying_key();
        let installer_bytes = b"MZ-dummy-tsuzuri-setup-0.3.1-payload".to_vec();
        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let addr = listener.local_addr().unwrap();

        let installer_url = format!("http://{addr}/Tsuzuri-Setup-0.3.1.exe");
        let manifest_json = serde_json::json!({
            "version": "0.3.1",
            "notes": "Auto-update test release",
            "pub_date": "2026-12-26T08:30:00Z",
            "windows-x86_64": {
                "url": installer_url,
                "sha256": sha256_hex(&installer_bytes),
                "size": installer_bytes.len(),
                "signature": sign_b64(&sk, &installer_bytes),
            }
        });
        let raw_manifest = format!("{}\n", serde_json::to_string_pretty(&manifest_json).unwrap())
            .into_bytes();
        let raw_sig = format!("{}\n", sign_b64(&sk, &raw_manifest)).into_bytes();

        let srv_manifest = raw_manifest.clone();
        let srv_sig = raw_sig.clone();
        let srv_installer = installer_bytes.clone();

        let handle = thread::spawn(move || {
            for _ in 0..3 {
                let (mut stream, _) = listener.accept().unwrap();
                let mut reader = BufReader::new(stream.try_clone().unwrap());
                let mut req_line = String::new();
                reader.read_line(&mut req_line).unwrap();
                let path = req_line.split_whitespace().nth(1).unwrap_or("/");
                loop {
                    let mut h = String::new();
                    reader.read_line(&mut h).unwrap();
                    if h.trim().is_empty() {
                        break;
                    }
                }
                let (status, body): (&str, &[u8]) = match path {
                    "/latest.json" => ("200 OK", &srv_manifest),
                    "/latest.json.sig" => ("200 OK", &srv_sig),
                    "/Tsuzuri-Setup-0.3.1.exe" => ("200 OK", &srv_installer),
                    _ => ("404 Not Found", b"not found"),
                };
                let resp = format!(
                    "HTTP/1.1 {status}\r\nContent-Length: {}\r\nConnection: close\r\n\r\n",
                    body.len()
                );
                stream.write_all(resp.as_bytes()).unwrap();
                stream.write_all(body).unwrap();
            }
        });

        let client = UpdateClient::new(format!("http://{addr}/latest.json"), vk);
        let outcome = client.check_for_update("0.3.0").expect("check update");
        let avail = match outcome {
            UpdateCheckOutcome::UpdateAvailable(u) => u,
            other => panic!("expected UpdateAvailable, got {other:?}"),
        };
        assert_eq!(avail.version, "0.3.1");
        assert_eq!(avail.notes, "Auto-update test release");

        let dl_dir = unique_temp_dir("dl_ok");
        let downloaded = client
            .download_verified_installer(&avail, &dl_dir)
            .expect("download & verify");
        assert_eq!(fs::read(&downloaded).unwrap(), installer_bytes);
        assert!(!dl_dir.join("Tsuzuri-Setup-0.3.1.exe.part").exists());

        handle.join().unwrap();
        let _ = fs::remove_dir_all(&dl_dir);
    }

    #[test]
    fn backup_restore_and_rollback_decision_preserve_old_binaries() {
        let root = unique_temp_dir("rollback");
        let install_dir = root.join("install");
        let backup_dir = root.join("backup");
        fs::create_dir_all(&install_dir).unwrap();

        fs::write(install_dir.join("tsuzuri-win.exe"), b"old-exe-v0.3.0").unwrap();
        fs::write(install_dir.join("tsuzuri_tsf.dll"), b"old-dll-v0.3.0").unwrap();

        let backup = UpdateBackup::create(&install_dir, &backup_dir).expect("create backup");
        assert_eq!(backup.backed_up_files.len(), 2);

        // Simulate broken upgrade overwriting install_dir binaries.
        fs::write(install_dir.join("tsuzuri-win.exe"), b"broken-exe").unwrap();
        fs::write(install_dir.join("tsuzuri_tsf.dll"), b"broken-dll").unwrap();

        // Health checks covering every rollback trigger.
        assert!(matches!(
            evaluate_post_install_health("0.3.1", Some("0.3.1"), 1, true),
            RollbackDecision::Rollback { .. }
        ));
        assert!(matches!(
            evaluate_post_install_health("0.3.1", Some("0.3.0"), 0, true),
            RollbackDecision::Rollback { .. }
        ));
        assert!(matches!(
            evaluate_post_install_health("0.3.1", None, 0, true),
            RollbackDecision::Rollback { .. }
        ));
        assert!(matches!(
            evaluate_post_install_health("0.3.1", Some("0.3.1"), 0, false),
            RollbackDecision::Rollback { .. }
        ));
        assert_eq!(
            evaluate_post_install_health("0.3.1", Some("0.3.1"), 0, true),
            RollbackDecision::Success
        );

        let restored = backup.restore().expect("restore backup");
        assert_eq!(restored.len(), 2);
        assert_eq!(
            fs::read(install_dir.join("tsuzuri-win.exe")).unwrap(),
            b"old-exe-v0.3.0"
        );
        assert_eq!(
            fs::read(install_dir.join("tsuzuri_tsf.dll")).unwrap(),
            b"old-dll-v0.3.0"
        );

        let _ = fs::remove_dir_all(&root);
    }

    #[test]
    fn locked_tsf_dll_rollback_uses_fallback_name_and_health_checks_tsf_sha256() {
        let root = unique_temp_dir("locked_tsf_rb");
        let install_dir = root.join("install");
        let backup_dir = root.join("backup");
        fs::create_dir_all(&install_dir).unwrap();

        let versioned_tsf = install_dir.join("tsuzuri_tsf-0.3.1.dll");
        fs::write(install_dir.join("tsuzuri-win.exe"), b"old-exe-0.3.1").unwrap();
        fs::write(&versioned_tsf, b"old-tsf-dll-0.3.1").unwrap();

        let backup = UpdateBackup::create_with_context(
            &install_dir,
            &versioned_tsf,
            Some("0.3.1".to_string()),
            &backup_dir,
        )
        .expect("backup versioned tsf");
        assert_eq!(backup.original_tsf_dll_path.as_deref(), Some(versioned_tsf.as_path()));
        let expected_old_sha = sha256_hex(b"old-tsf-dll-0.3.1");
        assert_eq!(
            backup.original_tsf_dll_sha256.as_deref(),
            Some(expected_old_sha.as_str())
        );

        // Simulate original path AND rollback-1 both locked; rollback-2 succeeds.
        let locked_1 = install_dir.join("tsuzuri_tsf-rollback-1.dll");
        let restored_path = backup
            .restore_tsf_dll_with_fallback(|src, dst| {
                if dst == versioned_tsf || dst == locked_1 {
                    Err(io::Error::new(io::ErrorKind::PermissionDenied, "file locked"))
                } else {
                    fs::copy(src, dst).map(|_| ())
                }
            })
            .expect("fallback restore succeeds");
        assert_eq!(
            restored_path,
            install_dir.join("tsuzuri_tsf-rollback-2.dll")
        );
        assert_eq!(fs::read(&restored_path).unwrap(), b"old-tsf-dll-0.3.1");

        // Post-install health check verifies TSF DLL SHA-256 and InprocServer32 consistency.
        let new_sha = sha256_hex(b"new-tsf-dll-0.3.2");
        let ok_health = PostInstallHealth {
            expected_version: "0.3.2",
            installed_version: Some("0.3.2"),
            installer_exit_code: 0,
            new_app_launched_ok: true,
            registered_tsf_dll_path: Some(r"C:\Program Files\Tsuzuri\tsuzuri_tsf-0.3.2.dll"),
            inproc_server32_path: Some(r"C:\Program Files\Tsuzuri\tsuzuri_tsf-0.3.2.dll"),
            registered_tsf_dll_sha256: Some(&new_sha),
            expected_tsf_dll_sha256: Some(&new_sha),
        };
        assert_eq!(
            evaluate_post_install_health_ex(&ok_health),
            RollbackDecision::Success
        );

        let mut wrong_sha = ok_health.clone();
        wrong_sha.registered_tsf_dll_sha256 = Some(&expected_old_sha);
        assert!(matches!(
            evaluate_post_install_health_ex(&wrong_sha),
            RollbackDecision::Rollback { .. }
        ));

        let mut wrong_inproc = ok_health.clone();
        wrong_inproc.inproc_server32_path = Some(r"C:\Program Files\Tsuzuri\tsuzuri_tsf.dll");
        assert!(matches!(
            evaluate_post_install_health_ex(&wrong_inproc),
            RollbackDecision::Rollback { .. }
        ));

        let mut missing_sha = ok_health.clone();
        missing_sha.registered_tsf_dll_sha256 = None;
        assert!(matches!(
            evaluate_post_install_health_ex(&missing_sha),
            RollbackDecision::Rollback { .. }
        ));

        let _ = fs::remove_dir_all(&root);
    }

    #[test]
    fn update_state_summary_line_always_shows_current_and_latest_version() {
        assert_eq!(
            UpdateState::Idle.summary_line("0.3.3"),
            "現在: v0.3.3（未確認）"
        );
        assert_eq!(
            UpdateState::Checking.summary_line("0.3.3"),
            "現在: v0.3.3（更新を確認中...）"
        );
        assert_eq!(
            UpdateState::UpToDate {
                current_version: "0.3.3".into(),
                latest_version: "0.3.3".into(),
                checked_at_epoch_secs: 0,
            }
            .summary_line("0.3.3"),
            "現在: v0.3.3 / 最新: v0.3.3（最新です）"
        );

        let avail = AvailableUpdate {
            version: "0.3.4".into(),
            notes: "バグ修正".into(),
            pub_date: "2026-12-28T00:00:00Z".into(),
            artifact: PlatformArtifact {
                url: "https://example.invalid/Tsuzuri-Setup-0.3.4.exe".into(),
                sha256: "0".repeat(64),
                size: 100,
                signature: "AAAA".into(),
                tsf_dll_sha256: None,
            },
        };
        assert_eq!(
            UpdateState::Available(avail.clone()).summary_line("0.3.3"),
            "現在: v0.3.3 / 最新: v0.3.4（更新あり）— バグ修正"
        );
        let mut avail_no_notes = avail;
        avail_no_notes.notes.clear();
        assert_eq!(
            UpdateState::Available(avail_no_notes).summary_line("0.3.3"),
            "現在: v0.3.3 / 最新: v0.3.4（更新あり）"
        );
        assert!(UpdateState::Downloading {
            version: "0.3.4".into()
        }
        .summary_line("0.3.3")
        .contains("現在: v0.3.3"));
        assert!(UpdateState::Applying {
            version: "0.3.4".into()
        }
        .summary_line("0.3.3")
        .contains("現在: v0.3.3"));
        assert!(UpdateState::Error {
            message: "timeout".into()
        }
        .summary_line("0.3.3")
        .contains("現在: v0.3.3"));
    }
}
