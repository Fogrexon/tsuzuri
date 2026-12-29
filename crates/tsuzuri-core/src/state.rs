//! Platform-independent IME input state machine (`Empty` -> `Composing` -> `Converting`).
//!
//! Integrates:
//! - Weighted lattice DP romaji->hiragana decoding (`[RomajiCandidate; 3]` + `is_suspicious`)
//! - `Tab` / `↑` / `↓` candidate cycling in both `Composing` (3 DP candidates) and `Converting`
//! - `Esc` cancel returning to raw romaji (SPEC.md §3.3)
//! - Conditional raw-romaji handoff to `ConversionEngine` ONLY when `best_cost > 0.0` (SPEC.md §3.4)
//! - User learning dictionary prioritizing committed `(romaji -> Japanese)` pairs (SPEC.md §3.5)

use crate::config::EnterBehavior;
use crate::converter::{ConversionCandidate, ConversionEngine, ConversionRequest};
use crate::english_dict::{
    build_english_candidates, classify_english_placement, is_english_candidate_eligible,
    lookup_english_word, EnglishPlacement,
};
use crate::learning::LearningDictionary;
use crate::romaji::{RomajiCandidate, RomajiConverter, RomajiLatticeResult};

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
    Delete,
    Escape,
    Tab,
    Up,
    Down,
    Left,
    Right,
    Home,
    End,
    PageUp,
    PageDown,
    /// Dedicated Japanese 変換 (Convert) key.
    Convert,
    /// Dedicated Japanese 無変換 (NonConvert) key.
    NonConvert,
    /// Immediate half-width ASCII commit (`F10`, MS-IME compatible).
    F10,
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
#[derive(Debug, Clone, PartialEq)]
pub struct CompositionView {
    pub mode: ImeMode,
    pub phase: ImePhase,
    /// Raw romaji keystrokes entered during the current composition.
    pub raw_romaji: String,
    /// Selected Hiragana string produced by the weighted lattice DP.
    pub hiragana: String,
    /// Top 3 weighted lattice DP Hiragana candidates (populated while non-empty).
    pub romaji_candidates: Vec<RomajiCandidate>,
    /// Optional direct ASCII / English candidate shown as an extra slot during `Composing`
    /// when the typed ASCII word matches the English dictionary or explicit uppercase.
    pub composing_english_candidate: Option<String>,
    /// Currently highlighted index inside `romaji_candidates` (0..3, or 3 when selecting
    /// `composing_english_candidate`).
    pub selected_romaji_index: usize,
    /// `true` when the lattice DP best cost > 0.0 (SPEC.md §3.3).
    pub is_suspicious: bool,
    /// Best lattice DP cost (`0.0` on clean exact input).
    pub best_romaji_cost: f32,
    /// `true` after `Esc` cancels conversion/composition back to raw romaji (SPEC.md §3.3).
    pub showing_raw_romaji: bool,
    /// Kana-to-Kanji candidates in `Converting` phase.
    pub candidates: Vec<ConversionCandidate>,
    /// Currently highlighted index inside `candidates`.
    pub selected_index: usize,
}

impl CompositionView {
    /// Returns the display text that should currently appear in the preedit / composition span.
    pub fn preedit_text(&self) -> String {
        match self.phase {
            ImePhase::Empty => String::new(),
            ImePhase::Composing => {
                if self.showing_raw_romaji {
                    self.raw_romaji.clone()
                } else if self.selected_romaji_index == self.romaji_candidates.len() {
                    self.composing_english_candidate
                        .clone()
                        .unwrap_or_else(|| self.hiragana.clone())
                } else {
                    self.hiragana.clone()
                }
            }
            ImePhase::Converting => self
                .candidates
                .get(self.selected_index)
                .map(|c| c.text.clone())
                .unwrap_or_else(|| self.hiragana.clone()),
        }
    }
}

/// Action returned by [`ImeSession::handle_key`] to tell the platform frontend what to do.
#[derive(Debug, Clone, PartialEq)]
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

/// Normalizes live preceding text read from an active form (e.g. TSF `ITfContext`)
/// into a bounded single-line left-context string (at most 64 trailing characters
/// after the last newline).
pub fn extract_live_left_context(preceding_text: &str) -> String {
    let last_line = preceding_text
        .rsplit(['\n', '\r'])
        .next()
        .unwrap_or("");
    let char_count = last_line.chars().count();
    if char_count <= MAX_LEFT_CONTEXT_CHARS {
        last_line.to_string()
    } else {
        let skip = char_count - MAX_LEFT_CONTEXT_CHARS;
        last_line.chars().skip(skip).collect()
    }
}

/// Core IME session owning the lattice DP romaji converter, state machine,
/// learning dictionary, and pluggable conversion engine.
///
/// By design, `ImeSession` does NOT accumulate previously committed sentences
/// internally (preventing drift when the user edits/clears a form or switches fields).
/// When `use_left_context` is explicitly enabled, the platform frontend (TSF) supplies
/// the live preceding text directly from the active form right before conversion.
pub struct ImeSession {
    mode: ImeMode,
    phase: ImePhase,
    romaji: RomajiConverter,
    lattice_result: Option<RomajiLatticeResult>,
    selected_romaji_index: usize,
    showing_raw_romaji: bool,
    candidates: Vec<ConversionCandidate>,
    selected_index: usize,
    live_left_context: Option<String>,
    use_left_context: bool,
    english_candidates: bool,
    enter_behavior: EnterBehavior,
    max_candidates: usize,
    learning: LearningDictionary,
    engine: Box<dyn ConversionEngine>,
}

impl ImeSession {
    pub fn new(engine: Box<dyn ConversionEngine>) -> Self {
        Self {
            mode: ImeMode::Hiragana,
            phase: ImePhase::Empty,
            romaji: RomajiConverter::new(),
            lattice_result: None,
            selected_romaji_index: 0,
            showing_raw_romaji: false,
            candidates: Vec::new(),
            selected_index: 0,
            live_left_context: None,
            use_left_context: false,
            english_candidates: true,
            enter_behavior: EnterBehavior::ConvertAndCommit,
            max_candidates: 5,
            learning: LearningDictionary::in_memory(),
            engine,
        }
    }

    pub fn with_english_candidates(mut self, enabled: bool) -> Self {
        self.english_candidates = enabled;
        self
    }

    pub fn english_candidates(&self) -> bool {
        self.english_candidates
    }

    pub fn with_use_left_context(mut self, enabled: bool) -> Self {
        self.use_left_context = enabled;
        if !enabled {
            self.live_left_context = None;
        }
        self
    }

    pub fn use_left_context(&self) -> bool {
        self.use_left_context
    }

    /// Supplies a single-shot live left-context snapshot read directly from the
    /// active form (e.g. TSF `ITfContext` text preceding the caret).
    ///
    /// Consumed once by the next conversion and never accumulated across commits.
    /// Ignored when `use_left_context == false` (default).
    pub fn set_live_left_context(&mut self, preceding_text: Option<&str>) {
        if !self.use_left_context {
            self.live_left_context = None;
            return;
        }
        self.live_left_context = preceding_text
            .map(extract_live_left_context)
            .filter(|s| !s.is_empty());
    }

    pub fn with_enter_behavior(mut self, behavior: EnterBehavior) -> Self {
        self.enter_behavior = behavior;
        self
    }

    pub fn with_max_candidates(mut self, max_candidates: usize) -> Self {
        self.max_candidates = max_candidates.max(1);
        self
    }

    pub fn with_learning_dictionary(mut self, learning: LearningDictionary) -> Self {
        self.learning = learning;
        self
    }

    pub fn learning(&self) -> &LearningDictionary {
        &self.learning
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
        self.live_left_context.as_deref().unwrap_or("")
    }

    fn current_hiragana(&self) -> String {
        self.lattice_result
            .as_ref()
            .map(|r| r.candidates[self.selected_romaji_index.min(2)].hiragana.clone())
            .unwrap_or_default()
    }

    fn current_best_cost(&self) -> f32 {
        self.lattice_result
            .as_ref()
            .map(|r| r.best_cost())
            .unwrap_or(0.0)
    }

    fn current_is_suspicious(&self) -> bool {
        self.lattice_result
            .as_ref()
            .map(|r| r.is_suspicious())
            .unwrap_or(false)
    }

    fn current_composing_english_candidate(&self) -> Option<String> {
        if !self.english_candidates || self.phase != ImePhase::Composing {
            return None;
        }
        let raw = self.romaji.raw();
        if !is_english_candidate_eligible(raw) {
            return None;
        }
        let lookup = lookup_english_word(raw);
        let explicit_upper = raw.len() >= 2 && raw.bytes().any(|b| b.is_ascii_uppercase());
        if lookup.in_dictionary || explicit_upper {
            Some(raw.to_string())
        } else {
            None
        }
    }

    fn composing_slot_count(&self) -> usize {
        3 + usize::from(self.current_composing_english_candidate().is_some())
    }

    pub fn view(&self) -> CompositionView {
        let romaji_candidates = self
            .lattice_result
            .as_ref()
            .map(|r| r.candidates.to_vec())
            .unwrap_or_default();
        let composing_english_candidate = self.current_composing_english_candidate();

        CompositionView {
            mode: self.mode,
            phase: self.phase,
            raw_romaji: self.romaji.raw().to_string(),
            hiragana: self.current_hiragana(),
            romaji_candidates,
            composing_english_candidate,
            selected_romaji_index: self.selected_romaji_index,
            is_suspicious: self.current_is_suspicious(),
            best_romaji_cost: self.current_best_cost(),
            showing_raw_romaji: self.showing_raw_romaji,
            candidates: self.candidates.clone(),
            selected_index: self.selected_index,
        }
    }

    /// Resets the current composition (e.g. on Esc×2 or external termination) without changing mode.
    pub fn reset_composition(&mut self) {
        self.romaji.clear();
        self.lattice_result = None;
        self.selected_romaji_index = 0;
        self.showing_raw_romaji = false;
        self.candidates.clear();
        self.selected_index = 0;
        self.live_left_context = None;
        self.phase = ImePhase::Empty;
    }

    /// Resets any uncommitted composition and transient live context when focus moves,
    /// the mouse is clicked, or external editing/navigation keys are pressed.
    ///
    /// Returns `true` if there was an active non-empty composition that was discarded.
    pub fn reset_for_focus_change(&mut self) -> bool {
        let had_composition = self.phase != ImePhase::Empty || !self.romaji.is_empty();
        self.reset_composition();
        had_composition
    }

    /// Feeds an OS-agnostic key event into the state machine.
    pub fn handle_key(&mut self, event: KeyEvent) -> ImeAction {
        if event.code == KeyCode::ToggleIme {
            return self.toggle_mode();
        }

        if self.mode == ImeMode::Direct {
            return ImeAction::PassThrough;
        }

        // External editing, cursor-navigation, and Ctrl/Alt shortcuts discard any
        // active uncommitted composition AND `left_context`, then pass through to the app
        // so stale text never survives field edits, Ctrl+A/Delete, or cursor jumps.
        let is_nav_or_edit_reset = matches!(
            event.code,
            KeyCode::Left
                | KeyCode::Right
                | KeyCode::Home
                | KeyCode::End
                | KeyCode::PageUp
                | KeyCode::PageDown
                | KeyCode::Delete
        ) || (event.modifiers.ctrl || event.modifiers.alt);
        if is_nav_or_edit_reset {
            self.reset_for_focus_change();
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
                    let raw = self.romaji.raw().to_string();
                    let text = match self.phase {
                        ImePhase::Converting => self
                            .candidates
                            .get(self.selected_index)
                            .map(|c| c.text.clone())
                            .unwrap_or_else(|| self.current_hiragana()),
                        ImePhase::Composing => {
                            if self.showing_raw_romaji {
                                raw.clone()
                            } else {
                                self.current_hiragana()
                            }
                        }
                        ImePhase::Empty => String::new(),
                    };
                    self.reset_composition();
                    if !text.is_empty() {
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
                let decoded = self.romaji.push_char(ch);
                self.lattice_result = Some(decoded);
                self.selected_romaji_index = 0;
                self.showing_raw_romaji = false;
                self.phase = ImePhase::Composing;
                ImeAction::Updated(self.view())
            }
            _ => ImeAction::PassThrough,
        }
    }

    fn handle_composing(&mut self, event: KeyEvent) -> ImeAction {
        match event.code {
            KeyCode::Char(ch)
                if ch.is_ascii_graphic() && !event.modifiers.ctrl && !event.modifiers.alt =>
            {
                let decoded = self.romaji.push_char(ch);
                self.lattice_result = Some(decoded);
                self.selected_romaji_index = 0;
                self.showing_raw_romaji = false;
                ImeAction::Updated(self.view())
            }
            KeyCode::Backspace => {
                self.romaji.backspace();
                if self.romaji.is_empty() {
                    self.reset_composition();
                } else {
                    self.lattice_result = Some(self.romaji.decode());
                    self.selected_romaji_index = 0;
                }
                ImeAction::Updated(self.view())
            }
            // Tab / Down / Up cycle through the 3 weighted-lattice DP Hiragana candidates
            // (plus the optional 4th direct ASCII/English candidate when matched).
            KeyCode::Down => {
                self.showing_raw_romaji = false;
                let total = self.composing_slot_count();
                self.selected_romaji_index = (self.selected_romaji_index + 1) % total;
                ImeAction::Updated(self.view())
            }
            KeyCode::Up => {
                self.showing_raw_romaji = false;
                let total = self.composing_slot_count();
                self.selected_romaji_index = if self.selected_romaji_index == 0 {
                    total - 1
                } else {
                    self.selected_romaji_index - 1
                };
                ImeAction::Updated(self.view())
            }
            KeyCode::Tab => {
                self.showing_raw_romaji = false;
                let total = self.composing_slot_count();
                if event.modifiers.shift {
                    self.selected_romaji_index = if self.selected_romaji_index == 0 {
                        total - 1
                    } else {
                        self.selected_romaji_index - 1
                    };
                } else {
                    self.selected_romaji_index = (self.selected_romaji_index + 1) % total;
                }
                ImeAction::Updated(self.view())
            }
            // F10: immediate raw ASCII commit (MS-IME compatible half-width alphanumeric).
            KeyCode::F10 if !event.modifiers.shift && !event.modifiers.ctrl && !event.modifiers.alt => {
                let text = self.romaji.raw().to_string();
                self.reset_composition();
                ImeAction::Commit {
                    text,
                    view: self.view(),
                }
            }
            // Esc: first press reverts to raw romaji; second press clears composition (SPEC.md §3.3).
            KeyCode::Escape => {
                if !self.showing_raw_romaji && !self.romaji.is_empty() {
                    self.showing_raw_romaji = true;
                } else {
                    self.reset_composition();
                }
                ImeAction::Updated(self.view())
            }
            KeyCode::NonConvert => {
                let raw = self.romaji.raw().to_string();
                let text = if self.showing_raw_romaji {
                    raw.clone()
                } else {
                    self.current_hiragana()
                };
                self.reset_composition();
                ImeAction::Commit {
                    text,
                    view: self.view(),
                }
            }
            KeyCode::Space | KeyCode::Convert => {
                self.showing_raw_romaji = false;
                self.start_conversion(false)
            }
            KeyCode::Enter => {
                if self.showing_raw_romaji {
                    let text = self.romaji.raw().to_string();
                    self.reset_composition();
                    ImeAction::Commit {
                        text,
                        view: self.view(),
                    }
                } else if self.selected_romaji_index == 3
                    && self.current_composing_english_candidate().is_some()
                {
                    let text = self.romaji.raw().to_string();
                    self.learning.record(&text, &text);
                    self.reset_composition();
                    ImeAction::Commit {
                        text,
                        view: self.view(),
                    }
                } else if event.modifiers.shift
                    || self.enter_behavior == EnterBehavior::CommitHiragana
                {
                    let raw = self.romaji.raw().to_string();
                    let text = self.current_hiragana();
                    self.learning.record(&raw, &text);
                    self.reset_composition();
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
                let raw = self.romaji.raw().to_string();
                let text = self
                    .candidates
                    .get(self.selected_index)
                    .map(|c| c.text.clone())
                    .unwrap_or_else(|| self.current_hiragana());
                self.learning.record(&raw, &text);
                self.reset_composition();
                ImeAction::Commit {
                    text,
                    view: self.view(),
                }
            }
            KeyCode::F10
                if !event.modifiers.shift && !event.modifiers.ctrl && !event.modifiers.alt =>
            {
                let text = self.romaji.raw().to_string();
                self.reset_composition();
                ImeAction::Commit {
                    text,
                    view: self.view(),
                }
            }
            // Esc cancels conversion and reverts preedit to raw romaji (SPEC.md §3.3).
            KeyCode::Escape => {
                self.candidates.clear();
                self.selected_index = 0;
                self.showing_raw_romaji = true;
                self.phase = ImePhase::Composing;
                ImeAction::Updated(self.view())
            }
            // Backspace during conversion deletes one kana unit from the reading and returns
            // to Composing (or Empty if the reading becomes empty).
            KeyCode::Backspace => {
                self.candidates.clear();
                self.selected_index = 0;
                self.showing_raw_romaji = false;
                self.romaji.backspace_kana();
                if self.romaji.is_empty() {
                    self.reset_composition();
                } else {
                    self.lattice_result = Some(self.romaji.decode());
                    self.selected_romaji_index = 0;
                    self.phase = ImePhase::Composing;
                }
                ImeAction::Updated(self.view())
            }
            KeyCode::Char(ch)
                if ch.is_ascii_graphic() && !event.modifiers.ctrl && !event.modifiers.alt =>
            {
                let prev_raw = self.romaji.raw().to_string();
                let committed = self
                    .candidates
                    .get(self.selected_index)
                    .map(|c| c.text.clone())
                    .unwrap_or_else(|| self.current_hiragana());
                self.learning.record(&prev_raw, &committed);
                self.reset_composition();

                let decoded = self.romaji.push_char(ch);
                self.lattice_result = Some(decoded);
                self.selected_romaji_index = 0;
                self.showing_raw_romaji = false;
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
        let reading = self.current_hiragana();
        if reading.is_empty() {
            self.reset_composition();
            return ImeAction::Updated(self.view());
        }

        let raw_romaji = self.romaji.raw().to_string();
        let best_cost = self.current_best_cost();
        let suspicious = self.current_is_suspicious();

        // SPEC.md §3.5: Check learning dictionary first for exact romaji matches.
        let learned = self.learning.lookup(&raw_romaji);

        // SPEC.md §3.4: Fast path for cost == 0.0 -> do NOT attach raw_romaji.
        // Consume any one-shot live form context supplied by the frontend (TSF only)
        // when `engine.use_left_context = true`. Never accumulated internally across commits.
        let live_ctx = self.live_left_context.take();
        let req = ConversionRequest {
            reading: reading.clone(),
            left_context: if self.use_left_context {
                live_ctx.unwrap_or_default()
            } else {
                String::new()
            },
            max_candidates: self.max_candidates,
            raw_romaji: if suspicious {
                Some(raw_romaji.clone())
            } else {
                None
            },
            romaji_cost: if suspicious { best_cost } else { 0.0 },
        };

        // Fast-path commit when immediately committing and a learned entry exists?
        // Still invoke engine unless engine is skipped, or merge learned ahead of engine candidates.
        match self.engine.convert(&req) {
            Ok(result) => {
                let mut jp_cands: Vec<ConversionCandidate> =
                    Vec::with_capacity(self.max_candidates);
                for text in learned {
                    if !jp_cands.iter().any(|c| c.text == text) {
                        jp_cands.push(ConversionCandidate::with_annotation(text, "learned"));
                    }
                }
                let learned_count = jp_cands.len();
                for cand in result.candidates {
                    if !jp_cands.iter().any(|c| c.text == cand.text) {
                        jp_cands.push(cand);
                    }
                }
                jp_cands.truncate(self.max_candidates.max(1));

                let mut merged: Vec<ConversionCandidate> =
                    Vec::with_capacity(jp_cands.len() + 2);
                let push_unique =
                    |dst: &mut Vec<ConversionCandidate>, cand: ConversionCandidate| {
                        if !dst.iter().any(|c| c.text == cand.text) {
                            dst.push(cand);
                        }
                    };

                if self.english_candidates && is_english_candidate_eligible(&raw_romaji) {
                    let lookup = lookup_english_word(&raw_romaji);
                    let placement = classify_english_placement(&raw_romaji, best_cost, lookup);
                    let eng_cands: Vec<ConversionCandidate> =
                        build_english_candidates(&raw_romaji, lookup)
                            .into_iter()
                            .map(|t| ConversionCandidate::with_annotation(t, "english"))
                            .collect();

                    match placement {
                        EnglishPlacement::PromoteTop => {
                            // User-learned entries stay ahead of automatic English promotion.
                            for c in jp_cands.iter().take(learned_count).cloned() {
                                push_unique(&mut merged, c);
                            }
                            for c in eng_cands {
                                push_unique(&mut merged, c);
                            }
                            for c in jp_cands.into_iter().skip(learned_count) {
                                push_unique(&mut merged, c);
                            }
                        }
                        EnglishPlacement::SecondAfterTopJapanese => {
                            // Keep top Japanese/learned candidate at #1, place English at #2.
                            let split = learned_count.max(1).min(jp_cands.len());
                            for c in jp_cands.iter().take(split).cloned() {
                                push_unique(&mut merged, c);
                            }
                            for c in eng_cands {
                                push_unique(&mut merged, c);
                            }
                            for c in jp_cands.into_iter().skip(split) {
                                push_unique(&mut merged, c);
                            }
                        }
                        EnglishPlacement::AppendEnd => {
                            // Preserve all Japanese candidates and append raw ASCII at the end.
                            for c in jp_cands {
                                push_unique(&mut merged, c);
                            }
                            for c in eng_cands {
                                push_unique(&mut merged, c);
                            }
                        }
                    }
                } else {
                    merged = jp_cands;
                }

                if merged.is_empty() {
                    return ImeAction::ConversionError {
                        message: format!("engine {} returned no candidates", self.engine.name()),
                        view: self.view(),
                    };
                }

                if commit_immediately {
                    let text = merged[0].text.clone();
                    self.learning.record(&raw_romaji, &text);
                    self.reset_composition();
                    ImeAction::Commit {
                        text,
                        view: self.view(),
                    }
                } else {
                    self.candidates = merged;
                    self.selected_index = 0;
                    self.phase = ImePhase::Converting;
                    ImeAction::Updated(self.view())
                }
            }
            Err(err) => ImeAction::ConversionError {
                message: err.to_string(),
                view: self.view(),
            },
        }
    }
}

#[cfg(test)]
mod tests {
    use std::sync::{Arc, Mutex};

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

    struct RecordingEngine {
        requests: Arc<Mutex<Vec<ConversionRequest>>>,
    }

    impl ConversionEngine for RecordingEngine {
        fn name(&self) -> &str {
            "RecordingEngine"
        }

        fn convert(&self, req: &ConversionRequest) -> Result<ConversionResult, ConversionError> {
            self.requests.lock().unwrap().push(req.clone());
            FixedDummyEngine::new().convert(req)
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
        assert_eq!(session.view().romaji_candidates.len(), 3);
        assert!(!session.view().is_suspicious);

        match session.handle_key(KeyEvent::key(KeyCode::Enter)) {
            ImeAction::Commit { text, view } => {
                assert_eq!(text, "日本語");
                assert_eq!(view.phase, ImePhase::Empty);
            }
            other => panic!("expected Commit, got {other:?}"),
        }
        assert!(!session.use_left_context());
        assert_eq!(session.left_context(), "");
    }

    #[test]
    fn tab_and_arrows_switch_three_dp_candidates_during_composing() {
        let mut session = ImeSession::new(Box::new(FixedDummyEngine::new()));
        type_ascii(&mut session, "tsuzuri");
        assert_eq!(session.view().selected_romaji_index, 0);
        assert_eq!(session.view().hiragana, "つずり");

        // Tab moves to candidate 1 (つづり, variant cost 0.1)
        session.handle_key(KeyEvent::key(KeyCode::Tab));
        assert_eq!(session.view().selected_romaji_index, 1);
        assert_eq!(session.view().hiragana, "つづり");

        // Down moves to candidate 2
        session.handle_key(KeyEvent::key(KeyCode::Down));
        assert_eq!(session.view().selected_romaji_index, 2);

        // Up returns to candidate 1
        session.handle_key(KeyEvent::key(KeyCode::Up));
        assert_eq!(session.view().selected_romaji_index, 1);
        assert_eq!(session.view().hiragana, "つづり");
    }

    #[test]
    fn space_convert_cycles_candidates_and_commits() {
        let mut session = ImeSession::new(Box::new(FixedDummyEngine::new()));
        type_ascii(&mut session, "tsuduri");
        assert_eq!(session.view().hiragana, "つづり");

        let action = session.handle_key(KeyEvent::key(KeyCode::Space));
        match action {
            ImeAction::Updated(view) => {
                assert_eq!(view.phase, ImePhase::Converting);
                assert_eq!(view.preedit_text(), "綴り");
                assert!(view.candidates.len() >= 2);
            }
            other => panic!("expected Updated, got {other:?}"),
        }

        let action = session.handle_key(KeyEvent::key(KeyCode::Space));
        match action {
            ImeAction::Updated(view) => {
                assert_eq!(view.selected_index, 1);
                assert_eq!(view.preedit_text(), "つづり");
            }
            other => panic!("expected Updated, got {other:?}"),
        }

        let action = session.handle_key(KeyEvent::key(KeyCode::Up));
        match action {
            ImeAction::Updated(view) => {
                assert_eq!(view.selected_index, 0);
                assert_eq!(view.preedit_text(), "綴り");
            }
            other => panic!("expected Updated, got {other:?}"),
        }

        match session.handle_key(KeyEvent::key(KeyCode::Enter)) {
            ImeAction::Commit { text, view } => {
                assert_eq!(text, "綴り");
                assert_eq!(view.phase, ImePhase::Empty);
            }
            other => panic!("expected Commit, got {other:?}"),
        }
    }

    #[test]
    fn escape_reverts_to_raw_romaji_then_clears() {
        let mut session = ImeSession::new(Box::new(FixedDummyEngine::new()));
        type_ascii(&mut session, "nihongo");
        session.handle_key(KeyEvent::key(KeyCode::Convert));
        assert_eq!(session.phase(), ImePhase::Converting);

        // First Esc cancels conversion and reverts preedit to raw romaji (SPEC.md §3.3).
        session.handle_key(KeyEvent::key(KeyCode::Escape));
        assert_eq!(session.phase(), ImePhase::Composing);
        assert!(session.view().showing_raw_romaji);
        assert_eq!(session.view().preedit_text(), "nihongo");

        // Second Esc clears to Empty.
        session.handle_key(KeyEvent::key(KeyCode::Escape));
        assert_eq!(session.phase(), ImePhase::Empty);
        assert_eq!(session.view().raw_romaji, "");
    }

    #[test]
    fn backspace_updates_raw_buffer_and_returns_to_empty() {
        let mut session = ImeSession::new(Box::new(FixedDummyEngine::new()));
        type_ascii(&mut session, "ka");
        assert_eq!(session.view().hiragana, "か");

        session.handle_key(KeyEvent::key(KeyCode::Backspace));
        assert_eq!(session.view().raw_romaji, "k");
        assert_eq!(session.phase(), ImePhase::Composing);

        session.handle_key(KeyEvent::key(KeyCode::Backspace));
        assert_eq!(session.phase(), ImePhase::Empty);
    }

    #[test]
    fn converting_backspace_deletes_one_kana_and_post_commit_backspace_passes_through() {
        let mut session = ImeSession::new(Box::new(FixedDummyEngine::new()));
        type_ascii(&mut session, "nihongo");
        session.handle_key(KeyEvent::key(KeyCode::Space));
        assert_eq!(session.phase(), ImePhase::Converting);
        assert_eq!(session.view().preedit_text(), "日本語");

        // Backspace during Converting deletes 1 kana ("ご") and returns to Composing ("にほん").
        match session.handle_key(KeyEvent::key(KeyCode::Backspace)) {
            ImeAction::Updated(view) => {
                assert_eq!(view.phase, ImePhase::Composing);
                assert_eq!(view.hiragana, "にほん");
                assert_eq!(view.raw_romaji, "nihon");
            }
            other => panic!("expected Updated(Composing), got {other:?}"),
        }

        // Shift+Enter commits "にほん" directly.
        match session.handle_key(KeyEvent::with_modifiers(KeyCode::Enter, Modifiers::shift())) {
            ImeAction::Commit { text, view } => {
                assert_eq!(text, "にほん");
                assert_eq!(view.phase, ImePhase::Empty);
            }
            other => panic!("expected Commit(にほん), got {other:?}"),
        }

        // Post-commit Backspace on Empty MUST PassThrough to the app.
        assert_eq!(
            session.handle_key(KeyEvent::key(KeyCode::Backspace)),
            ImeAction::PassThrough
        );

        // Single-kana Converting + Backspace returns all the way to Empty.
        type_ascii(&mut session, "ka");
        session.handle_key(KeyEvent::key(KeyCode::Space));
        assert_eq!(session.phase(), ImePhase::Converting);
        match session.handle_key(KeyEvent::key(KeyCode::Backspace)) {
            ImeAction::Updated(view) => {
                assert_eq!(view.phase, ImePhase::Empty);
                assert_eq!(view.raw_romaji, "");
            }
            other => panic!("expected Updated(Empty), got {other:?}"),
        }
    }

    #[test]
    fn focus_change_discards_uncommitted_composition_and_clears_left_context() {
        let mut session = ImeSession::new(Box::new(FixedDummyEngine::new()))
            .with_use_left_context(true);
        // Field A: uncommitted "nihongo" + transient live form context
        type_ascii(&mut session, "nihongo");
        session.set_live_left_context(Some("前の欄"));
        assert_eq!(session.phase(), ImePhase::Composing);
        assert_eq!(session.left_context(), "前の欄");
        assert!(session.reset_for_focus_change());
        assert_eq!(session.phase(), ImePhase::Empty);
        assert_eq!(session.view().raw_romaji, "");
        assert_eq!(session.left_context(), "");

        // Field B: type "tsuduri" + Enter -> only field B text is committed;
        // nothing is accumulated internally in `left_context`.
        type_ascii(&mut session, "tsuduri");
        match session.handle_key(KeyEvent::key(KeyCode::Enter)) {
            ImeAction::Commit { text, .. } => assert_eq!(text, "綴り"),
            other => panic!("expected Commit(綴り), got {other:?}"),
        }
        assert_eq!(session.left_context(), "");

        // Moving to field C leaves composition & context empty.
        assert!(!session.reset_for_focus_change());
        assert_eq!(session.left_context(), "");
        type_ascii(&mut session, "nihongo");
        match session.handle_key(KeyEvent::key(KeyCode::Enter)) {
            ImeAction::Commit { text, .. } => assert_eq!(text, "日本語"),
            other => panic!("expected Commit(日本語), got {other:?}"),
        }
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

    #[test]
    fn raw_romaji_passed_to_engine_only_when_dp_cost_is_positive() {
        let log = Arc::new(Mutex::new(Vec::new()));
        let mut session = ImeSession::new(Box::new(RecordingEngine {
            requests: Arc::clone(&log),
        }));

        // 1. Clean input (cost == 0.0): raw_romaji MUST be None.
        type_ascii(&mut session, "nihongo");
        assert!(!session.view().is_suspicious);
        session.handle_key(KeyEvent::key(KeyCode::Enter));

        // 2. Typo input (cost > 0.0): raw_romaji MUST be Some("nihongp").
        type_ascii(&mut session, "nihongp");
        assert!(session.view().is_suspicious);
        session.handle_key(KeyEvent::key(KeyCode::Enter));

        let reqs = log.lock().unwrap();
        assert_eq!(reqs.len(), 2);
        assert_eq!(reqs[0].reading, "にほんご");
        assert_eq!(reqs[0].raw_romaji, None);
        assert_eq!(reqs[0].romaji_cost, 0.0);

        assert_eq!(reqs[1].reading, "にほんご");
        assert_eq!(reqs[1].raw_romaji.as_deref(), Some("nihongp"));
        assert!(reqs[1].romaji_cost > 0.0);
    }

    #[test]
    fn learning_dictionary_prioritizes_previously_committed_candidate() {
        let mut session = ImeSession::new(Box::new(FixedDummyEngine::new()));

        // First time: select candidate #2 ("返還") for "henkan" and commit.
        type_ascii(&mut session, "henkan");
        session.handle_key(KeyEvent::key(KeyCode::Space));
        session.handle_key(KeyEvent::key(KeyCode::Space)); // candidate index 1 -> "返還"
        match session.handle_key(KeyEvent::key(KeyCode::Enter)) {
            ImeAction::Commit { text, .. } => assert_eq!(text, "返還"),
            other => panic!("expected Commit 返還, got {other:?}"),
        }

        // Second time: typing "henkan" + Enter immediately prioritizes learned "返還"!
        type_ascii(&mut session, "henkan");
        match session.handle_key(KeyEvent::key(KeyCode::Enter)) {
            ImeAction::Commit { text, .. } => assert_eq!(text, "返還"),
            other => panic!("expected learned Commit 返還, got {other:?}"),
        }
    }

    #[test]
    fn left_context_is_never_accumulated_internally_and_uses_live_form_text_only_when_enabled() {
        use crate::converter::{build_jinen_zenz_prompt, JINEN_ZENZ_CONTEXT_TAG};

        // 1. Default (use_left_context = false): even if live form text is provided,
        //    ConversionRequest.left_context MUST remain empty.
        let default_log = Arc::new(Mutex::new(Vec::new()));
        let mut default_session = ImeSession::new(Box::new(RecordingEngine {
            requests: Arc::clone(&default_log),
        }));
        type_ascii(&mut default_session, "nihongo");
        default_session.set_live_left_context(Some("前の文"));
        match default_session.handle_key(KeyEvent::key(KeyCode::Enter)) {
            ImeAction::Commit { text, .. } => assert_eq!(text, "日本語"),
            other => panic!("expected Commit(日本語), got {other:?}"),
        }
        type_ascii(&mut default_session, "tsuduri");
        default_session.set_live_left_context(Some("日本語"));
        match default_session.handle_key(KeyEvent::key(KeyCode::Enter)) {
            ImeAction::Commit { text, .. } => assert_eq!(text, "綴り"),
            other => panic!("expected Commit(綴り), got {other:?}"),
        }

        let reqs = default_log.lock().unwrap();
        assert_eq!(reqs.len(), 2);
        assert_eq!(reqs[0].left_context, "");
        assert_eq!(reqs[1].left_context, "");
        let prompt2 = build_jinen_zenz_prompt(&reqs[1]);
        assert!(
            !prompt2.contains(JINEN_ZENZ_CONTEXT_TAG) && !prompt2.contains("日本語"),
            "default jinen_zenz prompt must not include previous sentence or \\uEE02: {prompt2:?}"
        );

        // 2. Opt-in (use_left_context = true):
        //    - Committing sentence 1 does NOT internally accumulate left_context.
        //    - Only explicit live form text (e.g. from TSF ITfContext) is passed, and
        //      an empty form produces empty left_context.
        let enabled_log = Arc::new(Mutex::new(Vec::new()));
        let mut enabled_session = ImeSession::new(Box::new(RecordingEngine {
            requests: Arc::clone(&enabled_log),
        }))
        .with_use_left_context(true);

        // Sentence 1 with empty form -> empty left_context
        type_ascii(&mut enabled_session, "nihongo");
        let _ = enabled_session.handle_key(KeyEvent::key(KeyCode::Enter));

        // Sentence 2 WITHOUT live form context (e.g. hook or cleared form) -> STILL empty!
        type_ascii(&mut enabled_session, "tsuduri");
        let _ = enabled_session.handle_key(KeyEvent::key(KeyCode::Enter));

        // Sentence 3 WITH live form text (multiline -> only current line, capped at 64 chars)
        type_ascii(&mut enabled_session, "henkan");
        enabled_session.set_live_left_context(Some("1行目\n今日は"));
        let _ = enabled_session.handle_key(KeyEvent::key(KeyCode::Enter));

        let enabled_reqs = enabled_log.lock().unwrap();
        assert_eq!(enabled_reqs.len(), 3);
        assert_eq!(enabled_reqs[0].left_context, "");
        assert_eq!(
            enabled_reqs[1].left_context, "",
            "must never accumulate previous commits internally"
        );
        assert_eq!(enabled_reqs[2].left_context, "今日は");
        let enabled_prompt3 = build_jinen_zenz_prompt(&enabled_reqs[2]);
        assert!(
            enabled_prompt3.starts_with(&format!("{JINEN_ZENZ_CONTEXT_TAG}今日は")),
            "opt-in live form context should be passed to jinen_zenz prompt: {enabled_prompt3:?}"
        );

        // Truncation check: > 64 chars keeps only trailing 64 chars on the current line.
        let long_line = "あ".repeat(80);
        assert_eq!(extract_live_left_context(&long_line).chars().count(), 64);
    }

    #[test]
    fn consecutive_sentences_do_not_echo_previous_text_by_default() {
        /// Simulates a left-context-free fine-tuned model that echoes `req.left_context`
        /// whenever non-empty left context is supplied.
        struct EchoingOnLeftContextEngine {
            seen_left_contexts: Arc<Mutex<Vec<String>>>,
        }

        impl ConversionEngine for EchoingOnLeftContextEngine {
            fn name(&self) -> &str {
                "EchoingOnLeftContextMock"
            }

            fn convert(
                &self,
                req: &ConversionRequest,
            ) -> Result<ConversionResult, ConversionError> {
                self.seen_left_contexts
                    .lock()
                    .unwrap()
                    .push(req.left_context.clone());
                let mut res = FixedDummyEngine::new().convert(req)?;
                if !req.left_context.is_empty() {
                    for c in &mut res.candidates {
                        c.text = format!("{}{}", req.left_context, c.text);
                    }
                }
                Ok(res)
            }
        }

        let seen = Arc::new(Mutex::new(Vec::new()));
        let mut session = ImeSession::new(Box::new(EchoingOnLeftContextEngine {
            seen_left_contexts: Arc::clone(&seen),
        }));

        // Commit 3 sentences consecutively in the same field (no focus change).
        type_ascii(&mut session, "nihongo");
        let out1 = match session.handle_key(KeyEvent::key(KeyCode::Enter)) {
            ImeAction::Commit { text, .. } => text,
            other => panic!("expected Commit 1, got {other:?}"),
        };
        assert_eq!(out1, "日本語");

        type_ascii(&mut session, "tsuduri");
        let out2 = match session.handle_key(KeyEvent::key(KeyCode::Enter)) {
            ImeAction::Commit { text, .. } => text,
            other => panic!("expected Commit 2, got {other:?}"),
        };
        assert_eq!(out2, "綴り");
        assert!(!out2.contains("日本語"));

        type_ascii(&mut session, "henkan");
        let out3 = match session.handle_key(KeyEvent::key(KeyCode::Enter)) {
            ImeAction::Commit { text, .. } => text,
            other => panic!("expected Commit 3, got {other:?}"),
        };
        assert_eq!(out3, "変換");
        assert!(!out3.contains("日本語") && !out3.contains("綴り"));

        assert_eq!(
            *seen.lock().unwrap(),
            vec![String::new(), String::new(), String::new()]
        );
    }

    #[test]
    fn navigation_delete_and_ctrl_shortcuts_discard_composition_and_pass_through() {
        let mut session = ImeSession::new(Box::new(FixedDummyEngine::new()))
            .with_use_left_context(true);

        // Commit A -> nothing accumulated internally in left_context
        type_ascii(&mut session, "nihongo");
        assert!(matches!(
            session.handle_key(KeyEvent::key(KeyCode::Enter)),
            ImeAction::Commit { ref text, .. } if text == "日本語"
        ));
        assert_eq!(session.left_context(), "");

        // External select-all + Delete (Ctrl+A, Delete) clears any transient context and passes through
        session.set_live_left_context(Some("日本語"));
        assert_eq!(
            session.handle_key(KeyEvent::with_modifiers(KeyCode::Char('a'), Modifiers::ctrl())),
            ImeAction::PassThrough
        );
        assert_eq!(session.left_context(), "");
        assert_eq!(
            session.handle_key(KeyEvent::key(KeyCode::Delete)),
            ImeAction::PassThrough
        );

        // While Composing, Left / Right / Home / End / PageUp / PageDown / Delete / Ctrl+A
        // MUST discard uncommitted romaji & left_context and return PassThrough.
        let reset_events = [
            KeyEvent::key(KeyCode::Left),
            KeyEvent::key(KeyCode::Right),
            KeyEvent::key(KeyCode::Home),
            KeyEvent::key(KeyCode::End),
            KeyEvent::key(KeyCode::PageUp),
            KeyEvent::key(KeyCode::PageDown),
            KeyEvent::key(KeyCode::Delete),
            KeyEvent::with_modifiers(KeyCode::Char('a'), Modifiers::ctrl()),
            KeyEvent::with_modifiers(KeyCode::Char('c'), Modifiers::ctrl()),
            KeyEvent::with_modifiers(KeyCode::Char('v'), Modifiers::ctrl()),
            KeyEvent::with_modifiers(KeyCode::Char('x'), Modifiers::ctrl()),
        ];
        for ev in reset_events {
            type_ascii(&mut session, "nihon");
            assert_eq!(session.phase(), ImePhase::Composing);
            assert_eq!(session.handle_key(ev), ImeAction::PassThrough);
            assert_eq!(session.phase(), ImePhase::Empty);
            assert_eq!(session.view().raw_romaji, "");
            assert_eq!(session.left_context(), "");
        }

        // After discarding, typing B ("tsuduri" + Enter) produces ONLY "綴り" (no stale "nihon").
        type_ascii(&mut session, "tsuduri");
        match session.handle_key(KeyEvent::key(KeyCode::Enter)) {
            ImeAction::Commit { text, .. } => assert_eq!(text, "綴り"),
            other => panic!("expected Commit(綴り), got {other:?}"),
        }
    }

    #[test]
    fn english_dictionary_words_appear_as_top_candidates_and_keep_japanese_candidates() {
        let mut session = ImeSession::new(Box::new(FixedDummyEngine::new()));

        // "google" -> Space shows "google" and "Google" ahead of Japanese candidates,
        // without dropping Japanese candidates.
        type_ascii(&mut session, "google");
        assert_eq!(session.view().composing_english_candidate.as_deref(), Some("google"));

        match session.handle_key(KeyEvent::key(KeyCode::Space)) {
            ImeAction::Updated(view) => {
                assert_eq!(view.phase, ImePhase::Converting);
                let texts: Vec<&str> = view.candidates.iter().map(|c| c.text.as_str()).collect();
                assert_eq!(texts[0], "google");
                assert_eq!(texts[1], "Google");
                assert_eq!(view.candidates[0].annotation.as_deref(), Some("english"));
                assert!(
                    texts.len() >= 3,
                    "Japanese candidates must remain present alongside English: {texts:?}"
                );
            }
            other => panic!("expected Updated(Converting), got {other:?}"),
        }

        // Tab selects "Google" and Enter commits "Google".
        session.handle_key(KeyEvent::key(KeyCode::Tab));
        match session.handle_key(KeyEvent::key(KeyCode::Enter)) {
            ImeAction::Commit { text, .. } => assert_eq!(text, "Google"),
            other => panic!("expected Commit(Google), got {other:?}"),
        }

        // Fresh session: typing "python", "github", "wifi" + Enter commits exact English directly.
        for word in ["google", "python", "github", "wifi"] {
            let mut s = ImeSession::new(Box::new(FixedDummyEngine::new()));
            type_ascii(&mut s, word);
            match s.handle_key(KeyEvent::key(KeyCode::Enter)) {
                ImeAction::Commit { text, .. } => assert_eq!(text, word),
                other => panic!("expected Commit({word}), got {other:?}"),
            }
        }
    }

    #[test]
    fn composing_tab_can_select_english_candidate_and_enter_commits_it() {
        let mut session = ImeSession::new(Box::new(FixedDummyEngine::new()));
        type_ascii(&mut session, "google");
        assert_eq!(session.view().selected_romaji_index, 0);

        // 3 DP candidates (0, 1, 2) + 4th [英字] slot (3)
        session.handle_key(KeyEvent::key(KeyCode::Tab)); // 1
        session.handle_key(KeyEvent::key(KeyCode::Tab)); // 2
        session.handle_key(KeyEvent::key(KeyCode::Tab)); // 3 -> "google"
        assert_eq!(session.view().selected_romaji_index, 3);
        assert_eq!(session.view().preedit_text(), "google");

        match session.handle_key(KeyEvent::key(KeyCode::Enter)) {
            ImeAction::Commit { text, view } => {
                assert_eq!(text, "google");
                assert_eq!(view.phase, ImePhase::Empty);
            }
            other => panic!("expected Commit(google), got {other:?}"),
        }
    }

    #[test]
    fn unknown_ascii_brand_is_appended_to_converting_candidates_and_selectable() {
        // Even with tight max_candidates = 3, Japanese candidates remain AND raw ASCII is appended.
        let mut session =
            ImeSession::new(Box::new(FixedDummyEngine::new())).with_max_candidates(3);
        type_ascii(&mut session, "fogrex");

        let view = match session.handle_key(KeyEvent::key(KeyCode::Space)) {
            ImeAction::Updated(v) => v,
            other => panic!("expected Updated, got {other:?}"),
        };
        let last_idx = view.candidates.len() - 1;
        assert_eq!(view.candidates[last_idx].text, "fogrex");
        assert_eq!(
            view.candidates[last_idx].annotation.as_deref(),
            Some("english")
        );
        // Up wraps directly from 0 to the appended raw ASCII candidate at the end.
        session.handle_key(KeyEvent::key(KeyCode::Up));
        assert_eq!(session.view().selected_index, last_idx);
        match session.handle_key(KeyEvent::key(KeyCode::Enter)) {
            ImeAction::Commit { text, .. } => assert_eq!(text, "fogrex"),
            other => panic!("expected Commit(fogrex), got {other:?}"),
        }
    }

    #[test]
    fn f10_immediately_commits_raw_ascii_and_passes_through_when_empty() {
        let mut session = ImeSession::new(Box::new(FixedDummyEngine::new()));
        // Empty -> PassThrough
        assert_eq!(
            session.handle_key(KeyEvent::key(KeyCode::F10)),
            ImeAction::PassThrough
        );

        // Composing -> immediate raw ASCII commit (even for Japanese romaji or unknown word)
        type_ascii(&mut session, "mytool");
        match session.handle_key(KeyEvent::key(KeyCode::F10)) {
            ImeAction::Commit { text, view } => {
                assert_eq!(text, "mytool");
                assert_eq!(view.phase, ImePhase::Empty);
            }
            other => panic!("expected Commit(mytool), got {other:?}"),
        }

        // Converting -> immediate raw ASCII commit
        type_ascii(&mut session, "nihongo");
        session.handle_key(KeyEvent::key(KeyCode::Space));
        assert_eq!(session.phase(), ImePhase::Converting);
        match session.handle_key(KeyEvent::key(KeyCode::F10)) {
            ImeAction::Commit { text, view } => {
                assert_eq!(text, "nihongo");
                assert_eq!(view.phase, ImePhase::Empty);
            }
            other => panic!("expected Commit(nihongo), got {other:?}"),
        }

        // F10 must NOT pollute learning dictionary: next "nihongo"+Enter still commits "日本語"!
        type_ascii(&mut session, "nihongo");
        match session.handle_key(KeyEvent::key(KeyCode::Enter)) {
            ImeAction::Commit { text, .. } => assert_eq!(text, "日本語"),
            other => panic!("expected Commit(日本語), got {other:?}"),
        }
    }

    #[test]
    fn mixed_english_and_japanese_flow_and_english_candidates_toggle() {
        let mut session = ImeSession::new(Box::new(FixedDummyEngine::new()));

        // Flow 1: "google" + Enter -> "google", immediately followed by "nihongo" + Enter -> "日本語"
        type_ascii(&mut session, "google");
        match session.handle_key(KeyEvent::key(KeyCode::Enter)) {
            ImeAction::Commit { text, .. } => assert_eq!(text, "google"),
            other => panic!("expected Commit(google), got {other:?}"),
        }
        type_ascii(&mut session, "nihongo");
        match session.handle_key(KeyEvent::key(KeyCode::Enter)) {
            ImeAction::Commit { text, .. } => assert_eq!(text, "日本語"),
            other => panic!("expected Commit(日本語), got {other:?}"),
        }

        // Flow 2: "google" + Space -> start typing "tenki" -> auto-commits "google" and composes "てんき"
        type_ascii(&mut session, "google");
        session.handle_key(KeyEvent::key(KeyCode::Space));
        match session.handle_key(KeyEvent::char('t')) {
            ImeAction::Commit { text, view } => {
                assert_eq!(text, "google");
                assert_eq!(view.phase, ImePhase::Composing);
                assert_eq!(view.raw_romaji, "t");
            }
            other => panic!("expected Commit(google) + Composing, got {other:?}"),
        }
        type_ascii(&mut session, "enki");
        match session.handle_key(KeyEvent::key(KeyCode::Enter)) {
            ImeAction::Commit { text, .. } => assert_eq!(text, "天気"),
            other => panic!("expected Commit(天気), got {other:?}"),
        }

        // Ambiguous Japanese-valid English word ("make"): Enter commits Japanese, Space offers "make" at #2
        let mut amb = ImeSession::new(Box::new(FixedDummyEngine::new()));
        type_ascii(&mut amb, "make");
        let view = match amb.handle_key(KeyEvent::key(KeyCode::Space)) {
            ImeAction::Updated(v) => v,
            other => panic!("expected Updated, got {other:?}"),
        };
        assert_eq!(view.candidates[0].text, "まけ");
        assert_eq!(view.candidates[1].text, "make");
        assert_eq!(view.candidates[1].annotation.as_deref(), Some("english"));

        // Disabling english_candidates removes English candidates from Converting & Composing
        let mut disabled =
            ImeSession::new(Box::new(FixedDummyEngine::new())).with_english_candidates(false);
        type_ascii(&mut disabled, "google");
        assert!(disabled.view().composing_english_candidate.is_none());
        let view = match disabled.handle_key(KeyEvent::key(KeyCode::Space)) {
            ImeAction::Updated(v) => v,
            other => panic!("expected Updated, got {other:?}"),
        };
        assert!(!view.candidates.iter().any(|c| c.text == "google"));
    }
}
