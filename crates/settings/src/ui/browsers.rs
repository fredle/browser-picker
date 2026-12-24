//! The Browsers tab: what the popup offers, in which order, and the user's
//! own entries.

use super::widgets::{self, follow_focus, icon_button, muted, named_button, primary};
use super::{App, Toast, Undo};
use crate::model::data::{CustomError, is_batch};
use crate::theme;
use browser_picker_core::browsers::{CUSTOM, Choice};
use browser_picker_core::lang::fill;
use eframe::egui::{self, RichText};

const ROW: f32 = 52.0;

/// The add and edit form.
#[derive(Default, Clone, PartialEq)]
pub(super) struct Form {
    /// The name of the entry being edited; `None` when adding.
    old: Option<String>,
    name: String,
    exe: String,
    args: String,
}

struct Open {
    form: Form,
    was: Form,
    error: Option<CustomError>,
    fresh: bool,
}

/// The row being dragged.
#[derive(Clone, Copy)]
struct Dragged(usize);

#[derive(Default)]
pub(super) struct BrowsersTab {
    open: Option<Open>,
}

impl BrowsersTab {
    pub(super) fn escape(&mut self) {
        if self.open.as_ref().is_some_and(|o| o.form == o.was) {
            self.open = None;
        }
    }

    pub(super) fn typed(&self) -> Vec<&str> {
        self.open.as_ref().map_or(Vec::new(), |o| vec![o.form.name.as_str(), o.form.exe.as_str()])
    }

    fn start(&mut self, form: Form) {
        // Never throw away what is already being typed for another entry.
        if self.open.as_ref().is_none_or(|o| o.form == o.was) {
            self.open = Some(Open { was: form.clone(), form, error: None, fresh: true });
        } else if let Some(open) = &mut self.open {
            open.fresh = true;
        }
    }
}

/// What a row asked for.
enum Act {
    Show(Choice, bool),
    Move(usize, usize),
    Edit(String),
    Delete(String),
}

impl App {
    fn form_for(&self, name: &str) -> Form {
        let entry = self.data.settings.custom_browsers.iter().find(|c| c.name.trim() == name);
        let entry = entry.cloned().unwrap_or_default();
        Form { old: Some(name.into()), name: name.into(), exe: entry.exe, args: entry.args }
    }

    pub(super) fn browsers_tab(&mut self, ui: &mut egui::Ui) {
        let t = self.t;
        let p = theme::palette(ui.ctx());
        muted(ui, t.browsers_intro);
        ui.add_space(4.0);
        let all = self.data.ordered();
        let broken = self.data.broken_customs();
        if all.is_empty() && broken.is_empty() {
            widgets::section(ui, t.no_browsers, |_| {});
        }
        let mut acts = Vec::new();
        ui.spacing_mut().item_spacing.y = 4.0;
        let mut number = 0;
        let count = all.len();
        // With a custom entry about, every row leaves room for its buttons.
        let columns = all.iter().any(|c| c.target.browser == CUSTOM);
        for (index, choice) in all.into_iter().enumerate() {
            let shown = self.data.is_shown(&choice.target);
            number += usize::from(shown);
            let key = (shown && number <= 9).then_some(number);
            self.browser_row(ui, index, count, key, &choice, shown, columns, &mut acts);
        }
        for entry in broken {
            ui.push_id(("broken", &entry.name), |ui| {
                theme::card(p).stroke(egui::Stroke::new(1.0, p.warn)).show(ui, |ui| {
                    ui.set_width(ui.available_width());
                    ui.horizontal_wrapped(|ui| {
                        ui.label(RichText::new(&entry.name).family(theme::semibold()));
                        ui.label(RichText::new(t.cmd_hover_missing).color(p.warn));
                        let name = entry.name.trim();
                        if named_button(ui, t.edit, &fill(t.edit_named, &[("name", name)])).clicked() {
                            acts.push(Act::Edit(name.into()));
                        }
                        if named_button(ui, t.delete, &fill(t.delete_named, &[("name", name)])).clicked() {
                            acts.push(Act::Delete(name.into()));
                        }
                    });
                });
            });
        }
        ui.add_space(8.0);

        for act in acts {
            match act {
                Act::Show(choice, on) => {
                    let result = self.data.set_shown(&choice.target, on);
                    self.saved(result);
                }
                Act::Move(from, to) => {
                    let result = self.data.move_choice(from, to);
                    self.saved(result);
                }
                Act::Edit(name) => {
                    let form = self.form_for(&name);
                    self.browsers.start(form);
                }
                Act::Delete(name) => {
                    let result = self.data.delete_custom(&name);
                    if let Some(Some((index, entry))) = self.saved(result) {
                        if self.browsers.open.as_ref().is_some_and(|o| o.form.old.as_deref() == Some(&name)) {
                            self.browsers.open = None;
                        }
                        self.toast = Some(Toast {
                            text: fill(t.custom_deleted, &[("name", &entry.name)]),
                            undo: Undo::Custom { index, entry },
                        });
                    }
                }
            }
        }

        if self.browsers.open.is_some() {
            self.custom_form(ui);
        } else if ui.button(t.add_custom).clicked() {
            self.browsers.start(Form::default());
        }
    }

    #[allow(clippy::too_many_arguments)]
    fn browser_row(
        &mut self,
        ui: &mut egui::Ui,
        index: usize,
        count: usize,
        key: Option<usize>,
        choice: &Choice,
        shown: bool,
        columns: bool,
        acts: &mut Vec<Act>,
    ) {
        let t = self.t;
        let p = theme::palette(ui.ctx());
        let name = choice.label();
        let custom = choice.target.browser == CUSTOM;
        let picture = self.picture(ui.ctx(), choice);

        let (rect, _) = ui.allocate_exact_size(egui::vec2(ui.available_width(), ROW), egui::Sense::hover());
        ui.painter().rect(rect, 8, p.card_fill, egui::Stroke::new(1.0, p.border), egui::StrokeKind::Inside);
        let inner = rect.shrink2(egui::vec2(8.0, 4.0));
        let layout = egui::Layout::left_to_right(egui::Align::Center);
        // Named after the entry, so the keyboard focus moves with it.
        let id = egui::Id::new(("browser", choice.target.key()));
        let mut row = ui.new_child(egui::UiBuilder::new().id(id).max_rect(inner).layout(layout));
        let row = &mut row;
        row.spacing_mut().item_spacing.x = 6.0;

        let handle = row.add(
            egui::Label::new(RichText::new("\u{2261}").size(20.0).color(p.muted)).sense(egui::Sense::drag()),
        );
        handle.on_hover_cursor(egui::CursorIcon::Grab).on_hover_text(t.drag_hint).dnd_set_drag_payload(Dragged(index));
        let number = key.map(|n| n.to_string()).unwrap_or_default();
        row.add_sized([16.0, 20.0], egui::Label::new(RichText::new(number).color(p.muted)));
        let (spot, _) = row.allocate_exact_size(egui::vec2(32.0, 32.0), egui::Sense::hover());
        match picture {
            Some(texture) => egui::Image::new(&texture).paint_at(row, spot),
            None => {
                row.painter().circle_filled(spot.center(), 16.0, p.track);
                let letter = name.chars().next().unwrap_or('?').to_uppercase().to_string();
                let font = egui::FontId::new(15.0, theme::semibold());
                row.painter().text(spot.center(), egui::Align2::CENTER_CENTER, letter, font, p.text);
            }
        }

        let gap = row.spacing().item_spacing.x;
        let narrow = widgets::is_narrow(rect.width());
        let show = if narrow { "" } else { t.show };
        let mut buttons = widgets::width_of(row, show) + 24.0 + 2.0 * widgets::ICON + 3.0 * gap;
        if columns {
            buttons += widgets::row_button_width(row, narrow, t.edit)
                + widgets::row_button_width(row, narrow, t.delete)
                + 2.0 * gap;
        }
        let room = (row.available_width() - buttons - gap).max(60.0);
        row.allocate_ui_with_layout(egui::vec2(room, inner.height()), egui::Layout::top_down(egui::Align::Min), |ui| {
            ui.set_min_width(room);
            ui.spacing_mut().item_spacing.y = 0.0;
            let second = choice.email.as_deref();
            ui.add_space(if second.is_some() { 3.0 } else { 12.0 });
            let ink = if shown { p.text } else { p.muted };
            let title = RichText::new(&name).family(theme::semibold()).color(ink);
            ui.add(egui::Label::new(title).truncate()).on_hover_text(&name);
            if let Some(email) = second {
                ui.add(egui::Label::new(RichText::new(email).color(p.muted)).truncate()).on_hover_text(email);
            }
        });

        let mut on = shown;
        let check = row.checkbox(&mut on, show);
        let show_name = fill(t.show_named, &[("name", &name)]);
        check.widget_info(|| egui::WidgetInfo::selected(egui::WidgetType::Checkbox, true, on, &show_name));
        let check = check.on_hover_text(&show_name);
        follow_focus(&check);
        if check.changed() {
            acts.push(Act::Show(choice.clone(), on));
        }
        let up = icon_button(row, "\u{25B2}", &fill(t.move_up, &[("name", &name)]), index > 0);
        let down = icon_button(row, "\u{25BC}", &fill(t.move_down, &[("name", &name)]), index + 1 < count);
        follow_focus(&up);
        follow_focus(&down);
        if up.clicked() {
            acts.push(Act::Move(index, index - 1));
        }
        if down.clicked() {
            acts.push(Act::Move(index, index + 1));
        }
        if custom {
            let entry = choice.target.dir.clone().unwrap_or_default();
            let label = fill(t.edit_named, &[("name", &name)]);
            let edit = widgets::row_button(row, narrow, widgets::EDIT, t.edit, &label);
            let label = fill(t.delete_named, &[("name", &name)]);
            let delete = widgets::row_button(row, narrow, widgets::DELETE, t.delete, &label);
            follow_focus(&edit);
            follow_focus(&delete);
            if edit.clicked() {
                acts.push(Act::Edit(entry.clone()));
            }
            if delete.clicked() {
                acts.push(Act::Delete(entry));
            }
        }

        if let Some(pointer) = ui.ctx().pointer_latest_pos()
            && rect.expand2(egui::vec2(0.0, 2.0)).contains(pointer)
            && let Some(dragged) = egui::DragAndDrop::payload::<Dragged>(ui.ctx())
        {
            let below = pointer.y > rect.center().y;
            let y = if below { rect.bottom() + 2.0 } else { rect.top() - 2.0 };
            ui.painter().hline(rect.x_range(), y, egui::Stroke::new(2.0, p.accent));
            if ui.input(|i| i.pointer.any_released()) {
                let mut to = index + usize::from(below);
                if to > dragged.0 {
                    to -= 1;
                }
                if to != dragged.0 {
                    acts.push(Act::Move(dragged.0, to));
                }
                egui::DragAndDrop::clear_payload(ui.ctx());
            }
        }
    }

    fn custom_form(&mut self, ui: &mut egui::Ui) {
        let t = self.t;
        let p = theme::palette(ui.ctx());
        let Some(mut open) = self.browsers.open.take() else { return };
        let mut keep = true;
        let adding = open.form.old.is_none();
        widgets::section(ui, if adding { t.add_custom } else { t.custom_title }, |ui| {
            muted(ui, t.custom_intro);
            let name = widgets::field(ui, t.name_label, t.name_hint, &mut open.form.name, f32::INFINITY);
            if std::mem::take(&mut open.fresh) {
                name.request_focus();
                name.scroll_to_me(Some(egui::Align::TOP));
            }
            let label = muted(ui, t.program_label);
            ui.horizontal(|ui| {
                let browse = widgets::width_of(ui, t.browse) + ui.spacing().item_spacing.x;
                let width = (ui.available_width() - browse - 20.0).max(100.0);
                let hint = fill(t.program_hint, &[("example", r"C:\...\chrome.exe")]);
                ui.add(
                    egui::TextEdit::singleline(&mut open.form.exe)
                        .hint_text(hint)
                        .desired_width(width)
                        .margin(egui::Margin::symmetric(8, 6)),
                )
                .labelled_by(label.id);
                if ui.button(t.browse).clicked()
                    && let Some(path) = self.system.choose_program(self.window, t.browse_title, t.programs)
                {
                    if open.form.name.trim().is_empty()
                        && let Some(stem) = path.file_stem()
                    {
                        open.form.name = stem.to_string_lossy().into_owned();
                    }
                    open.form.exe = path.display().to_string();
                }
            });
            if is_batch(&open.form.exe) {
                ui.add(egui::Label::new(RichText::new(t.bat_warning).color(p.warn)).wrap());
            }
            let flags = fill(t.flags_hint, &[("example", "--user-data-dir=C:\\work")]);
            widgets::field(ui, t.flags_label, &flags, &mut open.form.args, f32::INFINITY);
            muted(ui, t.adv_note);
            if let Some(error) = &open.error {
                let words = match error {
                    CustomError::Name => t.err_name.to_owned(),
                    CustomError::Duplicate => t.err_dup.to_owned(),
                    CustomError::Program => t.err_exe.to_owned(),
                    CustomError::Save(e) => fill(t.save_failed, &[("err", e)]),
                };
                ui.label(RichText::new(words).color(p.error));
            }
            ui.horizontal(|ui| {
                if primary(ui, if adding { t.add } else { t.save }, true).clicked() {
                    let f = &open.form;
                    match self.data.save_custom(f.old.as_deref(), &f.name, &f.exe, &f.args) {
                        Ok(()) => keep = false,
                        Err(e) => open.error = Some(e),
                    }
                }
                if ui.button(t.cancel).clicked() {
                    keep = false;
                }
            });
        });
        if keep {
            self.browsers.open = Some(open);
        }
    }
}
