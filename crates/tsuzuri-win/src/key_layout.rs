//! Layout-aware Win32 virtual key -> [`tsuzuri_core::KeyEvent`] translation.
//!
//! Re-exports the shared implementation from [`tsuzuri_core::key_layout`] so that
//! `tsuzuri-win` (`WH_KEYBOARD_LL`) and `tsuzuri-tsf` (`ITfKeyEventSink`) share
//! identical `ToUnicodeEx` key translation semantics.

pub use tsuzuri_core::key_layout::*;

#[cfg(test)]
mod tests {
    use super::*;
    use tsuzuri_core::{FixedDummyEngine, ImeAction, ImeSession, KeyCode, Modifiers};

    fn mock_jis_tounicode(vk: u16, _scan: u32, m: Modifiers) -> ToUnicodeOutcome {
        let ch = match (vk, m.shift) {
            (0x41..=0x5A, false) => ((vk as u8) as char).to_ascii_lowercase(),
            (0x41..=0x5A, true) => (vk as u8) as char,
            (0x30, false) => '0',
            (0x31, false) => '1',
            (0x31, true) => '!',
            (0x32, false) => '2',
            (0x32, true) => '"',
            (0x33, false) => '3',
            (0x33, true) => '#',
            (0x34, false) => '4',
            (0x34, true) => '$',
            (0x35, false) => '5',
            (0x35, true) => '%',
            (0x36, false) => '6',
            (0x36, true) => '&',
            (0x37, false) => '7',
            (0x37, true) => '\'',
            (0x38, false) => '8',
            (0x38, true) => '(',
            (0x39, false) => '9',
            (0x39, true) => ')',
            (VK_OEM_MINUS, false) => '-',
            (VK_OEM_MINUS, true) => '=',
            (VK_OEM_7, false) => '^',
            (VK_OEM_7, true) => '~',
            (VK_OEM_5, false) => '\\',
            (VK_OEM_5, true) => '|',
            (VK_OEM_3, false) => '@',
            (VK_OEM_3, true) => '`',
            (VK_OEM_4, false) => '[',
            (VK_OEM_4, true) => '{',
            (VK_OEM_PLUS, false) => ';',
            (VK_OEM_PLUS, true) => '+',
            (VK_OEM_1, false) => ':',
            (VK_OEM_1, true) => '*',
            (VK_OEM_6, false) => ']',
            (VK_OEM_6, true) => '}',
            (VK_OEM_COMMA, false) => ',',
            (VK_OEM_COMMA, true) => '<',
            (VK_OEM_PERIOD, false) => '.',
            (VK_OEM_PERIOD, true) => '>',
            (VK_OEM_2, false) => '/',
            (VK_OEM_2, true) => '?',
            (VK_OEM_102, false) => '\\',
            (VK_OEM_102, true) => '_',
            _ => return ToUnicodeOutcome::None,
        };
        ToUnicodeOutcome::Chars(ch.to_string())
    }

    fn mock_us_tounicode(vk: u16, _scan: u32, m: Modifiers) -> ToUnicodeOutcome {
        let ch = match (vk, m.shift) {
            (0x41..=0x5A, false) => ((vk as u8) as char).to_ascii_lowercase(),
            (0x41..=0x5A, true) => (vk as u8) as char,
            (0x32, true) => '@',
            (0x36, true) => '^',
            (VK_OEM_MINUS, false) => '-',
            (VK_OEM_MINUS, true) => '_',
            (VK_OEM_PLUS, false) => '=',
            (VK_OEM_PLUS, true) => '+',
            (VK_OEM_4, false) => '[',
            (VK_OEM_4, true) => '{',
            (VK_OEM_6, false) => ']',
            (VK_OEM_6, true) => '}',
            (VK_OEM_5, false) => '\\',
            (VK_OEM_5, true) => '|',
            (VK_OEM_1, false) => ';',
            (VK_OEM_1, true) => ':',
            (VK_OEM_7, false) => '\'',
            (VK_OEM_7, true) => '"',
            (VK_OEM_3, false) => '`',
            (VK_OEM_3, true) => '~',
            _ => return ToUnicodeOutcome::None,
        };
        ToUnicodeOutcome::Chars(ch.to_string())
    }

    #[test]
    fn jis_layout_translates_all_required_symbols_and_romaji() {
        let jis_cases = [
            (VK_OEM_102, Modifiers::shift(), '_'),
            (VK_OEM_3, Modifiers::none(), '@'),
            (VK_OEM_4, Modifiers::none(), '['),
            (VK_OEM_6, Modifiers::none(), ']'),
            (VK_OEM_1, Modifiers::none(), ':'),
            (VK_OEM_PLUS, Modifiers::none(), ';'),
            (VK_OEM_MINUS, Modifiers::none(), '-'),
            (VK_OEM_7, Modifiers::none(), '^'),
            (VK_OEM_5, Modifiers::none(), '\\'),
            (VK_OEM_102, Modifiers::none(), '\\'),
            (VK_OEM_MINUS, Modifiers::shift(), '='),
            (VK_OEM_7, Modifiers::shift(), '~'),
            (VK_OEM_PLUS, Modifiers::shift(), '+'),
            (VK_OEM_1, Modifiers::shift(), '*'),
            (VK_OEM_4, Modifiers::shift(), '{'),
            (VK_OEM_6, Modifiers::shift(), '}'),
            (VK_OEM_5, Modifiers::shift(), '|'),
            (VK_OEM_3, Modifiers::shift(), '`'),
            (0x37, Modifiers::shift(), '\''),
            (0x32, Modifiers::shift(), '"'),
            (0x38, Modifiers::shift(), '('),
            (0x39, Modifiers::shift(), ')'),
            (0x4E, Modifiers::none(), 'n'),
            (0x41, Modifiers::shift(), 'A'),
        ];

        for (vk, mods, expected) in jis_cases {
            let ev = translate_vk_with_resolver(vk, 0, mods, mock_jis_tounicode)
                .unwrap_or_else(|| panic!("JIS vk=0x{vk:02X} shift={} returned None", mods.shift));
            assert_eq!(ev.code, KeyCode::Char(expected), "JIS vk=0x{vk:02X}");
        }
    }

    #[test]
    fn us_and_jis_diverge_correctly_on_same_vk_codes() {
        assert_eq!(
            translate_vk_with_resolver(VK_OEM_3, 0, Modifiers::none(), mock_jis_tounicode)
                .unwrap()
                .code,
            KeyCode::Char('@')
        );
        assert_eq!(
            translate_vk_with_resolver(VK_OEM_3, 0, Modifiers::none(), mock_us_tounicode)
                .unwrap()
                .code,
            KeyCode::Char('`')
        );
        assert_eq!(
            translate_vk_with_resolver(VK_OEM_MINUS, 0, Modifiers::shift(), mock_jis_tounicode)
                .unwrap()
                .code,
            KeyCode::Char('=')
        );
        assert_eq!(
            translate_vk_with_resolver(VK_OEM_MINUS, 0, Modifiers::shift(), mock_us_tounicode)
                .unwrap()
                .code,
            KeyCode::Char('_')
        );
    }

    #[test]
    fn jis_symbols_flow_cleanly_through_ime_session_end_to_end() {
        let mut session = ImeSession::new(Box::new(FixedDummyEngine::new()));
        let seq = [
            (VK_OEM_102, Modifiers::shift()),
            (VK_OEM_3, Modifiers::none()),
            (VK_OEM_4, Modifiers::none()),
            (VK_OEM_6, Modifiers::none()),
            (VK_OEM_1, Modifiers::none()),
            (VK_OEM_PLUS, Modifiers::none()),
            (VK_OEM_MINUS, Modifiers::none()),
            (VK_OEM_7, Modifiers::none()),
            (VK_OEM_5, Modifiers::none()),
        ];
        for (vk, mods) in seq {
            let ev = translate_vk_with_resolver(vk, 0, mods, mock_jis_tounicode).unwrap();
            let _ = session.handle_key(ev);
        }
        let shift_enter =
            translate_vk_with_resolver(VK_RETURN, 0, Modifiers::shift(), mock_jis_tounicode)
                .unwrap();
        match session.handle_key(shift_enter) {
            ImeAction::Commit { text, .. } => {
                assert_eq!(text, "_@「」:;ー^\\");
            }
            other => panic!("expected Commit, got {other:?}"),
        }
    }
}
