//! Resident Windows System Tray icon (`Shell_NotifyIconW`) for `tsuzuri-win` (`#[cfg(windows)]`).
//!
//! Provides a lightweight notification-area icon on the existing Win32 message loop
//! with a context menu:
//! - Toggle IME mode (`あ` / `DIRECT`)
//! - Open Settings window (`%APPDATA%\tsuzuri\tsuzuri.toml`)
//! - Live sidecar status line
//! - Exit (`PostQuitMessage(0)`)

use std::cell::RefCell;
use std::mem::size_of;
use std::path::PathBuf;
use std::ptr::{null, null_mut};
use std::sync::{Arc, Mutex};

use tracing::{debug, info, warn};
use tsuzuri_core::{ImeMode, SidecarState};
use windows_sys::Win32::Foundation::{HWND, LPARAM, LRESULT, POINT, WPARAM};
use windows_sys::Win32::System::LibraryLoader::GetModuleHandleW;
use windows_sys::Win32::UI::Shell::{
    Shell_NotifyIconW, NIF_ICON, NIF_MESSAGE, NIF_TIP, NIM_ADD, NIM_DELETE, NOTIFYICONDATAW,
};
use windows_sys::Win32::UI::WindowsAndMessaging::{
    AppendMenuW, CreatePopupMenu, CreateWindowExW, DefWindowProcW, DestroyMenu, DestroyWindow,
    GetCursorPos, LoadIconW, PostQuitMessage, RegisterClassW, SetForegroundWindow, TrackPopupMenu,
    IDI_APPLICATION, MF_GRAYED, MF_SEPARATOR, MF_STRING, TPM_BOTTOMALIGN, TPM_LEFTALIGN,
    WM_APP, WM_COMMAND, WM_LBUTTONUP, WM_RBUTTONUP, WNDCLASSW,
};

use crate::settings_ui::open_settings_window;

const WM_TRAY_ICON: u32 = WM_APP + 101;
const TRAY_ICON_ID: u32 = 1;

const MENU_TOGGLE_IME: usize = 1001;
const MENU_OPEN_SETTINGS: usize = 1002;
const MENU_SIDECAR_INFO: usize = 1003;
const MENU_EXIT: usize = 1004;

type ToggleCallback = Box<dyn FnMut() -> ImeMode>;
type ModeQueryCallback = Box<dyn Fn() -> ImeMode>;

struct TrayRuntime {
    config_save_path: PathBuf,
    sidecar_state: Option<Arc<Mutex<SidecarState>>>,
    query_mode: ModeQueryCallback,
    toggle_mode: ToggleCallback,
}

thread_local! {
    static TRAY_STATE: RefCell<Option<TrayRuntime>> = const { RefCell::new(None) };
}

fn to_wide_null(s: &str) -> Vec<u16> {
    s.encode_utf16().chain(std::iter::once(0)).collect()
}

unsafe fn show_tray_context_menu(hwnd: HWND) {
    let menu = CreatePopupMenu();
    if menu.is_null() {
        return;
    }

    let (mode_label, sidecar_label) = TRAY_STATE.with(|cell| {
        let Ok(guard) = cell.try_borrow() else {
            return ("有効 / 無効切替".to_string(), None);
        };
        let Some(rt) = guard.as_ref() else {
            return ("有効 / 無効切替".to_string(), None);
        };
        let mode = (rt.query_mode)();
        let m_str = match mode {
            ImeMode::Hiragana => "日本語入力を無効化（現在: あ）".to_string(),
            ImeMode::Direct => "日本語入力を有効化（現在: DIRECT）".to_string(),
        };
        let sc = rt
            .sidecar_state
            .as_ref()
            .and_then(|s| s.lock().ok().map(|st| format!("サイドカー: {st}")));
        (m_str, sc)
    });

    let toggle_w = to_wide_null(&mode_label);
    let settings_w = to_wide_null("設定を開く...");
    let exit_w = to_wide_null("終了");

    AppendMenuW(menu, MF_STRING, MENU_TOGGLE_IME, toggle_w.as_ptr());
    AppendMenuW(menu, MF_STRING, MENU_OPEN_SETTINGS, settings_w.as_ptr());
    if let Some(sc_text) = sidecar_label {
        let sc_w = to_wide_null(&sc_text);
        AppendMenuW(menu, MF_STRING | MF_GRAYED, MENU_SIDECAR_INFO, sc_w.as_ptr());
    }
    AppendMenuW(menu, MF_SEPARATOR, 0, null());
    AppendMenuW(menu, MF_STRING, MENU_EXIT, exit_w.as_ptr());

    let mut pt = POINT { x: 0, y: 0 };
    let _ = GetCursorPos(&mut pt);
    let _ = SetForegroundWindow(hwnd);
    TrackPopupMenu(
        menu,
        TPM_LEFTALIGN | TPM_BOTTOMALIGN,
        pt.x,
        pt.y,
        0,
        hwnd,
        null(),
    );
    DestroyMenu(menu);
}

unsafe extern "system" fn tray_wnd_proc(
    hwnd: HWND,
    msg: u32,
    w_param: WPARAM,
    l_param: LPARAM,
) -> LRESULT {
    match msg {
        WM_TRAY_ICON => {
            let ev = (l_param as u32) & 0xFFFF;
            if ev == WM_RBUTTONUP || ev == WM_LBUTTONUP {
                show_tray_context_menu(hwnd);
            }
            return 0;
        }
        WM_COMMAND => {
            let cmd = w_param & 0xFFFF;
            match cmd {
                MENU_TOGGLE_IME => {
                    TRAY_STATE.with(|cell| {
                        if let Ok(mut guard) = cell.try_borrow_mut() {
                            if let Some(rt) = guard.as_mut() {
                                let new_mode = (rt.toggle_mode)();
                                info!(mode = ?new_mode, "IME mode toggled from system tray");
                            }
                        }
                    });
                }
                MENU_OPEN_SETTINGS => {
                    let save_path = TRAY_STATE.with(|cell| {
                        cell.try_borrow()
                            .ok()
                            .and_then(|g| g.as_ref().map(|rt| rt.config_save_path.clone()))
                    });
                    if let Some(path) = save_path {
                        let _ = open_settings_window(path, false);
                    }
                }
                MENU_EXIT => {
                    info!("Exit requested from system tray");
                    PostQuitMessage(0);
                }
                _ => {}
            }
            return 0;
        }
        _ => {}
    }
    DefWindowProcW(hwnd, msg, w_param, l_param)
}

/// Owned Windows System Tray icon guard; removes the tray icon on `Drop`.
pub struct Win32TrayIcon {
    hwnd: HWND,
}

impl Win32TrayIcon {
    pub fn create(
        config_save_path: PathBuf,
        sidecar_state: Option<Arc<Mutex<SidecarState>>>,
        query_mode: ModeQueryCallback,
        toggle_mode: ToggleCallback,
    ) -> Option<Self> {
        unsafe {
            let hinst = GetModuleHandleW(null());
            let cls_name = to_wide_null("TsuzuriTrayHostClass");
            let wc = WNDCLASSW {
                style: 0,
                lpfnWndProc: Some(tray_wnd_proc),
                cbClsExtra: 0,
                cbWndExtra: 0,
                hInstance: hinst,
                hIcon: null_mut(),
                hCursor: null_mut(),
                hbrBackground: null_mut(),
                lpszMenuName: null(),
                lpszClassName: cls_name.as_ptr(),
            };
            let _ = RegisterClassW(&wc);

            let title = to_wide_null("Tsuzuri Tray Host");
            let hwnd = CreateWindowExW(
                0,
                cls_name.as_ptr(),
                title.as_ptr(),
                0,
                0,
                0,
                0,
                0,
                null_mut(),
                null_mut(),
                hinst,
                null(),
            );
            if hwnd.is_null() {
                warn!("failed to create hidden tray host window");
                return None;
            }

            let mut nid: NOTIFYICONDATAW = std::mem::zeroed();
            nid.cbSize = size_of::<NOTIFYICONDATAW>() as u32;
            nid.hWnd = hwnd;
            nid.uID = TRAY_ICON_ID;
            nid.uFlags = NIF_MESSAGE | NIF_ICON | NIF_TIP;
            nid.uCallbackMessage = WM_TRAY_ICON;
            nid.hIcon = LoadIconW(null_mut(), IDI_APPLICATION);
            let tip = "Tsuzuri 日本語入力（右クリックで設定・切替・終了）";
            for (dst, src) in nid.szTip.iter_mut().zip(tip.encode_utf16()) {
                *dst = src;
            }

            if Shell_NotifyIconW(NIM_ADD, &nid) == 0 {
                warn!("Shell_NotifyIconW(NIM_ADD) failed; continuing without tray icon");
                DestroyWindow(hwnd);
                return None;
            }

            TRAY_STATE.with(|cell| {
                *cell.borrow_mut() = Some(TrayRuntime {
                    config_save_path,
                    sidecar_state,
                    query_mode,
                    toggle_mode,
                });
            });
            debug!("system tray icon created");
            Some(Self { hwnd })
        }
    }
}

impl Drop for Win32TrayIcon {
    fn drop(&mut self) {
        TRAY_STATE.with(|cell| {
            if let Ok(mut g) = cell.try_borrow_mut() {
                *g = None;
            }
        });
        if !self.hwnd.is_null() {
            unsafe {
                let mut nid: NOTIFYICONDATAW = std::mem::zeroed();
                nid.cbSize = size_of::<NOTIFYICONDATAW>() as u32;
                nid.hWnd = self.hwnd;
                nid.uID = TRAY_ICON_ID;
                let _ = Shell_NotifyIconW(NIM_DELETE, &nid);
                DestroyWindow(self.hwnd);
            }
        }
    }
}
