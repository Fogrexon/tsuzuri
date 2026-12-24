//! `tsuzuri-win` — Windows low-level keyboard hook + `SendInput` vertical-slice frontend.
//!
//! All Win32 API usage is strictly gated behind `#[cfg(windows)]` so that the
//! entire workspace builds cleanly on Linux (`cargo check --workspace`).

pub mod hook_policy;
pub mod simulator;

#[cfg(windows)]
pub mod win32_hook;
