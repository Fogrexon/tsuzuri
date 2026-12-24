//! `tsuzuri-core` — Platform-independent core IME library for Tsuzuri.
//!
//! Inspired by `togatoga/karukan`, this crate intentionally contains zero
//! OS-specific dependencies (no Win32 / COM / TSF bindings) so that all
//! romaji-to-hiragana rules, input state transitions, configuration loading,
//! and conversion engines can be built and unit-tested natively on Linux.

pub mod config;
pub mod converter;
pub mod frontend;
pub mod romaji;
pub mod state;

pub use config::{build_engine, is_remote_endpoint, ConfigError, EngineConfig, EnterBehavior, InputConfig, TsuzuriConfig};
pub use converter::{
    ConversionCandidate, ConversionEngine, ConversionError, ConversionRequest, ConversionResult,
    FixedDummyEngine, LocalLlamaEngine, OpenAiCompatibleConfig,
};
pub use frontend::{dispatch_key_event, FrontendError, InputFrontend, TextOutputSink};
pub use romaji::{convert_romaji_to_hiragana, hiragana_to_katakana, RomajiConverter};
pub use state::{CompositionView, ImeAction, ImeMode, ImePhase, ImeSession, KeyCode, KeyEvent, Modifiers};
