#![cfg_attr(not(test), windows_subsystem = "windows")]

use std::ffi::OsStr;
use std::process::ExitCode;

use windows::core::{w, PCWSTR};
use windows::Win32::Foundation::{LPARAM, S_FALSE, S_OK, WPARAM};
use windows::Win32::System::Com::{CoInitializeEx, CoUninitialize, COINIT_APARTMENTTHREADED};
use windows::Win32::UI::HiDpi::{
    SetProcessDpiAwarenessContext, DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2,
};
use windows::Win32::UI::WindowsAndMessaging::{
    AllowSetForegroundWindow, FindWindowW, GetWindowThreadProcessId, MessageBoxW, PostMessageW,
    MB_ICONERROR, MB_OK,
};

mod autostart;
mod config;
mod handles;
mod i18n;
mod monitor;
mod topology;
mod tray;
mod ui;

use handles::OwnedMutex;
use topology::Topology;

const SINGLE_INSTANCE_MUTEX: &str = "Local\\Off-CCD_SingleInstance";

struct ComGuard(bool);

impl Drop for ComGuard {
    fn drop(&mut self) {
        if self.0 {
            unsafe { CoUninitialize() };
        }
    }
}

fn to_wide_null(s: &str) -> Vec<u16> {
    s.encode_utf16().chain(std::iter::once(0)).collect()
}

fn show_error_box(msg: &str) {
    let text_w = to_wide_null(msg);
    unsafe {
        let _ = MessageBoxW(
            None,
            PCWSTR(text_w.as_ptr()),
            w!("Off-CCD"),
            MB_OK | MB_ICONERROR,
        );
    }
}

fn wake_existing_instance() {
    let class_w = to_wide_null(ui::WINDOW_CLASS);
    let Ok(hwnd) = (unsafe { FindWindowW(PCWSTR(class_w.as_ptr()), PCWSTR::null()) }) else {
        return;
    };
    if hwnd.is_invalid() {
        return;
    }

    let mut pid = 0u32;
    let _ = unsafe { GetWindowThreadProcessId(hwnd, Some(&mut pid)) };
    if pid != 0 {
        let _ = unsafe { AllowSetForegroundWindow(pid) };
    }

    let show_msg = ui::show_window_message();
    if show_msg != 0 {
        let _ = unsafe { PostMessageW(Some(hwnd), show_msg, WPARAM(0), LPARAM(0)) };
    }
}

fn is_autostart_arg<I, S>(args: I) -> bool
where
    I: IntoIterator<Item = S>,
    S: AsRef<OsStr>,
{
    args.into_iter().any(|arg| {
        arg.as_ref()
            .to_str()
            .map(|s| s.eq_ignore_ascii_case("/AutoStart"))
            .unwrap_or(false)
    })
}

fn main() -> ExitCode {
    let _ = unsafe { SetProcessDpiAwarenessContext(DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2) };

    let instance_mutex = OwnedMutex::create_named(SINGLE_INSTANCE_MUTEX);
    if instance_mutex
        .as_ref()
        .map(|m| m.already_exists)
        .unwrap_or(false)
    {
        wake_existing_instance();
        return ExitCode::SUCCESS;
    }

    let com_hr = unsafe { CoInitializeEx(None, COINIT_APARTMENTTHREADED) };
    let _com_guard = ComGuard(com_hr == S_OK || com_hr == S_FALSE);

    let topo = Topology::from_system();
    let cfg_path = config::config_path_beside_exe();
    // On non-NotFound read errors, run with defaults in memory rather than overwriting the file.
    let cfg = config::load_from_path(&cfg_path).unwrap_or_default();

    let is_auto_start = is_autostart_arg(std::env::args_os().skip(1));
    let start_hidden = cfg.global.silent && is_auto_start;

    if let Err(msg) = ui::run_app(topo, cfg, cfg_path, start_hidden) {
        show_error_box(&msg);
        return ExitCode::FAILURE;
    }

    ExitCode::SUCCESS
}

#[cfg(test)]
mod tests {
    use super::is_autostart_arg;

    #[test]
    fn detects_autostart_argument_case_insensitively() {
        assert!(is_autostart_arg(["/AutoStart"]));
        assert!(is_autostart_arg(["/autostart"]));
        assert!(is_autostart_arg([
            r"C:\Program Files\Off-CCD\Off-CCD.exe",
            "/AutoStart",
        ]));
        assert!(is_autostart_arg([
            r"C:\Program Files\Off-CCD\Off-CCD.exe",
            "/AUTOSTART",
        ]));
        assert!(!is_autostart_arg(std::iter::empty::<&str>()));
        assert!(!is_autostart_arg([r"C:\Program Files\Off-CCD\Off-CCD.exe"]));
        assert!(!is_autostart_arg([
            r"C:\Program Files\AutoStart\Off-CCD.exe",
            "--minimized",
        ]));
    }
}
