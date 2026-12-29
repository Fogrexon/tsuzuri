use std::env;
use std::path::PathBuf;
use std::process::ExitCode;

use tracing::{error, info, warn};
use tracing_subscriber::EnvFilter;
use tsuzuri_core::{
    build_engine, build_learning_dictionary, ImeSession, InputFrontend, SidecarManager,
    TsuzuriConfig, CURRENT_APP_VERSION,
};
use tsuzuri_win::hook_policy::HookOptions;
use tsuzuri_win::settings_model::resolve_settings_save_path;
use tsuzuri_win::simulator::SimulatorFrontend;
use tsuzuri_win::single_instance::{SingleInstanceError, SingleInstanceGuard};

#[cfg(windows)]
use tsuzuri_win::settings_ui::open_settings_window;
#[cfg(windows)]
use tsuzuri_win::updater_win::{
    run_apply_update_helper, run_rollback_elevated, ApplyUpdateHelperArgs, RollbackElevatedArgs,
};
#[cfg(windows)]
use tsuzuri_win::win32_hook::Win32HookFrontend;

fn main() -> ExitCode {
    tracing_subscriber::fmt()
        .with_env_filter(
            EnvFilter::try_from_default_env().unwrap_or_else(|_| EnvFilter::new("info")),
        )
        .init();

    let args: Vec<String> = env::args().skip(1).collect();
    let mut use_sim = false;
    let mut open_settings_only = false;
    let mut no_ui = false;
    let mut config_path: Option<PathBuf> = None;
    let mut cli_accept_injected = false;
    let mut cli_trace = false;
    let mut cli_trace_log: Option<PathBuf> = None;
    let mut apply_update_helper = false;
    let mut rollback_elevated = false;
    let mut helper_installer: Option<PathBuf> = None;
    let mut helper_install_dir: Option<PathBuf> = None;
    let mut helper_backup_dir: Option<PathBuf> = None;
    let mut helper_preferred_tsf: Option<PathBuf> = None;
    let mut helper_expected_version: Option<String> = None;
    let mut helper_expected_tsf_sha256: Option<String> = None;
    let mut helper_previous_version: Option<String> = None;
    let mut helper_parent_pid: u32 = 0;

    let mut i = 0;
    while i < args.len() {
        match args[i].as_str() {
            "--version" | "-V" => {
                println!("tsuzuri-win {CURRENT_APP_VERSION}");
                return ExitCode::SUCCESS;
            }
            "--sim" => use_sim = true,
            "--settings" => open_settings_only = true,
            "--no-ui" => no_ui = true,
            "--test-accept-injected" => cli_accept_injected = true,
            "--test-trace" => cli_trace = true,
            "--apply-update-helper" => apply_update_helper = true,
            "--rollback-elevated" => rollback_elevated = true,
            "--backup-dir" => {
                if let Some(next) = args.get(i + 1) {
                    helper_backup_dir = Some(PathBuf::from(next));
                    i += 1;
                } else {
                    error!("--backup-dir requires a directory path");
                    return ExitCode::FAILURE;
                }
            }
            "--preferred-tsf" => {
                if let Some(next) = args.get(i + 1) {
                    helper_preferred_tsf = Some(PathBuf::from(next));
                    i += 1;
                } else {
                    error!("--preferred-tsf requires a file path");
                    return ExitCode::FAILURE;
                }
            }
            "--expected-tsf-sha256" => {
                if let Some(next) = args.get(i + 1) {
                    helper_expected_tsf_sha256 = Some(next.clone());
                    i += 1;
                } else {
                    error!("--expected-tsf-sha256 requires a hex digest");
                    return ExitCode::FAILURE;
                }
            }
            "--previous-version" => {
                if let Some(next) = args.get(i + 1) {
                    helper_previous_version = Some(next.clone());
                    i += 1;
                } else {
                    error!("--previous-version requires a version string");
                    return ExitCode::FAILURE;
                }
            }
            "--installer" => {
                if let Some(next) = args.get(i + 1) {
                    helper_installer = Some(PathBuf::from(next));
                    i += 1;
                } else {
                    error!("--installer requires a file path");
                    return ExitCode::FAILURE;
                }
            }
            "--install-dir" => {
                if let Some(next) = args.get(i + 1) {
                    helper_install_dir = Some(PathBuf::from(next));
                    i += 1;
                } else {
                    error!("--install-dir requires a directory path");
                    return ExitCode::FAILURE;
                }
            }
            "--expected-version" => {
                if let Some(next) = args.get(i + 1) {
                    helper_expected_version = Some(next.clone());
                    i += 1;
                } else {
                    error!("--expected-version requires a version string");
                    return ExitCode::FAILURE;
                }
            }
            "--parent-pid" => {
                if let Some(next) = args.get(i + 1) {
                    helper_parent_pid = next.parse::<u32>().unwrap_or(0);
                    i += 1;
                } else {
                    error!("--parent-pid requires a numeric PID");
                    return ExitCode::FAILURE;
                }
            }
            "--test-trace-log" => {
                if let Some(next) = args.get(i + 1) {
                    cli_trace_log = Some(PathBuf::from(next));
                    cli_trace = true;
                    i += 1;
                } else {
                    error!("--test-trace-log requires a file path");
                    return ExitCode::FAILURE;
                }
            }
            "--config" => {
                if let Some(next) = args.get(i + 1) {
                    config_path = Some(PathBuf::from(next));
                    i += 1;
                } else {
                    error!("--config requires a file path");
                    return ExitCode::FAILURE;
                }
            }
            "-h" | "--help" => {
                println!(
                    "tsuzuri-win — Tsuzuri Japanese IME vertical slice\n\
                     \n\
                     USAGE:\n\
                       tsuzuri-win [--config <path>] [--sim] [--settings] [--no-ui] [--test-accept-injected] [--test-trace] [--test-trace-log <path>]\n\
                     \n\
                     OPTIONS:\n\
                       --version, -V            Print Tsuzuri version and exit\n\
                       --config <path>          Path to tsuzuri.toml (or set TSUZURI_CONFIG)\n\
                       --sim                    Run interactive stdin simulator instead of Windows hook\n\
                       --settings               Open the GUI settings window to edit/save tsuzuri.toml\n\
                       --no-ui                  Disable resident Win32 candidate popup & tray icon\n\
                       --test-accept-injected   [TEST ONLY] Accept external LLKHF_INJECTED keys (self SendInput stays excluded)\n\
                       --test-trace             [TEST ONLY] Emit JSONL hook/SendInput trace logs (default: OFF)\n\
                       --test-trace-log <path>  [TEST ONLY] Write JSONL trace logs to <path> (implies --test-trace)\n\
                     \n\
                     ENVIRONMENT:\n\
                       TSUZURI_ENDPOINT             OpenAI-compatible base URL (no built-in default)\n\
                       TSUZURI_MODEL                Model ID served by the endpoint (no built-in default)\n\
                       TSUZURI_PROMPT_FORMAT        chat | jinen_zenz (default: chat)\n\
                       TSUZURI_USE_LEFT_CONTEXT     true | false (default: false; enable only for left-context-trained models)\n\
                       TSUZURI_API_KEY              Optional Bearer token (never logged)\n\
                       TSUZURI_ENTER_BEHAVIOR       convert_and_commit | commit_hiragana\n\
                       TSUZURI_ENGLISH_CANDIDATES   true | false (default: true; direct ASCII/English word candidates)\n\
                       TSUZURI_LEARNING_ENABLED     true | false (default: true)\n\
                       TSUZURI_LEARNING_PATH        Custom path for learning.json\n\
                       TSUZURI_SIDECAR_ENABLED      1 | true to auto-start managed llama.cpp sidecar\n\
                       TSUZURI_SIDECAR_BIN          Path to llama-server binary\n\
                       TSUZURI_SIDECAR_MODEL_PATH   Local GGUF model path\n\
                       TSUZURI_SIDECAR_MODEL_URL    Optional model download URL (if model_path missing)\n\
                       TSUZURI_SIDECAR_MODEL_SHA256 Optional SHA-256 hex digest for model verification\n\
                       TSUZURI_SIDECAR_PORT         Local port for managed sidecar\n\
                       TSUZURI_TEST_ACCEPT_INJECTED 1 | true to enable test injected mode (default: OFF)\n\
                       TSUZURI_TEST_TRACE           1 | true to enable JSONL key/SendInput trace (default: OFF)\n\
                       TSUZURI_TEST_TRACE_LOG       File path for JSONL trace log (implies trace ON)\n\
                       TSUZURI_UPDATE_AUTO_CHECK    true | false (default: true)\n\
                       TSUZURI_UPDATE_AUTO_APPLY    true | false (default: false)\n\
                       TSUZURI_UPDATE_MANIFEST_URL  Override latest.json URL for testing"
                );
                return ExitCode::SUCCESS;
            }
            other => {
                error!(arg = %other, "unknown argument (try --help)");
                return ExitCode::FAILURE;
            }
        }
        i += 1;
    }

    if rollback_elevated {
        #[cfg(windows)]
        {
            let (Some(backup_dir), Some(install_dir), Some(preferred_tsf_path)) =
                (helper_backup_dir, helper_install_dir, helper_preferred_tsf)
            else {
                error!("--rollback-elevated requires --backup-dir, --install-dir, and --preferred-tsf");
                return ExitCode::FAILURE;
            };
            return run_rollback_elevated(RollbackElevatedArgs {
                backup_dir,
                install_dir,
                preferred_tsf_path,
                expected_tsf_sha256: helper_expected_tsf_sha256,
                previous_version: helper_previous_version,
            });
        }
        #[cfg(not(windows))]
        {
            let _ = (
                helper_backup_dir,
                helper_install_dir,
                helper_preferred_tsf,
                helper_expected_tsf_sha256,
                helper_previous_version,
            );
            error!("--rollback-elevated is only supported on Windows");
            return ExitCode::FAILURE;
        }
    }

    if apply_update_helper {
        #[cfg(windows)]
        {
            let (Some(installer_path), Some(install_dir), Some(expected_version)) = (
                helper_installer,
                helper_install_dir,
                helper_expected_version,
            ) else {
                error!("--apply-update-helper requires --installer, --install-dir, and --expected-version");
                return ExitCode::FAILURE;
            };
            return run_apply_update_helper(ApplyUpdateHelperArgs {
                installer_path,
                install_dir,
                expected_version,
                expected_tsf_sha256: helper_expected_tsf_sha256,
                parent_pid: helper_parent_pid,
                config_path,
            });
        }
        #[cfg(not(windows))]
        {
            let _ = (
                helper_installer,
                helper_install_dir,
                helper_expected_version,
                helper_expected_tsf_sha256,
                helper_parent_pid,
            );
            error!("--apply-update-helper is only supported on Windows");
            return ExitCode::FAILURE;
        }
    }

    if open_settings_only {
        let save_path = resolve_settings_save_path(config_path.as_deref());
        #[cfg(windows)]
        {
            let _ = open_settings_window(save_path, true, None);
            return ExitCode::SUCCESS;
        }
        #[cfg(not(windows))]
        {
            info!(
                config_path = %save_path.display(),
                "Settings GUI is only available on Windows; edit tsuzuri.toml directly on Linux/macOS."
            );
            return ExitCode::SUCCESS;
        }
    }

    // Single-instance guard (TESTS.md T-01):
    // Resident hook mode allows only 1 running process per user session.
    // `--sim` is excluded so test harnesses can invoke `tsuzuri-win --sim` while
    // the resident hook process is running.
    let _instance_guard = if !use_sim {
        match SingleInstanceGuard::acquire_default() {
            Ok(guard) => Some(guard),
            Err(SingleInstanceError::AlreadyRunning { name }) => {
                warn!(
                    mutex = %name,
                    "Tsuzuri は既に起動しています（二重起動防止のためフックを登録せず終了します）。"
                );
                return ExitCode::FAILURE;
            }
            Err(err) => {
                error!(error = %err, "failed to acquire single-instance guard");
                return ExitCode::FAILURE;
            }
        }
    } else {
        None
    };

    let mut config = match TsuzuriConfig::load(config_path.as_deref()) {
        Ok(cfg) => cfg,
        Err(err) => {
            error!(error = %err, "failed to load configuration");
            return ExitCode::FAILURE;
        }
    };

    // Managed llama.cpp sidecar lifecycle (auto-download + startup + watchdog).
    // Fails explicitly on download/checksum/startup error — never silently switches models.
    let mut sidecar_mgr = if config.sidecar.enabled {
        let mut mgr = SidecarManager::new(config.sidecar.clone());
        match mgr.start() {
            Ok(endpoint) => {
                info!(
                    status = %mgr.status(),
                    endpoint = %endpoint,
                    "managed llama.cpp sidecar is ready"
                );
                if config.engine.endpoint.as_deref().map(str::trim).unwrap_or("").is_empty() {
                    config.engine.endpoint = Some(endpoint);
                }
                Some(mgr)
            }
            Err(err) => {
                error!(
                    error = %err,
                    status = %mgr.status(),
                    "failed to start managed llama.cpp sidecar (stopping without silent model fallback)"
                );
                return ExitCode::FAILURE;
            }
        }
    } else {
        None
    };

    let engine = build_engine(&config);
    if engine.is_remote() {
        warn!(
            "注意: リモートエンドポイント使用時は、入力した読み・文脈（打鍵内容）が外部サーバーへ送信されます。"
        );
    }

    let learning = build_learning_dictionary(&config);
    let learning_enabled = learning.is_enabled();
    let mut session = ImeSession::new(engine)
        .with_enter_behavior(config.input.enter_behavior)
        .with_max_candidates(config.input.max_candidates)
        .with_english_candidates(config.input.english_candidates)
        .with_use_left_context(config.engine.use_left_context)
        .with_learning_dictionary(learning);

    info!(
        engine = session.engine_name(),
        enter_behavior = ?config.input.enter_behavior,
        english_candidates = config.input.english_candidates,
        use_left_context = config.engine.use_left_context,
        learning_enabled = learning_enabled,
        sidecar_status = ?sidecar_mgr.as_ref().map(|m| m.status().to_string()),
        "Tsuzuri session initialized"
    );

    let hook_options = HookOptions {
        accept_injected: config.test.accept_injected || cli_accept_injected,
        trace_enabled: config.test.trace_enabled || cli_trace,
        trace_log_path: cli_trace_log.or_else(|| config.test.trace_log_path.clone()),
        popup_ui_enabled: !no_ui,
    };

    let exit = if use_sim {
        let mut frontend = SimulatorFrontend;
        if let Err(err) = frontend.run(&mut session) {
            error!(error = %err, "simulator terminated with error");
            ExitCode::FAILURE
        } else {
            ExitCode::SUCCESS
        }
    } else {
        #[cfg(windows)]
        {
            let mut frontend = Win32HookFrontend::with_options(hook_options)
                .with_config_save_path(resolve_settings_save_path(config_path.as_deref()))
                .with_update_config(config.update.clone());
            if let Some(ref mgr) = sidecar_mgr {
                frontend = frontend.with_sidecar_state(mgr.state_handle());
            }
            if let Err(err) = frontend.run(&mut session) {
                error!(error = %err, "Win32HookFrontend failed");
                ExitCode::FAILURE
            } else {
                ExitCode::SUCCESS
            }
        }

        #[cfg(not(windows))]
        {
            let _ = hook_options;
            warn!("Win32 WH_KEYBOARD_LL + SendInput frontend is only available on Windows.");
            info!("Run with `--sim` on Linux/macOS to test the core romaji->hiragana->conversion pipeline interactively.");
            ExitCode::SUCCESS
        }
    };

    if let Some(ref mut mgr) = sidecar_mgr {
        mgr.stop();
    }
    exit
}
