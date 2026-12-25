//! `tsuzuri-core` — Platform-independent core IME library for Tsuzuri.
//!
//! Inspired by `togatoga/karukan`, this crate intentionally contains zero
//! OS-specific dependencies (no Win32 / COM / TSF bindings) so that all
//! weighted-lattice DP romaji-to-hiragana decoding, input state transitions,
//! learning dictionary persistence, configuration loading, and conversion
//! engines can be built and unit-tested natively on Linux.

pub mod config;
pub mod converter;
pub mod frontend;
pub mod learning;
pub mod romaji;
pub mod romaji_variants;
pub mod sidecar;
pub mod state;

pub use config::{
    build_engine, build_learning_dictionary, default_config_path, is_remote_endpoint, ConfigError,
    EngineConfig, EnterBehavior, InputConfig, LearningConfig, TestHookConfig, TsuzuriConfig,
};
pub use sidecar::{
    compute_file_sha256, ensure_model_ready, SidecarConfig, SidecarError, SidecarManager,
    SidecarState,
};
pub use converter::{
    build_jinen_zenz_prompt, normalize_completions_url, normalize_endpoint_url,
    parse_jinen_zenz_output, ConversionCandidate, ConversionEngine, ConversionError,
    ConversionRequest, ConversionResult, FixedDummyEngine, LocalLlamaEngine,
    OpenAiCompatibleConfig, PromptFormat, JINEN_ZENZ_CONTEXT_TAG, JINEN_ZENZ_INPUT_TAG,
    JINEN_ZENZ_OUTPUT_TAG,
};
pub use frontend::{dispatch_key_event, FrontendError, InputFrontend, TextOutputSink};
pub use learning::{default_learning_dict_path, LearnedEntry, LearningDictionary};
pub use romaji::{
    convert_romaji_to_hiragana, decode_romaji_lattice, hiragana_to_katakana,
    normalize_romaji_input, RomajiCandidate, RomajiConverter, RomajiLattice, RomajiLatticeResult,
};
pub use romaji_variants::{
    find_known_variant, is_canonical_sokuon_consonant, is_nasal_m_follower, VariantEntry,
    VariantKind, CANONICAL_ROMAJI, COST_EDIT, COST_EXACT, COST_UNKNOWN, COST_VARIANT,
    KNOWN_VARIANTS,
};
pub use state::{
    CompositionView, ImeAction, ImeMode, ImePhase, ImeSession, KeyCode, KeyEvent, Modifiers,
};
