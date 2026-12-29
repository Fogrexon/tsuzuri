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

/// Registry GUID string (without braces, uppercase) for `CLSID_TSUZURI_TIP`
/// (`{7D3A6A21-4B8E-4E63-9C4D-1F2E8B5A7301}`).
pub const TSUZURI_TIP_CLSID_HEX: &str = "7D3A6A21-4B8E-4E63-9C4D-1F2E8B5A7301";

/// Win32 `LANGID` for Japanese (`ja-JP`, `0x0411`).
pub const LANGID_JAPANESE: u16 = 0x0411;

/// Win32 `IME_CMODE_NATIVE` (Hiragana / Katakana / Hanja / Hangul conversion active).
pub const IME_CMODE_NATIVE: u32 = 0x0001;

/// Win32 `IME_CMODE_FULLSHAPE` (full-width alphanumeric / full-width kana active).
pub const IME_CMODE_FULLSHAPE: u32 = 0x0008;

/// Determines whether an external CJK IME (such as Microsoft IME) is actively
/// converting non-ASCII input on the foreground window.
///
/// On Windows 10/11 Microsoft IME, half-width alphanumeric (`A`) mode may report
/// either `IMC_GETOPENSTATUS == 0` OR `IMC_GETOPENSTATUS != 0` with
/// `(IMC_GETCONVERSIONMODE & (IME_CMODE_NATIVE | IME_CMODE_FULLSHAPE)) == 0`.
/// Treating half-width alphanumeric mode as NOT converting ensures Tsuzuri's
/// low-level hook works on Japanese Windows 11 when MS-IME is OFF (`A`), while
/// still passing through cleanly whenever MS-IME is ON (`あ` / `ア` / `Ａ`).
#[inline]
pub const fn is_imm_actively_converting(imm_open: bool, conv_mode: Option<u32>) -> bool {
    if !imm_open {
        return false;
    }
    match conv_mode {
        Some(mode) => (mode & (IME_CMODE_NATIVE | IME_CMODE_FULLSHAPE)) != 0,
        None => true,
    }
}

/// Raw result of querying the foreground window's IMM state via `SendMessageTimeoutW`.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ImmQueryOutcome {
    /// Query succeeded (or window has no default IME window): state is known.
    Known { open: bool, conv_mode: Option<u32> },
    /// `SendMessageTimeoutW(IMC_GETOPENSTATUS)` timed out while the foreground thread
    /// (e.g. Microsoft IME mid-conversion) was busy.
    TimedOut,
}

/// Cached IMM state for a specific foreground focus target, used as fallback when
/// a subsequent `SendMessageTimeoutW` times out mid-typing.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct CachedImmStatus {
    pub open: bool,
    pub conv_mode: Option<u32>,
    pub converting: bool,
}

/// Resolves an [`ImmQueryOutcome`] into `(open, conv_mode, converting)`, falling back
/// to the last known same-focus [`CachedImmStatus`] on transient `SendMessageTimeoutW`
/// timeouts so a busy MS-IME never causes the hook to steal mid-word keystrokes.
#[inline]
pub const fn resolve_imm_status_with_fallback(
    outcome: ImmQueryOutcome,
    cached: Option<CachedImmStatus>,
) -> CachedImmStatus {
    match outcome {
        ImmQueryOutcome::Known { open, conv_mode } => CachedImmStatus {
            open,
            conv_mode,
            converting: is_imm_actively_converting(open, conv_mode),
        },
        ImmQueryOutcome::TimedOut => match cached {
            Some(prev) => prev,
            None => CachedImmStatus {
                open: false,
                conv_mode: None,
                converting: false,
            },
        },
    }
}

/// Classification of `HKCU\Control Panel\International\User Profile\InputMethodOverride`.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum InputMethodOverrideKind {
    /// Override selects Tsuzuri's own TSF TIP (`CLSID_TSUZURI_TIP`).
    TsuzuriTsf,
    /// Override selects another TSF TIP (e.g. Microsoft IME).
    ExternalTip,
    /// Override selects a plain keyboard layout (e.g. `0409:00000409`).
    PlainKeyboardLayout,
}

/// Parses `HKCU\Control Panel\International\User Profile\InputMethodOverride`
/// (e.g. `0411:{7D3A6A21-...}{7D3A6A22-...}` or `0409:00000409`) into `(lang_id, kind)`.
pub fn parse_input_method_override(raw: &str) -> Option<(u16, InputMethodOverrideKind)> {
    let trimmed = raw.trim();
    let (lang_hex, rest) = trimmed.split_once(':')?;
    let lang_id = u16::from_str_radix(lang_hex.trim(), 16).ok()?;
    let rest_trim = rest.trim();
    if rest_trim.starts_with('{') {
        let upper = rest_trim.to_ascii_uppercase();
        if upper.contains(TSUZURI_TIP_CLSID_HEX) {
            Some((lang_id, InputMethodOverrideKind::TsuzuriTsf))
        } else {
            Some((lang_id, InputMethodOverrideKind::ExternalTip))
        }
    } else if !rest_trim.is_empty() {
        Some((lang_id, InputMethodOverrideKind::PlainKeyboardLayout))
    } else {
        None
    }
}

/// Snapshot of the foreground window's active IME / TSF TIP state, passed into
/// [`evaluate_ime_conflict`] so the conflict-avoidance policy is unit-tested on Linux.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct ForegroundImeContext {
    /// True when `tsuzuri_tsf.dll` reports (via `Local\TsuzuriTsfActiveStateV2` / legacy SHM)
    /// that Tsuzuri TSF TIP is actively attached to the foreground process/thread.
    pub tsuzuri_tsf_shm_active: bool,
    /// Raw IMM open status (`IMC_GETOPENSTATUS != 0`) on the foreground window (diagnostic).
    pub imm_ime_open: bool,
    /// Raw IMM conversion mode (`IMC_GETCONVERSIONMODE`) when `imm_ime_open == true` (diagnostic).
    pub imm_conv_mode: Option<u32>,
    /// Effective external IME active flag (`is_imm_actively_converting(imm_ime_open, imm_conv_mode)`).
    pub imm_ime_converting: bool,
    /// Primary language ID of the foreground thread's `HKL` (`(hkl as usize & 0xFFFF) as u16`).
    pub fg_lang_id: u16,
    /// Raw `HKL` handle value for diagnostics.
    pub fg_hkl: usize,
    /// Foreground window PID / TID for diagnostics.
    pub fg_pid: u32,
    pub fg_tid: u32,
    /// PID / TID read from TSF active shared memory for diagnostics.
    pub shm_pid: u32,
    pub shm_tid: u32,
    /// Parsed `InputMethodOverride` for diagnostics (NOT used to blindly pass through
    /// when MS-IME is closed/alphanumeric or when TSF DLL is not loaded in the foreground app).
    pub input_method_override: Option<(u16, InputMethodOverrideKind)>,
}

/// Decision on whether the low-level hook should handle a key or pass it through
/// to avoid colliding with Tsuzuri TSF TIP or an external IME (Microsoft IME, etc.).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ImeConflictDecision {
    /// No conflicting TSF TIP or actively converting external IME -> process in low-level hook.
    ProcessInHook,
    /// Tsuzuri's own TSF TIP is active in the foreground process/thread -> pass through.
    PassThroughTsuzuriTsf,
    /// An external IME (such as Microsoft IME in あ/ア/Ａ mode) is actively converting -> pass through.
    PassThroughExternalIme,
}

impl ImeConflictDecision {
    pub fn should_process_in_hook(self) -> bool {
        matches!(self, Self::ProcessInHook)
    }

    pub fn as_str(self) -> &'static str {
        match self {
            Self::ProcessInHook => "process_in_hook",
            Self::PassThroughTsuzuriTsf => "pass_through_tsuzuri_tsf",
            Self::PassThroughExternalIme => "pass_through_external_ime",
        }
    }
}

/// Pure, OS-independent IME conflict avoidance policy based strictly on the
/// foreground window's actual runtime state.
///
/// Rules:
/// 1. If Tsuzuri's TSF TIP is actively attached to the foreground process/thread
///    (`tsuzuri_tsf_shm_active == true`), ALWAYS pass through (`PassThroughTsuzuriTsf`)
///    so TSF handles input alone without double conversion.
/// 2. If an external CJK IME is actively open and in a converting mode
///    (`imm_ime_converting == true`, e.g. MS-IME in `あ`/`ア`/`Ａ` mode), pass through
///    (`PassThroughExternalIme`) to prevent MS-IME collision.
/// 3. Otherwise (`ProcessInHook`): even on Japanese Windows 11 where `fg_lang_id == 0x0411`
///    and MS-IME is installed (in half-width `A` mode), Tsuzuri's hook processes keys
///    normally instead of silently passing everything through.
pub fn evaluate_ime_conflict(ctx: ForegroundImeContext) -> ImeConflictDecision {
    if ctx.tsuzuri_tsf_shm_active {
        return ImeConflictDecision::PassThroughTsuzuriTsf;
    }
    if ctx.imm_ime_converting {
        return ImeConflictDecision::PassThroughExternalIme;
    }
    ImeConflictDecision::ProcessInHook
}

/// Identifies the active foreground window and focused child control HWND.
/// Tracking BOTH catches top-level window switches (e.g. Notepad A -> Notepad B)
/// AND intra-window control focus switches (e.g. TextBox A -> TextBox B in the same Form).
#[derive(Debug, Default, Clone, Copy, PartialEq, Eq)]
pub struct FocusTarget {
    pub foreground_hwnd: isize,
    pub focus_hwnd: isize,
}

/// Stateful tracker that reports `true` whenever focus moves to a different
/// window or child control.
#[derive(Debug, Default, Clone, Copy)]
pub struct FocusTracker {
    last: Option<FocusTarget>,
}

impl FocusTracker {
    /// Records the current focus target and returns `true` iff it differs from
    /// the previously observed target.
    pub fn observe(&mut self, current: FocusTarget) -> bool {
        let changed = match self.last {
            Some(prev) => prev != current,
            None => false,
        };
        self.last = Some(current);
        changed
    }

    pub fn last(&self) -> Option<FocusTarget> {
        self.last
    }
}

/// Win32 mouse messages observed by `WH_MOUSE_LL` that indicate the user clicked
/// (potentially moving the caret or switching DOM input fields inside the same
/// Chromium/Electron HWND where `GetForegroundWindow`/`hwndFocus` do not change).
pub const WM_LBUTTONDOWN_MSG: u32 = 0x0201;
pub const WM_RBUTTONDOWN_MSG: u32 = 0x0204;
pub const WM_MBUTTONDOWN_MSG: u32 = 0x0207;

/// Returns `true` when a `WH_MOUSE_LL` message represents a mouse button click that
/// should discard any uncommitted composition & `left_context` (without swallowing the click).
#[inline]
pub const fn is_mouse_click_reset_message(msg: u32) -> bool {
    matches!(
        msg,
        WM_LBUTTONDOWN_MSG | WM_RBUTTONDOWN_MSG | WM_MBUTTONDOWN_MSG
    )
}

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
        self.finish_received_key_with_diag(
            seq,
            run_keys,
            vk_code,
            scan_code,
            flags,
            extra_info,
            is_injected,
            decision,
            consumed,
            is_enter,
            None,
        )
    }

    /// Writes the JSONL trace line with optional foreground IME conflict diagnostics
    /// (zero cost when trace is disabled in production).
    #[allow(clippy::too_many_arguments)]
    pub fn finish_received_key_with_diag(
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
        ime_diag: Option<(ImeConflictDecision, ForegroundImeContext)>,
    ) -> io::Result<()> {
        let summary = format!(
            "hook received keys={} send_input_accepted={} unicode_chars={}",
            run_keys, self.counters.run_send_input_accepted, self.counters.run_unicode_chars
        );
        let mut record = json!({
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
        if let Some((conflict, ctx)) = ime_diag {
            if let Some(obj) = record.as_object_mut() {
                obj.insert("ime_conflict".to_string(), json!(conflict.as_str()));
                obj.insert(
                    "ime_diag".to_string(),
                    json!({
                        "tsuzuri_tsf_shm_active": ctx.tsuzuri_tsf_shm_active,
                        "imm_ime_open": ctx.imm_ime_open,
                        "imm_conv_mode": ctx.imm_conv_mode.map(|m| format!("0x{:04x}", m)),
                        "imm_ime_converting": ctx.imm_ime_converting,
                        "fg_lang_id": format!("0x{:04x}", ctx.fg_lang_id),
                        "fg_hkl": format!("0x{:x}", ctx.fg_hkl),
                        "fg_pid": ctx.fg_pid,
                        "fg_tid": ctx.fg_tid,
                        "shm_pid": ctx.shm_pid,
                        "shm_tid": ctx.shm_tid,
                        "input_method_override": ctx.input_method_override.map(|(l, k)| format!("0x{:04x}:{k:?}", l)),
                    }),
                );
            }
        }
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

    #[test]
    fn ime_conflict_policy_passes_through_for_tsuzuri_tsf_and_active_ms_ime_but_works_on_jp_win11()
    {
        // 1. Plain en-US app -> process in hook.
        assert_eq!(
            evaluate_ime_conflict(ForegroundImeContext {
                fg_lang_id: 0x0409,
                ..Default::default()
            }),
            ImeConflictDecision::ProcessInHook
        );

        // 2. Tsuzuri TSF active via shared memory (foreground PID/TID matched) -> pass through.
        assert_eq!(
            evaluate_ime_conflict(ForegroundImeContext {
                tsuzuri_tsf_shm_active: true,
                fg_lang_id: LANGID_JAPANESE,
                ..Default::default()
            }),
            ImeConflictDecision::PassThroughTsuzuriTsf
        );

        // 3. Japanese Windows 11 with MS-IME installed (InputMethodOverride = MS-IME or None)
        //    but MS-IME is in half-width alphanumeric (`A`) mode -> MUST ProcessInHook!
        let ov_msime = parse_input_method_override(
            "0411:{03B5835F-33FD-46D7-B237-E5A3C60E1520}{A76C93D9-91F4-4109-97F5-D71C7072531F}",
        );
        assert_eq!(
            ov_msime,
            Some((LANGID_JAPANESE, InputMethodOverrideKind::ExternalTip))
        );
        assert!(!is_imm_actively_converting(false, None));
        assert!(!is_imm_actively_converting(true, Some(0x0000))); // Win11 MS-IME `A` mode with open=1
        assert_eq!(
            evaluate_ime_conflict(ForegroundImeContext {
                fg_lang_id: LANGID_JAPANESE,
                imm_ime_open: true,
                imm_conv_mode: Some(0x0000),
                imm_ime_converting: is_imm_actively_converting(true, Some(0x0000)),
                input_method_override: ov_msime,
                ..Default::default()
            }),
            ImeConflictDecision::ProcessInHook
        );

        // 4. Microsoft IME actively OPEN in Hiragana (`あ`) mode (`NATIVE | FULLSHAPE`) -> pass through.
        assert!(is_imm_actively_converting(true, Some(0x0019)));
        assert!(is_imm_actively_converting(true, Some(IME_CMODE_NATIVE)));
        assert!(is_imm_actively_converting(true, Some(IME_CMODE_FULLSHAPE)));
        assert!(is_imm_actively_converting(true, None));
        assert_eq!(
            evaluate_ime_conflict(ForegroundImeContext {
                fg_lang_id: LANGID_JAPANESE,
                imm_ime_open: true,
                imm_conv_mode: Some(0x0019),
                imm_ime_converting: is_imm_actively_converting(true, Some(0x0019)),
                input_method_override: ov_msime,
                ..Default::default()
            }),
            ImeConflictDecision::PassThroughExternalIme
        );

        // 5. InputMethodOverride=TsuzuriTsf alone when TSF DLL is NOT loaded in foreground app
        //    (tsuzuri_tsf_shm_active=false, e.g. sandboxed/un-restarted browser) -> ProcessInHook
        //    so user is never left with "no reaction at all".
        let ov_tsuzuri = parse_input_method_override(
            "0411:{7D3A6A21-4B8E-4E63-9C4D-1F2E8B5A7301}{7D3A6A22-4B8E-4E63-9C4D-1F2E8B5A7302}",
        );
        assert_eq!(
            ov_tsuzuri,
            Some((LANGID_JAPANESE, InputMethodOverrideKind::TsuzuriTsf))
        );
        assert_eq!(
            evaluate_ime_conflict(ForegroundImeContext {
                fg_lang_id: LANGID_JAPANESE,
                tsuzuri_tsf_shm_active: false,
                input_method_override: ov_tsuzuri,
                ..Default::default()
            }),
            ImeConflictDecision::ProcessInHook
        );

        // 6. T-13 JIS keyboard layout loaded directly (HKL=0x0411, no TIP, IMM closed) -> ProcessInHook.
        let ov_enus = parse_input_method_override("0409:00000409");
        assert_eq!(
            ov_enus,
            Some((0x0409, InputMethodOverrideKind::PlainKeyboardLayout))
        );
        assert_eq!(
            evaluate_ime_conflict(ForegroundImeContext {
                fg_lang_id: LANGID_JAPANESE,
                input_method_override: ov_enus,
                ..Default::default()
            }),
            ImeConflictDecision::ProcessInHook
        );
    }

    #[test]
    fn focus_tracker_detects_both_window_and_child_control_changes() {
        let mut tracker = FocusTracker::default();
        let box_a = FocusTarget {
            foreground_hwnd: 100,
            focus_hwnd: 101,
        };
        let box_b_same_form = FocusTarget {
            foreground_hwnd: 100,
            focus_hwnd: 102,
        };
        let other_window = FocusTarget {
            foreground_hwnd: 200,
            focus_hwnd: 201,
        };

        // First observation establishes baseline (no reset).
        assert!(!tracker.observe(box_a));
        assert!(!tracker.observe(box_a));

        // Switching to another TextBox inside the SAME Form triggers reset.
        assert!(tracker.observe(box_b_same_form));
        assert!(!tracker.observe(box_b_same_form));

        // Switching to a different top-level window triggers reset.
        assert!(tracker.observe(other_window));
        assert!(!tracker.observe(other_window));
    }

    #[test]
    fn mouse_click_reset_policy_matches_button_downs_and_ignores_moves() {
        assert!(is_mouse_click_reset_message(WM_LBUTTONDOWN_MSG));
        assert!(is_mouse_click_reset_message(WM_RBUTTONDOWN_MSG));
        assert!(is_mouse_click_reset_message(WM_MBUTTONDOWN_MSG));
        assert!(!is_mouse_click_reset_message(0x0200)); // WM_MOUSEMOVE
        assert!(!is_mouse_click_reset_message(0x0202)); // WM_LBUTTONUP
        assert!(!is_mouse_click_reset_message(0x020A)); // WM_MOUSEWHEEL
    }

    #[test]
    fn trace_recorder_emits_ime_conflict_diagnostics_when_provided() {
        let mut rec = HookTraceRecorder::in_memory();
        let (seq, run_keys) = rec.begin_received_key();
        let ctx = ForegroundImeContext {
            tsuzuri_tsf_shm_active: false,
            imm_ime_open: true,
            imm_conv_mode: Some(0x0019),
            imm_ime_converting: true,
            fg_lang_id: LANGID_JAPANESE,
            fg_hkl: 0x0411_0411,
            fg_pid: 1234,
            fg_tid: 5678,
            shm_pid: 0,
            shm_tid: 0,
            input_method_override: None,
        };
        rec.finish_received_key_with_diag(
            seq,
            run_keys,
            0x4E,
            0x31,
            0,
            0,
            false,
            InjectedDecision::AcceptPhysical,
            false,
            false,
            Some((ImeConflictDecision::PassThroughExternalIme, ctx)),
        )
        .unwrap();

        let text = rec.buffer_text();
        let val: serde_json::Value = serde_json::from_str(text.trim()).expect("valid JSONL");
        assert_eq!(val["ime_conflict"], "pass_through_external_ime");
        assert_eq!(val["ime_diag"]["imm_ime_open"], true);
        assert_eq!(val["ime_diag"]["imm_conv_mode"], "0x0019");
        assert_eq!(val["ime_diag"]["imm_ime_converting"], true);
        assert_eq!(val["ime_diag"]["fg_lang_id"], "0x0411");
        assert_eq!(val["ime_diag"]["fg_pid"], 1234);
        assert_eq!(val["ime_diag"]["fg_tid"], 5678);
    }

    #[test]
    fn imm_timeout_preserves_cached_same_focus_converting_state() {
        // Known active MS-IME Hiragana mode (0x0019) -> converting = true
        let active = resolve_imm_status_with_fallback(
            ImmQueryOutcome::Known {
                open: true,
                conv_mode: Some(0x0019),
            },
            None,
        );
        assert!(active.open);
        assert!(active.converting);

        // Transient SendMessageTimeoutW timeout on the next keystroke (e.g. 'I' while
        // MS-IME is busy processing 'N') MUST preserve converting=true so hook passes through!
        let on_timeout = resolve_imm_status_with_fallback(ImmQueryOutcome::TimedOut, Some(active));
        assert_eq!(on_timeout, active);
        assert!(on_timeout.converting);

        // When MS-IME is genuinely closed (A mode) -> Known { open: false } clears converting=false
        let closed = resolve_imm_status_with_fallback(
            ImmQueryOutcome::Known {
                open: false,
                conv_mode: None,
            },
            Some(active),
        );
        assert!(!closed.open);
        assert!(!closed.converting);

        // Timeout while cached state was A-mode stays converting=false (hook still works)
        let timeout_in_a_mode =
            resolve_imm_status_with_fallback(ImmQueryOutcome::TimedOut, Some(closed));
        assert!(!timeout_in_a_mode.converting);
    }
}
