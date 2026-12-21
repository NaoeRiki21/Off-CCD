use std::cell::RefCell;
use std::sync::Once;

use windows::core::PCWSTR;
use windows::Win32::Foundation::{COLORREF, HINSTANCE, HWND, LPARAM, LRESULT, POINT, RECT, WPARAM};
use windows::Win32::Graphics::Dwm::{
    DwmSetWindowAttribute, DWMWA_USE_IMMERSIVE_DARK_MODE, DWMWA_WINDOW_CORNER_PREFERENCE,
    DWMWCP_ROUNDSMALL,
};
use windows::Win32::Graphics::Gdi::{
    BeginPaint, BitBlt, CreateCompatibleBitmap, CreateCompatibleDC, CreateSolidBrush, DeleteDC,
    DeleteObject, DrawTextW, EndPaint, FillRect, FrameRect, GetMonitorInfoW, GetStockObject,
    InvalidateRect, MonitorFromRect, RoundRect, ScreenToClient, SelectObject, SetBkMode,
    SetTextColor, DT_CALCRECT, DT_END_ELLIPSIS, DT_LEFT, DT_NOPREFIX, DT_RIGHT, DT_SINGLELINE,
    DT_VCENTER, HBITMAP, HDC, HGDIOBJ, MONITORINFO, MONITOR_DEFAULTTONEAREST, NULL_PEN,
    PAINTSTRUCT, SRCCOPY, TRANSPARENT,
};
use windows::Win32::UI::Controls::WM_MOUSELEAVE;
use windows::Win32::UI::Input::KeyboardAndMouse::{TrackMouseEvent, TME_LEAVE, TRACKMOUSEEVENT};
use windows::Win32::UI::WindowsAndMessaging::{
    CreateWindowExW, DefWindowProcW, DestroyWindow, GetClientRect, GetCursorPos, GetWindowLongPtrW,
    IsWindow, IsWindowVisible, LoadCursorW, PostMessageW, RegisterClassExW, SetCursor,
    SetWindowLongPtrW, SetWindowPos, ShowWindow, CREATESTRUCTW, CS_DROPSHADOW, CS_HREDRAW,
    CS_VREDRAW, GWLP_USERDATA, HWND_TOPMOST, IDC_ARROW, IDC_HAND, MA_NOACTIVATE, SWP_NOACTIVATE,
    SW_HIDE, SW_SHOWNOACTIVATE, WM_DESTROY, WM_ERASEBKGND, WM_LBUTTONDOWN, WM_MOUSEACTIVATE,
    WM_MOUSEMOVE, WM_MOUSEWHEEL, WM_NCCREATE, WM_NCDESTROY, WM_PAINT, WM_SETCURSOR, WNDCLASSEXW,
    WS_EX_NOACTIVATE, WS_EX_TOOLWINDOW, WS_EX_TOPMOST, WS_POPUP,
};

use crate::handles::{OwnedBrush, OwnedFont};
use crate::i18n::strings;
use crate::topology::Lang;
use crate::ui::theme::Palette;
use crate::ui::widgets::{
    create_ui_font, dip_to_px, px_to_dip, screen_pt_from_client, target_combo_rect, to_wide_null,
    ProcessCandidate,
};

pub const MAX_VISIBLE_ROWS: usize = 10;
pub const ROW_HEIGHT_DIP: f32 = 28.0;
pub const PADDING_Y_DIP: f32 = 4.0;
pub const WM_APP_DROPDOWN_PICK: u32 = 0x8000 + 115;

const DROPDOWN_CLASS: &str = "OffCCD_ProcessDropdown_v2";
const SCROLL_ROWS_PER_NOTCH: f32 = 3.0;
const SCROLLBAR_RESERVE_DIP: f32 = 8.0;

static REGISTER_DROPDOWN_CLASS: Once = Once::new();

pub fn dropdown_visible_rows(total_items: usize) -> usize {
    total_items.min(MAX_VISIBLE_ROWS)
}

pub fn dropdown_content_height_dip(total_items: usize) -> f32 {
    dropdown_visible_rows(total_items) as f32 * ROW_HEIGHT_DIP + PADDING_Y_DIP * 2.0
}

pub fn dropdown_clamp_scroll_index(scroll_idx: usize, total_items: usize) -> usize {
    let max_scroll = total_items.saturating_sub(MAX_VISIBLE_ROWS);
    scroll_idx.min(max_scroll)
}

pub fn dropdown_move_highlight(
    current: Option<usize>,
    delta: isize,
    total_items: usize,
) -> Option<usize> {
    if total_items == 0 {
        return None;
    }
    let next = match current {
        None => {
            if delta >= 0 {
                0
            } else {
                total_items - 1
            }
        }
        Some(idx) => {
            let max_idx = (total_items - 1) as isize;
            (idx as isize).saturating_add(delta).clamp(0, max_idx) as usize
        }
    };
    Some(next)
}

pub fn dropdown_ensure_visible(highlight: usize, scroll_idx: usize, total_items: usize) -> usize {
    let mut next = scroll_idx;
    if highlight < next {
        next = highlight;
    } else if highlight >= next + MAX_VISIBLE_ROWS {
        next = highlight + 1 - MAX_VISIBLE_ROWS;
    }
    dropdown_clamp_scroll_index(next, total_items)
}

pub fn dropdown_row_at_y(y_dip: f32, scroll_idx: usize, total_items: usize) -> Option<usize> {
    if total_items == 0 || y_dip < PADDING_Y_DIP {
        return None;
    }
    let row = ((y_dip - PADDING_Y_DIP) / ROW_HEIGHT_DIP).floor() as usize;
    if row >= MAX_VISIBLE_ROWS {
        return None;
    }
    let idx = scroll_idx.saturating_add(row);
    (idx < total_items).then_some(idx)
}

pub fn dropdown_compute_screen_pos(
    anchor_top: i32,
    anchor_bottom: i32,
    popup_h: i32,
    work_top: i32,
    work_bottom: i32,
    gap_px: i32,
) -> (i32, bool) {
    let y_below = anchor_bottom + gap_px;
    if y_below + popup_h <= work_bottom {
        return (y_below, false);
    }
    let y_above = anchor_top - gap_px - popup_h;
    if y_above >= work_top {
        return (y_above, true);
    }
    let space_below = work_bottom - anchor_bottom;
    let space_above = anchor_top - work_top;
    if space_below >= space_above {
        (y_below.min(work_bottom - popup_h).max(work_top), false)
    } else {
        (work_top, true)
    }
}

struct OwnedDc(HDC);
impl OwnedDc {
    fn new(hdc: HDC) -> Option<Self> {
        (!hdc.is_invalid()).then_some(Self(hdc))
    }

    fn raw(&self) -> HDC {
        self.0
    }
}
impl Drop for OwnedDc {
    fn drop(&mut self) {
        let _ = unsafe { DeleteDC(self.0) };
    }
}

struct OwnedBitmap(HBITMAP);
impl OwnedBitmap {
    fn new(bmp: HBITMAP) -> Option<Self> {
        (!bmp.is_invalid()).then_some(Self(bmp))
    }

    fn raw(&self) -> HBITMAP {
        self.0
    }
}
impl Drop for OwnedBitmap {
    fn drop(&mut self) {
        let _ = unsafe { DeleteObject(self.0.into()) };
    }
}

struct SelectedObjGuard {
    hdc: HDC,
    prev: HGDIOBJ,
}
impl SelectedObjGuard {
    fn select(hdc: HDC, obj: HGDIOBJ) -> Option<Self> {
        let prev = unsafe { SelectObject(hdc, obj) };
        (!prev.is_invalid()).then_some(Self { hdc, prev })
    }
}
impl Drop for SelectedObjGuard {
    fn drop(&mut self) {
        unsafe {
            let _ = SelectObject(self.hdc, self.prev);
        }
    }
}

struct PaintGuard<'a> {
    hwnd: HWND,
    ps: &'a PAINTSTRUCT,
}
impl Drop for PaintGuard<'_> {
    fn drop(&mut self) {
        unsafe {
            let _ = EndPaint(self.hwnd, self.ps);
        }
    }
}

struct CachedResources {
    is_dark: bool,
    dpi: u32,
    bg_brush: OwnedBrush,
    hover_brush: OwnedBrush,
    border_brush: OwnedBrush,
    thumb_brush: OwnedBrush,
    name_font: OwnedFont,
    badge_font: OwnedFont,
    fg_color: COLORREF,
    muted_color: COLORREF,
    danger_color: COLORREF,
}

impl CachedResources {
    fn create(is_dark: bool, dpi: u32) -> Option<Self> {
        let p = Palette::for_dark(is_dark);
        let base = p.popover_bg;
        let bg_ref = COLORREF(base.to_colorref());
        let hover_ref = COLORREF(p.surface_hover.composite_over(base).to_colorref());
        let border_ref = COLORREF(p.border.composite_over(base).to_colorref());
        let thumb_ref = COLORREF(p.scrollbar_thumb.composite_over(base).to_colorref());

        let bg_brush = OwnedBrush::new(unsafe { CreateSolidBrush(bg_ref) })?;
        let hover_brush = OwnedBrush::new(unsafe { CreateSolidBrush(hover_ref) })?;
        let border_brush = OwnedBrush::new(unsafe { CreateSolidBrush(border_ref) })?;
        let thumb_brush = OwnedBrush::new(unsafe { CreateSolidBrush(thumb_ref) })?;
        let name_font = create_ui_font(dpi, false, 12.5)?;
        let badge_font = create_ui_font(dpi, false, 10.5)?;

        Some(Self {
            is_dark,
            dpi,
            bg_brush,
            hover_brush,
            border_brush,
            thumb_brush,
            name_font,
            badge_font,
            fg_color: COLORREF(p.fg.to_colorref()),
            muted_color: COLORREF(p.fg_muted.to_colorref()),
            danger_color: COLORREF(p.danger.to_colorref()),
        })
    }
}

struct DropdownState {
    parent: HWND,
    items: Vec<ProcessCandidate>,
    scroll_idx: usize,
    highlight_idx: Option<usize>,
    generation: u64,
    wheel_accum: f32,
    tracking_mouse: bool,
    is_dark: bool,
    dpi: u32,
    lang: Lang,
    resources: Option<CachedResources>,
    text_buf: Vec<u16>,
}

impl DropdownState {
    fn ensure_resources(&mut self) -> Option<&CachedResources> {
        let needs_rebuild = self
            .resources
            .as_ref()
            .is_none_or(|r| r.is_dark != self.is_dark || r.dpi != self.dpi);
        if needs_rebuild {
            self.resources = CachedResources::create(self.is_dark, self.dpi);
        }
        self.resources.as_ref()
    }

    fn hit_test_client(&self, x_px: i32, y_px: i32, width_px: i32) -> Option<usize> {
        let x_dip = px_to_dip(x_px, self.dpi);
        let y_dip = px_to_dip(y_px, self.dpi);
        let w_dip = px_to_dip(width_px, self.dpi);
        let reserve = if self.items.len() > MAX_VISIBLE_ROWS {
            SCROLLBAR_RESERVE_DIP
        } else {
            0.0
        };
        if x_dip < 0.0 || x_dip >= (w_dip - reserve).max(0.0) {
            return None;
        }
        dropdown_row_at_y(y_dip, self.scroll_idx, self.items.len())
    }

    fn scroll_wheel_internal(&mut self, hwnd: HWND, raw_delta: i16) -> bool {
        if self.items.len() <= MAX_VISIBLE_ROWS {
            return false;
        }
        self.wheel_accum += (raw_delta as f32 / 120.0) * SCROLL_ROWS_PER_NOTCH;
        let whole_steps = self.wheel_accum.trunc() as isize;
        if whole_steps == 0 {
            return false;
        }
        self.wheel_accum -= whole_steps as f32;

        let next = if whole_steps > 0 {
            self.scroll_idx.saturating_sub(whole_steps as usize)
        } else {
            self.scroll_idx.saturating_add((-whole_steps) as usize)
        };
        let clamped = dropdown_clamp_scroll_index(next, self.items.len());
        if clamped == self.scroll_idx {
            self.wheel_accum = 0.0;
            return false;
        }
        self.scroll_idx = clamped;

        // Keep hover highlight synced if cursor is currently over the popup.
        let mut pt = POINT::default();
        if unsafe { GetCursorPos(&mut pt) }.is_ok()
            && unsafe { ScreenToClient(hwnd, &mut pt) }.as_bool()
        {
            let mut rc = RECT::default();
            if unsafe { GetClientRect(hwnd, &mut rc) }.is_ok()
                && pt.x >= rc.left
                && pt.x < rc.right
                && pt.y >= rc.top
                && pt.y < rc.bottom
            {
                self.highlight_idx = self.hit_test_client(pt.x, pt.y, rc.right - rc.left);
            }
        }
        if let Some(hi) = self.highlight_idx {
            let visible = dropdown_visible_rows(self.items.len());
            if hi < self.scroll_idx || hi >= self.scroll_idx + visible {
                self.highlight_idx = None;
            }
        }
        unsafe {
            let _ = InvalidateRect(Some(hwnd), None, false);
        }
        true
    }

    fn paint(&mut self, hwnd: HWND) {
        let mut ps = PAINTSTRUCT::default();
        let hdc = unsafe { BeginPaint(hwnd, &mut ps) };
        if hdc.is_invalid() {
            return;
        }
        let _paint_guard = PaintGuard { hwnd, ps: &ps };

        let mut rc = RECT::default();
        if unsafe { GetClientRect(hwnd, &mut rc) }.is_err() {
            return;
        }
        let w = (rc.right - rc.left).max(1);
        let h = (rc.bottom - rc.top).max(1);

        // Snapshot view state so `ensure_resources` and `text_buf` borrows stay disjoint.
        let dpi = self.dpi;
        let scroll_idx = self.scroll_idx;
        let highlight_idx = self.highlight_idx;
        let total = self.items.len();
        let visible = dropdown_visible_rows(total);
        let has_scroll = total > MAX_VISIBLE_ROWS;
        let s = strings(self.lang);
        if self.ensure_resources().is_none() {
            return;
        }

        // Per-frame double buffer: `_bmp_sel` restores old bitmap before `bmp` and `mem_dc` drop.
        let Some(mem_dc) = OwnedDc::new(unsafe { CreateCompatibleDC(Some(hdc)) }) else {
            return;
        };
        let Some(bmp) = OwnedBitmap::new(unsafe { CreateCompatibleBitmap(hdc, w, h) }) else {
            return;
        };
        let Some(_bmp_sel) = SelectedObjGuard::select(mem_dc.raw(), bmp.raw().into()) else {
            return;
        };

        let dc = mem_dc.raw();
        let Some(res) = self.resources.as_ref() else {
            return;
        };

        unsafe {
            let _ = FillRect(dc, &rc, res.bg_brush.raw());
            let _ = SetBkMode(dc, TRANSPARENT);
        }

        let pad_x = dip_to_px(4.0, dpi);
        let text_pad_x = dip_to_px(8.0, dpi);
        let row_h = dip_to_px(ROW_HEIGHT_DIP, dpi);
        let pad_y = dip_to_px(PADDING_Y_DIP, dpi);
        let row_right = w - if has_scroll {
            dip_to_px(SCROLLBAR_RESERVE_DIP + 1.0, dpi)
        } else {
            pad_x
        };
        let row_radius = dip_to_px(10.0, dpi); // ellipse diameter = 2 * 5 DIP radius

        let null_pen = unsafe { GetStockObject(NULL_PEN) };
        let mut text_buf = std::mem::take(&mut self.text_buf);

        for row in 0..visible {
            let idx = scroll_idx + row;
            let Some(item) = self.items.get(idx) else {
                break;
            };
            let top = pad_y + row as i32 * row_h;
            let bottom = top + row_h;
            let row_rc = RECT {
                left: pad_x,
                top,
                right: row_right,
                bottom,
            };

            if highlight_idx == Some(idx) {
                let _pen_sel = SelectedObjGuard::select(dc, null_pen);
                let _br_sel = SelectedObjGuard::select(dc, res.hover_brush.raw().into());
                unsafe {
                    let _ = RoundRect(
                        dc,
                        row_rc.left,
                        row_rc.top + 1,
                        row_rc.right,
                        row_rc.bottom - 1,
                        row_radius,
                        row_radius,
                    );
                }
            }

            let (badge, is_danger) = if item.is_blocked {
                (s.protected_badge.to_string(), true)
            } else if item.is_saved && item.pid_count > 0 {
                (
                    format!("{} {} · {}", item.pid_count, s.pid_unit, s.saved_badge),
                    false,
                )
            } else if item.is_saved {
                (s.saved_badge.to_string(), false)
            } else if item.pid_count > 0 {
                (format!("{} {}", item.pid_count, s.pid_unit), false)
            } else {
                (String::new(), false)
            };

            let mut name_right = row_rc.right - text_pad_x;
            if !badge.is_empty() {
                let _badge_font_sel = SelectedObjGuard::select(dc, res.badge_font.raw().into());
                unsafe {
                    SetTextColor(
                        dc,
                        if is_danger {
                            res.danger_color
                        } else {
                            res.muted_color
                        },
                    );
                }
                text_buf.clear();
                text_buf.extend(badge.encode_utf16());
                let max_badge_w = ((row_rc.right - row_rc.left) / 2).max(24);
                let mut measure = RECT {
                    left: 0,
                    top: 0,
                    right: max_badge_w,
                    bottom: row_h,
                };
                unsafe {
                    let _ = DrawTextW(
                        dc,
                        &mut text_buf,
                        &mut measure,
                        DT_CALCRECT | DT_SINGLELINE | DT_NOPREFIX,
                    );
                }
                let badge_w = (measure.right - measure.left).min(max_badge_w);
                let mut badge_rc = RECT {
                    left: (row_rc.right - text_pad_x - badge_w).max(row_rc.left + text_pad_x),
                    top,
                    right: row_rc.right - text_pad_x,
                    bottom,
                };
                unsafe {
                    let _ = DrawTextW(
                        dc,
                        &mut text_buf,
                        &mut badge_rc,
                        DT_RIGHT | DT_VCENTER | DT_SINGLELINE | DT_END_ELLIPSIS | DT_NOPREFIX,
                    );
                }
                name_right = (badge_rc.left - dip_to_px(8.0, dpi)).max(row_rc.left + text_pad_x);
            }

            {
                let _name_font_sel = SelectedObjGuard::select(dc, res.name_font.raw().into());
                unsafe {
                    SetTextColor(dc, res.fg_color);
                }
                text_buf.clear();
                text_buf.extend(item.name.encode_utf16());
                let mut name_rc = RECT {
                    left: row_rc.left + text_pad_x,
                    top,
                    right: name_right,
                    bottom,
                };
                unsafe {
                    let _ = DrawTextW(
                        dc,
                        &mut text_buf,
                        &mut name_rc,
                        DT_LEFT | DT_VCENTER | DT_SINGLELINE | DT_END_ELLIPSIS | DT_NOPREFIX,
                    );
                }
            }
        }

        self.text_buf = text_buf;

        if has_scroll {
            let track_top = pad_y as f32;
            let track_h = (visible * row_h as usize) as f32;
            let ratio = (MAX_VISIBLE_ROWS as f32 / total as f32).clamp(0.12, 1.0);
            let thumb_h = (track_h * ratio).max(dip_to_px(20.0, dpi) as f32).min(track_h);
            let max_scroll = (total - MAX_VISIBLE_ROWS) as f32;
            let frac = (scroll_idx as f32 / max_scroll).clamp(0.0, 1.0);
            let thumb_top = (track_top + (track_h - thumb_h) * frac).round() as i32;
            let thumb_bottom = (thumb_top as f32 + thumb_h).round() as i32;
            let thumb_w = dip_to_px(3.5, dpi).max(2);
            let thumb_right = w - dip_to_px(3.0, dpi);
            let thumb_left = thumb_right - thumb_w;
            let _pen_sel = SelectedObjGuard::select(dc, null_pen);
            let _br_sel = SelectedObjGuard::select(dc, res.thumb_brush.raw().into());
            unsafe {
                let _ = RoundRect(
                    dc,
                    thumb_left,
                    thumb_top,
                    thumb_right,
                    thumb_bottom,
                    thumb_w,
                    thumb_w,
                );
            }
        }

        unsafe {
            let _ = FrameRect(dc, &rc, res.border_brush.raw());
            let _ = BitBlt(hdc, 0, 0, w, h, Some(dc), 0, 0, SRCCOPY);
        }
    }
}

fn apply_popup_dwm(hwnd: HWND, is_dark: bool) {
    if hwnd.is_invalid() {
        return;
    }
    let dark_val: i32 = if is_dark { 1 } else { 0 };
    let corner_val: i32 = DWMWCP_ROUNDSMALL.0;
    unsafe {
        let _ = DwmSetWindowAttribute(
            hwnd,
            DWMWA_USE_IMMERSIVE_DARK_MODE,
            (&dark_val as *const i32).cast(),
            std::mem::size_of::<i32>() as u32,
        );
        let _ = DwmSetWindowAttribute(
            hwnd,
            DWMWA_WINDOW_CORNER_PREFERENCE,
            (&corner_val as *const i32).cast(),
            std::mem::size_of::<i32>() as u32,
        );
    }
}

unsafe extern "system" fn dropdown_wndproc(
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

    let raw_ptr = unsafe { GetWindowLongPtrW(hwnd, GWLP_USERDATA) as *const RefCell<DropdownState> };
    if raw_ptr.is_null() {
        return unsafe { DefWindowProcW(hwnd, msg, wparam, lparam) };
    }
    let cell = unsafe { &*raw_ptr };

    match msg {
        WM_MOUSEACTIVATE => return LRESULT(MA_NOACTIVATE as isize),

        WM_ERASEBKGND => return LRESULT(1),

        WM_PAINT => {
            if let Ok(mut state) = cell.try_borrow_mut() {
                state.paint(hwnd);
            }
            return LRESULT(0);
        }

        WM_SETCURSOR => {
            let hit_client = (lparam.0 as u32 & 0xFFFF) == 1;
            if hit_client {
                let over_row = cell
                    .try_borrow()
                    .ok()
                    .is_some_and(|s| s.highlight_idx.is_some());
                let cursor_id = if over_row { IDC_HAND } else { IDC_ARROW };
                if let Ok(cursor) = unsafe { LoadCursorW(None, cursor_id) } {
                    unsafe { SetCursor(Some(cursor)) };
                    return LRESULT(1);
                }
            }
        }

        WM_MOUSEMOVE => {
            let x_px = (lparam.0 as u32 & 0xFFFF) as i16 as i32;
            let y_px = ((lparam.0 as u32 >> 16) & 0xFFFF) as i16 as i32;
            if let Ok(mut state) = cell.try_borrow_mut() {
                if !state.tracking_mouse {
                    let mut tme = TRACKMOUSEEVENT {
                        cbSize: std::mem::size_of::<TRACKMOUSEEVENT>() as u32,
                        dwFlags: TME_LEAVE,
                        hwndTrack: hwnd,
                        dwHoverTime: 0,
                    };
                    if unsafe { TrackMouseEvent(&mut tme) }.is_ok() {
                        state.tracking_mouse = true;
                    }
                }
                let mut rc = RECT::default();
                let w = if unsafe { GetClientRect(hwnd, &mut rc) }.is_ok() {
                    rc.right - rc.left
                } else {
                    0
                };
                let next_hover = state.hit_test_client(x_px, y_px, w);
                if next_hover != state.highlight_idx {
                    state.highlight_idx = next_hover;
                    unsafe {
                        let _ = InvalidateRect(Some(hwnd), None, false);
                    }
                }
            }
            return LRESULT(0);
        }

        WM_MOUSELEAVE => {
            if let Ok(mut state) = cell.try_borrow_mut() {
                state.tracking_mouse = false;
                if state.highlight_idx.take().is_some() {
                    unsafe {
                        let _ = InvalidateRect(Some(hwnd), None, false);
                    }
                }
            }
            return LRESULT(0);
        }

        WM_MOUSEWHEEL => {
            let raw_delta = ((wparam.0 >> 16) as u16) as i16;
            if let Ok(mut state) = cell.try_borrow_mut() {
                let _ = state.scroll_wheel_internal(hwnd, raw_delta);
            }
            return LRESULT(0);
        }

        WM_LBUTTONDOWN => {
            let x_px = (lparam.0 as u32 & 0xFFFF) as i16 as i32;
            let y_px = ((lparam.0 as u32 >> 16) & 0xFFFF) as i16 as i32;
            let pick = {
                let Ok(state) = cell.try_borrow() else {
                    return LRESULT(0);
                };
                let mut rc = RECT::default();
                let w = if unsafe { GetClientRect(hwnd, &mut rc) }.is_ok() {
                    rc.right - rc.left
                } else {
                    0
                };
                state
                    .hit_test_client(x_px, y_px, w)
                    .map(|idx| (state.parent, idx, state.generation))
            };
            if let Some((parent, idx, generation)) = pick {
                if !parent.is_invalid() {
                    let _ = unsafe {
                        PostMessageW(
                            Some(parent),
                            WM_APP_DROPDOWN_PICK,
                            WPARAM(idx),
                            LPARAM(generation as isize),
                        )
                    };
                }
            }
            return LRESULT(0);
        }

        WM_DESTROY => {
            if let Ok(mut state) = cell.try_borrow_mut() {
                state.resources = None;
                state.tracking_mouse = false;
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

pub struct ProcessDropdown {
    hwnd: HWND,
    state: Box<RefCell<DropdownState>>,
}

impl ProcessDropdown {
    pub fn create(
        parent: HWND,
        hinst: HINSTANCE,
        is_dark: bool,
        dpi: u32,
        lang: Lang,
    ) -> Result<Self, String> {
        let class_w = to_wide_null(DROPDOWN_CLASS);
        REGISTER_DROPDOWN_CLASS.call_once(|| {
            let wc = WNDCLASSEXW {
                cbSize: std::mem::size_of::<WNDCLASSEXW>() as u32,
                style: CS_HREDRAW | CS_VREDRAW | CS_DROPSHADOW,
                lpfnWndProc: Some(dropdown_wndproc),
                hInstance: hinst,
                hCursor: unsafe { LoadCursorW(None, IDC_ARROW).unwrap_or_default() },
                lpszClassName: PCWSTR(class_w.as_ptr()),
                ..Default::default()
            };
            unsafe {
                let _ = RegisterClassExW(&wc);
            }
        });

        let state = Box::new(RefCell::new(DropdownState {
            parent,
            items: Vec::new(),
            scroll_idx: 0,
            highlight_idx: None,
            generation: 0,
            wheel_accum: 0.0,
            tracking_mouse: false,
            is_dark,
            dpi: dpi.max(96),
            lang,
            resources: None,
            text_buf: Vec::with_capacity(64),
        }));

        let hwnd = unsafe {
            CreateWindowExW(
                WS_EX_NOACTIVATE | WS_EX_TOOLWINDOW | WS_EX_TOPMOST,
                PCWSTR(class_w.as_ptr()),
                PCWSTR::null(),
                WS_POPUP,
                0,
                0,
                10,
                10,
                Some(parent),
                None,
                Some(hinst),
                Some((&*state as *const RefCell<DropdownState>).cast()),
            )
        }
        .map_err(|e| format!("create dropdown popup failed: {e}"))?;

        apply_popup_dwm(hwnd, is_dark);

        Ok(Self { hwnd, state })
    }

    pub fn is_visible(&self) -> bool {
        !self.hwnd.is_invalid() && unsafe { IsWindowVisible(self.hwnd).as_bool() }
    }

    pub fn generation(&self) -> u64 {
        self.state.borrow().generation
    }

    pub fn item_name(&self, idx: usize) -> Option<String> {
        self.state.borrow().items.get(idx).map(|c| c.name.clone())
    }

    pub fn highlighted_name(&self) -> Option<String> {
        let state = self.state.borrow();
        let idx = state.highlight_idx?;
        state.items.get(idx).map(|c| c.name.clone())
    }

    pub fn set_appearance(&mut self, is_dark: bool, dpi: u32, lang: Lang) {
        let changed = {
            let mut state = self.state.borrow_mut();
            let dpi = dpi.max(96);
            let theme_changed = state.is_dark != is_dark;
            let any = theme_changed || state.dpi != dpi || state.lang != lang;
            state.is_dark = is_dark;
            state.dpi = dpi;
            state.lang = lang;
            if theme_changed {
                apply_popup_dwm(self.hwnd, is_dark);
            }
            any
        };
        if changed && self.is_visible() {
            unsafe {
                let _ = InvalidateRect(Some(self.hwnd), None, false);
            }
        }
    }

    pub fn show_for_combo(
        &mut self,
        parent: HWND,
        items: Vec<ProcessCandidate>,
        is_dark: bool,
        dpi: u32,
        lang: Lang,
    ) {
        if items.is_empty() || self.hwnd.is_invalid() {
            self.hide();
            return;
        }
        let dpi = dpi.max(96);
        let item_count = items.len();

        {
            let mut state = self.state.borrow_mut();
            let theme_changed = state.is_dark != is_dark;
            state.items = items;
            state.scroll_idx = 0;
            state.highlight_idx = None;
            state.wheel_accum = 0.0;
            state.generation = state.generation.wrapping_add(1);
            state.is_dark = is_dark;
            state.dpi = dpi;
            state.lang = lang;
            if theme_changed {
                apply_popup_dwm(self.hwnd, is_dark);
            }
        }

        let combo = target_combo_rect();
        let (left, top) = screen_pt_from_client(parent, combo.left, combo.top, dpi);
        let (right, bottom) = screen_pt_from_client(parent, combo.right, combo.bottom, dpi);
        let popup_w = (right - left).max(dip_to_px(120.0, dpi));
        let popup_h = dip_to_px(dropdown_content_height_dip(item_count), dpi);

        let anchor_rc = RECT {
            left,
            top,
            right,
            bottom,
        };
        let mut mi = MONITORINFO {
            cbSize: std::mem::size_of::<MONITORINFO>() as u32,
            ..Default::default()
        };
        let hmon = unsafe { MonitorFromRect(&anchor_rc, MONITOR_DEFAULTTONEAREST) };
        let (work_left, work_top, work_right, work_bottom) =
            if unsafe { GetMonitorInfoW(hmon, &mut mi) }.as_bool() {
                (
                    mi.rcWork.left,
                    mi.rcWork.top,
                    mi.rcWork.right,
                    mi.rcWork.bottom,
                )
            } else {
                (left, top, right, bottom + popup_h + dip_to_px(16.0, dpi))
            };

        let (y, _flipped) = dropdown_compute_screen_pos(
            top,
            bottom,
            popup_h,
            work_top,
            work_bottom,
            dip_to_px(2.0, dpi),
        );
        let x = left.min((work_right - popup_w).max(work_left)).max(work_left);

        unsafe {
            let _ = SetWindowPos(
                self.hwnd,
                Some(HWND_TOPMOST),
                x,
                y,
                popup_w,
                popup_h,
                SWP_NOACTIVATE,
            );
            if !IsWindowVisible(self.hwnd).as_bool() {
                let _ = ShowWindow(self.hwnd, SW_SHOWNOACTIVATE);
            }
            let _ = InvalidateRect(Some(self.hwnd), None, false);
        }
    }

    pub fn hide(&mut self) {
        if !self.hwnd.is_invalid() && unsafe { IsWindowVisible(self.hwnd).as_bool() } {
            unsafe {
                let _ = ShowWindow(self.hwnd, SW_HIDE);
            }
        }
        let mut state = self.state.borrow_mut();
        state.highlight_idx = None;
        state.tracking_mouse = false;
        state.wheel_accum = 0.0;
        state.generation = state.generation.wrapping_add(1);
    }

    pub fn move_highlight(&mut self, delta: isize) {
        let changed = {
            let mut state = self.state.borrow_mut();
            let total = state.items.len();
            let next = dropdown_move_highlight(state.highlight_idx, delta, total);
            if next == state.highlight_idx {
                return;
            }
            state.highlight_idx = next;
            if let Some(idx) = next {
                state.scroll_idx = dropdown_ensure_visible(idx, state.scroll_idx, total);
            }
            true
        };
        if changed && !self.hwnd.is_invalid() {
            unsafe {
                let _ = InvalidateRect(Some(self.hwnd), None, false);
            }
        }
    }

    pub fn scroll_wheel(&mut self, raw_delta: i16) -> bool {
        if !self.is_visible() {
            return false;
        }
        let mut state = self.state.borrow_mut();
        state.scroll_wheel_internal(self.hwnd, raw_delta)
    }

    pub fn destroy(&mut self) {
        if !self.hwnd.is_invalid() && unsafe { IsWindow(Some(self.hwnd)).as_bool() } {
            unsafe {
                let _ = DestroyWindow(self.hwnd);
            }
        }
        self.hwnd = HWND::default();
        self.state.borrow_mut().resources = None;
    }
}

impl Drop for ProcessDropdown {
    fn drop(&mut self) {
        self.destroy();
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn dropdown_visible_rows_caps_at_10() {
        assert_eq!(dropdown_visible_rows(0), 0);
        assert_eq!(dropdown_visible_rows(1), 1);
        assert_eq!(dropdown_visible_rows(10), 10);
        assert_eq!(dropdown_visible_rows(11), 10);
        assert_eq!(dropdown_visible_rows(60), 10);

        assert_eq!(dropdown_content_height_dip(1), ROW_HEIGHT_DIP + PADDING_Y_DIP * 2.0);
        assert_eq!(
            dropdown_content_height_dip(25),
            MAX_VISIBLE_ROWS as f32 * ROW_HEIGHT_DIP + PADDING_Y_DIP * 2.0
        );
    }

    #[test]
    fn dropdown_clamp_scroll_index() {
        assert_eq!(super::dropdown_clamp_scroll_index(0, 0), 0);
        assert_eq!(super::dropdown_clamp_scroll_index(3, 8), 0);
        assert_eq!(super::dropdown_clamp_scroll_index(0, 10), 0);
        assert_eq!(super::dropdown_clamp_scroll_index(2, 10), 0);
        assert_eq!(super::dropdown_clamp_scroll_index(0, 15), 0);
        assert_eq!(super::dropdown_clamp_scroll_index(3, 15), 3);
        assert_eq!(super::dropdown_clamp_scroll_index(99, 15), 5);
    }

    #[test]
    fn dropdown_move_highlight_wraps_or_clamps() {
        assert_eq!(dropdown_move_highlight(None, 1, 0), None);
        assert_eq!(dropdown_move_highlight(None, 1, 5), Some(0));
        assert_eq!(dropdown_move_highlight(None, -1, 5), Some(4));
        assert_eq!(dropdown_move_highlight(Some(0), -1, 5), Some(0));
        assert_eq!(dropdown_move_highlight(Some(4), 1, 5), Some(4));
        assert_eq!(dropdown_move_highlight(Some(1), 1, 5), Some(2));
        assert_eq!(dropdown_move_highlight(Some(2), -1, 5), Some(1));

        assert_eq!(dropdown_ensure_visible(0, 3, 20), 0);
        assert_eq!(dropdown_ensure_visible(12, 2, 20), 3);
        assert_eq!(dropdown_ensure_visible(19, 0, 20), 10);
        assert_eq!(dropdown_ensure_visible(5, 3, 20), 3);
    }

    #[test]
    fn dropdown_row_hit_and_screen_flip() {
        assert_eq!(dropdown_row_at_y(0.0, 0, 12), None);
        assert_eq!(dropdown_row_at_y(PADDING_Y_DIP, 0, 12), Some(0));
        assert_eq!(dropdown_row_at_y(PADDING_Y_DIP + ROW_HEIGHT_DIP * 9.5, 2, 12), Some(11));
        assert_eq!(dropdown_row_at_y(PADDING_Y_DIP + ROW_HEIGHT_DIP * 10.1, 0, 12), None);
        assert_eq!(dropdown_row_at_y(PADDING_Y_DIP + ROW_HEIGHT_DIP * 3.5, 0, 2), None);

        // Plenty of space below
        assert_eq!(dropdown_compute_screen_pos(100, 138, 288, 0, 1040, 2), (140, false));
        // Not enough space below -> flip above
        assert_eq!(dropdown_compute_screen_pos(820, 858, 288, 0, 1040, 2), (530, true));
    }
}
