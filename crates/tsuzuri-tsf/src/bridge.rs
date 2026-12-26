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

/// Platform-independent representation of a Win32 `ToUnicodeEx` result for TSF key translation.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum TsfToUnicodeOutcome {
    None,
    DeadKey,
    Chars(String),
}

impl TsfToUnicodeOutcome {
    pub fn from_raw(ret: i32, buf: &[u16]) -> Self {
        if ret < 0 {
            Self::DeadKey
        } else if ret == 0 {
            Self::None
        } else {
            let len = (ret as usize).min(buf.len());
            Self::Chars(String::from_utf16_lossy(&buf[..len]))
        }
    }
}

/// Builds a 256-byte `lpKeyState` buffer for `ToUnicodeEx` from explicit modifier & CapsLock flags.
pub fn build_tsf_key_state(modifiers: Modifiers, caps_lock_on: bool) -> [u8; 256] {
    const VK_SHIFT: usize = 0x10;
    const VK_CONTROL: usize = 0x11;
    const VK_MENU: usize = 0x12;
    const VK_CAPITAL: usize = 0x14;
    const VK_LSHIFT: usize = 0xA0;
    const VK_LCONTROL: usize = 0xA2;
    const VK_LMENU: usize = 0xA4;

    let mut state = [0u8; 256];
    if modifiers.shift {
        state[VK_SHIFT] = 0x80;
        state[VK_LSHIFT] = 0x80;
    }
    if modifiers.ctrl {
        state[VK_CONTROL] = 0x80;
        state[VK_LCONTROL] = 0x80;
    }
    if modifiers.alt {
        state[VK_MENU] = 0x80;
        state[VK_LMENU] = 0x80;
    }
    if caps_lock_on {
        state[VK_CAPITAL] = 0x01;
    }
    state
}

/// Translates Win32 virtual key codes received by `ITfKeyEventSink::OnTestKeyDown` /
/// `OnKeyDown` into platform-independent [`KeyEvent`]s using an injectable `ToUnicodeEx`
/// character resolver so US and JIS layouts are followed accurately.
pub fn translate_tsf_vk_with_resolver<F>(
    vk: u16,
    scan_code: u32,
    modifiers: Modifiers,
    resolve_unicode: F,
) -> Option<KeyEvent>
where
    F: FnOnce(u16, u32, Modifiers) -> TsfToUnicodeOutcome,
{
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
    const VK_OEM_3: u16 = 0xC0;
    const VK_OEM_AUTO: u16 = 0xF3;
    const VK_OEM_ENLW: u16 = 0xF4;

    if vk == VK_OEM_AUTO || vk == VK_OEM_ENLW {
        return Some(KeyEvent::with_modifiers(KeyCode::ToggleIme, modifiers));
    }
    if vk == VK_SPACE && modifiers.ctrl && !modifiers.alt {
        return Some(KeyEvent::with_modifiers(KeyCode::ToggleIme, modifiers));
    }
    if vk == VK_OEM_3 && modifiers.alt && !modifiers.ctrl {
        return Some(KeyEvent::with_modifiers(KeyCode::ToggleIme, modifiers));
    }

    let special = match vk {
        VK_RETURN => Some(KeyCode::Enter),
        VK_SPACE => Some(KeyCode::Space),
        VK_BACK => Some(KeyCode::Backspace),
        VK_ESCAPE => Some(KeyCode::Escape),
        VK_TAB => Some(KeyCode::Tab),
        VK_UP => Some(KeyCode::Up),
        VK_DOWN => Some(KeyCode::Down),
        VK_LEFT => Some(KeyCode::Left),
        VK_RIGHT => Some(KeyCode::Right),
        VK_CONVERT => Some(KeyCode::Convert),
        VK_NONCONVERT => Some(KeyCode::NonConvert),
        _ => None,
    };
    if let Some(code) = special {
        return Some(KeyEvent::with_modifiers(code, modifiers));
    }

    if modifiers.ctrl || modifiers.alt {
        return None;
    }

    match resolve_unicode(vk, scan_code, modifiers) {
        TsfToUnicodeOutcome::Chars(s) => {
            let first = s.chars().next()?;
            let ch = if first == '\u{00A5}' { '\\' } else { first };
            if ch.is_ascii_graphic() {
                Some(KeyEvent::with_modifiers(KeyCode::Char(ch), modifiers))
            } else {
                None
            }
        }
        TsfToUnicodeOutcome::None | TsfToUnicodeOutcome::DeadKey => None,
    }
}

/// Fallback static VK translator kept for layout-agnostic unit tests.
pub fn translate_tsf_vk(vk: u16, modifiers: Modifiers) -> Option<KeyEvent> {
    translate_tsf_vk_with_resolver(vk, 0, modifiers, |vk, _, m| {
        const VK_OEM_MINUS: u16 = 0xBD;
        const VK_OEM_COMMA: u16 = 0xBC;
        const VK_OEM_PERIOD: u16 = 0xBE;
        const VK_OEM_2: u16 = 0xBF;
        const VK_OEM_4: u16 = 0xDB;
        const VK_OEM_6: u16 = 0xDD;
        const VK_OEM_7: u16 = 0xDE;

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
}
