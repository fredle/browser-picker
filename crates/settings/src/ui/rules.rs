//! The Rules tab: add, test, and the list in the order it is followed.

use super::widgets::{self, follow_focus, icon_button, muted, primary};
use super::{App, Toast, Undo};
use crate::i18n::Texts;
use crate::model::words;
use crate::theme;
use browser_picker_core::lang::fill;
use browser_picker_core::link::Link;
use browser_picker_core::rules::{Inferred, Kind, Problem, Rule, RuleKey, Target, explain, infer, validate};
use eframe::egui::{self, RichText};

/// Every row is this tall, so rows out of sight need not be laid out.
const ROW: f32 = 54.0;
/// With more rules than this there is a filter box.
const FILTER_FROM: usize = 8;

struct Edit {
    old: Rule,
    kind: Kind,
    pattern: String,
    target: Target,
    /// Put the keyboard in it when it opens.
    fresh: bool,
}

impl Edit {
    fn changed(&self) -> bool {
        (&self.kind, self.pattern.as_str(), &self.target) != (&self.old.kind, self.old.pattern.as_str(), &self.old.target)
    }
}

/// What the "test a link" box said, and for what.
struct Tested {
    text: String,
    revision: u64,
    lines: Vec<(String, bool)>,
}

/// The row being dragged.
#[derive(Clone, Copy)]
struct Dragged(usize);

pub(super) struct RulesTab {
    pub(super) input: String,
    inferred: Inferred,
    /// 0 is what was suggested; the rest are its narrower alternatives.
    pick: usize,
    pub(super) target: Option<Target>,
    focus_input: bool,
    pub(super) filter: String,
    edit: Option<Edit>,
    test: String,
    tested: Option<Tested>,
}

impl RulesTab {
    pub(super) fn new(rule: Option<String>) -> RulesTab {
        let input = rule.unwrap_or_default();
        RulesTab {
            inferred: infer(&input),
            input,
            pick: 0,
            target: None,
            focus_input: true,
            filter: String::new(),
            edit: None,
            test: String::new(),
            tested: None,
        }
    }

    pub(super) fn prefill(&mut self, rule: String) {
        self.inferred = infer(&rule);
        self.input = rule;
        self.pick = 0;
        self.focus_input = true;
    }

    /// Closes an untouched edit; one with changes stays until saved or cancelled.
    pub(super) fn escape(&mut self) {
        if self.edit.as_ref().is_some_and(|e| !e.changed()) {
            self.edit = None;
        }
    }

    pub(super) fn typed(&self) -> Vec<&str> {
        let edit = self.edit.as_ref().map(|e| e.pattern.as_str());
        [self.input.as_str(), self.test.as_str(), self.filter.as_str()].into_iter().chain(edit).collect()
    }

    fn chosen(&self) -> (Kind, String) {
        match self.pick.checked_sub(1).and_then(|i| self.inferred.alternatives.get(i)) {
            Some(alternative) => alternative.clone(),
            None => (self.inferred.kind.clone(), self.inferred.pattern.clone()),
        }
    }
}

fn problem_words(t: &'static Texts, problem: Problem) -> Option<&'static str> {
    match problem {
        Problem::Empty => None,
        Problem::NotWeb => Some(t.not_web),
        Problem::NotAnAddress => Some(t.not_address),
    }
}

/// The answer for the test box; `true` marks a warning.
fn test_lines(app: &App, text: &str) -> Vec<(String, bool)> {
    let t = app.t;
    let data = &app.data;
    let explanation = match explain(text, &data.rules) {
        Ok(e) => e,
        Err(_) => {
            let problem = infer(text).problem.unwrap_or(Problem::NotAnAddress);
            return vec![(problem_words(t, problem).unwrap_or(t.not_address).into(), true)];
        }
    };
    let mut lines = Vec::new();
    if let Some(url) = &explanation.destination {
        lines.push((fill(t.test_destination, &[("url", url)]), false));
    }
    match &explanation.winner {
        Some(m) => {
            let gone = data.is_gone(&m.rule.target);
            let target = words::target(t, &data.catalog, &data.all, &m.rule.target);
            let what = words::rule(t, &m.rule.kind, &m.rule.pattern);
            let template = if gone { t.test_gone } else { t.test_wins };
            let n = (m.index + 1).to_string();
            lines.push((fill(template, &[("n", &n), ("what", &what), ("target", &target)]), gone));
        }
        None => lines.push((t.test_none.into(), false)),
    }
    if !explanation.also.is_empty() {
        let list: Vec<String> = explanation.also.iter().map(|i| (i + 1).to_string()).collect();
        lines.push((fill(t.test_also, &[("list", &list.join(", "))]), false));
    }
    let link = Link::parse(text).or_else(|_| Link::parse(&format!("https://{}", text.trim())));
    if data.settings.unwrap_wrapped_links && link.is_ok_and(|l| l.needs_resolver()) {
        lines.push((t.test_lookup.into(), false));
    }
    lines
}

/// A dropdown of everything a rule can open, and private mode next to it.
fn target_picker(app: &mut App, ui: &mut egui::Ui, salt: &str, target: &mut Target) {
    let t = app.t;
    let label = muted(ui, t.open_in);
    let shown = if target.browser.is_empty() {
        t.choose_target.to_owned()
    } else {
        let plain = Target { private: false, ..target.clone() };
        words::target(t, &app.data.catalog, &app.data.all, &plain)
    };
    let width = ui.available_width().min(320.0);
    ui.horizontal_wrapped(|ui| {
        egui::ComboBox::from_id_salt(salt)
            .width(width)
            .truncate()
            .selected_text(shown)
            .show_ui(ui, |ui| {
                for c in app.data.ordered() {
                    let on = c.target.browser == target.browser && c.target.dir == target.dir;
                    if ui.selectable_label(on, c.label()).clicked() {
                        *target = Target { private: target.private && c.private.is_some(), ..c.target };
                    }
                }
            })
            .response
            .labelled_by(label.id);
        let mode = app
            .data
            .all
            .iter()
            .find(|c| c.target.browser == target.browser)
            .and_then(|c| c.private);
        if let Some(mode) = mode {
            let text = fill(t.private_check, &[("mode", words::private_mode(t, &mode))]);
            ui.checkbox(&mut target.private, text);
        }
    });
}

impl App {
    pub(super) fn rules_tab(&mut self, ui: &mut egui::Ui) {
        let mut tab = std::mem::replace(&mut self.rules, RulesTab::new(None));
        self.add_card(ui, &mut tab);
        self.test_card(ui, &mut tab);
        self.rule_list(ui, &mut tab);
        self.rules = tab;
    }

    /// What a new rule opens unless told otherwise: the last pick, else the
    /// first browser in the list.
    fn usual_target(&self) -> Target {
        let shown: Vec<_> = self.data.ordered().into_iter().filter(|c| self.data.is_shown(&c.target)).collect();
        let last = self.data.state.last_used.as_ref();
        let found = last.and_then(|l| shown.iter().find(|c| c.target.browser == l.browser && c.target.dir == l.dir));
        found.or(shown.first()).map(|c| c.target.clone()).unwrap_or_default()
    }

    fn add_card(&mut self, ui: &mut egui::Ui, tab: &mut RulesTab) {
        let t = self.t;
        let p = theme::palette(ui.ctx());
        widgets::section(ui, "", |ui| {
            let title = ui.label(RichText::new(t.rule_input_label).size(16.0).family(theme::semibold()));
            let input = ui
                .add(
                    egui::TextEdit::singleline(&mut tab.input)
                        .hint_text(t.rule_input_hint)
                        .desired_width(f32::INFINITY)
                        .margin(egui::Margin::symmetric(8, 6)),
                )
                .labelled_by(title.id);
            if std::mem::take(&mut tab.focus_input) {
                input.request_focus();
            }
            if input.changed() {
                tab.inferred = infer(&tab.input);
                tab.pick = 0;
            }
            let enter = input.lost_focus() && ui.input(|i| i.key_pressed(egui::Key::Enter));
            if let Some(words) = tab.inferred.problem.and_then(|p| problem_words(t, p)) {
                ui.label(RichText::new(words).color(p.error));
            }
            let valid = tab.inferred.is_valid();
            if !valid {
                return;
            }
            if tab.inferred.alternatives.is_empty() {
                let words = words::rule(t, &tab.inferred.kind, &tab.inferred.pattern);
                ui.label(fill(t.will_match, &[("what", &words)]));
            } else {
                muted(ui, t.match_label);
                let own = (tab.inferred.kind.clone(), tab.inferred.pattern.clone());
                let all = std::iter::once(own).chain(tab.inferred.alternatives.clone());
                for (i, (kind, pattern)) in all.enumerate() {
                    ui.radio_value(&mut tab.pick, i, words::rule(t, &kind, &pattern));
                }
            }
            let mut target = tab.target.clone().unwrap_or_else(|| self.usual_target());
            let before = target.clone();
            target_picker(self, ui, "new-target", &mut target);
            if target != before {
                tab.target = Some(target.clone());
            }
            ui.add_space(4.0);
            let ready = !target.browser.is_empty();
            let clicked = primary(ui, t.add, ready).clicked();
            if ready && (clicked || enter) {
                self.add_rule(tab, target);
            }
        });
    }

    fn add_rule(&mut self, tab: &mut RulesTab, target: Target) {
        let t = self.t;
        let (kind, pattern) = tab.chosen();
        let rule = Rule::new(kind, &pattern, target);
        let (key, words) = (rule.key(), words::rule(t, &rule.kind, &rule.pattern));
        let result = self.data.add_rule(rule);
        let Some(added) = self.saved(result) else { return };
        let template = if added.replaced.is_empty() { t.rule_added } else { t.rule_replaced };
        self.toast = Some(Toast {
            text: fill(template, &[("what", &words)]),
            undo: Undo::Added { key, replaced: added.replaced },
        });
        tab.prefill(String::new());
        tab.target = None;
        self.good_moment();
    }

    fn test_card(&mut self, ui: &mut egui::Ui, tab: &mut RulesTab) {
        let t = self.t;
        let p = theme::palette(ui.ctx());
        widgets::section(ui, "", |ui| {
            let title = ui.label(RichText::new(t.test_title).size(16.0).family(theme::semibold()));
            ui.add(
                egui::TextEdit::singleline(&mut tab.test)
                    .hint_text(t.test_hint)
                    .desired_width(f32::INFINITY)
                    .margin(egui::Margin::symmetric(8, 6)),
            )
            .labelled_by(title.id);
            if tab.test.trim().is_empty() {
                return;
            }
            let fresh = tab.tested.as_ref().is_some_and(|c| c.text == tab.test && c.revision == self.data.revision);
            if !fresh {
                tab.tested = Some(Tested {
                    text: tab.test.clone(),
                    revision: self.data.revision,
                    lines: test_lines(self, &tab.test),
                });
            }
            for (line, warn) in &tab.tested.as_ref().expect("just made").lines {
                let colour = if *warn { p.warn } else { p.text };
                ui.add(egui::Label::new(RichText::new(line).color(colour)).wrap());
            }
        });
    }

    fn rule_list(&mut self, ui: &mut egui::Ui, tab: &mut RulesTab) {
        let t = self.t;
        ui.horizontal_wrapped(|ui| {
            ui.label(RichText::new(t.rules_heading).size(16.0).family(theme::semibold()));
            muted(ui, t.rules_order);
        });
        if self.data.rules.is_empty() {
            widgets::section(ui, t.no_rules, |ui| {
                muted(ui, t.empty_body);
                muted(ui, &fill(t.rules_intro, &[("key", browser_picker_core::bypass::KEY_NAME)]));
            });
            return;
        }
        let many = self.data.rules.len() > FILTER_FROM;
        if many {
            let filter = ui.add(
                egui::TextEdit::singleline(&mut tab.filter)
                    .hint_text(t.filter_hint)
                    .desired_width(f32::INFINITY)
                    .margin(egui::Margin::symmetric(8, 6)),
            );
            ui.ctx().accesskit_node_builder(filter.id, |node| node.set_label(t.filter_hint));
        }
        let needle = if many { tab.filter.trim().to_lowercase() } else { String::new() };
        let data = &self.data;
        let shown: Vec<usize> = (0..data.rules.len())
            .filter(|&i| {
                let rule = &data.rules[i];
                needle.is_empty()
                    || rule.pattern.to_lowercase().contains(&needle)
                    || words::target(t, &data.catalog, &data.all, &rule.target).to_lowercase().contains(&needle)
            })
            .collect();
        if shown.is_empty() {
            muted(ui, t.no_filter_match);
        }

        ui.spacing_mut().item_spacing.y = 4.0;
        let step = ROW + ui.spacing().item_spacing.y;
        // Reordering only makes sense with every rule in view.
        let movable = needle.is_empty();
        let mut moves: Option<(RuleKey, usize)> = None;
        let mut removed: Option<RuleKey> = None;
        for index in shown {
            let rule = self.data.rules[index].clone();
            if tab.edit.as_ref().is_some_and(|e| e.old.key() == rule.key()) {
                self.edit_row(ui, tab);
                continue;
            }
            let top = ui.cursor().top();
            let clip = ui.clip_rect();
            // A few rows beyond the edge, for Tab to move into.
            if top + ROW < clip.top() - 3.0 * step || top > clip.bottom() + 3.0 * step {
                ui.allocate_space(egui::vec2(ui.available_width(), ROW));
                continue;
            }
            self.rule_row(ui, tab, index, &rule, movable, &mut moves, &mut removed);
        }
        // Keep scrolling while a row is dragged to an edge.
        if egui::DragAndDrop::has_payload_of_type::<Dragged>(ui.ctx())
            && let Some(at) = ui.ctx().pointer_latest_pos()
        {
            let clip = ui.clip_rect();
            let delta = if at.y < clip.top() + 30.0 {
                12.0
            } else if at.y > clip.bottom() - 30.0 {
                -12.0
            } else {
                0.0
            };
            if delta != 0.0 {
                ui.scroll_with_delta(egui::vec2(0.0, delta));
                ui.ctx().request_repaint();
            }
        }
        if let Some((key, to)) = moves {
            let result = self.data.move_rule(&key, to);
            self.saved(result);
        }
        if let Some(key) = removed {
            let result = self.data.remove_rule(&key);
            if let Some(Some((index, rule))) = self.saved(result) {
                let words = words::rule(t, &rule.kind, &rule.pattern);
                self.toast =
                    Some(Toast { text: fill(t.rule_deleted, &[("what", &words)]), undo: Undo::Rule { index, rule } });
            }
        }
    }

    #[allow(clippy::too_many_arguments)]
    fn rule_row(
        &mut self,
        ui: &mut egui::Ui,
        tab: &mut RulesTab,
        index: usize,
        rule: &Rule,
        movable: bool,
        moves: &mut Option<(RuleKey, usize)>,
        removed: &mut Option<RuleKey>,
    ) {
        let t = self.t;
        let p = theme::palette(ui.ctx());
        let words = words::rule(t, &rule.kind, &rule.pattern);
        let target = words::target(t, &self.data.catalog, &self.data.all, &rule.target);
        let gone = self.data.is_gone(&rule.target);
        let count = self.data.rules.len();

        let (rect, _) = ui.allocate_exact_size(egui::vec2(ui.available_width(), ROW), egui::Sense::hover());
        let line = if gone { p.warn } else { p.border };
        ui.painter().rect(rect, 8, p.card_fill, egui::Stroke::new(1.0, line), egui::StrokeKind::Inside);
        let inner = rect.shrink2(egui::vec2(8.0, 4.0));
        let layout = egui::Layout::left_to_right(egui::Align::Center);
        // Named after the rule, so the keyboard focus moves with it.
        let id = egui::Id::new(("rule", rule.kind.as_str(), &rule.pattern));
        let mut row = ui.new_child(egui::UiBuilder::new().id(id).max_rect(inner).layout(layout));
        let ui_row = &mut row;
        ui_row.spacing_mut().item_spacing.x = 6.0;

        let handle = ui_row.add_enabled(
            movable,
            egui::Label::new(RichText::new("\u{2261}").size(20.0).color(p.muted)).sense(egui::Sense::drag()),
        );
        let handle = handle.on_hover_cursor(egui::CursorIcon::Grab).on_hover_text(t.drag_hint);
        handle.dnd_set_drag_payload(Dragged(index));
        ui_row.add_sized([28.0, 20.0], egui::Label::new(RichText::new(format!("{}.", index + 1)).color(p.muted)));

        // Buttons are measured so the words get exactly what is left.
        let gap = ui_row.spacing().item_spacing.x;
        let narrow = widgets::is_narrow(rect.width());
        let buttons = 2.0 * widgets::ICON
            + widgets::row_button_width(ui_row, narrow, t.edit)
            + widgets::row_button_width(ui_row, narrow, t.delete)
            + 4.0 * gap;
        let room = (ui_row.available_width() - buttons).max(60.0);
        ui_row.allocate_ui_with_layout(egui::vec2(room, inner.height()), egui::Layout::top_down(egui::Align::Min), |ui| {
            ui.set_min_width(room);
            ui.spacing_mut().item_spacing.y = 0.0;
            ui.spacing_mut().interact_size.y = 18.0;
            ui.add_space(3.0);
            ui.add(egui::Label::new(RichText::new(&words).family(theme::semibold())).truncate()).on_hover_text(&words);
            ui.horizontal(|ui| {
                if gone {
                    let another = widgets::width_of(ui, t.choose_another);
                    ui.scope(|ui| {
                        ui.set_max_width((ui.available_width() - another).max(40.0));
                        ui.add(egui::Label::new(RichText::new(&target).color(p.warn)).truncate())
                            .on_hover_text(t.target_gone);
                    });
                    let name = fill(t.choose_named, &[("name", &words)]);
                    let choose = widgets::link(ui, t.choose_another);
                    choose.widget_info(|| egui::WidgetInfo::labeled(egui::WidgetType::Button, true, &name));
                    follow_focus(&choose);
                    if choose.clicked() {
                        tab.edit = Some(edit_of(rule));
                    }
                } else {
                    ui.add(egui::Label::new(RichText::new(&target).color(p.muted)).truncate()).on_hover_text(&target);
                }
            });
        });

        let up = icon_button(ui_row, "\u{25B2}", &fill(t.move_up, &[("name", &words)]), movable && index > 0);
        let down =
            icon_button(ui_row, "\u{25BC}", &fill(t.move_down, &[("name", &words)]), movable && index + 1 < count);
        let name = fill(t.edit_named, &[("name", &words)]);
        let edit = widgets::row_button(ui_row, narrow, widgets::EDIT, t.edit, &name);
        let name = fill(t.delete_named, &[("name", &words)]);
        let delete = widgets::row_button(ui_row, narrow, widgets::DELETE, t.delete, &name);
        for response in [&up, &down, &edit, &delete] {
            follow_focus(response);
        }
        if up.clicked() {
            *moves = Some((rule.key(), index - 1));
        }
        if down.clicked() {
            *moves = Some((rule.key(), index + 1));
        }
        if edit.clicked() {
            tab.edit = Some(edit_of(rule));
        }
        if delete.clicked() {
            *removed = Some(rule.key());
        }

        // Somewhere to drop a dragged row: above or below this one.
        if let Some(pointer) = ui.ctx().pointer_latest_pos()
            && rect.expand2(egui::vec2(0.0, 2.0)).contains(pointer)
            && ui.clip_rect().contains(pointer)
            && let Some(dragged) = egui::DragAndDrop::payload::<Dragged>(ui.ctx())
        {
            let below = pointer.y > rect.center().y;
            let y = if below { rect.bottom() + 2.0 } else { rect.top() - 2.0 };
            ui.painter().hline(rect.x_range(), y, egui::Stroke::new(2.0, p.accent));
            if ui.input(|i| i.pointer.any_released()) {
                let from = dragged.0;
                let mut to = index + usize::from(below);
                if to > from {
                    to -= 1;
                }
                if to != from && from < count {
                    *moves = Some((self.data.rules[from].key(), to));
                }
                egui::DragAndDrop::clear_payload(ui.ctx());
            }
        }
    }

    fn edit_row(&mut self, ui: &mut egui::Ui, tab: &mut RulesTab) {
        let t = self.t;
        let Some(mut edit) = tab.edit.take() else { return };
        let p = theme::palette(ui.ctx());
        let mut keep = true;
        theme::card(p).stroke(egui::Stroke::new(1.0, p.accent)).show(ui, |ui| {
            ui.set_width(ui.available_width());
            ui.spacing_mut().item_spacing.y = 6.0;
            let pattern = widgets::field(ui, t.pattern_label, "", &mut edit.pattern, f32::INFINITY);
            if std::mem::take(&mut edit.fresh) {
                pattern.request_focus();
                pattern.scroll_to_me(Some(egui::Align::Center));
            }
            let enter = pattern.lost_focus() && ui.input(|i| i.key_pressed(egui::Key::Enter));
            let label = muted(ui, t.match_label);
            let width = ui.available_width().min(420.0);
            egui::ComboBox::from_id_salt("edit-kind")
                .width(width)
                .truncate()
                .selected_text(words::rule(t, &edit.kind, edit.pattern.trim()))
                .show_ui(ui, |ui| {
                    for kind in [Kind::Site, Kind::Domain, Kind::Pattern, Kind::Url] {
                        let words = words::rule(t, &kind, edit.pattern.trim());
                        ui.selectable_value(&mut edit.kind, kind, words);
                    }
                })
                .response
                .labelled_by(label.id);
            target_picker(self, ui, "edit-target", &mut edit.target);
            if self.data.is_gone(&edit.target) {
                ui.label(RichText::new(t.target_gone).color(p.warn));
            }
            let problem = validate(&edit.kind, &edit.pattern);
            if let Some(problem) = problem {
                let words = problem_words(t, problem).unwrap_or(t.not_address);
                ui.label(RichText::new(words).color(p.error));
            }
            ui.horizontal(|ui| {
                let save = primary(ui, t.save, problem.is_none()).clicked();
                if problem.is_none() && (save || enter) {
                    // A pasted address for a site rule becomes its site.
                    let mut text = edit.pattern.trim().to_owned();
                    if edit.kind == Kind::Site {
                        let inferred = infer(&text);
                        if inferred.is_valid() && inferred.kind == Kind::Site {
                            text = inferred.pattern;
                        }
                    }
                    let new = Rule::new(edit.kind.clone(), &text, edit.target.clone());
                    let result = self.data.update_rule(&edit.old.key(), new);
                    keep = self.saved(result).is_none();
                }
                if ui.button(t.cancel).clicked() {
                    keep = false;
                }
            });
        });
        if keep {
            tab.edit = Some(edit);
        }
    }
}

fn edit_of(rule: &Rule) -> Edit {
    Edit {
        old: rule.clone(),
        kind: rule.kind.clone(),
        pattern: rule.pattern.clone(),
        target: rule.target.clone(),
        fresh: true,
    }
}
