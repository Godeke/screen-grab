use egui::{Color32, CornerRadius, FontData, FontDefinitions, FontFamily, FontId, Stroke, Style, TextStyle, Visuals, epaint::Shadow};
use std::sync::Arc;

/// Semantic Windows 11 Fluent Design color tokens for Light and Dark modes.
#[derive(Debug, Clone, Copy)]
pub struct FluentPalette {
    pub is_dark: bool,
    pub bg_window: Color32,
    pub bg_surface: Color32,
    pub bg_card: Color32,
    pub bg_hover: Color32,
    pub bg_active: Color32,
    pub bg_canvas: Color32,
    pub border_subtle: Color32,
    pub border_strong: Color32,
    pub text_primary: Color32,
    pub text_secondary: Color32,
    pub accent: Color32,
    pub accent_hover: Color32,
    pub on_accent: Color32,
    pub capture_fill: Color32,
    pub capture_hover: Color32,
    pub danger: Color32,
}

impl FluentPalette {
    pub fn for_mode(is_dark: bool, system_accent: Option<[u8; 3]>) -> Self {
        let (accent, accent_hover, on_accent) = compute_fluent_accent(is_dark, system_accent);
        if is_dark {
            Self {
                is_dark: true,
                bg_window: Color32::from_rgb(32, 32, 32),      // #202020 Win11 Mica base
                bg_surface: Color32::from_rgb(43, 43, 43),     // #2B2B2B elevated layer
                bg_card: Color32::from_rgb(50, 50, 52),        // #323234 control/card fill
                bg_hover: Color32::from_rgb(60, 60, 64),       // #3C3C40 subtle hover
                bg_active: Color32::from_rgb(72, 72, 78),      // #48484E pressed/selected
                bg_canvas: Color32::from_rgb(22, 22, 24),      // #161618 studio canvas
                border_subtle: Color32::from_rgb(58, 58, 62),  // #3A3A3E hairline
                border_strong: Color32::from_rgb(84, 84, 92),  // #54545C focus/frame
                text_primary: Color32::from_rgb(243, 244, 246),
                text_secondary: Color32::from_rgb(184, 190, 200),
                accent,
                accent_hover,
                on_accent,
                capture_fill: Color32::from_rgb(209, 52, 56),  // Win11 Fluent crimson
                capture_hover: Color32::from_rgb(224, 68, 72),
                danger: Color32::from_rgb(248, 113, 113),
            }
        } else {
            Self {
                is_dark: false,
                bg_window: Color32::from_rgb(243, 243, 243),   // #F3F3F3 Win11 Mica base
                bg_surface: Color32::from_rgb(250, 250, 250),  // #FAFAFA elevated layer
                bg_card: Color32::from_rgb(255, 255, 255),     // #FFFFFF crisp card fill
                bg_hover: Color32::from_rgb(235, 237, 241),    // #EBEDF1 subtle hover
                bg_active: Color32::from_rgb(225, 229, 236),   // #E1E5EC pressed/selected
                bg_canvas: Color32::from_rgb(228, 231, 236),   // #E4E7EC calm studio backdrop
                border_subtle: Color32::from_rgb(218, 222, 228),
                border_strong: Color32::from_rgb(192, 198, 208),
                text_primary: Color32::from_rgb(24, 26, 31),   // crisp high-contrast ink
                text_secondary: Color32::from_rgb(76, 83, 96), // WCAG AA+ slate
                accent,
                accent_hover,
                on_accent,
                capture_fill: Color32::from_rgb(196, 43, 28),  // Win11 Fluent semantic red
                capture_hover: Color32::from_rgb(176, 36, 22),
                danger: Color32::from_rgb(196, 43, 28),
            }
        }
    }

    pub fn caption_rgb(self) -> [u8; 3] {
        [self.bg_window.r(), self.bg_window.g(), self.bg_window.b()]
    }

    pub fn text_rgb(self) -> [u8; 3] {
        [self.text_primary.r(), self.text_primary.g(), self.text_primary.b()]
    }

    pub fn border_rgb(self) -> [u8; 3] {
        [self.border_subtle.r(), self.border_subtle.g(), self.border_subtle.b()]
    }
}

/// Adjusts the Windows 11 system accent color so text on accent surfaces always remains crisp
/// and accessible in both Light and Dark themes.
fn compute_fluent_accent(is_dark: bool, system_accent: Option<[u8; 3]>) -> (Color32, Color32, Color32) {
    let Some([r, g, b]) = system_accent else {
        return if is_dark {
            (
                Color32::from_rgb(96, 205, 255),  // Win11 Dark Fluent Blue
                Color32::from_rgb(122, 214, 255),
                Color32::from_rgb(12, 16, 22),
            )
        } else {
            (
                Color32::from_rgb(0, 103, 192),   // Win11 Light Fluent Blue
                Color32::from_rgb(0, 90, 170),
                Color32::WHITE,
            )
        };
    };

    let luma = (r as f32 * 0.299 + g as f32 * 0.587 + b as f32 * 0.114) / 255.0;
    if is_dark {
        // Ensure accent is luminous enough against #202020 dark chrome
        let boost = if luma < 0.52 { 0.35 } else { 0.12 };
        let ar = (r as f32 + (255.0 - r as f32) * boost).round().clamp(0.0, 255.0) as u8;
        let ag = (g as f32 + (255.0 - g as f32) * boost).round().clamp(0.0, 255.0) as u8;
        let ab = (b as f32 + (255.0 - b as f32) * boost).round().clamp(0.0, 255.0) as u8;
        let hr = (ar as u16 + 18).min(255) as u8;
        let hg = (ag as u16 + 18).min(255) as u8;
        let hb = (ab as u16 + 18).min(255) as u8;
        let out_luma = (ar as f32 * 0.299 + ag as f32 * 0.587 + ab as f32 * 0.114) / 255.0;
        let fg = if out_luma > 0.55 {
            Color32::from_rgb(16, 18, 22)
        } else {
            Color32::WHITE
        };
        (
            Color32::from_rgb(ar, ag, ab),
            Color32::from_rgb(hr, hg, hb),
            fg,
        )
    } else {
        // Ensure accent is rich enough in Light mode so white text has strong contrast
        let scale = if luma > 0.50 { 0.72 } else { 0.90 };
        let ar = (r as f32 * scale).round().clamp(0.0, 255.0) as u8;
        let ag = (g as f32 * scale).round().clamp(0.0, 255.0) as u8;
        let ab = (b as f32 * scale).round().clamp(0.0, 255.0) as u8;
        let hr = (ar as f32 * 0.88).round() as u8;
        let hg = (ag as f32 * 0.88).round() as u8;
        let hb = (ab as f32 * 0.88).round() as u8;
        (
            Color32::from_rgb(ar, ag, ab),
            Color32::from_rgb(hr, hg, hb),
            Color32::WHITE,
        )
    }
}

/// Loads Windows 11's native Segoe UI Variable (or Segoe UI) and Cascadia Mono fonts directly
/// into `egui` so typography matches native Windows 11 apps cleanly.
pub fn install_windows_fonts(ctx: &egui::Context) {
    let mut fonts = FontDefinitions::default();

    let proportional_candidates = [
        r"C:\Windows\Fonts\SegUIVar.ttf",
        r"C:\Windows\Fonts\segoeui.ttf",
        r"C:\Windows\Fonts\arial.ttf",
    ];
    for path in proportional_candidates {
        if let Ok(bytes) = std::fs::read(path) {
            fonts
                .font_data
                .insert("win11_ui".to_owned(), Arc::new(FontData::from_owned(bytes)));
            fonts
                .families
                .entry(FontFamily::Proportional)
                .or_default()
                .insert(0, "win11_ui".to_owned());
            break;
        }
    }

    let mono_candidates = [
        r"C:\Windows\Fonts\CascadiaMono.ttf",
        r"C:\Windows\Fonts\consola.ttf",
    ];
    for path in mono_candidates {
        if let Ok(bytes) = std::fs::read(path) {
            fonts
                .font_data
                .insert("win11_mono".to_owned(), Arc::new(FontData::from_owned(bytes)));
            fonts
                .families
                .entry(FontFamily::Monospace)
                .or_default()
                .insert(0, "win11_mono".to_owned());
            break;
        }
    }

    ctx.set_fonts(fonts);
}

/// Configures BOTH Light and Dark Windows 11 Fluent styles on `egui::Context` so automatic
/// system theme switching transitions every widget cleanly.
pub fn configure_fluent_themes(ctx: &egui::Context, system_accent: Option<[u8; 3]>) {
    let light_pal = FluentPalette::for_mode(false, system_accent);
    let dark_pal = FluentPalette::for_mode(true, system_accent);

    ctx.set_style_of(egui::Theme::Light, build_egui_style(&light_pal));
    ctx.set_style_of(egui::Theme::Dark, build_egui_style(&dark_pal));
}

fn build_egui_style(p: &FluentPalette) -> Style {
    let mut style = Style::default();

    // Comfortable, high-legibility Windows 11 Fluent typography
    style.text_styles.insert(
        TextStyle::Heading,
        FontId::new(20.0, FontFamily::Proportional),
    );
    style
        .text_styles
        .insert(TextStyle::Body, FontId::new(13.5, FontFamily::Proportional));
    style.text_styles.insert(
        TextStyle::Button,
        FontId::new(13.0, FontFamily::Proportional),
    );
    style.text_styles.insert(
        TextStyle::Small,
        FontId::new(11.5, FontFamily::Proportional),
    );
    style.text_styles.insert(
        TextStyle::Monospace,
        FontId::new(12.5, FontFamily::Monospace),
    );

    // Clean Fluent spacing
    style.spacing.item_spacing = egui::vec2(8.0, 6.0);
    style.spacing.button_padding = egui::vec2(10.0, 5.0);
    style.spacing.window_margin = egui::Margin::same(12);
    style.spacing.interact_size = egui::vec2(36.0, 28.0);
    style.spacing.slider_width = 110.0;
    style.spacing.combo_width = 112.0;

    let mut v = if p.is_dark {
        Visuals::dark()
    } else {
        Visuals::light()
    };

    v.window_fill = p.bg_window;
    v.panel_fill = p.bg_window;
    v.faint_bg_color = p.bg_surface;
    v.extreme_bg_color = p.bg_card;
    v.override_text_color = Some(p.text_primary);
    v.window_corner_radius = CornerRadius::same(8);
    v.menu_corner_radius = CornerRadius::same(8);
    v.window_stroke = Stroke::new(1.0_f32, p.border_subtle);
    v.window_shadow = Shadow {
        offset: [0, 4],
        blur: 14,
        spread: 0,
        color: Color32::from_black_alpha(if p.is_dark { 95 } else { 32 }),
    };
    v.popup_shadow = v.window_shadow;

    v.selection.bg_fill = p.accent;
    v.selection.stroke = Stroke::new(1.0_f32, p.on_accent);

    // Noninteractive containers / separators
    v.widgets.noninteractive.bg_fill = p.bg_surface;
    v.widgets.noninteractive.weak_bg_fill = p.bg_surface;
    v.widgets.noninteractive.bg_stroke = Stroke::new(1.0_f32, p.border_subtle);
    v.widgets.noninteractive.fg_stroke = Stroke::new(1.0_f32, p.text_secondary);
    v.widgets.noninteractive.corner_radius = CornerRadius::same(6);

    // Inactive buttons, combos, checkboxes
    v.widgets.inactive.bg_fill = p.bg_card;
    v.widgets.inactive.weak_bg_fill = p.bg_card;
    v.widgets.inactive.bg_stroke = Stroke::new(1.0_f32, p.border_subtle);
    v.widgets.inactive.fg_stroke = Stroke::new(1.0_f32, p.text_primary);
    v.widgets.inactive.corner_radius = CornerRadius::same(6);

    // Hovered controls
    v.widgets.hovered.bg_fill = p.bg_hover;
    v.widgets.hovered.weak_bg_fill = p.bg_hover;
    v.widgets.hovered.bg_stroke = Stroke::new(1.0_f32, p.border_strong);
    v.widgets.hovered.fg_stroke = Stroke::new(1.0_f32, p.text_primary);
    v.widgets.hovered.corner_radius = CornerRadius::same(6);
    v.widgets.hovered.expansion = 0.0;

    // Active / pressed controls
    v.widgets.active.bg_fill = p.bg_active;
    v.widgets.active.weak_bg_fill = p.bg_active;
    v.widgets.active.bg_stroke = Stroke::new(1.0_f32, p.accent);
    v.widgets.active.fg_stroke = Stroke::new(1.0_f32, p.text_primary);
    v.widgets.active.corner_radius = CornerRadius::same(6);
    v.widgets.active.expansion = 0.0;

    // Open ComboBox / dropdown
    v.widgets.open.bg_fill = p.bg_card;
    v.widgets.open.weak_bg_fill = p.bg_card;
    v.widgets.open.bg_stroke = Stroke::new(1.0_f32, p.accent);
    v.widgets.open.fg_stroke = Stroke::new(1.0_f32, p.text_primary);
    v.widgets.open.corner_radius = CornerRadius::same(6);

    style.visuals = v;
    style
}
