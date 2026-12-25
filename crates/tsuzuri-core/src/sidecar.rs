//! `llama.cpp` sidecar lifecycle manager & config-driven GGUF model downloader.
//!
//! Responsibilities:
//! - Automatic model download when `model_path` does not yet exist and
//!   `model_download_url` is configured (streamed to `.part`, verified against
//!   configured SHA-256 digest, atomically renamed).
//! - **Zero hardcoded model names, URLs, or SHA-256 digests.** Everything comes
//!   from `tsuzuri.toml` (`[sidecar]`) or `TSUZURI_SIDECAR_*` environment variables.
//! - Explicit errors on download failure or checksum mismatch — NEVER silently
//!   switches to another model.
//! - Spawning `llama-server` (or configured sidecar binary), waiting for `/health`,
//!   background liveness/health watchdog with bounded automatic restarts, status
//!   reporting, and clean shutdown on `stop()` / `Drop`.

use std::fmt;
use std::fs::{self, File};
use std::io::{self, Read, Write};
use std::path::{Path, PathBuf};
use std::process::{Child, Command, Stdio};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};
use std::thread::{self, JoinHandle};
use std::time::{Duration, Instant};

use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};
use thiserror::Error;
use tracing::{error, info, warn};

/// Sidecar configuration (`[sidecar]` in `tsuzuri.toml`).
///
/// All paths, URLs, and hashes default to `None` (never hardcoded in code).
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(default)]
pub struct SidecarConfig {
    /// Enable managed llama.cpp sidecar startup and health watchdog (default: `false`).
    pub enabled: bool,
    /// Path to `llama-server` executable (e.g. `llama-server.exe`).
    pub binary_path: Option<PathBuf>,
    /// Local path where the GGUF model file is stored / loaded from.
    pub model_path: Option<PathBuf>,
    /// Optional download URL used ONLY if `model_path` does not exist yet.
    pub model_download_url: Option<String>,
    /// Optional expected lowercase SHA-256 hex digest of the model file.
    pub model_sha256: Option<String>,
    /// Bind host passed to `--host` (loopback only by default).
    pub host: String,
    /// Bind port passed to `--port` (must be non-zero when sidecar is enabled).
    pub port: u16,
    /// Additional CLI arguments passed to the sidecar (e.g. `["--ctx-size", "512", "-ngl", "99"]`).
    pub extra_args: Vec<String>,
    /// Health check polling interval in milliseconds.
    pub health_interval_ms: u64,
    /// Startup readiness wait timeout in milliseconds.
    pub startup_timeout_ms: u64,
    /// Maximum automatic restart attempts performed by the watchdog.
    pub max_restarts: u32,
    /// Download HTTP timeout in seconds.
    pub download_timeout_secs: u64,
}

impl Default for SidecarConfig {
    fn default() -> Self {
        Self {
            enabled: false,
            binary_path: None,
            model_path: None,
            model_download_url: None,
            model_sha256: None,
            host: "127.0.0.1".to_string(),
            port: 0,
            extra_args: Vec::new(),
            health_interval_ms: 2_000,
            startup_timeout_ms: 30_000,
            max_restarts: 3,
            download_timeout_secs: 300,
        }
    }
}

impl SidecarConfig {
    /// Returns the base HTTP endpoint (`http://<host>:<port>`) when port > 0.
    pub fn endpoint_url(&self) -> Option<String> {
        if self.port == 0 || self.host.trim().is_empty() {
            None
        } else {
            Some(format!("http://{}:{}", self.host.trim(), self.port))
        }
    }

    pub fn health_url(&self) -> Option<String> {
        self.endpoint_url().map(|ep| format!("{ep}/health"))
    }
}

/// Runtime status snapshot of the managed sidecar for CLI/UI display.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum SidecarState {
    Stopped,
    DownloadingModel {
        url: String,
        destination: PathBuf,
    },
    Starting {
        pid: u32,
    },
    Healthy {
        pid: u32,
        endpoint: String,
        restarts: u32,
    },
    Restarting {
        attempt: u32,
        reason: String,
    },
    Failed {
        reason: String,
    },
}

impl fmt::Display for SidecarState {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Stopped => write!(f, "stopped"),
            Self::DownloadingModel { url, destination } => {
                write!(f, "downloading {} -> {}", url, destination.display())
            }
            Self::Starting { pid } => write!(f, "starting (pid={pid})"),
            Self::Healthy {
                pid,
                endpoint,
                restarts,
            } => write!(f, "healthy (pid={pid}, endpoint={endpoint}, restarts={restarts})"),
            Self::Restarting { attempt, reason } => {
                write!(f, "restarting (attempt={attempt}, reason={reason})")
            }
            Self::Failed { reason } => write!(f, "failed ({reason})"),
        }
    }
}

#[derive(Debug, Error)]
pub enum SidecarError {
    #[error("invalid sidecar configuration: {0}")]
    InvalidConfig(String),
    #[error("model file not found at {path} and no model_download_url configured")]
    ModelNotFound { path: PathBuf },
    #[error("failed to download model from {url}: {message}")]
    DownloadFailed { url: String, message: String },
    #[error("model SHA-256 mismatch for {path}: expected {expected}, actual {actual}")]
    ChecksumMismatch {
        path: PathBuf,
        expected: String,
        actual: String,
    },
    #[error("failed to spawn sidecar binary {binary}: {source}")]
    SpawnFailed {
        binary: PathBuf,
        #[source]
        source: io::Error,
    },
    #[error("sidecar exited prematurely during startup (status={status})")]
    ExitedDuringStartup { status: String },
    #[error("sidecar failed to become healthy at {health_url} within {timeout_ms}ms")]
    StartupTimeout { health_url: String, timeout_ms: u64 },
    #[error("I/O error for {path}: {source}")]
    Io {
        path: PathBuf,
        #[source]
        source: io::Error,
    },
}

/// Computes the lowercase hexadecimal SHA-256 digest of a file on disk.
pub fn compute_file_sha256(path: &Path) -> Result<String, SidecarError> {
    let mut file = File::open(path).map_err(|source| SidecarError::Io {
        path: path.to_path_buf(),
        source,
    })?;
    let mut hasher = Sha256::new();
    let mut buf = [0u8; 64 * 1024];
    loop {
        let n = file.read(&mut buf).map_err(|source| SidecarError::Io {
            path: path.to_path_buf(),
            source,
        })?;
        if n == 0 {
            break;
        }
        hasher.update(&buf[..n]);
    }
    Ok(hex_lower(&hasher.finalize()))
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

/// Ensures the configured model file exists locally, downloading it from
/// `model_download_url` if absent and verifying `model_sha256` if provided.
///
/// Failures always return an explicit [`SidecarError`] and clean up partial files;
/// never silently substitutes another model.
pub fn ensure_model_ready(
    cfg: &SidecarConfig,
    state: Option<&Arc<Mutex<SidecarState>>>,
) -> Result<PathBuf, SidecarError> {
    let model_path = cfg.model_path.clone().ok_or_else(|| {
        SidecarError::InvalidConfig("sidecar.model_path must be configured".to_string())
    })?;
    let expected_sha = cfg
        .model_sha256
        .as_deref()
        .map(|s| s.trim().to_ascii_lowercase())
        .filter(|s| !s.is_empty());

    if model_path.exists() {
        if let Some(ref expected) = expected_sha {
            let actual = compute_file_sha256(&model_path)?;
            if &actual != expected {
                return Err(SidecarError::ChecksumMismatch {
                    path: model_path,
                    expected: expected.clone(),
                    actual,
                });
            }
            info!(path = %model_path.display(), sha256 = %actual, "existing model checksum verified");
        }
        return Ok(model_path);
    }

    let url = cfg
        .model_download_url
        .as_deref()
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .ok_or_else(|| SidecarError::ModelNotFound {
            path: model_path.clone(),
        })?
        .to_string();

    if let Some(st) = state {
        *st.lock().unwrap() = SidecarState::DownloadingModel {
            url: url.clone(),
            destination: model_path.clone(),
        };
    }

    info!(url = %url, path = %model_path.display(), "downloading configured model");

    if let Some(parent) = model_path.parent() {
        if !parent.as_os_str().is_empty() {
            fs::create_dir_all(parent).map_err(|source| SidecarError::Io {
                path: parent.to_path_buf(),
                source,
            })?;
        }
    }

    let part_path = model_path.with_extension("gguf.part");
    let timeout = Duration::from_secs(cfg.download_timeout_secs.max(10));
    let agent = ureq::AgentBuilder::new()
        .timeout_connect(Duration::from_secs(30))
        .timeout_read(timeout)
        .build();

    let resp = agent
        .get(&url)
        .call()
        .map_err(|err| SidecarError::DownloadFailed {
            url: url.clone(),
            message: err.to_string(),
        })?;

    let mut reader = resp.into_reader();
    let mut part_file = File::create(&part_path).map_err(|source| SidecarError::Io {
        path: part_path.clone(),
        source,
    })?;
    let mut hasher = Sha256::new();
    let mut buf = [0u8; 64 * 1024];
    let mut total_bytes: u64 = 0;

    loop {
        let n = match reader.read(&mut buf) {
            Ok(0) => break,
            Ok(n) => n,
            Err(err) => {
                let _ = fs::remove_file(&part_path);
                return Err(SidecarError::DownloadFailed {
                    url: url.clone(),
                    message: err.to_string(),
                });
            }
        };
        if let Err(err) = part_file.write_all(&buf[..n]) {
            let _ = fs::remove_file(&part_path);
            return Err(SidecarError::Io {
                path: part_path,
                source: err,
            });
        }
        hasher.update(&buf[..n]);
        total_bytes += n as u64;
    }

    if let Err(err) = part_file.flush() {
        let _ = fs::remove_file(&part_path);
        return Err(SidecarError::Io {
            path: part_path,
            source: err,
        });
    }
    drop(part_file);

    let actual_sha = hex_lower(&hasher.finalize());
    if let Some(ref expected) = expected_sha {
        if &actual_sha != expected {
            let _ = fs::remove_file(&part_path);
            return Err(SidecarError::ChecksumMismatch {
                path: model_path,
                expected: expected.clone(),
                actual: actual_sha,
            });
        }
    }

    fs::rename(&part_path, &model_path).map_err(|source| {
        let _ = fs::remove_file(&part_path);
        SidecarError::Io {
            path: model_path.clone(),
            source,
        }
    })?;

    info!(
        path = %model_path.display(),
        bytes = total_bytes,
        sha256 = %actual_sha,
        "model download completed"
    );
    Ok(model_path)
}

fn probe_health(health_url: &str, timeout_ms: u64) -> bool {
    let timeout = Duration::from_millis(timeout_ms.max(200));
    let agent = ureq::AgentBuilder::new()
        .timeout_connect(timeout)
        .timeout_read(timeout)
        .build();
    match agent.get(health_url).call() {
        Ok(resp) => resp.status() == 200,
        Err(_) => false,
    }
}

fn spawn_sidecar_process(cfg: &SidecarConfig, model_path: &Path) -> Result<Child, SidecarError> {
    let binary = cfg.binary_path.as_ref().ok_or_else(|| {
        SidecarError::InvalidConfig("sidecar.binary_path must be configured".to_string())
    })?;
    if cfg.port == 0 {
        return Err(SidecarError::InvalidConfig(
            "sidecar.port must be non-zero".to_string(),
        ));
    }

    let mut cmd = Command::new(binary);
    cmd.arg("-m")
        .arg(model_path)
        .arg("--host")
        .arg(cfg.host.trim())
        .arg("--port")
        .arg(cfg.port.to_string())
        .args(&cfg.extra_args)
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null());

    cmd.spawn().map_err(|source| SidecarError::SpawnFailed {
        binary: binary.clone(),
        source,
    })
}

fn wait_for_healthy(
    child: &mut Child,
    health_url: &str,
    timeout_ms: u64,
) -> Result<(), SidecarError> {
    let deadline = Instant::now() + Duration::from_millis(timeout_ms.max(500));
    loop {
        if let Ok(Some(status)) = child.try_wait() {
            return Err(SidecarError::ExitedDuringStartup {
                status: status.to_string(),
            });
        }
        if probe_health(health_url, 500) {
            return Ok(());
        }
        if Instant::now() >= deadline {
            return Err(SidecarError::StartupTimeout {
                health_url: health_url.to_string(),
                timeout_ms,
            });
        }
        thread::sleep(Duration::from_millis(100));
    }
}

/// Manages a resident `llama.cpp` sidecar child process with automatic health
/// monitoring, bounded auto-restart, status snapshots, and clean teardown.
pub struct SidecarManager {
    config: SidecarConfig,
    state: Arc<Mutex<SidecarState>>,
    stop_flag: Arc<AtomicBool>,
    child: Arc<Mutex<Option<Child>>>,
    watchdog: Option<JoinHandle<()>>,
}

impl SidecarManager {
    pub fn new(config: SidecarConfig) -> Self {
        Self {
            config,
            state: Arc::new(Mutex::new(SidecarState::Stopped)),
            stop_flag: Arc::new(AtomicBool::new(false)),
            child: Arc::new(Mutex::new(None)),
            watchdog: None,
        }
    }

    /// Returns a shareable handle to observe [`SidecarState`] from UI / logging layers.
    pub fn state_handle(&self) -> Arc<Mutex<SidecarState>> {
        Arc::clone(&self.state)
    }

    pub fn status(&self) -> SidecarState {
        self.state.lock().unwrap().clone()
    }

    /// Downloads the model if needed, spawns the sidecar, waits until `/health`
    /// returns 200, and launches the background liveness/restart watchdog.
    ///
    /// Returns the active base endpoint URL (`http://<host>:<port>`).
    pub fn start(&mut self) -> Result<String, SidecarError> {
        let endpoint = self.config.endpoint_url().ok_or_else(|| {
            SidecarError::InvalidConfig("sidecar.host and non-zero sidecar.port are required".into())
        })?;
        let health_url = self.config.health_url().unwrap();

        let model_path = match ensure_model_ready(&self.config, Some(&self.state)) {
            Ok(p) => p,
            Err(err) => {
                *self.state.lock().unwrap() = SidecarState::Failed {
                    reason: err.to_string(),
                };
                return Err(err);
            }
        };

        let mut child = match spawn_sidecar_process(&self.config, &model_path) {
            Ok(c) => c,
            Err(err) => {
                *self.state.lock().unwrap() = SidecarState::Failed {
                    reason: err.to_string(),
                };
                return Err(err);
            }
        };

        let pid = child.id();
        *self.state.lock().unwrap() = SidecarState::Starting { pid };

        if let Err(err) = wait_for_healthy(&mut child, &health_url, self.config.startup_timeout_ms) {
            let _ = child.kill();
            let _ = child.wait();
            *self.state.lock().unwrap() = SidecarState::Failed {
                reason: err.to_string(),
            };
            return Err(err);
        }

        *self.state.lock().unwrap() = SidecarState::Healthy {
            pid,
            endpoint: endpoint.clone(),
            restarts: 0,
        };
        *self.child.lock().unwrap() = Some(child);
        self.stop_flag.store(false, Ordering::SeqCst);

        info!(pid, endpoint = %endpoint, "sidecar started and healthy");

        // Launch background watchdog for liveness & health-check restart.
        let cfg = self.config.clone();
        let state_arc = Arc::clone(&self.state);
        let stop_arc = Arc::clone(&self.stop_flag);
        let child_arc = Arc::clone(&self.child);
        let ep_clone = endpoint.clone();

        self.watchdog = Some(thread::spawn(move || {
            let interval = Duration::from_millis(cfg.health_interval_ms.max(200));
            let mut restarts: u32 = 0;

            while !stop_arc.load(Ordering::SeqCst) {
                // Sleep in short slices so stop() returns promptly.
                let slice = Duration::from_millis(100);
                let mut slept = Duration::ZERO;
                while slept < interval {
                    if stop_arc.load(Ordering::SeqCst) {
                        return;
                    }
                    thread::sleep(slice.min(interval - slept));
                    slept += slice;
                }

                if stop_arc.load(Ordering::SeqCst) {
                    return;
                }

                let exited_reason: Option<String> = {
                    let mut guard = child_arc.lock().unwrap();
                    match guard.as_mut() {
                        Some(ch) => match ch.try_wait() {
                            Ok(Some(status)) => Some(format!("process exited ({status})")),
                            Ok(None) => None,
                            Err(e) => Some(format!("try_wait failed ({e})")),
                        },
                        None => Some("child handle missing".to_string()),
                    }
                };

                let unhealthy_reason = exited_reason.or_else(|| {
                    if probe_health(&health_url, 1000) {
                        None
                    } else {
                        Some(format!("health check failed at {health_url}"))
                    }
                });

                if let Some(reason) = unhealthy_reason {
                    if stop_arc.load(Ordering::SeqCst) {
                        return;
                    }
                    if restarts >= cfg.max_restarts {
                        error!(
                            restarts,
                            reason = %reason,
                            "sidecar exceeded max_restarts; marking Failed (no silent model switch)"
                        );
                        *state_arc.lock().unwrap() = SidecarState::Failed {
                            reason: format!("exceeded max_restarts ({restarts}): {reason}"),
                        };
                        return;
                    }

                    restarts += 1;
                    warn!(attempt = restarts, reason = %reason, "restarting sidecar");
                    *state_arc.lock().unwrap() = SidecarState::Restarting {
                        attempt: restarts,
                        reason: reason.clone(),
                    };

                    // Terminate stale child before respawning.
                    {
                        let mut guard = child_arc.lock().unwrap();
                        if let Some(mut old) = guard.take() {
                            let _ = old.kill();
                            let _ = old.wait();
                        }
                    }

                    match spawn_sidecar_process(&cfg, &model_path) {
                        Ok(mut new_child) => {
                            let new_pid = new_child.id();
                            match wait_for_healthy(&mut new_child, &health_url, cfg.startup_timeout_ms)
                            {
                                Ok(()) => {
                                    *child_arc.lock().unwrap() = Some(new_child);
                                    *state_arc.lock().unwrap() = SidecarState::Healthy {
                                        pid: new_pid,
                                        endpoint: ep_clone.clone(),
                                        restarts,
                                    };
                                    info!(pid = new_pid, restarts, "sidecar restarted and healthy");
                                }
                                Err(err) => {
                                    let _ = new_child.kill();
                                    let _ = new_child.wait();
                                    warn!(error = %err, attempt = restarts, "restarted sidecar failed health check");
                                }
                            }
                        }
                        Err(err) => {
                            warn!(error = %err, attempt = restarts, "failed to respawn sidecar");
                        }
                    }
                }
            }
        }));

        Ok(endpoint)
    }

    /// Stops the watchdog and terminates the managed sidecar child process cleanly.
    pub fn stop(&mut self) {
        self.stop_flag.store(true, Ordering::SeqCst);
        if let Some(handle) = self.watchdog.take() {
            let _ = handle.join();
        }
        if let Some(mut child) = self.child.lock().unwrap().take() {
            let _ = child.kill();
            let _ = child.wait();
        }
        *self.state.lock().unwrap() = SidecarState::Stopped;
        info!("sidecar stopped");
    }
}

impl Drop for SidecarManager {
    fn drop(&mut self) {
        self.stop();
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::net::TcpListener;

    fn unique_temp_path(name: &str) -> PathBuf {
        let stamp = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .unwrap()
            .as_nanos();
        std::env::temp_dir().join(format!("tsuzuri_sidecar_{}_{}_{}", std::process::id(), stamp, name))
    }

    fn spawn_single_file_server(status_line: &'static str, payload: Vec<u8>) -> (String, JoinHandle<()>) {
        let listener = TcpListener::bind("127.0.0.1:0").expect("bind mock download server");
        let addr = listener.local_addr().unwrap();
        let handle = thread::spawn(move || {
            if let Ok((mut stream, _)) = listener.accept() {
                let mut req_buf = [0u8; 1024];
                let _ = stream.read(&mut req_buf);
                let header = format!(
                    "HTTP/1.1 {status_line}\r\nContent-Length: {}\r\nConnection: close\r\n\r\n",
                    payload.len()
                );
                let _ = stream.write_all(header.as_bytes());
                let _ = stream.write_all(&payload);
                let _ = stream.flush();
            }
        });
        (format!("http://{addr}/model.gguf"), handle)
    }

    #[test]
    fn downloads_model_and_verifies_sha256() {
        let payload = b"mock-gguf-binary-payload-for-tsuzuri-test".to_vec();
        let expected_sha = hex_lower(&Sha256::digest(&payload));
        let (url, server) = spawn_single_file_server("200 OK", payload.clone());
        let dest = unique_temp_path("ok.gguf");

        let cfg = SidecarConfig {
            model_path: Some(dest.clone()),
            model_download_url: Some(url),
            model_sha256: Some(expected_sha.clone()),
            ..SidecarConfig::default()
        };

        let result = ensure_model_ready(&cfg, None).expect("download & verify should pass");
        server.join().unwrap();

        assert_eq!(result, dest);
        assert_eq!(fs::read(&dest).unwrap(), payload);
        assert_eq!(compute_file_sha256(&dest).unwrap(), expected_sha);

        // Second call uses existing verified file without needing the server.
        let second = ensure_model_ready(&cfg, None).expect("cached file should verify");
        assert_eq!(second, dest);

        let _ = fs::remove_file(&dest);
    }

    #[test]
    fn checksum_mismatch_returns_explicit_error_and_removes_part() {
        let payload = b"corrupted-payload".to_vec();
        let (url, server) = spawn_single_file_server("200 OK", payload);
        let dest = unique_temp_path("badsha.gguf");

        let cfg = SidecarConfig {
            model_path: Some(dest.clone()),
            model_download_url: Some(url),
            model_sha256: Some("0000000000000000000000000000000000000000000000000000000000000000".into()),
            ..SidecarConfig::default()
        };

        let err = ensure_model_ready(&cfg, None).expect_err("must fail on sha256 mismatch");
        server.join().unwrap();

        assert!(matches!(err, SidecarError::ChecksumMismatch { .. }));
        assert!(!dest.exists());
        assert!(!dest.with_extension("gguf.part").exists());
    }

    #[test]
    fn download_http_404_returns_explicit_error() {
        let (url, server) = spawn_single_file_server("404 Not Found", b"not found".to_vec());
        let dest = unique_temp_path("missing.gguf");

        let cfg = SidecarConfig {
            model_path: Some(dest.clone()),
            model_download_url: Some(url),
            ..SidecarConfig::default()
        };

        let err = ensure_model_ready(&cfg, None).expect_err("must fail on HTTP 404");
        server.join().unwrap();

        assert!(matches!(err, SidecarError::DownloadFailed { .. }));
        assert!(!dest.exists());
    }

    #[test]
    fn default_sidecar_config_has_no_hardcoded_urls_or_paths() {
        let cfg = SidecarConfig::default();
        assert!(!cfg.enabled);
        assert!(cfg.binary_path.is_none());
        assert!(cfg.model_path.is_none());
        assert!(cfg.model_download_url.is_none());
        assert!(cfg.model_sha256.is_none());
        assert_eq!(cfg.port, 0);
        assert!(cfg.endpoint_url().is_none());
    }

    #[cfg(unix)]
    #[test]
    fn sidecar_lifecycle_start_health_watchdog_restart_and_stop() {
        use std::os::unix::fs::PermissionsExt;

        // Pick an available loopback port, then let our mock python3/sh HTTP server bind it.
        // Instead of relying on python3, spawn a mock Rust TCP health responder inside this test
        // and use `/bin/sleep` as the managed sidecar binary so the test has zero external deps!
        let listener = TcpListener::bind("127.0.0.1:0").expect("bind health listener");
        let port = listener.local_addr().unwrap().port();
        listener.set_nonblocking(true).unwrap();

        let health_stop = Arc::new(AtomicBool::new(false));
        let health_stop_c = Arc::clone(&health_stop);
        let health_server = thread::spawn(move || {
            while !health_stop_c.load(Ordering::SeqCst) {
                match listener.accept() {
                    Ok((mut stream, _)) => {
                        let mut buf = [0u8; 512];
                        let _ = stream.read(&mut buf);
                        let resp = b"HTTP/1.1 200 OK\r\nContent-Length: 15\r\nConnection: close\r\n\r\n{\"status\":\"ok\"}";
                        let _ = stream.write_all(resp);
                    }
                    Err(e) if e.kind() == io::ErrorKind::WouldBlock => {
                        thread::sleep(Duration::from_millis(20));
                    }
                    Err(_) => break,
                }
            }
        });

        let fake_model = unique_temp_path("dummy.gguf");
        fs::write(&fake_model, b"dummy").unwrap();

        let script_path = unique_temp_path("mock_sidecar.sh");
        fs::write(&script_path, "#!/bin/sh\nexec sleep 30\n").unwrap();
        fs::set_permissions(&script_path, fs::Permissions::from_mode(0o755)).unwrap();

        let cfg = SidecarConfig {
            enabled: true,
            binary_path: Some(script_path.clone()),
            model_path: Some(fake_model.clone()),
            host: "127.0.0.1".into(),
            port,
            health_interval_ms: 200,
            startup_timeout_ms: 3000,
            max_restarts: 2,
            ..SidecarConfig::default()
        };

        let mut mgr = SidecarManager::new(cfg);
        let ep = mgr.start().expect("sidecar should start and become healthy");
        assert_eq!(ep, format!("http://127.0.0.1:{port}"));

        let initial_pid = match mgr.status() {
            SidecarState::Healthy { pid, restarts, .. } => {
                assert_eq!(restarts, 0);
                pid
            }
            other => panic!("expected Healthy, got {other:?}"),
        };

        // Simulate child crash -> watchdog should automatically restart it!
        {
            let mut guard = mgr.child.lock().unwrap();
            if let Some(ch) = guard.as_mut() {
                let _ = ch.kill();
                let _ = ch.wait();
            }
        }

        let deadline = Instant::now() + Duration::from_secs(3);
        let mut restarted = false;
        while Instant::now() < deadline {
            if let SidecarState::Healthy { pid, restarts, .. } = mgr.status() {
                if restarts >= 1 && pid != initial_pid {
                    restarted = true;
                    break;
                }
            }
            thread::sleep(Duration::from_millis(50));
        }
        assert!(restarted, "watchdog should have restarted crashed sidecar; status={}", mgr.status());

        mgr.stop();
        assert_eq!(mgr.status(), SidecarState::Stopped);

        health_stop.store(true, Ordering::SeqCst);
        health_server.join().unwrap();
        let _ = fs::remove_file(&fake_model);
        let _ = fs::remove_file(&script_path);
    }
}
