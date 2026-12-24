//! OS-independent TSF bridge connecting `ITfKeyEventSink` / `ITfEditSession`
//! callbacks to `tsuzuri-core::ImeSession` and `tsuzuri-core::TextOutputSink`.
//!
//! Because this module has zero Win32 dependencies, the full TSF vertical slice
//! (`OnTestKeyDown` -> `OnKeyDown` -> `ITfEditSession` composition/commit ops)
//! is unit-tested natively on Linux (`cargo test -p tsuzuri-tsf`).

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

/// Translates Win32 virtual key codes received by `ITfKeyEventSink::OnTestKeyDown` /
/// `OnKeyDown` into platform-independent [`KeyEvent`]s.
pub fn translate_tsf_vk(vk: u16, modifiers: Modifiers) -> Option<KeyEvent> {
    // Win32 VK constants (defined as literals so this function compiles & tests on Linux).
    const VK_BACK: u16 = 0x08;
    const VK_TAB: u16 = 0x09;
    const VK_RETURN: u16 = 0x0D;
    const VK_ESCAPE: u16 = 0x1B;
    const VK_CONVERT: u16 = 0x1C;
    const VK_NONCONVERT: u16 = 0x1D;
    const VK_SPACE: u16 = 0x20;
    const VK_LEFT: u16 = 0x25;
    const VK_UP: u16 = 0x26;
    const VK_RIGHT: u16 = 0x27;
    const VK_DOWN: u16 = 0x28;
    const VK_OEM_MINUS: u16 = 0xBD;
    const VK_OEM_COMMA: u16 = 0xBC;
    const VK_OEM_PERIOD: u16 = 0xBE;
    const VK_OEM_2: u16 = 0xBF;
    const VK_OEM_3: u16 = 0xC0;
    const VK_OEM_4: u16 = 0xDB;
    const VK_OEM_6: u16 = 0xDD;
    const VK_OEM_7: u16 = 0xDE;
    const VK_OEM_AUTO: u16 = 0xF3;
    const VK_OEM_ENLW: u16 = 0xF4;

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
        0x41..=0x5A => {
            let base = (vk as u8) as char;
            let ch = if modifiers.shift {
                base
            } else {
                base.to_ascii_lowercase()
            };
            KeyCode::Char(ch)
        }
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
        if (event.modifiers.ctrl || event.modifiers.alt) && self.session.phase() == ImePhase::Empty
        {
            return false;
        }
        match self.session.phase() {
            ImePhase::Empty => matches!(event.code, KeyCode::Char(ch) if ch.is_ascii_graphic()),
            ImePhase::Composing | ImePhase::Converting => true,
        }
    }

    /// Processes a key event for `ITfKeyEventSink::OnKeyDown`, returning `(eaten, edit_ops)`.
    pub fn process_key(&mut self, event: KeyEvent) -> Result<(bool, Vec<TsfEditOp>), FrontendError> {
        let mut collector = TsfEditCollector::default();
        let eaten = dispatch_key_event(&mut self.session, &mut collector, event)?;
        Ok((eaten, collector.ops))
    }

    /// Called from `ITfCompositionSink::OnCompositionTerminated`.
    pub fn on_composition_terminated(&mut self) {
        self.session.reset_composition();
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
}
