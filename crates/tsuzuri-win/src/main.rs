use std::env;
use std::path::PathBuf;
use std::process::ExitCode;

use tracing::{error, info, warn};
use tracing_subscriber::EnvFilter;
use tsuzuri_core::{
    build_engine, build_learning_dictionary, ImeSession, InputFrontend, TsuzuriConfig,
};
use tsuzuri_win::hook_policy::HookOptions;
use tsuzuri_win::simulator::SimulatorFrontend;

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
    let mut config_path: Option<PathBuf> = None;
    let mut cli_accept_injected = false;
    let mut cli_trace = false;
    let mut cli_trace_log: Option<PathBuf> = None;

    let mut i = 0;
    while i < args.len() {
        match args[i].as_str() {
            "--sim" => use_sim = true,
            "--test-accept-injected" => cli_accept_injected = true,
            "--test-trace" => cli_trace = true,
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
                       tsuzuri-win [--config <path>] [--sim] [--test-accept-injected] [--test-trace] [--test-trace-log <path>]\n\
                     \n\
                     OPTIONS:\n\
                       --config <path>          Path to tsuzuri.toml (or set TSUZURI_CONFIG)\n\
                       --sim                    Run interactive stdin simulator instead of Windows hook\n\
                       --test-accept-injected   [TEST ONLY] Accept external LLKHF_INJECTED keys (self SendInput stays excluded)\n\
                       --test-trace             [TEST ONLY] Emit JSONL hook/SendInput trace logs (default: OFF)\n\
                       --test-trace-log <path>  [TEST ONLY] Write JSONL trace logs to <path> (implies --test-trace)\n\
                     \n\
                     ENVIRONMENT:\n\
                       TSUZURI_ENDPOINT             OpenAI-compatible base URL (no built-in default)\n\
                       TSUZURI_MODEL                Model ID served by the endpoint (no built-in default)\n\
                       TSUZURI_PROMPT_FORMAT        chat | jinen_zenz (default: chat)\n\
                       TSUZURI_API_KEY              Optional Bearer token (never logged)\n\
                       TSUZURI_ENTER_BEHAVIOR       convert_and_commit | commit_hiragana\n\
                       TSUZURI_LEARNING_ENABLED     true | false (default: true)\n\
                       TSUZURI_LEARNING_PATH        Custom path for learning.json\n\
                       TSUZURI_TEST_ACCEPT_INJECTED 1 | true to enable test injected mode (default: OFF)\n\
                       TSUZURI_TEST_TRACE           1 | true to enable JSONL key/SendInput trace (default: OFF)\n\
                       TSUZURI_TEST_TRACE_LOG       File path for JSONL trace log (implies trace ON)"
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

    let config = match TsuzuriConfig::load(config_path.as_deref()) {
        Ok(cfg) => cfg,
        Err(err) => {
            error!(error = %err, "failed to load configuration");
            return ExitCode::FAILURE;
        }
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
        .with_learning_dictionary(learning);

    info!(
        engine = session.engine_name(),
        enter_behavior = ?config.input.enter_behavior,
        learning_enabled = learning_enabled,
        "Tsuzuri session initialized"
    );

    let hook_options = HookOptions {
        accept_injected: config.test.accept_injected || cli_accept_injected,
        trace_enabled: config.test.trace_enabled || cli_trace,
        trace_log_path: cli_trace_log.or_else(|| config.test.trace_log_path.clone()),
    };

    if use_sim {
        let mut frontend = SimulatorFrontend;
        if let Err(err) = frontend.run(&mut session) {
            error!(error = %err, "simulator terminated with error");
            return ExitCode::FAILURE;
        }
        return ExitCode::SUCCESS;
    }

    #[cfg(windows)]
    {
        let mut frontend = Win32HookFrontend::with_options(hook_options);
        if let Err(err) = frontend.run(&mut session) {
            error!(error = %err, "Win32HookFrontend failed");
            return ExitCode::FAILURE;
        }
        ExitCode::SUCCESS
    }

    #[cfg(not(windows))]
    {
        let _ = hook_options;
        warn!("Win32 WH_KEYBOARD_LL + SendInput frontend is only available on Windows.");
        info!("Run with `--sim` on Linux/macOS to test the core romaji->hiragana->conversion pipeline interactively.");
        ExitCode::SUCCESS
    }
}
