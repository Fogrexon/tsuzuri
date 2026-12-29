//! Platform-independent layout, screen-bounds clamping, and view-model formatting
//! for the resident Windows candidate popup UI.
//!
//! Separated from Win32 GDI calls so every positioning, clamping, suspicious badge,
//! 3-candidate DP display, Esc raw-romaji fallback, and learning-badge rule is
//! unit-tested natively on Linux (`cargo test -p tsuzuri-win`).

use tsuzuri_core::{CompositionView, ImeMode, ImePhase};

/// Screen rectangle in pixels (matching Win32 `RECT` coordinates).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct ScreenRect {
    pub left: i32,
    pub top: i32,
    pub right: i32,
    pub bottom: i32,
}

impl ScreenRect {
    pub fn width(self) -> i32 {
        (self.right - self.left).max(0)
    }

    pub fn height(self) -> i32 {
        (self.bottom - self.top).max(0)
    }
}

/// Computed top-left position and size of the popup window inside the monitor work area.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct PopupPlacement {
    pub x: i32,
    pub y: i32,
    pub width: i32,
    pub height: i32,
}

const POPUP_GAP_PX: i32 = 6;
const POPUP_MIN_WIDTH: i32 = 340;
const POPUP_MAX_WIDTH: i32 = 520;
const HEADER_HEIGHT_PX: i32 = 34;
const ROW_HEIGHT_PX: i32 = 26;
const FOOTER_HEIGHT_PX: i32 = 24;
const PADDING_Y_PX: i32 = 12;

/// Places a popup near the caret (`anchor_x`, `anchor_top_y..anchor_bottom_y`) and
/// guarantees the entire popup fits inside `work_area`:
/// 1. Prefers placing directly below `anchor_bottom_y`.
/// 2. If it would overflow `work_area.bottom`, flips above `anchor_top_y`.
/// 3. Clamps both X and Y strictly inside `[work_area.left, work_area.right - width]`
///    and `[work_area.top, work_area.bottom - height]`.
pub fn clamp_popup_to_work_area(
    anchor_x: i32,
    anchor_top_y: i32,
    anchor_bottom_y: i32,
    popup_w: i32,
    popup_h: i32,
    work_area: ScreenRect,
) -> PopupPlacement {
    let width = popup_w.min(work_area.width().max(1)).max(1);
    let height = popup_h.min(work_area.height().max(1)).max(1);

    let max_x = (work_area.right - width).max(work_area.left);
    let max_y = (work_area.bottom - height).max(work_area.top);

    let x = anchor_x.clamp(work_area.left, max_x);

    let below_y = anchor_bottom_y.saturating_add(POPUP_GAP_PX);
    let y = if below_y.saturating_add(height) <= work_area.bottom {
        below_y.clamp(work_area.top, max_y)
    } else {
        let above_y = anchor_top_y.saturating_sub(height).saturating_sub(POPUP_GAP_PX);
        above_y.clamp(work_area.top, max_y)
    };

    PopupPlacement {
        x,
        y,
        width,
        height,
    }
}

/// One display row inside the resident candidate popup.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CandidateRow {
    pub number: usize,
    pub text: String,
    pub badge: Option<String>,
    pub selected: bool,
}

/// Renderable model for the resident candidate popup window.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PopupRenderModel {
    pub visible: bool,
    pub mode_badge: &'static str,
    pub header_text: String,
    pub suspicious_badge: Option<String>,
    pub raw_mode: bool,
    pub rows: Vec<CandidateRow>,
    pub footer_hint: &'static str,
    pub sidecar_badge: Option<String>,
}

impl PopupRenderModel {
    /// Estimates popup pixel dimensions `(width, height)` for the current rows.
    pub fn preferred_size(&self) -> (i32, i32) {
        let max_chars = self
            .rows
            .iter()
            .map(|r| {
                r.text.chars().count()
                    + r.badge.as_ref().map(|b| b.chars().count() + 2).unwrap_or(0)
                    + 4
            })
            .chain(std::iter::once(self.header_text.chars().count() + 14))
            .max()
            .unwrap_or(20);

        let est_w = (max_chars as i32 * 14 + 48).clamp(POPUP_MIN_WIDTH, POPUP_MAX_WIDTH);
        let rows_h = (self.rows.len() as i32) * ROW_HEIGHT_PX;
        let est_h = PADDING_Y_PX + HEADER_HEIGHT_PX + rows_h + FOOTER_HEIGHT_PX;
        (est_w, est_h)
    }
}

/// Builds a [`PopupRenderModel`] from the latest [`CompositionView`] and optional sidecar status.
pub fn build_popup_model(
    view: &CompositionView,
    sidecar_status: Option<&str>,
) -> PopupRenderModel {
    let mode_badge = match view.mode {
        ImeMode::Direct => "DIRECT",
        ImeMode::Hiragana => "あ",
    };

    if view.phase == ImePhase::Empty {
        return PopupRenderModel {
            visible: false,
            mode_badge,
            header_text: String::new(),
            suspicious_badge: None,
            raw_mode: false,
            rows: Vec::new(),
            footer_hint: "",
            sidecar_badge: sidecar_status.map(str::to_string),
        };
    }

    let suspicious_badge = if view.is_suspicious && !view.showing_raw_romaji {
        Some(format!("[? 補正 cost={:.1}]", view.best_romaji_cost))
    } else {
        None
    };

    match view.phase {
        ImePhase::Empty => unreachable!(),
        ImePhase::Composing => {
            let header_text = if view.showing_raw_romaji {
                format!("[RAW] {}", view.raw_romaji)
            } else {
                view.preedit_text()
            };

            let mut rows: Vec<CandidateRow> = view
                .romaji_candidates
                .iter()
                .enumerate()
                .map(|(idx, cand)| {
                    let badge = if cand.cost > 0.0 {
                        Some(format!("cost={:.1}", cand.cost))
                    } else {
                        None
                    };
                    CandidateRow {
                        number: idx + 1,
                        text: cand.hiragana.clone(),
                        badge,
                        selected: !view.showing_raw_romaji && idx == view.selected_romaji_index,
                    }
                })
                .collect();

            if let Some(ref eng) = view.composing_english_candidate {
                let eng_idx = view.romaji_candidates.len();
                rows.push(CandidateRow {
                    number: eng_idx + 1,
                    text: eng.clone(),
                    badge: Some("[英字]".to_string()),
                    selected: !view.showing_raw_romaji && view.selected_romaji_index == eng_idx,
                });
            }

            let footer_hint = if view.showing_raw_romaji {
                "Enter:生ローマ字確定  Esc:破棄  文字入力:再開"
            } else {
                "Tab/↑↓:候補  Space:変換  Enter:確定  F10:英字"
            };

            PopupRenderModel {
                visible: true,
                mode_badge,
                header_text,
                suspicious_badge,
                raw_mode: view.showing_raw_romaji,
                rows,
                footer_hint,
                sidecar_badge: sidecar_status.map(str::to_string),
            }
        }
        ImePhase::Converting => {
            let rows: Vec<CandidateRow> = view
                .candidates
                .iter()
                .enumerate()
                .map(|(idx, cand)| {
                    let badge = cand.annotation.as_deref().map(|ann| match ann {
                        "learned" => "[学習]".to_string(),
                        "english" => "[英字]".to_string(),
                        "dummy" => "[dummy]".to_string(),
                        other => format!("[{other}]"),
                    });
                    CandidateRow {
                        number: idx + 1,
                        text: cand.text.clone(),
                        badge,
                        selected: idx == view.selected_index,
                    }
                })
                .collect();

            PopupRenderModel {
                visible: true,
                mode_badge,
                header_text: view.preedit_text(),
                suspicious_badge,
                raw_mode: false,
                rows,
                footer_hint: "Space/Tab/↑↓:候補  Enter:確定  F10:英字  Esc:生ローマ字",
                sidecar_badge: sidecar_status.map(str::to_string),
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use tsuzuri_core::{FixedDummyEngine, ImeSession, KeyCode, KeyEvent};

    #[test]
    fn popup_clamps_below_or_flips_above_and_stays_in_work_area() {
        let work = ScreenRect {
            left: 0,
            top: 0,
            right: 1920,
            bottom: 1040,
        };

        // Normal middle-of-screen placement: directly below caret.
        let p1 = clamp_popup_to_work_area(400, 300, 320, 360, 140, work);
        assert_eq!(p1.x, 400);
        assert_eq!(p1.y, 326);

        // Near bottom edge: flips above caret!
        let p2 = clamp_popup_to_work_area(400, 960, 980, 360, 140, work);
        assert_eq!(p2.x, 400);
        assert_eq!(p2.y, 960 - 140 - POPUP_GAP_PX);
        assert!(p2.y >= work.top && p2.y + p2.height <= work.bottom);

        // Near right edge and off-screen negative left: strictly clamped inside work area.
        let p3 = clamp_popup_to_work_area(1850, 100, 120, 360, 140, work);
        assert_eq!(p3.x, 1920 - 360);
        assert!(p3.x + p3.width <= work.right);

        let p4 = clamp_popup_to_work_area(-50, 10, 20, 360, 140, work);
        assert_eq!(p4.x, 0);
        assert!(p4.y >= 0 && p4.y + p4.height <= work.bottom);
    }

    #[test]
    fn popup_model_shows_three_dp_candidates_suspicious_raw_and_learned_badge() {
        let mut session = ImeSession::new(Box::new(FixedDummyEngine::new()));

        // Empty -> hidden
        let empty = build_popup_model(&session.view(), None);
        assert!(!empty.visible);

        // Typo input ("nihongp") -> visible, suspicious badge, 3 DP candidates
        for ch in "nihongp".chars() {
            session.handle_key(KeyEvent::char(ch));
        }
        let m = build_popup_model(&session.view(), Some("healthy"));
        assert!(m.visible);
        assert_eq!(m.rows.len(), 3);
        assert!(m.suspicious_badge.as_deref().unwrap().contains("[? 補正"));
        assert!(m.rows[0].selected);
        assert_eq!(m.sidecar_badge.as_deref(), Some("healthy"));

        // Tab switches highlighted DP row
        session.handle_key(KeyEvent::key(KeyCode::Tab));
        let m_tab = build_popup_model(&session.view(), None);
        assert!(m_tab.rows[1].selected);

        // Esc reverts to raw romaji display
        session.handle_key(KeyEvent::key(KeyCode::Escape));
        let m_raw = build_popup_model(&session.view(), None);
        assert!(m_raw.raw_mode);
        assert_eq!(m_raw.header_text, "[RAW] nihongp");

        // Second Esc clears -> hidden
        session.handle_key(KeyEvent::key(KeyCode::Escape));
        assert!(!build_popup_model(&session.view(), None).visible);

        // Learn "henkan" -> "返還", then verify [学習] badge appears in Converting popup
        for ch in "henkan".chars() {
            session.handle_key(KeyEvent::char(ch));
        }
        session.handle_key(KeyEvent::key(KeyCode::Space));
        session.handle_key(KeyEvent::key(KeyCode::Space)); // select "返還"
        session.handle_key(KeyEvent::key(KeyCode::Enter)); // commit & learn

        for ch in "henkan".chars() {
            session.handle_key(KeyEvent::char(ch));
        }
        session.handle_key(KeyEvent::key(KeyCode::Space));
        let m_conv = build_popup_model(&session.view(), None);
        assert!(m_conv.visible);
        assert_eq!(m_conv.rows[0].text, "返還");
        assert_eq!(m_conv.rows[0].badge.as_deref(), Some("[学習]"));

        // English word "google": Composing shows 4th [英字] row, Space shows [英字] at top
        let mut eng_session = ImeSession::new(Box::new(FixedDummyEngine::new()));
        for ch in "google".chars() {
            eng_session.handle_key(KeyEvent::char(ch));
        }
        let m_eng_comp = build_popup_model(&eng_session.view(), None);
        assert_eq!(m_eng_comp.rows.len(), 4);
        assert_eq!(m_eng_comp.rows[3].text, "google");
        assert_eq!(m_eng_comp.rows[3].badge.as_deref(), Some("[英字]"));

        eng_session.handle_key(KeyEvent::key(KeyCode::Space));
        let m_eng_conv = build_popup_model(&eng_session.view(), None);
        assert_eq!(m_eng_conv.rows[0].text, "google");
        assert_eq!(m_eng_conv.rows[0].badge.as_deref(), Some("[英字]"));
        assert!(m_eng_conv.rows.iter().any(|r| r.text == "Google"));
    }
}
