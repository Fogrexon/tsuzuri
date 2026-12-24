//! Platform-independent hook filtering policy, self-injection signature, and
//! test-only key sequence trace recorder for `tsuzuri-win`.
//!
//! Kept outside `#[cfg(windows)]` so that all filtering decisions and JSONL
//! trace/counter logic are unit-tested natively on Linux (`cargo test -p tsuzuri-win`).

use std::fs::{File, OpenOptions};
use std::io::{self, Write};
use std::path::PathBuf;
use std::time::{SystemTime, UNIX_EPOCH};

use serde_json::json;

/// Fixed signature written into `KEYBDINPUT.dwExtraInfo` on every `SendInput`
/// event emitted by Tsuzuri (`"TSZR"` in ASCII = `0x5453_5A52`).
///
/// Even when `--test-accept-injected` is enabled, any hook event carrying this
/// `dwExtraInfo` value is unconditionally ignored so Tsuzuri never feeds its
/// own `SendInput` output back into itself.
pub const TSUZURI_SENDINPUT_SIGNATURE: usize = 0x5453_5A52;

/// Fast-path check used at the very entry of `low_level_keyboard_proc` BEFORE
/// borrowing `HOOK_STATE`, preventing synchronous `SendInput` re-entrancy from
/// touching `RefCell`.
#[inline]
pub const fn is_self_sendinput_signature(extra_info: usize) -> bool {
    extra_info == TSUZURI_SENDINPUT_SIGNATURE
}

/// Hook runtime options (all test features default to OFF for zero production overhead;
/// the resident candidate popup UI defaults to ON on Windows).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct HookOptions {
    /// Test-only: accept external `LLKHF_INJECTED` keystrokes (default: `false`).
    /// Self-emitted `SendInput` events (`dwExtraInfo == TSUZURI_SENDINPUT_SIGNATURE`)
    /// are ALWAYS ignored regardless of this flag.
    pub accept_injected: bool,
    /// Test-only: emit JSONL key sequence and `SendInput` trace records (default: `false`).
    pub trace_enabled: bool,
    /// Optional file path for trace output (defaults to stderr when `trace_enabled == true`).
    pub trace_log_path: Option<PathBuf>,
    /// Enable the resident Win32 candidate popup window (default: `true`; disable via `--no-ui`).
    pub popup_ui_enabled: bool,
}

impl Default for HookOptions {
    fn default() -> Self {
        Self {
            accept_injected: false,
            trace_enabled: false,
            trace_log_path: None,
            popup_ui_enabled: true,
        }
    }
}

impl HookOptions {
    pub fn with_popup_ui(mut self, enabled: bool) -> Self {
        self.popup_ui_enabled = enabled;
        self
    }
}

/// Classification of a low-level keyboard hook event.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum InjectedDecision {
    /// Physical keyboard input (`LLKHF_INJECTED == 0`) -> process.
    AcceptPhysical,
    /// External injected input (`LLKHF_INJECTED != 0`, no Tsuzuri signature) while
    /// `accept_injected == true` -> process.
    AcceptExternalInjected,
    /// Self-emitted `SendInput` carrying [`TSUZURI_SENDINPUT_SIGNATURE`] -> ALWAYS ignore.
    IgnoreSelfInjected,
    /// External injected input while `accept_injected == false` (default) -> ignore.
    IgnoreExternalInjected,
}

impl InjectedDecision {
    /// Returns `true` if the hook should forward this key event to `tsuzuri-core`.
    pub fn should_process(self) -> bool {
        matches!(self, Self::AcceptPhysical | Self::AcceptExternalInjected)
    }

    pub fn as_str(self) -> &'static str {
        match self {
            Self::AcceptPhysical => "accept_physical",
            Self::AcceptExternalInjected => "accept_external_injected",
            Self::IgnoreSelfInjected => "ignore_self_injected",
            Self::IgnoreExternalInjected => "ignore_external_injected",
        }
    }
}

/// Pure, OS-independent hook admission decision (SPEC §5.3 / TESTS.md §2.8).
///
/// Rules:
/// 1. `extra_info == TSUZURI_SENDINPUT_SIGNATURE` -> ALWAYS `IgnoreSelfInjected`.
/// 2. `!is_injected` -> `AcceptPhysical`.
/// 3. `is_injected && accept_injected` -> `AcceptExternalInjected`.
/// 4. `is_injected && !accept_injected` -> `IgnoreExternalInjected`.
pub fn evaluate_hook_event(
    accept_injected: bool,
    is_injected: bool,
    extra_info: usize,
) -> InjectedDecision {
    if extra_info == TSUZURI_SENDINPUT_SIGNATURE {
        return InjectedDecision::IgnoreSelfInjected;
    }
    if !is_injected {
        return InjectedDecision::AcceptPhysical;
    }
    if accept_injected {
        InjectedDecision::AcceptExternalInjected
    } else {
        InjectedDecision::IgnoreExternalInjected
    }
}

/// Per-commit `SendInput(KEYEVENTF_UNICODE)` statistics.
#[derive(Debug, Default, Clone, Copy, PartialEq, Eq)]
pub struct SendInputStats {
    pub sent_events: u32,
    pub accepted_events: u32,
    pub unicode_chars: usize,
}

/// Cumulative and per-run (reset after each Enter) counters for T-07 verification.
#[derive(Debug, Default, Clone, Copy, PartialEq, Eq)]
pub struct HookTraceCounters {
    pub total_hook_received: u64,
    pub run_hook_received: u64,
    pub total_send_input_events: u64,
    pub total_send_input_accepted: u64,
    pub total_unicode_chars: u64,
    pub run_send_input_accepted: u64,
    pub run_unicode_chars: u64,
}

fn unix_ms() -> u128 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_millis())
        .unwrap_or(0)
}

enum TraceOutput {
    File(File),
    Stderr,
    #[cfg(test)]
    Buffer(Vec<u8>),
}

impl TraceOutput {
    fn write_line(&mut self, line: &str) -> io::Result<()> {
        match self {
            Self::File(f) => {
                writeln!(f, "{line}")?;
                f.flush()
            }
            Self::Stderr => {
                let mut err = io::stderr().lock();
                writeln!(err, "{line}")?;
                err.flush()
            }
            #[cfg(test)]
            Self::Buffer(buf) => {
                writeln!(buf, "{line}")
            }
        }
    }
}

/// Test-only JSONL key sequence and `SendInput` trace recorder.
///
/// Only instantiated when `HookOptions::trace_enabled` is `true` (so default
/// production runs incur zero formatting or I/O overhead).
///
/// Every JSONL record also contains a `"summary"` field matching
/// `hook received keys=(\d+)` for direct compatibility with
/// `tools/win/keydrop/Invoke-KeyDropTest.ps1 -HookPattern 'hook received keys=(\d+)'`.
pub struct HookTraceRecorder {
    counters: HookTraceCounters,
    output: TraceOutput,
}

impl HookTraceRecorder {
    pub fn open(path: Option<&PathBuf>) -> io::Result<Self> {
        let output = match path {
            Some(p) => {
                if let Some(parent) = p.parent() {
                    if !parent.as_os_str().is_empty() {
                        std::fs::create_dir_all(parent)?;
                    }
                }
                let file = OpenOptions::new().create(true).append(true).open(p)?;
                TraceOutput::File(file)
            }
            None => TraceOutput::Stderr,
        };
        Ok(Self {
            counters: HookTraceCounters::default(),
            output,
        })
    }

    #[cfg(test)]
    fn in_memory() -> Self {
        Self {
            counters: HookTraceCounters::default(),
            output: TraceOutput::Buffer(Vec::new()),
        }
    }

    #[cfg(test)]
    fn buffer_text(&self) -> String {
        match &self.output {
            TraceOutput::Buffer(b) => String::from_utf8_lossy(b).into_owned(),
            _ => String::new(),
        }
    }

    pub fn counters(&self) -> HookTraceCounters {
        self.counters
    }

    /// Increments received key counters before dispatching the key to `tsuzuri-core`.
    /// Returns `(seq, run_keys)`.
    pub fn begin_received_key(&mut self) -> (u64, u64) {
        self.counters.total_hook_received += 1;
        self.counters.run_hook_received += 1;
        (
            self.counters.total_hook_received,
            self.counters.run_hook_received,
        )
    }

    /// Records a `SendInput(KEYEVENTF_UNICODE)` call issued during a commit.
    pub fn record_send_input(&mut self, stats: SendInputStats) -> io::Result<()> {
        self.counters.total_send_input_events += stats.sent_events as u64;
        self.counters.total_send_input_accepted += stats.accepted_events as u64;
        self.counters.total_unicode_chars += stats.unicode_chars as u64;
        self.counters.run_send_input_accepted += stats.accepted_events as u64;
        self.counters.run_unicode_chars += stats.unicode_chars as u64;

        let summary = format!(
            "hook received keys={} send_input_accepted={} unicode_chars={}",
            self.counters.run_hook_received,
            self.counters.run_send_input_accepted,
            self.counters.run_unicode_chars
        );

        let record = json!({
            "event": "send_input",
            "seq": self.counters.total_hook_received,
            "run_keys": self.counters.run_hook_received,
            "sent_events": stats.sent_events,
            "accepted_events": stats.accepted_events,
            "unicode_chars": stats.unicode_chars,
            "total_hook_received": self.counters.total_hook_received,
            "total_send_input_events": self.counters.total_send_input_events,
            "total_send_input_accepted": self.counters.total_send_input_accepted,
            "total_unicode_chars": self.counters.total_unicode_chars,
            "signature": format!("0x{:x}", TSUZURI_SENDINPUT_SIGNATURE),
            "ts_ms": unix_ms(),
            "summary": summary,
        });
        self.output.write_line(&record.to_string())
    }

    /// Writes the JSONL trace line for a received keydown event and resets per-run
    /// counters after an `Enter` key so each harness iteration reports its own count.
    #[allow(clippy::too_many_arguments)]
    pub fn finish_received_key(
        &mut self,
        seq: u64,
        run_keys: u64,
        vk_code: u32,
        scan_code: u32,
        flags: u32,
        extra_info: usize,
        is_injected: bool,
        decision: InjectedDecision,
        consumed: bool,
        is_enter: bool,
    ) -> io::Result<()> {
        let summary = format!(
            "hook received keys={} send_input_accepted={} unicode_chars={}",
            run_keys, self.counters.run_send_input_accepted, self.counters.run_unicode_chars
        );
        let record = json!({
            "event": "hook_key",
            "seq": seq,
            "run_keys": run_keys,
            "vk": vk_code,
            "scan": scan_code,
            "flags": flags,
            "extra_info": format!("0x{:x}", extra_info),
            "injected": is_injected,
            "decision": decision.as_str(),
            "consumed": consumed,
            "total_hook_received": self.counters.total_hook_received,
            "total_send_input_accepted": self.counters.total_send_input_accepted,
            "total_unicode_chars": self.counters.total_unicode_chars,
            "ts_ms": unix_ms(),
            "summary": summary,
        });
        let res = self.output.write_line(&record.to_string());
        if is_enter {
            self.counters.run_hook_received = 0;
            self.counters.run_send_input_accepted = 0;
            self.counters.run_unicode_chars = 0;
        }
        res
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn default_mode_accepts_physical_and_ignores_all_injected() {
        // Physical keystroke (injected=false, extra_info=0) -> accepted
        let phys = evaluate_hook_event(false, false, 0);
        assert_eq!(phys, InjectedDecision::AcceptPhysical);
        assert!(phys.should_process());

        // External injected keystroke (e.g. test harness SendInput with dwExtraInfo=0) -> ignored when OFF
        let ext = evaluate_hook_event(false, true, 0);
        assert_eq!(ext, InjectedDecision::IgnoreExternalInjected);
        assert!(!ext.should_process());

        // Self-emitted SendInput with Tsuzuri signature -> ignored
        let self_ev = evaluate_hook_event(false, true, TSUZURI_SENDINPUT_SIGNATURE);
        assert_eq!(self_ev, InjectedDecision::IgnoreSelfInjected);
        assert!(!self_ev.should_process());
    }

    #[test]
    fn test_accept_injected_mode_accepts_unsigned_and_excludes_self_signature() {
        // Physical keystroke -> still accepted
        let phys = evaluate_hook_event(true, false, 0);
        assert_eq!(phys, InjectedDecision::AcceptPhysical);
        assert!(phys.should_process());

        // External injected keystroke (unsigned / dwExtraInfo=0) -> accepted in test mode!
        let ext = evaluate_hook_event(true, true, 0);
        assert_eq!(ext, InjectedDecision::AcceptExternalInjected);
        assert!(ext.should_process());

        // External injected keystroke with some other non-Tsuzuri extra_info -> accepted in test mode
        let ext_other = evaluate_hook_event(true, true, 0x1234);
        assert_eq!(ext_other, InjectedDecision::AcceptExternalInjected);
        assert!(ext_other.should_process());

        // Self-emitted SendInput with Tsuzuri signature -> ALWAYS excluded even when accept_injected=true!
        let self_inj = evaluate_hook_event(true, true, TSUZURI_SENDINPUT_SIGNATURE);
        assert_eq!(self_inj, InjectedDecision::IgnoreSelfInjected);
        assert!(!self_inj.should_process());

        // Even if injected bit were somehow cleared, self signature is unconditionally excluded.
        let self_non_inj = evaluate_hook_event(true, false, TSUZURI_SENDINPUT_SIGNATURE);
        assert_eq!(self_non_inj, InjectedDecision::IgnoreSelfInjected);
        assert!(!self_non_inj.should_process());
    }

    #[test]
    fn trace_recorder_counts_run_keys_send_input_and_resets_on_enter() {
        let mut rec = HookTraceRecorder::in_memory();

        // Simulate 10 chars ("kakikukeko") + 1 Enter commit ("かきくけこ")
        for i in 0..10u32 {
            let (seq, run_keys) = rec.begin_received_key();
            rec.finish_received_key(
                seq,
                run_keys,
                0x41 + i,
                0,
                0x10,
                0,
                true,
                InjectedDecision::AcceptExternalInjected,
                true,
                false,
            )
            .unwrap();
        }

        // Enter (11th key) triggers SendInput for 5 Unicode chars (10 INPUT events)
        let (seq, run_keys) = rec.begin_received_key();
        assert_eq!(seq, 11);
        assert_eq!(run_keys, 11);
        rec.record_send_input(SendInputStats {
            sent_events: 10,
            accepted_events: 10,
            unicode_chars: 5,
        })
        .unwrap();
        rec.finish_received_key(
            seq,
            run_keys,
            0x0D,
            0,
            0x10,
            0,
            true,
            InjectedDecision::AcceptExternalInjected,
            true,
            true,
        )
        .unwrap();

        // After Enter, per-run counters reset while cumulative totals remain.
        let c = rec.counters();
        assert_eq!(c.total_hook_received, 11);
        assert_eq!(c.run_hook_received, 0);
        assert_eq!(c.total_send_input_accepted, 10);
        assert_eq!(c.total_unicode_chars, 5);

        // Next run starts at run_keys = 1, seq = 12
        let (seq2, run_keys2) = rec.begin_received_key();
        assert_eq!(seq2, 12);
        assert_eq!(run_keys2, 1);

        // Every written line is valid JSONL and contains the harness-compatible summary pattern.
        let text = rec.buffer_text();
        let lines: Vec<&str> = text.lines().collect();
        assert_eq!(lines.len(), 12); // 10 chars + 1 send_input + 1 enter hook_key
        for line in &lines {
            let val: serde_json::Value = serde_json::from_str(line).expect("valid JSONL");
            assert!(val["summary"].as_str().unwrap().contains("hook received keys="));
        }
        let last: serde_json::Value = serde_json::from_str(lines.last().unwrap()).unwrap();
        assert_eq!(last["event"], "hook_key");
        assert_eq!(last["run_keys"], 11);
        assert_eq!(
            last["summary"],
            "hook received keys=11 send_input_accepted=10 unicode_chars=5"
        );
    }

    #[test]
    fn reentrant_sendinput_during_enter_commit_passes_through_without_refcell_panic() {
        use std::cell::RefCell;
        use std::rc::Rc;
        use tsuzuri_core::{
            dispatch_key_event, CompositionView, FixedDummyEngine, FrontendError, ImeSession,
            KeyCode, KeyEvent, TextOutputSink,
        };

        // Simulates the exact Windows WH_KEYBOARD_LL + SendInput synchronous re-entrancy:
        // outer hook holds RefCell::borrow_mut() across dispatch_key_event -> commit_text ->
        // SendInput, which synchronously re-invokes the hook on the SAME thread.
        struct SimRuntime {
            session: ImeSession,
            accept_injected: bool,
            trace: HookTraceRecorder,
            delivered_to_app: Rc<RefCell<String>>,
        }

        let delivered = Rc::new(RefCell::new(String::new()));
        let hook_state = Rc::new(RefCell::new(SimRuntime {
            session: ImeSession::new(Box::new(FixedDummyEngine::new())),
            accept_injected: true,
            trace: HookTraceRecorder::in_memory(),
            delivered_to_app: Rc::clone(&delivered),
        }));

        fn simulated_hook_proc(
            state: &Rc<RefCell<SimRuntime>>,
            event: KeyEvent,
            is_injected: bool,
            extra_info: usize,
            unicode_char: Option<char>,
        ) -> bool {
            // Layer 1: early self-signature fast-path before borrowing RefCell!
            if is_self_sendinput_signature(extra_info) {
                if let Some(ch) = unicode_char {
                    // Passed through via CallNextHookEx -> reaches target app!
                    if let Ok(rt) = state.try_borrow() {
                        rt.delivered_to_app.borrow_mut().push(ch);
                    }
                }
                return false;
            }

            // Layer 2: try_borrow_mut prevents panic even on unexpected unsigned re-entrancy!
            let Ok(mut rt) = state.try_borrow_mut() else {
                return false;
            };

            let decision = evaluate_hook_event(rt.accept_injected, is_injected, extra_info);
            if !decision.should_process() {
                return false;
            }

            let (seq, run_keys) = rt.trace.begin_received_key();

            struct ReentrantSink {
                state: Rc<RefCell<SimRuntime>>,
                delivered: Rc<RefCell<String>>,
                stats: Option<SendInputStats>,
            }

            impl TextOutputSink for ReentrantSink {
                fn commit_text(&mut self, text: &str) -> Result<(), FrontendError> {
                    let mut accepted = 0u32;
                    for ch in text.chars() {
                        // Synchronously re-enter the hook while outer RefCell is STILL borrowed!
                        let swallowed = simulated_hook_proc(
                            &self.state,
                            KeyEvent::char('?'),
                            true,
                            TSUZURI_SENDINPUT_SIGNATURE,
                            None,
                        );
                        assert!(
                            !swallowed,
                            "self-signed SendInput must pass through via CallNextHookEx"
                        );
                        // Also test an unexpected unsigned re-entrant event while borrowed: must not panic!
                        let swallowed_unsigned = simulated_hook_proc(
                            &self.state,
                            KeyEvent::char('x'),
                            true,
                            0,
                            None,
                        );
                        assert!(!swallowed_unsigned);

                        self.delivered.borrow_mut().push(ch);
                        accepted += 2; // keydown + keyup
                    }
                    self.stats = Some(SendInputStats {
                        sent_events: accepted,
                        accepted_events: accepted,
                        unicode_chars: text.chars().count(),
                    });
                    Ok(())
                }

                fn update_composition(&mut self, _view: &CompositionView) -> Result<(), FrontendError> {
                    Ok(())
                }

                fn clear_composition(&mut self) -> Result<(), FrontendError> {
                    Ok(())
                }
            }

            let mut sink = ReentrantSink {
                state: Rc::clone(state),
                delivered: Rc::clone(&rt.delivered_to_app),
                stats: None,
            };

            let swallowed = dispatch_key_event(&mut rt.session, &mut sink, event).unwrap();
            if let Some(stats) = sink.stats {
                rt.trace.record_send_input(stats).unwrap();
            }
            rt.trace
                .finish_received_key(
                    seq,
                    run_keys,
                    0,
                    0,
                    0x10,
                    extra_info,
                    is_injected,
                    decision,
                    swallowed,
                    event.code == KeyCode::Enter,
                )
                .unwrap();
            swallowed
        }

        // Send "kakikukeko" + Enter as external injected events (dwExtraInfo = 0)
        for ch in "kakikukeko".chars() {
            assert!(simulated_hook_proc(&hook_state, KeyEvent::char(ch), true, 0, None));
        }
        assert!(simulated_hook_proc(
            &hook_state,
            KeyEvent::key(KeyCode::Enter),
            true,
            0,
            None
        ));

        // Target app received "かきくけこ" without RefCell panic!
        assert_eq!(*delivered.borrow(), "かきくけこ");
        let rt = hook_state.borrow();
        let c = rt.trace.counters();
        assert_eq!(c.total_hook_received, 11);
        assert_eq!(c.run_hook_received, 0);
        assert_eq!(c.total_send_input_accepted, 10);
        assert_eq!(c.total_unicode_chars, 5);
    }
}
