//! Light and dark colours, following Windows, and Windows' text size.

use crate::fonts;
use eframe::egui::{self, Color32, CornerRadius, Stroke};

const fn hex(c: u32) -> Color32 {
    Color32::from_rgb((c >> 16) as u8, ((c >> 8) & 0xff) as u8, (c & 0xff) as u8)
}

#[derive(Clone, Copy)]
pub struct Palette {
    pub bg: Color32,
    pub card_fill: Color32,
    pub hover: Color32,
    pub text: Color32,
    pub muted: Color32,
    pub accent: Color32,
    pub on_accent: Color32,
    pub track: Color32,
    pub control: Color32,
    pub border: Color32,
    pub strong_border: Color32,
    pub ok: Color32,
    pub warn: Color32,
    pub error: Color32,
}

const LIGHT: Palette = Palette {
    bg: hex(0xf4f6f8),
    card_fill: hex(0xffffff),
    hover: hex(0xeaeef4),
    text: hex(0x14171c),
    muted: hex(0x56606c),
    accent: hex(0x1d55d6),
    on_accent: Color32::WHITE,
    track: hex(0xdfe5ee),
    control: hex(0xffffff),
    border: hex(0xd5dae2),
    strong_border: hex(0xb4bcc8),
    ok: hex(0x136c34),
    warn: hex(0x9a4708),
    error: hex(0xb91c1c),
};

const DARK: Palette = Palette {
    bg: hex(0x15171b),
    card_fill: hex(0x1e2126),
    hover: hex(0x2b3038),
    text: hex(0xe8eaed),
    muted: hex(0xa4adb8),
    accent: hex(0x6d9bff),
    on_accent: hex(0x0b1220),
    track: hex(0x343a44),
    control: hex(0x272b32),
    border: hex(0x383e47),
    strong_border: hex(0x555d69),
    ok: hex(0x56c87d),
    warn: hex(0xf0a54a),
    error: hex(0xff7b72),
};

pub fn palette(ctx: &egui::Context) -> Palette {
    if ctx.global_style().visuals.dark_mode { DARK } else { LIGHT }
}

pub fn semibold() -> egui::FontFamily {
    fonts::bold()
}

/// A raised card.
pub fn card(p: Palette) -> egui::Frame {
    egui::Frame::new()
        .fill(p.card_fill)
        .stroke(Stroke::new(1.0, p.border))
        .corner_radius(8)
        .inner_margin(egui::Margin::same(12))
}

pub fn apply(ctx: &egui::Context) {
    // BROWSER_PICKER_THEME is for test runs and screenshots.
    let preference = match std::env::var("BROWSER_PICKER_THEME").as_deref() {
        Ok("dark") => egui::ThemePreference::Dark,
        Ok("light") => egui::ThemePreference::Light,
        _ => egui::ThemePreference::System,
    };
    ctx.set_theme(preference);
    for (theme, p) in [(egui::Theme::Light, LIGHT), (egui::Theme::Dark, DARK)] {
        ctx.set_visuals_of(theme, visuals(theme, p));
    }
    ctx.all_styles_mut(|style| {
        use egui::{FontFamily::Proportional, FontId, TextStyle};
        style.text_styles = [
            (TextStyle::Small, FontId::new(12.5, Proportional)),
            (TextStyle::Body, FontId::new(14.0, Proportional)),
            (TextStyle::Button, FontId::new(14.0, Proportional)),
            (TextStyle::Monospace, FontId::monospace(13.0)),
            (TextStyle::Heading, FontId::new(19.0, semibold())),
        ]
        .into();
        style.spacing.button_padding = egui::vec2(10.0, 5.0);
        style.spacing.item_spacing = egui::vec2(8.0, 6.0);
        style.spacing.interact_size.y = 28.0;
        style.interaction.selectable_labels = false;
    });
}

fn visuals(theme: egui::Theme, p: Palette) -> egui::Visuals {
    let mut v = theme.default_visuals();
    v.panel_fill = p.bg;
    v.window_fill = p.card_fill;
    v.extreme_bg_color = p.control;
    v.hyperlink_color = p.accent;
    v.warn_fg_color = p.warn;
    v.error_fg_color = p.error;
    v.weak_text_color = Some(p.muted);
    v.window_stroke = Stroke::new(1.0, p.border);
    v.selection.bg_fill = p.accent.gamma_multiply(0.35);
    v.selection.stroke = Stroke::new(1.5, p.accent);
    // Small enough that a check box does not look like a radio button.
    let radius = CornerRadius::same(4);
    let w = &mut v.widgets;
    for (state, fill, line) in [
        (&mut w.noninteractive, p.card_fill, Stroke::new(1.0, p.border)),
        (&mut w.inactive, p.control, Stroke::new(1.0, p.strong_border)),
        // egui draws the keyboard focus as "hovered": make it unmistakable.
        (&mut w.hovered, p.hover, Stroke::new(2.0, p.accent)),
        (&mut w.active, p.track, Stroke::new(2.0, p.accent)),
        (&mut w.open, p.hover, Stroke::new(1.0, p.strong_border)),
    ] {
        state.bg_fill = fill;
        state.weak_bg_fill = fill;
        state.bg_stroke = line;
        state.corner_radius = radius;
        state.fg_stroke = Stroke::new(1.0, p.text);
    }
    v
}

/// Settings > Accessibility > Text size, as a factor. Windows scales the
/// display itself but leaves this to each app.
pub fn text_scale() -> f32 {
    use windows::Win32::System::Registry::{HKEY_CURRENT_USER, RRF_RT_REG_DWORD, RegGetValueW};
    use windows::core::w;
    let (mut value, mut size) = (100u32, 4u32);
    let read = unsafe {
        RegGetValueW(
            HKEY_CURRENT_USER,
            w!(r"Software\Microsoft\Accessibility"),
            w!("TextScaleFactor"),
            RRF_RT_REG_DWORD,
            None,
            Some((&raw mut value).cast()),
            Some(&mut size),
        )
    };
    if read.is_err() { 1.0 } else { value.clamp(100, 225) as f32 / 100.0 }
}
