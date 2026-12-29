//! OS-independent TSF bridge connecting `ITfKeyEventSink` / `ITfEditSession`
//! callbacks to `tsuzuri-core::ImeSession` and `tsuzuri-core::TextOutputSink`.
//!
//! Because this module has zero Win32 dependencies, the full TSF vertical slice
//! (`OnTestKeyDown` -> `OnKeyDown` -> `ITfEditSession` composition/commit ops)
//! is unit-tested natively on Linux (`cargo test -p tsuzuri-tsf`).

use tsuzuri_core::key_layout::{
    build_key_state_for_tounicode, translate_vk_with_resolver, ToUnicodeOutcome, VK_OEM_2,
    VK_OEM_4, VK_OEM_6, VK_OEM_7, VK_OEM_COMMA, VK_OEM_MINUS, VK_OEM_PERIOD,
};
use tsuzuri_core::{
    build_engine, build_learning_dictionary, dispatch_key_event, CompositionView, FrontendError,
    ImeMode, ImePhase, ImeSession, KeyCode, KeyEvent, Modifiers, TextOutputSink, TsuzuriConfig,
};

/// Recorded edit operations produced by one TSF `OnKeyDown` dispatch, ready to be
/// applied atomically inside `ITfEditSession::DoEditSession`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum TsfEditOp {
    /// Insert / replace the active composition range with inline preedit text.
    SetComposition(String),
    /// Replace the composition (or insert at selection) with final text and end composition.
    CommitText(String),
    /// Clear and terminate any active composition.
    ClearComposition,
}

/// Sink implementing [`tsuzuri_core::TextOutputSink`] by collecting [`TsfEditOp`]s
/// for execution inside an `ITfEditSession`.
#[derive(Debug, Default)]
pub struct TsfEditCollector {
    pub ops: Vec<TsfEditOp>,
}

impl TextOutputSink for TsfEditCollector {
    fn commit_text(&mut self, text: &str) -> Result<(), FrontendError> {
        self.ops.push(TsfEditOp::CommitText(text.to_string()));
        Ok(())
    }

    fn update_composition(&mut self, view: &CompositionView) -> Result<(), FrontendError> {
        self.ops
            .push(TsfEditOp::SetComposition(view.preedit_text()));
        Ok(())
    }

    fn clear_composition(&mut self) -> Result<(), FrontendError> {
        self.ops.push(TsfEditOp::ClearComposition);
        Ok(())
    }
}

/// Re-export of the shared [`tsuzuri_core::key_layout::ToUnicodeOutcome`] type.
pub type TsfToUnicodeOutcome = ToUnicodeOutcome;

/// Builds a 256-byte `lpKeyState` buffer for `ToUnicodeEx` via the shared core helper.
pub fn build_tsf_key_state(modifiers: Modifiers, caps_lock_on: bool) -> [u8; 256] {
    build_key_state_for_tounicode(modifiers, caps_lock_on)
}

/// Translates Win32 virtual key codes received by `ITfKeyEventSink::OnTestKeyDown` /
/// `OnKeyDown` into platform-independent [`KeyEvent`]s using the shared `tsuzuri-core`
/// layout translator so `tsuzuri-win` and `tsuzuri-tsf` behave identically.
pub fn translate_tsf_vk_with_resolver<F>(
    vk: u16,
    scan_code: u32,
    modifiers: Modifiers,
    resolve_unicode: F,
) -> Option<KeyEvent>
where
    F: FnOnce(u16, u32, Modifiers) -> TsfToUnicodeOutcome,
{
    translate_vk_with_resolver(vk, scan_code, modifiers, resolve_unicode)
}

/// Fallback static VK translator kept for layout-agnostic unit tests.
pub fn translate_tsf_vk(vk: u16, modifiers: Modifiers) -> Option<KeyEvent> {
    translate_tsf_vk_with_resolver(vk, 0, modifiers, |vk, _, m| {
        let ch = match vk {
            0x41..=0x5A => {
                let base = (vk as u8) as char;
                if m.shift {
                    base
                } else {
                    base.to_ascii_lowercase()
                }
            }
            0x30..=0x39 => {
                if m.shift {
                    match vk {
                        0x31 => '!',
                        _ => return TsfToUnicodeOutcome::None,
                    }
                } else {
                    (vk as u8) as char
                }
            }
            VK_OEM_MINUS => '-',
            VK_OEM_COMMA => ',',
            VK_OEM_PERIOD => '.',
            VK_OEM_2 => {
                if m.shift {
                    '?'
                } else {
                    '/'
                }
            }
            VK_OEM_4 => '[',
            VK_OEM_6 => ']',
            VK_OEM_7 => '\'',
            _ => return TsfToUnicodeOutcome::None,
        };
        TsfToUnicodeOutcome::Chars(ch.to_string())
    })
}

/// Core TIP state shared by the COM `TsuzuriTextService` object.
pub struct TsfTipCore {
    session: ImeSession,
}

impl TsfTipCore {
    pub fn new(session: ImeSession) -> Self {
        Self { session }
    }

    /// Initializes a TIP core from `TsuzuriConfig::load(None)` (reusing `tsuzuri-core`
    /// engine & learning dictionary wiring without any hardcoded endpoint/model).
    pub fn from_default_config() -> Self {
        let cfg = TsuzuriConfig::load(None).unwrap_or_default();
        let engine = build_engine(&cfg);
        let learning = build_learning_dictionary(&cfg);
        let session = ImeSession::new(engine)
            .with_enter_behavior(cfg.input.enter_behavior)
            .with_max_candidates(cfg.input.max_candidates)
            .with_english_candidates(cfg.input.english_candidates)
            .with_use_left_context(cfg.engine.use_left_context)
            .with_learning_dictionary(learning);
        Self { session }
    }

    pub fn session(&self) -> &ImeSession {
        &self.session
    }

    /// Non-mutating predicate for `ITfKeyEventSink::OnTestKeyDown`.
    /// Returns `true` iff `process_key` will consume this key event.
    pub fn will_eat_key(&self, event: KeyEvent) -> bool {
        if event.code == KeyCode::ToggleIme {
            return true;
        }
        if self.session.mode() == ImeMode::Direct {
            return false;
        }
        if event.modifiers.ctrl || event.modifiers.alt {
            return false;
        }
        if matches!(
            event.code,
            KeyCode::Left
                | KeyCode::Right
                | KeyCode::Home
                | KeyCode::End
                | KeyCode::PageUp
                | KeyCode::PageDown
                | KeyCode::Delete
        ) {
            return false;
        }
        match self.session.phase() {
            ImePhase::Empty => matches!(event.code, KeyCode::Char(ch) if ch.is_ascii_graphic()),
            ImePhase::Composing | ImePhase::Converting => true,
        }
    }

    /// Returns `true` iff `event` is about to trigger conversion while `use_left_context`
    /// is explicitly enabled, so the TSF layer should query live preceding text from
    /// `ITfContext` right before calling [`Self::process_key_with_live_context`].
    pub fn needs_live_left_context(&self, event: KeyEvent) -> bool {
        self.session.use_left_context()
            && self.session.mode() == ImeMode::Hiragana
            && self.session.phase() == ImePhase::Composing
            && !event.modifiers.shift
            && !event.modifiers.ctrl
            && !event.modifiers.alt
            && matches!(event.code, KeyCode::Enter | KeyCode::Space | KeyCode::Convert)
    }

    /// Processes a key event for `ITfKeyEventSink::OnKeyDown`, returning `(eaten, edit_ops)`.
    pub fn process_key(&mut self, event: KeyEvent) -> Result<(bool, Vec<TsfEditOp>), FrontendError> {
        self.process_key_with_live_context(event, None)
    }

    /// Processes a key event using optional live preceding form text (read directly from
    /// TSF `ITfContext` before the caret when `engine.use_left_context = true`).
    pub fn process_key_with_live_context(
        &mut self,
        event: KeyEvent,
        live_left_context: Option<&str>,
    ) -> Result<(bool, Vec<TsfEditOp>), FrontendError> {
        self.session.set_live_left_context(live_left_context);
        let mut collector = TsfEditCollector::default();
        let eaten = dispatch_key_event(&mut self.session, &mut collector, event)?;
        Ok((eaten, collector.ops))
    }

    /// Called from `ITfCompositionSink::OnCompositionTerminated`.
    pub fn on_composition_terminated(&mut self) {
        self.session.reset_composition();
    }

    /// Called when focus leaves the active window/thread (`ITfKeyEventSink::OnSetFocus(FALSE)`).
    /// Discards uncommitted composition AND clears `left_context` so text from a previous
    /// form never leaks into the next input field.
    pub fn on_focus_lost(&mut self) -> bool {
        self.session.reset_for_focus_change()
    }

    /// Called when the active `ITfContext` changes within the same thread (e.g. moving
    /// between two text controls in the same window or browser tab).
    pub fn on_context_changed(&mut self) -> bool {
        self.session.reset_for_focus_change()
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use tsuzuri_core::FixedDummyEngine;

    #[test]
    fn tsf_vertical_slice_test_key_down_compose_and_commit() {
        let session = ImeSession::new(Box::new(FixedDummyEngine::new()));
        let mut tip = TsfTipCore::new(session);

        // Enter on Empty is NOT eaten by TSF.
        let enter = translate_tsf_vk(0x0D, Modifiers::none()).unwrap();
        assert!(!tip.will_eat_key(enter));

        // Typing "nihongo" via Win32 VK codes (0x4E, 0x49, 0x48, 0x4F, 0x4E, 0x47, 0x4F)
        let vks = [0x4Eu16, 0x49, 0x48, 0x4F, 0x4E, 0x47, 0x4F];
        let mut last_preedit = String::new();
        for vk in vks {
            let ev = translate_tsf_vk(vk, Modifiers::none()).unwrap();
            assert!(tip.will_eat_key(ev));
            let (eaten, ops) = tip.process_key(ev).unwrap();
            assert!(eaten);
            if let Some(TsfEditOp::SetComposition(text)) = ops.last() {
                last_preedit = text.clone();
            }
        }
        assert_eq!(last_preedit, "にほんご");

        // Enter while composing IS eaten, converts, commits "日本語", and clears composition.
        assert!(tip.will_eat_key(enter));
        let (eaten, ops) = tip.process_key(enter).unwrap();
        assert!(eaten);
        assert_eq!(
            ops,
            vec![
                TsfEditOp::CommitText("日本語".to_string()),
                TsfEditOp::ClearComposition
            ]
        );
    }

    #[test]
    fn tsf_direct_mode_passes_through_and_composition_termination_resets() {
        let session = ImeSession::new(Box::new(FixedDummyEngine::new()));
        let mut tip = TsfTipCore::new(session);

        // Toggle into Direct via Ctrl+Space
        let toggle = translate_tsf_vk(0x20, Modifiers::ctrl()).unwrap();
        assert!(tip.will_eat_key(toggle));
        let (eaten, _) = tip.process_key(toggle).unwrap();
        assert!(eaten);
        assert_eq!(tip.session().mode(), ImeMode::Direct);

        // 'a' in Direct mode is NOT eaten
        let key_a = translate_tsf_vk(0x41, Modifiers::none()).unwrap();
        assert!(!tip.will_eat_key(key_a));

        // Toggle back to Hiragana, start composing, then simulate external composition termination
        let _ = tip.process_key(toggle).unwrap();
        let _ = tip.process_key(key_a).unwrap();
        assert_eq!(tip.session().phase(), ImePhase::Composing);

        tip.on_composition_terminated();
        assert_eq!(tip.session().phase(), ImePhase::Empty);
    }

    #[test]
    fn tsf_layout_resolver_handles_jis_symbols_without_hardcoding() {
        let ev_at =
            translate_tsf_vk_with_resolver(0xC0, 0x1A, Modifiers::none(), |_, _, _| {
                TsfToUnicodeOutcome::Chars("@".to_string())
            })
            .unwrap();
        assert_eq!(ev_at.code, KeyCode::Char('@'));

        let ev_underscore =
            translate_tsf_vk_with_resolver(0xE2, 0x73, Modifiers::shift(), |_, _, _| {
                TsfToUnicodeOutcome::Chars("_".to_string())
            })
            .unwrap();
        assert_eq!(ev_underscore.code, KeyCode::Char('_'));
    }

    #[test]
    fn tsf_converting_backspace_deletes_one_kana_and_post_commit_backspace_passes_through() {
        let session = ImeSession::new(Box::new(FixedDummyEngine::new()));
        let mut tip = TsfTipCore::new(session);

        // Type "nihongo"
        for vk in [0x4Eu16, 0x49, 0x48, 0x4F, 0x4E, 0x47, 0x4F] {
            let ev = translate_tsf_vk(vk, Modifiers::none()).unwrap();
            let (eaten, _) = tip.process_key(ev).unwrap();
            assert!(eaten);
        }
        // Space -> Converting ("日本語")
        let space = translate_tsf_vk(0x20, Modifiers::none()).unwrap();
        let (eaten, ops) = tip.process_key(space).unwrap();
        assert!(eaten);
        assert_eq!(tip.session().phase(), ImePhase::Converting);
        assert_eq!(ops, vec![TsfEditOp::SetComposition("日本語".to_string())]);

        // Backspace in Converting -> deletes 1 kana ("ご") -> Composing ("にほん")
        let bs = translate_tsf_vk(0x08, Modifiers::none()).unwrap();
        assert!(tip.will_eat_key(bs));
        let (eaten, ops) = tip.process_key(bs).unwrap();
        assert!(eaten);
        assert_eq!(tip.session().phase(), ImePhase::Composing);
        assert_eq!(ops, vec![TsfEditOp::SetComposition("にほん".to_string())]);

        // Shift+Enter -> commits hiragana "にほん"
        let shift_enter = translate_tsf_vk(0x0D, Modifiers::shift()).unwrap();
        let (eaten, ops) = tip.process_key(shift_enter).unwrap();
        assert!(eaten);
        assert_eq!(
            ops,
            vec![
                TsfEditOp::CommitText("にほん".to_string()),
                TsfEditOp::ClearComposition,
            ]
        );
        assert_eq!(tip.session().phase(), ImePhase::Empty);

        // Post-commit Backspace on Empty MUST pass through to the host app.
        assert!(!tip.will_eat_key(bs));
        let (eaten, ops) = tip.process_key(bs).unwrap();
        assert!(!eaten);
        assert!(ops.is_empty());
    }

    #[test]
    fn tsf_focus_lost_and_context_change_discard_composition_and_left_context() {
        let session = ImeSession::new(Box::new(FixedDummyEngine::new()))
            .with_use_left_context(true);
        let mut tip = TsfTipCore::new(session);

        // Commit "日本語" -> TSF never accumulates internal left_context across commits.
        for vk in [0x4Eu16, 0x49, 0x48, 0x4F, 0x4E, 0x47, 0x4F, 0x0D] {
            let ev = translate_tsf_vk(vk, Modifiers::none()).unwrap();
            let _ = tip.process_key(ev).unwrap();
        }
        assert!(tip.session().left_context().is_empty());

        // Start composing "にほん" in field A.
        for vk in [0x4Eu16, 0x49, 0x48, 0x4F, 0x4E] {
            let ev = translate_tsf_vk(vk, Modifiers::none()).unwrap();
            let _ = tip.process_key(ev).unwrap();
        }
        assert_eq!(tip.session().phase(), ImePhase::Composing);

        // Focus leaves window -> uncommitted composition & transient context cleared.
        assert!(tip.on_focus_lost());
        assert_eq!(tip.session().phase(), ImePhase::Empty);
        assert!(tip.session().left_context().is_empty());

        // Start composing again, then simulate switching ITfContext inside same thread.
        let key_a = translate_tsf_vk(0x41, Modifiers::none()).unwrap();
        let _ = tip.process_key(key_a).unwrap();
        assert_eq!(tip.session().phase(), ImePhase::Composing);
        assert!(tip.on_context_changed());
        assert_eq!(tip.session().phase(), ImePhase::Empty);
    }

    #[test]
    fn tsf_live_form_context_is_used_only_when_enabled_and_never_cached() {
        use std::sync::{Arc, Mutex};
        use tsuzuri_core::{ConversionEngine, ConversionError, ConversionRequest, ConversionResult};

        struct CaptureLeftContext(Arc<Mutex<Vec<String>>>);
        impl ConversionEngine for CaptureLeftContext {
            fn name(&self) -> &str {
                "CaptureLeftContext"
            }
            fn convert(
                &self,
                req: &ConversionRequest,
            ) -> Result<ConversionResult, ConversionError> {
                self.0.lock().unwrap().push(req.left_context.clone());
                FixedDummyEngine::new().convert(req)
            }
        }

        // 1. Default (use_left_context = false): needs_live_left_context is false and
        //    ConversionRequest.left_context is always empty even if form text is supplied.
        let captured_default = Arc::new(Mutex::new(Vec::new()));
        let mut tip_default = TsfTipCore::new(ImeSession::new(Box::new(CaptureLeftContext(
            Arc::clone(&captured_default),
        ))));
        for vk in [0x4Eu16, 0x49, 0x48, 0x4F, 0x4E, 0x47, 0x4F] {
            let ev = translate_tsf_vk(vk, Modifiers::none()).unwrap();
            let _ = tip_default.process_key(ev).unwrap();
        }
        let enter = translate_tsf_vk(0x0D, Modifiers::none()).unwrap();
        assert!(!tip_default.needs_live_left_context(enter));
        let _ = tip_default
            .process_key_with_live_context(enter, Some("前の文"))
            .unwrap();
        assert_eq!(*captured_default.lock().unwrap(), vec![String::new()]);

        // 2. Enabled (use_left_context = true): live form text from ITfContext is passed
        //    on Enter/Space, while an empty form (e.g. after Delete or field switch) sends "".
        let captured_enabled = Arc::new(Mutex::new(Vec::new()));
        let mut tip_enabled = TsfTipCore::new(
            ImeSession::new(Box::new(CaptureLeftContext(Arc::clone(&captured_enabled))))
                .with_use_left_context(true),
        );

        // Form currently holds "1行目\n今日は" before the caret
        for vk in [0x4Eu16, 0x49, 0x48, 0x4F, 0x4E, 0x47, 0x4F] {
            let ev = translate_tsf_vk(vk, Modifiers::none()).unwrap();
            let _ = tip_enabled.process_key(ev).unwrap();
        }
        assert!(tip_enabled.needs_live_left_context(enter));
        let _ = tip_enabled
            .process_key_with_live_context(enter, Some("1行目\n今日は"))
            .unwrap();

        // Next conversion in an empty form (user cleared text or switched fields) -> ""
        for vk in [0x54u16, 0x53, 0x55, 0x44, 0x55, 0x52, 0x49] {
            let ev = translate_tsf_vk(vk, Modifiers::none()).unwrap();
            let _ = tip_enabled.process_key(ev).unwrap();
        }
        let _ = tip_enabled
            .process_key_with_live_context(enter, Some(""))
            .unwrap();

        assert_eq!(
            *captured_enabled.lock().unwrap(),
            vec!["今日は".to_string(), String::new()]
        );
    }

    #[test]
    fn tsf_navigation_and_delete_discard_composition_and_do_not_eat_key() {
        let session = ImeSession::new(Box::new(FixedDummyEngine::new()));
        let mut tip = TsfTipCore::new(session);

        // Compose "nihon"
        for vk in [0x4Eu16, 0x49, 0x48, 0x4F, 0x4E] {
            let ev = translate_tsf_vk(vk, Modifiers::none()).unwrap();
            assert!(tip.will_eat_key(ev));
            let _ = tip.process_key(ev).unwrap();
        }
        assert_eq!(tip.session().phase(), ImePhase::Composing);

        // Delete / Left / Home while composing are NOT eaten, and process_key clears composition.
        for vk in [0x2Eu16, 0x25, 0x24] {
            let ev = translate_tsf_vk(vk, Modifiers::none()).unwrap();
            assert!(!tip.will_eat_key(ev));
        }
        let del = translate_tsf_vk(0x2E, Modifiers::none()).unwrap();
        let (eaten, ops) = tip.process_key(del).unwrap();
        assert!(!eaten);
        assert_eq!(ops, vec![TsfEditOp::ClearComposition]);
        assert_eq!(tip.session().phase(), ImePhase::Empty);
    }

    #[test]
    fn tsf_english_word_candidates_f10_and_mixed_japanese_flow() {
        let session = ImeSession::new(Box::new(FixedDummyEngine::new()));
        let mut tip = TsfTipCore::new(session);

        // F10 when empty is NOT eaten
        let f10 = translate_tsf_vk(0x79, Modifiers::none()).unwrap();
        assert!(!tip.will_eat_key(f10));

        // Type "google" -> Space -> Enter commits "google"
        for vk in [0x47u16, 0x4F, 0x4F, 0x47, 0x4C, 0x45] {
            let ev = translate_tsf_vk(vk, Modifiers::none()).unwrap();
            assert!(tip.will_eat_key(ev));
            let _ = tip.process_key(ev).unwrap();
        }
        let space = translate_tsf_vk(0x20, Modifiers::none()).unwrap();
        let (eaten, ops) = tip.process_key(space).unwrap();
        assert!(eaten);
        assert_eq!(ops, vec![TsfEditOp::SetComposition("google".to_string())]);

        let enter = translate_tsf_vk(0x0D, Modifiers::none()).unwrap();
        let (eaten, ops) = tip.process_key(enter).unwrap();
        assert!(eaten);
        assert_eq!(
            ops,
            vec![
                TsfEditOp::CommitText("google".to_string()),
                TsfEditOp::ClearComposition,
            ]
        );

        // Immediately continue typing Japanese "nihongo" + Enter -> "日本語"
        for vk in [0x4Eu16, 0x49, 0x48, 0x4F, 0x4E, 0x47, 0x4F] {
            let ev = translate_tsf_vk(vk, Modifiers::none()).unwrap();
            let _ = tip.process_key(ev).unwrap();
        }
        let (_, ops) = tip.process_key(enter).unwrap();
        assert_eq!(
            ops,
            vec![
                TsfEditOp::CommitText("日本語".to_string()),
                TsfEditOp::ClearComposition,
            ]
        );

        // Type unknown ASCII "fogrex" + F10 -> commits "fogrex" directly
        for vk in [0x46u16, 0x4F, 0x47, 0x52, 0x45, 0x58] {
            let ev = translate_tsf_vk(vk, Modifiers::none()).unwrap();
            let _ = tip.process_key(ev).unwrap();
        }
        assert!(tip.will_eat_key(f10));
        let (eaten, ops) = tip.process_key(f10).unwrap();
        assert!(eaten);
        assert_eq!(
            ops,
            vec![
                TsfEditOp::CommitText("fogrex".to_string()),
                TsfEditOp::ClearComposition,
            ]
        );
    }
}
