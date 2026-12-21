use std::collections::{BTreeMap, HashMap};
use std::ffi::{c_void, OsString};
use std::os::windows::ffi::OsStringExt;
use std::path::PathBuf;
use std::sync::Once;

use windows::core::{w, PCWSTR, PWSTR};
use windows::Win32::Foundation::{COLORREF, HINSTANCE, HWND, LPARAM, LRESULT, POINT, RECT, WPARAM};
use windows::Win32::Graphics::Direct2D::Common::D2D_RECT_F;
use windows::Win32::Graphics::Gdi::{
    CreateFontW, CreateSolidBrush, FillRect, SetBkColor, SetTextColor, CLEARTYPE_QUALITY,
    CLIP_DEFAULT_PRECIS, DEFAULT_CHARSET, HDC, HFONT, OUT_DEFAULT_PRECIS,
};
use windows::Win32::System::LibraryLoader::GetModuleHandleW;
use windows::Win32::UI::Controls::Dialogs::{
    GetOpenFileNameW, OFN_FILEMUSTEXIST, OFN_HIDEREADONLY, OFN_NOCHANGEDIR, OFN_PATHMUSTEXIST,
    OPENFILENAMEW,
};
use windows::Win32::UI::Controls::EM_SETCUEBANNER;
use windows::Win32::UI::Input::KeyboardAndMouse::{
    EnableWindow, SetFocus, VK_DOWN, VK_ESCAPE, VK_RETURN, VK_UP,
};
use windows::Win32::UI::Shell::{DefSubclassProc, RemoveWindowSubclass, SetWindowSubclass};
use windows::Win32::UI::WindowsAndMessaging::{
    AppendMenuW, CreatePopupMenu, CreateWindowExW, DefWindowProcW, DestroyWindow, DispatchMessageW,
    GetClientRect, GetMessageW, GetWindowLongPtrW, GetWindowRect, GetWindowTextLengthW,
    GetWindowTextW, IsDialogMessageW, IsWindow, LoadCursorW, MessageBoxW, PostMessageW,
    PostQuitMessage, RegisterClassExW, SendMessageW, SetForegroundWindow, SetWindowLongPtrW,
    SetWindowPos, SetWindowTextW, ShowWindow, TrackPopupMenuEx, TranslateMessage,
    BS_DEFPUSHBUTTON, BS_PUSHBUTTON, CS_HREDRAW, CS_VREDRAW, ES_AUTOHSCROLL, GWLP_USERDATA, HMENU,
    IDC_ARROW, IDNO, IDYES, MB_DEFBUTTON2, MB_ICONERROR, MB_ICONQUESTION, MB_OK, MB_YESNO,
    MB_YESNOCANCEL, MF_CHECKED, MF_POPUP, MF_SEPARATOR, MF_STRING, MF_UNCHECKED, MSG,
    SWP_NOACTIVATE, SWP_NOZORDER, SW_HIDE, SW_SHOW, TPM_LEFTALIGN, TPM_RETURNCMD, TPM_RIGHTBUTTON,
    TPM_TOPALIGN, WINDOW_EX_STYLE, WINDOW_STYLE, WM_CHAR, WM_CLOSE, WM_COMMAND, WM_CTLCOLORBTN,
    WM_CTLCOLOREDIT, WM_CTLCOLORSTATIC, WM_DESTROY, WM_ERASEBKGND, WM_KEYDOWN, WM_KILLFOCUS,
    WM_NCCREATE, WM_NCDESTROY, WM_NULL, WM_SETFONT, WNDCLASSEXW, WS_CAPTION, WS_CHILD, WS_POPUP,
    WS_SYSMENU, WS_TABSTOP, WS_VISIBLE,
};

use crate::config::{is_blocked_process, Config, ProcessRule, ThemeMode, ALLOWED_INTERVALS};
use crate::handles::{OwnedBrush, OwnedFont, OwnedMenu};
use crate::i18n::{priority_label, strings, theme_label};
use crate::topology::{Lang, Priority};
use crate::ui::theme::{apply_dwm, Palette};

pub const CLIENT_WIDTH_DIP: f32 = 390.0;
pub const CLIENT_HEIGHT_DIP: f32 = 520.0;
pub const HEADER_HEIGHT_DIP: f32 = 58.0;
pub const FOOTER_HEIGHT_DIP: f32 = 34.0;
pub const BODY_PAD_X: f32 = 20.0;
pub const CONTENT_WIDTH_DIP: f32 = CLIENT_WIDTH_DIP - BODY_PAD_X * 2.0;

pub const RULE_ROW_H: f32 = 38.0;
pub const RULE_ROW_GAP: f32 = 4.0;
pub const CCD_CARD_GAP: f32 = 10.0;
pub const CORE_TILE_H: f32 = 28.0;
pub const CORE_TILE_GAP: f32 = 5.0;

pub const ID_EDIT_TARGET: usize = 201;
pub const ID_EDIT_SEARCH: usize = 202;
pub const ID_EDIT_MASK: usize = 203;

pub const WM_APP_EDIT_RETURN: u32 = 0x8000 + 110;
pub const WM_APP_EDIT_KILLFOCUS: u32 = 0x8000 + 111;
pub const WM_APP_EDIT_ESCAPE: u32 = 0x8000 + 112;
pub const WM_APP_EDIT_DOWN: u32 = 0x8000 + 113;
pub const WM_APP_EDIT_UP: u32 = 0x8000 + 114;

const RENAME_CLASS_NAME: &str = "OffCCD_RenameDialog_v2";
const ID_RENAME_EDIT: usize = 301;
const ID_RENAME_OK: usize = 1;
const ID_RENAME_CANCEL: usize = 2;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ViewKind {
    Edit,
    Rules,
    Matrix,
}

#[derive(Debug, Clone, Copy, PartialEq)]
pub struct RectF {
    pub left: f32,
    pub top: f32,
    pub right: f32,
    pub bottom: f32,
}

impl RectF {
    pub const fn new(left: f32, top: f32, right: f32, bottom: f32) -> Self {
        Self {
            left,
            top,
            right,
            bottom,
        }
    }

    pub const fn from_xywh(x: f32, y: f32, w: f32, h: f32) -> Self {
        Self {
            left: x,
            top: y,
            right: x + w,
            bottom: y + h,
        }
    }

    pub fn width(self) -> f32 {
        (self.right - self.left).max(0.0)
    }

    pub fn height(self) -> f32 {
        (self.bottom - self.top).max(0.0)
    }

    pub fn contains(self, x: f32, y: f32) -> bool {
        x >= self.left && x <= self.right && y >= self.top && y <= self.bottom
    }

    pub const fn inset(self, dx: f32, dy: f32) -> Self {
        Self {
            left: self.left + dx,
            top: self.top + dy,
            right: self.right - dx,
            bottom: self.bottom - dy,
        }
    }

    pub const fn to_d2d(self) -> D2D_RECT_F {
        D2D_RECT_F {
            left: self.left,
            top: self.top,
            right: self.right,
            bottom: self.bottom,
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum HitAction {
    TabEdit,
    TabRules,
    SettingsGear,
    ComboDrop,
    Preset(usize),
    ToggleCcd0,
    ToggleCcd1,
    ToggleCore0,
    ToggleSmt,
    ToggleOnlyCore0,
    PriorityMenu,
    OpenMatrix,
    SaveRule,
    RuleRow(usize),
    RuleNew,
    RuleImport,
    RuleDelete,
    RuleResetAll,
    MatrixDone,
    MatrixCore(usize),
    MatrixCcdAll(usize),
    MatrixCcdNone(usize),
    MatrixApply,
}

#[derive(Debug, Clone, Copy, PartialEq)]
pub struct HitZone {
    pub rect: RectF,
    pub action: HitAction,
}

pub fn dip_to_px(dip: f32, dpi: u32) -> i32 {
    let scale = dpi.max(96) as f32 / 96.0;
    (dip * scale).round() as i32
}

pub fn px_to_dip(px: i32, dpi: u32) -> f32 {
    let scale = dpi.max(96) as f32 / 96.0;
    px as f32 / scale
}

pub const fn target_combo_rect() -> RectF {
    RectF::from_xywh(BODY_PAD_X, 104.0, CONTENT_WIDTH_DIP, 38.0)
}

pub const fn target_edit_rect() -> RectF {
    RectF::from_xywh(BODY_PAD_X + 12.0, 113.0, CONTENT_WIDTH_DIP - 48.0, 20.0)
}

pub const fn search_box_rect() -> RectF {
    RectF::from_xywh(BODY_PAD_X, 104.0, CONTENT_WIDTH_DIP, 36.0)
}

pub const fn search_edit_rect() -> RectF {
    RectF::from_xywh(BODY_PAD_X + 34.0, 112.0, CONTENT_WIDTH_DIP - 44.0, 20.0)
}

pub const fn mask_box_rect(view: ViewKind) -> RectF {
    let y = match view {
        ViewKind::Edit | ViewKind::Rules => 360.0,
        ViewKind::Matrix => 392.0,
    };
    RectF::from_xywh(CLIENT_WIDTH_DIP - BODY_PAD_X - 166.0, y, 166.0, 30.0)
}

pub const fn mask_edit_rect(view: ViewKind) -> RectF {
    let box_r = mask_box_rect(view);
    RectF::new(
        box_r.left + 8.0,
        box_r.top + 6.0,
        box_r.right - 8.0,
        box_r.bottom - 5.0,
    )
}

pub const fn rules_viewport_rect() -> RectF {
    RectF::from_xywh(BODY_PAD_X, 150.0, CONTENT_WIDTH_DIP, 268.0)
}

pub const fn matrix_viewport_rect() -> RectF {
    RectF::from_xywh(BODY_PAD_X, 82.0, CONTENT_WIDTH_DIP, 294.0)
}

pub const fn cta_button_rect() -> RectF {
    RectF::from_xywh(BODY_PAD_X, 434.0, CONTENT_WIDTH_DIP, 40.0)
}

pub fn hit_test(zones: &[HitZone], x: f32, y: f32) -> Option<(usize, HitAction)> {
    zones
        .iter()
        .enumerate()
        .rev()
        .find(|(_, z)| z.rect.contains(x, y))
        .map(|(idx, z)| (idx, z.action))
}

pub fn scroll_offset_clamp(current: f32, content_height: f32, viewport_height: f32) -> f32 {
    let max_scroll = (content_height - viewport_height).max(0.0);
    if !current.is_finite() {
        return 0.0;
    }
    current.clamp(0.0, max_scroll)
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ProcessCandidate {
    pub name: String,
    pub is_saved: bool,
    pub is_blocked: bool,
    pub pid_count: usize,
}

fn is_reserved_name(name: &str) -> bool {
    name.eq_ignore_ascii_case("Global") || name.eq_ignore_ascii_case("Presets")
}

/// Merges saved rules and running process names into deduplicated, ranked autocomplete candidates.
pub fn filter_process_candidates(
    rules: &[ProcessRule],
    running: &[String],
    active_pid_counts: &HashMap<String, usize>,
    query: &str,
) -> Vec<ProcessCandidate> {
    let q = query.trim().to_lowercase();
    let mut map: BTreeMap<String, ProcessCandidate> = BTreeMap::new();

    for rule in rules {
        let name = rule.name.trim();
        if name.is_empty() || is_reserved_name(name) {
            continue;
        }
        let lower = name.to_lowercase();
        let pid_count = active_pid_counts.get(&lower).copied().unwrap_or(0);
        map.entry(lower).or_insert_with(|| ProcessCandidate {
            name: name.to_string(),
            is_saved: true,
            is_blocked: is_blocked_process(name),
            pid_count,
        });
    }

    for raw_name in running {
        let name = raw_name.trim();
        if name.is_empty() || is_reserved_name(name) {
            continue;
        }
        let lower = name.to_lowercase();
        let pid_count = active_pid_counts.get(&lower).copied().unwrap_or(0);
        map.entry(lower).or_insert_with(|| ProcessCandidate {
            name: name.to_string(),
            is_saved: false,
            is_blocked: is_blocked_process(name),
            pid_count,
        });
    }

    let mut out: Vec<ProcessCandidate> = map
        .into_iter()
        .filter(|(lower, _)| q.is_empty() || lower.starts_with(&q))
        .map(|(_, c)| c)
        .collect();

    out.sort_by(|a, b| {
        let al = a.name.to_lowercase();
        let bl = b.name.to_lowercase();
        b.is_saved
            .cmp(&a.is_saved)
            .then_with(|| (b.pid_count > 0).cmp(&(a.pid_count > 0)))
            .then_with(|| al.cmp(&bl))
    });

    out
}

pub fn filter_rules<'a>(rules: &'a [ProcessRule], query: &str) -> Vec<(usize, &'a ProcessRule)> {
    let q = query.trim().to_lowercase();
    rules
        .iter()
        .enumerate()
        .filter(|(_, r)| q.is_empty() || r.name.to_lowercase().contains(&q))
        .collect()
}

pub fn to_wide_null(s: &str) -> Vec<u16> {
    s.encode_utf16().chain(std::iter::once(0)).collect()
}

pub fn get_window_text(hwnd: HWND) -> String {
    if hwnd.is_invalid() {
        return String::new();
    }
    let len = unsafe { GetWindowTextLengthW(hwnd) };
    if len <= 0 {
        return String::new();
    }
    let mut buf = vec![0u16; len as usize + 1];
    let copied = unsafe { GetWindowTextW(hwnd, &mut buf) };
    if copied <= 0 {
        return String::new();
    }
    String::from_utf16_lossy(&buf[..copied as usize])
}

pub fn create_ui_font(dpi: u32, mono: bool, size_dip: f32) -> Option<OwnedFont> {
    let height = -dip_to_px(size_dip, dpi).max(8);
    let face = if mono {
        w!("Cascadia Mono")
    } else {
        w!("Microsoft YaHei UI")
    };
    let hfont = unsafe {
        CreateFontW(
            height,
            0,
            0,
            0,
            if mono { 600 } else { 400 },
            0,
            0,
            0,
            DEFAULT_CHARSET,
            OUT_DEFAULT_PRECIS,
            CLIP_DEFAULT_PRECIS,
            CLEARTYPE_QUALITY,
            0,
            face,
        )
    };
    OwnedFont::new(hfont)
}

unsafe extern "system" fn edit_subclass_proc(
    hwnd: HWND,
    msg: u32,
    wparam: WPARAM,
    lparam: LPARAM,
    uid_subclass: usize,
    ref_data: usize,
) -> LRESULT {
    let parent = HWND(ref_data as *mut c_void);
    match msg {
        WM_KEYDOWN => {
            if wparam.0 == VK_RETURN.0 as usize {
                let _ = unsafe {
                    PostMessageW(Some(parent), WM_APP_EDIT_RETURN, WPARAM(uid_subclass), LPARAM(0))
                };
                return LRESULT(0);
            }
            if wparam.0 == VK_ESCAPE.0 as usize {
                let _ = unsafe {
                    PostMessageW(Some(parent), WM_APP_EDIT_ESCAPE, WPARAM(uid_subclass), LPARAM(0))
                };
                return LRESULT(0);
            }
            if uid_subclass == ID_EDIT_TARGET {
                if wparam.0 == VK_DOWN.0 as usize {
                    let _ = unsafe {
                        PostMessageW(Some(parent), WM_APP_EDIT_DOWN, WPARAM(uid_subclass), LPARAM(0))
                    };
                    return LRESULT(0);
                }
                if wparam.0 == VK_UP.0 as usize {
                    let _ = unsafe {
                        PostMessageW(Some(parent), WM_APP_EDIT_UP, WPARAM(uid_subclass), LPARAM(0))
                    };
                    return LRESULT(0);
                }
            }
        }
        WM_CHAR => {
            if wparam.0 == 13 || wparam.0 == 10 || wparam.0 == 27 {
                return LRESULT(0);
            }
        }
        WM_KILLFOCUS => {
            let _ = unsafe {
                PostMessageW(
                    Some(parent),
                    WM_APP_EDIT_KILLFOCUS,
                    WPARAM(uid_subclass),
                    LPARAM(0),
                )
            };
        }
        WM_NCDESTROY => {
            unsafe {
                let _ = RemoveWindowSubclass(hwnd, Some(edit_subclass_proc), uid_subclass);
            }
        }
        _ => {}
    }
    unsafe { DefSubclassProc(hwnd, msg, wparam, lparam) }
}

pub struct EditControls {
    pub target: HWND,
    pub search: HWND,
    pub mask: HWND,
    pub suppress_change: bool,
}

impl EditControls {
    pub fn create(parent: HWND, hinst: HINSTANCE) -> Result<Self, String> {
        let style = WINDOW_STYLE(WS_CHILD.0 | WS_TABSTOP.0 | ES_AUTOHSCROLL as u32);
        let target = unsafe {
            CreateWindowExW(
                WINDOW_EX_STYLE(0),
                w!("EDIT"),
                w!(""),
                style,
                0,
                0,
                10,
                10,
                Some(parent),
                Some(HMENU(ID_EDIT_TARGET as *mut c_void)),
                Some(hinst),
                None,
            )
        }
        .map_err(|e| format!("create target edit failed: {e}"))?;

        let search = unsafe {
            CreateWindowExW(
                WINDOW_EX_STYLE(0),
                w!("EDIT"),
                w!(""),
                style,
                0,
                0,
                10,
                10,
                Some(parent),
                Some(HMENU(ID_EDIT_SEARCH as *mut c_void)),
                Some(hinst),
                None,
            )
        }
        .map_err(|e| format!("create search edit failed: {e}"))?;

        let mask = unsafe {
            CreateWindowExW(
                WINDOW_EX_STYLE(0),
                w!("EDIT"),
                w!(""),
                WINDOW_STYLE(style.0 | 0x0002), // ES_RIGHT
                0,
                0,
                10,
                10,
                Some(parent),
                Some(HMENU(ID_EDIT_MASK as *mut c_void)),
                Some(hinst),
                None,
            )
        }
        .map_err(|e| format!("create mask edit failed: {e}"))?;

        unsafe {
            let parent_ref = parent.0 as usize;
            let _ = SetWindowSubclass(target, Some(edit_subclass_proc), ID_EDIT_TARGET, parent_ref);
            let _ = SetWindowSubclass(search, Some(edit_subclass_proc), ID_EDIT_SEARCH, parent_ref);
            let _ = SetWindowSubclass(mask, Some(edit_subclass_proc), ID_EDIT_MASK, parent_ref);
        }

        Ok(Self {
            target,
            search,
            mask,
            suppress_change: false,
        })
    }

    pub fn hwnd_for(&self, id: usize) -> HWND {
        match id {
            ID_EDIT_TARGET => self.target,
            ID_EDIT_SEARCH => self.search,
            ID_EDIT_MASK => self.mask,
            _ => HWND::default(),
        }
    }

    pub fn apply_fonts(&self, ui_font: HFONT, mono_font: HFONT) {
        unsafe {
            if !ui_font.is_invalid() {
                let _ = SendMessageW(
                    self.target,
                    WM_SETFONT,
                    Some(WPARAM(ui_font.0 as usize)),
                    Some(LPARAM(1)),
                );
                let _ = SendMessageW(
                    self.search,
                    WM_SETFONT,
                    Some(WPARAM(ui_font.0 as usize)),
                    Some(LPARAM(1)),
                );
            }
            if !mono_font.is_invalid() {
                let _ = SendMessageW(
                    self.mask,
                    WM_SETFONT,
                    Some(WPARAM(mono_font.0 as usize)),
                    Some(LPARAM(1)),
                );
            }
        }
    }

    pub fn set_cue_banners(&self, lang: Lang) {
        let s = strings(lang);
        let target_cue = to_wide_null(s.target_placeholder);
        let search_cue = to_wide_null(s.search_placeholder);
        unsafe {
            let _ = SendMessageW(
                self.target,
                EM_SETCUEBANNER,
                Some(WPARAM(1)),
                Some(LPARAM(target_cue.as_ptr() as isize)),
            );
            let _ = SendMessageW(
                self.search,
                EM_SETCUEBANNER,
                Some(WPARAM(1)),
                Some(LPARAM(search_cue.as_ptr() as isize)),
            );
        }
    }

    pub fn sync_layout(&self, view: ViewKind, dpi: u32) {
        let show_target = view == ViewKind::Edit;
        let show_search = view == ViewKind::Rules;
        let show_mask = view == ViewKind::Edit || view == ViewKind::Matrix;

        position_edit(self.target, target_edit_rect(), dpi, show_target);
        position_edit(self.search, search_edit_rect(), dpi, show_search);
        position_edit(self.mask, mask_edit_rect(view), dpi, show_mask);
    }

    pub fn get_text(&self, id: usize) -> String {
        get_window_text(self.hwnd_for(id))
    }

    pub fn set_text(&mut self, id: usize, text: &str) {
        let hwnd = self.hwnd_for(id);
        if hwnd.is_invalid() {
            return;
        }
        if get_window_text(hwnd) == text {
            return;
        }
        let wide = to_wide_null(text);
        self.suppress_change = true;
        unsafe {
            let _ = SetWindowTextW(hwnd, PCWSTR(wide.as_ptr()));
        }
        self.suppress_change = false;
    }

    pub fn focus_target(&self) {
        unsafe {
            let _ = SetFocus(Some(self.target));
        }
    }
}

impl Drop for EditControls {
    fn drop(&mut self) {
        // Primary removal happens inside `edit_subclass_proc` on `WM_NCDESTROY`.
        // This fallback only runs if the child windows are still alive during drop.
        unsafe {
            for (hwnd, uid) in [
                (self.target, ID_EDIT_TARGET),
                (self.search, ID_EDIT_SEARCH),
                (self.mask, ID_EDIT_MASK),
            ] {
                if !hwnd.is_invalid() && IsWindow(Some(hwnd)).as_bool() {
                    let _ = RemoveWindowSubclass(hwnd, Some(edit_subclass_proc), uid);
                }
            }
        }
    }
}

fn position_edit(hwnd: HWND, rect: RectF, dpi: u32, visible: bool) {
    if hwnd.is_invalid() {
        return;
    }
    let x = dip_to_px(rect.left, dpi);
    let y = dip_to_px(rect.top, dpi);
    let w = dip_to_px(rect.width(), dpi).max(8);
    let h = dip_to_px(rect.height(), dpi).max(8);
    unsafe {
        let _ = SetWindowPos(hwnd, None, x, y, w, h, SWP_NOZORDER | SWP_NOACTIVATE);
        let _ = ShowWindow(hwnd, if visible { SW_SHOW } else { SW_HIDE });
    }
}

fn track_popup_owned(hwnd: HWND, hmenu: HMENU, x: i32, y: i32) -> Option<u32> {
    let _ = unsafe { SetForegroundWindow(hwnd) };
    let cmd = unsafe {
        TrackPopupMenuEx(
            hmenu,
            (TPM_RETURNCMD | TPM_RIGHTBUTTON | TPM_LEFTALIGN | TPM_TOPALIGN).0,
            x,
            y,
            hwnd,
            None,
        )
    };
    let _ = unsafe { PostMessageW(Some(hwnd), WM_NULL, WPARAM(0), LPARAM(0)) };
    (cmd.0 > 0).then_some(cmd.0 as u32)
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SettingsAction {
    ToggleAutoStart,
    ToggleSilent,
    ToggleHideTray,
    ToggleSkipUnchanged,
    SetInterval(u32),
    SetTheme(ThemeMode),
    SetLang(Lang),
    TogglePause,
    OpenConfigDir,
    ResetAll,
}

const CMD_SET_AUTOSTART: u32 = 2001;
const CMD_SET_SILENT: u32 = 2002;
const CMD_SET_HIDE_TRAY: u32 = 2003;
const CMD_SET_SKIP_UNCHANGED: u32 = 2004;
const CMD_SET_PAUSE: u32 = 2005;
const CMD_SET_OPEN_DIR: u32 = 2006;
const CMD_SET_RESET_ALL: u32 = 2007;
const CMD_SET_INTERVAL_BASE: u32 = 2100;
const CMD_SET_THEME_SYSTEM: u32 = 2201;
const CMD_SET_THEME_DARK: u32 = 2202;
const CMD_SET_THEME_LIGHT: u32 = 2203;
const CMD_SET_LANG_ZH: u32 = 2301;
const CMD_SET_LANG_EN: u32 = 2302;

fn append_check_item(hmenu: HMENU, id: u32, label: &str, checked: bool) -> Option<()> {
    let wide = to_wide_null(label);
    let flags = MF_STRING | if checked { MF_CHECKED } else { MF_UNCHECKED };
    unsafe { AppendMenuW(hmenu, flags, id as usize, PCWSTR(wide.as_ptr())).ok() }
}

fn attach_submenu(parent: HMENU, label: &str, sub: OwnedMenu) -> Option<()> {
    let wide = to_wide_null(label);
    let sub_raw = sub.raw();
    unsafe {
        AppendMenuW(parent, MF_POPUP, sub_raw.0 as usize, PCWSTR(wide.as_ptr())).ok()?;
    }
    // Ownership of `sub` transfers to `parent`, which destroys attached submenus on DestroyMenu.
    std::mem::forget(sub);
    Some(())
}

pub fn show_settings_menu(
    hwnd: HWND,
    screen_x: i32,
    screen_y: i32,
    cfg: &Config,
    autostart_enabled: bool,
) -> Option<SettingsAction> {
    let s = strings(cfg.global.language);
    let menu = OwnedMenu::new(unsafe { CreatePopupMenu() }.ok()?)?;
    let hmenu = menu.raw();

    append_check_item(hmenu, CMD_SET_AUTOSTART, s.auto_start, autostart_enabled)?;
    append_check_item(hmenu, CMD_SET_SILENT, s.silent_start, cfg.global.silent)?;
    append_check_item(hmenu, CMD_SET_HIDE_TRAY, s.hide_tray, cfg.global.hide_tray)?;
    append_check_item(
        hmenu,
        CMD_SET_SKIP_UNCHANGED,
        s.skip_unchanged,
        cfg.global.skip_unchanged,
    )?;
    unsafe { AppendMenuW(hmenu, MF_SEPARATOR, 0, None).ok()? };

    let interval_sub = OwnedMenu::new(unsafe { CreatePopupMenu() }.ok()?)?;
    for (idx, &sec) in ALLOWED_INTERVALS.iter().enumerate() {
        append_check_item(
            interval_sub.raw(),
            CMD_SET_INTERVAL_BASE + idx as u32,
            &format!("{sec}s"),
            cfg.global.interval_sec == sec,
        )?;
    }
    attach_submenu(hmenu, s.scan_interval, interval_sub)?;

    let theme_sub = OwnedMenu::new(unsafe { CreatePopupMenu() }.ok()?)?;
    for (id, mode) in [
        (CMD_SET_THEME_SYSTEM, ThemeMode::System),
        (CMD_SET_THEME_DARK, ThemeMode::Dark),
        (CMD_SET_THEME_LIGHT, ThemeMode::Light),
    ] {
        append_check_item(
            theme_sub.raw(),
            id,
            theme_label(mode, cfg.global.language),
            cfg.global.theme == mode,
        )?;
    }
    attach_submenu(hmenu, s.theme, theme_sub)?;

    let lang_sub = OwnedMenu::new(unsafe { CreatePopupMenu() }.ok()?)?;
    append_check_item(
        lang_sub.raw(),
        CMD_SET_LANG_ZH,
        "中文",
        cfg.global.language == Lang::Zh,
    )?;
    append_check_item(
        lang_sub.raw(),
        CMD_SET_LANG_EN,
        "English",
        cfg.global.language == Lang::En,
    )?;
    attach_submenu(hmenu, s.language, lang_sub)?;

    unsafe { AppendMenuW(hmenu, MF_SEPARATOR, 0, None).ok()? };
    let pause_w = to_wide_null(if cfg.global.paused {
        s.resume_monitor
    } else {
        s.pause_monitor
    });
    let dir_w = to_wide_null(s.open_config_dir);
    let reset_w = to_wide_null(s.reset_all);
    unsafe {
        AppendMenuW(hmenu, MF_STRING, CMD_SET_PAUSE as usize, PCWSTR(pause_w.as_ptr())).ok()?;
        AppendMenuW(hmenu, MF_STRING, CMD_SET_OPEN_DIR as usize, PCWSTR(dir_w.as_ptr())).ok()?;
        AppendMenuW(
            hmenu,
            MF_STRING,
            CMD_SET_RESET_ALL as usize,
            PCWSTR(reset_w.as_ptr()),
        )
        .ok()?;
    }

    let cmd = track_popup_owned(hwnd, hmenu, screen_x, screen_y)?;
    match cmd {
        CMD_SET_AUTOSTART => Some(SettingsAction::ToggleAutoStart),
        CMD_SET_SILENT => Some(SettingsAction::ToggleSilent),
        CMD_SET_HIDE_TRAY => Some(SettingsAction::ToggleHideTray),
        CMD_SET_SKIP_UNCHANGED => Some(SettingsAction::ToggleSkipUnchanged),
        CMD_SET_THEME_SYSTEM => Some(SettingsAction::SetTheme(ThemeMode::System)),
        CMD_SET_THEME_DARK => Some(SettingsAction::SetTheme(ThemeMode::Dark)),
        CMD_SET_THEME_LIGHT => Some(SettingsAction::SetTheme(ThemeMode::Light)),
        CMD_SET_LANG_ZH => Some(SettingsAction::SetLang(Lang::Zh)),
        CMD_SET_LANG_EN => Some(SettingsAction::SetLang(Lang::En)),
        CMD_SET_PAUSE => Some(SettingsAction::TogglePause),
        CMD_SET_OPEN_DIR => Some(SettingsAction::OpenConfigDir),
        CMD_SET_RESET_ALL => Some(SettingsAction::ResetAll),
        id if id >= CMD_SET_INTERVAL_BASE
            && ((id - CMD_SET_INTERVAL_BASE) as usize) < ALLOWED_INTERVALS.len() =>
        {
            let sec = ALLOWED_INTERVALS[(id - CMD_SET_INTERVAL_BASE) as usize];
            Some(SettingsAction::SetInterval(sec))
        }
        _ => None,
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum PresetAction {
    SaveToSlot,
    Rename,
}

const CMD_PRESET_SAVE: u32 = 3001;
const CMD_PRESET_RENAME: u32 = 3002;

pub fn show_preset_menu(
    hwnd: HWND,
    screen_x: i32,
    screen_y: i32,
    lang: Lang,
) -> Option<PresetAction> {
    let s = strings(lang);
    let menu = OwnedMenu::new(unsafe { CreatePopupMenu() }.ok()?)?;
    let save_w = to_wide_null(s.save_to_preset);
    let rename_w = to_wide_null(s.rename_preset);
    unsafe {
        AppendMenuW(
            menu.raw(),
            MF_STRING,
            CMD_PRESET_SAVE as usize,
            PCWSTR(save_w.as_ptr()),
        )
        .ok()?;
        AppendMenuW(
            menu.raw(),
            MF_STRING,
            CMD_PRESET_RENAME as usize,
            PCWSTR(rename_w.as_ptr()),
        )
        .ok()?;
    }
    match track_popup_owned(hwnd, menu.raw(), screen_x, screen_y)? {
        CMD_PRESET_SAVE => Some(PresetAction::SaveToSlot),
        CMD_PRESET_RENAME => Some(PresetAction::Rename),
        _ => None,
    }
}

const ALL_PRIORITIES: [Priority; 6] = [
    Priority::Inherit,
    Priority::Idle,
    Priority::BelowNormal,
    Priority::Normal,
    Priority::AboveNormal,
    Priority::High,
];
const CMD_PRIORITY_BASE: u32 = 4001;

pub fn show_priority_menu(
    hwnd: HWND,
    screen_x: i32,
    screen_y: i32,
    current: Priority,
    lang: Lang,
) -> Option<Priority> {
    let menu = OwnedMenu::new(unsafe { CreatePopupMenu() }.ok()?)?;
    for (idx, &prio) in ALL_PRIORITIES.iter().enumerate() {
        append_check_item(
            menu.raw(),
            CMD_PRIORITY_BASE + idx as u32,
            priority_label(prio, lang),
            prio == current,
        )?;
    }
    let cmd = track_popup_owned(hwnd, menu.raw(), screen_x, screen_y)?;
    let idx = cmd.checked_sub(CMD_PRIORITY_BASE)? as usize;
    ALL_PRIORITIES.get(idx).copied()
}

pub fn pick_ini_file(
    hwnd: HWND,
    title: &str,
    ini_label: &str,
    all_label: &str,
) -> Option<PathBuf> {
    let mut filter = Vec::<u16>::new();
    filter.extend(ini_label.encode_utf16());
    filter.push(0);
    filter.extend("*.ini".encode_utf16());
    filter.push(0);
    filter.extend(all_label.encode_utf16());
    filter.push(0);
    filter.extend("*.*".encode_utf16());
    filter.push(0);
    filter.push(0);

    let mut file_buf = vec![0u16; 32768];
    let title_w = to_wide_null(title);

    let mut ofn = OPENFILENAMEW {
        lStructSize: std::mem::size_of::<OPENFILENAMEW>() as u32,
        hwndOwner: hwnd,
        lpstrFilter: PCWSTR(filter.as_ptr()),
        nFilterIndex: 1,
        lpstrFile: PWSTR(file_buf.as_mut_ptr()),
        nMaxFile: file_buf.len() as u32,
        lpstrTitle: PCWSTR(title_w.as_ptr()),
        Flags: OFN_FILEMUSTEXIST | OFN_PATHMUSTEXIST | OFN_HIDEREADONLY | OFN_NOCHANGEDIR,
        ..Default::default()
    };

    if !unsafe { GetOpenFileNameW(&mut ofn) }.as_bool() {
        return None;
    }
    let end = file_buf
        .iter()
        .position(|&c| c == 0)
        .unwrap_or(file_buf.len());
    (end > 0).then(|| PathBuf::from(OsString::from_wide(&file_buf[..end])))
}

pub fn choose_import_mode(hwnd: HWND, title: &str, msg: &str) -> Option<bool> {
    let title_w = to_wide_null(title);
    let msg_w = to_wide_null(msg);
    let res = unsafe {
        MessageBoxW(
            Some(hwnd),
            PCWSTR(msg_w.as_ptr()),
            PCWSTR(title_w.as_ptr()),
            MB_YESNOCANCEL | MB_ICONQUESTION,
        )
    };
    if res == IDYES {
        Some(false)
    } else if res == IDNO {
        Some(true)
    } else {
        None
    }
}

pub fn show_info_warning(hwnd: HWND, title: &str, msg: &str) {
    let title_w = to_wide_null(title);
    let msg_w = to_wide_null(msg);
    unsafe {
        let _ = MessageBoxW(
            Some(hwnd),
            PCWSTR(msg_w.as_ptr()),
            PCWSTR(title_w.as_ptr()),
            MB_OK | MB_ICONERROR,
        );
    }
}

pub fn confirm_reset_all(hwnd: HWND, title: &str, msg: &str) -> bool {
    let title_w = to_wide_null(title);
    let msg_w = to_wide_null(msg);
    let res = unsafe {
        MessageBoxW(
            Some(hwnd),
            PCWSTR(msg_w.as_ptr()),
            PCWSTR(title_w.as_ptr()),
            MB_YESNO | MB_ICONQUESTION | MB_DEFBUTTON2,
        )
    };
    res == IDYES
}

struct RenameDialogState {
    edit: HWND,
    bg_brush: Option<OwnedBrush>,
    edit_brush: Option<OwnedBrush>,
    bg_color: COLORREF,
    edit_bg_color: COLORREF,
    fg_color: COLORREF,
    accepted: bool,
    result: Option<String>,
    done: bool,
}

unsafe extern "system" fn rename_dialog_proc(
    hwnd: HWND,
    msg: u32,
    wparam: WPARAM,
    lparam: LPARAM,
) -> LRESULT {
    if msg == WM_NCCREATE {
        let cs = lparam.0 as *const windows::Win32::UI::WindowsAndMessaging::CREATESTRUCTW;
        if !cs.is_null() {
            let ptr = unsafe { (*cs).lpCreateParams as isize };
            unsafe { SetWindowLongPtrW(hwnd, GWLP_USERDATA, ptr) };
        }
        return unsafe { DefWindowProcW(hwnd, msg, wparam, lparam) };
    }

    let state_ptr = unsafe { GetWindowLongPtrW(hwnd, GWLP_USERDATA) as *mut RenameDialogState };
    if state_ptr.is_null() {
        return unsafe { DefWindowProcW(hwnd, msg, wparam, lparam) };
    }
    let state = unsafe { &mut *state_ptr };

    match msg {
        WM_COMMAND => {
            let ctrl_id = wparam.0 & 0xFFFF;
            if ctrl_id == ID_RENAME_OK {
                let text = get_window_text(state.edit).trim().to_string();
                state.result = (!text.is_empty()).then_some(text);
                state.accepted = true;
                state.done = true;
                let _ = unsafe { DestroyWindow(hwnd) };
                return LRESULT(0);
            } else if ctrl_id == ID_RENAME_CANCEL {
                state.accepted = false;
                state.done = true;
                let _ = unsafe { DestroyWindow(hwnd) };
                return LRESULT(0);
            }
        }
        WM_ERASEBKGND => {
            if let Some(brush) = &state.bg_brush {
                let hdc = HDC(wparam.0 as *mut c_void);
                let mut rc = RECT::default();
                if unsafe { GetClientRect(hwnd, &mut rc) }.is_ok() {
                    unsafe {
                        let _ = FillRect(hdc, &rc, brush.raw());
                    }
                    return LRESULT(1);
                }
            }
        }
        WM_CTLCOLORSTATIC => {
            let hdc = HDC(wparam.0 as *mut c_void);
            unsafe {
                SetTextColor(hdc, state.fg_color);
                SetBkColor(hdc, state.bg_color);
            }
            if let Some(brush) = &state.bg_brush {
                return LRESULT(brush.raw().0 as isize);
            }
        }
        WM_CTLCOLOREDIT => {
            let hdc = HDC(wparam.0 as *mut c_void);
            unsafe {
                SetTextColor(hdc, state.fg_color);
                SetBkColor(hdc, state.edit_bg_color);
            }
            if let Some(brush) = &state.edit_brush {
                return LRESULT(brush.raw().0 as isize);
            }
        }
        WM_CTLCOLORBTN => {
            if let Some(brush) = &state.bg_brush {
                return LRESULT(brush.raw().0 as isize);
            }
        }
        WM_CLOSE => {
            state.accepted = false;
            state.done = true;
            let _ = unsafe { DestroyWindow(hwnd) };
            return LRESULT(0);
        }
        WM_DESTROY => {
            state.done = true;
            if !state.edit.is_invalid() && unsafe { IsWindow(Some(state.edit)).as_bool() } {
                unsafe {
                    let _ = RemoveWindowSubclass(state.edit, Some(rename_edit_subclass), 1);
                }
                state.edit = HWND::default();
            }
            return LRESULT(0);
        }
        WM_NCDESTROY => {
            unsafe {
                SetWindowLongPtrW(hwnd, GWLP_USERDATA, 0);
            }
        }
        _ => {}
    }

    unsafe { DefWindowProcW(hwnd, msg, wparam, lparam) }
}

unsafe extern "system" fn rename_edit_subclass(
    hwnd: HWND,
    msg: u32,
    wparam: WPARAM,
    lparam: LPARAM,
    uid_subclass: usize,
    ref_data: usize,
) -> LRESULT {
    let dlg = HWND(ref_data as *mut c_void);
    if msg == WM_KEYDOWN {
        if wparam.0 == VK_RETURN.0 as usize {
            let _ = unsafe { PostMessageW(Some(dlg), WM_COMMAND, WPARAM(ID_RENAME_OK), LPARAM(0)) };
            return LRESULT(0);
        }
        if wparam.0 == VK_ESCAPE.0 as usize {
            let _ =
                unsafe { PostMessageW(Some(dlg), WM_COMMAND, WPARAM(ID_RENAME_CANCEL), LPARAM(0)) };
            return LRESULT(0);
        }
    } else if msg == WM_CHAR && (wparam.0 == 13 || wparam.0 == 10 || wparam.0 == 27) {
        return LRESULT(0);
    } else if msg == WM_NCDESTROY {
        unsafe {
            let _ = RemoveWindowSubclass(hwnd, Some(rename_edit_subclass), uid_subclass);
        }
    }
    unsafe { DefSubclassProc(hwnd, msg, wparam, lparam) }
}

struct ParentEnableGuard(HWND);
impl ParentEnableGuard {
    fn new(parent: HWND) -> Self {
        if !parent.is_invalid() {
            unsafe {
                let _ = EnableWindow(parent, false);
            }
        }
        Self(parent)
    }
}
impl Drop for ParentEnableGuard {
    fn drop(&mut self) {
        if !self.0.is_invalid() && unsafe { IsWindow(Some(self.0)).as_bool() } {
            unsafe {
                let _ = EnableWindow(self.0, true);
                let _ = SetForegroundWindow(self.0);
            }
        }
    }
}

struct DialogDestroyGuard(HWND);
impl Drop for DialogDestroyGuard {
    fn drop(&mut self) {
        if !self.0.is_invalid() && unsafe { IsWindow(Some(self.0)).as_bool() } {
            unsafe {
                SetWindowLongPtrW(self.0, GWLP_USERDATA, 0);
                let _ = DestroyWindow(self.0);
            }
        }
    }
}

static REGISTER_RENAME_CLASS: Once = Once::new();

#[allow(clippy::too_many_arguments)]
pub fn prompt_rename_preset(
    parent: HWND,
    title: &str,
    prompt: &str,
    initial: &str,
    ok_text: &str,
    cancel_text: &str,
    is_dark: bool,
    dpi: u32,
) -> Option<String> {
    let hinst: HINSTANCE = unsafe { GetModuleHandleW(None).ok()?.into() };
    let class_w = to_wide_null(RENAME_CLASS_NAME);
    REGISTER_RENAME_CLASS.call_once(|| {
        let wc = WNDCLASSEXW {
            cbSize: std::mem::size_of::<WNDCLASSEXW>() as u32,
            style: CS_HREDRAW | CS_VREDRAW,
            lpfnWndProc: Some(rename_dialog_proc),
            hInstance: hinst,
            hCursor: unsafe { LoadCursorW(None, IDC_ARROW).unwrap_or_default() },
            lpszClassName: PCWSTR(class_w.as_ptr()),
            ..Default::default()
        };
        unsafe {
            let _ = RegisterClassExW(&wc);
        }
    });

    let p = Palette::for_dark(is_dark);
    let bg_color = COLORREF(p.popover_bg.to_colorref());
    let edit_bg_color = COLORREF(p.edit_bg_rgb().to_colorref());
    let fg_color = COLORREF(p.fg.to_colorref());

    let mut state = RenameDialogState {
        edit: HWND::default(),
        bg_brush: OwnedBrush::new(unsafe { CreateSolidBrush(bg_color) }),
        edit_brush: OwnedBrush::new(unsafe { CreateSolidBrush(edit_bg_color) }),
        bg_color,
        edit_bg_color,
        fg_color,
        accepted: false,
        result: None,
        done: false,
    };

    let dlg_w = dip_to_px(300.0, dpi);
    let dlg_h = dip_to_px(154.0, dpi);
    let mut parent_rect = RECT::default();
    let (x, y) = if unsafe { GetWindowRect(parent, &mut parent_rect) }.is_ok() {
        (
            parent_rect.left + ((parent_rect.right - parent_rect.left) - dlg_w) / 2,
            parent_rect.top + ((parent_rect.bottom - parent_rect.top) - dlg_h) / 2,
        )
    } else {
        (200, 200)
    };

    let title_w = to_wide_null(title);
    let font = create_ui_font(dpi, false, 12.5);
    let dlg = unsafe {
        CreateWindowExW(
            WINDOW_EX_STYLE(0),
            PCWSTR(class_w.as_ptr()),
            PCWSTR(title_w.as_ptr()),
            WINDOW_STYLE(WS_POPUP.0 | WS_CAPTION.0 | WS_SYSMENU.0),
            x,
            y,
            dlg_w,
            dlg_h,
            Some(parent),
            None,
            Some(hinst),
            Some((&mut state as *mut RenameDialogState).cast()),
        )
    }
    .ok()?;

    // Drop order: `_dlg_guard` destroys `dlg` (and clears GWLP_USERDATA) before
    // `_parent_guard` re-enables `parent`, then `font` and `state` drop cleanly.
    let _parent_guard = ParentEnableGuard::new(parent);
    let _dlg_guard = DialogDestroyGuard(dlg);

    let _ = apply_dwm(dlg, is_dark);

    let mut client = RECT::default();
    let _ = unsafe { GetClientRect(dlg, &mut client) };
    let cw = client.right - client.left;
    let ch = client.bottom - client.top;
    let pad = dip_to_px(16.0, dpi);

    let prompt_w = to_wide_null(prompt);
    let lbl = unsafe {
        CreateWindowExW(
            WINDOW_EX_STYLE(0),
            w!("STATIC"),
            PCWSTR(prompt_w.as_ptr()),
            WINDOW_STYLE(WS_CHILD.0 | WS_VISIBLE.0), // SS_LEFT = 0
            pad,
            pad,
            (cw - pad * 2).max(80),
            dip_to_px(22.0, dpi),
            Some(dlg),
            None,
            Some(hinst),
            None,
        )
    }
    .ok();

    let init_w = to_wide_null(initial);
    let edit = unsafe {
        CreateWindowExW(
            WINDOW_EX_STYLE(0),
            w!("EDIT"),
            PCWSTR(init_w.as_ptr()),
            WINDOW_STYLE(WS_CHILD.0 | WS_VISIBLE.0 | WS_TABSTOP.0 | ES_AUTOHSCROLL as u32),
            pad,
            pad + dip_to_px(26.0, dpi),
            (cw - pad * 2).max(80),
            dip_to_px(28.0, dpi),
            Some(dlg),
            Some(HMENU(ID_RENAME_EDIT as *mut c_void)),
            Some(hinst),
            None,
        )
    }
    .ok();

    let btn_w = dip_to_px(76.0, dpi);
    let btn_h = dip_to_px(28.0, dpi);
    let btn_y = ch - pad - btn_h;
    let gap = dip_to_px(8.0, dpi);

    let cancel_w = to_wide_null(cancel_text);
    let cancel_btn = unsafe {
        CreateWindowExW(
            WINDOW_EX_STYLE(0),
            w!("BUTTON"),
            PCWSTR(cancel_w.as_ptr()),
            WINDOW_STYLE(WS_CHILD.0 | WS_VISIBLE.0 | WS_TABSTOP.0 | BS_PUSHBUTTON as u32),
            cw - pad - btn_w,
            btn_y,
            btn_w,
            btn_h,
            Some(dlg),
            Some(HMENU(ID_RENAME_CANCEL as *mut c_void)),
            Some(hinst),
            None,
        )
    }
    .ok();

    let ok_w = to_wide_null(ok_text);
    let ok_btn = unsafe {
        CreateWindowExW(
            WINDOW_EX_STYLE(0),
            w!("BUTTON"),
            PCWSTR(ok_w.as_ptr()),
            WINDOW_STYLE(WS_CHILD.0 | WS_VISIBLE.0 | WS_TABSTOP.0 | BS_DEFPUSHBUTTON as u32),
            cw - pad - btn_w * 2 - gap,
            btn_y,
            btn_w,
            btn_h,
            Some(dlg),
            Some(HMENU(ID_RENAME_OK as *mut c_void)),
            Some(hinst),
            None,
        )
    }
    .ok();

    if let Some(ref f) = font {
        let hf = WPARAM(f.raw().0 as usize);
        for h in [lbl, edit, cancel_btn, ok_btn].into_iter().flatten() {
            unsafe {
                let _ = SendMessageW(h, WM_SETFONT, Some(hf), Some(LPARAM(1)));
            }
        }
    }

    if let Some(e) = edit {
        state.edit = e;
        unsafe {
            let _ = SetWindowSubclass(e, Some(rename_edit_subclass), 1, dlg.0 as usize);
        }
    }

    unsafe {
        let _ = ShowWindow(dlg, SW_SHOW);
        if !state.edit.is_invalid() {
            let _ = SetFocus(Some(state.edit));
            // Select all initial text (EM_SETSEL = 0x00B1).
            let _ = SendMessageW(state.edit, 0x00B1, Some(WPARAM(0)), Some(LPARAM(-1)));
        }
    }

    let mut msg = MSG::default();
    while !state.done {
        let ret = unsafe { GetMessageW(&mut msg, None, 0, 0) };
        if ret.0 == 0 {
            unsafe { PostQuitMessage(msg.wParam.0 as i32) };
            break;
        }
        if ret.0 < 0 {
            break;
        }
        unsafe {
            if !IsDialogMessageW(dlg, &msg).as_bool() {
                let _ = TranslateMessage(&msg);
                DispatchMessageW(&msg);
            }
        }
    }

    if state.accepted {
        state.result
    } else {
        None
    }
}

pub fn screen_pt_from_client(hwnd: HWND, dip_x: f32, dip_y: f32, dpi: u32) -> (i32, i32) {
    let mut pt = POINT {
        x: dip_to_px(dip_x, dpi),
        y: dip_to_px(dip_y, dpi),
    };
    let _ = unsafe { windows::Win32::Graphics::Gdi::ClientToScreen(hwnd, &mut pt) };
    (pt.x, pt.y)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::topology::RuleFlags;

    fn sample_rule(name: &str) -> ProcessRule {
        ProcessRule {
            name: name.to_string(),
            flags: RuleFlags::default(),
        }
    }

    #[test]
    fn hit_test_prefers_topmost_zone_and_handles_misses() {
        let zones = vec![
            HitZone {
                rect: RectF::new(0.0, 0.0, 100.0, 100.0),
                action: HitAction::TabEdit,
            },
            HitZone {
                rect: RectF::new(20.0, 20.0, 60.0, 60.0),
                action: HitAction::SaveRule,
            },
        ];

        assert_eq!(hit_test(&zones, 5.0, 5.0), Some((0, HitAction::TabEdit)));
        assert_eq!(hit_test(&zones, 30.0, 30.0), Some((1, HitAction::SaveRule)));
        assert_eq!(hit_test(&zones, 100.0, 100.0), Some((0, HitAction::TabEdit)));
        assert_eq!(hit_test(&zones, 101.0, 50.0), None);
        assert_eq!(hit_test(&[], 10.0, 10.0), None);
    }

    #[test]
    fn scroll_offset_clamp_bounds_and_sanitizes_non_finite() {
        assert_eq!(scroll_offset_clamp(-10.0, 500.0, 200.0), 0.0);
        assert_eq!(scroll_offset_clamp(120.0, 500.0, 200.0), 120.0);
        assert_eq!(scroll_offset_clamp(999.0, 500.0, 200.0), 300.0);
        assert_eq!(scroll_offset_clamp(50.0, 150.0, 200.0), 0.0);
        assert_eq!(scroll_offset_clamp(f32::NAN, 500.0, 200.0), 0.0);
        assert_eq!(scroll_offset_clamp(f32::INFINITY, 500.0, 200.0), 0.0);
    }

    #[test]
    fn filter_process_candidates_excludes_reserved_dedups_and_ranks() {
        let rules = vec![
            sample_rule("Global"),
            sample_rule("Presets"),
            sample_rule("cs2.exe"),
            sample_rule("MyCSHelper.exe"),
        ];
        let running = vec![
            "CS2.EXE".to_string(),
            "csgo.exe".to_string(),
            "explorer.exe".to_string(),
            "global".to_string(),
            "presets".to_string(),
            "chrome.exe".to_string(),
        ];
        let mut counts = HashMap::new();
        counts.insert("cs2.exe".to_string(), 1);
        counts.insert("explorer.exe".to_string(), 1);
        counts.insert("chrome.exe".to_string(), 8);

        let all = filter_process_candidates(&rules, &running, &counts, "");
        assert!(!all.iter().any(|c| c.name.eq_ignore_ascii_case("global")));
        assert!(!all.iter().any(|c| c.name.eq_ignore_ascii_case("presets")));
        assert_eq!(all.iter().filter(|c| c.name.eq_ignore_ascii_case("cs2.exe")).count(), 1);
        // Empty query ranks saved -> running -> alphabetical.
        assert_eq!(all[0].name, "cs2.exe");
        assert_eq!(all[1].name, "MyCSHelper.exe");
        assert_eq!(all[2].name, "chrome.exe");
        assert_eq!(all[3].name, "explorer.exe");
        assert_eq!(all[4].name, "csgo.exe");
        let explorer = all.iter().find(|c| c.name == "explorer.exe").unwrap();
        assert!(explorer.is_blocked);
        assert!(!explorer.is_saved);

        let filtered = filter_process_candidates(&rules, &running, &counts, "CS");
        // Prefix-only case-insensitive match: `MyCSHelper.exe` must NOT match `"CS"`.
        assert_eq!(filtered.len(), 2);
        assert_eq!(filtered[0].name, "cs2.exe");
        assert!(filtered[0].is_saved);
        assert_eq!(filtered[0].pid_count, 1);
        assert_eq!(filtered[1].name, "csgo.exe");
        assert!(!filtered.iter().any(|c| c.name == "MyCSHelper.exe"));
    }

    #[test]
    fn filter_process_candidates_prefix_excludes_substring_matches() {
        let rules = vec![sample_rule("my_game_helper.exe"), sample_rule("Game.exe")];
        let running = vec!["super_game.exe".to_string(), "gamebar.exe".to_string()];
        let counts = HashMap::new();

        let hits = filter_process_candidates(&rules, &running, &counts, "game");
        let names: Vec<&str> = hits.iter().map(|c| c.name.as_str()).collect();
        assert_eq!(names, vec!["Game.exe", "gamebar.exe"]);
    }

    #[test]
    fn filter_rules_matches_case_insensitively_and_preserves_source_indices() {
        let rules = vec![
            sample_rule("Alpha.exe"),
            sample_rule("直播伴侣.exe"),
            sample_rule("beta.exe"),
        ];
        let hits = filter_rules(&rules, "BETA");
        assert_eq!(hits.len(), 1);
        assert_eq!(hits[0].0, 2);
        assert_eq!(hits[0].1.name, "beta.exe");

        let zh_hits = filter_rules(&rules, "直播");
        assert_eq!(zh_hits.len(), 1);
        assert_eq!(zh_hits[0].0, 1);
    }
}
