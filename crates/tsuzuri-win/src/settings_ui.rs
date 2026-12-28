//! Native Win32 Settings window (`#[cfg(windows)]`) for editing and saving
//! `%APPDATA%\tsuzuri\tsuzuri.toml` without manually editing TOML files.
//!
//! Displays:
//! - Local llama.cpp sidecar settings (enabled, binary path, model path, download URL, SHA-256, port, extra args)
//! - OpenAI-compatible endpoint settings (endpoint URL, model ID, prompt_format, masked API key)
//! - Explicit remote-transmission privacy warning
//! - Learning dictionary toggle & Enter behavior

use std::cell::RefCell;
use std::path::PathBuf;
use std::ptr::{null, null_mut};
use std::sync::Arc;

use tracing::{error, info};
use tsuzuri_core::{EnterBehavior, PromptFormat, TsuzuriConfig, CURRENT_APP_VERSION};
use windows_sys::Win32::Foundation::{HWND, LPARAM, LRESULT, WPARAM};
use windows_sys::Win32::Graphics::Gdi::{
    CreateFontW, DeleteObject, CLIP_DEFAULT_PRECIS, COLOR_BTNFACE, DEFAULT_CHARSET, DEFAULT_PITCH,
    DEFAULT_QUALITY, FF_DONTCARE, FW_BOLD, FW_NORMAL, OUT_DEFAULT_PRECIS,
};
use windows_sys::Win32::System::LibraryLoader::GetModuleHandleW;
use windows_sys::Win32::UI::WindowsAndMessaging::{
    CreateWindowExW, DefWindowProcW, DestroyWindow, DispatchMessageW, GetDlgItem, GetMessageW,
    GetWindowTextLengthW, GetWindowTextW, MessageBoxW, PostQuitMessage, RegisterClassW,
    SendMessageW, SetWindowTextW, ShowWindow, TranslateMessage, BM_GETCHECK, BM_SETCHECK,
    BS_AUTOCHECKBOX, BS_DEFPUSHBUTTON, BS_PUSHBUTTON, CB_ADDSTRING, CB_GETCURSEL, CB_SETCURSEL,
    CBS_DROPDOWNLIST, ES_AUTOHSCROLL, ES_PASSWORD, MB_ICONERROR, MB_ICONINFORMATION, MB_OK, MSG,
    SW_SHOW, WM_CLOSE, WM_COMMAND, WM_DESTROY, WM_SETFONT, WNDCLASSW, WS_BORDER, WS_CAPTION,
    WS_CHILD, WS_EX_CLIENTEDGE, WS_OVERLAPPED, WS_SYSMENU, WS_TABSTOP, WS_VISIBLE,
};

use crate::settings_model::{
    format_settings_version_label, format_settings_window_title, save_settings_form,
    SettingsFormData, RECOMMENDED_MODEL_HINT, REMOTE_PRIVACY_WARNING,
};
use crate::updater_win::{Win32UpdateService, WM_APP_UPDATE_STATUS_REFRESH};

const ID_ENDPOINT: i32 = 101;
const ID_MODEL: i32 = 102;
const ID_PROMPT_FMT: i32 = 103;
const ID_API_KEY: i32 = 104;
const ID_SIDECAR_EN: i32 = 105;
const ID_SIDECAR_BIN: i32 = 106;
const ID_SIDECAR_MODEL_PATH: i32 = 107;
const ID_SIDECAR_MODEL_URL: i32 = 108;
const ID_SIDECAR_MODEL_SHA: i32 = 109;
const ID_SIDECAR_PORT: i32 = 110;
const ID_SIDECAR_ARGS: i32 = 111;
const ID_LEARNING_EN: i32 = 112;
const ID_ENTER_BEHAVIOR: i32 = 113;
const ID_UPDATE_AUTO_CHECK: i32 = 114;
const ID_UPDATE_AUTO_APPLY: i32 = 115;
const ID_UPDATE_STATUS: i32 = 116;
const ID_VERSION_LABEL: i32 = 117;
const ID_SAVE_BTN: i32 = 201;
const ID_CANCEL_BTN: i32 = 202;
const ID_CHECK_UPDATE_BTN: i32 = 203;
const ID_APPLY_UPDATE_BTN: i32 = 204;

struct SettingsDialogState {
    save_path: PathBuf,
    base_config: TsuzuriConfig,
    updater: Arc<Win32UpdateService>,
    saved: bool,
    modal_loop: bool,
    font: *mut core::ffi::c_void,
    bold_font: *mut core::ffi::c_void,
}

thread_local! {
    static DIALOG_STATE: RefCell<Option<SettingsDialogState>> = const { RefCell::new(None) };
    static DIALOG_HWND: RefCell<HWND> = const { RefCell::new(null_mut()) };
}

fn to_wide_null(s: &str) -> Vec<u16> {
    s.encode_utf16().chain(std::iter::once(0)).collect()
}

unsafe fn get_edit_text(parent: HWND, id: i32) -> String {
    let ctrl = GetDlgItem(parent, id);
    if ctrl.is_null() {
        return String::new();
    }
    let len = GetWindowTextLengthW(ctrl);
    if len <= 0 {
        return String::new();
    }
    let mut buf = vec![0u16; (len + 1) as usize];
    let copied = GetWindowTextW(ctrl, buf.as_mut_ptr(), buf.len() as i32);
    String::from_utf16_lossy(&buf[..copied.max(0) as usize])
}

unsafe fn is_checked(parent: HWND, id: i32) -> bool {
    let ctrl = GetDlgItem(parent, id);
    if ctrl.is_null() {
        return false;
    }
    SendMessageW(ctrl, BM_GETCHECK, 0, 0) != 0
}

unsafe fn combo_index(parent: HWND, id: i32) -> isize {
    let ctrl = GetDlgItem(parent, id);
    if ctrl.is_null() {
        return 0;
    }
    SendMessageW(ctrl, CB_GETCURSEL, 0, 0)
}

unsafe fn read_form_from_window(hwnd: HWND) -> SettingsFormData {
    let prompt_format = if combo_index(hwnd, ID_PROMPT_FMT) == 1 {
        PromptFormat::JinenZenz
    } else {
        PromptFormat::Chat
    };
    let enter_behavior = if combo_index(hwnd, ID_ENTER_BEHAVIOR) == 1 {
        EnterBehavior::CommitHiragana
    } else {
        EnterBehavior::ConvertAndCommit
    };

    SettingsFormData {
        endpoint: get_edit_text(hwnd, ID_ENDPOINT),
        model: get_edit_text(hwnd, ID_MODEL),
        prompt_format,
        api_key: get_edit_text(hwnd, ID_API_KEY),
        timeout_ms: String::new(),
        sidecar_enabled: is_checked(hwnd, ID_SIDECAR_EN),
        sidecar_binary_path: get_edit_text(hwnd, ID_SIDECAR_BIN),
        sidecar_model_path: get_edit_text(hwnd, ID_SIDECAR_MODEL_PATH),
        sidecar_model_url: get_edit_text(hwnd, ID_SIDECAR_MODEL_URL),
        sidecar_model_sha256: get_edit_text(hwnd, ID_SIDECAR_MODEL_SHA),
        sidecar_host: "127.0.0.1".to_string(),
        sidecar_port: get_edit_text(hwnd, ID_SIDECAR_PORT),
        sidecar_extra_args: get_edit_text(hwnd, ID_SIDECAR_ARGS),
        enter_behavior,
        learning_enabled: is_checked(hwnd, ID_LEARNING_EN),
        update_auto_check: is_checked(hwnd, ID_UPDATE_AUTO_CHECK),
        update_auto_apply: is_checked(hwnd, ID_UPDATE_AUTO_APPLY),
    }
}

unsafe extern "system" fn settings_wnd_proc(
    hwnd: HWND,
    msg: u32,
    w_param: WPARAM,
    l_param: LPARAM,
) -> LRESULT {
    match msg {
        WM_COMMAND => {
            let cmd_id = (w_param & 0xFFFF) as i32;
            if cmd_id == ID_SAVE_BTN {
                let form = read_form_from_window(hwnd);
                let result = DIALOG_STATE.with(|cell| {
                    let Ok(mut guard) = cell.try_borrow_mut() else {
                        return Err("内部状態の取得に失敗しました".to_string());
                    };
                    let Some(st) = guard.as_mut() else {
                        return Err("設定状態が初期化されていません".to_string());
                    };
                    let saved_cfg = save_settings_form(&form, &st.base_config, &st.save_path)?;
                    st.base_config = saved_cfg;
                    st.saved = true;
                    Ok((st.save_path.clone(), form.is_remote_selected()))
                });

                match result {
                    Ok((path, is_remote)) => {
                        info!(path = %path.display(), "saved Tsuzuri settings from UI");
                        let note = if is_remote {
                            format!(
                                "設定を保存しました:\n{}\n\n{}\n（変更の反映には Tsuzuri を再起動してください）",
                                path.display(),
                                REMOTE_PRIVACY_WARNING
                            )
                        } else {
                            format!(
                                "設定を保存しました:\n{}\n（変更の反映には Tsuzuri を再起動してください）",
                                path.display()
                            )
                        };
                        let title = to_wide_null("Tsuzuri 設定");
                        let body = to_wide_null(&note);
                        MessageBoxW(hwnd, body.as_ptr(), title.as_ptr(), MB_OK | MB_ICONINFORMATION);
                        DestroyWindow(hwnd);
                    }
                    Err(err_msg) => {
                        error!(error = %err_msg, "failed to save settings from UI");
                        let title = to_wide_null("Tsuzuri 設定エラー");
                        let body = to_wide_null(&err_msg);
                        MessageBoxW(hwnd, body.as_ptr(), title.as_ptr(), MB_OK | MB_ICONERROR);
                    }
                }
                return 0;
            } else if cmd_id == ID_CANCEL_BTN {
                DestroyWindow(hwnd);
                return 0;
            } else if cmd_id == ID_CHECK_UPDATE_BTN {
                let updater = DIALOG_STATE.with(|cell| {
                    cell.try_borrow()
                        .ok()
                        .and_then(|g| g.as_ref().map(|st| Arc::clone(&st.updater)))
                });
                if let Some(svc) = updater {
                    let status_ctrl = GetDlgItem(hwnd, ID_UPDATE_STATUS);
                    if !status_ctrl.is_null() {
                        let checking_w = to_wide_null(&format!(
                            "現在: v{CURRENT_APP_VERSION}（更新を確認中...）"
                        ));
                        let _ = SetWindowTextW(status_ctrl, checking_w.as_ptr());
                    }
                    svc.check_now_interactive(hwnd);
                }
                return 0;
            } else if cmd_id == ID_APPLY_UPDATE_BTN {
                let updater = DIALOG_STATE.with(|cell| {
                    cell.try_borrow()
                        .ok()
                        .and_then(|g| g.as_ref().map(|st| Arc::clone(&st.updater)))
                });
                if let Some(svc) = updater {
                    svc.apply_available_interactive();
                }
                return 0;
            }
        }
        WM_APP_UPDATE_STATUS_REFRESH => {
            let status_text = DIALOG_STATE.with(|cell| {
                cell.try_borrow().ok().and_then(|g| {
                    g.as_ref()
                        .map(|st| st.updater.status_snapshot().summary_line(CURRENT_APP_VERSION))
                })
            });
            if let Some(text) = status_text {
                let status_ctrl = GetDlgItem(hwnd, ID_UPDATE_STATUS);
                if !status_ctrl.is_null() {
                    let w = to_wide_null(&text);
                    let _ = SetWindowTextW(status_ctrl, w.as_ptr());
                }
            }
            return 0;
        }
        WM_CLOSE => {
            DestroyWindow(hwnd);
            return 0;
        }
        WM_DESTROY => {
            DIALOG_HWND.with(|cell| {
                if let Ok(mut g) = cell.try_borrow_mut() {
                    *g = null_mut();
                }
            });
            let should_quit = DIALOG_STATE.with(|cell| {
                if let Ok(mut guard) = cell.try_borrow_mut() {
                    if let Some(st) = guard.take() {
                        if !st.font.is_null() {
                            DeleteObject(st.font);
                        }
                        if !st.bold_font.is_null() {
                            DeleteObject(st.bold_font);
                        }
                        return st.modal_loop;
                    }
                }
                false
            });
            if should_quit {
                PostQuitMessage(0);
            }
            return 0;
        }
        _ => {}
    }
    DefWindowProcW(hwnd, msg, w_param, l_param)
}

unsafe fn add_label(parent: HWND, hinst: *mut core::ffi::c_void, font: *mut core::ffi::c_void, x: i32, y: i32, w: i32, h: i32, text: &str) {
    let cls = to_wide_null("STATIC");
    let txt = to_wide_null(text);
    let ctrl = CreateWindowExW(
        0,
        cls.as_ptr(),
        txt.as_ptr(),
        WS_CHILD | WS_VISIBLE,
        x,
        y,
        w,
        h,
        parent,
        null_mut(),
        hinst,
        null(),
    );
    if !ctrl.is_null() && !font.is_null() {
        SendMessageW(ctrl, WM_SETFONT, font as WPARAM, 1);
    }
}

#[allow(clippy::too_many_arguments)]
unsafe fn add_edit(
    parent: HWND,
    hinst: *mut core::ffi::c_void,
    font: *mut core::ffi::c_void,
    id: i32,
    x: i32,
    y: i32,
    w: i32,
    h: i32,
    initial: &str,
    password: bool,
) {
    let cls = to_wide_null("EDIT");
    let txt = to_wide_null(initial);
    let mut style = WS_CHILD | WS_VISIBLE | WS_BORDER | WS_TABSTOP | ES_AUTOHSCROLL as u32;
    if password {
        style |= ES_PASSWORD as u32;
    }
    let ctrl = CreateWindowExW(
        WS_EX_CLIENTEDGE,
        cls.as_ptr(),
        txt.as_ptr(),
        style,
        x,
        y,
        w,
        h,
        parent,
        id as isize as _,
        hinst,
        null(),
    );
    if !ctrl.is_null() {
        if !font.is_null() {
            SendMessageW(ctrl, WM_SETFONT, font as WPARAM, 1);
        }
        let _ = SetWindowTextW(ctrl, txt.as_ptr());
    }
}

#[allow(clippy::too_many_arguments)]
unsafe fn add_checkbox(
    parent: HWND,
    hinst: *mut core::ffi::c_void,
    font: *mut core::ffi::c_void,
    id: i32,
    x: i32,
    y: i32,
    w: i32,
    h: i32,
    text: &str,
    checked: bool,
) {
    let cls = to_wide_null("BUTTON");
    let txt = to_wide_null(text);
    let ctrl = CreateWindowExW(
        0,
        cls.as_ptr(),
        txt.as_ptr(),
        WS_CHILD | WS_VISIBLE | WS_TABSTOP | BS_AUTOCHECKBOX as u32,
        x,
        y,
        w,
        h,
        parent,
        id as isize as _,
        hinst,
        null(),
    );
    if !ctrl.is_null() {
        if !font.is_null() {
            SendMessageW(ctrl, WM_SETFONT, font as WPARAM, 1);
        }
        SendMessageW(ctrl, BM_SETCHECK, usize::from(checked), 0);
    }
}

#[allow(clippy::too_many_arguments)]
unsafe fn add_combo(
    parent: HWND,
    hinst: *mut core::ffi::c_void,
    font: *mut core::ffi::c_void,
    id: i32,
    x: i32,
    y: i32,
    w: i32,
    h: i32,
    items: &[&str],
    selected: usize,
) {
    let cls = to_wide_null("COMBOBOX");
    let ctrl = CreateWindowExW(
        0,
        cls.as_ptr(),
        null(),
        WS_CHILD | WS_VISIBLE | WS_TABSTOP | CBS_DROPDOWNLIST as u32,
        x,
        y,
        w,
        h,
        parent,
        id as isize as _,
        hinst,
        null(),
    );
    if !ctrl.is_null() {
        if !font.is_null() {
            SendMessageW(ctrl, WM_SETFONT, font as WPARAM, 1);
        }
        for &item in items {
            let w_item = to_wide_null(item);
            SendMessageW(ctrl, CB_ADDSTRING, 0, w_item.as_ptr() as LPARAM);
        }
        SendMessageW(ctrl, CB_SETCURSEL, selected, 0);
    }
}

/// Opens the Settings window. When `run_modal_loop` is `true` (CLI `--settings` mode),
/// runs its own Win32 message loop until closed. When called from the system tray
/// (already inside the main message loop), `run_modal_loop` is `false`.
pub fn open_settings_window(
    save_path: PathBuf,
    run_modal_loop: bool,
    updater: Option<Arc<Win32UpdateService>>,
) -> bool {
    let already_open = DIALOG_HWND.with(|c| !c.borrow().is_null());
    if already_open {
        return false;
    }

    let base_config = TsuzuriConfig::load(if save_path.exists() {
        Some(save_path.as_path())
    } else {
        None
    })
    .unwrap_or_default();
    let form = SettingsFormData::from_config(&base_config);
    let updater = updater.unwrap_or_else(|| {
        Win32UpdateService::new(base_config.update.clone(), Some(save_path.clone()))
    });
    let update_status_text = updater.status_snapshot().summary_line(CURRENT_APP_VERSION);

    unsafe {
        let hinst = GetModuleHandleW(null());
        let cls_name = to_wide_null("TsuzuriSettingsWindowClass");
        let wc = WNDCLASSW {
            style: 0,
            lpfnWndProc: Some(settings_wnd_proc),
            cbClsExtra: 0,
            cbWndExtra: 0,
            hInstance: hinst,
            hIcon: null_mut(),
            hCursor: null_mut(),
            hbrBackground: (COLOR_BTNFACE + 1) as usize as _,
            lpszMenuName: null(),
            lpszClassName: cls_name.as_ptr(),
        };
        let _ = RegisterClassW(&wc);

        let font_name = to_wide_null("Yu Gothic UI");
        let font = CreateFontW(
            -14,
            0,
            0,
            0,
            FW_NORMAL as i32,
            0,
            0,
            0,
            DEFAULT_CHARSET as u32,
            OUT_DEFAULT_PRECIS as u32,
            CLIP_DEFAULT_PRECIS as u32,
            DEFAULT_QUALITY as u32,
            (DEFAULT_PITCH | FF_DONTCARE) as u32,
            font_name.as_ptr(),
        );

        let bold_font = CreateFontW(
            -16,
            0,
            0,
            0,
            FW_BOLD as i32,
            0,
            0,
            0,
            DEFAULT_CHARSET as u32,
            OUT_DEFAULT_PRECIS as u32,
            CLIP_DEFAULT_PRECIS as u32,
            DEFAULT_QUALITY as u32,
            (DEFAULT_PITCH | FF_DONTCARE) as u32,
            font_name.as_ptr(),
        );

        let title = to_wide_null(&format_settings_window_title(CURRENT_APP_VERSION));
        let hwnd = CreateWindowExW(
            0,
            cls_name.as_ptr(),
            title.as_ptr(),
            WS_OVERLAPPED | WS_CAPTION | WS_SYSMENU | WS_VISIBLE,
            140,
            20,
            640,
            680,
            null_mut(),
            null_mut(),
            hinst,
            null(),
        );
        if hwnd.is_null() {
            if !font.is_null() {
                DeleteObject(font as _);
            }
            if !bold_font.is_null() {
                DeleteObject(bold_font as _);
            }
            return false;
        }

        let mut y = 10;
        let ver_cls = to_wide_null("STATIC");
        let ver_txt = to_wide_null(&format_settings_version_label(CURRENT_APP_VERSION));
        let ver_ctrl = CreateWindowExW(
            0,
            ver_cls.as_ptr(),
            ver_txt.as_ptr(),
            WS_CHILD | WS_VISIBLE,
            16,
            y,
            595,
            22,
            hwnd,
            ID_VERSION_LABEL as isize as _,
            hinst,
            null(),
        );
        if !ver_ctrl.is_null() {
            let f = if !bold_font.is_null() {
                bold_font as WPARAM
            } else {
                font as WPARAM
            };
            if f != 0 {
                SendMessageW(ver_ctrl, WM_SETFONT, f, 1);
            }
        }
        y += 24;

        add_label(
            hwnd,
            hinst,
            font as _,
            16,
            y,
            595,
            18,
            &format!("保存先: {}", save_path.display()),
        );
        y += 22;

        // Section 1: OpenAI-compatible Endpoint
        add_label(hwnd, hinst, font as _, 16, y, 200, 20, "エンドポイント URL:");
        add_edit(hwnd, hinst, font as _, ID_ENDPOINT, 190, y - 2, 420, 24, &form.endpoint, false);
        y += 28;

        add_label(hwnd, hinst, font as _, 16, y, 200, 20, "モデル名:");
        add_edit(hwnd, hinst, font as _, ID_MODEL, 190, y - 2, 420, 24, &form.model, false);
        y += 28;

        add_label(hwnd, hinst, font as _, 16, y, 200, 20, "プロンプト形式:");
        add_combo(
            hwnd,
            hinst,
            font as _,
            ID_PROMPT_FMT,
            190,
            y - 2,
            220,
            120,
            &["chat (OpenAI互換)", "jinen_zenz (特殊トークン)"],
            if form.prompt_format == PromptFormat::JinenZenz { 1 } else { 0 },
        );
        y += 28;

        add_label(hwnd, hinst, font as _, 16, y, 200, 20, "API キー (任意):");
        add_edit(hwnd, hinst, font as _, ID_API_KEY, 190, y - 2, 420, 24, &form.api_key, true);
        y += 28;

        add_label(hwnd, hinst, font as _, 16, y, 595, 34, REMOTE_PRIVACY_WARNING);
        y += 38;

        // Section 2: Local llama.cpp sidecar
        add_checkbox(
            hwnd,
            hinst,
            font as _,
            ID_SIDECAR_EN,
            16,
            y,
            340,
            22,
            "ローカル llama.cpp サイドカー自動管理を有効にする",
            form.sidecar_enabled,
        );
        y += 26;

        add_label(hwnd, hinst, font as _, 16, y, 170, 20, "llama-server パス:");
        add_edit(hwnd, hinst, font as _, ID_SIDECAR_BIN, 190, y - 2, 420, 24, &form.sidecar_binary_path, false);
        y += 28;

        add_label(hwnd, hinst, font as _, 16, y, 170, 20, "モデル GGUF パス:");
        add_edit(hwnd, hinst, font as _, ID_SIDECAR_MODEL_PATH, 190, y - 2, 420, 24, &form.sidecar_model_path, false);
        y += 28;

        add_label(hwnd, hinst, font as _, 16, y, 170, 20, "モデル DL URL (任意):");
        add_edit(hwnd, hinst, font as _, ID_SIDECAR_MODEL_URL, 190, y - 2, 420, 24, &form.sidecar_model_url, false);
        y += 28;

        add_label(hwnd, hinst, font as _, 16, y, 170, 20, "期待 SHA-256 (任意):");
        add_edit(hwnd, hinst, font as _, ID_SIDECAR_MODEL_SHA, 190, y - 2, 420, 24, &form.sidecar_model_sha256, false);
        y += 28;

        add_label(hwnd, hinst, font as _, 16, y, 170, 20, "サイドカーポート:");
        add_edit(hwnd, hinst, font as _, ID_SIDECAR_PORT, 190, y - 2, 120, 24, &form.sidecar_port, false);
        add_label(hwnd, hinst, font as _, 325, y, 70, 20, "追加引数:");
        add_edit(hwnd, hinst, font as _, ID_SIDECAR_ARGS, 400, y - 2, 210, 24, &form.sidecar_extra_args, false);
        y += 30;

        // Section 3: Learning & Enter behavior
        add_checkbox(
            hwnd,
            hinst,
            font as _,
            ID_LEARNING_EN,
            16,
            y,
            260,
            22,
            "ユーザー学習辞書を有効にする",
            form.learning_enabled,
        );
        add_label(hwnd, hinst, font as _, 290, y + 2, 90, 20, "Enter 動作:");
        add_combo(
            hwnd,
            hinst,
            font as _,
            ID_ENTER_BEHAVIOR,
            385,
            y,
            225,
            120,
            &["convert_and_commit (変換確定)", "commit_hiragana (ひらがな確定)"],
            if form.enter_behavior == EnterBehavior::CommitHiragana { 1 } else { 0 },
        );
        y += 28;

        add_label(hwnd, hinst, font as _, 16, y, 595, 48, RECOMMENDED_MODEL_HINT);
        y += 52;

        // Section 4: Auto-update (full-width 2-line status so current & latest versions never clip)
        add_checkbox(
            hwnd,
            hinst,
            font as _,
            ID_UPDATE_AUTO_CHECK,
            16,
            y,
            290,
            22,
            "自動更新を確認する（起動時・24時間ごと）",
            form.update_auto_check,
        );
        add_checkbox(
            hwnd,
            hinst,
            font as _,
            ID_UPDATE_AUTO_APPLY,
            315,
            y,
            295,
            22,
            "新しい更新を自動で適用する",
            form.update_auto_apply,
        );
        y += 26;

        let status_cls = to_wide_null("STATIC");
        let status_txt = to_wide_null(&update_status_text);
        let status_ctrl = CreateWindowExW(
            0,
            status_cls.as_ptr(),
            status_txt.as_ptr(),
            WS_CHILD | WS_VISIBLE,
            16,
            y,
            595,
            36,
            hwnd,
            ID_UPDATE_STATUS as isize as _,
            hinst,
            null(),
        );
        if !status_ctrl.is_null() && !font.is_null() {
            SendMessageW(status_ctrl, WM_SETFONT, font as WPARAM, 1);
        }
        y += 40;

        let btn_cls = to_wide_null("BUTTON");
        let check_txt = to_wide_null("更新を確認");
        let apply_txt = to_wide_null("更新を適用");
        let b_check = CreateWindowExW(
            0,
            btn_cls.as_ptr(),
            check_txt.as_ptr(),
            WS_CHILD | WS_VISIBLE | WS_TABSTOP | BS_PUSHBUTTON as u32,
            16,
            y,
            115,
            26,
            hwnd,
            ID_CHECK_UPDATE_BTN as isize as _,
            hinst,
            null(),
        );
        let b_apply = CreateWindowExW(
            0,
            btn_cls.as_ptr(),
            apply_txt.as_ptr(),
            WS_CHILD | WS_VISIBLE | WS_TABSTOP | BS_PUSHBUTTON as u32,
            140,
            y,
            112,
            26,
            hwnd,
            ID_APPLY_UPDATE_BTN as isize as _,
            hinst,
            null(),
        );
        if !font.is_null() {
            if !b_check.is_null() {
                SendMessageW(b_check, WM_SETFONT, font as WPARAM, 1);
            }
            if !b_apply.is_null() {
                SendMessageW(b_apply, WM_SETFONT, font as WPARAM, 1);
            }
        }

        // Save / Cancel buttons (aligned on the same bottom action row)
        let save_txt = to_wide_null("保存");
        let cancel_txt = to_wide_null("キャンセル");
        let b_save = CreateWindowExW(
            0,
            btn_cls.as_ptr(),
            save_txt.as_ptr(),
            WS_CHILD | WS_VISIBLE | WS_TABSTOP | BS_DEFPUSHBUTTON as u32,
            410,
            y - 2,
            95,
            30,
            hwnd,
            ID_SAVE_BTN as isize as _,
            hinst,
            null(),
        );
        let b_cancel = CreateWindowExW(
            0,
            btn_cls.as_ptr(),
            cancel_txt.as_ptr(),
            WS_CHILD | WS_VISIBLE | WS_TABSTOP | BS_PUSHBUTTON as u32,
            515,
            y - 2,
            95,
            30,
            hwnd,
            ID_CANCEL_BTN as isize as _,
            hinst,
            null(),
        );
        if !font.is_null() {
            if !b_save.is_null() {
                SendMessageW(b_save, WM_SETFONT, font as WPARAM, 1);
            }
            if !b_cancel.is_null() {
                SendMessageW(b_cancel, WM_SETFONT, font as WPARAM, 1);
            }
        }

        DIALOG_STATE.with(|cell| {
            *cell.borrow_mut() = Some(SettingsDialogState {
                save_path,
                base_config,
                updater,
                saved: false,
                modal_loop: run_modal_loop,
                font: font as _,
                bold_font: bold_font as _,
            });
        });
        DIALOG_HWND.with(|cell| {
            *cell.borrow_mut() = hwnd;
        });

        ShowWindow(hwnd, SW_SHOW);

        if run_modal_loop {
            let mut msg: MSG = std::mem::zeroed();
            while GetMessageW(&mut msg, null_mut(), 0, 0) > 0 {
                TranslateMessage(&msg);
                DispatchMessageW(&msg);
            }
        }
        true
    }
}
