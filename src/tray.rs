use std::mem::size_of;

use windows::core::{w, PCWSTR};
use windows::Win32::Foundation::{HWND, LPARAM, POINT, WPARAM};
use windows::Win32::System::LibraryLoader::GetModuleHandleW;
use windows::Win32::UI::Shell::{
    Shell_NotifyIconW, NIF_ICON, NIF_MESSAGE, NIF_TIP, NIM_ADD, NIM_DELETE, NIM_MODIFY,
    NOTIFYICONDATAW, NOTIFY_ICON_DATA_FLAGS,
};
use windows::Win32::UI::WindowsAndMessaging::{
    AppendMenuW, CreatePopupMenu, GetCursorPos, GetSystemMetrics, LoadIconW, LoadImageW,
    PostMessageW, RegisterWindowMessageW, SetForegroundWindow, SetMenuDefaultItem, TrackPopupMenuEx,
    HICON, IDI_APPLICATION, IMAGE_ICON, LR_DEFAULTCOLOR, MF_SEPARATOR, MF_STRING, SM_CXSMICON,
    SM_CYSMICON, TPM_RIGHTBUTTON, TPM_RETURNCMD, WM_NULL,
};

use crate::handles::{OwnedIcon, OwnedMenu};
use crate::i18n::strings;
use crate::topology::Lang;

/// Custom window message posted by the shell for tray icon events.
///
/// Because `TrayIcon` does not call `NIM_SETVERSION` with `NOTIFYICON_VERSION_4`,
/// Windows delivers classic tray callbacks where `lParam` directly holds the mouse
/// message (`WM_LBUTTONUP`, `WM_RBUTTONUP`, `WM_LBUTTONDBLCLK`, etc.) and `wParam`
/// holds `TRAY_ICON_ID`.
pub const WM_APP_TRAY: u32 = 0x8000 + 102;
pub const TRAY_ICON_ID: u32 = 1;

/// Resource ID assigned by `winresource::WindowsResource::set_icon`.
const APP_ICON_RESOURCE_ID: usize = 1;
const TIP_BUF_LEN: usize = 128;

pub const CMD_SHOW: u32 = 1001;
pub const CMD_PAUSE: u32 = 1002;
pub const CMD_OPEN_DIR: u32 = 1003;
pub const CMD_RESET_ALL: u32 = 1004;
pub const CMD_EXIT: u32 = 1005;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum TrayCommand {
    Show,
    TogglePause,
    OpenConfigDir,
    ResetAll,
    Exit,
}

fn to_wide_null(s: &str) -> Vec<u16> {
    s.encode_utf16().chain(std::iter::once(0)).collect()
}

/// Encodes a tooltip into a NUL-terminated 128-`u16` buffer without splitting UTF-16 surrogate pairs.
pub(crate) fn encode_tip(tooltip: &str) -> [u16; TIP_BUF_LEN] {
    let mut buf = [0u16; TIP_BUF_LEN];
    let max_units = TIP_BUF_LEN - 1;
    let mut len = 0usize;
    let mut tmp = [0u16; 2];

    for ch in tooltip.chars() {
        if ch == '\0' {
            break;
        }
        let encoded = ch.encode_utf16(&mut tmp);
        if len + encoded.len() > max_units {
            break;
        }
        buf[len..len + encoded.len()].copy_from_slice(encoded);
        len += encoded.len();
    }

    buf
}

fn load_tray_icon() -> (Option<OwnedIcon>, HICON) {
    let cx = unsafe { GetSystemMetrics(SM_CXSMICON) }.max(16);
    let cy = unsafe { GetSystemMetrics(SM_CYSMICON) }.max(16);

    if let Ok(module) = unsafe { GetModuleHandleW(None) } {
        // Without LR_SHARED, LoadImageW returns a dedicated icon handle owned by OwnedIcon.
        if let Ok(handle) = unsafe {
            LoadImageW(
                Some(module.into()),
                PCWSTR(APP_ICON_RESOURCE_ID as *const u16),
                IMAGE_ICON,
                cx,
                cy,
                LR_DEFAULTCOLOR,
            )
        } {
            if let Some(owned) = OwnedIcon::new(HICON(handle.0)) {
                return (Some(owned), HICON::default());
            }
        }
    }

    // Fallback system icon is shared and must NOT be wrapped in OwnedIcon / DestroyIcon.
    let fallback = unsafe { LoadIconW(None, IDI_APPLICATION) }.unwrap_or_default();
    (None, fallback)
}

pub struct TrayIcon {
    hwnd: HWND,
    icon: Option<OwnedIcon>,
    fallback_icon: HICON,
    added: bool,
    visible: bool,
    tooltip: String,
    taskbar_created_msg: u32,
}

impl TrayIcon {
    /// Creates a tray icon bound to `hwnd` using classic `Shell_NotifyIconW` callbacks.
    ///
    /// When `visible` is `true`, registers the icon immediately with `NIM_ADD`.
    /// Because `NIM_SETVERSION` is intentionally omitted, `WM_APP_TRAY` receives raw
    /// mouse messages in `lParam` (such as `WM_LBUTTONUP`, `WM_RBUTTONUP`, `WM_LBUTTONDBLCLK`).
    pub fn new(hwnd: HWND, visible: bool, tooltip: &str) -> Self {
        let (icon, fallback_icon) = load_tray_icon();
        let taskbar_created_msg = unsafe { RegisterWindowMessageW(w!("TaskbarCreated")) };

        let mut tray = Self {
            hwnd,
            icon,
            fallback_icon,
            added: false,
            visible,
            tooltip: tooltip.to_string(),
            taskbar_created_msg,
        };

        if visible {
            tray.add_icon();
        }

        tray
    }

    #[allow(dead_code)]
    pub fn taskbar_created_msg(&self) -> u32 {
        self.taskbar_created_msg
    }

    pub fn is_taskbar_created(&self, msg: u32) -> bool {
        self.taskbar_created_msg != 0 && msg == self.taskbar_created_msg
    }

    pub fn set_visible(&mut self, visible: bool) {
        self.visible = visible;
        if visible {
            if !self.added {
                self.add_icon();
            }
        } else if self.added {
            self.delete_icon();
        }
    }

    pub fn update_tooltip(&mut self, tooltip: &str) {
        if self.tooltip == tooltip {
            return;
        }
        self.tooltip.clear();
        self.tooltip.push_str(tooltip);

        if self.added && !self.hwnd.is_invalid() {
            let nid = self.build_nid(NIF_TIP);
            let _ = unsafe { Shell_NotifyIconW(NIM_MODIFY, &nid) };
        }
    }

    /// Re-adds the tray icon in response to the `TaskbarCreated` message after Explorer restarts.
    pub fn recreate(&mut self) {
        self.delete_icon();
        self.added = false;
        if self.visible {
            self.add_icon();
        }
    }

    pub fn handle_menu_command(cmd_id: u32) -> Option<TrayCommand> {
        match cmd_id {
            CMD_SHOW => Some(TrayCommand::Show),
            CMD_PAUSE => Some(TrayCommand::TogglePause),
            CMD_OPEN_DIR => Some(TrayCommand::OpenConfigDir),
            CMD_RESET_ALL => Some(TrayCommand::ResetAll),
            CMD_EXIT => Some(TrayCommand::Exit),
            _ => None,
        }
    }

    pub fn show_context_menu(hwnd: HWND, paused: bool, lang: Lang) -> Option<TrayCommand> {
        if hwnd.is_invalid() {
            return None;
        }
        let menu = OwnedMenu::new(unsafe { CreatePopupMenu() }.ok()?)?;
        let s = strings(lang);

        let show_w = to_wide_null(s.show_window);
        let pause_w = to_wide_null(if paused {
            s.resume_monitor
        } else {
            s.pause_monitor
        });
        let open_dir_w = to_wide_null(s.open_config_dir);
        let reset_all_w = to_wide_null(s.reset_all);
        let exit_w = to_wide_null(s.exit);

        let hmenu = menu.raw();
        unsafe {
            AppendMenuW(hmenu, MF_STRING, CMD_SHOW as usize, PCWSTR(show_w.as_ptr())).ok()?;
            let _ = SetMenuDefaultItem(hmenu, CMD_SHOW, 0);
            AppendMenuW(hmenu, MF_SEPARATOR, 0, None).ok()?;
            AppendMenuW(hmenu, MF_STRING, CMD_PAUSE as usize, PCWSTR(pause_w.as_ptr())).ok()?;
            AppendMenuW(
                hmenu,
                MF_STRING,
                CMD_OPEN_DIR as usize,
                PCWSTR(open_dir_w.as_ptr()),
            )
            .ok()?;
            AppendMenuW(
                hmenu,
                MF_STRING,
                CMD_RESET_ALL as usize,
                PCWSTR(reset_all_w.as_ptr()),
            )
            .ok()?;
            AppendMenuW(hmenu, MF_SEPARATOR, 0, None).ok()?;
            AppendMenuW(hmenu, MF_STRING, CMD_EXIT as usize, PCWSTR(exit_w.as_ptr())).ok()?;
        }

        let mut pt = POINT::default();
        if unsafe { GetCursorPos(&mut pt) }.is_err() {
            return None;
        }

        // Classic Win32 fix so clicking outside the popup menu dismisses it reliably.
        let _ = unsafe { SetForegroundWindow(hwnd) };
        let cmd = unsafe {
            TrackPopupMenuEx(
                hmenu,
                (TPM_RETURNCMD | TPM_RIGHTBUTTON).0,
                pt.x,
                pt.y,
                hwnd,
                None,
            )
        };
        let _ = unsafe { PostMessageW(Some(hwnd), WM_NULL, WPARAM(0), LPARAM(0)) };

        if cmd.0 <= 0 {
            return None;
        }
        Self::handle_menu_command(cmd.0 as u32)
    }

    fn active_hicon(&self) -> HICON {
        self.icon
            .as_ref()
            .map(OwnedIcon::raw)
            .unwrap_or(self.fallback_icon)
    }

    fn build_nid(&self, flags: NOTIFY_ICON_DATA_FLAGS) -> NOTIFYICONDATAW {
        let sz_tip = if flags.contains(NIF_TIP) {
            encode_tip(&self.tooltip)
        } else {
            [0u16; TIP_BUF_LEN]
        };
        NOTIFYICONDATAW {
            cbSize: size_of::<NOTIFYICONDATAW>() as u32,
            hWnd: self.hwnd,
            uID: TRAY_ICON_ID,
            uFlags: flags,
            uCallbackMessage: WM_APP_TRAY,
            hIcon: self.active_hicon(),
            szTip: sz_tip,
            ..Default::default()
        }
    }

    fn add_icon(&mut self) {
        if self.hwnd.is_invalid() {
            return;
        }
        let nid = self.build_nid(NIF_MESSAGE | NIF_ICON | NIF_TIP);
        let added = unsafe { Shell_NotifyIconW(NIM_ADD, &nid) }.as_bool()
            || unsafe { Shell_NotifyIconW(NIM_MODIFY, &nid) }.as_bool();
        self.added = added;
    }

    fn delete_icon(&mut self) {
        if !self.hwnd.is_invalid() {
            let nid = self.build_nid(NOTIFY_ICON_DATA_FLAGS(0));
            let _ = unsafe { Shell_NotifyIconW(NIM_DELETE, &nid) };
        }
        self.added = false;
    }
}

impl Drop for TrayIcon {
    fn drop(&mut self) {
        if self.added {
            self.delete_icon();
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn tip_to_string(buf: &[u16; TIP_BUF_LEN]) -> String {
        let len = buf.iter().position(|&u| u == 0).unwrap_or(buf.len());
        String::from_utf16(&buf[..len]).expect("tooltip must be valid UTF-16 without split surrogates")
    }

    #[test]
    fn encode_tip_truncates_safely_at_utf16_boundary() {
        // Empty string
        let empty = encode_tip("");
        assert_eq!(empty.len(), TIP_BUF_LEN);
        assert!(empty.iter().all(|&u| u == 0));

        // Short ASCII + CJK
        let short = encode_tip("Off-CCD - 监控中");
        assert_eq!(short[TIP_BUF_LEN - 1], 0);
        assert_eq!(tip_to_string(&short), "Off-CCD - 监控中");

        // Overlong Chinese string (200 chars -> 127 chars + NUL)
        let long_zh: String = "监".repeat(200);
        let encoded_zh = encode_tip(&long_zh);
        assert_eq!(encoded_zh.len(), TIP_BUF_LEN);
        assert_eq!(encoded_zh[TIP_BUF_LEN - 1], 0);
        let decoded_zh = tip_to_string(&encoded_zh);
        assert_eq!(decoded_zh.chars().count(), 127);
        assert!(decoded_zh.chars().all(|c| c == '监'));

        // Surrogate pair straddling the 127th unit (126 ASCII + 4-byte emoji):
        // emoji must be omitted entirely rather than split.
        let straddle = format!("{}😀", "a".repeat(126));
        let encoded_straddle = encode_tip(&straddle);
        assert_eq!(encoded_straddle[126], 0);
        assert_eq!(encoded_straddle[127], 0);
        assert_eq!(tip_to_string(&encoded_straddle), "a".repeat(126));

        // Surrogate pair fitting exactly at units 125..127 with NUL at 127.
        let exact = format!("{}😀😀", "a".repeat(125));
        let encoded_exact = encode_tip(&exact);
        assert_eq!(encoded_exact[127], 0);
        assert_eq!(tip_to_string(&encoded_exact), format!("{}😀", "a".repeat(125)));

        // Stream of emojis only: 63 emojis = 126 UTF-16 units, no split surrogate.
        let emojis: String = "🚀".repeat(100);
        let encoded_emojis = encode_tip(&emojis);
        assert_eq!(encoded_emojis[126], 0);
        assert_eq!(encoded_emojis[127], 0);
        assert_eq!(tip_to_string(&encoded_emojis), "🚀".repeat(63));

        // Embedded NUL stops encoding early.
        let with_nul = encode_tip("abc\0def");
        assert_eq!(tip_to_string(&with_nul), "abc");
    }

    #[test]
    fn handle_menu_command_maps_all_ids() {
        assert_eq!(TrayIcon::handle_menu_command(CMD_SHOW), Some(TrayCommand::Show));
        assert_eq!(
            TrayIcon::handle_menu_command(CMD_PAUSE),
            Some(TrayCommand::TogglePause)
        );
        assert_eq!(
            TrayIcon::handle_menu_command(CMD_OPEN_DIR),
            Some(TrayCommand::OpenConfigDir)
        );
        assert_eq!(
            TrayIcon::handle_menu_command(CMD_RESET_ALL),
            Some(TrayCommand::ResetAll)
        );
        assert_eq!(TrayIcon::handle_menu_command(CMD_EXIT), Some(TrayCommand::Exit));

        assert_eq!(TrayIcon::handle_menu_command(0), None);
        assert_eq!(TrayIcon::handle_menu_command(1), None);
        assert_eq!(TrayIcon::handle_menu_command(1000), None);
        assert_eq!(TrayIcon::handle_menu_command(1006), None);
        assert_eq!(TrayIcon::handle_menu_command(u32::MAX), None);
    }

    #[test]
    fn is_taskbar_created_guards_zero_message() {
        let make = |msg| TrayIcon {
            hwnd: HWND::default(),
            icon: None,
            fallback_icon: HICON::default(),
            added: false,
            visible: false,
            tooltip: String::new(),
            taskbar_created_msg: msg,
        };

        let failed_reg = make(0);
        assert!(!failed_reg.is_taskbar_created(0));
        assert!(!failed_reg.is_taskbar_created(WM_NULL));
        assert!(!failed_reg.is_taskbar_created(0xC123));

        let valid = make(0xC123);
        assert!(!valid.is_taskbar_created(0));
        assert!(!valid.is_taskbar_created(0xC124));
        assert!(valid.is_taskbar_created(0xC123));
    }

    #[test]
    fn build_nid_only_encodes_tip_when_nif_tip_flag_set() {
        let tray = TrayIcon {
            hwnd: HWND::default(),
            icon: None,
            fallback_icon: HICON::default(),
            added: false,
            visible: false,
            tooltip: "Off-CCD Tooltip".to_string(),
            taskbar_created_msg: 0,
        };

        let without_tip = tray.build_nid(NOTIFY_ICON_DATA_FLAGS(0));
        assert!(without_tip.szTip.iter().all(|&u| u == 0));

        let with_tip = tray.build_nid(NIF_TIP);
        assert_eq!(tip_to_string(&with_tip.szTip), "Off-CCD Tooltip");
    }
}
