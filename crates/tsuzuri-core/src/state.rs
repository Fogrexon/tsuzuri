//! Platform-independent IME input state machine (`Empty` -> `Composing` -> `Converting`).

use crate::config::EnterBehavior;
use crate::converter::{ConversionCandidate, ConversionEngine, ConversionRequest};
use crate::romaji::RomajiConverter;

/// Modifier key state accompanying a key event.
#[derive(Debug, Default, Clone, Copy, PartialEq, Eq)]
pub struct Modifiers {
    pub shift: bool,
    pub ctrl: bool,
    pub alt: bool,
}

impl Modifiers {
    pub fn none() -> Self {
        Self::default()
    }

    pub fn shift() -> Self {
        Self {
            shift: true,
            ..Self::default()
        }
    }

    pub fn ctrl() -> Self {
        Self {
            ctrl: true,
            ..Self::default()
        }
    }
}

/// OS-agnostic logical key codes handled by `tsuzuri-core`.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum KeyCode {
    /// Printable ASCII character (e.g. `'a'`, `'-'`, `','`, `'.'`).
    Char(char),
    Enter,
    Space,
    Backspace,
    Escape,
    Tab,
    Up,
    Down,
    Left,
    Right,
    /// Dedicated Japanese 変換 (Convert) key.
    Convert,
    /// Dedicated Japanese 無変換 (NonConvert) key.
    NonConvert,
    /// IME on/off toggle (半角/全角, Ctrl+Space, Alt+`).
    ToggleIme,
}

/// OS-agnostic key event passed into [`ImeSession::handle_key`].
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct KeyEvent {
    pub code: KeyCode,
    pub modifiers: Modifiers,
}

impl KeyEvent {
    pub fn char(ch: char) -> Self {
        Self {
            code: KeyCode::Char(ch),
            modifiers: Modifiers::none(),
        }
    }

    pub fn key(code: KeyCode) -> Self {
        Self {
            code,
            modifiers: Modifiers::none(),
        }
    }

    pub fn with_modifiers(code: KeyCode, modifiers: Modifiers) -> Self {
        Self { code, modifiers }
    }
}

/// Active IME input mode.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ImeMode {
    /// Direct ASCII pass-through (IME disabled).
    Direct,
    /// Japanese romaji -> hiragana -> conversion mode.
    Hiragana,
}

/// Composition lifecycle phase (mirrors `karukan-im`'s `Empty -> Composing -> Conversion`).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ImePhase {
    Empty,
    Composing,
    Converting,
}

/// Immutable snapshot of current composition state for frontends (console, candidate UI, TSF).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CompositionView {
    pub mode: ImeMode,
    pub phase: ImePhase,
    pub hiragana: String,
    pub pending_romaji: String,
    pub candidates: Vec<ConversionCandidate>,
    pub selected_index: usize,
}

impl CompositionView {
    /// Returns the display text that should currently appear in the preedit / composition span.
    pub fn preedit_text(&self) -> String {
        match self.phase {
            ImePhase::Empty => String::new(),
            ImePhase::Composing => format!("{}{}", self.hiragana, self.pending_romaji),
            ImePhase::Converting => self
                .candidates
                .get(self.selected_index)
                .map(|c| c.text.clone())
                .unwrap_or_else(|| self.hiragana.clone()),
        }
    }
}

/// Action returned by [`ImeSession::handle_key`] to tell the platform frontend what to do.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ImeAction {
    /// Do not swallow the key; let the OS / target application process it normally.
    PassThrough,
    /// Key was consumed; update composition / candidate UI with `view`.
    Updated(CompositionView),
    /// Key was consumed; commit `text` to the target application and update composition with `view`.
    Commit { text: String, view: CompositionView },
    /// Key was consumed, but the conversion engine returned an error (never silently masked).
    ConversionError { message: String, view: CompositionView },
}

const MAX_LEFT_CONTEXT_CHARS: usize = 64;

/// Core IME session owning the romaji converter, state machine, left context, and engine.
pub struct ImeSession {
    mode: ImeMode,
    phase: ImePhase,
    romaji: RomajiConverter,
    hiragana: String,
    candidates: Vec<ConversionCandidate>,
    selected_index: usize,
    left_context: String,
    enter_behavior: EnterBehavior,
    max_candidates: usize,
    engine: Box<dyn ConversionEngine>,
}

impl ImeSession {
    pub fn new(engine: Box<dyn ConversionEngine>) -> Self {
        Self {
            mode: ImeMode::Hiragana,
            phase: ImePhase::Empty,
            romaji: RomajiConverter::new(),
            hiragana: String::new(),
            candidates: Vec::new(),
            selected_index: 0,
            left_context: String::new(),
            enter_behavior: EnterBehavior::ConvertAndCommit,
            max_candidates: 5,
            engine,
        }
    }

    pub fn with_enter_behavior(mut self, behavior: EnterBehavior) -> Self {
        self.enter_behavior = behavior;
        self
    }

    pub fn with_max_candidates(mut self, max_candidates: usize) -> Self {
        self.max_candidates = max_candidates.max(1);
        self
    }

    pub fn set_mode(&mut self, mode: ImeMode) {
        self.mode = mode;
    }

    pub fn mode(&self) -> ImeMode {
        self.mode
    }

    pub fn phase(&self) -> ImePhase {
        self.phase
    }

    pub fn engine_name(&self) -> &str {
        self.engine.name()
    }

    pub fn is_engine_remote(&self) -> bool {
        self.engine.is_remote()
    }

    pub fn left_context(&self) -> &str {
        &self.left_context
    }

    pub fn view(&self) -> CompositionView {
        CompositionView {
            mode: self.mode,
            phase: self.phase,
            hiragana: self.hiragana.clone(),
            pending_romaji: self.romaji.pending().to_string(),
            candidates: self.candidates.clone(),
            selected_index: self.selected_index,
        }
    }

    /// Resets the current composition (e.g. on focus loss) without changing mode or context.
    pub fn reset_composition(&mut self) {
        self.romaji.clear();
        self.hiragana.clear();
        self.candidates.clear();
        self.selected_index = 0;
        self.phase = ImePhase::Empty;
    }

    /// Feeds an OS-agnostic key event into the state machine.
    pub fn handle_key(&mut self, event: KeyEvent) -> ImeAction {
        // 1. IME toggle always works in any mode.
        if event.code == KeyCode::ToggleIme {
            return self.toggle_mode();
        }

        // 2. Direct mode passes everything through.
        if self.mode == ImeMode::Direct {
            return ImeAction::PassThrough;
        }

        // 3. Ctrl or Alt shortcuts pass through when Empty (or let app handle copy/paste etc.).
        if (event.modifiers.ctrl || event.modifiers.alt) && self.phase == ImePhase::Empty {
            return ImeAction::PassThrough;
        }

        match self.phase {
            ImePhase::Empty => self.handle_empty(event),
            ImePhase::Composing => self.handle_composing(event),
            ImePhase::Converting => self.handle_converting(event),
        }
    }

    fn toggle_mode(&mut self) -> ImeAction {
        match self.mode {
            ImeMode::Direct => {
                self.mode = ImeMode::Hiragana;
                ImeAction::Updated(self.view())
            }
            ImeMode::Hiragana => {
                self.mode = ImeMode::Direct;
                if self.phase != ImePhase::Empty {
                    let text = match self.phase {
                        ImePhase::Converting => self
                            .candidates
                            .get(self.selected_index)
                            .map(|c| c.text.clone())
                            .unwrap_or_else(|| self.hiragana.clone()),
                        ImePhase::Composing => {
                            let flushed = self.romaji.flush();
                            format!("{}{}", self.hiragana, flushed)
                        }
                        ImePhase::Empty => String::new(),
                    };
                    self.reset_composition();
                    if !text.is_empty() {
                        self.push_left_context(&text);
                        return ImeAction::Commit {
                            text,
                            view: self.view(),
                        };
                    }
                }
                ImeAction::Updated(self.view())
            }
        }
    }

    fn handle_empty(&mut self, event: KeyEvent) -> ImeAction {
        match event.code {
            KeyCode::Char(ch) if ch.is_ascii_graphic() => {
                let emitted = self.romaji.push_char(ch);
                self.hiragana.push_str(&emitted);
                self.phase = ImePhase::Composing;
                ImeAction::Updated(self.view())
            }
            _ => ImeAction::PassThrough,
        }
    }

    fn handle_composing(&mut self, event: KeyEvent) -> ImeAction {
        match event.code {
            KeyCode::Char(ch) if ch.is_ascii_graphic() && !event.modifiers.ctrl && !event.modifiers.alt => {
                let emitted = self.romaji.push_char(ch);
                self.hiragana.push_str(&emitted);
                ImeAction::Updated(self.view())
            }
            KeyCode::Backspace => {
                if !self.romaji.backspace() {
                    self.hiragana.pop();
                }
                if self.hiragana.is_empty() && self.romaji.pending().is_empty() {
                    self.phase = ImePhase::Empty;
                }
                ImeAction::Updated(self.view())
            }
            KeyCode::Escape => {
                self.reset_composition();
                ImeAction::Updated(self.view())
            }
            KeyCode::NonConvert => {
                let flushed = self.romaji.flush();
                self.hiragana.push_str(&flushed);
                let text = self.hiragana.clone();
                self.reset_composition();
                self.push_left_context(&text);
                ImeAction::Commit {
                    text,
                    view: self.view(),
                }
            }
            KeyCode::Space | KeyCode::Convert => self.start_conversion(false),
            KeyCode::Enter => {
                if event.modifiers.shift || self.enter_behavior == EnterBehavior::CommitHiragana {
                    let flushed = self.romaji.flush();
                    self.hiragana.push_str(&flushed);
                    let text = self.hiragana.clone();
                    self.reset_composition();
                    self.push_left_context(&text);
                    ImeAction::Commit {
                        text,
                        view: self.view(),
                    }
                } else {
                    self.start_conversion(true)
                }
            }
            _ => ImeAction::Updated(self.view()),
        }
    }

    fn handle_converting(&mut self, event: KeyEvent) -> ImeAction {
        match event.code {
            KeyCode::Space | KeyCode::Convert | KeyCode::Down => {
                if !self.candidates.is_empty() {
                    self.selected_index = (self.selected_index + 1) % self.candidates.len();
                }
                ImeAction::Updated(self.view())
            }
            KeyCode::Tab => {
                if !self.candidates.is_empty() {
                    if event.modifiers.shift {
                        self.selected_index = if self.selected_index == 0 {
                            self.candidates.len() - 1
                        } else {
                            self.selected_index - 1
                        };
                    } else {
                        self.selected_index = (self.selected_index + 1) % self.candidates.len();
                    }
                }
                ImeAction::Updated(self.view())
            }
            KeyCode::Up => {
                if !self.candidates.is_empty() {
                    self.selected_index = if self.selected_index == 0 {
                        self.candidates.len() - 1
                    } else {
                        self.selected_index - 1
                    };
                }
                ImeAction::Updated(self.view())
            }
            KeyCode::Enter => {
                let text = self
                    .candidates
                    .get(self.selected_index)
                    .map(|c| c.text.clone())
                    .unwrap_or_else(|| self.hiragana.clone());
                self.reset_composition();
                self.push_left_context(&text);
                ImeAction::Commit {
                    text,
                    view: self.view(),
                }
            }
            KeyCode::Escape | KeyCode::Backspace => {
                self.candidates.clear();
                self.selected_index = 0;
                self.phase = ImePhase::Composing;
                ImeAction::Updated(self.view())
            }
            KeyCode::Char(ch) if ch.is_ascii_graphic() && !event.modifiers.ctrl && !event.modifiers.alt => {
                // Commit currently selected candidate and begin a new composition with `ch`.
                let committed = self
                    .candidates
                    .get(self.selected_index)
                    .map(|c| c.text.clone())
                    .unwrap_or_else(|| self.hiragana.clone());
                self.reset_composition();
                self.push_left_context(&committed);

                let emitted = self.romaji.push_char(ch);
                self.hiragana.push_str(&emitted);
                self.phase = ImePhase::Composing;

                ImeAction::Commit {
                    text: committed,
                    view: self.view(),
                }
            }
            _ => ImeAction::Updated(self.view()),
        }
    }

    fn start_conversion(&mut self, commit_immediately: bool) -> ImeAction {
        let flushed = self.romaji.flush();
        self.hiragana.push_str(&flushed);

        if self.hiragana.is_empty() {
            self.reset_composition();
            return ImeAction::Updated(self.view());
        }

        let req = ConversionRequest {
            reading: self.hiragana.clone(),
            left_context: self.left_context.clone(),
            max_candidates: self.max_candidates,
        };

        match self.engine.convert(&req) {
            Ok(result) if !result.candidates.is_empty() => {
                if commit_immediately {
                    let text = result.candidates[0].text.clone();
                    self.reset_composition();
                    self.push_left_context(&text);
                    ImeAction::Commit {
                        text,
                        view: self.view(),
                    }
                } else {
                    self.candidates = result.candidates;
                    self.selected_index = 0;
                    self.phase = ImePhase::Converting;
                    ImeAction::Updated(self.view())
                }
            }
            Ok(_) => ImeAction::ConversionError {
                message: format!("engine {} returned no candidates", self.engine.name()),
                view: self.view(),
            },
            Err(err) => ImeAction::ConversionError {
                message: err.to_string(),
                view: self.view(),
            },
        }
    }

    fn push_left_context(&mut self, committed: &str) {
        self.left_context.push_str(committed);
        let char_count = self.left_context.chars().count();
        if char_count > MAX_LEFT_CONTEXT_CHARS {
            let skip = char_count - MAX_LEFT_CONTEXT_CHARS;
            self.left_context = self.left_context.chars().skip(skip).collect();
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::converter::{ConversionError, ConversionResult, FixedDummyEngine};

    struct FailingEngine;

    impl ConversionEngine for FailingEngine {
        fn name(&self) -> &str {
            "FailingTestEngine"
        }

        fn convert(&self, _req: &ConversionRequest) -> Result<ConversionResult, ConversionError> {
            Err(ConversionError::Transport {
                endpoint: "http://127.0.0.1:9999/v1/chat/completions".into(),
                model: "broken-model".into(),
                message: "connection refused".into(),
            })
        }
    }

    fn type_ascii(session: &mut ImeSession, s: &str) {
        for ch in s.chars() {
            let action = session.handle_key(KeyEvent::char(ch));
            assert!(matches!(action, ImeAction::Updated(_)));
        }
    }

    #[test]
    fn romaji_to_hiragana_and_enter_convert_commit() {
        let mut session = ImeSession::new(Box::new(FixedDummyEngine::new()));
        assert_eq!(session.phase(), ImePhase::Empty);
        assert_eq!(
            session.handle_key(KeyEvent::key(KeyCode::Enter)),
            ImeAction::PassThrough
        );

        type_ascii(&mut session, "nihongo");
        assert_eq!(session.phase(), ImePhase::Composing);
        assert_eq!(session.view().hiragana, "にほんご");
        assert_eq!(session.view().pending_romaji, "");

        match session.handle_key(KeyEvent::key(KeyCode::Enter)) {
            ImeAction::Commit { text, view } => {
                assert_eq!(text, "日本語");
                assert_eq!(view.phase, ImePhase::Empty);
            }
            other => panic!("expected Commit, got {other:?}"),
        }
        assert_eq!(session.left_context(), "日本語");
    }

    #[test]
    fn space_convert_cycles_candidates_and_commits() {
        let mut session = ImeSession::new(Box::new(FixedDummyEngine::new()));
        type_ascii(&mut session, "tsuduri");
        assert_eq!(session.view().hiragana, "つづり");

        // Space starts conversion
        let action = session.handle_key(KeyEvent::key(KeyCode::Space));
        match action {
            ImeAction::Updated(view) => {
                assert_eq!(view.phase, ImePhase::Converting);
                assert_eq!(view.preedit_text(), "綴り");
                assert!(view.candidates.len() >= 2);
            }
            other => panic!("expected Updated, got {other:?}"),
        }

        // Next candidate via Space
        let action = session.handle_key(KeyEvent::key(KeyCode::Space));
        match action {
            ImeAction::Updated(view) => {
                assert_eq!(view.selected_index, 1);
                assert_eq!(view.preedit_text(), "つづり");
            }
            other => panic!("expected Updated, got {other:?}"),
        }

        // Previous candidate via Up
        let action = session.handle_key(KeyEvent::key(KeyCode::Up));
        match action {
            ImeAction::Updated(view) => {
                assert_eq!(view.selected_index, 0);
                assert_eq!(view.preedit_text(), "綴り");
            }
            other => panic!("expected Updated, got {other:?}"),
        }

        // Enter commits selected candidate
        match session.handle_key(KeyEvent::key(KeyCode::Enter)) {
            ImeAction::Commit { text, view } => {
                assert_eq!(text, "綴り");
                assert_eq!(view.phase, ImePhase::Empty);
            }
            other => panic!("expected Commit, got {other:?}"),
        }
    }

    #[test]
    fn escape_cancels_conversion_then_clears_composition() {
        let mut session = ImeSession::new(Box::new(FixedDummyEngine::new()));
        type_ascii(&mut session, "nihongo");
        session.handle_key(KeyEvent::key(KeyCode::Convert));
        assert_eq!(session.phase(), ImePhase::Converting);

        // First Esc returns to Composing
        session.handle_key(KeyEvent::key(KeyCode::Escape));
        assert_eq!(session.phase(), ImePhase::Composing);
        assert_eq!(session.view().hiragana, "にほんご");

        // Second Esc clears to Empty
        session.handle_key(KeyEvent::key(KeyCode::Escape));
        assert_eq!(session.phase(), ImePhase::Empty);
        assert_eq!(session.view().hiragana, "");
    }

    #[test]
    fn backspace_deletes_pending_then_hiragana() {
        let mut session = ImeSession::new(Box::new(FixedDummyEngine::new()));
        type_ascii(&mut session, "kash");
        assert_eq!(session.view().hiragana, "か");
        assert_eq!(session.view().pending_romaji, "sh");

        session.handle_key(KeyEvent::key(KeyCode::Backspace));
        assert_eq!(session.view().pending_romaji, "s");
        session.handle_key(KeyEvent::key(KeyCode::Backspace));
        assert_eq!(session.view().pending_romaji, "");
        assert_eq!(session.view().hiragana, "か");

        session.handle_key(KeyEvent::key(KeyCode::Backspace));
        assert_eq!(session.phase(), ImePhase::Empty);
    }

    #[test]
    fn shift_enter_and_commit_hiragana_mode_bypass_conversion() {
        let mut session = ImeSession::new(Box::new(FixedDummyEngine::new()));
        type_ascii(&mut session, "nihongo");
        match session.handle_key(KeyEvent::with_modifiers(KeyCode::Enter, Modifiers::shift())) {
            ImeAction::Commit { text, .. } => assert_eq!(text, "にほんご"),
            other => panic!("expected raw hiragana commit, got {other:?}"),
        }

        let mut session2 = ImeSession::new(Box::new(FixedDummyEngine::new()))
            .with_enter_behavior(EnterBehavior::CommitHiragana);
        type_ascii(&mut session2, "nihongo");
        match session2.handle_key(KeyEvent::key(KeyCode::Enter)) {
            ImeAction::Commit { text, .. } => assert_eq!(text, "にほんご"),
            other => panic!("expected raw hiragana commit, got {other:?}"),
        }
    }

    #[test]
    fn typing_next_char_while_converting_commits_and_starts_new_composition() {
        let mut session = ImeSession::new(Box::new(FixedDummyEngine::new()));
        type_ascii(&mut session, "nihongo");
        session.handle_key(KeyEvent::key(KeyCode::Space));
        assert_eq!(session.phase(), ImePhase::Converting);

        match session.handle_key(KeyEvent::char('a')) {
            ImeAction::Commit { text, view } => {
                assert_eq!(text, "日本語");
                assert_eq!(view.phase, ImePhase::Composing);
                assert_eq!(view.hiragana, "あ");
            }
            other => panic!("expected Commit + new composing, got {other:?}"),
        }
    }

    #[test]
    fn toggle_ime_switches_between_direct_and_hiragana() {
        let mut session = ImeSession::new(Box::new(FixedDummyEngine::new()));
        assert_eq!(session.mode(), ImeMode::Hiragana);

        session.handle_key(KeyEvent::key(KeyCode::ToggleIme));
        assert_eq!(session.mode(), ImeMode::Direct);
        assert_eq!(
            session.handle_key(KeyEvent::char('a')),
            ImeAction::PassThrough
        );

        session.handle_key(KeyEvent::key(KeyCode::ToggleIme));
        assert_eq!(session.mode(), ImeMode::Hiragana);
        assert!(matches!(
            session.handle_key(KeyEvent::char('a')),
            ImeAction::Updated(_)
        ));
    }

    #[test]
    fn engine_error_is_surfaced_explicitly_without_silent_fallback() {
        let mut session = ImeSession::new(Box::new(FailingEngine));
        type_ascii(&mut session, "nihongo");

        match session.handle_key(KeyEvent::key(KeyCode::Enter)) {
            ImeAction::ConversionError { message, view } => {
                assert!(message.contains("broken-model"));
                assert_eq!(view.phase, ImePhase::Composing);
                assert_eq!(view.hiragana, "にほんご");
            }
            other => panic!("expected explicit ConversionError, got {other:?}"),
        }
    }
}
