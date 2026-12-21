pub mod dropdown;
pub mod render;
pub mod theme;
pub mod widgets;

use std::cell::RefCell;
use std::ffi::c_void;
use std::path::PathBuf;
use std::sync::{Arc, OnceLock};
use std::time::{Duration, Instant};

use windows::core::{w, PCWSTR};
use windows::Win32::Foundation::{
    COLORREF, HINSTANCE, HWND, LPARAM, LRESULT, POINT, RECT, S_FALSE, S_OK, WPARAM,
};
use windows::Win32::Graphics::Gdi::{
    BeginPaint, CreateSolidBrush, EndPaint, InvalidateRect, ScreenToClient, SetBkColor,
    SetTextColor, HDC, PAINTSTRUCT,
};
use windows::Win32::System::Com::{CoInitializeEx, CoUninitialize, COINIT_APARTMENTTHREADED};
use windows::Win32::System::LibraryLoader::GetModuleHandleW;
use windows::Win32::UI::Controls::WM_MOUSELEAVE;
use windows::Win32::UI::HiDpi::{
    AdjustWindowRectExForDpi, GetDpiForSystem, GetDpiForWindow, GetSystemMetricsForDpi,
};
use windows::Win32::UI::Input::KeyboardAndMouse::{
    GetDoubleClickTime, TrackMouseEvent, TME_LEAVE, TRACKMOUSEEVENT,
};
use windows::Win32::UI::Shell::ShellExecuteW;
use windows::Win32::UI::WindowsAndMessaging::{
    CreateWindowExW, DefWindowProcW, DestroyWindow, DispatchMessageW, GetClientRect, GetMessageW,
    GetSystemMetrics, GetWindowLongPtrW, IsIconic, IsWindow, IsWindowVisible, KillTimer,
    LoadCursorW, LoadIconW, LoadImageW, PostQuitMessage, RegisterClassExW, RegisterWindowMessageW,
    SendMessageW, SetCursor, SetForegroundWindow, SetTimer, SetWindowLongPtrW, SetWindowPos,
    ShowWindow, SystemParametersInfoW, TranslateMessage, CREATESTRUCTW, CS_HREDRAW, CS_VREDRAW,
    EN_CHANGE, GWLP_USERDATA, HICON, ICON_BIG, ICON_SMALL, IDC_ARROW, IDC_HAND, IDI_APPLICATION,
    IMAGE_ICON, LR_DEFAULTCOLOR, MSG, SM_CXICON, SM_CXSCREEN, SM_CXSMICON, SM_CYICON, SM_CYSCREEN,
    SM_CYSMICON, SPI_GETWORKAREA, SWP_NOACTIVATE, SWP_NOZORDER, SW_HIDE, SW_RESTORE, SW_SHOW,
    SW_SHOWNORMAL, SYSTEM_PARAMETERS_INFO_UPDATE_FLAGS, WA_INACTIVE, WINDOW_EX_STYLE, WINDOW_STYLE,
    WM_ACTIVATE, WM_CLOSE, WM_COMMAND, WM_CONTEXTMENU, WM_CTLCOLOREDIT, WM_DESTROY, WM_DPICHANGED,
    WM_ERASEBKGND, WM_LBUTTONDOWN, WM_LBUTTONUP, WM_MOUSEMOVE, WM_MOUSEWHEEL, WM_MOVE, WM_NCCREATE,
    WM_NCDESTROY, WM_PAINT, WM_RBUTTONDOWN, WM_RBUTTONUP, WM_SETCURSOR, WM_SETICON,
    WM_SETTINGCHANGE, WM_TIMER, WNDCLASSEXW, WS_CAPTION, WS_CLIPCHILDREN, WS_MINIMIZEBOX,
    WS_OVERLAPPED, WS_SYSMENU,
};

use crate::autostart;
use crate::config::{self, is_blocked_process, save_atomic, Config, ThemeMode};
use crate::handles::{OwnedBrush, OwnedFont, OwnedIcon};
use crate::i18n::strings;
use crate::monitor::{
    list_running_names, reset_all_processes, MonitorController, MonitorSnapshot,
    WM_APP_MONITOR_UPDATE,
};
use crate::topology::{format_group_mask, parse_group_mask, GroupMask, RuleFlags, Topology};
use crate::tray::{TrayCommand, TrayIcon, WM_APP_TRAY};

use self::dropdown::{ProcessDropdown, WM_APP_DROPDOWN_PICK};
use self::render::{RenderState, Renderer};
use self::theme::{apply_dwm, resolve_dark, Palette};
use self::widgets::{
    choose_import_mode, confirm_reset_all, create_ui_font, dip_to_px, filter_process_candidates,
    filter_rules, hit_test, pick_ini_file, prompt_rename_preset, px_to_dip, screen_pt_from_client,
    scroll_offset_clamp, show_info_warning, show_preset_menu, show_priority_menu,
    show_settings_menu, target_combo_rect, to_wide_null, EditControls, HitAction, HitZone,
    PresetAction, ProcessCandidate, SettingsAction, ViewKind, CLIENT_HEIGHT_DIP, CLIENT_WIDTH_DIP,
    ID_EDIT_MASK, ID_EDIT_SEARCH, ID_EDIT_TARGET, WM_APP_EDIT_DOWN, WM_APP_EDIT_ESCAPE,
    WM_APP_EDIT_KILLFOCUS, WM_APP_EDIT_RETURN, WM_APP_EDIT_UP,
};

pub const WINDOW_CLASS: &str = "OffCCD_MainWindow_v2";
const APP_ICON_RESOURCE_ID: usize = 1;
const TIMER_ID_TOAST: usize = 1;
const TOAST_DURATION_MS: u32 = 1800;

static SHOW_WINDOW_MSG: OnceLock<u32> = OnceLock::new();

pub fn show_window_message() -> u32 {
    *SHOW_WINDOW_MSG.get_or_init(|| unsafe { RegisterWindowMessageW(w!("Off-CCD.ShowWindow")) })
}

struct ComGuard(bool);
impl Drop for ComGuard {
    fn drop(&mut self) {
        if self.0 {
            unsafe { CoUninitialize() };
        }
    }
}

pub struct AppContext {
    pub hwnd: HWND,
    pub hinst: HINSTANCE,
    pub config_path: PathBuf,
    pub exe_path: PathBuf,
    pub config: Config,
    pub topology: Arc<Topology>,
    pub monitor: MonitorController,
    pub tray: Option<TrayIcon>,
    pub renderer: Renderer,
    pub edits: EditControls,
    pub dropdown: ProcessDropdown,
    pub view: ViewKind,
    pub draft_name: String,
    pub draft_flags: RuleFlags,
    pub matrix_draft_mask: GroupMask,
    pub prev_valid_mask: GroupMask,
    pub search_query: String,
    pub selected_rule: Option<String>,
    pub scroll_rules: f32,
    pub scroll_matrix: f32,
    pub rules_content_h: f32,
    pub matrix_content_h: f32,
    pub hit_zones: Vec<HitZone>,
    pub hover_action: Option<HitAction>,
    pub toast: Option<(String, Instant)>,
    pub toast_timer_active: bool,
    pub last_click: Option<(usize, Instant)>,
    pub cached_autostart: bool,
    pub running_snapshot: MonitorSnapshot,
    pub is_dark: bool,
    pub dpi: u32,
    pub edit_bg_brush: Option<OwnedBrush>,
    pub ui_font: Option<OwnedFont>,
    pub mono_font: Option<OwnedFont>,
    pub big_icon: Option<OwnedIcon>,
    pub small_icon: Option<OwnedIcon>,
    pub tracking_mouse: bool,
    pub show_window_msg: u32,
}

impl AppContext {
    fn format_mask(&self, gm: GroupMask) -> String {
        let count = self.topology.max_threads_in_group(gm.group);
        format_group_mask(gm, count)
    }

    fn build_tray_tooltip(&self) -> String {
        let s = strings(self.config.global.language);
        let status = if self.config.global.paused {
            s.status_paused
        } else {
            s.status_monitoring
        };
        format!(
            "{} · {} · {} {} · {} {}",
            s.app_title,
            status,
            self.config.rules.len(),
            s.rules_unit,
            self.running_snapshot.total_active_pids,
            s.pid_unit
        )
    }

    fn refresh_tray_tooltip(&mut self) {
        let tip = self.build_tray_tooltip();
        if let Some(tray) = self.tray.as_mut() {
            tray.update_tooltip(&tip);
        }
    }

    fn rebuild_edit_brush(&mut self) {
        let palette = Palette::for_dark(self.is_dark);
        let bg_ref = COLORREF(palette.edit_bg_rgb().to_colorref());
        if let Some(brush) = OwnedBrush::new(unsafe { CreateSolidBrush(bg_ref) }) {
            self.edit_bg_brush = Some(brush);
        }
    }

    fn rebuild_fonts(&mut self) {
        let new_ui = create_ui_font(self.dpi, false, 12.5);
        let new_mono = create_ui_font(self.dpi, true, 12.0);
        let ui_h = new_ui.as_ref().map(OwnedFont::raw).unwrap_or_default();
        let mono_h = new_mono.as_ref().map(OwnedFont::raw).unwrap_or_default();
        self.edits.apply_fonts(ui_h, mono_h);
        if new_ui.is_some() {
            self.ui_font = new_ui;
        }
        if new_mono.is_some() {
            self.mono_font = new_mono;
        }
    }

    fn sync_edits_from_state(&mut self) {
        let active_mask = match self.view {
            ViewKind::Matrix => self.matrix_draft_mask,
            ViewKind::Edit | ViewKind::Rules => self.topology.calculate_mask(&self.draft_flags),
        };
        self.prev_valid_mask = active_mask;
        let mask_text = self.format_mask(active_mask);
        let target_text = self.draft_name.clone();
        let search_text = self.search_query.clone();

        self.edits.set_text(ID_EDIT_TARGET, &target_text);
        self.edits.set_text(ID_EDIT_SEARCH, &search_text);
        self.edits.set_text(ID_EDIT_MASK, &mask_text);
        self.edits.set_cue_banners(self.config.global.language);
        self.edits.sync_layout(self.view, self.dpi);
    }

    fn sync_mask_edit_only(&mut self) {
        let active_mask = match self.view {
            ViewKind::Matrix => self.matrix_draft_mask,
            ViewKind::Edit | ViewKind::Rules => self.topology.calculate_mask(&self.draft_flags),
        };
        self.prev_valid_mask = active_mask;
        let mask_text = self.format_mask(active_mask);
        self.edits.set_text(ID_EDIT_MASK, &mask_text);
    }

    fn invalidate(&self) {
        if !self.hwnd.is_invalid() {
            unsafe {
                let _ = InvalidateRect(Some(self.hwnd), None, false);
            }
        }
    }

    fn show_toast(&mut self, msg: String) {
        let expiry = Instant::now() + Duration::from_millis(TOAST_DURATION_MS as u64);
        self.toast = Some((msg, expiry));
        if !self.hwnd.is_invalid() {
            let timer_id = unsafe { SetTimer(Some(self.hwnd), TIMER_ID_TOAST, TOAST_DURATION_MS, None) };
            self.toast_timer_active = timer_id != 0;
        }
        self.invalidate();
    }

    fn try_commit_config(&mut self, next: Config, success_toast: Option<String>) -> bool {
        if save_atomic(&self.config_path, &next).is_err() {
            let msg = strings(self.config.global.language).save_failed.to_string();
            self.show_toast(msg);
            return false;
        }

        let prev_hide_tray = self.config.global.hide_tray;
        let prev_theme = self.config.global.theme;
        let prev_lang = self.config.global.language;

        self.config = next;
        self.monitor.update_config(&self.config);

        if self.config.global.hide_tray != prev_hide_tray {
            if let Some(tray) = self.tray.as_mut() {
                tray.set_visible(!self.config.global.hide_tray);
            }
        }

        if self.config.global.theme != prev_theme {
            self.is_dark = resolve_dark(self.config.global.theme);
            let _ = apply_dwm(self.hwnd, self.is_dark);
            self.rebuild_edit_brush();
        }

        if self.config.global.language != prev_lang {
            self.edits.set_cue_banners(self.config.global.language);
        }

        self.dropdown
            .set_appearance(self.is_dark, self.dpi, self.config.global.language);

        self.refresh_tray_tooltip();
        if let Some(msg) = success_toast {
            self.show_toast(msg);
        } else {
            self.invalidate();
        }
        true
    }

    fn collect_process_candidates(&self, query: &str) -> Vec<ProcessCandidate> {
        let running = if self.running_snapshot.running_names.is_empty() {
            list_running_names()
        } else {
            self.running_snapshot.running_names.clone()
        };
        filter_process_candidates(
            &self.config.rules,
            &running,
            &self.running_snapshot.active_pid_counts,
            query,
        )
    }

    fn show_dropdown_for_query(&mut self, query: &str) {
        let candidates = self.collect_process_candidates(query);
        if candidates.is_empty() {
            self.dropdown.hide();
        } else {
            self.dropdown.show_for_combo(
                self.hwnd,
                candidates,
                self.is_dark,
                self.dpi,
                self.config.global.language,
            );
        }
    }

    fn switch_view(&mut self, next: ViewKind) {
        if self.view == next {
            return;
        }
        self.dropdown.hide();
        self.view = next;
        self.hover_action = None;
        self.last_click = None;
        self.hit_zones.clear();
        if next == ViewKind::Matrix {
            self.matrix_draft_mask = self.topology.calculate_mask(&self.draft_flags);
            self.scroll_matrix = 0.0;
        }
        self.sync_edits_from_state();
        self.invalidate();
    }

    fn commit_mask_edit_if_dirty(&mut self) -> bool {
        let raw = self.edits.get_text(ID_EDIT_MASK);
        let current_mask = match self.view {
            ViewKind::Matrix => self.matrix_draft_mask,
            ViewKind::Edit | ViewKind::Rules => self.topology.calculate_mask(&self.draft_flags),
        };
        let expected = self.format_mask(current_mask);
        if raw.trim().eq_ignore_ascii_case(&expected) {
            return true;
        }

        let s = strings(self.config.global.language);
        let parsed = match parse_group_mask(&raw) {
            Ok(gm) => gm,
            Err("mask cannot be zero") => {
                self.show_toast(s.zero_mask.to_string());
                self.edits.set_text(ID_EDIT_MASK, &expected);
                return false;
            }
            Err(_) => {
                self.show_toast(s.invalid_mask.to_string());
                self.edits.set_text(ID_EDIT_MASK, &expected);
                return false;
            }
        };

        let Ok(valid) = self.topology.intersect_custom_mask(parsed) else {
            self.show_toast(s.invalid_mask.to_string());
            self.edits.set_text(ID_EDIT_MASK, &expected);
            return false;
        };

        self.prev_valid_mask = valid;
        let normalized = self.format_mask(valid);
        if valid == current_mask {
            self.edits.set_text(ID_EDIT_MASK, &normalized);
            return true;
        }

        if self.view == ViewKind::Matrix {
            self.matrix_draft_mask = valid;
        } else {
            self.draft_flags.custom_mask = Some(valid);
            self.draft_flags.only_core0 = false;
        }
        self.edits.set_text(ID_EDIT_MASK, &normalized);
        self.invalidate();
        true
    }

    fn load_rule_into_draft(&mut self, name: &str) {
        if let Some(rule) = self.config.find_rule(name) {
            self.draft_name = rule.name.clone();
            self.draft_flags = rule.flags;
            self.selected_rule = Some(rule.name.clone());
        } else {
            self.draft_name = name.to_string();
        }
        self.sync_edits_from_state();
        self.invalidate();
    }

    fn apply_toggle(&mut self, action: HitAction) {
        let has_ccd1 = self.topology.ccds.len() > 1;
        match action {
            HitAction::ToggleOnlyCore0 => {
                self.draft_flags.custom_mask = None;
                self.draft_flags.only_core0 = !self.draft_flags.only_core0;
            }
            HitAction::ToggleCcd0 => {
                if self.draft_flags.only_core0 {
                    return;
                }
                self.draft_flags.custom_mask = None;
                self.draft_flags.ccd0 = !self.draft_flags.ccd0;
            }
            HitAction::ToggleCcd1 => {
                if !has_ccd1 || self.draft_flags.only_core0 {
                    return;
                }
                self.draft_flags.custom_mask = None;
                self.draft_flags.ccd1 = !self.draft_flags.ccd1;
            }
            HitAction::ToggleCore0 => {
                if self.draft_flags.only_core0 {
                    return;
                }
                self.draft_flags.custom_mask = None;
                self.draft_flags.core0 = !self.draft_flags.core0;
            }
            HitAction::ToggleSmt => {
                if self.draft_flags.only_core0 {
                    return;
                }
                self.draft_flags.custom_mask = None;
                self.draft_flags.smt = !self.draft_flags.smt;
            }
            _ => return,
        }
        self.sync_mask_edit_only();
        self.invalidate();
    }

    fn handle_matrix_core_click(&mut self, slot_idx: usize) {
        let Some(slot) = self.topology.slots.get(slot_idx) else {
            return;
        };
        if slot.index >= 64 {
            return;
        }
        let bit = 1u64 << slot.index;
        let next = if self.matrix_draft_mask.group != slot.group {
            GroupMask {
                group: slot.group,
                mask: bit,
            }
        } else {
            let toggled = self.matrix_draft_mask.mask ^ bit;
            if toggled == 0 {
                let msg = strings(self.config.global.language)
                    .need_one_thread
                    .to_string();
                self.show_toast(msg);
                return;
            }
            GroupMask {
                group: slot.group,
                mask: toggled,
            }
        };
        self.matrix_draft_mask = next;
        self.sync_mask_edit_only();
        self.invalidate();
    }

    fn handle_matrix_ccd_all(&mut self, ccd_idx: usize) {
        let Some(ccd) = self.topology.ccds.get(ccd_idx) else {
            return;
        };
        if self.matrix_draft_mask.group != ccd.group {
            self.matrix_draft_mask = GroupMask {
                group: ccd.group,
                mask: ccd.mask,
            };
        } else {
            self.matrix_draft_mask.mask |= ccd.mask;
        }
        self.sync_mask_edit_only();
        self.invalidate();
    }

    fn handle_matrix_ccd_none(&mut self, ccd_idx: usize) {
        let Some(ccd) = self.topology.ccds.get(ccd_idx) else {
            return;
        };
        if self.matrix_draft_mask.group != ccd.group {
            return;
        }
        let next = self.matrix_draft_mask.mask & !ccd.mask;
        if next == 0 {
            let msg = strings(self.config.global.language)
                .need_one_thread
                .to_string();
            self.show_toast(msg);
            return;
        }
        self.matrix_draft_mask.mask = next;
        self.sync_mask_edit_only();
        self.invalidate();
    }

    fn config_dir_path(&self) -> PathBuf {
        self.config_path
            .parent()
            .filter(|p| !p.as_os_str().is_empty())
            .map(|p| p.to_path_buf())
            .or_else(|| self.exe_path.parent().map(|p| p.to_path_buf()))
            .unwrap_or_else(|| PathBuf::from("."))
    }

    fn client_dims(&self) -> (u32, u32, f32, f32) {
        let mut rc = RECT::default();
        let _ = unsafe { GetClientRect(self.hwnd, &mut rc) };
        let w_px = (rc.right - rc.left).max(1) as u32;
        let h_px = (rc.bottom - rc.top).max(1) as u32;
        let w_dip = px_to_dip(w_px as i32, self.dpi);
        let h_dip = px_to_dip(h_px as i32, self.dpi);
        (w_px, h_px, w_dip, h_dip)
    }

    fn paint(&mut self) {
        let (w_px, h_px, w_dip, h_dip) = self.client_dims();
        let now = Instant::now();
        let toast_text = self
            .toast
            .as_ref()
            .and_then(|(text, exp)| (now < *exp).then_some(text.as_str()));
        let hover_action = self.hover_action;

        let state = RenderState {
            view: self.view,
            config: &self.config,
            topology: &self.topology,
            snapshot: &self.running_snapshot,
            draft_flags: self.draft_flags,
            matrix_draft_mask: self.matrix_draft_mask,
            search_query: &self.search_query,
            selected_rule: self.selected_rule.as_deref(),
            scroll_rules: self.scroll_rules,
            scroll_matrix: self.scroll_matrix,
            hover_action,
            toast_text,
            is_dark: self.is_dark,
            dpi: self.dpi,
            client_w_dip: w_dip,
            client_h_dip: h_dip,
            client_w_px: w_px,
            client_h_px: h_px,
        };

        let mut outcome = self.renderer.render(self.hwnd, &state, &mut self.hit_zones);
        if outcome.recreate_target {
            outcome = self.renderer.render(self.hwnd, &state, &mut self.hit_zones);
        }
        self.rules_content_h = outcome.rules_content_h;
        self.matrix_content_h = outcome.matrix_content_h;
        self.scroll_rules = scroll_offset_clamp(
            self.scroll_rules,
            self.rules_content_h,
            widgets::rules_viewport_rect().height(),
        );
        self.scroll_matrix = scroll_offset_clamp(
            self.scroll_matrix,
            self.matrix_content_h,
            widgets::matrix_viewport_rect().height(),
        );
    }
}

enum DeferredUiAction {
    None,
    SaveRule,
    OpenSettingsMenu,
    OpenPriorityMenu,
    OpenPresetMenu { slot: usize, sx: i32, sy: i32 },
    ImportRules,
    ConfirmResetAll,
    OpenConfigDir,
    ToggleTrayVisibilityWindow,
    ExitApp,
}

fn shell_open_dir(hwnd: HWND, dir: &std::path::Path) {
    let dir_w = to_wide_null(&dir.to_string_lossy());
    unsafe {
        let _ = ShellExecuteW(
            Some(hwnd),
            w!("open"),
            PCWSTR(dir_w.as_ptr()),
            None,
            None,
            SW_SHOWNORMAL,
        );
    }
}

fn bring_window_to_front(hwnd: HWND) {
    unsafe {
        if IsIconic(hwnd).as_bool() {
            let _ = ShowWindow(hwnd, SW_RESTORE);
        } else {
            let _ = ShowWindow(hwnd, SW_SHOW);
        }
        let _ = SetForegroundWindow(hwnd);
        let _ = InvalidateRect(Some(hwnd), None, false);
    }
}

fn run_deferred_action(cell: &RefCell<AppContext>, hwnd: HWND, action: DeferredUiAction) {
    match action {
        DeferredUiAction::None => {}
        DeferredUiAction::SaveRule => {
            let blocked_warning: Option<(String, String)> = {
                let mut ctx = cell.borrow_mut();
                ctx.dropdown.hide();
                ctx.draft_name = ctx.edits.get_text(ID_EDIT_TARGET);
                if !ctx.commit_mask_edit_if_dirty() {
                    return;
                }
                let name = ctx.draft_name.trim().to_string();
                let s = strings(ctx.config.global.language);
                let invalid = name.is_empty()
                    || name.chars().any(|c| c.is_control() || c == '[' || c == ']')
                    || !name.to_ascii_lowercase().ends_with(".exe");
                if invalid {
                    ctx.show_toast(s.invalid_rule_name.to_string());
                    return;
                }
                if is_blocked_process(&name) {
                    Some((
                        s.protected_title.to_string(),
                        format!("{}{}{}", s.protected_desc_prefix, name, s.protected_desc_suffix),
                    ))
                } else {
                    let mut next = ctx.config.clone();
                    if next.upsert_rule(&name, ctx.draft_flags).is_ok() {
                        let mask_hex = ctx.format_mask(ctx.topology.calculate_mask(&ctx.draft_flags));
                        let toast = format!("{} {} ({})", s.saved_toast, name, mask_hex);
                        if ctx.try_commit_config(next, Some(toast)) {
                            ctx.selected_rule = Some(name);
                            ctx.monitor.trigger_scan_now();
                        }
                    } else {
                        ctx.show_toast(s.invalid_rule_name.to_string());
                    }
                    None
                }
            };
            if let Some((title, desc)) = blocked_warning {
                show_info_warning(hwnd, &title, &desc);
            }
        }
        DeferredUiAction::OpenSettingsMenu => {
            let (cfg, autostart_on, sx, sy) = {
                let mut ctx = cell.borrow_mut();
                ctx.cached_autostart = autostart::is_enabled();
                let dpi = ctx.dpi;
                let (_, _, w_dip, _) = ctx.client_dims();
                let (sx, sy) = screen_pt_from_client(hwnd, w_dip - widgets::BODY_PAD_X - 180.0, 48.0, dpi);
                (ctx.config.clone(), ctx.cached_autostart, sx, sy)
            };
            let Some(chosen) = show_settings_menu(hwnd, sx, sy, &cfg, autostart_on) else {
                return;
            };
            match chosen {
                SettingsAction::ToggleAutoStart => {
                    let (target, exe_path, lang) = {
                        let ctx = cell.borrow();
                        (!ctx.cached_autostart, ctx.exe_path.clone(), ctx.config.global.language)
                    };
                    let res = autostart::set_enabled(target, &exe_path);
                    let mut ctx = cell.borrow_mut();
                    let s = strings(lang);
                    match res {
                        Ok(()) => {
                            ctx.cached_autostart = target;
                            ctx.show_toast(format!(
                                "{}: {}",
                                s.auto_start,
                                if target { "ON" } else { "OFF" }
                            ));
                        }
                        Err(_) => ctx.show_toast(s.autostart_failed.to_string()),
                    }
                }
                SettingsAction::ToggleSilent => {
                    let mut ctx = cell.borrow_mut();
                    let mut next = ctx.config.clone();
                    next.global.silent = !next.global.silent;
                    let msg = format!(
                        "{}: {}",
                        strings(next.global.language).silent_start,
                        if next.global.silent { "ON" } else { "OFF" }
                    );
                    ctx.try_commit_config(next, Some(msg));
                }
                SettingsAction::ToggleHideTray => {
                    let mut ctx = cell.borrow_mut();
                    let mut next = ctx.config.clone();
                    next.global.hide_tray = !next.global.hide_tray;
                    let msg = format!(
                        "{}: {}",
                        strings(next.global.language).hide_tray,
                        if next.global.hide_tray { "ON" } else { "OFF" }
                    );
                    ctx.try_commit_config(next, Some(msg));
                }
                SettingsAction::ToggleSkipUnchanged => {
                    let mut ctx = cell.borrow_mut();
                    let mut next = ctx.config.clone();
                    next.global.skip_unchanged = !next.global.skip_unchanged;
                    ctx.try_commit_config(next, None);
                }
                SettingsAction::SetInterval(sec) => {
                    let mut ctx = cell.borrow_mut();
                    let mut next = ctx.config.clone();
                    next.global.interval_sec = sec;
                    let msg = format!(
                        "{}: {}s",
                        strings(next.global.language).scan_interval,
                        sec
                    );
                    ctx.try_commit_config(next, Some(msg));
                }
                SettingsAction::SetTheme(mode) => {
                    let mut ctx = cell.borrow_mut();
                    let mut next = ctx.config.clone();
                    next.global.theme = mode;
                    ctx.try_commit_config(next, None);
                }
                SettingsAction::SetLang(lang) => {
                    let mut ctx = cell.borrow_mut();
                    let mut next = ctx.config.clone();
                    next.global.language = lang;
                    ctx.try_commit_config(next, None);
                }
                SettingsAction::TogglePause => {
                    let mut ctx = cell.borrow_mut();
                    let mut next = ctx.config.clone();
                    next.global.paused = !next.global.paused;
                    let s = strings(next.global.language);
                    let msg = if next.global.paused {
                        s.status_paused
                    } else {
                        s.status_monitoring
                    }
                    .to_string();
                    ctx.try_commit_config(next, Some(msg));
                }
                SettingsAction::OpenConfigDir => {
                    let dir = cell.borrow().config_dir_path();
                    shell_open_dir(hwnd, &dir);
                }
                SettingsAction::ResetAll => {
                    run_deferred_action(cell, hwnd, DeferredUiAction::ConfirmResetAll);
                }
            }
        }
        DeferredUiAction::OpenPriorityMenu => {
            let (current, lang, sx, sy) = {
                let ctx = cell.borrow();
                let btn_left = widgets::BODY_PAD_X + widgets::CONTENT_WIDTH_DIP - 134.0;
                let (sx, sy) = screen_pt_from_client(hwnd, btn_left, 352.0, ctx.dpi);
                (ctx.draft_flags.priority, ctx.config.global.language, sx, sy)
            };
            if let Some(prio) = show_priority_menu(hwnd, sx, sy, current, lang) {
                let mut ctx = cell.borrow_mut();
                ctx.draft_flags.priority = prio;
                ctx.invalidate();
            }
        }
        DeferredUiAction::OpenPresetMenu { slot, sx, sy } => {
            let lang = cell.borrow().config.global.language;
            let Some(chosen) = show_preset_menu(hwnd, sx, sy, lang) else {
                return;
            };
            match chosen {
                PresetAction::SaveToSlot => {
                    let mut ctx = cell.borrow_mut();
                    if !ctx.commit_mask_edit_if_dirty() {
                        return;
                    }
                    let mut next = ctx.config.clone();
                    next.presets[slot].flags = ctx.draft_flags;
                    let name = next.presets[slot].name.clone();
                    let toast = format!("{} → {}", strings(lang).saved_toast, name);
                    ctx.try_commit_config(next, Some(toast));
                }
                PresetAction::Rename => {
                    let (title, desc, initial, ok, cancel, is_dark, dpi) = {
                        let ctx = cell.borrow();
                        let s = strings(ctx.config.global.language);
                        (
                            s.rename_preset.to_string(),
                            s.rename_preset_desc.to_string(),
                            ctx.config.presets[slot].name.clone(),
                            s.ok.to_string(),
                            s.cancel.to_string(),
                            ctx.is_dark,
                            ctx.dpi,
                        )
                    };
                    if let Some(new_name) =
                        prompt_rename_preset(hwnd, &title, &desc, &initial, &ok, &cancel, is_dark, dpi)
                    {
                        let mut ctx = cell.borrow_mut();
                        let mut next = ctx.config.clone();
                        next.presets[slot].name = new_name;
                        ctx.try_commit_config(next, None);
                    }
                }
            }
        }
        DeferredUiAction::ImportRules => {
            let (lang, title, ini_label, all_label) = {
                let ctx = cell.borrow();
                let lang = ctx.config.global.language;
                let s = strings(lang);
                (
                    lang,
                    s.import_dialog_title.to_string(),
                    s.import_filter_ini.to_string(),
                    s.import_filter_all.to_string(),
                )
            };
            let Some(path) = pick_ini_file(hwnd, &title, &ini_label, &all_label) else {
                return;
            };
            let s = strings(lang);
            let imported = match config::load_strict_from_path(&path, config::MAX_IMPORT_BYTES) {
                Ok(cfg) => cfg,
                Err(_) => {
                    cell.borrow_mut().show_toast(s.import_read_failed.to_string());
                    return;
                }
            };
            if imported.rules.is_empty() {
                let mut msg = s.import_empty.to_string();
                if !imported.sanitized_removed.is_empty() {
                    msg.push_str(
                        &s.import_skipped_suffix
                            .replace("{n}", &imported.sanitized_removed.len().to_string()),
                    );
                }
                cell.borrow_mut().show_toast(msg);
                return;
            }
            let mode_desc = s
                .import_mode_desc
                .replace("{n}", &imported.rules.len().to_string());
            let Some(replace_all) = choose_import_mode(hwnd, s.import_mode_title, &mode_desc)
            else {
                return;
            };

            let mut ctx = cell.borrow_mut();
            let mut next = ctx.config.clone();
            let stats = next.merge_rules(
                &imported.rules,
                imported.sanitized_removed.len(),
                replace_all,
            );
            let mut summary = s
                .import_summary
                .replace("{total}", &stats.total.to_string())
                .replace("{added}", &stats.added.to_string())
                .replace("{updated}", &stats.updated.to_string());
            if stats.skipped_blocked > 0 {
                summary.push_str(
                    &s.import_skipped_suffix
                        .replace("{n}", &stats.skipped_blocked.to_string()),
                );
            }
            if ctx.try_commit_config(next, Some(summary)) {
                ctx.search_query.clear();
                ctx.edits.set_text(ID_EDIT_SEARCH, "");
                ctx.scroll_rules = 0.0;
                ctx.hover_action = None;
                ctx.last_click = None;
                ctx.selected_rule = ctx.config.rules.first().map(|r| r.name.clone());
                ctx.monitor.trigger_scan_now();
                ctx.invalidate();
            }
        }
        DeferredUiAction::ConfirmResetAll => {
            let (title, desc, topo, lang) = {
                let ctx = cell.borrow();
                let s = strings(ctx.config.global.language);
                (
                    s.reset_all_title.to_string(),
                    s.reset_all_desc.to_string(),
                    Arc::clone(&ctx.topology),
                    ctx.config.global.language,
                )
            };
            if confirm_reset_all(hwnd, &title, &desc) {
                let count = reset_all_processes(&topo);
                let s = strings(lang);
                let msg = format!("{}{}{}", s.reset_done_prefix, count, s.reset_done_suffix);
                cell.borrow_mut().show_toast(msg);
            }
        }
        DeferredUiAction::OpenConfigDir => {
            let dir = cell.borrow().config_dir_path();
            shell_open_dir(hwnd, &dir);
        }
        DeferredUiAction::ToggleTrayVisibilityWindow => {
            let visible = unsafe { IsWindowVisible(hwnd).as_bool() };
            if visible {
                if let Ok(mut ctx) = cell.try_borrow_mut() {
                    ctx.dropdown.hide();
                }
                unsafe {
                    let _ = ShowWindow(hwnd, SW_HIDE);
                }
            } else {
                bring_window_to_front(hwnd);
            }
        }
        DeferredUiAction::ExitApp => {
            unsafe {
                let _ = DestroyWindow(hwnd);
            }
        }
    }
}

fn handle_tray_menu(cell: &RefCell<AppContext>, hwnd: HWND) {
    let (paused, lang) = {
        let ctx = cell.borrow();
        (ctx.config.global.paused, ctx.config.global.language)
    };
    let Some(cmd) = TrayIcon::show_context_menu(hwnd, paused, lang) else {
        return;
    };
    match cmd {
        TrayCommand::Show => bring_window_to_front(hwnd),
        TrayCommand::TogglePause => {
            let mut ctx = cell.borrow_mut();
            let mut next = ctx.config.clone();
            next.global.paused = !next.global.paused;
            let s = strings(next.global.language);
            let msg = if next.global.paused {
                s.status_paused
            } else {
                s.status_monitoring
            }
            .to_string();
            ctx.try_commit_config(next, Some(msg));
        }
        TrayCommand::OpenConfigDir => run_deferred_action(cell, hwnd, DeferredUiAction::OpenConfigDir),
        TrayCommand::ResetAll => run_deferred_action(cell, hwnd, DeferredUiAction::ConfirmResetAll),
        TrayCommand::Exit => run_deferred_action(cell, hwnd, DeferredUiAction::ExitApp),
    }
}

fn is_immersive_color_set(lparam: LPARAM) -> bool {
    if lparam.0 == 0 {
        return false;
    }
    let target = "ImmersiveColorSet";
    let mut ptr = lparam.0 as *const u16;
    let mut chars = Vec::with_capacity(20);
    for _ in 0..32 {
        let ch = unsafe { *ptr };
        if ch == 0 {
            break;
        }
        chars.push(ch);
        ptr = unsafe { ptr.add(1) };
    }
    String::from_utf16_lossy(&chars).eq_ignore_ascii_case(target)
}

unsafe extern "system" fn main_wndproc(
    hwnd: HWND,
    msg: u32,
    wparam: WPARAM,
    lparam: LPARAM,
) -> LRESULT {
    if msg == WM_NCCREATE {
        let cs = lparam.0 as *const CREATESTRUCTW;
        if !cs.is_null() {
            let ptr = unsafe { (*cs).lpCreateParams as isize };
            unsafe { SetWindowLongPtrW(hwnd, GWLP_USERDATA, ptr) };
        }
        return unsafe { DefWindowProcW(hwnd, msg, wparam, lparam) };
    }

    let raw_ptr = unsafe { GetWindowLongPtrW(hwnd, GWLP_USERDATA) as *const RefCell<AppContext> };
    if raw_ptr.is_null() {
        return unsafe { DefWindowProcW(hwnd, msg, wparam, lparam) };
    }
    let cell = unsafe { &*raw_ptr };

    // Single-instance wake message (guarded against RegisterWindowMessageW failure == 0).
    let wake_msg = {
        cell.try_borrow()
            .ok()
            .map(|c| c.show_window_msg)
            .unwrap_or(0)
    };
    if wake_msg != 0 && msg == wake_msg {
        bring_window_to_front(hwnd);
        return LRESULT(0);
    }

    // Explorer restart tray recovery.
    let is_taskbar_created = {
        cell.try_borrow()
            .ok()
            .and_then(|c| c.tray.as_ref().map(|t| t.is_taskbar_created(msg)))
            .unwrap_or(false)
    };
    if is_taskbar_created {
        if let Ok(mut ctx) = cell.try_borrow_mut() {
            if let Some(tray) = ctx.tray.as_mut() {
                tray.recreate();
            }
        }
        return LRESULT(0);
    }

    match msg {
        WM_ERASEBKGND => return LRESULT(1),

        WM_PAINT => {
            let mut ps = PAINTSTRUCT::default();
            let _ = unsafe { BeginPaint(hwnd, &mut ps) };
            if let Ok(mut ctx) = cell.try_borrow_mut() {
                ctx.paint();
            }
            let _ = unsafe { EndPaint(hwnd, &ps) };
            return LRESULT(0);
        }

        WM_SETCURSOR => {
            let hit_client = (lparam.0 as u32 & 0xFFFF) == 1; // HTCLIENT
            if hit_client {
                let over_zone = cell
                    .try_borrow()
                    .ok()
                    .is_some_and(|c| c.hover_action.is_some());
                let cursor_id = if over_zone { IDC_HAND } else { IDC_ARROW };
                if let Ok(cursor) = unsafe { LoadCursorW(None, cursor_id) } {
                    unsafe { SetCursor(Some(cursor)) };
                    return LRESULT(1);
                }
            }
        }

        WM_MOUSEMOVE => {
            let x_px = (lparam.0 as u32 & 0xFFFF) as i16 as i32;
            let y_px = ((lparam.0 as u32 >> 16) & 0xFFFF) as i16 as i32;
            if let Ok(mut ctx) = cell.try_borrow_mut() {
                if !ctx.tracking_mouse {
                    let mut tme = TRACKMOUSEEVENT {
                        cbSize: std::mem::size_of::<TRACKMOUSEEVENT>() as u32,
                        dwFlags: TME_LEAVE,
                        hwndTrack: hwnd,
                        dwHoverTime: 0,
                    };
                    if unsafe { TrackMouseEvent(&mut tme) }.is_ok() {
                        ctx.tracking_mouse = true;
                    }
                }
                let x = px_to_dip(x_px, ctx.dpi);
                let y = px_to_dip(y_px, ctx.dpi);
                let new_hover = hit_test(&ctx.hit_zones, x, y).map(|(_, action)| action);
                if new_hover != ctx.hover_action {
                    ctx.hover_action = new_hover;
                    ctx.invalidate();
                }
            }
            return LRESULT(0);
        }

        WM_MOUSELEAVE => {
            if let Ok(mut ctx) = cell.try_borrow_mut() {
                ctx.tracking_mouse = false;
                if ctx.hover_action.take().is_some() {
                    ctx.invalidate();
                }
            }
            return LRESULT(0);
        }

        WM_MOUSEWHEEL => {
            let raw_delta = ((wparam.0 >> 16) as u16) as i16;
            let delta = raw_delta as f32 / 120.0;
            let mut pt = POINT {
                x: (lparam.0 as u32 & 0xFFFF) as i16 as i32,
                y: ((lparam.0 as u32 >> 16) & 0xFFFF) as i16 as i32,
            };
            let _ = unsafe { ScreenToClient(hwnd, &mut pt) };
            if let Ok(mut ctx) = cell.try_borrow_mut() {
                if ctx.dropdown.is_visible() {
                    let _ = ctx.dropdown.scroll_wheel(raw_delta);
                    return LRESULT(0);
                }
                let x = px_to_dip(pt.x, ctx.dpi);
                let y = px_to_dip(pt.y, ctx.dpi);
                match ctx.view {
                    ViewKind::Rules => {
                        let vp = widgets::rules_viewport_rect();
                        if vp.contains(x, y) {
                            let next = scroll_offset_clamp(
                                ctx.scroll_rules - delta * 42.0,
                                ctx.rules_content_h,
                                vp.height(),
                            );
                            if (next - ctx.scroll_rules).abs() > 0.1 {
                                ctx.scroll_rules = next;
                                ctx.hover_action = None;
                                ctx.invalidate();
                            }
                        }
                    }
                    ViewKind::Matrix => {
                        let vp = widgets::matrix_viewport_rect();
                        if vp.contains(x, y) {
                            let next = scroll_offset_clamp(
                                ctx.scroll_matrix - delta * 42.0,
                                ctx.matrix_content_h,
                                vp.height(),
                            );
                            if (next - ctx.scroll_matrix).abs() > 0.1 {
                                ctx.scroll_matrix = next;
                                ctx.hover_action = None;
                                ctx.invalidate();
                            }
                        }
                    }
                    ViewKind::Edit => {}
                }
            }
            return LRESULT(0);
        }

        WM_LBUTTONDOWN => {
            let x_px = (lparam.0 as u32 & 0xFFFF) as i16 as i32;
            let y_px = ((lparam.0 as u32 >> 16) & 0xFFFF) as i16 as i32;
            let deferred = {
                let Ok(mut ctx) = cell.try_borrow_mut() else {
                    return LRESULT(0);
                };
                let x = px_to_dip(x_px, ctx.dpi);
                let y = px_to_dip(y_px, ctx.dpi);
                let hit = hit_test(&ctx.hit_zones, x, y);
                let on_combo = hit.is_some_and(|(_, a)| a == HitAction::ComboDrop)
                    || (ctx.view == ViewKind::Edit && target_combo_rect().contains(x, y));
                if !on_combo {
                    ctx.dropdown.hide();
                }
                let Some((_, action)) = hit else {
                    return LRESULT(0);
                };
                match action {
                    HitAction::TabEdit => {
                        ctx.switch_view(ViewKind::Edit);
                        DeferredUiAction::None
                    }
                    HitAction::TabRules => {
                        ctx.switch_view(ViewKind::Rules);
                        DeferredUiAction::None
                    }
                    HitAction::SettingsGear => DeferredUiAction::OpenSettingsMenu,
                    HitAction::ComboDrop => {
                        if ctx.dropdown.is_visible() {
                            ctx.dropdown.hide();
                        } else {
                            ctx.edits.focus_target();
                            ctx.show_dropdown_for_query("");
                        }
                        DeferredUiAction::None
                    }
                    HitAction::Preset(slot) => {
                        let flags = ctx.config.presets[slot].flags;
                        let name = ctx.config.presets[slot].name.clone();
                        ctx.draft_flags = flags;
                        ctx.sync_mask_edit_only();
                        let msg = format!("{} {name}", strings(ctx.config.global.language).loaded_toast);
                        ctx.show_toast(msg);
                        DeferredUiAction::None
                    }
                    HitAction::ToggleCcd0
                    | HitAction::ToggleCcd1
                    | HitAction::ToggleCore0
                    | HitAction::ToggleSmt
                    | HitAction::ToggleOnlyCore0 => {
                        ctx.apply_toggle(action);
                        DeferredUiAction::None
                    }
                    HitAction::PriorityMenu => DeferredUiAction::OpenPriorityMenu,
                    HitAction::OpenMatrix => {
                        if ctx.commit_mask_edit_if_dirty() {
                            ctx.switch_view(ViewKind::Matrix);
                        }
                        DeferredUiAction::None
                    }
                    HitAction::SaveRule => DeferredUiAction::SaveRule,
                    HitAction::RuleRow(rule_idx) => {
                        let now = Instant::now();
                        let dbl_ms = unsafe { GetDoubleClickTime() }.clamp(200, 1000) as u64;
                        let is_double = ctx
                            .last_click
                            .is_some_and(|(prev, ts)| prev == rule_idx && now.duration_since(ts) <= Duration::from_millis(dbl_ms));
                        ctx.last_click = Some((rule_idx, now));

                        if let Some(rule) = ctx.config.rules.get(rule_idx).cloned() {
                            ctx.selected_rule = Some(rule.name.clone());
                            if is_double {
                                ctx.last_click = None;
                                ctx.draft_name = rule.name.clone();
                                ctx.draft_flags = rule.flags;
                                ctx.switch_view(ViewKind::Edit);
                                let msg = format!(
                                    "{} {}",
                                    strings(ctx.config.global.language).loaded_toast,
                                    rule.name
                                );
                                ctx.show_toast(msg);
                            } else {
                                ctx.invalidate();
                            }
                        }
                        DeferredUiAction::None
                    }
                    HitAction::RuleNew => {
                        ctx.draft_name.clear();
                        ctx.draft_flags = RuleFlags::default();
                        ctx.switch_view(ViewKind::Edit);
                        ctx.edits.focus_target();
                        DeferredUiAction::None
                    }
                    HitAction::RuleImport => DeferredUiAction::ImportRules,
                    HitAction::RuleDelete => {
                        ctx.last_click = None;
                        if let Some(sel) = ctx.selected_rule.clone() {
                            let visible = filter_rules(&ctx.config.rules, &ctx.search_query)
                                .iter()
                                .any(|(_, r)| r.name.eq_ignore_ascii_case(&sel));
                            if visible {
                                let mut next = ctx.config.clone();
                                if next.delete_rule(&sel) {
                                    let msg = format!(
                                        "{} {sel}",
                                        strings(next.global.language).deleted_toast
                                    );
                                    if ctx.try_commit_config(next, Some(msg)) {
                                        ctx.hover_action = None;
                                        ctx.selected_rule =
                                            filter_rules(&ctx.config.rules, &ctx.search_query)
                                                .first()
                                                .map(|(_, r)| r.name.clone());
                                        ctx.invalidate();
                                    }
                                }
                            }
                        }
                        DeferredUiAction::None
                    }
                    HitAction::RuleResetAll => DeferredUiAction::ConfirmResetAll,
                    HitAction::MatrixDone => {
                        ctx.switch_view(ViewKind::Edit);
                        DeferredUiAction::None
                    }
                    HitAction::MatrixCore(slot_idx) => {
                        ctx.handle_matrix_core_click(slot_idx);
                        DeferredUiAction::None
                    }
                    HitAction::MatrixCcdAll(ccd_idx) => {
                        ctx.handle_matrix_ccd_all(ccd_idx);
                        DeferredUiAction::None
                    }
                    HitAction::MatrixCcdNone(ccd_idx) => {
                        ctx.handle_matrix_ccd_none(ccd_idx);
                        DeferredUiAction::None
                    }
                    HitAction::MatrixApply => {
                        if ctx.commit_mask_edit_if_dirty() {
                            let gm = ctx.matrix_draft_mask;
                            ctx.draft_flags.custom_mask = Some(gm);
                            ctx.draft_flags.only_core0 = false;
                            let hex = ctx.format_mask(gm);
                            let msg = format!("{} {hex}", strings(ctx.config.global.language).apply_mask);
                            ctx.switch_view(ViewKind::Edit);
                            ctx.show_toast(msg);
                        }
                        DeferredUiAction::None
                    }
                }
            };
            run_deferred_action(cell, hwnd, deferred);
            return LRESULT(0);
        }

        WM_RBUTTONDOWN => {
            let x_px = (lparam.0 as u32 & 0xFFFF) as i16 as i32;
            let y_px = ((lparam.0 as u32 >> 16) & 0xFFFF) as i16 as i32;
            let deferred = {
                let Ok(ctx) = cell.try_borrow() else {
                    return LRESULT(0);
                };
                let x = px_to_dip(x_px, ctx.dpi);
                let y = px_to_dip(y_px, ctx.dpi);
                if let Some((_, HitAction::Preset(slot))) = hit_test(&ctx.hit_zones, x, y) {
                    let (sx, sy) = screen_pt_from_client(hwnd, x, y, ctx.dpi);
                    DeferredUiAction::OpenPresetMenu { slot, sx, sy }
                } else {
                    DeferredUiAction::None
                }
            };
            run_deferred_action(cell, hwnd, deferred);
            return LRESULT(0);
        }

        WM_COMMAND => {
            let ctrl_id = wparam.0 & 0xFFFF;
            let notify = (wparam.0 >> 16) & 0xFFFF;
            if notify == EN_CHANGE as usize {
                if let Ok(mut ctx) = cell.try_borrow_mut() {
                    if !ctx.edits.suppress_change {
                        if ctrl_id == ID_EDIT_TARGET {
                            let text = ctx.edits.get_text(ID_EDIT_TARGET);
                            ctx.draft_name = text.clone();
                            if ctx.view == ViewKind::Edit {
                                if text.trim().is_empty() {
                                    ctx.dropdown.hide();
                                } else {
                                    ctx.show_dropdown_for_query(&text);
                                }
                            }
                        } else if ctrl_id == ID_EDIT_SEARCH {
                            ctx.search_query = ctx.edits.get_text(ID_EDIT_SEARCH);
                            ctx.scroll_rules = 0.0;
                            ctx.last_click = None;
                            ctx.hover_action = None;
                            ctx.invalidate();
                        }
                    }
                }
                return LRESULT(0);
            }
        }

        WM_APP_EDIT_RETURN => {
            let ctrl_id = wparam.0;
            if ctrl_id == ID_EDIT_TARGET {
                let picked = if let Ok(mut ctx) = cell.try_borrow_mut() {
                    if ctx.dropdown.is_visible() {
                        if let Some(name) = ctx.dropdown.highlighted_name() {
                            ctx.dropdown.hide();
                            ctx.load_rule_into_draft(&name);
                            true
                        } else {
                            false
                        }
                    } else {
                        false
                    }
                } else {
                    false
                };
                if !picked {
                    run_deferred_action(cell, hwnd, DeferredUiAction::SaveRule);
                }
            } else if ctrl_id == ID_EDIT_MASK {
                if let Ok(mut ctx) = cell.try_borrow_mut() {
                    let _ = ctx.commit_mask_edit_if_dirty();
                }
            }
            return LRESULT(0);
        }

        WM_APP_EDIT_DOWN => {
            if wparam.0 == ID_EDIT_TARGET {
                if let Ok(mut ctx) = cell.try_borrow_mut() {
                    if ctx.view == ViewKind::Edit {
                        if ctx.dropdown.is_visible() {
                            ctx.dropdown.move_highlight(1);
                        } else {
                            let query = ctx.edits.get_text(ID_EDIT_TARGET);
                            let show_all =
                                query.trim().is_empty() || ctx.config.find_rule(&query).is_some();
                            let effective = if show_all { "" } else { query.as_str() };
                            ctx.show_dropdown_for_query(effective);
                            if ctx.dropdown.is_visible() {
                                ctx.dropdown.move_highlight(1);
                            }
                        }
                    }
                }
            }
            return LRESULT(0);
        }

        WM_APP_EDIT_UP => {
            if wparam.0 == ID_EDIT_TARGET {
                if let Ok(mut ctx) = cell.try_borrow_mut() {
                    if ctx.dropdown.is_visible() {
                        ctx.dropdown.move_highlight(-1);
                    }
                }
            }
            return LRESULT(0);
        }

        WM_APP_DROPDOWN_PICK => {
            if let Ok(mut ctx) = cell.try_borrow_mut() {
                if ctx.dropdown.is_visible() && ctx.dropdown.generation() == lparam.0 as u64 {
                    let picked = ctx.dropdown.item_name(wparam.0);
                    ctx.dropdown.hide();
                    if let Some(name) = picked {
                        ctx.load_rule_into_draft(&name);
                    }
                }
            }
            return LRESULT(0);
        }

        WM_APP_EDIT_KILLFOCUS => {
            let ctrl_id = wparam.0;
            if ctrl_id == ID_EDIT_MASK {
                if let Ok(mut ctx) = cell.try_borrow_mut() {
                    let _ = ctx.commit_mask_edit_if_dirty();
                }
            } else if ctrl_id == ID_EDIT_TARGET {
                if let Ok(mut ctx) = cell.try_borrow_mut() {
                    ctx.draft_name = ctx.edits.get_text(ID_EDIT_TARGET);
                    ctx.dropdown.hide();
                }
            }
            return LRESULT(0);
        }

        WM_APP_EDIT_ESCAPE => {
            let ctrl_id = wparam.0;
            if ctrl_id == ID_EDIT_TARGET {
                if let Ok(mut ctx) = cell.try_borrow_mut() {
                    if ctx.dropdown.is_visible() {
                        ctx.dropdown.hide();
                    }
                }
            } else if ctrl_id == ID_EDIT_MASK {
                if let Ok(mut ctx) = cell.try_borrow_mut() {
                    ctx.sync_mask_edit_only();
                }
            } else if ctrl_id == ID_EDIT_SEARCH {
                if let Ok(mut ctx) = cell.try_borrow_mut() {
                    ctx.search_query.clear();
                    ctx.edits.set_text(ID_EDIT_SEARCH, "");
                    ctx.scroll_rules = 0.0;
                    ctx.invalidate();
                }
            }
            return LRESULT(0);
        }

        WM_CTLCOLOREDIT => {
            if let Ok(ctx) = cell.try_borrow() {
                let hdc = HDC(wparam.0 as *mut c_void);
                let palette = Palette::for_dark(ctx.is_dark);
                unsafe {
                    SetTextColor(hdc, COLORREF(palette.edit_fg_rgb().to_colorref()));
                    SetBkColor(hdc, COLORREF(palette.edit_bg_rgb().to_colorref()));
                }
                if let Some(brush) = &ctx.edit_bg_brush {
                    return LRESULT(brush.raw().0 as isize);
                }
            }
        }

        WM_TIMER => {
            if wparam.0 == TIMER_ID_TOAST {
                if let Ok(mut ctx) = cell.try_borrow_mut() {
                    let expired = ctx.toast.as_ref().is_none_or(|(_, exp)| {
                        *exp <= Instant::now() + Duration::from_millis(50)
                    });
                    if expired {
                        ctx.toast = None;
                        unsafe {
                            let _ = KillTimer(Some(hwnd), TIMER_ID_TOAST);
                        }
                        ctx.toast_timer_active = false;
                        ctx.invalidate();
                    }
                }
                return LRESULT(0);
            }
        }

        WM_SETTINGCHANGE => {
            if is_immersive_color_set(lparam) {
                if let Ok(mut ctx) = cell.try_borrow_mut() {
                    if ctx.config.global.theme == ThemeMode::System {
                        let new_dark = resolve_dark(ThemeMode::System);
                        if new_dark != ctx.is_dark {
                            ctx.is_dark = new_dark;
                            let _ = apply_dwm(hwnd, ctx.is_dark);
                            ctx.rebuild_edit_brush();
                            let (is_dark, dpi, lang) =
                                (ctx.is_dark, ctx.dpi, ctx.config.global.language);
                            ctx.dropdown.set_appearance(is_dark, dpi, lang);
                            ctx.invalidate();
                        }
                    }
                }
            }
            return LRESULT(0);
        }

        WM_MOVE => {
            if let Ok(mut ctx) = cell.try_borrow_mut() {
                ctx.dropdown.hide();
            }
        }

        WM_ACTIVATE => {
            if (wparam.0 & 0xFFFF) as u32 == WA_INACTIVE {
                if let Ok(mut ctx) = cell.try_borrow_mut() {
                    ctx.dropdown.hide();
                }
            }
        }

        WM_DPICHANGED => {
            let new_dpi = (wparam.0 as u32 & 0xFFFF).max(96);
            let rect_ptr = lparam.0 as *const RECT;
            if !rect_ptr.is_null() {
                let r = unsafe { *rect_ptr };
                unsafe {
                    let _ = SetWindowPos(
                        hwnd,
                        None,
                        r.left,
                        r.top,
                        r.right - r.left,
                        r.bottom - r.top,
                        SWP_NOZORDER | SWP_NOACTIVATE,
                    );
                }
            }
            if let Ok(mut ctx) = cell.try_borrow_mut() {
                ctx.dropdown.hide();
                ctx.dpi = new_dpi;
                ctx.rebuild_fonts();
                ctx.edits.sync_layout(ctx.view, ctx.dpi);
                let (new_big, new_small) = load_app_icons_for_dpi(ctx.hinst, ctx.dpi);
                unsafe {
                    let _ = SendMessageW(
                        hwnd,
                        WM_SETICON,
                        Some(WPARAM(ICON_BIG as usize)),
                        Some(LPARAM(new_big.1 .0 as isize)),
                    );
                    let _ = SendMessageW(
                        hwnd,
                        WM_SETICON,
                        Some(WPARAM(ICON_SMALL as usize)),
                        Some(LPARAM(new_small.1 .0 as isize)),
                    );
                }
                // Replace only after WM_SETICON completes so old HICONs are never freed while bound.
                ctx.big_icon = new_big.0;
                ctx.small_icon = new_small.0;
                let (is_dark, dpi, lang) = (ctx.is_dark, ctx.dpi, ctx.config.global.language);
                ctx.dropdown.set_appearance(is_dark, dpi, lang);
                ctx.invalidate();
            }
            return LRESULT(0);
        }

        WM_APP_MONITOR_UPDATE => {
            if let Ok(mut ctx) = cell.try_borrow_mut() {
                ctx.running_snapshot = ctx.monitor.snapshot();
                ctx.refresh_tray_tooltip();
                if unsafe { IsWindowVisible(hwnd).as_bool() } {
                    ctx.invalidate();
                }
            }
            return LRESULT(0);
        }

        WM_APP_TRAY => {
            let event = (lparam.0 as u32) & 0xFFFF;
            match event {
                WM_LBUTTONUP => {
                    run_deferred_action(cell, hwnd, DeferredUiAction::ToggleTrayVisibilityWindow);
                }
                WM_RBUTTONUP | WM_CONTEXTMENU => {
                    handle_tray_menu(cell, hwnd);
                }
                _ => {}
            }
            return LRESULT(0);
        }

        WM_CLOSE => {
            if let Ok(mut ctx) = cell.try_borrow_mut() {
                ctx.dropdown.hide();
            }
            unsafe {
                let _ = ShowWindow(hwnd, SW_HIDE);
            }
            return LRESULT(0);
        }

        WM_DESTROY => {
            if let Ok(mut ctx) = cell.try_borrow_mut() {
                ctx.dropdown.destroy();
                if ctx.toast_timer_active {
                    unsafe {
                        let _ = KillTimer(Some(hwnd), TIMER_ID_TOAST);
                    }
                    ctx.toast_timer_active = false;
                }
                // Remove tray icon while hwnd is still valid.
                ctx.tray.take();
            }
            unsafe { PostQuitMessage(0) };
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

fn load_app_icon_sized(hinst: HINSTANCE, cx: i32, cy: i32) -> (Option<OwnedIcon>, HICON) {
    if let Ok(handle) = unsafe {
        LoadImageW(
            Some(hinst.into()),
            PCWSTR(APP_ICON_RESOURCE_ID as *const u16),
            IMAGE_ICON,
            cx,
            cy,
            LR_DEFAULTCOLOR,
        )
    } {
        if let Some(owned) = OwnedIcon::new(HICON(handle.0)) {
            let raw = owned.raw();
            return (Some(owned), raw);
        }
    }
    let fallback = unsafe { LoadIconW(None, IDI_APPLICATION) }.unwrap_or_default();
    (None, fallback)
}

fn load_app_icons_for_dpi(
    hinst: HINSTANCE,
    dpi: u32,
) -> ((Option<OwnedIcon>, HICON), (Option<OwnedIcon>, HICON)) {
    let dpi = dpi.max(96);
    // Load at least the native 48x48 frame for ICON_BIG so the Windows 11 taskbar
    // (24 DIPs @ 100%-200% DPI) and Alt+Tab downsample crisply instead of upscaling 16x16.
    let big_cx = unsafe { GetSystemMetricsForDpi(SM_CXICON, dpi) }.max(48);
    let big_cy = unsafe { GetSystemMetricsForDpi(SM_CYICON, dpi) }.max(48);
    let sm_cx = unsafe { GetSystemMetricsForDpi(SM_CXSMICON, dpi) }.max(16);
    let sm_cy = unsafe { GetSystemMetricsForDpi(SM_CYSMICON, dpi) }.max(16);
    (
        load_app_icon_sized(hinst, big_cx, big_cy),
        load_app_icon_sized(hinst, sm_cx, sm_cy),
    )
}

fn compute_window_rect(style: WINDOW_STYLE, ex_style: WINDOW_EX_STYLE, dpi: u32) -> (i32, i32, i32, i32) {
    let mut rc = RECT {
        left: 0,
        top: 0,
        right: dip_to_px(CLIENT_WIDTH_DIP, dpi),
        bottom: dip_to_px(CLIENT_HEIGHT_DIP, dpi),
    };
    let _ = unsafe { AdjustWindowRectExForDpi(&mut rc, style, false, ex_style, dpi) };
    let win_w = rc.right - rc.left;
    let win_h = rc.bottom - rc.top;

    let mut work = RECT::default();
    let ok = unsafe {
        SystemParametersInfoW(
            SPI_GETWORKAREA,
            0,
            Some((&mut work as *mut RECT).cast()),
            SYSTEM_PARAMETERS_INFO_UPDATE_FLAGS(0),
        )
    }
    .is_ok();
    let (wa_l, wa_t, wa_w, wa_h) = if ok {
        (work.left, work.top, work.right - work.left, work.bottom - work.top)
    } else {
        let sw = unsafe { GetSystemMetrics(SM_CXSCREEN) };
        let sh = unsafe { GetSystemMetrics(SM_CYSCREEN) };
        (0, 0, sw, sh)
    };
    let x = wa_l + (wa_w - win_w) / 2;
    let y = wa_t + (wa_h - win_h) / 2;
    (x, y, win_w, win_h)
}

pub fn run_app(
    topo: Topology,
    cfg: Config,
    cfg_path: PathBuf,
    start_hidden: bool,
) -> Result<(), String> {
    let com_hr = unsafe { CoInitializeEx(None, COINIT_APARTMENTTHREADED) };
    let _com_guard = ComGuard(com_hr == S_OK || com_hr == S_FALSE);

    let hinst: HINSTANCE = unsafe { GetModuleHandleW(None) }
        .map_err(|e| format!("GetModuleHandleW failed: {e}"))?
        .into();

    let initial_dpi = unsafe { GetDpiForSystem() }.max(96);
    let ((_cls_big_owned, big_hicon), (_cls_sm_owned, sm_hicon)) =
        load_app_icons_for_dpi(hinst, initial_dpi);
    let class_w = to_wide_null(WINDOW_CLASS);
    let wc = WNDCLASSEXW {
        cbSize: std::mem::size_of::<WNDCLASSEXW>() as u32,
        style: CS_HREDRAW | CS_VREDRAW,
        lpfnWndProc: Some(main_wndproc),
        hInstance: hinst,
        hIcon: big_hicon,
        hIconSm: sm_hicon,
        hCursor: unsafe { LoadCursorW(None, IDC_ARROW).unwrap_or_default() },
        lpszClassName: PCWSTR(class_w.as_ptr()),
        ..Default::default()
    };
    let atom = unsafe { RegisterClassExW(&wc) };
    if atom == 0 {
        return Err("RegisterClassExW failed".to_string());
    }

    let style = WINDOW_STYLE(
        WS_OVERLAPPED.0 | WS_CAPTION.0 | WS_SYSMENU.0 | WS_MINIMIZEBOX.0 | WS_CLIPCHILDREN.0,
    );
    let ex_style = WINDOW_EX_STYLE(0);
    let (wx, wy, ww, wh) = compute_window_rect(style, ex_style, initial_dpi);

    let is_dark = resolve_dark(cfg.global.theme);
    let renderer = Renderer::new(is_dark, initial_dpi, cfg.global.language)?;
    let exe_path = std::env::current_exe().unwrap_or_else(|_| PathBuf::from("Off-CCD.exe"));
    let topo_arc = Arc::new(topo);
    let first_rule = cfg.rules.first().cloned();
    let draft_name = first_rule
        .as_ref()
        .map(|r| r.name.clone())
        .unwrap_or_default();
    let draft_flags = first_rule.as_ref().map(|r| r.flags).unwrap_or_default();
    let initial_mask = topo_arc.calculate_mask(&draft_flags);
    let selected_rule = first_rule.map(|r| r.name);
    let show_window_msg = show_window_message();
    let cached_autostart = autostart::is_enabled();

    // Create the window first without `lpCreateParams`, attach `AppContext` right after
    // initializing child EDIT controls and MonitorController bound to the real `hwnd`.
    let title_w = to_wide_null(strings(cfg.global.language).app_title);
    let hwnd = unsafe {
        CreateWindowExW(
            ex_style,
            PCWSTR(class_w.as_ptr()),
            PCWSTR(title_w.as_ptr()),
            style,
            wx,
            wy,
            ww,
            wh,
            None,
            None,
            Some(hinst),
            None,
        )
    }
    .map_err(|e| format!("CreateWindowExW failed: {e}"))?;

    struct WindowGuard(HWND);
    impl Drop for WindowGuard {
        fn drop(&mut self) {
            if !self.0.is_invalid() && unsafe { IsWindow(Some(self.0)).as_bool() } {
                unsafe {
                    let _ = DestroyWindow(self.0);
                    SetWindowLongPtrW(self.0, GWLP_USERDATA, 0);
                }
            }
        }
    }
    // Protects `hwnd` (and any child EDITs) on early return during initialization.
    let _win_guard = WindowGuard(hwnd);

    let dpi = {
        let d = unsafe { GetDpiForWindow(hwnd) };
        if d > 0 { d } else { initial_dpi }
    };
    let _ = apply_dwm(hwnd, is_dark);

    let edits = EditControls::create(hwnd, hinst)?;
    let dropdown = ProcessDropdown::create(hwnd, hinst, is_dark, dpi, cfg.global.language)?;
    let monitor = MonitorController::start((*topo_arc).clone(), &cfg, Some(hwnd.0 as isize));
    let running_snapshot = monitor.snapshot();

    let s = strings(cfg.global.language);
    let initial_tip = format!(
        "{} · {} · {} {} · {} {}",
        s.app_title,
        if cfg.global.paused {
            s.status_paused
        } else {
            s.status_monitoring
        },
        cfg.rules.len(),
        s.rules_unit,
        running_snapshot.total_active_pids,
        s.pid_unit
    );
    let tray = TrayIcon::new(hwnd, !cfg.global.hide_tray, &initial_tip);

    let (win_big_owned, win_sm_owned) = if dpi != initial_dpi {
        let ((b_own, b_h), (s_own, s_h)) = load_app_icons_for_dpi(hinst, dpi);
        unsafe {
            let _ = SendMessageW(
                hwnd,
                WM_SETICON,
                Some(WPARAM(ICON_BIG as usize)),
                Some(LPARAM(b_h.0 as isize)),
            );
            let _ = SendMessageW(
                hwnd,
                WM_SETICON,
                Some(WPARAM(ICON_SMALL as usize)),
                Some(LPARAM(s_h.0 as isize)),
            );
        }
        (b_own, s_own)
    } else {
        (None, None)
    };

    let ctx = Box::new(RefCell::new(AppContext {
        hwnd,
        hinst,
        config_path: cfg_path,
        exe_path,
        config: cfg,
        topology: topo_arc,
        monitor,
        tray: Some(tray),
        renderer,
        edits,
        dropdown,
        view: ViewKind::Edit,
        draft_name,
        draft_flags,
        matrix_draft_mask: initial_mask,
        prev_valid_mask: initial_mask,
        search_query: String::new(),
        selected_rule,
        scroll_rules: 0.0,
        scroll_matrix: 0.0,
        rules_content_h: 0.0,
        matrix_content_h: 0.0,
        hit_zones: Vec::with_capacity(64),
        hover_action: None,
        toast: None,
        toast_timer_active: false,
        last_click: None,
        cached_autostart,
        running_snapshot,
        is_dark,
        dpi,
        edit_bg_brush: None,
        ui_font: None,
        mono_font: None,
        big_icon: win_big_owned,
        small_icon: win_sm_owned,
        tracking_mouse: false,
        show_window_msg,
    }));

    {
        let mut c = ctx.borrow_mut();
        c.rebuild_edit_brush();
        c.rebuild_fonts();
        c.sync_edits_from_state();

        if !c.config.sanitized_removed.is_empty() {
            let save_res = save_atomic(&c.config_path, &c.config);
            let s = strings(c.config.global.language);
            let msg = if save_res.is_ok() {
                s.sanitized_toast.to_string()
            } else {
                s.save_failed.to_string()
            };
            c.show_toast(msg);
        }
    }

    unsafe {
        SetWindowLongPtrW(
            hwnd,
            GWLP_USERDATA,
            (&*ctx as *const RefCell<AppContext>) as isize,
        );
    }
    // Declared after `ctx`, so on any exit path `hwnd` is destroyed (running WM_DESTROY
    // and clearing GWLP_USERDATA) strictly BEFORE `ctx` drops.
    let _bound_guard = WindowGuard(hwnd);

    // Re-adjust outer rect if actual monitor DPI differed from system DPI.
    if dpi != initial_dpi {
        let (rx, ry, rw, rh) = compute_window_rect(style, ex_style, dpi);
        unsafe {
            let _ = SetWindowPos(hwnd, None, rx, ry, rw, rh, SWP_NOZORDER | SWP_NOACTIVATE);
        }
        ctx.borrow_mut().edits.sync_layout(ViewKind::Edit, dpi);
    }

    if !start_hidden {
        unsafe {
            let _ = ShowWindow(hwnd, SW_SHOW);
        }
    }

    let mut msg = MSG::default();
    loop {
        let ret = unsafe { GetMessageW(&mut msg, None, 0, 0) };
        if ret.0 <= 0 {
            break;
        }
        unsafe {
            let _ = TranslateMessage(&msg);
            DispatchMessageW(&msg);
        }
    }

    Ok(())
}
