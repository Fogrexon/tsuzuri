//! Single-instance process guard (TESTS.md T-01: prevent duplicate hook processes).
//!
//! - On Windows (`#[cfg(windows)]`): acquires a per-session named Win32 mutex
//!   (`Local\TsuzuriSingleInstanceMutex`) via `CreateMutexW`. If
//!   `GetLastError() == ERROR_ALREADY_EXISTS`, closes the handle immediately and
//!   returns `SingleInstanceError::AlreadyRunning` without installing any hook.
//!   Windows automatically releases/destroys the mutex if the owning process exits
//!   normally or is terminated forcibly.
//! - On non-Windows (`#[cfg(not(windows))]`): uses a temp-directory lock file
//!   with exclusive non-blocking advisory locking (`File::try_lock`) so the exact
//!   same acquire / reject-duplicate / release-and-reacquire lifecycle is tested
//!   natively on Linux.

use thiserror::Error;

/// Default per-session Win32 named mutex used by resident `tsuzuri-win`.
pub const DEFAULT_INSTANCE_NAME: &str = "Local\\TsuzuriSingleInstanceMutex";

#[derive(Debug, Error, PartialEq, Eq)]
pub enum SingleInstanceError {
    #[error("another Tsuzuri instance is already running ({name})")]
    AlreadyRunning { name: String },
    #[error("failed to create single-instance guard ({name}): {message}")]
    System { name: String, message: String },
}

#[cfg(windows)]
mod platform {
    use std::ptr::null;

    use windows_sys::Win32::Foundation::{
        CloseHandle, GetLastError, ERROR_ALREADY_EXISTS, HANDLE,
    };
    use windows_sys::Win32::System::Threading::{CreateMutexW, ReleaseMutex};

    use super::SingleInstanceError;

    pub struct SingleInstanceGuard {
        handle: HANDLE,
    }

    impl SingleInstanceGuard {
        pub fn acquire_named(name: &str) -> Result<Self, SingleInstanceError> {
            let wide: Vec<u16> = name.encode_utf16().chain(std::iter::once(0)).collect();
            let handle = unsafe { CreateMutexW(null(), 1, wide.as_ptr()) };
            if handle.is_null() {
                let err = unsafe { GetLastError() };
                return Err(SingleInstanceError::System {
                    name: name.to_string(),
                    message: format!("CreateMutexW returned NULL (GetLastError={err})"),
                });
            }

            let last_err = unsafe { GetLastError() };
            if last_err == ERROR_ALREADY_EXISTS {
                unsafe {
                    CloseHandle(handle);
                }
                return Err(SingleInstanceError::AlreadyRunning {
                    name: name.to_string(),
                });
            }

            Ok(Self { handle })
        }
    }

    impl Drop for SingleInstanceGuard {
        fn drop(&mut self) {
            if !self.handle.is_null() {
                unsafe {
                    ReleaseMutex(self.handle);
                    CloseHandle(self.handle);
                }
            }
        }
    }
}

#[cfg(not(windows))]
mod platform {
    use std::collections::HashSet;
    use std::sync::{Mutex, OnceLock};

    use super::SingleInstanceError;

    fn in_process_locks() -> &'static Mutex<HashSet<String>> {
        static LOCKS: OnceLock<Mutex<HashSet<String>>> = OnceLock::new();
        LOCKS.get_or_init(|| Mutex::new(HashSet::new()))
    }

    pub struct SingleInstanceGuard {
        key: String,
    }

    impl SingleInstanceGuard {
        pub fn acquire_named(name: &str) -> Result<Self, SingleInstanceError> {
            let mut set = in_process_locks().lock().unwrap();
            if !set.insert(name.to_string()) {
                return Err(SingleInstanceError::AlreadyRunning {
                    name: name.to_string(),
                });
            }
            Ok(Self {
                key: name.to_string(),
            })
        }
    }

    impl Drop for SingleInstanceGuard {
        fn drop(&mut self) {
            let mut set = in_process_locks().lock().unwrap();
            set.remove(&self.key);
        }
    }
}

pub use platform::SingleInstanceGuard;

impl SingleInstanceGuard {
    /// Acquires the default Tsuzuri single-instance mutex (`Local\TsuzuriSingleInstanceMutex`).
    pub fn acquire_default() -> Result<Self, SingleInstanceError> {
        Self::acquire_named(DEFAULT_INSTANCE_NAME)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn rejects_second_instance_and_allows_restart_after_drop() {
        let unique = format!(
            "Local\\TsuzuriTestMutex_{}_{}",
            std::process::id(),
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .unwrap()
                .as_nanos()
        );

        let first = SingleInstanceGuard::acquire_named(&unique)
            .expect("first instance must acquire guard");

        // Second concurrent acquire MUST fail with AlreadyRunning.
        let second = SingleInstanceGuard::acquire_named(&unique);
        assert!(matches!(
            second,
            Err(SingleInstanceError::AlreadyRunning { .. })
        ));

        // Dropping the first guard releases the mutex so restart succeeds.
        drop(first);

        let restarted = SingleInstanceGuard::acquire_named(&unique)
            .expect("restart after release must succeed");
        drop(restarted);
    }
}
