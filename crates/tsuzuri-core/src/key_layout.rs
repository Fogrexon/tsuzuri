//! Shared, OS-independent Win32 VK + `ToUnicodeEx` layout translation boundary.
//!
//! Used by both `tsuzuri-win` (`WH_KEYBOARD_LL`) and `tsuzuri-tsf` (`ITfKeyEventSink`)
//! so that low-level hook and TSF TIP share identical keyboard-layout handling.
//!
//! By injecting the `ToUnicodeEx` outcome through [`translate_vk_with_resolver`],
//! JIS (106/109 `kbd106.dll`), US (101/104 `kbdus.dll` / `kbd101.dll`), UK (`kbduk.dll`),
//! and dead-key edge cases are all unit-tested natively on Linux (`cargo test -p tsuzuri-core`).

use crate::state::{KeyCode, KeyEvent, Modifiers};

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
pub const VK_PRIOR: u16 = 0x21; // PageUp
pub const VK_NEXT: u16 = 0x22; // PageDown
pub const VK_END: u16 = 0x23;
pub const VK_HOME: u16 = 0x24;
pub const VK_LEFT: u16 = 0x25;
pub const VK_UP: u16 = 0x26;
pub const VK_RIGHT: u16 = 0x27;
pub const VK_DOWN: u16 = 0x28;
pub const VK_DELETE: u16 = 0x2E;
pub const VK_LWIN: u16 = 0x5B;
pub const VK_RWIN: u16 = 0x5C;
pub const VK_F10: u16 = 0x79; // Half-width ASCII immediate commit (MS-IME compatible)
pub const VK_LSHIFT: u16 = 0xA0;
pub const VK_RSHIFT: u16 = 0xA1;
pub const VK_LCONTROL: u16 = 0xA2;
pub const VK_RCONTROL: u16 = 0xA3;
pub const VK_LMENU: u16 = 0xA4;
pub const VK_RMENU: u16 = 0xA5;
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
pub const VK_OEM_7: u16 = 0xDE; // JIS `^`/`~`, US `'`/`"`, UK `'`/`@`
pub const VK_OEM_102: u16 = 0xE2; // JIS `\`/`_` (ろ), US/102 `\`/`|`
pub const VK_PACKET: u16 = 0xE7; // SendInput(KEYEVENTF_UNICODE) synthetic packet
pub const VK_OEM_AUTO: u16 = 0xF3; // 半角/全角
pub const VK_OEM_ENLW: u16 = 0xF4; // 半角/全角

/// `ToUnicodeEx` flag bit 2 (Windows 10 1607+ / Server 2016+):
/// do not modify the kernel's dead-key / keyboard state when querying the character.
pub const TOUNICODE_FLAG_NO_STATE_CHANGE: u32 = 0x0004;

/// Platform-independent representation of a Win32 `ToUnicodeEx` result.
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
/// Synthesizing `lpKeyState` explicitly avoids stale thread-local `GetKeyboardState`
/// buffers inside `WH_KEYBOARD_LL` and guarantees identical behavior between
/// `tsuzuri-win` and `tsuzuri-tsf`.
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

/// Returns `true` if `vk` is a bare modifier key (Shift / Ctrl / Alt / Win) that should
/// never trigger an edit/navigation reset on its own.
#[inline]
pub const fn is_bare_modifier_vk(vk: u16) -> bool {
    matches!(
        vk,
        VK_SHIFT
            | VK_CONTROL
            | VK_MENU
            | VK_LSHIFT
            | VK_RSHIFT
            | VK_LCONTROL
            | VK_RCONTROL
            | VK_LMENU
            | VK_RMENU
            | VK_LWIN
            | VK_RWIN
    )
}

/// Returns `true` if `(vk, modifiers)` is an IME toggle hotkey (`半角/全角`, `Ctrl+Space`, `Alt+\``).
#[inline]
pub const fn is_ime_toggle_hotkey(vk: u16, modifiers: Modifiers) -> bool {
    vk == VK_OEM_AUTO
        || vk == VK_OEM_ENLW
        || (vk == VK_SPACE && modifiers.ctrl && !modifiers.alt)
        || (vk == VK_OEM_3 && modifiers.alt && !modifiers.ctrl)
}

/// Returns `true` if `(vk, modifiers)` represents an external editing, cursor navigation,
/// or shortcut key (`Left`/`Right`/`Home`/`End`/`PageUp`/`PageDown`/`Delete`, or any
/// non-toggle `Ctrl+...` / `Alt+...` shortcut such as `Ctrl+A`/`C`/`V`/`X`) that MUST
/// discard any uncommitted composition & `left_context` and pass through to the host app.
///
/// Explicitly returns `false` for bare modifiers (`Shift`/`Ctrl`/`Alt`), IME toggles,
/// `VK_PACKET`, and candidate-selection keys (`Tab`/`Up`/`Down`/`Space`/`Enter`/`Backspace`/`Esc`).
pub const fn is_external_edit_or_navigation_key(vk: u16, modifiers: Modifiers) -> bool {
    if vk == VK_PACKET || is_bare_modifier_vk(vk) || is_ime_toggle_hotkey(vk, modifiers) {
        return false;
    }
    if matches!(
        vk,
        VK_LEFT | VK_RIGHT | VK_HOME | VK_END | VK_PRIOR | VK_NEXT | VK_DELETE
    ) {
        return true;
    }
    modifiers.ctrl || modifiers.alt
}

/// Translates a Win32 virtual key + scan code + modifier state into a [`KeyEvent`],
/// delegating printable character resolution to `resolve_unicode` (wrapping Win32
/// `ToUnicodeEx` at runtime and injectable in unit tests).
pub fn translate_vk_with_resolver<F>(
    vk: u16,
    scan_code: u32,
    modifiers: Modifiers,
    resolve_unicode: F,
) -> Option<KeyEvent>
where
    F: FnOnce(u16, u32, Modifiers) -> ToUnicodeOutcome,
{
    // 0. Never intercept synthetic Unicode packets emitted by SendInput(KEYEVENTF_UNICODE).
    // Prevents TSF TIP from double-processing characters committed via the low-level hook.
    if vk == VK_PACKET {
        return None;
    }

    // 1. IME toggle hotkeys (layout-independent).
    if is_ime_toggle_hotkey(vk, modifiers) {
        return Some(KeyEvent::with_modifiers(KeyCode::ToggleIme, modifiers));
    }

    // 2. Control, navigation, and IME action keys (never routed to ToUnicodeEx).
    let special = match vk {
        VK_RETURN => Some(KeyCode::Enter),
        VK_SPACE => Some(KeyCode::Space),
        VK_BACK => Some(KeyCode::Backspace),
        VK_DELETE => Some(KeyCode::Delete),
        VK_ESCAPE => Some(KeyCode::Escape),
        VK_TAB => Some(KeyCode::Tab),
        VK_UP => Some(KeyCode::Up),
        VK_DOWN => Some(KeyCode::Down),
        VK_LEFT => Some(KeyCode::Left),
        VK_RIGHT => Some(KeyCode::Right),
        VK_HOME => Some(KeyCode::Home),
        VK_END => Some(KeyCode::End),
        VK_PRIOR => Some(KeyCode::PageUp),
        VK_NEXT => Some(KeyCode::PageDown),
        VK_CONVERT => Some(KeyCode::Convert),
        VK_NONCONVERT => Some(KeyCode::NonConvert),
        // Plain F10 triggers immediate half-width ASCII commit while composing/converting.
        // Leave Shift+F10 (context menu) and Ctrl/Alt+F10 untouched for host apps.
        VK_F10 if !modifiers.shift && !modifiers.ctrl && !modifiers.alt => Some(KeyCode::F10),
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
            let first = s.chars().next()?;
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
    use crate::converter::FixedDummyEngine;
    use crate::state::{ImeAction, ImeSession};

    /// Simulates Windows `ToUnicodeEx` for JIS 106/109 (`kbd106.dll`).
    fn mock_jis106_tounicode(vk: u16, _scan: u32, m: Modifiers) -> ToUnicodeOutcome {
        let ch = match (vk, m.shift) {
            (0x41..=0x5A, false) => ((vk as u8) as char).to_ascii_lowercase(),
            (0x41..=0x5A, true) => (vk as u8) as char,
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
            (VK_OEM_102, false) => '\\',
            (VK_OEM_102, true) => '_',
            _ => return ToUnicodeOutcome::None,
        };
        ToUnicodeOutcome::Chars(ch.to_string())
    }

    /// Simulates Windows `ToUnicodeEx` for US 101/102 (`kbd101.dll` / `kbdus.dll`).
    /// Note: On en-US Windows where `i8042prt\Parameters\LayerDriver JPN = kbd101.dll`,
    /// `HKL = 0x04110411` (`kbdjpn.dll`) delegates to `kbd101.dll` and produces these chars.
    fn mock_us101_tounicode(vk: u16, _scan: u32, m: Modifiers) -> ToUnicodeOutcome {
        let ch = match (vk, m.shift) {
            (0x41..=0x5A, false) => ((vk as u8) as char).to_ascii_lowercase(),
            (0x41..=0x5A, true) => (vk as u8) as char,
            (0x32, true) => '@',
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
            (VK_OEM_102, false) => '\\',
            (VK_OEM_102, true) => '|',
            _ => return ToUnicodeOutcome::None,
        };
        ToUnicodeOutcome::Chars(ch.to_string())
    }

    /// Simulates Windows `ToUnicodeEx` for UK English (`00000809` / `kbduk.dll`).
    fn mock_uk_tounicode(vk: u16, _scan: u32, m: Modifiers) -> ToUnicodeOutcome {
        let ch = match (vk, m.shift) {
            (0x32, true) => '"',
            (VK_OEM_7, true) => '@',
            (VK_OEM_3, true) => '~',
            _ => return ToUnicodeOutcome::None,
        };
        ToUnicodeOutcome::Chars(ch.to_string())
    }

    fn run_9_symbol_sequence<F>(resolver: F) -> String
    where
        F: Fn(u16, u32, Modifiers) -> ToUnicodeOutcome,
    {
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
            let ev = translate_vk_with_resolver(vk, 0, mods, &resolver).unwrap();
            let _ = session.handle_key(ev);
        }
        let shift_enter =
            translate_vk_with_resolver(VK_RETURN, 0, Modifiers::shift(), &resolver).unwrap();
        match session.handle_key(shift_enter) {
            ImeAction::Commit { text, .. } => text,
            other => panic!("expected Commit, got {other:?}"),
        }
    }

    #[test]
    fn shared_translator_matches_jis106_us101_and_uk_layouts() {
        assert_eq!(run_9_symbol_sequence(mock_jis106_tounicode), "_@「」:;ー^\\");
        assert_eq!(run_9_symbol_sequence(mock_us101_tounicode), "|`「」;=ー'\\");

        // UK layout reverses Shift+2 ('"') and Shift+OEM_7 ('@') vs US layout
        assert_eq!(
            translate_vk_with_resolver(0x32, 0, Modifiers::shift(), mock_uk_tounicode)
                .unwrap()
                .code,
            KeyCode::Char('"')
        );
        assert_eq!(
            translate_vk_with_resolver(VK_OEM_7, 0, Modifiers::shift(), mock_uk_tounicode)
                .unwrap()
                .code,
            KeyCode::Char('@')
        );
    }

    #[test]
    fn dead_keys_shortcuts_and_key_state_synthesis() {
        assert!(translate_vk_with_resolver(0x43, 0, Modifiers::ctrl(), |_, _, _| {
            panic!("Ctrl+C must not invoke ToUnicodeEx")
        })
        .is_none());
        assert!(translate_vk_with_resolver(VK_PACKET, 0, Modifiers::none(), |_, _, _| {
            panic!("VK_PACKET must never invoke ToUnicodeEx")
        })
        .is_none());
        assert!(
            translate_vk_with_resolver(VK_OEM_7, 0, Modifiers::none(), |_, _, _| {
                ToUnicodeOutcome::DeadKey
            })
            .is_none()
        );
        let ks = build_key_state_for_tounicode(Modifiers::shift(), true);
        assert_eq!(ks[VK_SHIFT as usize], 0x80);
        assert_eq!(ks[VK_LSHIFT as usize], 0x80);
        assert_eq!(ks[VK_CAPITAL as usize], 0x01);

        // External edit / navigation reset classification
        assert!(is_external_edit_or_navigation_key(VK_DELETE, Modifiers::none()));
        assert!(is_external_edit_or_navigation_key(VK_HOME, Modifiers::none()));
        assert!(is_external_edit_or_navigation_key(VK_END, Modifiers::none()));
        assert!(is_external_edit_or_navigation_key(VK_PRIOR, Modifiers::none()));
        assert!(is_external_edit_or_navigation_key(VK_NEXT, Modifiers::none()));
        assert!(is_external_edit_or_navigation_key(VK_LEFT, Modifiers::none()));
        assert!(is_external_edit_or_navigation_key(VK_RIGHT, Modifiers::none()));
        assert!(is_external_edit_or_navigation_key(0x41, Modifiers::ctrl())); // Ctrl+A
        assert!(is_external_edit_or_navigation_key(0x43, Modifiers::ctrl())); // Ctrl+C
        assert!(is_external_edit_or_navigation_key(0x56, Modifiers::ctrl())); // Ctrl+V
        assert!(is_external_edit_or_navigation_key(0x58, Modifiers::ctrl())); // Ctrl+X

        // Bare modifiers, IME toggles, candidate keys, and VK_PACKET MUST NOT trigger reset
        assert!(!is_external_edit_or_navigation_key(VK_SHIFT, Modifiers::shift()));
        assert!(!is_external_edit_or_navigation_key(VK_CONTROL, Modifiers::ctrl()));
        assert!(!is_external_edit_or_navigation_key(VK_SPACE, Modifiers::ctrl()));
        assert!(!is_external_edit_or_navigation_key(VK_TAB, Modifiers::none()));
        assert!(!is_external_edit_or_navigation_key(VK_UP, Modifiers::none()));
        assert!(!is_external_edit_or_navigation_key(VK_DOWN, Modifiers::none()));
        assert!(!is_external_edit_or_navigation_key(VK_RETURN, Modifiers::shift()));
        assert!(!is_external_edit_or_navigation_key(VK_F10, Modifiers::none()));
        assert!(!is_external_edit_or_navigation_key(VK_PACKET, Modifiers::none()));

        // Plain F10 translates to KeyCode::F10; Shift+F10 (context menu) passes through.
        assert_eq!(
            translate_vk_with_resolver(VK_F10, 0, Modifiers::none(), |_, _, _| {
                panic!("F10 must not invoke ToUnicodeEx")
            }),
            Some(KeyEvent::key(KeyCode::F10))
        );
        assert_eq!(
            translate_vk_with_resolver(VK_F10, 0, Modifiers::shift(), |_, _, _| {
                ToUnicodeOutcome::None
            }),
            None
        );
    }
}
