use windows::core::w;
use windows::Win32::Foundation::{HWND, WIN32_ERROR};
use windows::Win32::Graphics::Direct2D::Common::D2D1_COLOR_F;
use windows::Win32::Graphics::Dwm::{
    DwmSetWindowAttribute, DWMSBT_MAINWINDOW, DWMWA_SYSTEMBACKDROP_TYPE,
    DWMWA_USE_IMMERSIVE_DARK_MODE, DWMWA_WINDOW_CORNER_PREFERENCE, DWMWCP_ROUND,
};
use windows::Win32::System::Registry::{RegGetValueW, HKEY_CURRENT_USER, RRF_RT_REG_DWORD};

use crate::config::ThemeMode;

#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Rgba {
    pub r: f32,
    pub g: f32,
    pub b: f32,
    pub a: f32,
}

impl Rgba {
    #[allow(dead_code)]
    pub const fn new(r: f32, g: f32, b: f32, a: f32) -> Self {
        Self { r, g, b, a }
    }

    pub const fn rgb(r: u8, g: u8, b: u8) -> Self {
        Self {
            r: r as f32 / 255.0,
            g: g as f32 / 255.0,
            b: b as f32 / 255.0,
            a: 1.0,
        }
    }

    pub const fn rgba(r: u8, g: u8, b: u8, a: f32) -> Self {
        Self {
            r: r as f32 / 255.0,
            g: g as f32 / 255.0,
            b: b as f32 / 255.0,
            a,
        }
    }

    pub const fn to_d2d(self) -> D2D1_COLOR_F {
        D2D1_COLOR_F {
            r: self.r,
            g: self.g,
            b: self.b,
            a: self.a,
        }
    }

    /// Converts RGB channels to Win32 `COLORREF` (`0x00BBGGRR`).
    pub fn to_colorref(self) -> u32 {
        let r = (self.r.clamp(0.0, 1.0) * 255.0).round() as u32;
        let g = (self.g.clamp(0.0, 1.0) * 255.0).round() as u32;
        let b = (self.b.clamp(0.0, 1.0) * 255.0).round() as u32;
        r | (g << 8) | (b << 16)
    }

    /// Alpha-composites `self` over an opaque background color `bg`.
    pub fn composite_over(self, bg: Rgba) -> Rgba {
        let a = self.a.clamp(0.0, 1.0);
        let inv = 1.0 - a;
        Rgba {
            r: self.r * a + bg.r * inv,
            g: self.g * a + bg.g * inv,
            b: self.b * a + bg.b * inv,
            a: 1.0,
        }
    }

    #[cfg(test)]
    fn linearize(c: f32) -> f32 {
        let c = c.clamp(0.0, 1.0);
        if c <= 0.04045 {
            c / 12.92
        } else {
            ((c + 0.055) / 1.055).powf(2.4)
        }
    }

    #[cfg(test)]
    pub fn relative_luminance(self) -> f32 {
        0.2126 * Self::linearize(self.r)
            + 0.7152 * Self::linearize(self.g)
            + 0.0722 * Self::linearize(self.b)
    }

    #[cfg(test)]
    pub fn contrast_ratio(self, other: Rgba) -> f32 {
        let l1 = self.relative_luminance();
        let l2 = other.relative_luminance();
        let (hi, lo) = if l1 >= l2 { (l1, l2) } else { (l2, l1) };
        (hi + 0.05) / (lo + 0.05)
    }
}

#[derive(Debug, Clone, Copy)]
pub struct Palette {
    pub bg: Rgba,
    pub surface: Rgba,
    pub surface_hover: Rgba,
    pub surface_active: Rgba,
    pub border: Rgba,
    pub divider: Rgba,
    pub fg: Rgba,
    pub fg_soft: Rgba,
    pub fg_muted: Rgba,
    pub fg_faint: Rgba,
    pub cta_bg: Rgba,
    pub cta_fg: Rgba,
    pub toggle_off: Rgba,
    pub toggle_on: Rgba,
    pub link: Rgba,
    pub danger: Rgba,
    pub danger_bg: Rgba,
    pub core_off: Rgba,
    pub core_on: Rgba,
    pub core_on_fg: Rgba,
    pub core_c0_ring: Rgba,
    pub foot_bg: Rgba,
    pub popover_bg: Rgba,
    pub toast_bg: Rgba,
    pub status_amber: Rgba,
    pub scrollbar_thumb: Rgba,
}

impl Palette {
    pub const fn dark() -> Self {
        Self {
            bg: Rgba::rgb(0x1F, 0x20, 0x24),
            surface: Rgba::rgba(255, 255, 255, 0.065),
            surface_hover: Rgba::rgba(255, 255, 255, 0.10),
            surface_active: Rgba::rgba(255, 255, 255, 0.14),
            border: Rgba::rgba(255, 255, 255, 0.09),
            divider: Rgba::rgba(255, 255, 255, 0.075),
            fg: Rgba::rgb(0xF4, 0xF5, 0xF7),
            fg_soft: Rgba::rgb(0xD5, 0xD8, 0xDE),
            fg_muted: Rgba::rgb(0x93, 0x98, 0xA1),
            fg_faint: Rgba::rgb(0x6F, 0x74, 0x7D),
            cta_bg: Rgba::rgb(0xF2, 0xF3, 0xF5),
            cta_fg: Rgba::rgb(0x14, 0x15, 0x18),
            toggle_off: Rgba::rgba(255, 255, 255, 0.16),
            toggle_on: Rgba::rgb(0x34, 0xC7, 0x59),
            link: Rgba::rgb(0x9C, 0xC4, 0xFF),
            danger: Rgba::rgb(0xFF, 0x8E, 0x88),
            danger_bg: Rgba::rgba(255, 69, 58, 0.14),
            core_off: Rgba::rgba(255, 255, 255, 0.06),
            core_on: Rgba::rgb(0x34, 0xC7, 0x59),
            core_on_fg: Rgba::rgb(0x09, 0x20, 0x10),
            core_c0_ring: Rgba::rgba(255, 255, 255, 0.32),
            foot_bg: Rgba::rgb(0x18, 0x19, 0x1D),
            popover_bg: Rgba::rgb(0x27, 0x28, 0x2D),
            toast_bg: Rgba::rgb(0x27, 0x28, 0x2D),
            status_amber: Rgba::rgb(0xF5, 0x9E, 0x0B),
            scrollbar_thumb: Rgba::rgba(148, 152, 162, 0.38),
        }
    }

    pub const fn light() -> Self {
        Self {
            bg: Rgba::rgb(0xF4, 0xF5, 0xF7),
            surface: Rgba::rgba(0, 0, 0, 0.045),
            surface_hover: Rgba::rgba(0, 0, 0, 0.075),
            surface_active: Rgba::rgba(0, 0, 0, 0.11),
            border: Rgba::rgba(0, 0, 0, 0.095),
            divider: Rgba::rgba(0, 0, 0, 0.08),
            fg: Rgba::rgb(0x14, 0x15, 0x18),
            fg_soft: Rgba::rgb(0x2E, 0x32, 0x39),
            fg_muted: Rgba::rgb(0x5F, 0x66, 0x72),
            fg_faint: Rgba::rgb(0x84, 0x8B, 0x96),
            cta_bg: Rgba::rgb(0x18, 0x19, 0x1C),
            cta_fg: Rgba::rgb(0xFF, 0xFF, 0xFF),
            toggle_off: Rgba::rgba(0, 0, 0, 0.15),
            toggle_on: Rgba::rgb(0x2F, 0xB8, 0x50),
            link: Rgba::rgb(0x0B, 0x57, 0xD0),
            danger: Rgba::rgb(0xD9, 0x2D, 0x20),
            danger_bg: Rgba::rgba(217, 45, 32, 0.09),
            core_off: Rgba::rgba(0, 0, 0, 0.055),
            core_on: Rgba::rgb(0x24, 0xA8, 0x46),
            core_on_fg: Rgba::rgb(0xFF, 0xFF, 0xFF),
            core_c0_ring: Rgba::rgba(0, 0, 0, 0.28),
            foot_bg: Rgba::rgb(0xEA, 0xEC, 0xEF),
            popover_bg: Rgba::rgb(0xFF, 0xFF, 0xFF),
            toast_bg: Rgba::rgb(0xFF, 0xFF, 0xFF),
            status_amber: Rgba::rgb(0xD9, 0x77, 0x06),
            scrollbar_thumb: Rgba::rgba(95, 102, 114, 0.34),
        }
    }

    pub const fn for_dark(is_dark: bool) -> Self {
        if is_dark {
            Self::dark()
        } else {
            Self::light()
        }
    }

    /// Opaque RGB matching `surface` composited over `bg` for native Win32 `EDIT` controls.
    pub fn edit_bg_rgb(&self) -> Rgba {
        self.surface.composite_over(self.bg)
    }

    pub fn edit_fg_rgb(&self) -> Rgba {
        self.fg
    }
}

pub fn detect_system_dark() -> bool {
    let mut value: u32 = 0;
    let mut size: u32 = std::mem::size_of::<u32>() as u32;
    let status = unsafe {
        RegGetValueW(
            HKEY_CURRENT_USER,
            w!(r"Software\Microsoft\Windows\CurrentVersion\Themes\Personalize"),
            w!("AppsUseLightTheme"),
            RRF_RT_REG_DWORD,
            None,
            Some((&mut value as *mut u32).cast()),
            Some(&mut size),
        )
    };
    if status == WIN32_ERROR(0) {
        value == 0
    } else {
        true
    }
}

pub fn resolve_dark(mode: ThemeMode) -> bool {
    match mode {
        ThemeMode::Dark => true,
        ThemeMode::Light => false,
        ThemeMode::System => detect_system_dark(),
    }
}

/// Applies Win11 immersive dark titlebar, rounded corners, and Mica backdrop hint.
///
/// The client area still renders a clean opaque S2 graphite surface via Direct2D to avoid
/// black-frame/alpha artifacts across GPUs and Remote Desktop sessions.
/// Returns `true` if `DWMWA_SYSTEMBACKDROP_TYPE` (`DWMSBT_MAINWINDOW`) succeeded.
pub fn apply_dwm(hwnd: HWND, is_dark: bool) -> bool {
    if hwnd.is_invalid() {
        return false;
    }
    let dark_val: i32 = if is_dark { 1 } else { 0 };
    let corner_val: i32 = DWMWCP_ROUND.0;
    let backdrop_val: i32 = DWMSBT_MAINWINDOW.0;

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
        DwmSetWindowAttribute(
            hwnd,
            DWMWA_SYSTEMBACKDROP_TYPE,
            (&backdrop_val as *const i32).cast(),
            std::mem::size_of::<i32>() as u32,
        )
        .is_ok()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn rgba_to_colorref_uses_bgr_order() {
        assert_eq!(Rgba::rgb(0x12, 0x34, 0x56).to_colorref(), 0x0056_3412);
        assert_eq!(Rgba::rgb(0xFF, 0x00, 0x80).to_colorref(), 0x0080_00FF);
    }

    #[test]
    fn edit_colors_are_opaque_and_match_polarity() {
        let dark = Palette::dark();
        let light = Palette::light();

        let dark_bg = dark.edit_bg_rgb();
        let light_bg = light.edit_bg_rgb();
        assert_eq!(dark_bg.a, 1.0);
        assert_eq!(light_bg.a, 1.0);
        assert!(dark_bg.relative_luminance() < 0.05);
        assert!(light_bg.relative_luminance() > 0.7);
        assert!(dark.edit_fg_rgb().contrast_ratio(dark_bg) >= 10.0);
        assert!(light.edit_fg_rgb().contrast_ratio(light_bg) >= 10.0);
    }

    #[test]
    fn palettes_meet_readability_contrast_thresholds() {
        for (name, p) in [("dark", Palette::dark()), ("light", Palette::light())] {
            assert!(
                p.fg.contrast_ratio(p.bg) >= 10.0,
                "{name} fg/bg contrast too low"
            );
            assert!(
                p.fg_soft.contrast_ratio(p.bg) >= 8.0,
                "{name} fg_soft/bg contrast too low"
            );
            assert!(
                p.fg_muted.contrast_ratio(p.bg) >= 4.5,
                "{name} fg_muted/bg contrast too low: {}",
                p.fg_muted.contrast_ratio(p.bg)
            );
            assert!(
                p.cta_fg.contrast_ratio(p.cta_bg) >= 10.0,
                "{name} cta contrast too low"
            );
            assert!(
                p.core_on_fg.contrast_ratio(p.core_on) >= 3.0,
                "{name} core tile contrast too low: {}",
                p.core_on_fg.contrast_ratio(p.core_on)
            );
            assert!(
                p.link.contrast_ratio(p.bg) >= 4.5,
                "{name} link contrast too low: {}",
                p.link.contrast_ratio(p.bg)
            );
            // S2 spec `#D92D20` on `#F4F5F7` measures ~4.43:1.
            assert!(
                p.danger.contrast_ratio(p.bg) >= 4.4,
                "{name} danger contrast too low: {}",
                p.danger.contrast_ratio(p.bg)
            );
        }
    }

    #[test]
    fn resolve_dark_respects_explicit_modes() {
        assert!(resolve_dark(ThemeMode::Dark));
        assert!(!resolve_dark(ThemeMode::Light));
    }
}
