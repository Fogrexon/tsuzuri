//! `tsuzuri-tsf` — Windows Text Services Framework (TSF) Text Input Processor (TIP)
//! COM in-proc DLL (`cdylib` + `rlib`).
//!
//! Architecture:
//! - [`guid`]: Stable COM CLSID (`CLSID_TSUZURI_TIP`) and ja-JP profile GUID (`GUID_TSUZURI_PROFILE`).
//! - [`bridge`]: Platform-independent TSF bridge (`TsfTipCore`, `TsfEditCollector`, `TsfEditOp`,
//!   `translate_tsf_vk`) reusing `tsuzuri-core::ImeSession` and `tsuzuri-core::TextOutputSink`.
//! - [`popup_model`]: Platform-independent candidate popup visibility, layout, and clamping model.
//! - `popup_win` (`#[cfg(windows)]`): Non-activating topmost Win32 GDI candidate popup window.
//! - `com_tip` (`#[cfg(windows)]`): COM in-proc DLL implementing `ITfTextInputProcessor`,
//!   `ITfKeyEventSink`, `ITfCompositionSink`, `ITfEditSession`, `IClassFactory`, and
//!   `DllGetClassObject` / `DllCanUnloadNow` / `DllRegisterServer` / `DllUnregisterServer`.

pub mod bridge;
pub mod guid;
pub mod popup_model;

#[cfg(windows)]
pub mod com_tip;
#[cfg(windows)]
pub mod popup_win;

pub use bridge::{translate_tsf_vk, TsfEditCollector, TsfEditOp, TsfTipCore};
pub use guid::{
    format_registry_guid, GuidParts, CLSID_TSUZURI_TIP, GUID_TSUZURI_PROFILE, LANGID_JAPANESE,
};
pub use popup_model::{
    build_tsf_popup_model, clamp_tsf_popup, TsfCandidateRow, TsfPopupModel, TsfPopupPlacement,
    TsfScreenRect,
};
pub use tsuzuri_core::{CompositionView, FrontendError, ImeSession, KeyEvent, TextOutputSink};

/// Returns the current implementation status of `tsuzuri-tsf`.
pub const fn tsf_status() -> &'static str {
    "tsuzuri-tsf: Phase 2 TSF TIP COM DLL with non-activating candidate popup UI"
}
