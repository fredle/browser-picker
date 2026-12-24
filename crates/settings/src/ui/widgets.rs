//! Small pieces used on more than one page.

use crate::theme;
use eframe::egui::{self, Color32, RichText};

/// A card with a coloured edge, for things to notice.
pub fn banner(ui: &mut egui::Ui, edge: Color32, add: impl FnOnce(&mut egui::Ui)) {
    let p = theme::palette(ui.ctx());
    theme::card(p).stroke(egui::Stroke::new(1.0, edge)).show(ui, |ui| {
        ui.set_width(ui.available_width());
        add(ui);
    });
    ui.add_space(8.0);
}

pub fn section(ui: &mut egui::Ui, title: &str, add: impl FnOnce(&mut egui::Ui)) {
    let p = theme::palette(ui.ctx());
    theme::card(p).show(ui, |ui| {
        ui.set_width(ui.available_width());
        if !title.is_empty() {
            ui.label(RichText::new(title).size(16.0).family(theme::semibold()));
            ui.add_space(2.0);
        }
        add(ui);
    });
    ui.add_space(10.0);
}

pub fn muted(ui: &mut egui::Ui, text: &str) -> egui::Response {
    let p = theme::palette(ui.ctx());
    ui.label(RichText::new(text).color(p.muted))
}

pub fn primary(ui: &mut egui::Ui, text: &str, enabled: bool) -> egui::Response {
    let p = theme::palette(ui.ctx());
    let (fill, ink) = if enabled { (p.accent, p.on_accent) } else { (p.track, p.muted) };
    let label = RichText::new(text).family(theme::semibold()).color(ink);
    // No stroke of its own, so the focus ring still shows.
    let font = egui::FontId::new(14.0, theme::semibold());
    let words = ui.painter().layout_no_wrap(text.to_owned(), font, ink).size().x;
    let size = egui::vec2((words + 32.0).max(96.0), 32.0);
    let button = egui::Button::new(label).fill(fill);
    // add_sized centres the word; add_enabled_ui keeps it off when it must be.
    ui.add_enabled_ui(enabled, |ui| ui.add_sized(size, button)).inner
}

/// A link-like button: for quieter actions.
pub fn link(ui: &mut egui::Ui, text: &str) -> egui::Response {
    let p = theme::palette(ui.ctx());
    ui.add(egui::Button::new(RichText::new(text).color(p.accent)).frame(false))
        .on_hover_cursor(egui::CursorIcon::PointingHand)
}

/// How wide every symbol-only button is, so rows can be measured.
pub const ICON: f32 = 32.0;

/// A button showing only a symbol, with a name for screen readers and hover.
pub fn icon_button(ui: &mut egui::Ui, glyph: &str, name: &str, enabled: bool) -> egui::Response {
    let response = ui
        .add_enabled_ui(enabled, |ui| {
            ui.spacing_mut().button_padding.x = 2.0;
            ui.add_sized(egui::vec2(ICON, 28.0), egui::Button::new(glyph))
        })
        .inner;
    response.widget_info(|| egui::WidgetInfo::labeled(egui::WidgetType::Button, enabled, name));
    response.on_hover_text(name)
}

/// The same for a button with words that need to say which row they are on.
pub fn named_button(ui: &mut egui::Ui, text: &str, name: &str) -> egui::Response {
    let response = ui.button(text);
    response.widget_info(|| egui::WidgetInfo::labeled(egui::WidgetType::Button, true, name));
    response
}

/// Rows narrower than this have no room for words on their buttons.
const NARROW: f32 = 640.0;

/// Edit and Delete at the end of a row: words, or symbols where space is short.
pub fn row_button(ui: &mut egui::Ui, narrow: bool, glyph: &str, text: &str, name: &str) -> egui::Response {
    if narrow {
        return icon_button(ui, glyph, name, true);
    }
    let size = egui::vec2(row_button_width(ui, false, text), ui.spacing().interact_size.y);
    let response = ui.add_sized(size, egui::Button::new(text));
    response.widget_info(|| egui::WidgetInfo::labeled(egui::WidgetType::Button, true, name));
    response
}

pub fn row_button_width(ui: &egui::Ui, narrow: bool, text: &str) -> f32 {
    if narrow { ICON } else { width_of(ui, text).max(ui.spacing().interact_size.x) }
}

pub fn is_narrow(width: f32) -> bool {
    width < NARROW
}

pub const EDIT: &str = "\u{270F}";
pub const DELETE: &str = "\u{1F5D1}";

pub fn width_of(ui: &egui::Ui, text: &str) -> f32 {
    let font = egui::TextStyle::Button.resolve(ui.style());
    let galley = ui.painter().layout_no_wrap(text.to_owned(), font, Color32::PLACEHOLDER);
    (galley.size().x + 2.0 * ui.spacing().button_padding.x).ceil()
}

/// Keyboard users must see what they are on.
pub fn follow_focus(response: &egui::Response) {
    if response.gained_focus() {
        response.scroll_to_me(None);
    }
}

/// A labelled one-line text field.
pub fn field(ui: &mut egui::Ui, label: &str, hint: &str, value: &mut String, width: f32) -> egui::Response {
    let label = muted(ui, label);
    ui.add(egui::TextEdit::singleline(value).hint_text(hint).desired_width(width).margin(egui::Margin::symmetric(8, 6)))
        .labelled_by(label.id)
}

/// One numbered setup step; `**words**` to look for stand out.
pub fn step(ui: &mut egui::Ui, n: usize, text: &str) {
    let p = theme::palette(ui.ctx());
    let mut job = egui::text::LayoutJob::default();
    let format = |family: egui::FontFamily, color| egui::TextFormat {
        font_id: egui::FontId::new(14.0, family),
        color,
        ..Default::default()
    };
    for (run, bold) in browser_picker_core::lang::runs(text) {
        let f = if bold {
            format(theme::semibold(), p.text)
        } else {
            format(egui::FontFamily::Proportional, p.text)
        };
        job.append(run, 0.0, f);
    }
    ui.horizontal_top(|ui| {
        ui.label(RichText::new(format!("{n}.")).color(p.muted).family(theme::semibold()));
        ui.add(egui::Label::new(job).wrap());
    });
}
