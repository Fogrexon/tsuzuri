//! `tsuzuri-tsf` — Windows Text Services Framework (TSF) Text Input Processor (TIP)
//! COM in-proc DLL (`cdylib` + `rlib`).
//!
//! Architecture:
//! - [`guid`]: Stable COM CLSID (`CLSID_TSUZURI_TIP`), ja-JP profile GUID (`GUID_TSUZURI_PROFILE`),
//!   and display attribute GUIDs (`GUID_TSUZURI_DISPLAY_ATTR_INPUT`, `GUID_TSUZURI_DISPLAY_ATTR_CONVERTED`).
//! - [`display_attr`]: Platform-independent display attribute specifications (`TF_LS_DOT` / `TF_LS_SOLID`)
//!   and `ImePhase` -> underline style mapping.
//! - [`bridge`]: Platform-independent TSF bridge (`TsfTipCore`, `TsfEditCollector`, `TsfEditOp`,
//!   `translate_tsf_vk_with_resolver`) reusing `tsuzuri-core::ImeSession` and `tsuzuri-core::TextOutputSink`.
//! - [`popup_model`]: Platform-independent candidate popup visibility, layout, and clamping model.
//! - `popup_win` (`#[cfg(windows)]`): Non-activating topmost Win32 GDI candidate popup window.
//! - `com_tip` (`#[cfg(windows)]`): COM in-proc DLL implementing `ITfTextInputProcessor`,
//!   `ITfKeyEventSink`, `ITfCompositionSink`, `ITfDisplayAttributeProvider`, `ITfDisplayAttributeInfo`,
//!   `IEnumTfDisplayAttributeInfo`, `ITfEditSession`, `IClassFactory`, and
//!   `DllGetClassObject` / `DllCanUnloadNow` / `DllRegisterServer` / `DllUnregisterServer`.

pub mod bridge;
pub mod display_attr;
pub mod guid;
pub mod popup_model;

#[cfg(windows)]
pub mod com_tip;
#[cfg(windows)]
pub mod popup_win;

pub use bridge::{
    build_tsf_key_state, translate_tsf_vk, translate_tsf_vk_with_resolver, TsfEditCollector,
    TsfEditOp, TsfTipCore, TsfToUnicodeOutcome,
};
pub use display_attr::{
    display_attribute_for_phase, find_display_attribute_spec, spec_for_kind,
    TsfDisplayAttributeKind, TsfDisplayAttributeSpec, TsfUnderlineStyle, DISPLAY_ATTRIBUTE_SPECS,
};
pub use guid::{
    format_registry_guid, GuidParts, CLSID_TSUZURI_TIP, GUID_TSUZURI_DISPLAY_ATTR_CONVERTED,
    GUID_TSUZURI_DISPLAY_ATTR_INPUT, GUID_TSUZURI_PROFILE, LANGID_JAPANESE,
};
pub use popup_model::{
    build_tsf_popup_model, clamp_tsf_popup, TsfCandidateRow, TsfPopupModel, TsfPopupPlacement,
    TsfScreenRect,
};
pub use tsuzuri_core::{CompositionView, FrontendError, ImeSession, KeyEvent, TextOutputSink};

/// Returns the current implementation status of `tsuzuri-tsf`.
pub const fn tsf_status() -> &'static str {
    "tsuzuri-tsf: Phase 2 TSF TIP COM DLL with candidate popup UI and ITfDisplayAttributeProvider underlines"
}
