//! Platform frontend boundary traits.
//!
//! Both the minimal Windows low-level hook frontend (`tsuzuri-win`) and the
//! future Windows TSF TIP COM in-proc DLL (`tsuzuri-tsf`) talk to `tsuzuri-core`
//! exclusively through [`TextOutputSink`], [`InputFrontend`], and
//! [`dispatch_key_event`].

use thiserror::Error;
use tracing::error;

use crate::state::{CompositionView, ImeAction, ImePhase, ImeSession, KeyEvent};

/// Errors produced by platform input/output frontends.
#[derive(Debug, Error)]
pub enum FrontendError {
    #[error("output sink error: {0}")]
    Output(String),
    #[error("input hook/platform error: {0}")]
    Platform(String),
}

/// Output boundary implemented by each UI/OS layer:
/// - `tsuzuri-win`: `SendInput(KEYEVENTF_UNICODE)` + console composition status
/// - `tsuzuri-tsf` (future): `ITfComposition` / `ITfRange::SetText` / `ITfDisplayAttributeProvider`
pub trait TextOutputSink {
    /// Emits finalized text into the active application.
    fn commit_text(&mut self, text: &str) -> Result<(), FrontendError>;

    /// Updates preedit / candidate UI with the latest composition snapshot.
    fn update_composition(&mut self, view: &CompositionView) -> Result<(), FrontendError>;

    /// Clears preedit / candidate UI when composition returns to `Empty`.
    fn clear_composition(&mut self) -> Result<(), FrontendError>;
}

/// Platform input loop abstraction (e.g. Win32 `WH_KEYBOARD_LL` loop, CLI simulator, or TSF bridge).
pub trait InputFrontend {
    fn name(&self) -> &str;
    fn run(&mut self, session: &mut ImeSession) -> Result<(), FrontendError>;
}

/// Shared key dispatch helper connecting any frontend to [`ImeSession`] and [`TextOutputSink`].
///
/// Returns `Ok(true)` if the frontend should consume (swallow) the key event,
/// or `Ok(false)` if the key event should pass through to the target application.
pub fn dispatch_key_event(
    session: &mut ImeSession,
    sink: &mut dyn TextOutputSink,
    event: KeyEvent,
) -> Result<bool, FrontendError> {
    let was_non_empty = session.phase() != ImePhase::Empty;
    match session.handle_key(event) {
        ImeAction::PassThrough => {
            if was_non_empty && session.phase() == ImePhase::Empty {
                sink.clear_composition()?;
            }
            Ok(false)
        }
        ImeAction::Updated(view) => {
            if view.phase == ImePhase::Empty {
                sink.clear_composition()?;
            } else {
                sink.update_composition(&view)?;
            }
            Ok(true)
        }
        ImeAction::Commit { text, view } => {
            sink.commit_text(&text)?;
            if view.phase == ImePhase::Empty {
                sink.clear_composition()?;
            } else {
                sink.update_composition(&view)?;
            }
            Ok(true)
        }
        ImeAction::ConversionError { message, view } => {
            error!(error = %message, "conversion engine failed");
            sink.update_composition(&view)?;
            Ok(true)
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::converter::FixedDummyEngine;
    use crate::state::KeyCode;

    #[derive(Default)]
    struct MockSink {
        committed: Vec<String>,
        updates: usize,
        clears: usize,
    }

    impl TextOutputSink for MockSink {
        fn commit_text(&mut self, text: &str) -> Result<(), FrontendError> {
            self.committed.push(text.to_string());
            Ok(())
        }

        fn update_composition(&mut self, _view: &CompositionView) -> Result<(), FrontendError> {
            self.updates += 1;
            Ok(())
        }

        fn clear_composition(&mut self) -> Result<(), FrontendError> {
            self.clears += 1;
            Ok(())
        }
    }

    #[test]
    fn dispatch_routes_passthrough_updates_and_commits() {
        let mut session = ImeSession::new(Box::new(FixedDummyEngine::new()));
        let mut sink = MockSink::default();

        // Enter on empty passes through
        assert!(!dispatch_key_event(&mut session, &mut sink, KeyEvent::key(KeyCode::Enter)).unwrap());

        for ch in "nihongo".chars() {
            assert!(dispatch_key_event(&mut session, &mut sink, KeyEvent::char(ch)).unwrap());
        }
        assert_eq!(sink.updates, 7);

        assert!(dispatch_key_event(&mut session, &mut sink, KeyEvent::key(KeyCode::Enter)).unwrap());
        assert_eq!(sink.committed, vec!["日本語"]);
        assert_eq!(sink.clears, 1);

        // Navigation/Delete during Composing clears sink composition AND returns false (PassThrough)
        assert!(dispatch_key_event(&mut session, &mut sink, KeyEvent::char('a')).unwrap());
        assert!(!dispatch_key_event(&mut session, &mut sink, KeyEvent::key(KeyCode::Delete)).unwrap());
        assert_eq!(sink.clears, 2);
        assert_eq!(session.phase(), ImePhase::Empty);
    }
}
