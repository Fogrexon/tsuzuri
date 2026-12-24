//! Cross-platform stdin simulator frontend for verifying the core IME pipeline
//! on Linux/macOS/Windows without installing a global keyboard hook.

use std::io::{self, BufRead, Write};

use tsuzuri_core::{
    dispatch_key_event, CompositionView, FrontendError, ImeSession, InputFrontend, KeyCode,
    KeyEvent, TextOutputSink,
};

#[derive(Default)]
struct ConsoleSink;

impl TextOutputSink for ConsoleSink {
    fn commit_text(&mut self, text: &str) -> Result<(), FrontendError> {
        println!("COMMIT => {text}");
        Ok(())
    }

    fn update_composition(&mut self, view: &CompositionView) -> Result<(), FrontendError> {
        if view.candidates.is_empty() {
            if view.showing_raw_romaji {
                println!("PREEDIT[RAW] => {}", view.raw_romaji);
            } else if view.is_suspicious {
                let dp: Vec<String> = view
                    .romaji_candidates
                    .iter()
                    .enumerate()
                    .map(|(i, c)| format!("{}:{}({:.1})", i + 1, c.hiragana, c.cost))
                    .collect();
                println!("PREEDIT[?] => {}  [{}]", view.preedit_text(), dp.join(" | "));
            } else {
                println!("PREEDIT => {}", view.preedit_text());
            }
        } else {
            let rendered: Vec<String> = view
                .candidates
                .iter()
                .enumerate()
                .map(|(idx, c)| {
                    if idx == view.selected_index {
                        format!("[{}:{}]", idx + 1, c.text)
                    } else {
                        format!("{}:{}", idx + 1, c.text)
                    }
                })
                .collect();
            println!("CANDIDATES => {}", rendered.join(" "));
        }
        Ok(())
    }

    fn clear_composition(&mut self) -> Result<(), FrontendError> {
        Ok(())
    }
}

/// Interactive line-based simulator (`romaji` + Enter -> conversion + commit).
pub struct SimulatorFrontend;

impl InputFrontend for SimulatorFrontend {
    fn name(&self) -> &str {
        "CliSimulator"
    }

    fn run(&mut self, session: &mut ImeSession) -> Result<(), FrontendError> {
        let mut sink = ConsoleSink;
        let stdin = io::stdin();
        let mut stdout = io::stdout();

        println!(
            "Tsuzuri CLI simulator (engine: {}). Type romaji and press Enter (empty line or EOF to quit).",
            session.engine_name()
        );

        for line_res in stdin.lock().lines() {
            let line = line_res.map_err(|e| FrontendError::Platform(e.to_string()))?;
            let trimmed = line.trim();
            if trimmed.is_empty() {
                break;
            }
            for ch in trimmed.chars() {
                let ev = if ch == ' ' {
                    KeyEvent::key(KeyCode::Space)
                } else {
                    KeyEvent::char(ch)
                };
                let _ = dispatch_key_event(session, &mut sink, ev)?;
            }
            let _ = dispatch_key_event(session, &mut sink, KeyEvent::key(KeyCode::Enter))?;
            let _ = stdout.flush();
        }

        Ok(())
    }
}
