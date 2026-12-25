//! Win32 non-activating topmost candidate popup window for `tsuzuri-tsf` (`#[cfg(windows)]`).
//!
//! Hosted directly on the TSF client application's UI thread (classic Notepad,
//! Microsoft Edge / Chromium, etc.) using `WS_EX_TOPMOST | WS_EX_NOACTIVATE | WS_EX_TOOLWINDOW`.
//! Never steals keyboard focus, positions near the TSF composition range rect
//! (`ITfContextView::GetTextExt` with `GetGUIThreadInfo` / `GetCursorPos` fallbacks),
//! clamps strictly inside the monitor work area, and uses `try_borrow()` inside
//! `WM_PAINT` to guarantee zero re-entrancy panics across FFI.

use std::cell::RefCell;
use std::ffi::c_void;
use std::mem::size_of;

use windows::core::PCWSTR;
use windows::Win32::Foundation::{
    COLORREF, HINSTANCE, HWND, LPARAM, LRESULT, POINT, RECT, WPARAM,
};
use windows::Win32::Graphics::Gdi::{
    BeginPaint, ClientToScreen, CreateFontW, CreateSolidBrush, DeleteObject, DrawTextW, EndPaint,
    FillRect, GetMonitorInfoW, InvalidateRect, MonitorFromPoint, SelectObject, SetBkMode,
    SetTextColor, UpdateWindow, CLIP_DEFAULT_PRECIS, DEFAULT_CHARSET, DEFAULT_PITCH,
    DEFAULT_QUALITY, DT_END_ELLIPSIS, DT_LEFT, DT_SINGLELINE, DT_VCENTER, FF_DONTCARE, FW_BOLD,
    FW_NORMAL, HDC, HGDIOBJ, MONITORINFO, MONITOR_DEFAULTTONEAREST, OUT_DEFAULT_PRECIS,
    PAINTSTRUCT, TRANSPARENT,
};
use windows::Win32::UI::WindowsAndMessaging::{
    CreateWindowExW, DefWindowProcW, DestroyWindow, GetCursorPos, GetGUIThreadInfo,
    RegisterClassW, SetWindowPos, SetWindowTextW, ShowWindow, CS_DROPSHADOW, CS_HREDRAW,
    CS_VREDRAW, GUITHREADINFO, HWND_TOPMOST, SWP_NOACTIVATE, SWP_SHOWWINDOW, SW_HIDE, WM_PAINT,
    WNDCLASSW, WS_BORDER, WS_EX_NOACTIVATE, WS_EX_TOOLWINDOW, WS_EX_TOPMOST, WS_POPUP,
};

use tsuzuri_core::CompositionView;

use crate::popup_model::{build_tsf_popup_model, clamp_tsf_popup, TsfPopupModel, TsfScreenRect};

thread_local! {
    static TSF_POPUP_MODEL: RefCell<Option<TsfPopupModel>> = const { RefCell::new(None) };
}

fn to_wide_null(s: &str) -> Vec<u16> {
    s.encode_utf16().chain(std::iter::once(0)).collect()
}

const fn rgb(r: u8, g: u8, b: u8) -> COLORREF {
    COLORREF((r as u32) | ((g as u32) << 8) | ((b as u32) << 16))
}

unsafe fn draw_line(hdc: HDC, text: &str, rect: &mut RECT, color: COLORREF) {
    let mut wide: Vec<u16> = text.encode_utf16().collect();
    if wide.is_empty() {
        return;
    }
    SetTextColor(hdc, color);
    let _ = DrawTextW(
        hdc,
        &mut wide,
        rect,
        DT_LEFT | DT_VCENTER | DT_SINGLELINE | DT_END_ELLIPSIS,
    );
}

unsafe extern "system" fn tsf_candidate_wnd_proc(
    hwnd: HWND,
    msg: u32,
    w_param: WPARAM,
    l_param: LPARAM,
) -> LRESULT {
    if msg == WM_PAINT {
        let mut ps = PAINTSTRUCT::default();
        let hdc = BeginPaint(hwnd, &mut ps);
        if !hdc.is_invalid() {
            TSF_POPUP_MODEL.with(|cell| {
                let Ok(guard) = cell.try_borrow() else {
                    return;
                };
                let Some(model) = guard.as_ref() else {
                    return;
                };

                let bg_brush = CreateSolidBrush(rgb(28, 30, 36));
                let header_brush = CreateSolidBrush(rgb(38, 42, 52));
                let sel_brush = CreateSolidBrush(rgb(49, 98, 176));
                let warn_brush = CreateSolidBrush(rgb(138, 86, 18));

                let _ = FillRect(hdc, &ps.rcPaint, bg_brush);
                let _ = SetBkMode(hdc, TRANSPARENT);

                let font_name = to_wide_null("Yu Gothic UI");
                let font_normal = CreateFontW(
                    -15,
                    0,
                    0,
                    0,
                    FW_NORMAL.0 as i32,
                    0,
                    0,
                    0,
                    DEFAULT_CHARSET.0 as u32,
                    OUT_DEFAULT_PRECIS.0 as u32,
                    CLIP_DEFAULT_PRECIS.0 as u32,
                    DEFAULT_QUALITY.0 as u32,
                    (DEFAULT_PITCH.0 | FF_DONTCARE.0) as u32,
                    PCWSTR(font_name.as_ptr()),
                );
                let font_bold = CreateFontW(
                    -15,
                    0,
                    0,
                    0,
                    FW_BOLD.0 as i32,
                    0,
                    0,
                    0,
                    DEFAULT_CHARSET.0 as u32,
                    OUT_DEFAULT_PRECIS.0 as u32,
                    CLIP_DEFAULT_PRECIS.0 as u32,
                    DEFAULT_QUALITY.0 as u32,
                    (DEFAULT_PITCH.0 | FF_DONTCARE.0) as u32,
                    PCWSTR(font_name.as_ptr()),
                );
                let font_small = CreateFontW(
                    -12,
                    0,
                    0,
                    0,
                    FW_NORMAL.0 as i32,
                    0,
                    0,
                    0,
                    DEFAULT_CHARSET.0 as u32,
                    OUT_DEFAULT_PRECIS.0 as u32,
                    CLIP_DEFAULT_PRECIS.0 as u32,
                    DEFAULT_QUALITY.0 as u32,
                    (DEFAULT_PITCH.0 | FF_DONTCARE.0) as u32,
                    PCWSTR(font_name.as_ptr()),
                );

                let width = ps.rcPaint.right;

                // Header bar
                let mut hdr_rect = RECT {
                    left: 0,
                    top: 0,
                    right: width,
                    bottom: 30,
                };
                if model.suspicious_badge.is_some() {
                    let _ = FillRect(hdc, &hdr_rect, warn_brush);
                } else {
                    let _ = FillRect(hdc, &hdr_rect, header_brush);
                }

                let old_font = SelectObject(hdc, HGDIOBJ(font_bold.0));
                let header_line = if let Some(ref badge) = model.suspicious_badge {
                    format!("{}  {}", model.header_text, badge)
                } else {
                    model.header_text.clone()
                };
                hdr_rect.left = 10;
                hdr_rect.right = width - 10;
                draw_line(hdc, &header_line, &mut hdr_rect, rgb(245, 247, 252));

                // Candidate rows
                SelectObject(hdc, HGDIOBJ(font_normal.0));
                let mut y = 36;
                for row in &model.rows {
                    let mut row_bg = RECT {
                        left: 4,
                        top: y,
                        right: width - 4,
                        bottom: y + 24,
                    };
                    if row.selected {
                        let _ = FillRect(hdc, &row_bg, sel_brush);
                    }
                    row_bg.left = 12;
                    row_bg.right = width - 12;
                    let text = if let Some(ref badge) = row.badge {
                        format!("{}. {}  {}", row.number, row.text, badge)
                    } else {
                        format!("{}. {}", row.number, row.text)
                    };
                    let fg = if row.selected {
                        rgb(255, 255, 255)
                    } else {
                        rgb(218, 224, 236)
                    };
                    draw_line(hdc, &text, &mut row_bg, fg);
                    y += 26;
                }

                // Footer hint
                SelectObject(hdc, HGDIOBJ(font_small.0));
                let mut ftr_rect = RECT {
                    left: 10,
                    top: y + 2,
                    right: width - 10,
                    bottom: y + 20,
                };
                draw_line(hdc, model.footer_hint, &mut ftr_rect, rgb(154, 166, 186));

                SelectObject(hdc, old_font);
                let _ = DeleteObject(HGDIOBJ(font_normal.0));
                let _ = DeleteObject(HGDIOBJ(font_bold.0));
                let _ = DeleteObject(HGDIOBJ(font_small.0));
                let _ = DeleteObject(HGDIOBJ(bg_brush.0));
                let _ = DeleteObject(HGDIOBJ(header_brush.0));
                let _ = DeleteObject(HGDIOBJ(sel_brush.0));
                let _ = DeleteObject(HGDIOBJ(warn_brush.0));
            });
            let _ = EndPaint(hwnd, &ps);
        }
        return LRESULT(0);
    }

    DefWindowProcW(hwnd, msg, w_param, l_param)
}

fn fallback_anchor_rect() -> (i32, i32, i32) {
    unsafe {
        let mut gui = GUITHREADINFO {
            cbSize: size_of::<GUITHREADINFO>() as u32,
            ..Default::default()
        };
        if GetGUIThreadInfo(0, &mut gui).is_ok() && !gui.hwndCaret.is_invalid() {
            let mut tl = POINT {
                x: gui.rcCaret.left,
                y: gui.rcCaret.top,
            };
            let mut br = POINT {
                x: gui.rcCaret.right,
                y: gui.rcCaret.bottom,
            };
            if ClientToScreen(gui.hwndCaret, &mut tl).as_bool()
                && ClientToScreen(gui.hwndCaret, &mut br).as_bool()
            {
                let h = (br.y - tl.y).max(18);
                return (tl.x, tl.y, tl.y + h);
            }
        }

        let mut cursor = POINT { x: 200, y: 200 };
        let _ = GetCursorPos(&mut cursor);
        (cursor.x, cursor.y, cursor.y + 20)
    }
}

fn query_work_area(anchor_x: i32, anchor_y: i32) -> TsfScreenRect {
    unsafe {
        let hmon = MonitorFromPoint(
            POINT {
                x: anchor_x,
                y: anchor_y,
            },
            MONITOR_DEFAULTTONEAREST,
        );
        if !hmon.is_invalid() {
            let mut info = MONITORINFO {
                cbSize: size_of::<MONITORINFO>() as u32,
                ..Default::default()
            };
            if GetMonitorInfoW(hmon, &mut info).as_bool() {
                return TsfScreenRect {
                    left: info.rcWork.left,
                    top: info.rcWork.top,
                    right: info.rcWork.right,
                    bottom: info.rcWork.bottom,
                };
            }
        }
    }
    TsfScreenRect {
        left: 0,
        top: 0,
        right: 1920,
        bottom: 1040,
    }
}

/// Non-activating candidate popup window owned by an active `TsuzuriTextService`.
pub struct TsfCandidatePopup {
    hwnd: HWND,
}

impl TsfCandidatePopup {
    pub fn create(dll_module_raw: isize) -> Option<Self> {
        unsafe {
            let hinst = HINSTANCE(dll_module_raw as *mut c_void);
            let class_name = to_wide_null("TsuzuriTsfCandidatePopup");
            let wc = WNDCLASSW {
                style: CS_HREDRAW | CS_VREDRAW | CS_DROPSHADOW,
                lpfnWndProc: Some(tsf_candidate_wnd_proc),
                cbClsExtra: 0,
                cbWndExtra: 0,
                hInstance: hinst,
                lpszClassName: PCWSTR(class_name.as_ptr()),
                ..Default::default()
            };
            let _ = RegisterClassW(&wc);

            let title = to_wide_null("Tsuzuri Candidates");
            let hwnd = CreateWindowExW(
                WS_EX_TOPMOST | WS_EX_NOACTIVATE | WS_EX_TOOLWINDOW,
                PCWSTR(class_name.as_ptr()),
                PCWSTR(title.as_ptr()),
                WS_POPUP | WS_BORDER,
                0,
                0,
                320,
                140,
                HWND::default(),
                None,
                hinst,
                None,
            )
            .ok()?;

            if hwnd.is_invalid() {
                return None;
            }
            Some(Self { hwnd })
        }
    }

    /// Updates or hides the candidate popup using the latest [`CompositionView`]
    /// and an optional screen-space caret rect obtained from `ITfContextView::GetTextExt`.
    pub fn update(&self, view: &CompositionView, tsf_anchor: Option<RECT>) {
        let model = build_tsf_popup_model(view);
        if !model.visible {
            self.hide();
            return;
        }

        let (pref_w, pref_h) = model.preferred_size();
        let (ax, ay_top, ay_bottom) = match tsf_anchor {
            Some(rc) if (rc.right > rc.left || rc.bottom > rc.top) => {
                let h = (rc.bottom - rc.top).max(18);
                (rc.left, rc.top, rc.top + h)
            }
            _ => fallback_anchor_rect(),
        };
        let work = query_work_area(ax, ay_bottom);
        let placement = clamp_tsf_popup(ax, ay_top, ay_bottom, pref_w, pref_h, work);

        let title_w = to_wide_null(&model.window_title);
        TSF_POPUP_MODEL.with(|cell| {
            if let Ok(mut guard) = cell.try_borrow_mut() {
                *guard = Some(model);
            }
        });

        unsafe {
            let _ = SetWindowTextW(self.hwnd, PCWSTR(title_w.as_ptr()));
            let _ = SetWindowPos(
                self.hwnd,
                HWND_TOPMOST,
                placement.x,
                placement.y,
                placement.width,
                placement.height,
                SWP_NOACTIVATE | SWP_SHOWWINDOW,
            );
            let _ = InvalidateRect(self.hwnd, None, true);
            let _ = UpdateWindow(self.hwnd);
        }
    }

    pub fn hide(&self) {
        TSF_POPUP_MODEL.with(|cell| {
            if let Ok(mut guard) = cell.try_borrow_mut() {
                *guard = None;
            }
        });
        unsafe {
            let _ = ShowWindow(self.hwnd, SW_HIDE);
        }
    }
}

impl Drop for TsfCandidatePopup {
    fn drop(&mut self) {
        self.hide();
        if !self.hwnd.is_invalid() {
            unsafe {
                let _ = DestroyWindow(self.hwnd);
            }
        }
    }
}
