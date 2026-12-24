//! Light theme: neutral surfaces, hairline borders, one blue accent.

use eframe::egui::Color32;

const fn hex(c: u32) -> Color32 {
    Color32::from_rgb((c >> 16) as u8, ((c >> 8) & 0xff) as u8, (c & 0xff) as u8)
}

/// Window ground - a hair off-white so white cards read as raised.
pub const BG: Color32 = hex(0xf4f6f8);
/// Cards, rows, popups.
pub const BG_CARD: Color32 = hex(0xffffff);
pub const BG_HOVER: Color32 = hex(0xeaeef4);
/// Pressed / selected.
pub const BG_ACTIVE: Color32 = hex(0xdfe5ee);

pub const FG: Color32 = hex(0x14171c);
pub const FG_DIM: Color32 = hex(0x6a7480);
pub const BORDER: Color32 = hex(0xdfe3e9);
/// Slightly stronger border for hovered/focused surfaces.
pub const BORDER_STRONG: Color32 = hex(0xc3cad4);

pub const ACCENT: Color32 = hex(0x2563eb);

pub const OK: Color32 = hex(0x15803d);
pub const WARN: Color32 = hex(0xb45309);
pub const BAD: Color32 = hex(0xb91c1c);

pub const RADIUS_CARD: u8 = 8;
pub const RADIUS_SMALL: u8 = 6;

/// Colours `rate.rs` asks for.
#[derive(Clone, Copy)]
pub struct Palette {
    pub text: Color32,
    pub muted: Color32,
    pub accent: Color32,
    pub on_accent: Color32,
    pub track: Color32,
    pub control: Color32,
    pub border: Color32,
    pub error: Color32,
}

pub fn palette(_ctx: &eframe::egui::Context) -> Palette {
    Palette {
        text: FG,
        muted: FG_DIM,
        accent: ACCENT,
        on_accent: Color32::WHITE,
        track: BG_ACTIVE,
        control: BG_CARD,
        border: BORDER,
        error: BAD,
    }
}

/// The bold family `install_fonts` always registers.
pub fn semibold() -> eframe::egui::FontFamily {
    eframe::egui::FontFamily::Name("bold".into())
}

/// A white raised card, for the feedback box.
pub fn card(p: Palette) -> eframe::egui::Frame {
    eframe::egui::Frame::new()
        .fill(BG_CARD)
        .stroke(eframe::egui::Stroke::new(1.0, p.border))
        .corner_radius(RADIUS_CARD)
}

/// Small text size for quiet lines.
pub fn small() -> eframe::egui::FontId {
    eframe::egui::FontId::proportional(10.0)
}

/// A frameless accent-coloured text link.
pub fn link(
    ui: &mut eframe::egui::Ui,
    text: &str,
    font: eframe::egui::FontId,
) -> eframe::egui::Response {
    ui.add(
        eframe::egui::Button::new(eframe::egui::RichText::new(text).font(font).color(ACCENT))
            .frame(false),
    )
    .on_hover_cursor(eframe::egui::CursorIcon::PointingHand)
}
