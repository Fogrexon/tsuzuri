//! Windows `WH_KEYBOARD_LL` + `SendInput(KEYEVENTF_UNICODE)` frontend.
//!
//! This is the Phase 1 minimal vertical slice used to validate end-to-end UX
//! (romaji -> deterministic hiragana -> conversion engine -> Japanese text into
//! any Windows application). It implements `tsuzuri_core::TextOutputSink` and
//! `tsuzuri_core::InputFrontend` so that the core session can later be moved
//! into `tsuzuri-tsf` (COM in-proc DLL) without changing `tsuzuri-core`.

use std::cell::RefCell;
use std::mem::size_of;
use std::ptr::{null, null_mut};

use tracing::{debug, error, info};
use tsuzuri_core::{
    dispatch_key_event, CompositionView, FrontendError, ImeMode, ImePhase, ImeSession,
    InputFrontend, KeyCode, KeyEvent, Modifiers, TextOutputSink,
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

/// `TextOutputSink` backed by Win32 `SendInput(KEYEVENTF_UNICODE)` + stderr preedit preview.
pub struct Win32SendInputSink;

impl Win32SendInputSink {
    pub fn new() -> Self {
        Self
    }

    fn send_unicode_str(&self, text: &str) -> Result<(), FrontendError> {
        let mut inputs: Vec<INPUT> = Vec::with_capacity(text.len() * 2);
        for unit in text.encode_utf16() {
            // Key down
            inputs.push(INPUT {
                r#type: INPUT_KEYBOARD,
                Anonymous: INPUT_0 {
                    ki: KEYBDINPUT {
                        wVk: 0,
                        wScan: unit,
                        dwFlags: KEYEVENTF_UNICODE,
                        time: 0,
                        dwExtraInfo: 0,
                    },
                },
            });
            // Key up
            inputs.push(INPUT {
                r#type: INPUT_KEYBOARD,
                Anonymous: INPUT_0 {
                    ki: KEYBDINPUT {
                        wVk: 0,
                        wScan: unit,
                        dwFlags: KEYEVENTF_UNICODE | KEYEVENTF_KEYUP,
                        time: 0,
                        dwExtraInfo: 0,
                    },
                },
            });
        }

        if inputs.is_empty() {
            return Ok(());
        }

        let sent = unsafe {
            SendInput(
                inputs.len() as u32,
                inputs.as_ptr(),
                size_of::<INPUT>() as i32,
            )
        };
        if sent as usize != inputs.len() {
            return Err(FrontendError::Output(format!(
                "SendInput sent {sent} of {} events",
                inputs.len()
            )));
        }
        Ok(())
    }
}

impl Default for Win32SendInputSink {
    fn default() -> Self {
        Self::new()
    }
}

impl TextOutputSink for Win32SendInputSink {
    fn commit_text(&mut self, text: &str) -> Result<(), FrontendError> {
        info!(committed = %text, "SendInput(KEYEVENTF_UNICODE)");
        self.send_unicode_str(text)
    }

    fn update_composition(&mut self, view: &CompositionView) -> Result<(), FrontendError> {
        let mode_label = match view.mode {
            ImeMode::Direct => "DIRECT",
            ImeMode::Hiragana => "あ",
        };
        match view.phase {
            ImePhase::Empty => {
                eprintln!("[Tsuzuri:{mode_label}] (ready)");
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
        debug!("composition cleared");
        Ok(())
    }
}

struct HookRuntime {
    session: *mut ImeSession,
    sink: Win32SendInputSink,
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
            // Never intercept our own SendInput(KEYEVENTF_UNICODE) synthetic events.
            if (kb.flags & LLKHF_INJECTED) == 0 {
                let modifiers = current_modifiers();
                if let Some(event) = translate_vk(kb.vkCode as u16, modifiers) {
                    let consumed = HOOK_STATE.with(|cell| {
                        let mut guard = cell.borrow_mut();
                        if let Some(rt) = guard.as_mut() {
                            let session = &mut *rt.session;
                            match dispatch_key_event(session, &mut rt.sink, event) {
                                Ok(swallow) => swallow,
                                Err(err) => {
                                    error!(error = %err, "failed to dispatch key event");
                                    false
                                }
                            }
                        } else {
                            false
                        }
                    });

                    if consumed {
                        return 1;
                    }
                }
            }
        }
    }

    CallNextHookEx(null_mut(), n_code, w_param, l_param)
}

/// Low-level Windows keyboard hook frontend.
pub struct Win32HookFrontend;

impl Win32HookFrontend {
    pub fn new() -> Self {
        Self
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
        HOOK_STATE.with(|cell| {
            *cell.borrow_mut() = Some(HookRuntime {
                session: session as *mut ImeSession,
                sink: Win32SendInputSink::new(),
            });
        });

        let hmod = unsafe { GetModuleHandleW(null()) };
        let hook = unsafe { SetWindowsHookExW(WH_KEYBOARD_LL, Some(low_level_keyboard_proc), hmod, 0) };
        if hook.is_null() {
            HOOK_STATE.with(|cell| {
                *cell.borrow_mut() = None;
            });
            return Err(FrontendError::Platform(
                "SetWindowsHookExW(WH_KEYBOARD_LL) returned NULL".to_string(),
            ));
        }

        let _guard = HookGuard(hook);
        info!(
            engine = session.engine_name(),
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
