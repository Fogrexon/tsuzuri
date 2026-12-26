//! `tsuzuri-win` — Windows low-level keyboard hook + `SendInput` vertical-slice frontend.
//!
//! All Win32 API usage is strictly gated behind `#[cfg(windows)]` so that the
//! entire workspace builds cleanly on Linux (`cargo check --workspace`).

pub mod hook_policy;
pub mod key_layout;
pub mod settings_model;
pub mod simulator;
pub mod single_instance;
pub mod ui_layout;

#[cfg(windows)]
pub mod candidate_ui;
#[cfg(windows)]
pub mod settings_ui;
#[cfg(windows)]
pub mod tray_ui;
#[cfg(windows)]
pub mod updater_win;
#[cfg(windows)]
pub mod win32_hook;
