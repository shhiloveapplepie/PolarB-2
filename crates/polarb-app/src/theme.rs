use eframe::egui::{
    self, Color32, FontData, FontDefinitions, FontFamily, FontId, Stroke, TextStyle, Visuals,
};
use polarb_core::model::Settings;
use polarb_core::palette::{parse_hex, Palette};
use std::collections::HashMap;
use std::sync::{Arc, OnceLock};

#[derive(Clone, Copy, Debug)]
pub struct Theme {
    pub dark: bool,
    pub bg: Color32,
    pub bg_alt: Color32,
    pub surface: Color32,
    pub surface_hi: Color32,
    pub text: Color32,
    pub text_dim: Color32,
    pub accent: Color32,
    pub accent2: Color32,
    pub border: Color32,
    pub danger: Color32,
    pub success: Color32,
    pub shadow: Color32,
}

impl Theme {
    pub fn from_settings(settings: &Settings, palette: &Palette) -> Self {
        let dark = settings.theme != "light";
        let amoled = settings.theme == "amoled";
        let user_accent = parse_hex(&settings.accent).unwrap_or([255, 143, 177]);
        let accent_rgb = if settings.dynamic_colors { palette.primary } else { user_accent };
        let accent2_rgb = if settings.dynamic_colors {
            palette.secondary
        } else {
            rotate_hue(user_accent, 38)
        };
        let accent = lift(accent_rgb, if dark { 0 } else { -24 });
        let accent2 = lift(accent2_rgb, if dark { 0 } else { -18 });

        if dark {
            let bg = if amoled { Color32::from_rgb(0, 0, 0) } else { Color32::from_rgb(15, 10, 24) };
            Self {
                dark: true,
                bg,
                bg_alt: if amoled { Color32::from_rgb(7, 5, 11) } else { Color32::from_rgb(21, 14, 33) },
                surface: if amoled { Color32::from_rgb(10, 8, 14) } else { Color32::from_rgb(27, 19, 40) },
                surface_hi: if amoled { Color32::from_rgb(20, 16, 27) } else { Color32::from_rgb(40, 29, 58) },
                text: Color32::from_rgb(247, 241, 255),
                text_dim: Color32::from_rgb(182, 171, 202),
                accent,
                accent2,
                border: Color32::from_rgba_unmultiplied(255, 255, 255, 24),
                danger: Color32::from_rgb(255, 107, 129),
                success: Color32::from_rgb(112, 231, 178),
                shadow: Color32::from_rgba_unmultiplied(0, 0, 0, 110),
            }
        } else {
            Self {
                dark: false,
                bg: Color32::from_rgb(250, 245, 255),
                bg_alt: Color32::from_rgb(243, 235, 250),
                surface: Color32::from_rgb(255, 255, 255),
                surface_hi: Color32::from_rgb(240, 231, 249),
                text: Color32::from_rgb(34, 23, 43),
                text_dim: Color32::from_rgb(108, 96, 122),
                accent,
                accent2,
                border: Color32::from_rgba_unmultiplied(40, 24, 60, 26),
                danger: Color32::from_rgb(214, 60, 92),
                success: Color32::from_rgb(28, 150, 102),
                shadow: Color32::from_rgba_unmultiplied(40, 20, 70, 36),
            }
        }
    }

    pub fn alpha(&self, color: Color32, alpha: u8) -> Color32 {
        Color32::from_rgba_unmultiplied(color.r(), color.g(), color.b(), alpha)
    }

    pub fn accent_soft(&self) -> Color32 {
        let a = if self.dark { 46 } else { 34 };
        self.alpha(self.accent, a)
    }

    pub fn on_accent(&self) -> Color32 {
        if luminance(self.accent) > 150.0 {
            Color32::from_rgb(28, 16, 38)
        } else {
            Color32::WHITE
        }
    }

    pub fn card(&self) -> egui::Frame {
        egui::Frame::new()
            .fill(self.surface)
            .corner_radius(22)
            .inner_margin(egui::Margin::same(14))
            .stroke(Stroke::new(1.0, self.border))
    }

    pub fn glass(&self) -> egui::Frame {
        egui::Frame::new()
            .fill(self.alpha(self.surface, if self.dark { 215 } else { 235 }))
            .corner_radius(24)
            .inner_margin(egui::Margin::same(14))
            .stroke(Stroke::new(1.0, self.border))
    }

    pub fn pill(&self, selected: bool) -> egui::Frame {
        if selected {
            egui::Frame::new()
                .fill(self.accent)
                .corner_radius(99)
                .inner_margin(egui::Margin::symmetric(14, 7))
        } else {
            egui::Frame::new()
                .fill(self.alpha(self.surface_hi, if self.dark { 200 } else { 255 }))
                .corner_radius(99)
                .inner_margin(egui::Margin::symmetric(14, 7))
                .stroke(Stroke::new(1.0, self.border))
        }
    }
}

pub fn color_from_rgb(rgb: [u8; 3]) -> Color32 {
    Color32::from_rgb(rgb[0], rgb[1], rgb[2])
}

fn luminance(c: Color32) -> f32 {
    0.2126 * c.r() as f32 + 0.7152 * c.g() as f32 + 0.0722 * c.b() as f32
}

fn lift(rgb: [u8; 3], amount: i32) -> Color32 {
    let f = |v: u8| (v as i32 + amount).clamp(0, 255) as u8;
    Color32::from_rgb(f(rgb[0]), f(rgb[1]), f(rgb[2]))
}

fn rotate_hue(rgb: [u8; 3], degrees: i32) -> [u8; 3] {
    let (h, s, l) = rgb_to_hsl(rgb);
    let h = (h + degrees as f32).rem_euclid(360.0);
    hsl_to_rgb(h, s, l)
}

fn rgb_to_hsl([r, g, b]: [u8; 3]) -> (f32, f32, f32) {
    let (r, g, b) = (r as f32 / 255.0, g as f32 / 255.0, b as f32 / 255.0);
    let max = r.max(g).max(b);
    let min = r.min(g).min(b);
    let l = (max + min) / 2.0;
    if (max - min).abs() < 1e-5 {
        return (0.0, 0.0, l);
    }
    let d = max - min;
    let s = if l > 0.5 { d / (2.0 - max - min) } else { d / (max + min) };
    let h = if max == r {
        ((g - b) / d + if g < b { 6.0 } else { 0.0 }) * 60.0
    } else if max == g {
        ((b - r) / d + 2.0) * 60.0
    } else {
        ((r - g) / d + 4.0) * 60.0
    };
    (h, s, l)
}

fn hsl_to_rgb(h: f32, s: f32, l: f32) -> [u8; 3] {
    let c = (1.0 - (2.0 * l - 1.0).abs()) * s;
    let x = c * (1.0 - ((h / 60.0) % 2.0 - 1.0).abs());
    let m = l - c / 2.0;
    let (r, g, b) = match h as u32 {
        0..=59 => (c, x, 0.0),
        60..=119 => (x, c, 0.0),
        120..=179 => (0.0, c, x),
        180..=239 => (0.0, x, c),
        240..=299 => (x, 0.0, c),
        _ => (c, 0.0, x),
    };
    [
        ((r + m) * 255.0).round().clamp(0.0, 255.0) as u8,
        ((g + m) * 255.0).round().clamp(0.0, 255.0) as u8,
        ((b + m) * 255.0).round().clamp(0.0, 255.0) as u8,
    ]
}

// ------------------------------------------------------------------- fonts

const QUICKSAND_SEMIBOLD: &[u8] = include_bytes!("../assets/fonts/Quicksand-SemiBold.ttf");
const QUICKSAND_BOLD: &[u8] = include_bytes!("../assets/fonts/Quicksand-Bold.ttf");
const NUNITO_SEMIBOLD: &[u8] = include_bytes!("../assets/fonts/Nunito-SemiBold.ttf");
const NUNITO_BOLD: &[u8] = include_bytes!("../assets/fonts/Nunito-Bold.ttf");
const FREDOKA_SEMIBOLD: &[u8] = include_bytes!("../assets/fonts/Fredoka-SemiBold.ttf");
const FREDOKA_BOLD: &[u8] = include_bytes!("../assets/fonts/Fredoka-Bold.ttf");
const ICONS: &[u8] = include_bytes!("../assets/fonts/MaterialIconsRound-Regular.otf");
const ICON_CODEPOINTS: &str =
    include_str!("../assets/fonts/MaterialIconsRound-Regular.codepoints");

pub fn install_fonts(ctx: &egui::Context) {
    static INSTALLED: OnceLock<()> = OnceLock::new();
    if INSTALLED.set(()).is_err() {
        return;
    }
    let mut fonts = FontDefinitions::default();
    let existing_prop = fonts
        .families
        .get(&FontFamily::Proportional)
        .cloned()
        .unwrap_or_default();
    let existing_mono = fonts
        .families
        .get(&FontFamily::Monospace)
        .cloned()
        .unwrap_or_default();

    let mut data: Vec<(&str, &[u8])> = vec![
        ("Quicksand-SemiBold", QUICKSAND_SEMIBOLD),
        ("Quicksand-Bold", QUICKSAND_BOLD),
        ("Nunito-SemiBold", NUNITO_SEMIBOLD),
        ("Nunito-Bold", NUNITO_BOLD),
        ("Fredoka-SemiBold", FREDOKA_SEMIBOLD),
        ("Fredoka-Bold", FREDOKA_BOLD),
        ("MaterialIcons", ICONS),
    ];
    for (name, bytes) in data.drain(..) {
        fonts
            .font_data
            .insert(name.to_string(), Arc::new(FontData::from_static(bytes)));
    }

    let mut body = vec!["Nunito-SemiBold".to_string(), "Quicksand-SemiBold".to_string()];
    body.extend(existing_prop.clone());
    fonts.families.insert(FontFamily::Proportional, body);

    let mut bold = vec!["Quicksand-Bold".to_string(), "Nunito-Bold".to_string()];
    bold.extend(existing_prop.clone());
    fonts.families.insert(FontFamily::Name("bold".into()), bold);

    let mut display = vec!["Fredoka-SemiBold".to_string(), "Fredoka-Bold".to_string()];
    display.extend(existing_prop.clone());
    fonts.families.insert(FontFamily::Name("display".into()), display);

    let mut display_bold = vec!["Fredoka-Bold".to_string(), "Fredoka-SemiBold".to_string()];
    display_bold.extend(existing_prop.clone());
    fonts.families.insert(FontFamily::Name("display_bold".into()), display_bold);

    let mut icons = vec!["MaterialIcons".to_string()];
    icons.extend(existing_prop.clone());
    fonts.families.insert(FontFamily::Name("icons".into()), icons);

    let mut mono = vec!["Nunito-SemiBold".to_string()];
    mono.extend(existing_mono);
    fonts.families.insert(FontFamily::Monospace, mono);

    ctx.set_fonts(fonts);
}

pub fn icon_char(name: &str) -> char {
    static MAP: OnceLock<HashMap<&'static str, char>> = OnceLock::new();
    let map = MAP.get_or_init(|| {
        let mut map = HashMap::new();
        for line in ICON_CODEPOINTS.lines() {
            let mut parts = line.split_whitespace();
            if let (Some(name), Some(code)) = (parts.next(), parts.next()) {
                if let Ok(value) = u32::from_str_radix(code, 16) {
                    if let Some(ch) = char::from_u32(value) {
                        map.insert(name, ch);
                    }
                }
            }
        }
        map
    });
    map.get(name).copied().unwrap_or('\u{fffd}')
}

pub fn icon_text(name: &str) -> String {
    icon_char(name).to_string()
}

pub fn icon_font(size: f32) -> FontId {
    FontId::new(size, FontFamily::Name("icons".into()))
}

pub fn display_font(size: f32) -> FontId {
    FontId::new(size, FontFamily::Name("display".into()))
}

pub fn bold_font(size: f32) -> FontId {
    FontId::new(size, FontFamily::Name("bold".into()))
}

pub fn apply_style(ctx: &egui::Context, theme: &Theme, settings: &Settings) {
    let scale = settings.font_scale.clamp(0.8, 1.4);
    ctx.set_theme(if theme.dark { egui::Theme::Dark } else { egui::Theme::Light });
    let mut style = (*ctx.global_style()).clone();
    style.text_styles = [
        (TextStyle::Small, FontId::new(12.0 * scale, FontFamily::Proportional)),
        (TextStyle::Body, FontId::new(15.0 * scale, FontFamily::Proportional)),
        (TextStyle::Button, FontId::new(15.0 * scale, FontFamily::Name("bold".into()))),
        (TextStyle::Heading, FontId::new(24.0 * scale, FontFamily::Name("display".into()))),
        (TextStyle::Monospace, FontId::new(13.0 * scale, FontFamily::Monospace)),
    ]
    .into();
    style.spacing.item_spacing = egui::vec2(10.0, 8.0);
    style.spacing.button_padding = egui::vec2(12.0, 7.0);
    style.spacing.interact_size = egui::vec2(44.0, 40.0);
    style.spacing.slider_width = 180.0;
    style.spacing.window_margin = egui::Margin::same(14);

    let mut v = if theme.dark { Visuals::dark() } else { Visuals::light() };
    v.override_text_color = Some(theme.text);
    v.panel_fill = Color32::TRANSPARENT;
    v.window_fill = theme.surface;
    v.window_stroke = Stroke::new(1.0, theme.border);
    v.extreme_bg_color = theme.bg_alt;
    v.faint_bg_color = theme.alpha(theme.surface_hi, 110);
    v.hyperlink_color = theme.accent;
    v.selection.bg_fill = theme.accent;
    v.selection.stroke = Stroke::new(1.0, theme.on_accent());
    v.widgets.noninteractive.bg_fill = theme.surface;
    v.widgets.noninteractive.weak_bg_fill = theme.surface;
    v.widgets.noninteractive.bg_stroke = Stroke::new(1.0, theme.border);
    v.widgets.noninteractive.fg_stroke = Stroke::new(1.0, theme.text);
    v.widgets.inactive.bg_fill = theme.surface_hi;
    v.widgets.inactive.weak_bg_fill = theme.surface_hi;
    v.widgets.inactive.bg_stroke = Stroke::new(1.0, theme.border);
    v.widgets.inactive.fg_stroke = Stroke::new(1.0, theme.text);
    v.widgets.hovered.bg_fill = theme.alpha(theme.accent, 60);
    v.widgets.hovered.weak_bg_fill = theme.alpha(theme.accent, 60);
    v.widgets.hovered.bg_stroke = Stroke::new(1.0, theme.alpha(theme.accent, 160));
    v.widgets.hovered.fg_stroke = Stroke::new(1.0, theme.text);
    v.widgets.active.bg_fill = theme.accent;
    v.widgets.active.weak_bg_fill = theme.accent;
    v.widgets.active.bg_stroke = Stroke::new(1.0, theme.accent);
    v.widgets.active.fg_stroke = Stroke::new(1.0, theme.on_accent());
    v.widgets.open.bg_fill = theme.surface_hi;
    v.widgets.open.weak_bg_fill = theme.surface_hi;
    v.widgets.open.fg_stroke = Stroke::new(1.0, theme.text);
    style.visuals = v;
    ctx.set_global_style(style);
}
