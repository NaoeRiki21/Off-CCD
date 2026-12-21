use windows::core::{w, PCWSTR};
use windows::Win32::Foundation::{D2DERR_RECREATE_TARGET, HWND};
use windows::Win32::Graphics::Direct2D::Common::{
    D2D1_ALPHA_MODE_IGNORE, D2D1_PIXEL_FORMAT, D2D_SIZE_U,
};
use windows::Win32::Graphics::Direct2D::{
    D2D1CreateFactory, ID2D1Factory, ID2D1HwndRenderTarget, ID2D1SolidColorBrush,
    D2D1_ANTIALIAS_MODE_ALIASED, D2D1_ANTIALIAS_MODE_PER_PRIMITIVE, D2D1_DRAW_TEXT_OPTIONS_CLIP,
    D2D1_ELLIPSE, D2D1_FACTORY_TYPE_SINGLE_THREADED, D2D1_FEATURE_LEVEL_DEFAULT,
    D2D1_HWND_RENDER_TARGET_PROPERTIES, D2D1_PRESENT_OPTIONS_NONE, D2D1_RENDER_TARGET_PROPERTIES,
    D2D1_RENDER_TARGET_TYPE_DEFAULT, D2D1_RENDER_TARGET_USAGE_NONE, D2D1_ROUNDED_RECT,
    D2D1_TEXT_ANTIALIAS_MODE_CLEARTYPE,
};
use windows::Win32::Graphics::DirectWrite::{
    DWriteCreateFactory, IDWriteFactory, IDWriteFontCollection, IDWriteInlineObject,
    IDWriteTextFormat, DWRITE_FACTORY_TYPE_SHARED, DWRITE_FONT_STRETCH_NORMAL,
    DWRITE_FONT_STYLE_NORMAL, DWRITE_FONT_WEIGHT, DWRITE_FONT_WEIGHT_BOLD,
    DWRITE_FONT_WEIGHT_MEDIUM, DWRITE_FONT_WEIGHT_NORMAL, DWRITE_FONT_WEIGHT_SEMI_BOLD,
    DWRITE_MEASURING_MODE_NATURAL, DWRITE_PARAGRAPH_ALIGNMENT_CENTER,
    DWRITE_TEXT_ALIGNMENT_CENTER, DWRITE_TEXT_ALIGNMENT_LEADING, DWRITE_TEXT_ALIGNMENT_TRAILING,
    DWRITE_TRIMMING, DWRITE_TRIMMING_GRANULARITY_CHARACTER, DWRITE_WORD_WRAPPING_NO_WRAP,
};
use windows::Win32::Graphics::Dxgi::Common::DXGI_FORMAT_B8G8R8A8_UNORM;

use crate::config::Config;
use crate::i18n::{priority_label, strings};
use crate::monitor::MonitorSnapshot;
use crate::topology::{summarize_rule, GroupMask, Lang, RuleFlags, Topology};
use crate::ui::theme::{Palette, Rgba};
use crate::ui::widgets::{
    cta_button_rect, filter_rules, mask_box_rect, matrix_viewport_rect, rules_viewport_rect,
    scroll_offset_clamp, search_box_rect, target_combo_rect, HitAction, HitZone, RectF, ViewKind,
    BODY_PAD_X, CCD_CARD_GAP, CONTENT_WIDTH_DIP, CORE_TILE_GAP, CORE_TILE_H, FOOTER_HEIGHT_DIP,
    HEADER_HEIGHT_DIP, RULE_ROW_GAP, RULE_ROW_H,
};

fn approx_text_width(text: &str, font_size: f32) -> f32 {
    text.chars()
        .map(|c| {
            if c.is_ascii() {
                font_size * 0.58
            } else {
                font_size * 1.02
            }
        })
        .sum()
}

fn rounded(r: RectF, radius: f32) -> D2D1_ROUNDED_RECT {
    D2D1_ROUNDED_RECT {
        rect: r.to_d2d(),
        radiusX: radius,
        radiusY: radius,
    }
}

fn ellipse(cx: f32, cy: f32, rx: f32, ry: f32) -> D2D1_ELLIPSE {
    let mut e = D2D1_ELLIPSE::default();
    e.point.x = cx;
    e.point.y = cy;
    e.radiusX = rx;
    e.radiusY = ry;
    e
}

fn draw_line(
    rt: &ID2D1HwndRenderTarget,
    x0: f32,
    y0: f32,
    x1: f32,
    y1: f32,
    brush: &ID2D1SolidColorBrush,
    width: f32,
) {
    let mut p0 = D2D1_ELLIPSE::default().point;
    p0.x = x0;
    p0.y = y0;
    let mut p1 = p0;
    p1.x = x1;
    p1.y = y1;
    unsafe {
        rt.DrawLine(p0, p1, brush, width, None);
    }
}

fn clip_hit_rect(rect: RectF, viewport: RectF) -> Option<RectF> {
    let left = rect.left.max(viewport.left);
    let top = rect.top.max(viewport.top);
    let right = rect.right.min(viewport.right);
    let bottom = rect.bottom.min(viewport.bottom);
    (right > left && bottom > top).then_some(RectF::new(left, top, right, bottom))
}

struct CachedBrushes {
    bg: ID2D1SolidColorBrush,
    surface: ID2D1SolidColorBrush,
    surface_hover: ID2D1SolidColorBrush,
    surface_active: ID2D1SolidColorBrush,
    border: ID2D1SolidColorBrush,
    divider: ID2D1SolidColorBrush,
    fg: ID2D1SolidColorBrush,
    fg_soft: ID2D1SolidColorBrush,
    fg_muted: ID2D1SolidColorBrush,
    fg_faint: ID2D1SolidColorBrush,
    cta_bg: ID2D1SolidColorBrush,
    cta_fg: ID2D1SolidColorBrush,
    toggle_off: ID2D1SolidColorBrush,
    toggle_on: ID2D1SolidColorBrush,
    knob: ID2D1SolidColorBrush,
    link: ID2D1SolidColorBrush,
    danger: ID2D1SolidColorBrush,
    danger_bg: ID2D1SolidColorBrush,
    core_off: ID2D1SolidColorBrush,
    core_on: ID2D1SolidColorBrush,
    core_on_fg: ID2D1SolidColorBrush,
    core_c0_ring: ID2D1SolidColorBrush,
    foot_bg: ID2D1SolidColorBrush,
    popover_bg: ID2D1SolidColorBrush,
    toast_bg: ID2D1SolidColorBrush,
    status_amber: ID2D1SolidColorBrush,
    scrollbar_thumb: ID2D1SolidColorBrush,
    edit_bg: ID2D1SolidColorBrush,
}

impl CachedBrushes {
    fn create(rt: &ID2D1HwndRenderTarget, p: &Palette) -> windows::core::Result<Self> {
        let mk = |c: Rgba| -> windows::core::Result<ID2D1SolidColorBrush> {
            unsafe { rt.CreateSolidColorBrush(&c.to_d2d(), None) }
        };
        Ok(Self {
            bg: mk(p.bg)?,
            surface: mk(p.surface)?,
            surface_hover: mk(p.surface_hover)?,
            surface_active: mk(p.surface_active)?,
            border: mk(p.border)?,
            divider: mk(p.divider)?,
            fg: mk(p.fg)?,
            fg_soft: mk(p.fg_soft)?,
            fg_muted: mk(p.fg_muted)?,
            fg_faint: mk(p.fg_faint)?,
            cta_bg: mk(p.cta_bg)?,
            cta_fg: mk(p.cta_fg)?,
            toggle_off: mk(p.toggle_off)?,
            toggle_on: mk(p.toggle_on)?,
            knob: mk(Rgba::rgb(255, 255, 255))?,
            link: mk(p.link)?,
            danger: mk(p.danger)?,
            danger_bg: mk(p.danger_bg)?,
            core_off: mk(p.core_off)?,
            core_on: mk(p.core_on)?,
            core_on_fg: mk(p.core_on_fg)?,
            core_c0_ring: mk(p.core_c0_ring)?,
            foot_bg: mk(p.foot_bg)?,
            popover_bg: mk(p.popover_bg)?,
            toast_bg: mk(p.toast_bg)?,
            status_amber: mk(p.status_amber)?,
            scrollbar_thumb: mk(p.scrollbar_thumb)?,
            edit_bg: mk(p.edit_bg_rgb())?,
        })
    }

    fn update(&self, p: &Palette) {
        let set = |b: &ID2D1SolidColorBrush, c: Rgba| unsafe { b.SetColor(&c.to_d2d()) };
        set(&self.bg, p.bg);
        set(&self.surface, p.surface);
        set(&self.surface_hover, p.surface_hover);
        set(&self.surface_active, p.surface_active);
        set(&self.border, p.border);
        set(&self.divider, p.divider);
        set(&self.fg, p.fg);
        set(&self.fg_soft, p.fg_soft);
        set(&self.fg_muted, p.fg_muted);
        set(&self.fg_faint, p.fg_faint);
        set(&self.cta_bg, p.cta_bg);
        set(&self.cta_fg, p.cta_fg);
        set(&self.toggle_off, p.toggle_off);
        set(&self.toggle_on, p.toggle_on);
        set(&self.link, p.link);
        set(&self.danger, p.danger);
        set(&self.danger_bg, p.danger_bg);
        set(&self.core_off, p.core_off);
        set(&self.core_on, p.core_on);
        set(&self.core_on_fg, p.core_on_fg);
        set(&self.core_c0_ring, p.core_c0_ring);
        set(&self.foot_bg, p.foot_bg);
        set(&self.popover_bg, p.popover_bg);
        set(&self.toast_bg, p.toast_bg);
        set(&self.status_amber, p.status_amber);
        set(&self.scrollbar_thumb, p.scrollbar_thumb);
        set(&self.edit_bg, p.edit_bg_rgb());
    }
}

struct CachedTextFormats {
    title: IDWriteTextFormat,
    subtitle: IDWriteTextFormat,
    body: IDWriteTextFormat,
    body_medium: IDWriteTextFormat,
    body_semibold: IDWriteTextFormat,
    small: IDWriteTextFormat,
    small_right: IDWriteTextFormat,
    capsule: IDWriteTextFormat,
    mono_right: IDWriteTextFormat,
    core_num: IDWriteTextFormat,
    core_num_bold: IDWriteTextFormat,
    button: IDWriteTextFormat,
    button_sm: IDWriteTextFormat,
    tab: IDWriteTextFormat,
    tab_active: IDWriteTextFormat,
    toast: IDWriteTextFormat,
    empty: IDWriteTextFormat,
}

fn has_font_family(dwrite: &IDWriteFactory, family: PCWSTR) -> bool {
    let mut collection: Option<IDWriteFontCollection> = None;
    if unsafe { dwrite.GetSystemFontCollection(&mut collection, false) }.is_err() {
        return false;
    }
    let Some(col) = collection else {
        return false;
    };
    let mut idx = 0u32;
    let mut exists = windows::core::BOOL(0);
    unsafe { col.FindFamilyName(family, &mut idx, &mut exists) }.is_ok() && exists.as_bool()
}

fn make_text_format(
    dwrite: &IDWriteFactory,
    family: PCWSTR,
    locale: PCWSTR,
    weight: DWRITE_FONT_WEIGHT,
    size_dip: f32,
    halign: windows::Win32::Graphics::DirectWrite::DWRITE_TEXT_ALIGNMENT,
    ellipsis: bool,
) -> windows::core::Result<IDWriteTextFormat> {
    let fmt = unsafe {
        dwrite.CreateTextFormat(
            family,
            None,
            weight,
            DWRITE_FONT_STYLE_NORMAL,
            DWRITE_FONT_STRETCH_NORMAL,
            size_dip,
            locale,
        )?
    };
    unsafe {
        fmt.SetTextAlignment(halign)?;
        fmt.SetParagraphAlignment(DWRITE_PARAGRAPH_ALIGNMENT_CENTER)?;
        fmt.SetWordWrapping(DWRITE_WORD_WRAPPING_NO_WRAP)?;
        if ellipsis {
            if let Ok(sign) = dwrite.CreateEllipsisTrimmingSign(&fmt) {
                let trimming = DWRITE_TRIMMING {
                    granularity: DWRITE_TRIMMING_GRANULARITY_CHARACTER,
                    delimiter: 0,
                    delimiterCount: 0,
                };
                let _ = fmt.SetTrimming(&trimming, &sign as &IDWriteInlineObject);
            }
        }
    }
    Ok(fmt)
}

impl CachedTextFormats {
    fn create(dwrite: &IDWriteFactory, lang: Lang) -> windows::core::Result<Self> {
        let locale = match lang {
            Lang::Zh => w!("zh-CN"),
            Lang::En => w!("en-US"),
        };
        let ui_family = if has_font_family(dwrite, w!("Microsoft YaHei UI")) {
            w!("Microsoft YaHei UI")
        } else {
            w!("Segoe UI")
        };
        let mono_family = if has_font_family(dwrite, w!("Cascadia Mono")) {
            w!("Cascadia Mono")
        } else {
            w!("Consolas")
        };

        let mk = |fam, wgt, sz, al, el| make_text_format(dwrite, fam, locale, wgt, sz, al, el);

        Ok(Self {
            title: mk(
                ui_family,
                DWRITE_FONT_WEIGHT_SEMI_BOLD,
                14.5,
                DWRITE_TEXT_ALIGNMENT_LEADING,
                true,
            )?,
            subtitle: mk(
                ui_family,
                DWRITE_FONT_WEIGHT_NORMAL,
                11.0,
                DWRITE_TEXT_ALIGNMENT_LEADING,
                true,
            )?,
            body: mk(
                ui_family,
                DWRITE_FONT_WEIGHT_NORMAL,
                12.5,
                DWRITE_TEXT_ALIGNMENT_LEADING,
                true,
            )?,
            body_medium: mk(
                ui_family,
                DWRITE_FONT_WEIGHT_MEDIUM,
                12.5,
                DWRITE_TEXT_ALIGNMENT_LEADING,
                true,
            )?,
            body_semibold: mk(
                ui_family,
                DWRITE_FONT_WEIGHT_SEMI_BOLD,
                12.0,
                DWRITE_TEXT_ALIGNMENT_LEADING,
                true,
            )?,
            small: mk(
                ui_family,
                DWRITE_FONT_WEIGHT_NORMAL,
                11.0,
                DWRITE_TEXT_ALIGNMENT_LEADING,
                true,
            )?,
            small_right: mk(
                ui_family,
                DWRITE_FONT_WEIGHT_NORMAL,
                11.0,
                DWRITE_TEXT_ALIGNMENT_TRAILING,
                true,
            )?,
            capsule: mk(
                ui_family,
                DWRITE_FONT_WEIGHT_NORMAL,
                10.5,
                DWRITE_TEXT_ALIGNMENT_CENTER,
                true,
            )?,
            mono_right: mk(
                mono_family,
                DWRITE_FONT_WEIGHT_NORMAL,
                10.5,
                DWRITE_TEXT_ALIGNMENT_TRAILING,
                false,
            )?,
            core_num: mk(
                mono_family,
                DWRITE_FONT_WEIGHT_MEDIUM,
                10.5,
                DWRITE_TEXT_ALIGNMENT_CENTER,
                false,
            )?,
            core_num_bold: mk(
                mono_family,
                DWRITE_FONT_WEIGHT_BOLD,
                10.5,
                DWRITE_TEXT_ALIGNMENT_CENTER,
                false,
            )?,
            button: mk(
                ui_family,
                DWRITE_FONT_WEIGHT_SEMI_BOLD,
                13.0,
                DWRITE_TEXT_ALIGNMENT_CENTER,
                true,
            )?,
            button_sm: mk(
                ui_family,
                DWRITE_FONT_WEIGHT_MEDIUM,
                12.0,
                DWRITE_TEXT_ALIGNMENT_CENTER,
                true,
            )?,
            tab: mk(
                ui_family,
                DWRITE_FONT_WEIGHT_NORMAL,
                12.5,
                DWRITE_TEXT_ALIGNMENT_CENTER,
                false,
            )?,
            tab_active: mk(
                ui_family,
                DWRITE_FONT_WEIGHT_SEMI_BOLD,
                12.5,
                DWRITE_TEXT_ALIGNMENT_CENTER,
                false,
            )?,
            toast: mk(
                ui_family,
                DWRITE_FONT_WEIGHT_MEDIUM,
                11.5,
                DWRITE_TEXT_ALIGNMENT_CENTER,
                true,
            )?,
            empty: mk(
                ui_family,
                DWRITE_FONT_WEIGHT_NORMAL,
                12.0,
                DWRITE_TEXT_ALIGNMENT_CENTER,
                true,
            )?,
        })
    }
}

pub struct RenderState<'a> {
    pub view: ViewKind,
    pub config: &'a Config,
    pub topology: &'a Topology,
    pub snapshot: &'a MonitorSnapshot,
    pub draft_flags: RuleFlags,
    pub matrix_draft_mask: GroupMask,
    pub search_query: &'a str,
    pub selected_rule: Option<&'a str>,
    pub scroll_rules: f32,
    pub scroll_matrix: f32,
    pub hover_action: Option<HitAction>,
    pub toast_text: Option<&'a str>,
    pub is_dark: bool,
    pub dpi: u32,
    pub client_w_dip: f32,
    pub client_h_dip: f32,
    pub client_w_px: u32,
    pub client_h_px: u32,
}

#[derive(Debug, Clone, Copy, Default)]
pub struct RenderOutcome {
    pub rules_content_h: f32,
    pub matrix_content_h: f32,
    pub recreate_target: bool,
}

pub struct Renderer {
    d2d_factory: ID2D1Factory,
    dwrite_factory: IDWriteFactory,
    target: Option<ID2D1HwndRenderTarget>,
    brushes: Option<CachedBrushes>,
    formats: Option<CachedTextFormats>,
    cached_dark: bool,
    cached_dpi: f32,
    cached_lang: Lang,
    cached_size: D2D_SIZE_U,
    text_buf: Vec<u16>,
}

impl Renderer {
    pub fn new(initial_dark: bool, initial_dpi: u32, initial_lang: Lang) -> Result<Self, String> {
        let d2d_factory: ID2D1Factory =
            unsafe { D2D1CreateFactory(D2D1_FACTORY_TYPE_SINGLE_THREADED, None) }
                .map_err(|e| format!("D2D1CreateFactory failed: {e}"))?;
        let dwrite_factory: IDWriteFactory =
            unsafe { DWriteCreateFactory(DWRITE_FACTORY_TYPE_SHARED) }
                .map_err(|e| format!("DWriteCreateFactory failed: {e}"))?;
        let formats = CachedTextFormats::create(&dwrite_factory, initial_lang)
            .map_err(|e| format!("create text formats failed: {e}"))?;

        Ok(Self {
            d2d_factory,
            dwrite_factory,
            target: None,
            brushes: None,
            formats: Some(formats),
            cached_dark: initial_dark,
            cached_dpi: initial_dpi.max(96) as f32,
            cached_lang: initial_lang,
            cached_size: D2D_SIZE_U {
                width: 0,
                height: 0,
            },
            text_buf: Vec::with_capacity(128),
        })
    }

    fn ensure_resources(
        &mut self,
        hwnd: HWND,
        state: &RenderState<'_>,
    ) -> windows::core::Result<()> {
        let dpi_f = state.dpi.max(96) as f32;
        if self.formats.is_none() || self.cached_lang != state.config.global.language {
            self.formats = Some(CachedTextFormats::create(
                &self.dwrite_factory,
                state.config.global.language,
            )?);
            self.cached_lang = state.config.global.language;
        }

        if self.target.is_none() {
            let rt_props = D2D1_RENDER_TARGET_PROPERTIES {
                r#type: D2D1_RENDER_TARGET_TYPE_DEFAULT,
                pixelFormat: D2D1_PIXEL_FORMAT {
                    format: DXGI_FORMAT_B8G8R8A8_UNORM,
                    alphaMode: D2D1_ALPHA_MODE_IGNORE,
                },
                dpiX: dpi_f,
                dpiY: dpi_f,
                usage: D2D1_RENDER_TARGET_USAGE_NONE,
                minLevel: D2D1_FEATURE_LEVEL_DEFAULT,
            };
            let pixel_size = D2D_SIZE_U {
                width: state.client_w_px.max(1),
                height: state.client_h_px.max(1),
            };
            let hwnd_props = D2D1_HWND_RENDER_TARGET_PROPERTIES {
                hwnd,
                pixelSize: pixel_size,
                presentOptions: D2D1_PRESENT_OPTIONS_NONE,
            };
            let rt = unsafe {
                self.d2d_factory
                    .CreateHwndRenderTarget(&rt_props, &hwnd_props)?
            };
            unsafe {
                rt.SetAntialiasMode(D2D1_ANTIALIAS_MODE_PER_PRIMITIVE);
                rt.SetTextAntialiasMode(D2D1_TEXT_ANTIALIAS_MODE_CLEARTYPE);
            }
            let palette = Palette::for_dark(state.is_dark);
            self.brushes = Some(CachedBrushes::create(&rt, &palette)?);
            self.target = Some(rt);
            self.cached_dark = state.is_dark;
            self.cached_dpi = dpi_f;
            self.cached_size = pixel_size;
            return Ok(());
        }

        if let Some(rt) = self.target.as_ref() {
            let size = D2D_SIZE_U {
                width: state.client_w_px.max(1),
                height: state.client_h_px.max(1),
            };
            if self.cached_size.width != size.width || self.cached_size.height != size.height {
                match unsafe { rt.Resize(&size) } {
                    Ok(()) => self.cached_size = size,
                    Err(err) => {
                        self.target = None;
                        self.brushes = None;
                        return Err(err);
                    }
                }
            }
            if (self.cached_dpi - dpi_f).abs() > 0.01 {
                unsafe { rt.SetDpi(dpi_f, dpi_f) };
                self.cached_dpi = dpi_f;
            }
        }

        if self.cached_dark != state.is_dark {
            if let Some(brushes) = self.brushes.as_ref() {
                brushes.update(&Palette::for_dark(state.is_dark));
            }
            self.cached_dark = state.is_dark;
        }

        Ok(())
    }

    pub fn render(
        &mut self,
        hwnd: HWND,
        state: &RenderState<'_>,
        hit_zones: &mut Vec<HitZone>,
    ) -> RenderOutcome {
        hit_zones.clear();
        let mut outcome = RenderOutcome::default();

        if self.ensure_resources(hwnd, state).is_err() {
            return outcome;
        }

        let Some(rt) = self.target.clone() else {
            return outcome;
        };
        let (Some(brushes), Some(formats)) = (self.brushes.as_ref(), self.formats.as_ref()) else {
            return outcome;
        };

        let palette = Palette::for_dark(state.is_dark);
        let lang = state.config.global.language;
        let s = strings(lang);
        let cw = state.client_w_dip;
        let ch = state.client_h_dip;

        // Move COM handles out briefly? No, keep borrowed references local by copying pointers?
        // Actually ID2D1SolidColorBrush & IDWriteTextFormat are lightweight Ref-counted COM wrappers,
        // and we only need `text_buf` mutably — clone refs? Even simpler: keep a local helper closure
        // using a separate `encode_draw` function!
        let mut buf = std::mem::take(&mut self.text_buf);
        let draw_str = |text: &str,
                        fmt: &IDWriteTextFormat,
                        rect: RectF,
                        brush: &ID2D1SolidColorBrush,
                        buf: &mut Vec<u16>| {
            buf.clear();
            buf.extend(text.encode_utf16());
            let r = rect.to_d2d();
            unsafe {
                rt.DrawText(
                    buf,
                    fmt,
                    &r,
                    brush,
                    D2D1_DRAW_TEXT_OPTIONS_CLIP,
                    DWRITE_MEASURING_MODE_NATURAL,
                );
            }
        };

        unsafe {
            rt.BeginDraw();
            rt.Clear(Some(&palette.bg.to_d2d()));
        }

        // ---- Header ----
        let dot_brush = if state.config.global.paused {
            &brushes.status_amber
        } else {
            &brushes.toggle_on
        };
        unsafe {
            rt.FillEllipse(&ellipse(BODY_PAD_X + 3.5, 22.0, 3.5, 3.5), dot_brush);
        }
        draw_str(
            s.app_title,
            &formats.title,
            RectF::from_xywh(BODY_PAD_X + 14.0, 11.0, 160.0, 22.0),
            &brushes.fg,
            &mut buf,
        );

        let sub_text = if state.view == ViewKind::Matrix {
            if state.topology.is_single_group() {
                format!("{} ({}× CCD)", s.core_matrix_sub, state.topology.ccds.len())
            } else {
                format!(
                    "{} ({}× CCD · {} G)",
                    s.core_matrix_sub,
                    state.topology.ccds.len(),
                    state.topology.group_full_masks.len()
                )
            }
        } else {
            let status = if state.config.global.paused {
                s.status_paused
            } else {
                s.status_monitoring
            };
            format!(
                "{} · {}C / {}T · {} {} · {} {}",
                status,
                state.topology.physical_cores,
                state.topology.slots.len(),
                state.config.rules.len(),
                s.rules_unit,
                state.snapshot.total_active_pids,
                s.pid_unit
            )
        };
        draw_str(
            &sub_text,
            &formats.subtitle,
            RectF::from_xywh(BODY_PAD_X, 34.0, CONTENT_WIDTH_DIP - 60.0, 18.0),
            &brushes.fg_muted,
            &mut buf,
        );

        if state.view == ViewKind::Matrix {
            let done_r = RectF::from_xywh(cw - BODY_PAD_X - 54.0, 16.0, 54.0, 28.0);
            let hovered = state.hover_action == Some(HitAction::MatrixDone);
            if hovered {
                unsafe {
                    rt.FillRoundedRectangle(&rounded(done_r, 7.0), &brushes.surface_hover);
                }
            }
            draw_str(
                s.done,
                &formats.button_sm,
                done_r,
                if hovered {
                    &brushes.fg
                } else {
                    &brushes.fg_muted
                },
                &mut buf,
            );
            hit_zones.push(HitZone {
                rect: done_r,
                action: HitAction::MatrixDone,
            });
        } else {
            let gear_r = RectF::from_xywh(cw - BODY_PAD_X - 30.0, 15.0, 30.0, 30.0);
            let hovered = state.hover_action == Some(HitAction::SettingsGear);
            if hovered {
                unsafe {
                    rt.FillRoundedRectangle(&rounded(gear_r, 8.0), &brushes.surface_hover);
                }
            }
            draw_gear_icon(
                &rt,
                gear_r.left + 15.0,
                gear_r.top + 15.0,
                if hovered {
                    &brushes.fg
                } else {
                    &brushes.fg_muted
                },
            );
            hit_zones.push(HitZone {
                rect: gear_r,
                action: HitAction::SettingsGear,
            });
        }

        // ---- Segmented Underline Tabs (Edit / Rules) ----
        if state.view != ViewKind::Matrix {
            let tab_y = HEADER_HEIGHT_DIP;
            let tab_h = 30.0;
            let div_y = tab_y + tab_h;

            let edit_tab_w = (approx_text_width(s.tab_edit, 12.5) + 4.0).max(48.0);
            let edit_tab_r = RectF::from_xywh(BODY_PAD_X, tab_y, edit_tab_w, tab_h);
            let rules_label = format!("{} · {}", s.tab_rules, state.config.rules.len());
            let rules_tab_w = (approx_text_width(&rules_label, 12.5) + 6.0).clamp(90.0, 170.0);
            let rules_tab_r = RectF::from_xywh(edit_tab_r.right + 18.0, tab_y, rules_tab_w, tab_h);

            let edit_on = state.view == ViewKind::Edit;
            let rules_on = state.view == ViewKind::Rules;

            draw_str(
                s.tab_edit,
                if edit_on {
                    &formats.tab_active
                } else {
                    &formats.tab
                },
                edit_tab_r,
                if edit_on {
                    &brushes.fg
                } else if state.hover_action == Some(HitAction::TabEdit) {
                    &brushes.fg_soft
                } else {
                    &brushes.fg_muted
                },
                &mut buf,
            );
            draw_str(
                &rules_label,
                if rules_on {
                    &formats.tab_active
                } else {
                    &formats.tab
                },
                rules_tab_r,
                if rules_on {
                    &brushes.fg
                } else if state.hover_action == Some(HitAction::TabRules) {
                    &brushes.fg_soft
                } else {
                    &brushes.fg_muted
                },
                &mut buf,
            );

            draw_line(
                &rt,
                BODY_PAD_X,
                div_y,
                cw - BODY_PAD_X,
                div_y,
                &brushes.divider,
                1.0,
            );
            let active_r = if edit_on { edit_tab_r } else { rules_tab_r };
            let bar_r = RectF::new(active_r.left, div_y - 1.5, active_r.right, div_y + 0.5);
            unsafe {
                rt.FillRoundedRectangle(&rounded(bar_r, 1.0), &brushes.fg);
            }

            hit_zones.push(HitZone {
                rect: edit_tab_r,
                action: HitAction::TabEdit,
            });
            hit_zones.push(HitZone {
                rect: rules_tab_r,
                action: HitAction::TabRules,
            });
        }

        // ---- Active View Body ----
        match state.view {
            ViewKind::Edit => {
                draw_edit_view(&rt, state, brushes, formats, hit_zones, &mut buf, draw_str);
            }
            ViewKind::Rules => {
                outcome.rules_content_h =
                    draw_rules_view(&rt, state, brushes, formats, hit_zones, &mut buf, draw_str);
            }
            ViewKind::Matrix => {
                outcome.matrix_content_h =
                    draw_matrix_view(&rt, state, brushes, formats, hit_zones, &mut buf, draw_str);
            }
        }

        // ---- Footer ----
        let foot_top = ch - FOOTER_HEIGHT_DIP;
        let foot_rect = RectF::new(0.0, foot_top, cw, ch);
        unsafe {
            rt.FillRectangle(&foot_rect.to_d2d(), &brushes.foot_bg);
        }
        draw_line(&rt, 0.0, foot_top, cw, foot_top, &brushes.divider, 1.0);

        let foot_left = if state.view == ViewKind::Matrix {
            if let Some(HitAction::MatrixCore(slot_idx)) = state.hover_action {
                if let Some(slot) = state.topology.slots.get(slot_idx) {
                    let smt = if slot.is_smt_sibling { " (SMT)" } else { "" };
                    format!(
                        "G{} · CCD{} · Core {} · T{}{}",
                        slot.group, slot.ccd_id, slot.core_id, slot.index, smt
                    )
                } else {
                    s.matrix_hint_c0.to_string()
                }
            } else {
                s.matrix_hint_c0.to_string()
            }
        } else {
            let scan = s
                .scan_fmt
                .replace("{sec}", &state.config.global.interval_sec.to_string());
            let diff = if state.config.global.skip_unchanged {
                s.diff_only_on
            } else {
                s.diff_only_off
            };
            format!("{scan} · {diff}")
        };
        let foot_right = if state.config.global.paused {
            "—".to_string()
        } else {
            format!("{:.2} ms", state.snapshot.last_scan_us as f64 / 1000.0)
        };
        draw_str(
            &foot_left,
            &formats.small,
            RectF::from_xywh(BODY_PAD_X, foot_top, CONTENT_WIDTH_DIP - 84.0, FOOTER_HEIGHT_DIP),
            &brushes.fg_muted,
            &mut buf,
        );
        draw_str(
            &foot_right,
            &formats.mono_right,
            RectF::from_xywh(
                cw - BODY_PAD_X - 78.0,
                foot_top,
                78.0,
                FOOTER_HEIGHT_DIP,
            ),
            &brushes.fg_muted,
            &mut buf,
        );

        // ---- Toast Overlay ----
        if let Some(toast) = state.toast_text {
            let tw = (approx_text_width(toast, 11.5) + 28.0).clamp(110.0, cw - 32.0);
            let tr = RectF::from_xywh((cw - tw) * 0.5, 14.0, tw, 30.0);
            unsafe {
                rt.FillRoundedRectangle(&rounded(tr, 15.0), &brushes.toast_bg);
                rt.DrawRoundedRectangle(&rounded(tr, 15.0), &brushes.border, 1.0, None);
            }
            draw_str(
                toast,
                &formats.toast,
                tr.inset(10.0, 0.0),
                &brushes.fg,
                &mut buf,
            );
        }

        self.text_buf = buf;

        if let Err(err) = unsafe { rt.EndDraw(None, None) } {
            if err.code() == D2DERR_RECREATE_TARGET {
                self.target = None;
                self.brushes = None;
                outcome.recreate_target = true;
            }
        }

        outcome
    }
}

fn draw_gear_icon(
    rt: &ID2D1HwndRenderTarget,
    cx: f32,
    cy: f32,
    brush: &ID2D1SolidColorBrush,
) {
    unsafe {
        rt.DrawEllipse(&ellipse(cx, cy, 4.9, 4.9), brush, 1.5, None);
        rt.DrawEllipse(&ellipse(cx, cy, 2.1, 2.1), brush, 1.4, None);
    }
    for i in 0..8 {
        let angle = (i as f32) * std::f32::consts::FRAC_PI_4;
        let (s, c) = angle.sin_cos();
        draw_line(
            rt,
            cx + c * 5.2,
            cy + s * 5.2,
            cx + c * 7.2,
            cy + s * 7.2,
            brush,
            1.6,
        );
    }
}

fn draw_chevron_down(
    rt: &ID2D1HwndRenderTarget,
    cx: f32,
    cy: f32,
    brush: &ID2D1SolidColorBrush,
) {
    draw_line(rt, cx - 4.0, cy - 1.8, cx, cy + 2.2, brush, 1.5);
    draw_line(rt, cx, cy + 2.2, cx + 4.0, cy - 1.8, brush, 1.5);
}

fn draw_chevron_right(
    rt: &ID2D1HwndRenderTarget,
    cx: f32,
    cy: f32,
    brush: &ID2D1SolidColorBrush,
) {
    draw_line(rt, cx - 2.0, cy - 4.0, cx + 2.0, cy, brush, 1.5);
    draw_line(rt, cx + 2.0, cy, cx - 2.0, cy + 4.0, brush, 1.5);
}

fn draw_search_icon(
    rt: &ID2D1HwndRenderTarget,
    cx: f32,
    cy: f32,
    brush: &ID2D1SolidColorBrush,
) {
    unsafe {
        rt.DrawEllipse(&ellipse(cx - 1.2, cy - 1.2, 4.4, 4.4), brush, 1.4, None);
    }
    draw_line(rt, cx + 2.0, cy + 2.0, cx + 5.2, cy + 5.2, brush, 1.4);
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum SwitchState {
    Normal,
    /// Custom mask currently overrides the switch, yet clicking clears `custom_mask` and toggles it.
    Overridden,
    /// Strictly non-interactive (single-CCD `ccd1`, or non-`only_core0` switches while `only_core0` is on).
    Disabled,
}

#[allow(clippy::too_many_arguments)]
fn draw_switch(
    rt: &ID2D1HwndRenderTarget,
    row_rect: RectF,
    label: &str,
    on: bool,
    switch_state: SwitchState,
    hovered: bool,
    brushes: &CachedBrushes,
    formats: &CachedTextFormats,
    buf: &mut Vec<u16>,
    draw_str: &impl Fn(&str, &IDWriteTextFormat, RectF, &ID2D1SolidColorBrush, &mut Vec<u16>),
) {
    let text_brush = match switch_state {
        SwitchState::Disabled => &brushes.fg_faint,
        SwitchState::Overridden => {
            if hovered {
                &brushes.fg_soft
            } else {
                &brushes.fg_muted
            }
        }
        SwitchState::Normal => {
            if hovered {
                &brushes.fg
            } else {
                &brushes.fg_soft
            }
        }
    };
    let track_r = RectF::from_xywh(
        row_rect.right - 34.0,
        row_rect.top + (row_rect.height() - 19.0) * 0.5,
        34.0,
        19.0,
    );
    let label_r = RectF::new(row_rect.left, row_rect.top, track_r.left - 8.0, row_rect.bottom);
    draw_str(label, &formats.body, label_r, text_brush, buf);

    let track_brush = match switch_state {
        SwitchState::Disabled => {
            if on {
                &brushes.surface_active
            } else {
                &brushes.core_off
            }
        }
        SwitchState::Overridden => {
            if on {
                &brushes.surface_active
            } else {
                &brushes.toggle_off
            }
        }
        SwitchState::Normal => {
            if on {
                &brushes.toggle_on
            } else {
                &brushes.toggle_off
            }
        }
    };
    unsafe {
        rt.FillRoundedRectangle(&rounded(track_r, 9.5), track_brush);
    }
    let knob_cx = if on {
        track_r.right - 9.5
    } else {
        track_r.left + 9.5
    };
    let knob_cy = track_r.top + 9.5;
    let knob_brush = match switch_state {
        SwitchState::Disabled => &brushes.fg_muted,
        SwitchState::Overridden => &brushes.fg_soft,
        SwitchState::Normal => &brushes.knob,
    };
    unsafe {
        rt.FillEllipse(&ellipse(knob_cx, knob_cy, 6.5, 6.5), knob_brush);
    }
}

#[allow(clippy::too_many_arguments)]
fn draw_edit_view(
    rt: &ID2D1HwndRenderTarget,
    state: &RenderState<'_>,
    brushes: &CachedBrushes,
    formats: &CachedTextFormats,
    hit_zones: &mut Vec<HitZone>,
    buf: &mut Vec<u16>,
    draw_str: impl Fn(&str, &IDWriteTextFormat, RectF, &ID2D1SolidColorBrush, &mut Vec<u16>),
) {
    let lang = state.config.global.language;
    let s = strings(lang);

    // 1. Target combo outer box (`target_edit` child sits inside)
    let combo_r = target_combo_rect();
    unsafe {
        rt.FillRoundedRectangle(&rounded(combo_r, 9.0), &brushes.edit_bg);
        rt.DrawRoundedRectangle(&rounded(combo_r, 9.0), &brushes.border, 1.0, None);
    }
    let drop_r = RectF::new(combo_r.right - 34.0, combo_r.top, combo_r.right, combo_r.bottom);
    if state.hover_action == Some(HitAction::ComboDrop) {
        unsafe {
            rt.FillRoundedRectangle(&rounded(drop_r.inset(3.0, 4.0), 6.0), &brushes.surface_hover);
        }
    }
    draw_chevron_down(
        rt,
        drop_r.left + drop_r.width() * 0.5,
        drop_r.top + drop_r.height() * 0.5,
        if state.hover_action == Some(HitAction::ComboDrop) {
            &brushes.fg
        } else {
            &brushes.fg_muted
        },
    );
    hit_zones.push(HitZone {
        rect: drop_r,
        action: HitAction::ComboDrop,
    });

    // 2. Three preset pill buttons
    let gap = 8.0;
    let pill_w = (CONTENT_WIDTH_DIP - gap * 2.0) / 3.0;
    let pill_y = 156.0;
    for i in 0..3 {
        let pr = RectF::from_xywh(BODY_PAD_X + i as f32 * (pill_w + gap), pill_y, pill_w, 32.0);
        let active = state.config.presets[i].flags == state.draft_flags;
        let hovered = state.hover_action == Some(HitAction::Preset(i));
        let bg_b = if active {
            &brushes.cta_bg
        } else if hovered {
            &brushes.surface_hover
        } else {
            &brushes.surface
        };
        let fg_b = if active {
            &brushes.cta_fg
        } else if hovered {
            &brushes.fg
        } else {
            &brushes.fg_soft
        };
        unsafe {
            rt.FillRoundedRectangle(&rounded(pr, 16.0), bg_b);
        }
        draw_str(
            &state.config.presets[i].name,
            if active {
                &formats.button_sm
            } else {
                &formats.body
            },
            pr.inset(8.0, 0.0),
            fg_b,
            buf,
        );
        hit_zones.push(HitZone {
            rect: pr,
            action: HitAction::Preset(i),
        });
    }

    // 3. Five toggle switches (2 columns)
    let col_gap = 18.0;
    let col_w = (CONTENT_WIDTH_DIP - col_gap) * 0.5;
    let row_pitch = 32.0;
    let sw_y0 = 204.0;
    let f = state.draft_flags;
    let has_ccd1 = state.topology.ccds.len() > 1;
    let custom = f.custom_mask.is_some();

    let switch_state = |hard_disabled: bool| {
        if hard_disabled {
            SwitchState::Disabled
        } else if custom {
            SwitchState::Overridden
        } else {
            SwitchState::Normal
        }
    };

    let switches = [
        (0, 0, s.ccd0, f.ccd0, switch_state(f.only_core0), HitAction::ToggleCcd0),
        (
            1,
            0,
            s.ccd1,
            f.ccd1,
            switch_state(!has_ccd1 || f.only_core0),
            HitAction::ToggleCcd1,
        ),
        (0, 1, s.core0, f.core0, switch_state(f.only_core0), HitAction::ToggleCore0),
        (1, 1, s.smt, f.smt, switch_state(f.only_core0), HitAction::ToggleSmt),
        (0, 2, s.only_core0, f.only_core0, switch_state(false), HitAction::ToggleOnlyCore0),
    ];

    for (col, row, label, on, sw_state, action) in switches {
        let rr = RectF::from_xywh(
            BODY_PAD_X + col as f32 * (col_w + col_gap),
            sw_y0 + row as f32 * row_pitch,
            col_w,
            26.0,
        );
        draw_switch(
            rt,
            rr,
            label,
            on,
            sw_state,
            sw_state != SwitchState::Disabled && state.hover_action == Some(action),
            brushes,
            formats,
            buf,
            &draw_str,
        );
        if sw_state != SwitchState::Disabled {
            hit_zones.push(HitZone { rect: rr, action });
        }
    }

    // Divider
    draw_line(
        rt,
        BODY_PAD_X,
        308.0,
        BODY_PAD_X + CONTENT_WIDTH_DIP,
        308.0,
        &brushes.divider,
        1.0,
    );

    // 4. Priority selector row
    let prio_row_y = 320.0;
    draw_str(
        s.priority,
        &formats.body,
        RectF::from_xywh(BODY_PAD_X, prio_row_y, 130.0, 30.0),
        &brushes.fg_muted,
        buf,
    );
    let prio_btn = RectF::from_xywh(BODY_PAD_X + CONTENT_WIDTH_DIP - 134.0, prio_row_y, 134.0, 30.0);
    let prio_hover = state.hover_action == Some(HitAction::PriorityMenu);
    unsafe {
        rt.FillRoundedRectangle(
            &rounded(prio_btn, 8.0),
            if prio_hover {
                &brushes.surface_hover
            } else {
                &brushes.surface
            },
        );
        rt.DrawRoundedRectangle(&rounded(prio_btn, 8.0), &brushes.border, 1.0, None);
    }
    draw_str(
        priority_label(f.priority, lang),
        &formats.body,
        RectF::new(
            prio_btn.left + 10.0,
            prio_btn.top,
            prio_btn.right - 26.0,
            prio_btn.bottom,
        ),
        &brushes.fg,
        buf,
    );
    draw_chevron_down(
        rt,
        prio_btn.right - 14.0,
        prio_btn.top + 15.0,
        &brushes.fg_muted,
    );
    hit_zones.push(HitZone {
        rect: prio_btn,
        action: HitAction::PriorityMenu,
    });

    // 5. Affinity hex mask row (`mask_edit` sits inside)
    let mask_r = mask_box_rect(ViewKind::Edit);
    draw_str(
        s.mask_label,
        &formats.body,
        RectF::from_xywh(BODY_PAD_X, mask_r.top, 140.0, mask_r.height()),
        &brushes.fg_muted,
        buf,
    );
    unsafe {
        rt.FillRoundedRectangle(&rounded(mask_r, 8.0), &brushes.edit_bg);
        rt.DrawRoundedRectangle(&rounded(mask_r, 8.0), &brushes.border, 1.0, None);
    }

    // 6. Expand Core Matrix link
    let link_r = RectF::from_xywh(BODY_PAD_X, 398.0, CONTENT_WIDTH_DIP, 26.0);
    let link_hover = state.hover_action == Some(HitAction::OpenMatrix);
    let active_mask = state.topology.calculate_mask(&f);
    let selected_threads = active_mask.mask.count_ones();
    let total_threads = state.topology.max_threads_in_group(active_mask.group);
    let link_text = if f.custom_mask.is_some() {
        format!(
            "{} ({} / {})",
            s.custom_cores_prefix, selected_threads, total_threads
        )
    } else {
        format!(
            "{} ({} / {})",
            s.open_matrix_prefix, selected_threads, total_threads
        )
    };
    if link_hover {
        unsafe {
            rt.FillRoundedRectangle(&rounded(link_r, 7.0), &brushes.surface);
        }
    }
    draw_str(
        &link_text,
        &formats.body_medium,
        RectF::new(link_r.left + 2.0, link_r.top, link_r.right - 20.0, link_r.bottom),
        &brushes.link,
        buf,
    );
    draw_chevron_right(rt, link_r.right - 8.0, link_r.top + 13.0, &brushes.link);
    hit_zones.push(HitZone {
        rect: link_r,
        action: HitAction::OpenMatrix,
    });

    // 7. Primary Save & Apply button
    let cta_r = cta_button_rect();
    let cta_hover = state.hover_action == Some(HitAction::SaveRule);
    unsafe {
        rt.FillRoundedRectangle(&rounded(cta_r, 10.0), &brushes.cta_bg);
        if cta_hover {
            rt.DrawRoundedRectangle(&rounded(cta_r, 10.0), &brushes.fg_muted, 1.0, None);
        }
    }
    draw_str(s.save_and_apply, &formats.button, cta_r, &brushes.cta_fg, buf);
    hit_zones.push(HitZone {
        rect: cta_r,
        action: HitAction::SaveRule,
    });
}

#[allow(clippy::too_many_arguments)]
fn draw_rules_view(
    rt: &ID2D1HwndRenderTarget,
    state: &RenderState<'_>,
    brushes: &CachedBrushes,
    formats: &CachedTextFormats,
    hit_zones: &mut Vec<HitZone>,
    buf: &mut Vec<u16>,
    draw_str: impl Fn(&str, &IDWriteTextFormat, RectF, &ID2D1SolidColorBrush, &mut Vec<u16>),
) -> f32 {
    let lang = state.config.global.language;
    let s = strings(lang);

    // 1. Search box (`search_edit` child sits inside)
    let search_r = search_box_rect();
    unsafe {
        rt.FillRoundedRectangle(&rounded(search_r, 9.0), &brushes.edit_bg);
        rt.DrawRoundedRectangle(&rounded(search_r, 9.0), &brushes.border, 1.0, None);
    }
    draw_search_icon(rt, search_r.left + 17.0, search_r.top + 18.0, &brushes.fg_muted);

    // 2. Scrollable rules list
    let vp = rules_viewport_rect();
    let filtered = filter_rules(&state.config.rules, state.search_query);
    let content_h = if filtered.is_empty() {
        0.0
    } else {
        filtered.len() as f32 * (RULE_ROW_H + RULE_ROW_GAP) - RULE_ROW_GAP
    };
    let scroll_y = scroll_offset_clamp(state.scroll_rules, content_h, vp.height());

    unsafe {
        rt.PushAxisAlignedClip(&vp.to_d2d(), D2D1_ANTIALIAS_MODE_ALIASED);
    }

    if filtered.is_empty() {
        draw_str(s.empty_rules, &formats.empty, vp, &brushes.fg_faint, buf);
    } else {
        let mut y = vp.top - scroll_y;
        for (rule_idx, rule) in &filtered {
            let row_r = RectF::from_xywh(vp.left, y, vp.width() - 6.0, RULE_ROW_H);
            if row_r.bottom >= vp.top && row_r.top <= vp.bottom {
                let selected = state
                    .selected_rule
                    .is_some_and(|sel| sel.eq_ignore_ascii_case(&rule.name));
                let hovered = state.hover_action == Some(HitAction::RuleRow(*rule_idx));
                if selected {
                    unsafe {
                        rt.FillRoundedRectangle(&rounded(row_r, 9.0), &brushes.surface_active);
                    }
                } else if hovered {
                    unsafe {
                        rt.FillRoundedRectangle(&rounded(row_r, 9.0), &brushes.surface_hover);
                    }
                }

                let pids = state
                    .snapshot
                    .active_pid_counts
                    .get(&rule.name.to_lowercase())
                    .copied()
                    .unwrap_or(0);
                let run_w = 60.0;
                let summary = summarize_rule(&rule.flags, state.topology, lang);
                let tag_w = (approx_text_width(&summary, 10.5) + 18.0).clamp(48.0, 136.0);

                let run_r = RectF::new(row_r.right - run_w - 6.0, row_r.top, row_r.right - 8.0, row_r.bottom);
                let tag_r = RectF::from_xywh(
                    run_r.left - 8.0 - tag_w,
                    row_r.top + 8.0,
                    tag_w,
                    22.0,
                );
                let name_r = RectF::new(row_r.left + 10.0, row_r.top, tag_r.left - 8.0, row_r.bottom);

                draw_str(&rule.name, &formats.body_medium, name_r, &brushes.fg, buf);

                unsafe {
                    rt.FillRoundedRectangle(&rounded(tag_r, 11.0), &brushes.surface);
                }
                draw_str(
                    &summary,
                    &formats.capsule,
                    tag_r.inset(6.0, 0.0),
                    &brushes.fg_muted,
                    buf,
                );

                let dot_brush = if pids > 0 {
                    &brushes.toggle_on
                } else {
                    &brushes.fg_faint
                };
                unsafe {
                    rt.FillEllipse(&ellipse(run_r.left + 4.0, row_r.top + RULE_ROW_H * 0.5, 3.0, 3.0), dot_brush);
                }
                let run_label = if pids > 0 {
                    format!("{pids} {}", s.pid_unit)
                } else {
                    "—".to_string()
                };
                draw_str(
                    &run_label,
                    &formats.small_right,
                    RectF::new(run_r.left + 9.0, run_r.top, run_r.right, run_r.bottom),
                    &brushes.fg_muted,
                    buf,
                );

                if let Some(hit_r) = clip_hit_rect(row_r, vp) {
                    hit_zones.push(HitZone {
                        rect: hit_r,
                        action: HitAction::RuleRow(*rule_idx),
                    });
                }
            }
            y += RULE_ROW_H + RULE_ROW_GAP;
        }
    }

    draw_scrollbar(rt, vp, content_h, scroll_y, brushes);

    unsafe {
        rt.PopAxisAlignedClip();
    }

    // 3. Bottom divider + 4 action buttons
    draw_line(
        rt,
        BODY_PAD_X,
        428.0,
        BODY_PAD_X + CONTENT_WIDTH_DIP,
        428.0,
        &brushes.divider,
        1.0,
    );

    let has_selection = state
        .selected_rule
        .is_some_and(|sel| filtered.iter().any(|(_, r)| r.name.eq_ignore_ascii_case(sel)));
    let gap = 6.0;
    let w_new = 73.0;
    let w_import = 73.0;
    let w_del = 73.0;
    let w_reset = CONTENT_WIDTH_DIP - w_new - w_import - w_del - gap * 3.0;
    let btn_y = 438.0;
    let btn_h = 36.0;

    let r_new = RectF::from_xywh(BODY_PAD_X, btn_y, w_new, btn_h);
    let r_import = RectF::from_xywh(r_new.right + gap, btn_y, w_import, btn_h);
    let r_del = RectF::from_xywh(r_import.right + gap, btn_y, w_del, btn_h);
    let r_reset = RectF::from_xywh(r_del.right + gap, btn_y, w_reset, btn_h);

    let draw_btn = |r: RectF, label: &str, bg: &ID2D1SolidColorBrush, fg: &ID2D1SolidColorBrush, border: bool, buf: &mut Vec<u16>| {
        unsafe {
            rt.FillRoundedRectangle(&rounded(r, 9.0), bg);
            if border {
                rt.DrawRoundedRectangle(&rounded(r, 9.0), &brushes.border, 1.0, None);
            }
        }
        draw_str(label, &formats.button_sm, r, fg, buf);
    };

    draw_btn(
        r_new,
        s.new_rule,
        if state.hover_action == Some(HitAction::RuleNew) {
            &brushes.surface_hover
        } else {
            &brushes.surface
        },
        &brushes.fg_soft,
        true,
        buf,
    );
    hit_zones.push(HitZone {
        rect: r_new,
        action: HitAction::RuleNew,
    });

    draw_btn(
        r_import,
        s.import_rules,
        if state.hover_action == Some(HitAction::RuleImport) {
            &brushes.surface_hover
        } else {
            &brushes.surface
        },
        &brushes.fg_soft,
        true,
        buf,
    );
    hit_zones.push(HitZone {
        rect: r_import,
        action: HitAction::RuleImport,
    });

    let del_bg = if has_selection {
        &brushes.danger_bg
    } else {
        &brushes.surface
    };
    let del_fg = if has_selection {
        &brushes.danger
    } else {
        &brushes.fg_faint
    };
    draw_btn(r_del, s.delete_rule, del_bg, del_fg, !has_selection, buf);
    if has_selection {
        hit_zones.push(HitZone {
            rect: r_del,
            action: HitAction::RuleDelete,
        });
    }

    draw_btn(
        r_reset,
        s.reset_all,
        if state.hover_action == Some(HitAction::RuleResetAll) {
            &brushes.surface_hover
        } else {
            &brushes.surface
        },
        &brushes.fg_soft,
        true,
        buf,
    );
    hit_zones.push(HitZone {
        rect: r_reset,
        action: HitAction::RuleResetAll,
    });

    content_h
}

fn ccd_range_label(topology: &Topology, ccd_idx: usize) -> String {
    let ccd = &topology.ccds[ccd_idx];
    let indices: Vec<u8> = ccd
        .slots
        .iter()
        .map(|&si| topology.slots[si].index)
        .collect();
    let count = indices.len();
    let range = if let (Some(&first), Some(&last)) = (indices.first(), indices.last()) {
        if last as usize - first as usize + 1 == count {
            format!("T{first}–T{last}")
        } else {
            format!("{count}T")
        }
    } else {
        "0T".to_string()
    };
    if topology.is_single_group() {
        format!("CCD{} · L3 #{} ({range})", ccd.id, ccd.id)
    } else {
        format!("G{} · CCD{} · L3 #{} ({range})", ccd.group, ccd.id, ccd.id)
    }
}

#[allow(clippy::too_many_arguments)]
fn draw_matrix_view(
    rt: &ID2D1HwndRenderTarget,
    state: &RenderState<'_>,
    brushes: &CachedBrushes,
    formats: &CachedTextFormats,
    hit_zones: &mut Vec<HitZone>,
    buf: &mut Vec<u16>,
    draw_str: impl Fn(&str, &IDWriteTextFormat, RectF, &ID2D1SolidColorBrush, &mut Vec<u16>),
) -> f32 {
    let lang = state.config.global.language;
    let s = strings(lang);

    let on_count = state.matrix_draft_mask.mask.count_ones();
    let total_in_group = state
        .topology
        .max_threads_in_group(state.matrix_draft_mask.group);
    let hint = s
        .matrix_hint_selected
        .replace("{on}", &on_count.to_string())
        .replace("{total}", &total_in_group.to_string());
    draw_str(
        &hint,
        &formats.small,
        RectF::from_xywh(BODY_PAD_X, 58.0, CONTENT_WIDTH_DIP, 18.0),
        &brushes.fg_muted,
        buf,
    );

    let vp = matrix_viewport_rect();
    let card_w = vp.width() - 6.0;
    let cols = 8usize;
    let pad_x = 12.0;
    let pad_y = 10.0;
    let head_h = 20.0;
    let head_gap = 8.0;
    let tile_w = (card_w - pad_x * 2.0 - CORE_TILE_GAP * (cols as f32 - 1.0)) / cols as f32;

    let mut content_h = 0.0f32;
    for (idx, ccd) in state.topology.ccds.iter().enumerate() {
        let rows = ccd.slots.len().div_ceil(cols).max(1);
        let grid_h = rows as f32 * CORE_TILE_H + (rows.saturating_sub(1) as f32) * CORE_TILE_GAP;
        content_h += pad_y * 2.0 + head_h + head_gap + grid_h;
        if idx + 1 < state.topology.ccds.len() {
            content_h += CCD_CARD_GAP;
        }
    }

    let scroll_y = scroll_offset_clamp(state.scroll_matrix, content_h, vp.height());

    unsafe {
        rt.PushAxisAlignedClip(&vp.to_d2d(), D2D1_ANTIALIAS_MODE_ALIASED);
    }

    let mut y = vp.top - scroll_y;
    for (ccd_idx, ccd) in state.topology.ccds.iter().enumerate() {
        let rows = ccd.slots.len().div_ceil(cols).max(1);
        let grid_h = rows as f32 * CORE_TILE_H + (rows.saturating_sub(1) as f32) * CORE_TILE_GAP;
        let card_h = pad_y * 2.0 + head_h + head_gap + grid_h;
        let card_r = RectF::from_xywh(vp.left, y, card_w, card_h);

        if card_r.bottom >= vp.top && card_r.top <= vp.bottom {
            unsafe {
                rt.FillRoundedRectangle(&rounded(card_r, 11.0), &brushes.surface);
                rt.DrawRoundedRectangle(&rounded(card_r, 11.0), &brushes.border, 1.0, None);
            }

            let title = ccd_range_label(state.topology, ccd_idx);
            let clear_r = RectF::from_xywh(card_r.right - pad_x - 36.0, card_r.top + pad_y, 36.0, head_h);
            let all_r = RectF::from_xywh(clear_r.left - 42.0, card_r.top + pad_y, 36.0, head_h);
            let title_r = RectF::new(card_r.left + pad_x, card_r.top + pad_y, all_r.left - 6.0, card_r.top + pad_y + head_h);

            draw_str(&title, &formats.body_semibold, title_r, &brushes.fg, buf);
            draw_str(
                s.select_all,
                &formats.small_right,
                all_r,
                if state.hover_action == Some(HitAction::MatrixCcdAll(ccd_idx)) {
                    &brushes.fg
                } else {
                    &brushes.fg_muted
                },
                buf,
            );
            draw_str(
                s.clear_all,
                &formats.small_right,
                clear_r,
                if state.hover_action == Some(HitAction::MatrixCcdNone(ccd_idx)) {
                    &brushes.fg
                } else {
                    &brushes.fg_muted
                },
                buf,
            );
            if let Some(hr) = clip_hit_rect(all_r, vp) {
                hit_zones.push(HitZone {
                    rect: hr,
                    action: HitAction::MatrixCcdAll(ccd_idx),
                });
            }
            if let Some(hr) = clip_hit_rect(clear_r, vp) {
                hit_zones.push(HitZone {
                    rect: hr,
                    action: HitAction::MatrixCcdNone(ccd_idx),
                });
            }

            let grid_y0 = card_r.top + pad_y + head_h + head_gap;
            for (pos, &slot_idx) in ccd.slots.iter().enumerate() {
                let slot = &state.topology.slots[slot_idx];
                let r = pos / cols;
                let c = pos % cols;
                let tr = RectF::from_xywh(
                    card_r.left + pad_x + c as f32 * (tile_w + CORE_TILE_GAP),
                    grid_y0 + r as f32 * (CORE_TILE_H + CORE_TILE_GAP),
                    tile_w,
                    CORE_TILE_H,
                );
                let is_on = slot.index < 64
                    && state.matrix_draft_mask.group == slot.group
                    && (state.matrix_draft_mask.mask & (1u64 << slot.index)) != 0;
                let is_c0 = slot.group == 0 && slot.index == 0;
                let hovered = state.hover_action == Some(HitAction::MatrixCore(slot_idx));

                let tile_bg = if is_on {
                    &brushes.core_on
                } else if hovered {
                    &brushes.surface_hover
                } else {
                    &brushes.core_off
                };
                unsafe {
                    rt.FillRoundedRectangle(&rounded(tr, 6.0), tile_bg);
                    if is_c0 {
                        rt.DrawRoundedRectangle(&rounded(tr, 6.0), &brushes.core_c0_ring, 1.25, None);
                    } else if hovered && !is_on {
                        rt.DrawRoundedRectangle(&rounded(tr, 6.0), &brushes.border, 1.0, None);
                    }
                }
                let num_text = slot.index.to_string();
                draw_str(
                    &num_text,
                    if is_on {
                        &formats.core_num_bold
                    } else {
                        &formats.core_num
                    },
                    tr,
                    if is_on {
                        &brushes.core_on_fg
                    } else {
                        &brushes.fg_muted
                    },
                    buf,
                );

                if let Some(hr) = clip_hit_rect(tr, vp) {
                    hit_zones.push(HitZone {
                        rect: hr,
                        action: HitAction::MatrixCore(slot_idx),
                    });
                }
            }
        }

        y += card_h + CCD_CARD_GAP;
    }

    draw_scrollbar(rt, vp, content_h, scroll_y, brushes);

    unsafe {
        rt.PopAxisAlignedClip();
    }

    // Bottom divider + editable mask box + Apply CTA
    draw_line(
        rt,
        BODY_PAD_X,
        382.0,
        BODY_PAD_X + CONTENT_WIDTH_DIP,
        382.0,
        &brushes.divider,
        1.0,
    );

    let mask_r = mask_box_rect(ViewKind::Matrix);
    draw_str(
        s.mask_editable,
        &formats.body,
        RectF::from_xywh(BODY_PAD_X, mask_r.top, 180.0, mask_r.height()),
        &brushes.fg_muted,
        buf,
    );
    unsafe {
        rt.FillRoundedRectangle(&rounded(mask_r, 8.0), &brushes.edit_bg);
        rt.DrawRoundedRectangle(&rounded(mask_r, 8.0), &brushes.border, 1.0, None);
    }

    let cta_r = cta_button_rect();
    let cta_hover = state.hover_action == Some(HitAction::MatrixApply);
    unsafe {
        rt.FillRoundedRectangle(&rounded(cta_r, 10.0), &brushes.cta_bg);
        if cta_hover {
            rt.DrawRoundedRectangle(&rounded(cta_r, 10.0), &brushes.fg_muted, 1.0, None);
        }
    }
    draw_str(s.apply_mask, &formats.button, cta_r, &brushes.cta_fg, buf);
    hit_zones.push(HitZone {
        rect: cta_r,
        action: HitAction::MatrixApply,
    });

    content_h
}

fn draw_scrollbar(
    rt: &ID2D1HwndRenderTarget,
    vp: RectF,
    content_h: f32,
    scroll_y: f32,
    brushes: &CachedBrushes,
) {
    let vp_h = vp.height();
    if content_h <= vp_h + 1.0 {
        return;
    }
    let ratio = (vp_h / content_h).clamp(0.12, 1.0);
    let thumb_h = (vp_h * ratio).max(24.0);
    let max_scroll = content_h - vp_h;
    let frac = (scroll_y / max_scroll).clamp(0.0, 1.0);
    let thumb_y = vp.top + (vp_h - thumb_h) * frac;
    let thumb_r = RectF::from_xywh(vp.right - 3.5, thumb_y, 3.5, thumb_h);
    unsafe {
        rt.FillRoundedRectangle(&rounded(thumb_r, 1.75), &brushes.scrollbar_thumb);
    }
}
