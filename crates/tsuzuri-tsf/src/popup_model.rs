//! Platform-independent candidate popup model and screen-bounds clamping for `tsuzuri-tsf`.
//!
//! Visibility rules (designed for native TSF inline preedit + TSF-08 E2E):
//! - `Empty`: hidden.
//! - `Composing`:
//!   - Hidden while clean (`!is_suspicious && selected_romaji_index == 0 && !showing_raw_romaji`),
//!     because TSF already renders the inline preedit inside Notepad/Edge.
//!   - Visible when `is_suspicious` (DP cost > 0) or user explicitly selected a DP candidate
//!     via `Tab`/`↑`/`↓` (shows the 3 weighted-lattice DP candidates + `[? 補正]` badge).
//! - `Converting` (after `Space`/`Convert`):
//!   - ALWAYS visible, showing the Kana-Kanji candidate list, selected highlight, `[学習]` badge,
//!     and updating the popup window title with the compact candidate list.

use tsuzuri_core::{CompositionView, ImeMode, ImePhase};

/// Screen rectangle in pixels (matching Win32 `RECT`).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct TsfScreenRect {
    pub left: i32,
    pub top: i32,
    pub right: i32,
    pub bottom: i32,
}

impl TsfScreenRect {
    pub fn width(self) -> i32 {
        (self.right - self.left).max(0)
    }

    pub fn height(self) -> i32 {
        (self.bottom - self.top).max(0)
    }
}

/// Clamped popup screen geometry.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct TsfPopupPlacement {
    pub x: i32,
    pub y: i32,
    pub width: i32,
    pub height: i32,
}

const POPUP_GAP_PX: i32 = 6;
const POPUP_MIN_WIDTH: i32 = 300;
const POPUP_MAX_WIDTH: i32 = 480;
const HEADER_HEIGHT_PX: i32 = 30;
const ROW_HEIGHT_PX: i32 = 26;
const FOOTER_HEIGHT_PX: i32 = 22;
const PADDING_Y_PX: i32 = 12;

/// Clamps popup placement near the TSF caret rectangle inside the monitor work area.
pub fn clamp_tsf_popup(
    anchor_x: i32,
    anchor_top_y: i32,
    anchor_bottom_y: i32,
    popup_w: i32,
    popup_h: i32,
    work_area: TsfScreenRect,
) -> TsfPopupPlacement {
    let width = popup_w.min(work_area.width().max(1)).max(1);
    let height = popup_h.min(work_area.height().max(1)).max(1);

    let max_x = (work_area.right - width).max(work_area.left);
    let max_y = (work_area.bottom - height).max(work_area.top);

    let x = anchor_x.clamp(work_area.left, max_x);
    let below_y = anchor_bottom_y.saturating_add(POPUP_GAP_PX);
    let y = if below_y.saturating_add(height) <= work_area.bottom {
        below_y.clamp(work_area.top, max_y)
    } else {
        let above_y = anchor_top_y
            .saturating_sub(height)
            .saturating_sub(POPUP_GAP_PX);
        above_y.clamp(work_area.top, max_y)
    };

    TsfPopupPlacement {
        x,
        y,
        width,
        height,
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct TsfCandidateRow {
    pub number: usize,
    pub text: String,
    pub badge: Option<String>,
    pub selected: bool,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct TsfPopupModel {
    pub visible: bool,
    pub window_title: String,
    pub header_text: String,
    pub suspicious_badge: Option<String>,
    pub rows: Vec<TsfCandidateRow>,
    pub footer_hint: &'static str,
}

impl TsfPopupModel {
    pub fn preferred_size(&self) -> (i32, i32) {
        let max_chars = self
            .rows
            .iter()
            .map(|r| {
                r.text.chars().count()
                    + r.badge.as_ref().map(|b| b.chars().count() + 2).unwrap_or(0)
                    + 5
            })
            .chain(std::iter::once(self.header_text.chars().count() + 12))
            .max()
            .unwrap_or(18);
        let w = (max_chars as i32 * 14 + 44).clamp(POPUP_MIN_WIDTH, POPUP_MAX_WIDTH);
        let h = PADDING_Y_PX + HEADER_HEIGHT_PX + (self.rows.len() as i32 * ROW_HEIGHT_PX) + FOOTER_HEIGHT_PX;
        (w, h)
    }
}

/// Builds a [`TsfPopupModel`] from a [`CompositionView`].
pub fn build_tsf_popup_model(view: &CompositionView) -> TsfPopupModel {
    let mode_badge = match view.mode {
        ImeMode::Direct => "DIRECT",
        ImeMode::Hiragana => "あ",
    };

    match view.phase {
        ImePhase::Empty => TsfPopupModel {
            visible: false,
            window_title: String::new(),
            header_text: String::new(),
            suspicious_badge: None,
            rows: Vec::new(),
            footer_hint: "",
        },
        ImePhase::Composing => {
            // In TSF, clean inline composition is already rendered by the host app;
            // show the popup during Composing when suspicious (DP cost > 0) or
            // when the user cycles the 3 DP candidates via Tab / Up / Down.
            let show_dp_popup =
                !view.showing_raw_romaji && (view.is_suspicious || view.selected_romaji_index > 0);
            if !show_dp_popup {
                return TsfPopupModel {
                    visible: false,
                    window_title: String::new(),
                    header_text: String::new(),
                    suspicious_badge: None,
                    rows: Vec::new(),
                    footer_hint: "",
                };
            }

            let suspicious_badge = if view.is_suspicious {
                Some(format!("[? 補正 cost={:.1}]", view.best_romaji_cost))
            } else {
                None
            };

            let mut rows: Vec<TsfCandidateRow> = view
                .romaji_candidates
                .iter()
                .enumerate()
                .map(|(i, c)| TsfCandidateRow {
                    number: i + 1,
                    text: c.hiragana.clone(),
                    badge: if c.cost > 0.0 {
                        Some(format!("cost={:.1}", c.cost))
                    } else {
                        None
                    },
                    selected: i == view.selected_romaji_index,
                })
                .collect();

            if let Some(ref eng) = view.composing_english_candidate {
                let eng_idx = view.romaji_candidates.len();
                rows.push(TsfCandidateRow {
                    number: eng_idx + 1,
                    text: eng.clone(),
                    badge: Some("[英字]".to_string()),
                    selected: view.selected_romaji_index == eng_idx,
                });
            }

            let summary: Vec<String> = rows
                .iter()
                .map(|r| format!("{}:{}", r.number, r.text))
                .collect();

            TsfPopupModel {
                visible: true,
                window_title: format!("Tsuzuri: {}", summary.join(" ")),
                header_text: format!("[{mode_badge}] {}", view.preedit_text()),
                suspicious_badge,
                rows,
                footer_hint: "Tab/↑↓:候補  Space:変換  Enter:確定  F10:英字",
            }
        }
        ImePhase::Converting => {
            let suspicious_badge = if view.is_suspicious {
                Some(format!("[? 補正 cost={:.1}]", view.best_romaji_cost))
            } else {
                None
            };

            let rows: Vec<TsfCandidateRow> = view
                .candidates
                .iter()
                .enumerate()
                .map(|(i, c)| {
                    let badge = c.annotation.as_deref().map(|ann| match ann {
                        "learned" => "[学習]".to_string(),
                        "english" => "[英字]".to_string(),
                        "dummy" => "[dummy]".to_string(),
                        other => format!("[{other}]"),
                    });
                    TsfCandidateRow {
                        number: i + 1,
                        text: c.text.clone(),
                        badge,
                        selected: i == view.selected_index,
                    }
                })
                .collect();

            let summary: Vec<String> = rows
                .iter()
                .map(|r| format!("{}:{}", r.number, r.text))
                .collect();

            TsfPopupModel {
                visible: true,
                window_title: format!("Tsuzuri: {}", summary.join(" ")),
                header_text: format!("[{mode_badge}] {}", view.hiragana),
                suspicious_badge,
                rows,
                footer_hint: "Space/Tab/↑↓:候補  Enter:確定  F10:英字  Esc:生ローマ字",
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use tsuzuri_core::{FixedDummyEngine, ImeSession, KeyCode, KeyEvent};

    #[test]
    fn tsf_popup_appears_on_space_convert_and_hides_on_commit_or_esc() {
        let mut session = ImeSession::new(Box::new(FixedDummyEngine::new()));

        // Typing clean "nihongo": inline TSF composition only -> popup stays hidden before Space!
        for ch in "nihongo".chars() {
            session.handle_key(KeyEvent::char(ch));
        }
        assert!(!build_tsf_popup_model(&session.view()).visible);

        // Pressing Space -> Converting: popup becomes visible with candidates in rows & title!
        session.handle_key(KeyEvent::key(KeyCode::Space));
        let m = build_tsf_popup_model(&session.view());
        assert!(m.visible);
        assert!(m.window_title.contains("日本語"));
        assert!(m.window_title.contains("にほんご"));
        assert!(m.rows[0].selected);

        // Down moves highlight to candidate 2 ("にほんご")
        session.handle_key(KeyEvent::key(KeyCode::Down));
        let m2 = build_tsf_popup_model(&session.view());
        assert!(m2.visible);
        assert!(m2.rows[1].selected);
        assert_eq!(m2.rows[1].text, "にほんご");

        // Enter commits -> Empty -> popup hides
        session.handle_key(KeyEvent::key(KeyCode::Enter));
        assert!(!build_tsf_popup_model(&session.view()).visible);
    }

    #[test]
    fn tsf_popup_shows_on_suspicious_typo_or_tab_and_clamps_in_screen() {
        let mut session = ImeSession::new(Box::new(FixedDummyEngine::new()));
        for ch in "nihongp".chars() {
            session.handle_key(KeyEvent::char(ch));
        }
        let m = build_tsf_popup_model(&session.view());
        assert!(m.visible);
        assert!(m.suspicious_badge.as_deref().unwrap().contains("[? 補正"));
        assert_eq!(m.rows.len(), 3);

        // Esc reverts to raw romaji -> hides candidate popup
        session.handle_key(KeyEvent::key(KeyCode::Escape));
        assert!(!build_tsf_popup_model(&session.view()).visible);

        let work = TsfScreenRect {
            left: 0,
            top: 0,
            right: 1280,
            bottom: 720,
        };
        let p = clamp_tsf_popup(1200, 680, 700, 340, 140, work);
        assert!(p.x + p.width <= work.right);
        assert!(p.y >= work.top && p.y + p.height <= work.bottom);

        // English word "google" shows [英字] in both Composing (4th row) and Converting (1st row)
        let mut eng = ImeSession::new(Box::new(FixedDummyEngine::new()));
        for ch in "google".chars() {
            eng.handle_key(KeyEvent::char(ch));
        }
        let mc = build_tsf_popup_model(&eng.view());
        assert!(mc.visible);
        assert_eq!(mc.rows.len(), 4);
        assert_eq!(mc.rows[3].text, "google");
        assert_eq!(mc.rows[3].badge.as_deref(), Some("[英字]"));

        eng.handle_key(KeyEvent::key(KeyCode::Space));
        let mv = build_tsf_popup_model(&eng.view());
        assert!(mv.visible);
        assert_eq!(mv.rows[0].text, "google");
        assert_eq!(mv.rows[0].badge.as_deref(), Some("[英字]"));
        assert!(mv.window_title.contains("google"));
    }
}
