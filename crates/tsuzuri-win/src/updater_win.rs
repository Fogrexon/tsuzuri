//! Windows auto-updater runtime: background 24h checker, UAC-elevated `/S`
//! installer execution, installed-version verification, backup & rollback,
//! and restart handoff (`#[cfg(windows)]`).

use std::env;
use std::fs;
use std::path::{Path, PathBuf};
use std::process::{Child, Command, ExitCode};
use std::ptr::null_mut;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};
use std::thread::{self, JoinHandle};
use std::time::{Duration, Instant};

use tracing::{error, info, warn};
use tsuzuri_core::{
    compute_file_sha256, evaluate_post_install_health_ex, now_epoch_secs, parse_cli_version_output,
    AvailableUpdate, PostInstallHealth, RollbackDecision, UpdateBackup, UpdateCheckOutcome,
    UpdateClient, UpdateConfig, UpdateError, UpdateState, CURRENT_APP_VERSION,
};
use windows_sys::Win32::Foundation::{CloseHandle, HWND, WAIT_OBJECT_0};
use windows_sys::Win32::System::Registry::{
    RegCloseKey, RegCreateKeyExW, RegOpenKeyExW, RegQueryValueExW, RegSetValueExW, HKEY,
    HKEY_CLASSES_ROOT, HKEY_LOCAL_MACHINE, KEY_READ, KEY_WOW64_64KEY, KEY_WRITE,
    REG_OPTION_NON_VOLATILE, REG_SZ,
};
use windows_sys::Win32::System::Threading::{
    GetExitCodeProcess, OpenProcess, WaitForSingleObject, INFINITE, PROCESS_SYNCHRONIZE,
};
use windows_sys::Win32::UI::Shell::{ShellExecuteExW, SEE_MASK_NOCLOSEPROCESS, SHELLEXECUTEINFOW};
use windows_sys::Win32::UI::WindowsAndMessaging::{
    MessageBoxW, PostMessageW, IDYES, MB_ICONERROR, MB_ICONINFORMATION, MB_ICONQUESTION, MB_OK,
    MB_YESNO, SW_HIDE, SW_SHOWNORMAL, WM_APP,
};

/// Posted to the tray host window when `UpdateState` changes (triggers balloon if available).
pub const WM_APP_UPDATE_NOTIFY: u32 = WM_APP + 120;
/// Posted to the tray host window when the update helper has launched and the app must exit cleanly.
pub const WM_APP_QUIT_FOR_UPDATE: u32 = WM_APP + 121;
/// Posted to the Settings window after an interactive update check completes so its status label refreshes.
pub const WM_APP_UPDATE_STATUS_REFRESH: u32 = WM_APP + 122;

fn to_wide_null(s: &str) -> Vec<u16> {
    s.encode_utf16().chain(std::iter::once(0)).collect()
}

fn show_message_box(hwnd: HWND, title: &str, body: &str, flags: u32) -> i32 {
    let t = to_wide_null(title);
    let b = to_wide_null(body);
    unsafe { MessageBoxW(hwnd, b.as_ptr(), t.as_ptr(), flags) }
}

/// Reads a `REG_SZ` string from a 64-bit registry key under `root`.
fn read_reg_sz_64(root: HKEY, subkey: &str, value_name: Option<&str>) -> Option<String> {
    unsafe {
        let subkey_w = to_wide_null(subkey);
        let mut hkey: HKEY = null_mut();
        let status = RegOpenKeyExW(
            root,
            subkey_w.as_ptr(),
            0,
            KEY_READ | KEY_WOW64_64KEY,
            &mut hkey,
        );
        if status != 0 {
            return None;
        }
        let val_w = value_name.map(to_wide_null);
        let val_ptr = val_w
            .as_ref()
            .map(|v| v.as_ptr())
            .unwrap_or(std::ptr::null());
        let mut reg_type: u32 = 0;
        let mut byte_len: u32 = 0;
        let q1 = RegQueryValueExW(
            hkey,
            val_ptr,
            null_mut(),
            &mut reg_type,
            null_mut(),
            &mut byte_len,
        );
        if q1 != 0 || reg_type != REG_SZ || byte_len < 2 {
            let _ = RegCloseKey(hkey);
            return None;
        }
        let mut buf = vec![0u16; (byte_len as usize + 1) / 2];
        let q2 = RegQueryValueExW(
            hkey,
            val_ptr,
            null_mut(),
            &mut reg_type,
            buf.as_mut_ptr() as *mut u8,
            &mut byte_len,
        );
        let _ = RegCloseKey(hkey);
        if q2 != 0 {
            return None;
        }
        let end = buf.iter().position(|&c| c == 0).unwrap_or(buf.len());
        let text = String::from_utf16_lossy(&buf[..end]).trim().to_string();
        if text.is_empty() {
            None
        } else {
            Some(text)
        }
    }
}

/// Writes a `REG_SZ` string into a 64-bit registry key under `HKEY_LOCAL_MACHINE`.
fn write_hklm_reg_sz_64(subkey: &str, value_name: &str, value: &str) -> Result<(), String> {
    unsafe {
        let subkey_w = to_wide_null(subkey);
        let mut hkey: HKEY = null_mut();
        let status = RegCreateKeyExW(
            HKEY_LOCAL_MACHINE,
            subkey_w.as_ptr(),
            0,
            std::ptr::null(),
            REG_OPTION_NON_VOLATILE,
            KEY_WRITE | KEY_WOW64_64KEY,
            std::ptr::null(),
            &mut hkey,
            null_mut(),
        );
        if status != 0 {
            return Err(format!(
                "HKLM\\{subkey} のオープン/作成に失敗しました (error={status})"
            ));
        }
        let name_w = to_wide_null(value_name);
        let val_w = to_wide_null(value);
        let byte_len = (val_w.len() * 2) as u32;
        let set_status = RegSetValueExW(
            hkey,
            name_w.as_ptr(),
            0,
            REG_SZ,
            val_w.as_ptr() as *const u8,
            byte_len,
        );
        let _ = RegCloseKey(hkey);
        if set_status != 0 {
            return Err(format!(
                "HKLM\\{subkey}\\{value_name} の書き込みに失敗しました (error={set_status})"
            ));
        }
        Ok(())
    }
}

/// Reads a `REG_SZ` string from 64-bit `HKLM\Software\Tsuzuri\<value_name>`.
pub fn read_hklm_tsuzuri_reg(value_name: &str) -> Option<String> {
    read_reg_sz_64(HKEY_LOCAL_MACHINE, "Software\\Tsuzuri", Some(value_name))
}

/// Resolves the currently registered TSF DLL path from 64-bit
/// `HKLM\Software\Tsuzuri\TsfDll` (written by NSIS >= 0.3.1 when locked DLL
/// side-by-side install is active), falling back to `<install_dir>\tsuzuri_tsf.dll`.
pub fn resolve_registered_tsf_dll(install_dir: &Path) -> PathBuf {
    if let Some(p) = read_hklm_tsuzuri_reg("TsfDll") {
        let pb = PathBuf::from(p);
        if !pb.as_os_str().is_empty() {
            return pb;
        }
    }
    install_dir.join("tsuzuri_tsf.dll")
}

/// Reads the registered COM `InprocServer32` path for `CLSID_TSUZURI_TIP`.
fn read_tsf_inproc_server32() -> Option<String> {
    read_reg_sz_64(
        HKEY_CLASSES_ROOT,
        "CLSID\\{7D3A6A21-4B8E-4E63-9C4D-1F2E8B5A7301}\\InprocServer32",
        None,
    )
    .map(|s| s.trim().trim_matches('"').to_string())
    .filter(|s| !s.is_empty())
}

/// Resolves the Tsuzuri installation directory (HKLM registry -> current exe parent dir).
pub fn resolve_install_dir() -> PathBuf {
    if let Some(dir) = read_hklm_tsuzuri_reg("InstallDir") {
        let p = PathBuf::from(dir);
        if p.exists() {
            return p;
        }
    }
    env::current_exe()
        .ok()
        .and_then(|p| p.parent().map(Path::to_path_buf))
        .unwrap_or_else(|| PathBuf::from(r"C:\Program Files\Tsuzuri"))
}

fn update_staging_dir() -> PathBuf {
    env::temp_dir().join("tsuzuri-update")
}

fn update_backup_dir() -> PathBuf {
    if let Ok(local) = env::var("LOCALAPPDATA") {
        if !local.trim().is_empty() {
            return PathBuf::from(local).join("tsuzuri").join("update-backup");
        }
    }
    env::temp_dir().join("tsuzuri-update-backup")
}

/// Launches an executable elevated via UAC (`ShellExecuteExW` with `"runas"`) and
/// waits for its completion, returning the process exit code.
fn run_elevated_and_wait(exe: &Path, args: &str, hide_window: bool) -> Result<i32, UpdateError> {
    let verb_w = to_wide_null("runas");
    let file_w = to_wide_null(&exe.display().to_string());
    let params_w = to_wide_null(args);

    unsafe {
        let mut sei: SHELLEXECUTEINFOW = std::mem::zeroed();
        sei.cbSize = std::mem::size_of::<SHELLEXECUTEINFOW>() as u32;
        sei.fMask = SEE_MASK_NOCLOSEPROCESS;
        sei.hwnd = null_mut();
        sei.lpVerb = verb_w.as_ptr();
        sei.lpFile = file_w.as_ptr();
        sei.lpParameters = params_w.as_ptr();
        sei.nShow = if hide_window { SW_HIDE } else { SW_SHOWNORMAL };

        if ShellExecuteExW(&mut sei) == 0 {
            let err = std::io::Error::last_os_error();
            return Err(UpdateError::ApplyFailed(format!(
                "昇格起動に失敗しました (UAC キャンセルまたは権限エラー): {err}"
            )));
        }

        if sei.hProcess.is_null() {
            return Err(UpdateError::ApplyFailed(
                "起動したインストーラのプロセスハンドルを取得できませんでした".to_string(),
            ));
        }

        let wait_res = WaitForSingleObject(sei.hProcess, INFINITE);
        let mut exit_code: u32 = 1;
        let got_code = GetExitCodeProcess(sei.hProcess, &mut exit_code) != 0;
        let _ = CloseHandle(sei.hProcess);

        if wait_res != WAIT_OBJECT_0 || !got_code {
            return Err(UpdateError::ApplyFailed(
                "インストーラの終了コードを取得できませんでした".to_string(),
            ));
        }
        Ok(exit_code as i32)
    }
}

/// Waits up to `timeout` for a process with `pid` to exit.
fn wait_for_pid_exit(pid: u32, timeout: Duration) {
    if pid == 0 {
        return;
    }
    unsafe {
        let handle = OpenProcess(PROCESS_SYNCHRONIZE, 0, pid);
        if handle.is_null() {
            return;
        }
        let _ = WaitForSingleObject(handle, timeout.as_millis().min(u32::MAX as u128) as u32);
        let _ = CloseHandle(handle);
    }
}

/// Checks the installed version from `HKLM\Software\Tsuzuri\Version`, falling back
/// to executing `<install_dir>\tsuzuri-win.exe --version`.
fn probe_installed_version(install_dir: &Path) -> Option<String> {
    if let Some(v) = read_hklm_tsuzuri_reg("Version") {
        return Some(v);
    }
    let exe = install_dir.join("tsuzuri-win.exe");
    if !exe.exists() {
        return None;
    }
    let out = Command::new(exe).arg("--version").output().ok()?;
    if !out.status.success() {
        return None;
    }
    let stdout = String::from_utf8_lossy(&out.stdout);
    parse_cli_version_output(&stdout)
}

/// Launches `<install_dir>\tsuzuri-win.exe` and checks it stays alive briefly
/// without crashing immediately on startup. Returns `Some(Child)` when alive.
fn launch_and_verify_app(install_dir: &Path, config_path: Option<&Path>) -> Option<Child> {
    let exe = install_dir.join("tsuzuri-win.exe");
    if !exe.exists() {
        return None;
    }
    let mut cmd = Command::new(&exe);
    if let Some(cfg) = config_path {
        cmd.arg("--config").arg(cfg);
    }
    let mut child = cmd.spawn().ok()?;
    let deadline = Instant::now() + Duration::from_secs(2);
    while Instant::now() < deadline {
        match child.try_wait() {
            Ok(Some(status)) => {
                warn!(status = %status, "newly installed tsuzuri-win exited prematurely");
                return None;
            }
            Ok(None) => thread::sleep(Duration::from_millis(200)),
            Err(_) => return None,
        }
    }
    Some(child)
}

fn quote_win_arg(s: &str) -> String {
    if !s.contains(' ') && !s.contains('\t') && !s.contains('"') {
        s.to_string()
    } else {
        format!("\"{}\"", s.replace('"', "\\\""))
    }
}

/// Arguments for the elevated `--rollback-elevated` helper mode.
#[derive(Debug, Clone)]
pub struct RollbackElevatedArgs {
    pub backup_dir: PathBuf,
    pub install_dir: PathBuf,
    pub preferred_tsf_path: PathBuf,
    pub expected_tsf_sha256: Option<String>,
    pub previous_version: Option<String>,
}

/// Copies `src` to `dst` with brief retries in case a just-killed process is releasing locks.
fn copy_with_retry(src: &Path, dst: &Path) -> std::io::Result<u64> {
    let mut last_err = None;
    for attempt in 0..10 {
        match fs::copy(src, dst) {
            Ok(n) => return Ok(n),
            Err(err) => {
                last_err = Some(err);
                if attempt < 9 {
                    thread::sleep(Duration::from_millis(150));
                }
            }
        }
    }
    Err(last_err.unwrap())
}

/// Core lock-safe Windows rollback implementation matching NSIS >= 0.3.1 (`TsfDll` design):
/// 1. Unregister currently registered `TsfDll` via `regsvr32 /u /s`.
/// 2. Restore backed-up `tsuzuri-win.exe`.
/// 3. Restore backed-up old TSF DLL into `preferred_tsf_path` (or reuse it if locked & SHA-256
///    already matches, or copy to a free `tsuzuri_tsf-rollback-<n>.dll` fallback if locked with
///    different contents).
/// 4. Register the restored TSF DLL via `regsvr32 /s` and verify exit code 0.
/// 5. Update 64-bit `HKLM\Software\Tsuzuri\TsfDll` (and `Version` / Uninstall `DisplayVersion`).
/// 6. Verify restored TSF DLL SHA-256 matches the backed-up digest.
fn execute_rollback_steps(args: &RollbackElevatedArgs) -> Result<PathBuf, String> {
    let backup_exe = args.backup_dir.join("tsuzuri-win.exe");
    let backup_tsf = args.backup_dir.join("tsuzuri_tsf.dll");

    // 1. Unregister whatever TSF DLL is currently registered before restoring.
    let current_tsf = resolve_registered_tsf_dll(&args.install_dir);
    if current_tsf.exists() {
        let _ = Command::new("regsvr32.exe")
            .args(["/u", "/s", &current_tsf.display().to_string()])
            .status();
    }

    // 2. Restore tsuzuri-win.exe.
    if backup_exe.is_file() {
        let dst_exe = args.install_dir.join("tsuzuri-win.exe");
        copy_with_retry(&backup_exe, &dst_exe).map_err(|e| {
            format!(
                "tsuzuri-win.exe の復元失敗 ({} -> {}): {e}",
                backup_exe.display(),
                dst_exe.display()
            )
        })?;
    }

    // 3. Restore old TSF DLL (lock-safe: never fails solely because tsuzuri_tsf.dll is locked).
    let restored_tsf = if backup_tsf.is_file() {
        let preferred = &args.preferred_tsf_path;
        let resolved_path = match fs::copy(&backup_tsf, preferred) {
            Ok(_) => preferred.clone(),
            Err(first_err) => {
                // If preferred path is locked by explorer.exe/powershell.exe AND its on-disk
                // contents ALREADY match the backed-up old DLL SHA-256, re-register it directly.
                let already_identical = args
                    .expected_tsf_sha256
                    .as_deref()
                    .and_then(|exp| {
                        compute_file_sha256(preferred)
                            .ok()
                            .map(|actual| actual.eq_ignore_ascii_case(exp))
                    })
                    .unwrap_or(false);
                if already_identical {
                    info!(
                        path = %preferred.display(),
                        "preferred TSF DLL is locked but already matches backed-up SHA-256; re-registering in place"
                    );
                    preferred.clone()
                } else {
                    warn!(
                        path = %preferred.display(),
                        error = %first_err,
                        "preferred TSF DLL path is locked; falling back to tsuzuri_tsf-rollback-<n>.dll"
                    );
                    let rb_handle = UpdateBackup {
                        install_dir: args.install_dir.clone(),
                        backup_dir: args.backup_dir.clone(),
                        backed_up_files: vec!["tsuzuri_tsf.dll".to_string()],
                        original_tsf_dll_path: Some(preferred.clone()),
                        original_tsf_dll_sha256: args.expected_tsf_sha256.clone(),
                        previous_version: args.previous_version.clone(),
                    };
                    rb_handle
                        .restore_tsf_dll_with_fallback(|src, dst| fs::copy(src, dst).map(|_| ()))
                        .map_err(|e| format!("TSF DLL の退避先復元失敗: {e}"))?
                }
            }
        };

        // 4. Register restored TSF DLL with regsvr32 /s.
        let reg_status = Command::new("regsvr32.exe")
            .args(["/s", &resolved_path.display().to_string()])
            .status()
            .map_err(|e| format!("regsvr32 起動失敗: {e}"))?;
        if !reg_status.success() {
            return Err(format!(
                "復元 TSF DLL ({}) の regsvr32 /s が失敗しました (code={:?})",
                resolved_path.display(),
                reg_status.code()
            ));
        }

        // 5. Update 64-bit HKLM\Software\Tsuzuri\TsfDll to point to the restored DLL.
        let resolved_str = resolved_path.display().to_string();
        write_hklm_reg_sz_64("Software\\Tsuzuri", "TsfDll", &resolved_str)?;

        // 6. Verify restored TSF DLL SHA-256 matches backup digest.
        if let Some(ref expected) = args.expected_tsf_sha256 {
            let actual = compute_file_sha256(&resolved_path)
                .map_err(|e| format!("復元 TSF DLL の SHA-256 計算失敗: {e}"))?;
            if !actual.eq_ignore_ascii_case(expected) {
                return Err(format!(
                    "復元 TSF DLL の SHA-256 が一致しません (expected={expected}, actual={actual})"
                ));
            }
        }
        resolved_path
    } else {
        args.preferred_tsf_path.clone()
    };

    // Restore HKLM Version & Uninstall DisplayVersion if known.
    if let Some(ref prev_ver) = args.previous_version {
        if !prev_ver.trim().is_empty() {
            let _ = write_hklm_reg_sz_64("Software\\Tsuzuri", "Version", prev_ver);
            let _ = write_hklm_reg_sz_64(
                "Software\\Microsoft\\Windows\\CurrentVersion\\Uninstall\\Tsuzuri",
                "DisplayVersion",
                prev_ver,
            );
        }
    }

    Ok(restored_tsf)
}

/// Entry point for `--rollback-elevated` (invoked via UAC `runas` when `Program Files`
/// or `HKLM` requires administrator elevation).
pub fn run_rollback_elevated(args: RollbackElevatedArgs) -> ExitCode {
    match execute_rollback_steps(&args) {
        Ok(restored_tsf) => {
            info!(
                tsf_dll = %restored_tsf.display(),
                "elevated rollback completed successfully"
            );
            ExitCode::SUCCESS
        }
        Err(err) => {
            error!(error = %err, "elevated rollback failed");
            ExitCode::FAILURE
        }
    }
}

/// Restores backed-up `tsuzuri-win.exe` and the registered TSF DLL (using lock-safe
/// `TsfDll` resolution and `-rollback-<n>.dll` fallback). Automatically elevates via
/// UAC (`--rollback-elevated`) if direct restoration fails (e.g. `Program Files` / `HKLM`).
fn perform_windows_rollback(backup: &UpdateBackup) -> Result<(), String> {
    if backup.backed_up_files.is_empty() {
        return Err("ロールバック用のバックアップファイルがありません".to_string());
    }

    let preferred_tsf = backup
        .original_tsf_dll_path
        .clone()
        .unwrap_or_else(|| backup.install_dir.join("tsuzuri_tsf.dll"));
    let args = RollbackElevatedArgs {
        backup_dir: backup.backup_dir.clone(),
        install_dir: backup.install_dir.clone(),
        preferred_tsf_path: preferred_tsf.clone(),
        expected_tsf_sha256: backup.original_tsf_dll_sha256.clone(),
        previous_version: backup.previous_version.clone(),
    };

    // Try direct rollback first (succeeds immediately when helper already has admin rights).
    match execute_rollback_steps(&args) {
        Ok(restored_tsf) => {
            info!(
                tsf_dll = %restored_tsf.display(),
                "direct rollback succeeded"
            );
            return Ok(());
        }
        Err(direct_err) => {
            warn!(
                error = %direct_err,
                "direct rollback failed; retrying via UAC-elevated --rollback-elevated helper"
            );
        }
    }

    let cur_exe = env::current_exe().map_err(|e| format!("current_exe 取得失敗: {e}"))?;
    let mut cli_parts = vec![
        "--rollback-elevated".to_string(),
        "--backup-dir".to_string(),
        quote_win_arg(&args.backup_dir.display().to_string()),
        "--install-dir".to_string(),
        quote_win_arg(&args.install_dir.display().to_string()),
        "--preferred-tsf".to_string(),
        quote_win_arg(&preferred_tsf.display().to_string()),
    ];
    if let Some(ref sha) = args.expected_tsf_sha256 {
        cli_parts.push("--expected-tsf-sha256".to_string());
        cli_parts.push(quote_win_arg(sha));
    }
    if let Some(ref ver) = args.previous_version {
        cli_parts.push("--previous-version".to_string());
        cli_parts.push(quote_win_arg(ver));
    }
    let param_str = cli_parts.join(" ");
    let exit_code = run_elevated_and_wait(&cur_exe, &param_str, true)
        .map_err(|e| format!("昇格ロールバック失敗: {e}"))?;
    if exit_code != 0 {
        return Err(format!(
            "昇格ロールバックが終了コード {exit_code} で失敗しました"
        ));
    }
    Ok(())
}

/// Arguments for the detached `--apply-update-helper` mode.
#[derive(Debug, Clone)]
pub struct ApplyUpdateHelperArgs {
    pub installer_path: PathBuf,
    pub install_dir: PathBuf,
    pub expected_version: String,
    pub expected_tsf_sha256: Option<String>,
    pub parent_pid: u32,
    pub config_path: Option<PathBuf>,
}

/// Runs inside a temporary copy of `tsuzuri-win.exe` (`%TEMP%\tsuzuri-update\tsuzuri-update-helper.exe`)
/// so the resident `tsuzuri-win.exe` can exit cleanly and release its file lock & mutex before
/// the NSIS `/S` installer runs.
pub fn run_apply_update_helper(args: ApplyUpdateHelperArgs) -> ExitCode {
    info!(
        installer = %args.installer_path.display(),
        install_dir = %args.install_dir.display(),
        expected_version = %args.expected_version,
        parent_pid = args.parent_pid,
        "starting detached update helper"
    );

    // 1. Wait for parent tsuzuri-win.exe to exit so file locks and mutex are released.
    wait_for_pid_exit(args.parent_pid, Duration::from_secs(15));

    // 2. Back up old tsuzuri-win.exe and the ACTUAL registered TSF DLL (from HKLM\Software\Tsuzuri\TsfDll),
    //    never touching %APPDATA%\tsuzuri.
    let backup_dir = update_backup_dir();
    let previous_version = probe_installed_version(&args.install_dir);
    let registered_tsf_before = resolve_registered_tsf_dll(&args.install_dir);
    let backup = match UpdateBackup::create_with_context(
        &args.install_dir,
        &registered_tsf_before,
        previous_version.clone(),
        &backup_dir,
    ) {
        Ok(b) => Some(b),
        Err(err) => {
            error!(error = %err, "failed to create pre-update backup");
            show_message_box(
                null_mut(),
                "Tsuzuri アップデートエラー",
                &format!("更新前のバックアップ作成に失敗したため更新を中止しました:\n{err}"),
                MB_OK | MB_ICONERROR,
            );
            let _ = launch_and_verify_app(&args.install_dir, args.config_path.as_deref());
            return ExitCode::FAILURE;
        }
    };

    // 3. Run verified NSIS installer silently with UAC elevation (`/S`).
    let installer_exit = match run_elevated_and_wait(&args.installer_path, "/S", false) {
        Ok(code) => code,
        Err(err) => {
            error!(error = %err, "elevated installer execution failed");
            show_message_box(
                null_mut(),
                "Tsuzuri アップデートエラー",
                &format!("インストーラの実行に失敗しました:\n{err}\n既存のバージョンを再起動します。"),
                MB_OK | MB_ICONERROR,
            );
            let _ = launch_and_verify_app(&args.install_dir, args.config_path.as_deref());
            return ExitCode::FAILURE;
        }
    };

    // 4. Verify installed version, registered TSF DLL existence/InprocServer32/SHA-256,
    //    and launch health of the newly installed app.
    let installed_version = probe_installed_version(&args.install_dir);
    let registered_tsf_after = resolve_registered_tsf_dll(&args.install_dir);
    let tsf_dll_exists = registered_tsf_after.is_file();
    let tsf_dll_sha256 = if tsf_dll_exists {
        compute_file_sha256(&registered_tsf_after).ok()
    } else {
        None
    };
    let registered_tsf_str = registered_tsf_after.display().to_string();
    let inproc_server32_path = read_tsf_inproc_server32();

    let mut launched_child = if installer_exit == 0 {
        launch_and_verify_app(&args.install_dir, args.config_path.as_deref())
    } else {
        None
    };
    let launched_ok = launched_child.is_some();

    // 5. Decide success vs rollback (including TSF DLL integrity).
    let health = PostInstallHealth {
        expected_version: &args.expected_version,
        installed_version: installed_version.as_deref(),
        installer_exit_code: installer_exit,
        new_app_launched_ok: launched_ok,
        registered_tsf_dll_path: if tsf_dll_exists {
            Some(registered_tsf_str.as_str())
        } else {
            None
        },
        inproc_server32_path: inproc_server32_path.as_deref(),
        registered_tsf_dll_sha256: tsf_dll_sha256.as_deref(),
        expected_tsf_dll_sha256: args.expected_tsf_sha256.as_deref(),
    };

    match evaluate_post_install_health_ex(&health) {
        RollbackDecision::Success => {
            info!(
                version = %args.expected_version,
                tsf_dll = %registered_tsf_after.display(),
                tsf_sha256 = ?tsf_dll_sha256,
                "update applied and verified successfully"
            );
            let _ = fs::remove_file(&args.installer_path);
            ExitCode::SUCCESS
        }
        RollbackDecision::Rollback { reason } => {
            error!(reason = %reason, "post-install verification failed; rolling back");
            // Stop any newly-spawned broken process before overwriting tsuzuri-win.exe.
            if let Some(ref mut child) = launched_child {
                let _ = child.kill();
                let _ = child.wait();
            }
            let rollback_note = if let Some(ref b) = backup {
                match perform_windows_rollback(b) {
                    Ok(()) => {
                        let _ = launch_and_verify_app(&args.install_dir, args.config_path.as_deref());
                        "旧バージョンへロールバックし再起動しました。".to_string()
                    }
                    Err(rb_err) => format!("ロールバックにも失敗しました: {rb_err}"),
                }
            } else {
                "バックアップが存在しないためロールバックできませんでした。".to_string()
            };
            show_message_box(
                null_mut(),
                "Tsuzuri アップデート失敗（ロールバック）",
                &format!("v{} への更新に失敗しました:\n{}\n\n{}", args.expected_version, reason, rollback_note),
                MB_OK | MB_ICONERROR,
            );
            ExitCode::FAILURE
        }
    }
}

/// Copies the currently running `tsuzuri-win.exe` into `%TEMP%\tsuzuri-update\` and spawns
/// it in `--apply-update-helper` mode so the main process can exit cleanly for installation.
fn spawn_detached_update_helper(
    verified_installer: &Path,
    expected_version: &str,
    expected_tsf_sha256: Option<&str>,
    config_path: Option<&Path>,
) -> Result<(), UpdateError> {
    let cur_exe = env::current_exe().map_err(|source| UpdateError::Io {
        path: PathBuf::from("current_exe"),
        source,
    })?;
    let staging = update_staging_dir();
    fs::create_dir_all(&staging).map_err(|source| UpdateError::Io {
        path: staging.clone(),
        source,
    })?;
    let helper_exe = staging.join("tsuzuri-update-helper.exe");
    fs::copy(&cur_exe, &helper_exe).map_err(|source| UpdateError::Io {
        path: helper_exe.clone(),
        source,
    })?;

    let install_dir = resolve_install_dir();
    let mut cmd = Command::new(&helper_exe);
    cmd.arg("--apply-update-helper")
        .arg("--installer")
        .arg(verified_installer)
        .arg("--install-dir")
        .arg(&install_dir)
        .arg("--expected-version")
        .arg(expected_version)
        .arg("--parent-pid")
        .arg(std::process::id().to_string());
    if let Some(sha) = expected_tsf_sha256 {
        cmd.arg("--expected-tsf-sha256").arg(sha);
    }
    if let Some(cfg) = config_path {
        cmd.arg("--config").arg(cfg);
    }

    cmd.spawn().map_err(|source| UpdateError::Io {
        path: helper_exe,
        source,
    })?;
    Ok(())
}

/// Shared background update coordinator owned by `Win32HookFrontend` and accessible
/// from both the system tray menu and Settings window.
pub struct Win32UpdateService {
    config: UpdateConfig,
    config_path: Option<PathBuf>,
    state: Arc<Mutex<UpdateState>>,
    stop_flag: Arc<AtomicBool>,
    tray_hwnd: Arc<Mutex<Option<isize>>>,
    worker: Mutex<Option<JoinHandle<()>>>,
}

impl Win32UpdateService {
    pub fn new(config: UpdateConfig, config_path: Option<PathBuf>) -> Arc<Self> {
        Arc::new(Self {
            config,
            config_path,
            state: Arc::new(Mutex::new(UpdateState::Idle)),
            stop_flag: Arc::new(AtomicBool::new(false)),
            tray_hwnd: Arc::new(Mutex::new(None)),
            worker: Mutex::new(None),
        })
    }

    pub fn set_tray_hwnd(&self, hwnd: HWND) {
        if let Ok(mut g) = self.tray_hwnd.lock() {
            *g = Some(hwnd as isize);
        }
    }

    pub fn status_snapshot(&self) -> UpdateState {
        self.state
            .lock()
            .map(|g| g.clone())
            .unwrap_or(UpdateState::Idle)
    }

    fn post_tray_msg(&self, msg: u32) {
        let hwnd_raw = self.tray_hwnd.lock().ok().and_then(|g| *g);
        if let Some(raw) = hwnd_raw {
            if raw != 0 {
                unsafe {
                    let _ = PostMessageW(raw as HWND, msg, 0, 0);
                }
            }
        }
    }

    /// Starts the non-blocking startup + 24-hour background update check loop when
    /// `update.auto_check` is enabled.
    pub fn start_background_checks(self: &Arc<Self>) {
        if !self.config.auto_check {
            info!("auto-update background checks disabled by configuration");
            return;
        }
        let svc = Arc::clone(self);
        let handle = thread::spawn(move || {
            // Delay initial check briefly so startup & keyboard hook registration are never blocked.
            if svc.sleep_interruptible(Duration::from_secs(3)) {
                return;
            }
            let interval = svc.config.effective_check_interval();
            loop {
                let outcome = svc.run_check_sync();
                if let Ok(UpdateCheckOutcome::UpdateAvailable(avail)) = outcome {
                    if svc.config.auto_apply {
                        info!(version = %avail.version, "auto_apply enabled: downloading and applying update");
                        svc.run_download_and_apply_sync(avail, false);
                    }
                }
                if svc.sleep_interruptible(interval) {
                    return;
                }
            }
        });
        if let Ok(mut w) = self.worker.lock() {
            *w = Some(handle);
        }
    }

    fn sleep_interruptible(&self, total: Duration) -> bool {
        let slice = Duration::from_millis(250);
        let mut elapsed = Duration::ZERO;
        while elapsed < total {
            if self.stop_flag.load(Ordering::SeqCst) {
                return true;
            }
            let step = slice.min(total - elapsed);
            thread::sleep(step);
            elapsed += step;
        }
        self.stop_flag.load(Ordering::SeqCst)
    }

    fn run_check_sync(&self) -> Result<UpdateCheckOutcome, UpdateError> {
        if let Ok(mut g) = self.state.lock() {
            *g = UpdateState::Checking;
        }
        let client = match UpdateClient::from_config(&self.config) {
            Ok(c) => c,
            Err(err) => {
                if let Ok(mut g) = self.state.lock() {
                    *g = UpdateState::Error {
                        message: err.to_string(),
                    };
                }
                return Err(err);
            }
        };

        match client.check_for_update(CURRENT_APP_VERSION) {
            Ok(UpdateCheckOutcome::UpToDate {
                current_version,
                latest_version,
            }) => {
                info!(
                    current = %current_version,
                    latest = %latest_version,
                    "Tsuzuri is up to date"
                );
                if let Ok(mut g) = self.state.lock() {
                    *g = UpdateState::UpToDate {
                        current_version: current_version.clone(),
                        latest_version: latest_version.clone(),
                        checked_at_epoch_secs: now_epoch_secs(),
                    };
                }
                Ok(UpdateCheckOutcome::UpToDate {
                    current_version,
                    latest_version,
                })
            }
            Ok(UpdateCheckOutcome::UpdateAvailable(avail)) => {
                info!(
                    current = CURRENT_APP_VERSION,
                    new_version = %avail.version,
                    "new verified Tsuzuri update available"
                );
                if let Ok(mut g) = self.state.lock() {
                    *g = UpdateState::Available(avail.clone());
                }
                self.post_tray_msg(WM_APP_UPDATE_NOTIFY);
                Ok(UpdateCheckOutcome::UpdateAvailable(avail))
            }
            Err(err) => {
                warn!(error = %err, "update check failed");
                if let Ok(mut g) = self.state.lock() {
                    *g = UpdateState::Error {
                        message: err.to_string(),
                    };
                }
                Err(err)
            }
        }
    }

    fn run_download_and_apply_sync(&self, avail: AvailableUpdate, interactive: bool) {
        if let Ok(mut g) = self.state.lock() {
            *g = UpdateState::Downloading {
                version: avail.version.clone(),
            };
        }
        let client = match UpdateClient::from_config(&self.config) {
            Ok(c) => c,
            Err(err) => {
                self.report_apply_error(&err.to_string(), interactive);
                return;
            }
        };

        let staging = update_staging_dir();
        let verified_path = match client.download_verified_installer(&avail, &staging) {
            Ok(p) => p,
            Err(err) => {
                self.report_apply_error(
                    &format!("インストーラのダウンロードまたは署名/SHA-256検証に失敗しました:\n{err}"),
                    interactive,
                );
                return;
            }
        };

        if let Ok(mut g) = self.state.lock() {
            *g = UpdateState::Applying {
                version: avail.version.clone(),
            };
        }

        if let Err(err) = spawn_detached_update_helper(
            &verified_path,
            &avail.version,
            avail.artifact.tsf_dll_sha256.as_deref(),
            self.config_path.as_deref(),
        ) {
            self.report_apply_error(
                &format!("更新ヘルパーの起動に失敗しました:\n{err}"),
                interactive,
            );
            return;
        }

        // Request clean exit of main tsuzuri-win process so helper can run `/S` installer.
        self.post_tray_msg(WM_APP_QUIT_FOR_UPDATE);
    }

    fn report_apply_error(&self, message: &str, interactive: bool) {
        error!(error = %message, "auto-update apply failed");
        if let Ok(mut g) = self.state.lock() {
            *g = UpdateState::Error {
                message: message.to_string(),
            };
        }
        if interactive {
            show_message_box(
                null_mut(),
                "Tsuzuri アップデートエラー",
                message,
                MB_OK | MB_ICONERROR,
            );
        }
    }

    /// Triggers an interactive background update check from the tray menu or Settings UI.
    pub fn check_now_interactive(self: &Arc<Self>, owner_hwnd: HWND) {
        let svc = Arc::clone(self);
        let owner_raw = owner_hwnd as isize;
        thread::spawn(move || {
            let hwnd = owner_raw as HWND;
            let result = svc.run_check_sync();
            if !hwnd.is_null() {
                unsafe {
                    let _ = PostMessageW(hwnd, WM_APP_UPDATE_STATUS_REFRESH, 0, 0);
                }
            }
            match result {
                Ok(UpdateCheckOutcome::UpToDate {
                    current_version,
                    latest_version,
                }) => {
                    show_message_box(
                        hwnd,
                        "Tsuzuri 更新確認",
                        &format!("最新バージョンを使用しています（現在: v{current_version} / 最新: v{latest_version}）。"),
                        MB_OK | MB_ICONINFORMATION,
                    );
                }
                Ok(UpdateCheckOutcome::UpdateAvailable(avail)) => {
                    let notes_preview: String = avail.notes.chars().take(600).collect();
                    let body = format!(
                        "新しいバージョン v{} が利用可能です（現在: v{}）。\n\n{}\n\n今すぐダウンロードして更新しますか？（UAC 昇格ダイアログが表示されます）",
                        avail.version, CURRENT_APP_VERSION, notes_preview
                    );
                    if show_message_box(
                        hwnd,
                        "Tsuzuri アップデート通知",
                        &body,
                        MB_YESNO | MB_ICONQUESTION,
                    ) == IDYES
                    {
                        svc.run_download_and_apply_sync(avail, true);
                    }
                }
                Err(err) => {
                    show_message_box(
                        hwnd,
                        "Tsuzuri 更新確認エラー",
                        &format!("更新の確認に失敗しました:\n{err}"),
                        MB_OK | MB_ICONERROR,
                    );
                }
            }
        });
    }

    /// Triggers downloading, verifying, and applying the currently discovered update.
    pub fn apply_available_interactive(self: &Arc<Self>) {
        let avail = self.status_snapshot().available_update().cloned();
        let Some(avail) = avail else {
            show_message_box(
                null_mut(),
                "Tsuzuri アップデート",
                "適用可能な更新が見つかりません。先に「更新を確認」を実行してください。",
                MB_OK | MB_ICONINFORMATION,
            );
            return;
        };
        let svc = Arc::clone(self);
        thread::spawn(move || {
            svc.run_download_and_apply_sync(avail, true);
        });
    }

    pub fn stop(&self) {
        self.stop_flag.store(true, Ordering::SeqCst);
        // Detach rather than blocking process exit if an HTTP request is mid-flight
        // (e.g. offline host or slow network when user clicks Exit).
        if let Ok(mut w) = self.worker.lock() {
            let _ = w.take();
        }
    }
}

impl Drop for Win32UpdateService {
    fn drop(&mut self) {
        self.stop();
    }
}
