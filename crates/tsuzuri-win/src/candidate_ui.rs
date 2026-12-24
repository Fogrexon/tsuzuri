//! Resident Windows GDI non-activating topmost candidate popup window (`#[cfg(windows)]`).
//!
//! Uses `WS_EX_TOPMOST | WS_EX_NOACTIVATE | WS_EX_TOOLWINDOW` so the popup
//! renders near the active caret (or cursor fallback), clamps strictly within
//! the monitor work area via [`crate::ui_layout::clamp_popup_to_work_area`],
//! and NEVER steals keyboard focus from the target Windows application.

use std::cell::RefCell;
use std::mem::size_of;
use std::ptr::{null, null_mut};

use tracing::{debug, warn};
use tsuzuri_core::CompositionView;
use windows_sys::Win32::Foundation::{HWND, LPARAM, LRESULT, POINT, RECT, WPARAM};
use windows_sys::Win32::Graphics::Gdi::{
    BeginPaint, ClientToScreen, CreateFontW, CreateSolidBrush, DeleteObject, DrawTextW, EndPaint,
    FillRect, GetMonitorInfoW, InvalidateRect, MonitorFromPoint, SelectObject, SetBkMode,
    SetTextColor, UpdateWindow, CLIP_DEFAULT_PRECIS, DEFAULT_CHARSET, DEFAULT_PITCH,
    DEFAULT_QUALITY, DT_END_ELLIPSIS, DT_LEFT, DT_SINGLELINE, DT_VCENTER, FF_DONTCARE,
    FW_BOLD, FW_NORMAL, MONITORINFO, MONITOR_DEFAULTTONEAREST, OUT_DEFAULT_PRECIS, PAINTSTRUCT,
    TRANSPARENT,
};
use windows_sys::Win32::System::LibraryLoader::GetModuleHandleW;
use windows_sys::Win32::UI::WindowsAndMessaging::{
    CreateWindowExW, DefWindowProcW, DestroyWindow, GetCursorPos, GetGUIThreadInfo,
    RegisterClassW, SetWindowPos, ShowWindow, CS_DROPSHADOW, CS_HREDRAW, CS_VREDRAW,
    GUITHREADINFO, HWND_TOPMOST, SWP_NOACTIVATE, SWP_SHOWWINDOW, SW_HIDE, WM_PAINT, WNDCLASSW,
    WS_BORDER, WS_EX_NOACTIVATE, WS_EX_TOOLWINDOW, WS_EX_TOPMOST, WS_POPUP,
};

use crate::ui_layout::{build_popup_model, clamp_popup_to_work_area, PopupRenderModel, ScreenRect};

thread_local! {
    static CURRENT_MODEL: RefCell<Option<PopupRenderModel>> = const { RefCell::new(None) };
}

fn to_wide_null(s: &str) -> Vec<u16> {
    s.encode_utf16().chain(std::iter::once(0)).collect()
}

const fn rgb(r: u8, g: u8, b: u8) -> u32 {
    (r as u32) | ((g as u32) << 8) | ((b as u32) << 16)
}

unsafe fn draw_line(
    hdc: windows_sys::Win32::Graphics::Gdi::HDC,
    text: &str,
    rect: &mut RECT,
    color: u32,
) {
    let wide: Vec<u16> = text.encode_utf16().collect();
    if wide.is_empty() {
        return;
    }
    SetTextColor(hdc, color);
    DrawTextW(
        hdc,
        wide.as_ptr(),
        wide.len() as i32,
        rect,
        DT_LEFT | DT_VCENTER | DT_SINGLELINE | DT_END_ELLIPSIS,
    );
}

unsafe extern "system" fn candidate_wnd_proc(
    hwnd: HWND,
    msg: u32,
    w_param: WPARAM,
    l_param: LPARAM,
) -> LRESULT {
    if msg == WM_PAINT {
        let mut ps: PAINTSTRUCT = std::mem::zeroed();
        let hdc = BeginPaint(hwnd, &mut ps);
        if !hdc.is_null() {
            CURRENT_MODEL.with(|cell| {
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

                FillRect(hdc, &ps.rcPaint, bg_brush);
                SetBkMode(hdc, TRANSPARENT as i32);

                let font_name = to_wide_null("Yu Gothic UI");
                let font_normal = CreateFontW(
                    -15,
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
                let font_bold = CreateFontW(
                    -15,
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
                let font_small = CreateFontW(
                    -12,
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

                let width = ps.rcPaint.right;

                // Header bar
                let mut hdr_rect = RECT {
                    left: 0,
                    top: 0,
                    right: width,
                    bottom: 34,
                };
                if model.suspicious_badge.is_some() {
                    FillRect(hdc, &hdr_rect, warn_brush);
                } else {
                    FillRect(hdc, &hdr_rect, header_brush);
                }

                let old_font = SelectObject(hdc, font_bold as _);
                let header_line = if let Some(ref badge) = model.suspicious_badge {
                    format!("[{}] {}  {}", model.mode_badge, model.header_text, badge)
                } else {
                    format!("[{}] {}", model.mode_badge, model.header_text)
                };
                hdr_rect.left = 10;
                hdr_rect.right = width - 10;
                draw_line(hdc, &header_line, &mut hdr_rect, rgb(245, 247, 252));

                // Candidate rows
                SelectObject(hdc, font_normal as _);
                let mut y = 40;
                for row in &model.rows {
                    let mut row_bg = RECT {
                        left: 4,
                        top: y,
                        right: width - 4,
                        bottom: y + 24,
                    };
                    if row.selected {
                        FillRect(hdc, &row_bg, sel_brush);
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

                // Footer hint + optional sidecar badge
                SelectObject(hdc, font_small as _);
                let mut ftr_rect = RECT {
                    left: 10,
                    top: y + 2,
                    right: width - 10,
                    bottom: y + 22,
                };
                let footer = if let Some(ref sc) = model.sidecar_badge {
                    format!("{}  |  {}", model.footer_hint, sc)
                } else {
                    model.footer_hint.to_string()
                };
                draw_line(hdc, &footer, &mut ftr_rect, rgb(154, 166, 186));

                SelectObject(hdc, old_font);
                DeleteObject(font_normal as _);
                DeleteObject(font_bold as _);
                DeleteObject(font_small as _);
                DeleteObject(bg_brush as _);
                DeleteObject(header_brush as _);
                DeleteObject(sel_brush as _);
                DeleteObject(warn_brush as _);
            });
            EndPaint(hwnd, &ps);
        }
        return 0;
    }

    DefWindowProcW(hwnd, msg, w_param, l_param)
}

/// Queries active foreground caret screen coordinates `(x, top_y, bottom_y)`,
/// falling back to the mouse cursor position if the focused app does not expose
/// a Win32 caret (e.g. Chromium / Electron).
fn query_anchor_rect() -> (i32, i32, i32) {
    unsafe {
        let mut gui: GUITHREADINFO = std::mem::zeroed();
        gui.cbSize = size_of::<GUITHREADINFO>() as u32;
        if GetGUIThreadInfo(0, &mut gui) != 0 && !gui.hwndCaret.is_null() {
            let mut top_left = POINT {
                x: gui.rcCaret.left,
                y: gui.rcCaret.top,
            };
            let mut bottom_right = POINT {
                x: gui.rcCaret.right,
                y: gui.rcCaret.bottom,
            };
            if ClientToScreen(gui.hwndCaret, &mut top_left) != 0
                && ClientToScreen(gui.hwndCaret, &mut bottom_right) != 0
            {
                let h = (bottom_right.y - top_left.y).max(18);
                return (top_left.x, top_left.y, top_left.y + h);
            }
        }

        let mut cursor = POINT { x: 200, y: 200 };
        let _ = GetCursorPos(&mut cursor);
        (cursor.x, cursor.y, cursor.y + 20)
    }
}

fn query_work_area(anchor_x: i32, anchor_y: i32) -> ScreenRect {
    unsafe {
        let hmon = MonitorFromPoint(
            POINT {
                x: anchor_x,
                y: anchor_y,
            },
            MONITOR_DEFAULTTONEAREST,
        );
        if !hmon.is_null() {
            let mut info: MONITORINFO = std::mem::zeroed();
            info.cbSize = size_of::<MONITORINFO>() as u32;
            if GetMonitorInfoW(hmon, &mut info) != 0 {
                return ScreenRect {
                    left: info.rcWork.left,
                    top: info.rcWork.top,
                    right: info.rcWork.right,
                    bottom: info.rcWork.bottom,
                };
            }
        }
    }
    ScreenRect {
        left: 0,
        top: 0,
        right: 1920,
        bottom: 1040,
    }
}

/// Native Win32 candidate popup controller.
pub struct Win32CandidateWindow {
    hwnd: HWND,
}

impl Win32CandidateWindow {
    pub fn create() -> Option<Self> {
        unsafe {
            let hinst = GetModuleHandleW(null());
            let class_name = to_wide_null("TsuzuriCandidatePopupClass");
            let wc = WNDCLASSW {
                style: CS_HREDRAW | CS_VREDRAW | CS_DROPSHADOW,
                lpfnWndProc: Some(candidate_wnd_proc),
                cbClsExtra: 0,
                cbWndExtra: 0,
                hInstance: hinst,
                hIcon: null_mut(),
                hCursor: null_mut(),
                hbrBackground: null_mut(),
                lpszMenuName: null(),
                lpszClassName: class_name.as_ptr(),
            };
            // Ignore ERROR_CLASS_ALREADY_EXISTS if created more than once.
            let _ = RegisterClassW(&wc);

            let title = to_wide_null("Tsuzuri Candidates");
            let hwnd = CreateWindowExW(
                WS_EX_TOPMOST | WS_EX_NOACTIVATE | WS_EX_TOOLWINDOW,
                class_name.as_ptr(),
                title.as_ptr(),
                WS_POPUP | WS_BORDER,
                0,
                0,
                360,
                140,
                null_mut(),
                null_mut(),
                hinst,
                null(),
            );

            if hwnd.is_null() {
                warn!("failed to create Win32 candidate popup window; continuing with console output only");
                return None;
            }
            debug!("Win32 candidate popup window created");
            Some(Self { hwnd })
        }
    }

    pub fn update(&self, view: &CompositionView, sidecar_status: Option<&str>) {
        let model = build_popup_model(view, sidecar_status);
        if !model.visible {
            self.hide();
            return;
        }

        let (pref_w, pref_h) = model.preferred_size();
        let (ax, ay_top, ay_bottom) = query_anchor_rect();
        let work = query_work_area(ax, ay_bottom);
        let placement = clamp_popup_to_work_area(ax, ay_top, ay_bottom, pref_w, pref_h, work);

        CURRENT_MODEL.with(|cell| {
            *cell.borrow_mut() = Some(model);
        });

        unsafe {
            SetWindowPos(
                self.hwnd,
                HWND_TOPMOST,
                placement.x,
                placement.y,
                placement.width,
                placement.height,
                SWP_NOACTIVATE | SWP_SHOWWINDOW,
            );
            InvalidateRect(self.hwnd, null(), 1);
            UpdateWindow(self.hwnd);
        }
    }

    pub fn hide(&self) {
        CURRENT_MODEL.with(|cell| {
            *cell.borrow_mut() = None;
        });
        unsafe {
            ShowWindow(self.hwnd, SW_HIDE);
        }
    }
}

impl Drop for Win32CandidateWindow {
    fn drop(&mut self) {
        self.hide();
        if !self.hwnd.is_null() {
            unsafe {
                DestroyWindow(self.hwnd);
            }
        }
    }
}
