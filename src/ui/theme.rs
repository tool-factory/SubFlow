use crate::config::ThemeMode;
use egui::{
    Color32, Context, CornerRadius, FontDefinitions, FontFamily, FontId, Id, Margin, Shadow,
    Stroke, TextStyle, Ui, Visuals, vec2,
};

/// Complete semantic color palette for a SubFlow visual theme.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct ThemePalette {
    pub is_dark: bool,

    pub bg_base: Color32,
    pub bg_terminal: Color32,
    pub bg_sidebar: Color32,
    pub bg_elevated: Color32,
    pub bg_hover: Color32,
    pub bg_selected: Color32,
    pub bg_scrim: Color32,

    pub border_subtle: Color32,
    pub border_strong: Color32,

    pub text_primary: Color32,
    pub text_body: Color32,
    pub text_secondary: Color32,
    pub text_muted: Color32,

    pub accent: Color32,
    pub accent_hover: Color32,
    pub accent_bg: Color32,
    pub accent_border: Color32,
    pub accent_text: Color32,

    pub green_fg: Color32,
    pub green_gutter: Color32,
    pub green_bg: Color32,
    pub green_diff_bg: Color32,

    pub red_fg: Color32,
    pub red_gutter: Color32,
    pub red_bg: Color32,
    pub red_hover_bg: Color32,
    pub red_border: Color32,
    pub red_diff_bg: Color32,

    pub amber_fg: Color32,
    pub amber_bg: Color32,

    pub violet_fg: Color32,
    pub violet_bg: Color32,

    pub cyan_fg: Color32,
    pub cyan_bg: Color32,
    pub cyan_diff_bg: Color32,

    pub syn_keyword: Color32,
    pub syn_type: Color32,
    pub syn_string: Color32,
    pub syn_number: Color32,
    pub syn_comment: Color32,
    pub syn_attr: Color32,

    pub search_match_bg: Color32,
    pub search_match_fg: Color32,
}

// ── Linear / Zed-inspired Obsidian Dark Palette ───────────────────────────────
pub const OBSIDIAN_DARK: ThemePalette = ThemePalette {
    is_dark: true,

    bg_base: Color32::from_rgb(11, 13, 17), // #0B0D11 main canvas
    bg_terminal: Color32::from_rgb(8, 10, 14), // #080A0E log & diff surface
    bg_sidebar: Color32::from_rgb(15, 18, 24), // #0F1218 sidebar & topbar
    bg_elevated: Color32::from_rgb(21, 25, 34), // #151922 inputs & cards
    bg_hover: Color32::from_rgb(28, 34, 46), // #1C222E hover surface
    bg_selected: Color32::from_rgb(30, 38, 54), // #1E2636 focused row
    bg_scrim: Color32::from_black_alpha(145), // modal backdrop scrim

    border_subtle: Color32::from_rgb(30, 35, 46), // #1E232E 1px hairline
    border_strong: Color32::from_rgb(46, 54, 70), // #2E3646 active border

    text_primary: Color32::from_rgb(230, 234, 242), // #E6EAF2
    text_body: Color32::from_rgb(206, 212, 224),    // #CED4E0 calm list text
    text_secondary: Color32::from_rgb(139, 148, 166), // #8B94A6
    text_muted: Color32::from_rgb(133, 143, 163),   // #858FA3 (4.68:1+ on bg_selected)

    accent: Color32::from_rgb(59, 91, 219), // #3B5BDB crisp indigo (6.14:1 vs white)
    accent_hover: Color32::from_rgb(70, 102, 229), // #4666E5 (4.75:1 vs white)
    accent_bg: Color32::from_rgba_premultiplied(32, 44, 78, 255),
    accent_border: Color32::from_rgba_premultiplied(64, 86, 152, 255),
    accent_text: Color32::from_rgb(255, 255, 255),

    green_fg: Color32::from_rgb(74, 222, 128),
    green_gutter: Color32::from_rgb(52, 168, 96),
    green_bg: Color32::from_rgba_premultiplied(14, 42, 26, 210),
    green_diff_bg: Color32::from_rgba_premultiplied(14, 38, 22, 180),

    red_fg: Color32::from_rgb(248, 113, 113),
    red_gutter: Color32::from_rgb(204, 84, 84),
    red_bg: Color32::from_rgba_premultiplied(48, 20, 22, 210),
    red_hover_bg: Color32::from_rgba_premultiplied(72, 26, 30, 230),
    red_border: Color32::from_rgba_premultiplied(92, 42, 46, 255),
    red_diff_bg: Color32::from_rgba_premultiplied(44, 16, 18, 180),

    amber_fg: Color32::from_rgb(251, 191, 36),
    amber_bg: Color32::from_rgba_premultiplied(48, 36, 12, 210),

    violet_fg: Color32::from_rgb(192, 132, 252),
    violet_bg: Color32::from_rgba_premultiplied(40, 24, 56, 210),

    cyan_fg: Color32::from_rgb(56, 189, 248),
    cyan_bg: Color32::from_rgba_premultiplied(14, 38, 52, 210),
    cyan_diff_bg: Color32::from_rgba_premultiplied(14, 34, 48, 190),

    syn_keyword: Color32::from_rgb(198, 146, 255),
    syn_type: Color32::from_rgb(94, 214, 248),
    syn_string: Color32::from_rgb(134, 232, 162),
    syn_number: Color32::from_rgb(252, 184, 114),
    syn_comment: Color32::from_rgb(112, 124, 148),
    syn_attr: Color32::from_rgb(248, 196, 98),

    search_match_bg: Color32::from_rgba_unmultiplied_const(251, 191, 36, 92),
    search_match_fg: Color32::from_rgb(255, 248, 220),
};

// ── Crisp Light Slate Palette (Linear / GitHub Light inspired, WCAG AA) ──────
pub const CRISP_LIGHT: ThemePalette = ThemePalette {
    is_dark: false,

    bg_base: Color32::from_rgb(248, 250, 252), // #F8FAFC main canvas
    bg_terminal: Color32::from_rgb(255, 255, 255), // #FFFFFF diff & code surface
    bg_sidebar: Color32::from_rgb(241, 245, 249), // #F1F5F9 sidebar & topbar
    bg_elevated: Color32::from_rgb(255, 255, 255), // #FFFFFF inputs & cards
    bg_hover: Color32::from_rgb(226, 232, 240), // #E2E8F0 hover surface
    bg_selected: Color32::from_rgb(219, 234, 254), // #DBEAFE focused row
    bg_scrim: Color32::from_black_alpha(95),

    border_subtle: Color32::from_rgb(226, 232, 240), // #E2E8F0
    border_strong: Color32::from_rgb(148, 163, 184), // #94A3B8

    text_primary: Color32::from_rgb(15, 23, 42), // #0F172A
    text_body: Color32::from_rgb(30, 41, 59),    // #1E293B
    text_secondary: Color32::from_rgb(71, 85, 105), // #475569
    text_muted: Color32::from_rgb(82, 96, 117),  // #526075 (5.29:1+ on bg_selected)

    accent: Color32::from_rgb(59, 91, 219), // #3B5BDB crisp indigo
    accent_hover: Color32::from_rgb(47, 75, 196),
    accent_bg: Color32::from_rgb(224, 231, 255),
    accent_border: Color32::from_rgb(129, 140, 248),
    accent_text: Color32::from_rgb(255, 255, 255),

    green_fg: Color32::from_rgb(21, 128, 61),
    green_gutter: Color32::from_rgb(34, 197, 94),
    green_bg: Color32::from_rgb(220, 252, 231),
    green_diff_bg: Color32::from_rgb(230, 252, 236),

    red_fg: Color32::from_rgb(185, 28, 28),
    red_gutter: Color32::from_rgb(239, 68, 68),
    red_bg: Color32::from_rgb(254, 226, 226),
    red_hover_bg: Color32::from_rgb(254, 202, 202),
    red_border: Color32::from_rgb(248, 113, 113),
    red_diff_bg: Color32::from_rgb(255, 235, 236),

    amber_fg: Color32::from_rgb(161, 98, 7),
    amber_bg: Color32::from_rgb(254, 243, 199),

    violet_fg: Color32::from_rgb(126, 34, 206),
    violet_bg: Color32::from_rgb(243, 232, 255),

    cyan_fg: Color32::from_rgb(3, 105, 161),
    cyan_bg: Color32::from_rgb(224, 242, 254),
    cyan_diff_bg: Color32::from_rgb(232, 245, 255),

    syn_keyword: Color32::from_rgb(124, 58, 237),
    syn_type: Color32::from_rgb(3, 105, 161),
    syn_string: Color32::from_rgb(21, 128, 61),
    syn_number: Color32::from_rgb(180, 83, 9),
    syn_comment: Color32::from_rgb(100, 116, 139),
    syn_attr: Color32::from_rgb(161, 98, 7),

    search_match_bg: Color32::from_rgb(254, 240, 138),
    search_match_fg: Color32::from_rgb(15, 23, 42),
};

// ── High Contrast Accessibility Dark Palette ──────────────────────────────────
pub const HIGH_CONTRAST: ThemePalette = ThemePalette {
    is_dark: true,

    bg_base: Color32::from_rgb(0, 0, 0),
    bg_terminal: Color32::from_rgb(4, 4, 6),
    bg_sidebar: Color32::from_rgb(8, 10, 14),
    bg_elevated: Color32::from_rgb(16, 18, 24),
    bg_hover: Color32::from_rgb(34, 40, 56),
    bg_selected: Color32::from_rgb(36, 52, 86),
    bg_scrim: Color32::from_black_alpha(180),

    border_subtle: Color32::from_rgb(94, 106, 128),
    border_strong: Color32::from_rgb(168, 184, 212),

    text_primary: Color32::from_rgb(255, 255, 255),
    text_body: Color32::from_rgb(240, 244, 252),
    text_secondary: Color32::from_rgb(198, 208, 224),
    text_muted: Color32::from_rgb(156, 168, 190),

    accent: Color32::from_rgb(138, 174, 255),
    accent_hover: Color32::from_rgb(168, 196, 255),
    accent_bg: Color32::from_rgb(28, 48, 96),
    accent_border: Color32::from_rgb(138, 174, 255),
    accent_text: Color32::from_rgb(0, 0, 0),

    green_fg: Color32::from_rgb(110, 255, 156),
    green_gutter: Color32::from_rgb(74, 238, 130),
    green_bg: Color32::from_rgb(12, 56, 28),
    green_diff_bg: Color32::from_rgb(12, 48, 24),

    red_fg: Color32::from_rgb(255, 136, 136),
    red_gutter: Color32::from_rgb(255, 96, 96),
    red_bg: Color32::from_rgb(76, 18, 22),
    red_hover_bg: Color32::from_rgb(104, 24, 30),
    red_border: Color32::from_rgb(255, 136, 136),
    red_diff_bg: Color32::from_rgb(66, 16, 20),

    amber_fg: Color32::from_rgb(255, 216, 84),
    amber_bg: Color32::from_rgb(68, 48, 8),

    violet_fg: Color32::from_rgb(218, 166, 255),
    violet_bg: Color32::from_rgb(56, 28, 82),

    cyan_fg: Color32::from_rgb(108, 224, 255),
    cyan_bg: Color32::from_rgb(12, 52, 74),
    cyan_diff_bg: Color32::from_rgb(12, 46, 66),

    syn_keyword: Color32::from_rgb(226, 178, 255),
    syn_type: Color32::from_rgb(118, 234, 255),
    syn_string: Color32::from_rgb(138, 255, 174),
    syn_number: Color32::from_rgb(255, 206, 118),
    syn_comment: Color32::from_rgb(164, 178, 202),
    syn_attr: Color32::from_rgb(255, 228, 114),

    search_match_bg: Color32::from_rgb(255, 216, 84),
    search_match_fg: Color32::from_rgb(0, 0, 0),
};

// ── Theme-Invariant Layout, Spacing & Corner Radius Tokens ────────────────────
pub const RADIUS_SM: u8 = 6;
pub const RADIUS_MD: u8 = 8;
pub const RADIUS_LG: u8 = 10;
pub const RADIUS_PILL: u8 = 10;

pub const SPACE_XS: f32 = 4.0;
pub const SPACE_SM: f32 = 8.0;
pub const SPACE_MD: f32 = 12.0;
pub const SPACE_LG: f32 = 16.0;

fn theme_mode_id() -> Id {
    Id::unique("subflow_theme_mode")
}

/// Return the static color palette for a given `ThemeMode`.
pub fn palette_for(mode: ThemeMode) -> &'static ThemePalette {
    match mode {
        ThemeMode::ObsidianDark => &OBSIDIAN_DARK,
        ThemeMode::CrispLight => &CRISP_LIGHT,
        ThemeMode::HighContrast => &HIGH_CONTRAST,
    }
}

/// Read the active `ThemeMode` stored in `ctx.data` (isolated per `egui::Context`).
pub fn active_mode(ctx: &Context) -> ThemeMode {
    ctx.data(|d| {
        d.get_temp::<ThemeMode>(theme_mode_id())
            .unwrap_or(ThemeMode::ObsidianDark)
    })
}

/// Read the active `ThemePalette` for `ctx` (zero locking, safe under parallel tests).
pub fn palette(ctx: &Context) -> &'static ThemePalette {
    palette_for(active_mode(ctx))
}

/// Convenience helper for reading the active `ThemePalette` inside any `Ui` builder.
pub fn of(ui: &Ui) -> &'static ThemePalette {
    palette(ui.ctx())
}

/// Load crisp native Windows system fonts (`Segoe UI Variable` + `Cascadia Mono`) if available.
pub fn install_fonts(ctx: &Context) {
    #[cfg(windows)]
    let fonts = {
        use egui::FontData;
        use std::sync::Arc;

        let mut fonts = FontDefinitions::default();
        let ui_candidates = [
            r"C:\Windows\Fonts\SegUIVar.ttf",
            r"C:\Windows\Fonts\segoeui.ttf",
        ];
        for path in ui_candidates {
            if let Ok(bytes) = std::fs::read(path) {
                fonts
                    .font_data
                    .insert("system_ui".into(), Arc::new(FontData::from_owned(bytes)));
                fonts
                    .families
                    .entry(FontFamily::Proportional)
                    .or_default()
                    .insert(0, "system_ui".into());
                break;
            }
        }

        let mono_candidates = [
            r"C:\Windows\Fonts\CascadiaMono.ttf",
            r"C:\Windows\Fonts\CascadiaCode.ttf",
            r"C:\Windows\Fonts\consola.ttf",
        ];
        for path in mono_candidates {
            if let Ok(bytes) = std::fs::read(path) {
                fonts
                    .font_data
                    .insert("system_mono".into(), Arc::new(FontData::from_owned(bytes)));
                fonts
                    .families
                    .entry(FontFamily::Monospace)
                    .or_default()
                    .insert(0, "system_mono".into());
                break;
            }
        }
        fonts
    };

    #[cfg(not(windows))]
    let fonts = FontDefinitions::default();

    ctx.set_fonts(fonts);
}

/// Apply the selected `ThemeMode` and `ui_zoom` factor (`0.8..=1.6`) to `ctx`.
pub fn apply_theme(ctx: &Context, mode: ThemeMode, zoom: f32) {
    ctx.data_mut(|d| {
        d.insert_temp(theme_mode_id(), mode);
    });
    let clamped_zoom = if zoom.is_finite() {
        zoom.clamp(0.8, 1.6)
    } else {
        1.0
    };
    ctx.set_zoom_factor(clamped_zoom);

    let p = palette_for(mode);
    let egui_theme = if p.is_dark {
        egui::Theme::Dark
    } else {
        egui::Theme::Light
    };
    ctx.set_theme(egui_theme);
    let mut style = (*ctx.style_of(egui_theme)).clone();

    // Refined typography scale
    style.text_styles = [
        (
            TextStyle::Small,
            FontId::new(11.5, FontFamily::Proportional),
        ),
        (TextStyle::Body, FontId::new(13.0, FontFamily::Proportional)),
        (
            TextStyle::Button,
            FontId::new(12.5, FontFamily::Proportional),
        ),
        (
            TextStyle::Monospace,
            FontId::new(12.5, FontFamily::Monospace),
        ),
        (
            TextStyle::Heading,
            FontId::new(16.5, FontFamily::Proportional),
        ),
    ]
    .into();

    // Generous, breathable spacing
    style.spacing.item_spacing = vec2(8.0, 6.0);
    style.spacing.button_padding = vec2(10.0, 5.0);
    style.spacing.menu_margin = Margin::same(8);
    style.spacing.window_margin = Margin::same(16);
    style.spacing.indent = 16.0;
    style.spacing.interact_size = vec2(32.0, 26.0);
    style.spacing.combo_height = 240.0;
    style.spacing.scroll = egui::style::ScrollStyle::thin();
    style.interaction.tooltip_delay = 0.35;

    let mut v = if p.is_dark {
        Visuals::dark()
    } else {
        Visuals::light()
    };
    v.override_text_color = Some(p.text_primary);
    v.hyperlink_color = p.accent;
    v.faint_bg_color = p.bg_elevated;
    v.extreme_bg_color = p.bg_terminal;
    v.code_bg_color = p.bg_elevated;
    v.panel_fill = p.bg_base;
    v.window_fill = p.bg_sidebar;
    v.window_stroke = Stroke::new(1.0, p.border_strong);
    v.window_corner_radius = CornerRadius::same(10);
    v.menu_corner_radius = CornerRadius::same(8);
    let shadow_alpha = if p.is_dark { 150 } else { 42 };
    let popup_alpha = if p.is_dark { 130 } else { 32 };
    v.window_shadow = Shadow {
        offset: [0, 10],
        blur: 28,
        spread: 0,
        color: Color32::from_black_alpha(shadow_alpha),
    };
    v.popup_shadow = Shadow {
        offset: [0, 6],
        blur: 18,
        spread: 0,
        color: Color32::from_black_alpha(popup_alpha),
    };

    v.selection.bg_fill = p.accent_bg;
    v.selection.stroke = Stroke::new(1.0, p.accent);

    // Non-interactive (dividers, frames, labels)
    v.widgets.noninteractive.bg_fill = p.bg_sidebar;
    v.widgets.noninteractive.weak_bg_fill = p.bg_sidebar;
    v.widgets.noninteractive.bg_stroke = Stroke::new(1.0, p.border_subtle);
    v.widgets.noninteractive.fg_stroke = Stroke::new(1.0, p.text_secondary);
    v.widgets.noninteractive.corner_radius = CornerRadius::same(6);

    // Inactive buttons / controls
    v.widgets.inactive.bg_fill = p.bg_elevated;
    v.widgets.inactive.weak_bg_fill = Color32::TRANSPARENT;
    v.widgets.inactive.bg_stroke = Stroke::new(1.0, p.border_subtle);
    v.widgets.inactive.fg_stroke = Stroke::new(1.0, p.text_primary);
    v.widgets.inactive.corner_radius = CornerRadius::same(6);

    // Hovered controls
    v.widgets.hovered.bg_fill = p.bg_hover;
    v.widgets.hovered.weak_bg_fill = p.bg_hover;
    v.widgets.hovered.bg_stroke = Stroke::new(1.0, p.border_strong);
    v.widgets.hovered.fg_stroke = Stroke::new(1.0, p.text_primary);
    v.widgets.hovered.corner_radius = CornerRadius::same(6);
    v.widgets.hovered.expansion = 0.0;

    // Active / pressed controls
    v.widgets.active.bg_fill = p.bg_selected;
    v.widgets.active.weak_bg_fill = p.bg_selected;
    v.widgets.active.bg_stroke = Stroke::new(1.0, p.accent);
    v.widgets.active.fg_stroke = Stroke::new(1.0, p.text_primary);
    v.widgets.active.corner_radius = CornerRadius::same(6);
    v.widgets.active.expansion = 0.0;

    // Open dropdowns
    v.widgets.open.bg_fill = p.bg_hover;
    v.widgets.open.weak_bg_fill = p.bg_hover;
    v.widgets.open.bg_stroke = Stroke::new(1.0, p.accent);
    v.widgets.open.fg_stroke = Stroke::new(1.0, p.text_primary);
    v.widgets.open.corner_radius = CornerRadius::same(6);

    style.visuals = v;
    ctx.set_style_of(egui_theme, style);
}

/// Apply the default Obsidian Dark theme (backward-compatible helper).
pub fn apply_obsidian_theme(ctx: &Context) {
    apply_theme(ctx, ThemeMode::ObsidianDark, 1.0);
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_per_context_theme_isolation_under_concurrent_contexts() {
        let ctx_dark = Context::default();
        let ctx_light = Context::default();
        let ctx_hc = Context::default();

        apply_theme(&ctx_dark, ThemeMode::ObsidianDark, 1.0);
        apply_theme(&ctx_light, ThemeMode::CrispLight, 1.2);
        apply_theme(&ctx_hc, ThemeMode::HighContrast, 1.5);

        assert_eq!(active_mode(&ctx_dark), ThemeMode::ObsidianDark);
        assert_eq!(active_mode(&ctx_light), ThemeMode::CrispLight);
        assert_eq!(active_mode(&ctx_hc), ThemeMode::HighContrast);

        assert_eq!(palette(&ctx_dark).bg_base, OBSIDIAN_DARK.bg_base);
        assert_eq!(palette(&ctx_light).bg_base, CRISP_LIGHT.bg_base);
        assert_eq!(palette(&ctx_hc).bg_base, HIGH_CONTRAST.bg_base);
        assert!(palette(&ctx_dark).is_dark);
        assert!(!palette(&ctx_light).is_dark);
        assert!(palette(&ctx_hc).is_dark);
    }

    fn relative_luminance(c: Color32) -> f64 {
        fn channel(v: u8) -> f64 {
            let s = f64::from(v) / 255.0;
            if s <= 0.04045 {
                s / 12.92
            } else {
                ((s + 0.055) / 1.055).powf(2.4)
            }
        }
        0.2126 * channel(c.r()) + 0.7152 * channel(c.g()) + 0.0722 * channel(c.b())
    }

    fn contrast(a: Color32, b: Color32) -> f64 {
        let la = relative_luminance(a);
        let lb = relative_luminance(b);
        let (hi, lo) = if la >= lb { (la, lb) } else { (lb, la) };
        (hi + 0.05) / (lo + 0.05)
    }

    #[test]
    fn test_wcag_aa_contrast_ratios_all_palettes() {
        let palettes = [
            ("OBSIDIAN_DARK", &OBSIDIAN_DARK),
            ("CRISP_LIGHT", &CRISP_LIGHT),
            ("HIGH_CONTRAST", &HIGH_CONTRAST),
        ];

        for (name, p) in palettes {
            let accent_ratio = contrast(p.accent_text, p.accent);
            assert!(
                accent_ratio >= 4.5,
                "{name}: contrast(accent_text, accent) = {accent_ratio:.2} < 4.5"
            );

            let accent_hover_ratio = contrast(p.accent_text, p.accent_hover);
            assert!(
                accent_hover_ratio >= 4.5,
                "{name}: contrast(accent_text, accent_hover) = {accent_hover_ratio:.2} < 4.5"
            );

            let muted_selected_ratio = contrast(p.text_muted, p.bg_selected);
            assert!(
                muted_selected_ratio >= 4.5,
                "{name}: contrast(text_muted, bg_selected) = {muted_selected_ratio:.2} < 4.5"
            );

            let primary_base_ratio = contrast(p.text_primary, p.bg_base);
            assert!(
                primary_base_ratio >= 7.0,
                "{name}: contrast(text_primary, bg_base) = {primary_base_ratio:.2} < 7.0"
            );
        }
    }
}
