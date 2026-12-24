//! `tsuzuri-tsf` — Reserved crate for the future Windows Text Services Framework (TSF)
//! Text Input Processor (TIP) COM in-proc DLL (`cdylib`).
//!
//! # Planned TSF Architecture (out of scope for the Phase 1 vertical slice)
//!
//! When migrating from `tsuzuri-win` (`WH_KEYBOARD_LL` + `SendInput`) to a native
//! Windows IME registered with TSF, this crate will expose a COM in-proc DLL
//! implementing:
//!
//! 1. **`ITfTextInputProcessor` / `ITfTextInputProcessorEx`**
//!    - `Activate` / `Deactivate`: owns a [`tsuzuri_core::ImeSession`], advises
//!      `ITfKeystrokeMgr` and `ITfThreadMgrEventSink`, and tears down composition cleanly.
//! 2. **`ITfKeyEventSink`**
//!    - `OnTestKeyDown` / `OnKeyDown`: translates Win32 VK/LPARAM into
//!      [`tsuzuri_core::KeyEvent`] and calls [`tsuzuri_core::dispatch_key_event`]
//!      with a TSF-backed [`tsuzuri_core::TextOutputSink`].
//! 3. **`ITfEditSession` + `ITfComposition` (implements [`tsuzuri_core::TextOutputSink`])**
//!    - `update_composition`: requests a write edit session and updates the active
//!      `ITfComposition` range via `ITfRange::SetText` with preedit text.
//!    - `commit_text`: replaces the composition range with the final string and ends
//!      the composition cleanly (zero `SendInput` hacks, native caret/inline preedit!).
//!    - `clear_composition`: clears and terminates the active composition.
//! 4. **`ITfDisplayAttributeProvider`**
//!    - Supplies underline attributes (`TF_DISPLAYATTRIBUTE`) distinguishing
//!      `Composing` (dotted underline) vs `Converting` (thick/selected clause underline).
//!
//! Because `tsuzuri-core` has zero Windows dependencies and isolates all I/O behind
//! [`tsuzuri_core::TextOutputSink`] and [`tsuzuri_core::dispatch_key_event`], this
//! crate can be implemented incrementally without rewriting the core state machine
//! or conversion engines.

pub use tsuzuri_core::{
    CompositionView, FrontendError, ImeSession, KeyEvent, TextOutputSink,
};

/// Returns the planned TSF TIP crate status string.
pub const fn tsf_status() -> &'static str {
    "tsuzuri-tsf: reserved placeholder (TSF COM TIP not yet implemented)"
}
