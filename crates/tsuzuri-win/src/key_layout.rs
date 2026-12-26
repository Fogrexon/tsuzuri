//! Layout-aware Win32 virtual key -> [`tsuzuri_core::KeyEvent`] translation.
//!
//! Decouples the `ToUnicodeEx` OS call behind an injectable resolver closure so that
//! both US (101/104) and JIS (106/109) keyboard layouts—including shifted symbols
//! (`_`, `@`, `[`, `]`, `:`, `;`, `-`, `^`, `\`, etc.) and normal romaji input—can
//! be unit-tested deterministically on Linux (`cargo test -p tsuzuri-win`).

use tsuzuri_core::{KeyCode, KeyEvent, Modifiers};

// Win32 virtual-key constants defined as numeric literals so this module compiles
// and runs unit tests natively on non-Windows targets.
pub const VK_BACK: u16 = 0x08;
pub const VK_TAB: u16 = 0x09;
pub const VK_RETURN: u16 = 0x0D;
pub const VK_SHIFT: u16 = 0x10;
pub const VK_CONTROL: u16 = 0x11;
pub const VK_MENU: u16 = 0x12;
pub const VK_CAPITAL: u16 = 0x14;
pub const VK_ESCAPE: u16 = 0x1B;
pub const VK_CONVERT: u16 = 0x1C;
pub const VK_NONCONVERT: u16 = 0x1D;
pub const VK_SPACE: u16 = 0x20;
pub const VK_LEFT: u16 = 0x25;
pub const VK_UP: u16 = 0x26;
pub const VK_RIGHT: u16 = 0x27;
pub const VK_DOWN: u16 = 0x28;
pub const VK_LSHIFT: u16 = 0xA0;
pub const VK_LCONTROL: u16 = 0xA2;
pub const VK_LMENU: u16 = 0xA4;
pub const VK_OEM_1: u16 = 0xBA; // JIS `:`/`*`, US `;`/`:`
pub const VK_OEM_PLUS: u16 = 0xBB; // JIS `;`/`+`, US `=`/`+`
pub const VK_OEM_COMMA: u16 = 0xBC;
pub const VK_OEM_MINUS: u16 = 0xBD; // JIS `-`/`=`, US `-`/`_`
pub const VK_OEM_PERIOD: u16 = 0xBE;
pub const VK_OEM_2: u16 = 0xBF; // `/` / `?`
pub const VK_OEM_3: u16 = 0xC0; // JIS `@`/`` ` ``, US `` ` ``/`~`
pub const VK_OEM_4: u16 = 0xDB; // `[` / `{`
pub const VK_OEM_5: u16 = 0xDC; // JIS `\`/`|` (¥), US `\`/`|`
pub const VK_OEM_6: u16 = 0xDD; // `]` / `}`
pub const VK_OEM_7: u16 = 0xDE; // JIS `^`/`~`, US `'`/`"`
pub const VK_OEM_102: u16 = 0xE2; // JIS `\`/`_` (ろ)
pub const VK_OEM_AUTO: u16 = 0xF3; // 半角/全角
pub const VK_OEM_ENLW: u16 = 0xF4; // 半角/全角

/// `ToUnicodeEx` flag bit 2 (Windows 10 1607+): do not modify the kernel's
/// dead-key / keyboard state when querying the translated character.
pub const TOUNICODE_FLAG_NO_STATE_CHANGE: u32 = 0x0004;

/// Platform-independent representation of a `ToUnicodeEx` result.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ToUnicodeOutcome {
    /// `ToUnicodeEx` returned `0` (key has no character translation).
    None,
    /// `ToUnicodeEx` returned `< 0` (dead key).
    DeadKey,
    /// `ToUnicodeEx` returned `> 0` UTF-16 code units, decoded into UTF-8.
    Chars(String),
}

impl ToUnicodeOutcome {
    /// Constructs a [`ToUnicodeOutcome`] from the raw `ToUnicodeEx` return value
    /// and output UTF-16 buffer.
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

/// Builds a fresh 256-byte `lpKeyState` array for `ToUnicodeEx` from explicit
/// modifier flags and CapsLock toggle state.
///
/// Inside `WH_KEYBOARD_LL`, `GetKeyboardState` reflects the hook thread's own
/// message queue (which can be stale when another application has focus), so
/// synthesizing `lpKeyState` from live `GetAsyncKeyState`/`GetKeyState` flags
/// guarantees accurate shifted/unshifted symbol translation across all apps.
pub fn build_key_state_for_tounicode(modifiers: Modifiers, caps_lock_on: bool) -> [u8; 256] {
    let mut state = [0u8; 256];
    if modifiers.shift {
        state[VK_SHIFT as usize] = 0x80;
        state[VK_LSHIFT as usize] = 0x80;
    }
    if modifiers.ctrl {
        state[VK_CONTROL as usize] = 0x80;
        state[VK_LCONTROL as usize] = 0x80;
    }
    if modifiers.alt {
        state[VK_MENU as usize] = 0x80;
        state[VK_LMENU as usize] = 0x80;
    }
    if caps_lock_on {
        state[VK_CAPITAL as usize] = 0x01;
    }
    state
}

/// Translates a Win32 virtual key + scan code + modifier state into a [`KeyEvent`],
/// delegating printable character resolution to `resolve_unicode` (which wraps Win32
/// `ToUnicodeEx` at runtime and is mockable in unit tests).
pub fn translate_vk_with_resolver<F>(
    vk: u16,
    scan_code: u32,
    modifiers: Modifiers,
    resolve_unicode: F,
) -> Option<KeyEvent>
where
    F: FnOnce(u16, u32, Modifiers) -> ToUnicodeOutcome,
{
    // 1. IME toggle hotkeys (layout-independent).
    if vk == VK_OEM_AUTO || vk == VK_OEM_ENLW {
        return Some(KeyEvent::with_modifiers(KeyCode::ToggleIme, modifiers));
    }
    if vk == VK_SPACE && modifiers.ctrl && !modifiers.alt {
        return Some(KeyEvent::with_modifiers(KeyCode::ToggleIme, modifiers));
    }
    if vk == VK_OEM_3 && modifiers.alt && !modifiers.ctrl {
        return Some(KeyEvent::with_modifiers(KeyCode::ToggleIme, modifiers));
    }

    // 2. Control, navigation, and IME action keys (never routed to ToUnicodeEx).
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

    // 3. Do not treat Ctrl/Alt shortcuts (e.g. Ctrl+A, Ctrl+C, Alt+F4) as text input.
    if modifiers.ctrl || modifiers.alt {
        return None;
    }

    // 4. Resolve printable character using the active keyboard layout (`ToUnicodeEx`).
    match resolve_unicode(vk, scan_code, modifiers) {
        ToUnicodeOutcome::Chars(s) => {
            let mut chars = s.chars();
            let first = chars.next()?;
            // Normalize Yen sign (U+00A5) defensively to ASCII backslash if any layout emits it.
            let ch = if first == '\u{00A5}' { '\\' } else { first };
            if ch.is_ascii_graphic() {
                Some(KeyEvent::with_modifiers(KeyCode::Char(ch), modifiers))
            } else {
                None
            }
        }
        ToUnicodeOutcome::None | ToUnicodeOutcome::DeadKey => None,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use tsuzuri_core::{FixedDummyEngine, ImeAction, ImeSession};

    /// Simulates Windows `ToUnicodeEx` for JIS 106/109 (`00000411` / `kbdjpn.dll`).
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

    /// Simulates Windows `ToUnicodeEx` for US 101/104 (`00000409` / `kbdus.dll`).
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
            // Required JIS symbol coverage: _ @ [ ] : ; - ^ \ plus shifted companions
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
            // Additional JIS shifted symbols that differed from US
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
            // Romaji letters stay unchanged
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
        // VK_OEM_3 unshifted: '@' on JIS, '`' on US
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

        // VK_OEM_7 unshifted: '^' on JIS, '\'' on US
        assert_eq!(
            translate_vk_with_resolver(VK_OEM_7, 0, Modifiers::none(), mock_jis_tounicode)
                .unwrap()
                .code,
            KeyCode::Char('^')
        );
        assert_eq!(
            translate_vk_with_resolver(VK_OEM_7, 0, Modifiers::none(), mock_us_tounicode)
                .unwrap()
                .code,
            KeyCode::Char('\'')
        );

        // Shift+VK_OEM_MINUS: '=' on JIS, '_' on US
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

        // VK_OEM_1 unshifted: ':' on JIS, ';' on US
        assert_eq!(
            translate_vk_with_resolver(VK_OEM_1, 0, Modifiers::none(), mock_jis_tounicode)
                .unwrap()
                .code,
            KeyCode::Char(':')
        );
        assert_eq!(
            translate_vk_with_resolver(VK_OEM_1, 0, Modifiers::none(), mock_us_tounicode)
                .unwrap()
                .code,
            KeyCode::Char(';')
        );
    }

    #[test]
    fn shortcuts_special_keys_dead_keys_and_key_state_buffer_behave_correctly() {
        // Ctrl+Space -> ToggleIme without calling resolver
        let toggle = translate_vk_with_resolver(VK_SPACE, 0, Modifiers::ctrl(), |_, _, _| {
            panic!("resolver must not be called for Ctrl+Space")
        });
        assert_eq!(toggle.unwrap().code, KeyCode::ToggleIme);

        // Ctrl+C -> None (shortcut passes through)
        let ctrl_c = translate_vk_with_resolver(0x43, 0, Modifiers::ctrl(), |_, _, _| {
            panic!("resolver must not be called for Ctrl+C")
        });
        assert!(ctrl_c.is_none());

        // Shift+Enter -> Enter with shift preserved
        let shift_enter = translate_vk_with_resolver(VK_RETURN, 0, Modifiers::shift(), |_, _, _| {
            panic!("resolver must not be called for Shift+Enter")
        })
        .unwrap();
        assert_eq!(shift_enter.code, KeyCode::Enter);
        assert!(shift_enter.modifiers.shift);

        // Dead key -> None
        let dead = translate_vk_with_resolver(VK_OEM_7, 0, Modifiers::none(), |_, _, _| {
            ToUnicodeOutcome::DeadKey
        });
        assert!(dead.is_none());

        // Raw UTF-16 outcome helper + Yen normalization
        assert_eq!(ToUnicodeOutcome::from_raw(0, &[0]), ToUnicodeOutcome::None);
        assert_eq!(
            ToUnicodeOutcome::from_raw(-1, &[0x005E]),
            ToUnicodeOutcome::DeadKey
        );
        assert_eq!(
            ToUnicodeOutcome::from_raw(1, &[0x0040, 0]),
            ToUnicodeOutcome::Chars("@".to_string())
        );
        let yen = translate_vk_with_resolver(VK_OEM_5, 0, Modifiers::none(), |_, _, _| {
            ToUnicodeOutcome::from_raw(1, &[0x00A5])
        })
        .unwrap();
        assert_eq!(yen.code, KeyCode::Char('\\'));

        // Key state synthesis for ToUnicodeEx
        let ks = build_key_state_for_tounicode(Modifiers::shift(), true);
        assert_eq!(ks[VK_SHIFT as usize], 0x80);
        assert_eq!(ks[VK_LSHIFT as usize], 0x80);
        assert_eq!(ks[VK_CAPITAL as usize], 0x01);
        assert_eq!(ks[VK_CONTROL as usize], 0);
    }

    #[test]
    fn jis_symbols_flow_cleanly_through_ime_session_end_to_end() {
        let mut session = ImeSession::new(Box::new(FixedDummyEngine::new()));
        let seq = [
            (VK_OEM_102, Modifiers::shift()), // _
            (VK_OEM_3, Modifiers::none()),    // @
            (VK_OEM_4, Modifiers::none()),    // [ -> 「
            (VK_OEM_6, Modifiers::none()),    // ] -> 」
            (VK_OEM_1, Modifiers::none()),    // :
            (VK_OEM_PLUS, Modifiers::none()), // ;
            (VK_OEM_MINUS, Modifiers::none()),// - -> ー
            (VK_OEM_7, Modifiers::none()),    // ^
            (VK_OEM_5, Modifiers::none()),    // \
        ];
        for (vk, mods) in seq {
            let ev = translate_vk_with_resolver(vk, 0, mods, mock_jis_tounicode).unwrap();
            let _ = session.handle_key(ev);
        }
        // Shift+Enter commits hiragana/symbols directly without invoking conversion engine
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
