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

use tracing::{debug, error, info, warn};
use tsuzuri_core::{
    dispatch_key_event, CompositionView, FrontendError, ImeMode, ImePhase, ImeSession,
    InputFrontend, KeyCode, KeyEvent, Modifiers, SidecarState, TextOutputSink,
};
use windows_sys::Win32::Foundation::{LPARAM, LRESULT, WPARAM};
use windows_sys::Win32::System::LibraryLoader::GetModuleHandleW;
use windows_sys::Win32::UI::Input::KeyboardAndMouse::{
    GetAsyncKeyState, SendInput, INPUT, INPUT_0, INPUT_KEYBOARD, KEYBDINPUT, KEYEVENTF_KEYUP,
    KEYEVENTF_UNICODE, VK_BACK, VK_CONTROL, VK_CONVERT, VK_DOWN, VK_ESCAPE, VK_LEFT, VK_MENU,
    VK_NONCONVERT, VK_OEM_2, VK_OEM_3, VK_OEM_4, VK_OEM_6, VK_OEM_7, VK_OEM_AUTO, VK_OEM_COMMA,
    VK_OEM_ENLW, VK_OEM_MINUS, VK_OEM_PERIOD, VK_RETURN, VK_RIGHT, VK_SHIFT, VK_SPACE, VK_TAB,
    VK_UP,
};
use windows_sys::Win32::UI::WindowsAndMessaging::{
    CallNextHookEx, DispatchMessageW, GetMessageW, SetWindowsHookExW, TranslateMessage,
    UnhookWindowsHookEx, HHOOK, KBDLLHOOKSTRUCT, LLKHF_INJECTED, MSG, WH_KEYBOARD_LL, WM_KEYDOWN,
    WM_SYSKEYDOWN,
};

use crate::candidate_ui::Win32CandidateWindow;
use crate::hook_policy::{
    evaluate_hook_event, is_self_sendinput_signature, HookOptions, HookTraceRecorder,
    SendInputStats, TSUZURI_SENDINPUT_SIGNATURE,
};
use crate::settings_model::resolve_settings_save_path;
use crate::tray_ui::Win32TrayIcon;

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

struct HookRuntime {
    session: *mut ImeSession,
    sink: Win32SendInputSink,
    options: HookOptions,
    trace: SharedTrace,
}

thread_local! {
    static HOOK_STATE: RefCell<Option<HookRuntime>> = const { RefCell::new(None) };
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

/// Translates a Win32 virtual key code + modifier state into a platform-independent [`KeyEvent`].
fn translate_vk(vk: u16, modifiers: Modifiers) -> Option<KeyEvent> {
    // Ctrl+Space or Hankaku/Zenkaku toggles IME mode.
    if vk == VK_OEM_AUTO || vk == VK_OEM_ENLW {
        return Some(KeyEvent::with_modifiers(KeyCode::ToggleIme, modifiers));
    }
    if vk == VK_SPACE && modifiers.ctrl {
        return Some(KeyEvent::with_modifiers(KeyCode::ToggleIme, modifiers));
    }
    if vk == VK_OEM_3 && modifiers.alt {
        return Some(KeyEvent::with_modifiers(KeyCode::ToggleIme, modifiers));
    }

    let code = match vk {
        VK_RETURN => KeyCode::Enter,
        VK_SPACE => KeyCode::Space,
        VK_BACK => KeyCode::Backspace,
        VK_ESCAPE => KeyCode::Escape,
        VK_TAB => KeyCode::Tab,
        VK_UP => KeyCode::Up,
        VK_DOWN => KeyCode::Down,
        VK_LEFT => KeyCode::Left,
        VK_RIGHT => KeyCode::Right,
        VK_CONVERT => KeyCode::Convert,
        VK_NONCONVERT => KeyCode::NonConvert,
        // ASCII A-Z (0x41..=0x5A)
        0x41..=0x5A => {
            let base = (vk as u8) as char;
            let ch = if modifiers.shift {
                base
            } else {
                base.to_ascii_lowercase()
            };
            KeyCode::Char(ch)
        }
        // ASCII 0-9 (0x30..=0x39)
        0x30..=0x39 => {
            if modifiers.shift {
                match vk {
                    0x31 => KeyCode::Char('!'),
                    _ => return None,
                }
            } else {
                KeyCode::Char((vk as u8) as char)
            }
        }
        VK_OEM_MINUS => KeyCode::Char('-'),
        VK_OEM_COMMA => KeyCode::Char(','),
        VK_OEM_PERIOD => KeyCode::Char('.'),
        VK_OEM_2 => KeyCode::Char(if modifiers.shift { '?' } else { '/' }),
        VK_OEM_4 => KeyCode::Char('['),
        VK_OEM_6 => KeyCode::Char(']'),
        VK_OEM_7 => KeyCode::Char('\''),
        _ => return None,
    };

    Some(KeyEvent::with_modifiers(code, modifiers))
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

                let modifiers = current_modifiers();
                let Some(event) = translate_vk(kb.vkCode as u16, modifiers) else {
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
                            if let Err(err) = recorder.finish_received_key(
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

/// Low-level Windows keyboard hook frontend.
pub struct Win32HookFrontend {
    options: HookOptions,
    sidecar_state: Option<Arc<Mutex<SidecarState>>>,
    config_save_path: Option<PathBuf>,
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
}

impl Default for Win32HookFrontend {
    fn default() -> Self {
        Self::new()
    }
}

struct HookGuard(HHOOK);

impl Drop for HookGuard {
    fn drop(&mut self) {
        if !self.0.is_null() {
            unsafe {
                UnhookWindowsHookEx(self.0);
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

        let _guard = HookGuard(hook);
        let _tray = if self.options.popup_ui_enabled {
            let save_path = resolve_settings_save_path(self.config_save_path.as_deref());
            Win32TrayIcon::create(
                save_path,
                self.sidecar_state.clone(),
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

        Ok(())
    }
}
