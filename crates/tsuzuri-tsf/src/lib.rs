//! `tsuzuri-tsf` — Windows Text Services Framework (TSF) Text Input Processor (TIP)
//! COM in-proc DLL (`cdylib` + `rlib`).
//!
//! Architecture:
//! - [`guid`]: Stable COM CLSID (`CLSID_TSUZURI_TIP`) and ja-JP profile GUID (`GUID_TSUZURI_PROFILE`).
//! - [`bridge`]: Platform-independent TSF bridge (`TsfTipCore`, `TsfEditCollector`, `TsfEditOp`,
//!   `translate_tsf_vk`) reusing `tsuzuri-core::ImeSession` and `tsuzuri-core::TextOutputSink`.
//! - `com_tip` (`#[cfg(windows)]`): COM in-proc DLL implementing `ITfTextInputProcessor`,
//!   `ITfKeyEventSink`, `ITfCompositionSink`, `ITfEditSession`, `IClassFactory`, and
//!   `DllGetClassObject` / `DllCanUnloadNow` / `DllRegisterServer` / `DllUnregisterServer`.

pub mod bridge;
pub mod guid;

#[cfg(windows)]
pub mod com_tip;

pub use bridge::{translate_tsf_vk, TsfEditCollector, TsfEditOp, TsfTipCore};
pub use guid::{
    format_registry_guid, GuidParts, CLSID_TSUZURI_TIP, GUID_TSUZURI_PROFILE, LANGID_JAPANESE,
};
pub use tsuzuri_core::{CompositionView, FrontendError, ImeSession, KeyEvent, TextOutputSink};

/// Returns the current implementation status of `tsuzuri-tsf`.
pub const fn tsf_status() -> &'static str {
    "tsuzuri-tsf: Phase 2 minimal vertical slice (ITfTextInputProcessor + ITfKeyEventSink + ITfCompositionSink + ITfEditSession COM DLL)"
}
