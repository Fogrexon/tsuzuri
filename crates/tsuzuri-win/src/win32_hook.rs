//! Windows `WH_KEYBOARD_LL` + `SendInput(KEYEVENTF_UNICODE)` frontend.
//!
//! This is the Phase 1 minimal vertical slice used to validate end-to-end UX
//! (romaji -> deterministic hiragana -> conversion engine -> Japanese text into
//! any Windows application). It implements `tsuzuri_core::TextOutputSink` and
//! `tsuzuri_core::InputFrontend` so that the core session can later be moved
//! into `tsuzuri-tsf` (COM in-proc DLL) without changing `tsuzuri-core`.
//!
//! Self-injection protection (SPEC §5.3 / TESTS.md §2.8):
//! - Every `SendInput` event emitted by Tsuzuri is stamped with
//!   `dwExtraInfo = TSUZURI_SENDINPUT_SIGNATURE` (`0x5453_5A52`).
//! - By default (`HookOptions::accept_injected == false`), all `LLKHF_INJECTED`
//!   events are ignored.
//! - When test-only `--test-accept-injected` / `TSUZURI_TEST_ACCEPT_INJECTED=1`
//!   is enabled, unsigned external injected events (such as `Invoke-KeyDropTest.ps1`)
//!   are accepted, while Tsuzuri's own signature-stamped events remain unconditionally
//!   excluded to prevent feedback loops.

use std::cell::RefCell;
use std::mem::size_of;
use std::path::PathBuf;
use std::ptr::{null, null_mut};
use std::rc::Rc;
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use tracing::{debug, error, info, warn};
use tsuzuri_core::{
    dispatch_key_event, is_external_edit_or_navigation_key, CompositionView, FrontendError,
    ImeMode, ImePhase, ImeSession, InputFrontend, KeyCode, KeyEvent, Modifiers, SidecarState,
    TextOutputSink, UpdateConfig,
};
use windows_sys::Win32::Foundation::{CloseHandle, HWND, LPARAM, LRESULT, WPARAM};
use windows_sys::Win32::System::LibraryLoader::GetModuleHandleW;
use windows_sys::Win32::System::Memory::{
    MapViewOfFile, OpenFileMappingW, UnmapViewOfFile, FILE_MAP_READ,
};
use windows_sys::Win32::System::Registry::{
    RegCloseKey, RegOpenKeyExW, RegQueryValueExW, HKEY, HKEY_CURRENT_USER, KEY_READ, REG_SZ,
};
use windows_sys::Win32::UI::Input::Ime::ImmGetDefaultIMEWnd;
use windows_sys::Win32::UI::Input::KeyboardAndMouse::{
    GetAsyncKeyState, GetKeyState, GetKeyboardLayout, MapVirtualKeyExW, SendInput, ToUnicodeEx,
    HKL, INPUT, INPUT_0, INPUT_KEYBOARD, KEYBDINPUT, KEYEVENTF_KEYUP, KEYEVENTF_UNICODE,
    MAPVK_VK_TO_VSC, VK_CAPITAL, VK_CONTROL, VK_MENU, VK_SHIFT,
};
use windows_sys::Win32::UI::WindowsAndMessaging::{
    CallNextHookEx, DispatchMessageW, GetForegroundWindow, GetGUIThreadInfo, GetMessageW,
    GetWindowThreadProcessId, SendMessageTimeoutW, SetWindowsHookExW, TranslateMessage,
    UnhookWindowsHookEx, GUITHREADINFO, HHOOK, KBDLLHOOKSTRUCT, LLKHF_INJECTED, MSG,
    SMTO_ABORTIFHUNG, SMTO_BLOCK, WH_KEYBOARD_LL, WH_MOUSE_LL, WM_KEYDOWN, WM_SYSKEYDOWN,
};

use crate::candidate_ui::Win32CandidateWindow;
use crate::hook_policy::{
    evaluate_hook_event, evaluate_ime_conflict, is_mouse_click_reset_message,
    is_self_sendinput_signature, parse_input_method_override, resolve_imm_status_with_fallback,
    CachedImmStatus, FocusTarget, FocusTracker, ForegroundImeContext, HookOptions,
    HookTraceRecorder, ImmQueryOutcome, InputMethodOverrideKind, SendInputStats, LANGID_JAPANESE,
    TSUZURI_SENDINPUT_SIGNATURE,
};
use crate::key_layout::{
    build_key_state_for_tounicode, translate_vk_with_resolver, ToUnicodeOutcome,
    TOUNICODE_FLAG_NO_STATE_CHANGE,
};
use crate::settings_model::resolve_settings_save_path;
use crate::tray_ui::Win32TrayIcon;
use crate::updater_win::Win32UpdateService;

type SharedTrace = Rc<RefCell<Option<HookTraceRecorder>>>;

/// `TextOutputSink` backed by Win32 `SendInput(KEYEVENTF_UNICODE)` + resident
/// non-activating Win32 candidate popup window + stderr fallback.
pub struct Win32SendInputSink {
    trace: SharedTrace,
    popup: Option<Win32CandidateWindow>,
    sidecar_state: Option<Arc<Mutex<SidecarState>>>,
}

impl Win32SendInputSink {
    pub fn new() -> Self {
        Self {
            trace: Rc::new(RefCell::new(None)),
            popup: None,
            sidecar_state: None,
        }
    }

    fn with_runtime(
        trace: SharedTrace,
        popup: Option<Win32CandidateWindow>,
        sidecar_state: Option<Arc<Mutex<SidecarState>>>,
    ) -> Self {
        Self {
            trace,
            popup,
            sidecar_state,
        }
    }

    fn sidecar_status_text(&self) -> Option<String> {
        self.sidecar_state
            .as_ref()
            .and_then(|st| st.lock().ok().map(|s| format!("sidecar: {s}")))
    }

    fn send_unicode_str(&self, text: &str) -> Result<SendInputStats, FrontendError> {
        let unicode_chars = text.chars().count();
        let mut inputs: Vec<INPUT> = Vec::with_capacity(text.len() * 2);
        for unit in text.encode_utf16() {
            // Key down — stamped with TSUZURI_SENDINPUT_SIGNATURE for unconditional self-exclusion.
            inputs.push(INPUT {
                r#type: INPUT_KEYBOARD,
                Anonymous: INPUT_0 {
                    ki: KEYBDINPUT {
                        wVk: 0,
                        wScan: unit,
                        dwFlags: KEYEVENTF_UNICODE,
                        time: 0,
                        dwExtraInfo: TSUZURI_SENDINPUT_SIGNATURE,
                    },
                },
            });
            // Key up — stamped with TSUZURI_SENDINPUT_SIGNATURE.
            inputs.push(INPUT {
                r#type: INPUT_KEYBOARD,
                Anonymous: INPUT_0 {
                    ki: KEYBDINPUT {
                        wVk: 0,
                        wScan: unit,
                        dwFlags: KEYEVENTF_UNICODE | KEYEVENTF_KEYUP,
                        time: 0,
                        dwExtraInfo: TSUZURI_SENDINPUT_SIGNATURE,
                    },
                },
            });
        }

        if inputs.is_empty() {
            return Ok(SendInputStats::default());
        }

        let sent_events = inputs.len() as u32;
        let accepted_events = unsafe {
            SendInput(sent_events, inputs.as_ptr(), size_of::<INPUT>() as i32)
        };
        let stats = SendInputStats {
            sent_events,
            accepted_events,
            unicode_chars,
        };

        if let Ok(mut trace_guard) = self.trace.try_borrow_mut() {
            if let Some(ref mut recorder) = *trace_guard {
                if let Err(err) = recorder.record_send_input(stats) {
                    error!(error = %err, "failed to write SendInput trace record");
                }
            }
        }

        if accepted_events != sent_events {
            return Err(FrontendError::Output(format!(
                "SendInput accepted {accepted_events} of {sent_events} events"
            )));
        }
        Ok(stats)
    }
}

impl Default for Win32SendInputSink {
    fn default() -> Self {
        Self::new()
    }
}

impl TextOutputSink for Win32SendInputSink {
    fn commit_text(&mut self, text: &str) -> Result<(), FrontendError> {
        let stats = self.send_unicode_str(text)?;
        info!(
            committed = %text,
            send_input_accepted = stats.accepted_events,
            unicode_chars = stats.unicode_chars,
            "SendInput(KEYEVENTF_UNICODE)"
        );
        Ok(())
    }

    fn update_composition(&mut self, view: &CompositionView) -> Result<(), FrontendError> {
        if let Some(ref popup) = self.popup {
            let sc = self.sidecar_status_text();
            popup.update(view, sc.as_deref());
        }

        let mode_label = match view.mode {
            ImeMode::Direct => "DIRECT",
            ImeMode::Hiragana => "あ",
        };
        match view.phase {
            ImePhase::Empty => {
                debug!("[Tsuzuri:{mode_label}] (ready)");
            }
            ImePhase::Composing => {
                if view.showing_raw_romaji {
                    eprintln!("[Tsuzuri:{mode_label}:RAW] {}", view.raw_romaji);
                } else {
                    let flag = if view.is_suspicious {
                        format!(" [? cost={:.1}]", view.best_romaji_cost)
                    } else {
                        String::new()
                    };
                    let dp_list: Vec<String> = view
                        .romaji_candidates
                        .iter()
                        .enumerate()
                        .map(|(i, c)| {
                            if i == view.selected_romaji_index {
                                format!("[{}:{}]", i + 1, c.hiragana)
                            } else {
                                format!("{}:{}", i + 1, c.hiragana)
                            }
                        })
                        .collect();
                    eprintln!(
                        "[Tsuzuri:{mode_label}]{flag} {}  (Tab/↑↓: {})",
                        view.preedit_text(),
                        dp_list.join(" ")
                    );
                }
            }
            ImePhase::Converting => {
                let list: Vec<String> = view
                    .candidates
                    .iter()
                    .enumerate()
                    .map(|(i, c)| {
                        if i == view.selected_index {
                            format!("[{}:{}]", i + 1, c.text)
                        } else {
                            format!("{}:{}", i + 1, c.text)
                        }
                    })
                    .collect();
                eprintln!("[Tsuzuri:{mode_label}] {}", list.join(" "));
            }
        }
        Ok(())
    }

    fn clear_composition(&mut self) -> Result<(), FrontendError> {
        if let Some(ref popup) = self.popup {
            popup.hide();
        }
        debug!("composition cleared");
        Ok(())
    }
}

/// Must match `tsuzuri-tsf`'s `TSF_ACTIVE_SHM_NAME_V2` (16 bytes: `[pid, tid, tick_lo, tick_hi]`).
const TSF_ACTIVE_SHM_NAME_V2: &str = "Local\\TsuzuriTsfActiveStateV2";
/// Legacy 8-byte SHM name written by older `tsuzuri_tsf.dll` builds during upgrades.
const TSF_ACTIVE_SHM_NAME_LEGACY: &str = "Local\\TsuzuriTsfActiveState";

const WM_IME_CONTROL_MSG: u32 = 0x0283;
const IMC_GETCONVERSIONMODE_CMD: usize = 0x0001;
const IMC_GETOPENSTATUS_CMD: usize = 0x0005;
const IMM_OPEN_TIMEOUT_MS: u32 = 60;
const IMM_CONV_TIMEOUT_MS: u32 = 40;
const IMM_CACHE_TTL_MS: u64 = 5000;

struct CachedOverride {
    value: Option<(u16, InputMethodOverrideKind)>,
    fetched_at: Instant,
}

#[derive(Clone, Copy)]
struct ImmCacheEntry {
    target: FocusTarget,
    status: CachedImmStatus,
    updated_at: Instant,
}

struct HookRuntime {
    session: *mut ImeSession,
    sink: Win32SendInputSink,
    options: HookOptions,
    trace: SharedTrace,
    focus_tracker: FocusTracker,
    cached_override: Option<CachedOverride>,
    cached_imm: Option<ImmCacheEntry>,
}

thread_local! {
    static HOOK_STATE: RefCell<Option<HookRuntime>> = const { RefCell::new(None) };
}

fn to_wide_null(s: &str) -> Vec<u16> {
    s.encode_utf16().chain(std::iter::once(0)).collect()
}

fn read_tsf_active_shm_mapping(name: &str, bytes: usize) -> Option<(u32, u32)> {
    let name_w = to_wide_null(name);
    unsafe {
        let handle = OpenFileMappingW(FILE_MAP_READ, 0, name_w.as_ptr());
        if handle.is_null() {
            return None;
        }
        let view = MapViewOfFile(handle, FILE_MAP_READ, 0, 0, bytes);
        let result = if !view.Value.is_null() {
            let ptr = view.Value as *const u32;
            let pid = std::ptr::read_volatile(ptr);
            let tid = std::ptr::read_volatile(ptr.add(1));
            let _ = UnmapViewOfFile(view);
            Some((pid, tid))
        } else {
            None
        };
        let _ = CloseHandle(handle);
        result
    }
}

fn query_tsuzuri_tsf_shm(fg_pid: u32, fg_tid: u32, focus_tid: u32) -> (bool, u32, u32) {
    let (shm_pid, shm_tid) = read_tsf_active_shm_mapping(TSF_ACTIVE_SHM_NAME_V2, 16)
        .or_else(|| read_tsf_active_shm_mapping(TSF_ACTIVE_SHM_NAME_LEGACY, 8))
        .unwrap_or((0, 0));
    let active = fg_pid != 0
        && shm_pid == fg_pid
        && (shm_tid == fg_tid || (focus_tid != 0 && shm_tid == focus_tid));
    (active, shm_pid, shm_tid)
}

fn read_hkcu_input_method_override() -> Option<(u16, InputMethodOverrideKind)> {
    unsafe {
        let subkey = to_wide_null("Control Panel\\International\\User Profile");
        let mut hkey: HKEY = null_mut();
        let status = RegOpenKeyExW(HKEY_CURRENT_USER, subkey.as_ptr(), 0, KEY_READ, &mut hkey);
        if status != 0 {
            return None;
        }
        let val_name = to_wide_null("InputMethodOverride");
        let mut reg_type: u32 = 0;
        let mut byte_len: u32 = 0;
        let q1 = RegQueryValueExW(
            hkey,
            val_name.as_ptr(),
            null_mut(),
            &mut reg_type,
            null_mut(),
            &mut byte_len,
        );
        if q1 != 0 || reg_type != REG_SZ || byte_len < 2 {
            let _ = RegCloseKey(hkey);
            return None;
        }
        let mut buf = vec![0u16; (byte_len as usize + 1) / 2];
        let q2 = RegQueryValueExW(
            hkey,
            val_name.as_ptr(),
            null_mut(),
            &mut reg_type,
            buf.as_mut_ptr() as *mut u8,
            &mut byte_len,
        );
        let _ = RegCloseKey(hkey);
        if q2 != 0 {
            return None;
        }
        let end = buf.iter().position(|&c| c == 0).unwrap_or(buf.len());
        let text = String::from_utf16_lossy(&buf[..end]);
        parse_input_method_override(&text)
    }
}

fn is_cjk_ime_lang(lang_id: u16) -> bool {
    matches!(lang_id, LANGID_JAPANESE | 0x0804 | 0x0404 | 0x0412)
}

/// Queries the foreground window's actual IMM open status and conversion mode.
/// Distinguishes a genuine closed IME (`Known { open: false }`) from a transient
/// `SendMessageTimeoutW` timeout (`TimedOut`) while MS-IME is busy processing a prior key.
fn query_imm_status(focus_hwnd: HWND, fg_hwnd: HWND) -> ImmQueryOutcome {
    let ime_wnd = unsafe {
        let w = if !focus_hwnd.is_null() {
            ImmGetDefaultIMEWnd(focus_hwnd)
        } else {
            null_mut()
        };
        if !w.is_null() {
            w
        } else if !fg_hwnd.is_null() && fg_hwnd != focus_hwnd {
            ImmGetDefaultIMEWnd(fg_hwnd)
        } else {
            null_mut()
        }
    };
    if ime_wnd.is_null() {
        return ImmQueryOutcome::Known {
            open: false,
            conv_mode: None,
        };
    }

    unsafe {
        let mut open_result: usize = 0;
        let open_ok = SendMessageTimeoutW(
            ime_wnd,
            WM_IME_CONTROL_MSG,
            IMC_GETOPENSTATUS_CMD,
            0,
            SMTO_ABORTIFHUNG | SMTO_BLOCK,
            IMM_OPEN_TIMEOUT_MS,
            &mut open_result,
        );
        if open_ok == 0 {
            return ImmQueryOutcome::TimedOut;
        }
        if open_result == 0 {
            return ImmQueryOutcome::Known {
                open: false,
                conv_mode: None,
            };
        }

        let mut conv_result: usize = 0;
        let conv_ok = SendMessageTimeoutW(
            ime_wnd,
            WM_IME_CONTROL_MSG,
            IMC_GETCONVERSIONMODE_CMD,
            0,
            SMTO_ABORTIFHUNG | SMTO_BLOCK,
            IMM_CONV_TIMEOUT_MS,
            &mut conv_result,
        );
        let conv_mode = if conv_ok != 0 {
            Some(conv_result as u32)
        } else {
            None
        };
        ImmQueryOutcome::Known {
            open: true,
            conv_mode,
        }
    }
}

/// Captures foreground/focus HWNDs, detects focus changes (resetting composition &
/// `left_context` on switch), and builds [`ForegroundImeContext`] strictly from the
/// foreground window's actual runtime state.
fn inspect_foreground_and_handle_focus(rt: &mut HookRuntime) -> ForegroundImeContext {
    let fg_hwnd = unsafe { GetForegroundWindow() };
    let mut fg_pid: u32 = 0;
    let fg_tid = if !fg_hwnd.is_null() {
        unsafe { GetWindowThreadProcessId(fg_hwnd, &mut fg_pid) }
    } else {
        0
    };

    let focus_hwnd = if fg_tid != 0 {
        let mut gui: GUITHREADINFO = unsafe { std::mem::zeroed() };
        gui.cbSize = size_of::<GUITHREADINFO>() as u32;
        if unsafe { GetGUIThreadInfo(fg_tid, &mut gui) } != 0 {
            gui.hwndFocus
        } else {
            null_mut()
        }
    } else {
        null_mut()
    };

    let focus_tid = if !focus_hwnd.is_null() {
        unsafe { GetWindowThreadProcessId(focus_hwnd, null_mut()) }
    } else {
        0
    };

    let focus_target = FocusTarget {
        foreground_hwnd: fg_hwnd as isize,
        focus_hwnd: focus_hwnd as isize,
    };
    let focus_changed = rt.focus_tracker.observe(focus_target);
    if focus_changed {
        rt.cached_override = None;
        rt.cached_imm = None;
        unsafe {
            let session = &mut *rt.session;
            if session.reset_for_focus_change() {
                debug!(
                    fg_hwnd = focus_target.foreground_hwnd,
                    focus_hwnd = focus_target.focus_hwnd,
                    "focus changed; discarded uncommitted composition and cleared left_context"
                );
            }
            let _ = rt.sink.clear_composition();
        }
    }

    let layout_tid = if focus_tid != 0 { focus_tid } else { fg_tid };
    let hkl = unsafe { GetKeyboardLayout(layout_tid) };
    let fg_hkl = hkl as usize;
    let fg_lang_id = (fg_hkl & 0xFFFF) as u16;

    // 1. Cross-process shared memory signal from tsuzuri_tsf.dll (instant, zero blocking).
    let (tsuzuri_tsf_shm_active, shm_pid, shm_tid) =
        query_tsuzuri_tsf_shm(fg_pid, fg_tid, focus_tid);

    // 2. Actual IMM open status + conversion mode on the foreground window (CJK layouts only).
    //    Half-width alphanumeric ('A') mode reports either open=false OR
    //    (conv_mode & (IME_CMODE_NATIVE | IME_CMODE_FULLSHAPE)) == 0, so we do NOT pass through
    //    when MS-IME is inactive/alphanumeric on Japanese Windows 11.
    //    On transient SendMessageTimeoutW timeout (e.g. MS-IME busy processing a prior key),
    //    fall back to the recent same-focus cached status instead of stealing the key.
    let imm_status = if !tsuzuri_tsf_shm_active && is_cjk_ime_lang(fg_lang_id) {
        let now = Instant::now();
        let prev_cached = rt.cached_imm.and_then(|c| {
            if c.target == focus_target
                && now.duration_since(c.updated_at) <= Duration::from_millis(IMM_CACHE_TTL_MS)
            {
                Some(c.status)
            } else {
                None
            }
        });
        let outcome = query_imm_status(focus_hwnd, fg_hwnd);
        let resolved = resolve_imm_status_with_fallback(outcome, prev_cached);
        if matches!(outcome, ImmQueryOutcome::Known { .. }) {
            rt.cached_imm = Some(ImmCacheEntry {
                target: focus_target,
                status: resolved,
                updated_at: now,
            });
        } else {
            debug!(
                fg_pid,
                fg_tid,
                fallback_converting = resolved.converting,
                "IMM SendMessageTimeoutW timed out; using same-focus cached status"
            );
        }
        resolved
    } else {
        CachedImmStatus {
            open: false,
            conv_mode: None,
            converting: false,
        }
    };
    let imm_ime_open = imm_status.open;
    let imm_conv_mode = imm_status.conv_mode;
    let imm_ime_converting = imm_status.converting;

    // 3. Diagnostic-only HKCU InputMethodOverride (zero cost unless trace or RUST_LOG=debug is active).
    let input_method_override = if rt.options.trace_enabled
        || tracing::enabled!(tracing::Level::DEBUG)
    {
        let now = Instant::now();
        let needs_refresh = match rt.cached_override {
            Some(ref c) => now.duration_since(c.fetched_at) >= Duration::from_millis(250),
            None => true,
        };
        if needs_refresh {
            let val = read_hkcu_input_method_override();
            rt.cached_override = Some(CachedOverride {
                value: val,
                fetched_at: now,
            });
        }
        rt.cached_override.as_ref().and_then(|c| c.value)
    } else {
        None
    };

    ForegroundImeContext {
        tsuzuri_tsf_shm_active,
        imm_ime_open,
        imm_conv_mode,
        imm_ime_converting,
        fg_lang_id,
        fg_hkl,
        fg_pid,
        fg_tid,
        shm_pid,
        shm_tid,
        input_method_override,
    }
}

fn is_key_down(vk: u16) -> bool {
    unsafe { (GetAsyncKeyState(vk as i32) as u16 & 0x8000) != 0 }
}

fn current_modifiers() -> Modifiers {
    Modifiers {
        shift: is_key_down(VK_SHIFT),
        ctrl: is_key_down(VK_CONTROL),
        alt: is_key_down(VK_MENU),
    }
}

fn is_caps_lock_on() -> bool {
    unsafe { (GetKeyState(VK_CAPITAL as i32) & 0x0001) != 0 }
}

fn foreground_keyboard_layout() -> HKL {
    unsafe {
        let hwnd = GetForegroundWindow();
        let tid = if !hwnd.is_null() {
            GetWindowThreadProcessId(hwnd, null_mut())
        } else {
            0
        };
        GetKeyboardLayout(tid)
    }
}

/// Resolves a Win32 virtual key + scan code via `ToUnicodeEx` using the active
/// foreground window's keyboard layout (`HKL`) and live modifier / CapsLock state.
fn resolve_with_tounicode_ex(vk: u16, scan_code: u32, modifiers: Modifiers) -> ToUnicodeOutcome {
    let hkl = foreground_keyboard_layout();
    let key_state = build_key_state_for_tounicode(modifiers, is_caps_lock_on());
    let effective_scan = if scan_code != 0 {
        scan_code
    } else {
        unsafe { MapVirtualKeyExW(vk as u32, MAPVK_VK_TO_VSC, hkl) }
    };
    let mut buf = [0u16; 8];
    let ret = unsafe {
        ToUnicodeEx(
            vk as u32,
            effective_scan,
            key_state.as_ptr(),
            buf.as_mut_ptr(),
            buf.len() as i32,
            TOUNICODE_FLAG_NO_STATE_CHANGE,
            hkl,
        )
    };
    ToUnicodeOutcome::from_raw(ret, &buf)
}

/// Translates a Win32 virtual key + scan code + modifier state into a platform-independent
/// [`KeyEvent`] following the foreground thread's active keyboard layout via `ToUnicodeEx`.
fn translate_vk(vk: u16, scan_code: u32, modifiers: Modifiers) -> Option<KeyEvent> {
    translate_vk_with_resolver(vk, scan_code, modifiers, resolve_with_tounicode_ex)
}

unsafe extern "system" fn low_level_keyboard_proc(
    n_code: i32,
    w_param: WPARAM,
    l_param: LPARAM,
) -> LRESULT {
    if n_code >= 0 {
        let msg = w_param as u32;
        if msg == WM_KEYDOWN || msg == WM_SYSKEYDOWN {
            let kb = &*(l_param as *const KBDLLHOOKSTRUCT);
            let extra_info = kb.dwExtraInfo;

            // Fast-path BEFORE borrowing HOOK_STATE:
            // SendInput(KEYEVENTF_UNICODE) re-enters WH_KEYBOARD_LL synchronously on the
            // same thread while the outer hook frame still holds HOOK_STATE borrowed.
            // Self-signed events MUST bypass HOOK_STATE and pass through via CallNextHookEx
            // so committed Unicode text reaches the foreground app without RefCell panic.
            if is_self_sendinput_signature(extra_info) {
                return CallNextHookEx(null_mut(), n_code, w_param, l_param);
            }

            let is_injected = (kb.flags & LLKHF_INJECTED) != 0;

            let consumed = HOOK_STATE.with(|cell| {
                // Re-entrancy safety: never panic across `extern "system"` FFI if any
                // synchronous callback re-enters while HOOK_STATE is already borrowed.
                let Ok(mut guard) = cell.try_borrow_mut() else {
                    return false;
                };
                let Some(rt) = guard.as_mut() else {
                    return false;
                };

                let decision =
                    evaluate_hook_event(rt.options.accept_injected, is_injected, extra_info);
                if !decision.should_process() {
                    return false;
                }

                // Detect focus/window changes (resetting composition + left_context) and
                // check whether Tsuzuri TSF TIP or an external IME (e.g. MS-IME) owns the
                // foreground window so the low-level hook never collides with them.
                let ime_ctx = inspect_foreground_and_handle_focus(rt);
                let conflict = evaluate_ime_conflict(ime_ctx);
                if !conflict.should_process_in_hook() {
                    let session = &mut *rt.session;
                    if session.phase() != ImePhase::Empty {
                        session.reset_for_focus_change();
                        let _ = rt.sink.clear_composition();
                    }
                    debug!(
                        vk = kb.vkCode,
                        conflict = conflict.as_str(),
                        tsuzuri_tsf_shm_active = ime_ctx.tsuzuri_tsf_shm_active,
                        imm_ime_open = ime_ctx.imm_ime_open,
                        imm_conv_mode = ?ime_ctx.imm_conv_mode,
                        imm_ime_converting = ime_ctx.imm_ime_converting,
                        fg_lang_id = format!("0x{:04x}", ime_ctx.fg_lang_id),
                        fg_hkl = format!("0x{:x}", ime_ctx.fg_hkl),
                        fg_pid = ime_ctx.fg_pid,
                        fg_tid = ime_ctx.fg_tid,
                        shm_pid = ime_ctx.shm_pid,
                        shm_tid = ime_ctx.shm_tid,
                        input_method_override = ?ime_ctx.input_method_override,
                        "hook passing key through due to active foreground IME"
                    );
                    // Emit trace record with consumed=false + diagnostic fields so E2E tests
                    // (T-14) and user diagnostics can confirm why the hook passed keys through.
                    if let Ok(mut trace_guard) = rt.trace.try_borrow_mut() {
                        if let Some(ref mut recorder) = *trace_guard {
                            let (seq, run_keys) = recorder.begin_received_key();
                            let _ = recorder.finish_received_key_with_diag(
                                seq,
                                run_keys,
                                kb.vkCode,
                                kb.scanCode,
                                kb.flags,
                                extra_info,
                                is_injected,
                                decision,
                                false,
                                kb.vkCode == 0x0D,
                                Some((conflict, ime_ctx)),
                            );
                        }
                    }
                    return false;
                }

                let modifiers = current_modifiers();

                // External editing / cursor navigation / Ctrl+A,C,V,X shortcuts MUST clear
                // any uncommitted composition + left_context and pass straight through.
                if is_external_edit_or_navigation_key(kb.vkCode as u16, modifiers) {
                    let session = &mut *rt.session;
                    if session.reset_for_focus_change() {
                        debug!(
                            vk = kb.vkCode,
                            "external edit/navigation key discarded uncommitted composition"
                        );
                    }
                    let _ = rt.sink.clear_composition();
                    if let Ok(mut trace_guard) = rt.trace.try_borrow_mut() {
                        if let Some(ref mut recorder) = *trace_guard {
                            let (seq, run_keys) = recorder.begin_received_key();
                            let _ = recorder.finish_received_key_with_diag(
                                seq,
                                run_keys,
                                kb.vkCode,
                                kb.scanCode,
                                kb.flags,
                                extra_info,
                                is_injected,
                                decision,
                                false,
                                false,
                                Some((conflict, ime_ctx)),
                            );
                        }
                    }
                    return false;
                }

                let Some(event) = translate_vk(kb.vkCode as u16, kb.scanCode, modifiers) else {
                    return false;
                };

                // Test-only trace counter increment (zero overhead when trace is None).
                let trace_seq = rt
                    .trace
                    .try_borrow_mut()
                    .ok()
                    .and_then(|mut g| g.as_mut().map(|recorder| recorder.begin_received_key()));

                let session = &mut *rt.session;
                let swallow = match dispatch_key_event(session, &mut rt.sink, event) {
                    Ok(swallow) => swallow,
                    Err(err) => {
                        error!(error = %err, "failed to dispatch key event");
                        false
                    }
                };

                if let Some((seq, run_keys)) = trace_seq {
                    if let Ok(mut trace_guard) = rt.trace.try_borrow_mut() {
                        if let Some(ref mut recorder) = *trace_guard {
                            if let Err(err) = recorder.finish_received_key_with_diag(
                                seq,
                                run_keys,
                                kb.vkCode,
                                kb.scanCode,
                                kb.flags,
                                extra_info,
                                is_injected,
                                decision,
                                swallow,
                                event.code == KeyCode::Enter,
                                Some((conflict, ime_ctx)),
                            ) {
                                error!(error = %err, "failed to write hook key trace record");
                            }
                        }
                    }
                }

                swallow
            });

            if consumed {
                return 1;
            }
        }
    }

    CallNextHookEx(null_mut(), n_code, w_param, l_param)
}

/// Lightweight `WH_MOUSE_LL` callback that discards uncommitted composition and
/// `left_context` whenever the user clicks a mouse button (crucial for Chromium /
/// Edge / Electron where clicking between different DOM `<input>` fields does not
/// change `GetForegroundWindow()` or `GetGUIThreadInfo().hwndFocus`).
///
/// Always passes the click straight through via `CallNextHookEx`.
unsafe extern "system" fn low_level_mouse_proc(
    n_code: i32,
    w_param: WPARAM,
    l_param: LPARAM,
) -> LRESULT {
    if n_code >= 0 && is_mouse_click_reset_message(w_param as u32) {
        HOOK_STATE.with(|cell| {
            if let Ok(mut guard) = cell.try_borrow_mut() {
                if let Some(rt) = guard.as_mut() {
                    let session = &mut *rt.session;
                    if session.reset_for_focus_change() {
                        debug!("mouse click discarded uncommitted composition and left_context");
                    }
                    let _ = rt.sink.clear_composition();
                }
            }
        });
    }
    CallNextHookEx(null_mut(), n_code, w_param, l_param)
}

/// Low-level Windows keyboard hook frontend.
pub struct Win32HookFrontend {
    options: HookOptions,
    sidecar_state: Option<Arc<Mutex<SidecarState>>>,
    config_save_path: Option<PathBuf>,
    update_config: UpdateConfig,
}

impl Win32HookFrontend {
    pub fn new() -> Self {
        Self::with_options(HookOptions::default())
    }

    pub fn with_options(options: HookOptions) -> Self {
        Self {
            options,
            sidecar_state: None,
            config_save_path: None,
            update_config: UpdateConfig::default(),
        }
    }

    pub fn with_sidecar_state(mut self, state: Arc<Mutex<SidecarState>>) -> Self {
        self.sidecar_state = Some(state);
        self
    }

    pub fn with_config_save_path(mut self, path: PathBuf) -> Self {
        self.config_save_path = Some(path);
        self
    }

    pub fn with_update_config(mut self, update_config: UpdateConfig) -> Self {
        self.update_config = update_config;
        self
    }
}

impl Default for Win32HookFrontend {
    fn default() -> Self {
        Self::new()
    }
}

struct HookGuard {
    kbd_hook: HHOOK,
    mouse_hook: HHOOK,
}

impl Drop for HookGuard {
    fn drop(&mut self) {
        if !self.mouse_hook.is_null() {
            unsafe {
                UnhookWindowsHookEx(self.mouse_hook);
            }
        }
        if !self.kbd_hook.is_null() {
            unsafe {
                UnhookWindowsHookEx(self.kbd_hook);
            }
        }
        HOOK_STATE.with(|cell| {
            *cell.borrow_mut() = None;
        });
    }
}

impl InputFrontend for Win32HookFrontend {
    fn name(&self) -> &str {
        "Win32LowLevelHook"
    }

    fn run(&mut self, session: &mut ImeSession) -> Result<(), FrontendError> {
        let trace_recorder = if self.options.trace_enabled {
            let rec = HookTraceRecorder::open(self.options.trace_log_path.as_ref())
                .map_err(|e| FrontendError::Platform(format!("failed to open trace log: {e}")))?;
            Some(rec)
        } else {
            None
        };
        let shared_trace: SharedTrace = Rc::new(RefCell::new(trace_recorder));

        if self.options.accept_injected {
            warn!(
                signature = format!("0x{:x}", TSUZURI_SENDINPUT_SIGNATURE),
                "TEST MODE ACTIVE: --test-accept-injected is enabled (external LLKHF_INJECTED accepted; self SendInput excluded via dwExtraInfo signature)."
            );
        }
        if self.options.trace_enabled {
            info!(
                trace_log = ?self.options.trace_log_path,
                "TEST TRACE ACTIVE: JSONL hook/SendInput trace enabled."
            );
        }

        let popup = if self.options.popup_ui_enabled {
            Win32CandidateWindow::create()
        } else {
            None
        };

        HOOK_STATE.with(|cell| {
            *cell.borrow_mut() = Some(HookRuntime {
                session: session as *mut ImeSession,
                sink: Win32SendInputSink::with_runtime(
                    Rc::clone(&shared_trace),
                    popup,
                    self.sidecar_state.clone(),
                ),
                options: self.options.clone(),
                trace: shared_trace,
                focus_tracker: FocusTracker::default(),
                cached_override: None,
                cached_imm: None,
            });
        });

        let hmod = unsafe { GetModuleHandleW(null()) };
        let hook =
            unsafe { SetWindowsHookExW(WH_KEYBOARD_LL, Some(low_level_keyboard_proc), hmod, 0) };
        if hook.is_null() {
            HOOK_STATE.with(|cell| {
                *cell.borrow_mut() = None;
            });
            return Err(FrontendError::Platform(
                "SetWindowsHookExW(WH_KEYBOARD_LL) returned NULL".to_string(),
            ));
        }

        let mouse_hook =
            unsafe { SetWindowsHookExW(WH_MOUSE_LL, Some(low_level_mouse_proc), hmod, 0) };
        if mouse_hook.is_null() {
            warn!("SetWindowsHookExW(WH_MOUSE_LL) returned NULL; continuing without mouse-click reset");
        }

        let _guard = HookGuard {
            kbd_hook: hook,
            mouse_hook,
        };
        let save_path = resolve_settings_save_path(self.config_save_path.as_deref());
        let updater = if self.options.popup_ui_enabled {
            Some(Win32UpdateService::new(
                self.update_config.clone(),
                Some(save_path.clone()),
            ))
        } else {
            None
        };
        let _tray = if self.options.popup_ui_enabled {
            Win32TrayIcon::create(
                save_path,
                self.sidecar_state.clone(),
                updater.clone(),
                Box::new(|| {
                    HOOK_STATE.with(|cell| {
                        cell.try_borrow()
                            .ok()
                            .and_then(|g| g.as_ref().map(|rt| unsafe { (*rt.session).mode() }))
                            .unwrap_or(ImeMode::Hiragana)
                    })
                }),
                Box::new(|| {
                    HOOK_STATE.with(|cell| {
                        cell.try_borrow_mut()
                            .ok()
                            .and_then(|mut g| {
                                g.as_mut().map(|rt| unsafe {
                                    let sess = &mut *rt.session;
                                    let _ = dispatch_key_event(
                                        sess,
                                        &mut rt.sink,
                                        KeyEvent::key(KeyCode::ToggleIme),
                                    );
                                    sess.mode()
                                })
                            })
                            .unwrap_or(ImeMode::Hiragana)
                    })
                }),
            )
        } else {
            None
        };
        if let Some(ref svc) = updater {
            svc.start_background_checks();
        }

        info!(
            engine = session.engine_name(),
            accept_injected = self.options.accept_injected,
            trace_enabled = self.options.trace_enabled,
            tray_active = _tray.is_some(),
            "Tsuzuri Windows low-level hook active. Toggle IME with Hankaku/Zenkaku or Ctrl+Space. Press Ctrl+C in this console to stop."
        );

        let mut msg: MSG = unsafe { std::mem::zeroed() };
        loop {
            let ret = unsafe { GetMessageW(&mut msg, null_mut(), 0, 0) };
            if ret <= 0 {
                break;
            }
            unsafe {
                TranslateMessage(&msg);
                DispatchMessageW(&msg);
            }
        }

        if let Some(ref svc) = updater {
            svc.stop();
        }
        drop(_tray);
        drop(_guard);
        Ok(())
    }
}
