//! The settings window: rules, default-browser setup guide, custom browsers.
//!
//! Moved over from the single-program version so that it runs on the new
//! core; the redesign replaces it.

use crate::i18n::t;
use crate::{monitor, theme};
use browser_picker_core::browsers::{self, CUSTOM, Catalog, Roots};
use browser_picker_core::default_browser as db;
use browser_picker_core::lang::{Lang, fill, runs};
use browser_picker_core::rules::{Kind, Rule, RuleKey, Target, infer};
use browser_picker_core::settings::{CustomBrowser, Settings};
use browser_picker_core::state::State;
use browser_picker_core::store::Store;
use browser_picker_core::{bypass, registration};
use eframe::egui;
use std::time::{Duration, Instant};

const RULES_W: f32 = 540.0;
const RULES_H: f32 = 580.0;
/// The app's Microsoft Store ID, for the "Rate it on the Store" line (src/rate.rs).
const STORE_ID: &str = "XP8C1R1TMPBW1L";
const PAD: f32 = 16.0;

#[derive(PartialEq, Eq, Clone, Copy)]
pub enum Screen {
    Rules,
    /// Custom browser entries. Reached only from a small footer button on
    /// the rules screen, so everyday users never meet it.
    Advanced,
}

pub fn run(link: Option<String>) -> eframe::Result<()> {
    let (w, h) = (RULES_W, RULES_H);

    let mut viewport = egui::ViewportBuilder::default()
        .with_title("Browser Picker")
        .with_inner_size([w, h])
        .with_resizable(false);
    if let Some(pos) = monitor::centered_pos(w, h) {
        viewport = viewport.with_position(pos);
    }

    // DX12 only: the default also probes OpenGL/Vulkan, and AMD's OpenGL driver
    // (atio6axx.dll) access-violates at startup on some machines, which killed
    // the process before any window appeared.
    let mut wgpu_options = eframe::egui_wgpu::WgpuConfiguration::default();
    if let eframe::egui_wgpu::WgpuSetup::CreateNew(setup) = &mut wgpu_options.wgpu_setup {
        setup.instance_descriptor.backends = eframe::wgpu::Backends::DX12;
        // A form with text: no reason to wake a laptop's big graphics chip.
        setup.power_preference = eframe::wgpu::PowerPreference::LowPower;
    }
    let options = eframe::NativeOptions {
        viewport,
        wgpu_options,
        ..Default::default()
    };

    eframe::run_native(
        "Browser Picker",
        options,
        Box::new(move |cc| Ok(Box::new(App::new(cc, link)))),
    )
}

/// Something a rule can open, as listed in the form.
struct Openable {
    label: String,
    target: Target,
    exe: Option<std::path::PathBuf>,
}

/// Every profile, and each browser's private mode after its profiles.
fn openables(settings: &Settings) -> Vec<Openable> {
    let catalog: Catalog = browsers::discover(&Roots::system(), settings);
    let choices = catalog.all();
    let mut out = Vec::new();
    for b in &catalog.browsers {
        for c in choices
            .iter()
            .filter(|c| c.target.browser == b.id && c.browser_name == b.name)
        {
            out.push(Openable {
                label: c.label(),
                target: c.target.clone(),
                exe: Some(c.exe.clone()),
            });
        }
        if let Some(mode) = b.private {
            out.push(Openable {
                label: format!("{} \u{2014} {}", b.name, mode.name),
                target: Target::private(&b.id),
                exe: Some(b.exe.clone()),
            });
        }
    }
    out
}

pub struct App {
    screen: Screen,
    store: Store,
    openables: Vec<Openable>,
    rules: Vec<Rule>,
    bold: egui::FontFamily,

    form_pattern: String,
    form_kind: Kind,
    form_target: usize,
    /// The rule being edited.
    editing: Option<RuleKey>,

    status: db::Status,
    status_checked: Instant,
    default_name: Option<String>,

    fit: monitor::FitToScreen,

    settings: Settings,
    state: State,

    /// Checked once per window.
    update_checked: bool,
    update_check_rx: Option<std::sync::mpsc::Receiver<Option<velopack::UpdateInfo>>>,
    update_available: Option<velopack::UpdateInfo>,
    update_applying: bool,
    update_apply_rx: Option<std::sync::mpsc::Receiver<Result<(), String>>>,
    update_apply_error: Option<String>,
    version: String,
    /// The "Rate it on the Store" line (src/rate.rs).
    rate: crate::rate::RatePrompt,
    /// "What would make this better?" (src/feedback.rs).
    feedback: crate::feedback::Feedback,

    adv_name: String,
    adv_exe: String,
    adv_args: String,
    adv_error: Option<String>,
}

impl App {
    fn new(cc: &eframe::CreationContext<'_>, link: Option<String>) -> Self {
        let bold = install_fonts(&cc.egui_ctx);
        apply_visuals(&cc.egui_ctx);
        let store = Store::open();
        let settings = store.settings().value;
        let mut app = Self {
            screen: Screen::Rules,
            openables: openables(&settings),
            rules: store.rules().value,
            state: store.state().value,
            store,
            bold,
            form_pattern: link.map(|l| infer(&l).pattern).unwrap_or_default(),
            form_kind: Kind::Site,
            form_target: 0,
            editing: None,
            status: db::status(),
            status_checked: Instant::now(),
            default_name: db::current_default_name(),
            fit: monitor::FitToScreen::new(),
            settings,
            update_checked: false,
            update_check_rx: None,
            update_available: None,
            update_applying: false,
            update_apply_rx: None,
            update_apply_error: None,
            version: crate::update::current_version(),
            rate: Default::default(),
            feedback: {
                let mut f = crate::feedback::Feedback::default();
                f.set_texts(crate::feedback_i18n::feedback_texts(Lang::system()));
                f
            },
            adv_name: String::new(),
            adv_exe: String::new(),
            adv_args: String::new(),
            adv_error: None,
        };
        app.start_update_check();
        app
    }

    /// Saves the rating bookkeeping without touching anything else.
    fn save_rate(&mut self) {
        let rate = self.state.rate.clone();
        let _ = self.store.update_state(|s| s.rate = rate);
    }

    /// Kick off a background update check the first time the rules screen is
    /// reached. Silent: an offline
    /// check, or a dev build with nothing for `UpdateManager` to find, just
    /// leaves `update_available` as `None`.
    fn start_update_check(&mut self) {
        if self.update_checked {
            return;
        }
        self.update_checked = true;
        let (tx, rx) = std::sync::mpsc::channel();
        std::thread::spawn(move || {
            let _ = tx.send(crate::update::check());
        });
        self.update_check_rx = Some(rx);
    }

    fn poll_update(&mut self, ctx: &egui::Context) {
        if let Some(rx) = &self.update_check_rx {
            match rx.try_recv() {
                Ok(info) => {
                    // The popup reads this to mention the new version.
                    let version = info.as_ref().map(|i| i.TargetFullRelease.Version.clone());
                    if self.state.update_available != version {
                        self.state.update_available = version.clone();
                        let _ = self.store.update_state(|s| s.update_available = version);
                    }
                    self.update_available = info;
                    self.update_check_rx = None;
                }
                Err(std::sync::mpsc::TryRecvError::Empty) => {
                    ctx.request_repaint_after(Duration::from_millis(600));
                }
                Err(std::sync::mpsc::TryRecvError::Disconnected) => {
                    self.update_check_rx = None;
                }
            }
        }
        if let Some(rx) = &self.update_apply_rx {
            match rx.try_recv() {
                Ok(Ok(())) => {} // process is about to be replaced
                Ok(Err(e)) => {
                    self.update_applying = false;
                    self.update_apply_error = Some(e);
                    self.update_apply_rx = None;
                }
                Err(std::sync::mpsc::TryRecvError::Empty) => {
                    ctx.request_repaint_after(Duration::from_millis(600));
                }
                Err(std::sync::mpsc::TryRecvError::Disconnected) => {
                    self.update_applying = false;
                    self.update_apply_rx = None;
                }
            }
        }
    }

    fn apply_update(&mut self) {
        let Some(info) = self.update_available.clone() else {
            return;
        };
        self.update_applying = true;
        self.update_apply_error = None;
        let (tx, rx) = std::sync::mpsc::channel();
        std::thread::spawn(move || {
            let _ = tx.send(crate::update::install_and_restart(&info));
        });
        self.update_apply_rx = Some(rx);
    }

    fn font(&self, size: f32, bold: bool) -> egui::FontId {
        egui::FontId::new(
            size,
            if bold {
                self.bold.clone()
            } else {
                egui::FontFamily::Proportional
            },
        )
    }

    /// Re-read the association from the registry now and then, so the banner
    /// updates by itself once the user comes back from Windows Settings.
    fn refresh_status(&mut self, ctx: &egui::Context) {
        if self.status_checked.elapsed() > Duration::from_millis(300) {
            self.status = db::status();
            self.default_name = db::current_default_name();
            self.status_checked = Instant::now();
        }
        if !self.status.is_ok() {
            ctx.request_repaint_after(Duration::from_millis(300));
        }
    }

    fn go_to(&mut self, screen: Screen) {
        self.screen = screen;
        self.fit.recheck();
    }

    fn begin_edit(&mut self, rule: &Rule) {
        self.form_pattern = rule.pattern.clone();
        self.form_kind = rule.kind.clone();
        if let Some(at) = self.openables.iter().position(|o| o.target == rule.target) {
            self.form_target = at;
        }
        self.editing = Some(rule.key());
    }

    fn cancel_edit(&mut self) {
        self.editing = None;
        self.form_pattern.clear();
        self.form_kind = Kind::Site;
    }

    fn is_editing(&self, rule: &Rule) -> bool {
        self.editing.as_ref() == Some(&rule.key())
    }

    fn label_for_rule(&self, rule: &Rule) -> String {
        let target = &rule.target;
        match self.openables.iter().find(|o| o.target == *target) {
            Some(o) => o.label.clone(),
            None if target.browser == CUSTOM => fill(
                t().rule_not_found,
                &[("name", target.dir.as_deref().unwrap_or(t().custom_browser))],
            ),
            None => fill(t().rule_not_installed, &[("name", &target.browser)]),
        }
    }

    // ── Rules manager ─────────────────────────────────────────────────────

    fn setup_banner(&mut self, ui: &mut egui::Ui) {
        let missing = db::missing_schemes();
        let current = self.default_name.clone();

        let (accent, title, body) = match self.status {
            db::Status::Default => (
                theme::OK,
                t().banner_default_title.to_string(),
                t().banner_default_body.to_string(),
            ),
            db::Status::Partial => {
                // Partial always means exactly one scheme, but never build a
                // sentence with a hole in it if that ever changes.
                let body = match (&current, missing.is_empty()) {
                    (Some(owner), false) => fill(
                        t().banner_partial_body,
                        &[("schemes", &missing.join("/")), ("owner", owner)],
                    ),
                    _ => t().banner_partial_body_unknown.to_string(),
                };
                (theme::WARN, t().banner_partial_title.to_string(), body)
            }
            db::Status::NotDefault => match current.clone() {
                Some(name) => (
                    theme::WARN,
                    fill(t().banner_other_title, &[("name", &name)]),
                    t().banner_other_body.to_string(),
                ),
                None => (
                    theme::WARN,
                    t().banner_none_title.to_string(),
                    t().banner_none_body.to_string(),
                ),
            },
            db::Status::NotRegistered => (
                theme::BAD,
                t().banner_unreg_title.to_string(),
                t().banner_unreg_body.to_string(),
            ),
        };

        let frame = egui::Frame {
            fill: theme::BG_CARD,
            inner_margin: egui::Margin::same(12),
            corner_radius: egui::CornerRadius::same(theme::RADIUS_CARD),
            stroke: egui::Stroke::new(1.0, theme::BORDER),
            ..Default::default()
        };

        frame.show(ui, |ui| {
            ui.set_width(ui.available_width());
            ui.horizontal(|ui| {
                let dot = ui.allocate_space(egui::vec2(10.0, 10.0)).1;
                ui.painter().circle_filled(dot.center(), 4.0, accent);
                ui.label(
                    egui::RichText::new(title)
                        .color(theme::FG)
                        .font(self.font(11.5, true)),
                );
            });
            ui.add_space(2.0);
            ui.label(
                egui::RichText::new(body)
                    .color(theme::FG_DIM)
                    .font(self.font(10.5, false)),
            );

            if self.status.is_ok() {
                return;
            }

            ui.add_space(8.0);
            if self.status == db::Status::NotRegistered {
                self.step(ui, 1, &runs(t().register_step1));
                self.step(ui, 2, &runs(t().register_step2));
                ui.add_space(8.0);
                ui.horizontal(|ui| {
                    if ui.button(t().register_now).clicked() {
                        let _ = registration::register();
                        self.status = db::status();
                        self.status_checked = Instant::now();
                    }
                });
            } else {
                ui.label(
                    egui::RichText::new(t().confirm_intro)
                        .color(theme::FG_DIM)
                        .font(self.font(10.5, false)),
                );
                ui.add_space(4.0);
                self.step(ui, 1, &runs(t().settings_step1));
                self.step(ui, 2, &runs(t().settings_step2));
                self.step(ui, 3, &runs(t().settings_step3));
                ui.add_space(8.0);
                ui.horizontal(|ui| {
                    let open = egui::Button::new(
                        egui::RichText::new(t().open_settings)
                            .color(egui::Color32::WHITE)
                            .font(self.font(11.0, true)),
                    )
                    .fill(theme::ACCENT);
                    if ui.add(open).clicked() {
                        db::open_default_apps_settings();
                    }
                });
                ui.add_space(6.0);
                ui.label(
                    egui::RichText::new(t().older_windows)
                        .color(theme::FG_DIM)
                        .font(self.font(9.5, false)),
                );
            }
        });
    }

    /// One numbered setup step; `parts` are (text, emphasised) runs so the
    /// words to look for on the Windows page stand out.
    fn step(&self, ui: &mut egui::Ui, n: usize, parts: &[(&str, bool)]) {
        ui.horizontal_wrapped(|ui| {
            ui.spacing_mut().item_spacing.x = 0.0;
            ui.label(
                egui::RichText::new(format!("{n}.  "))
                    .color(theme::FG_DIM)
                    .font(self.font(10.5, true)),
            );
            for (text, bold) in parts {
                ui.label(
                    egui::RichText::new(*text)
                        .color(if *bold { theme::FG } else { theme::FG_DIM })
                        .font(self.font(10.5, *bold)),
                );
            }
        });
    }

    fn update_banner(&mut self, ui: &mut egui::Ui) {
        let frame = egui::Frame {
            fill: theme::BG_CARD,
            inner_margin: egui::Margin::same(12),
            corner_radius: egui::CornerRadius::same(theme::RADIUS_CARD),
            stroke: egui::Stroke::new(1.0, theme::ACCENT),
            ..Default::default()
        };
        let mut apply_clicked = false;
        frame.show(ui, |ui| {
            ui.set_width(ui.available_width());
            if let Some(err) = &self.update_apply_error {
                ui.label(
                    egui::RichText::new(fill(t().update_failed, &[("err", err)]))
                        .color(theme::BAD)
                        .font(self.font(11.0, false)),
                );
                return;
            }
            let Some(info) = &self.update_available else {
                return;
            };
            ui.horizontal(|ui| {
                ui.label(
                    egui::RichText::new(fill(
                        t().update_available,
                        &[("version", &info.TargetFullRelease.Version)],
                    ))
                    .color(theme::FG)
                    .font(self.font(11.5, true)),
                );
                ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                    let label = if self.update_applying {
                        t().updating
                    } else {
                        t().update_restart
                    };
                    if ui
                        .add_enabled(!self.update_applying, egui::Button::new(label))
                        .clicked()
                    {
                        apply_clicked = true;
                    }
                });
            });
        });
        if apply_clicked {
            self.apply_update();
        }
    }

    fn rules_screen(&mut self, ui: &mut egui::Ui, ctx: &egui::Context) {
        ui.add_space(12.0);
        ui.label(
            egui::RichText::new(t().rules_title)
                .color(theme::FG)
                .font(self.font(15.0, true)),
        );
        ui.add_space(2.0);
        ui.label(
            egui::RichText::new(fill(t().rules_intro, &[("key", bypass::KEY_NAME)]))
                .color(theme::FG_DIM)
                .font(self.font(10.5, false)),
        );

        ui.add_space(10.0);
        self.setup_banner(ui);
        ui.add_space(10.0);

        if self.update_available.is_some() || self.update_apply_error.is_some() {
            self.update_banner(ui);
            ui.add_space(10.0);
        }

        let mut unwrap_enabled = self.settings.unwrap_wrapped_links;
        if ui
            .checkbox(
                &mut unwrap_enabled,
                egui::RichText::new(t().unwrap_label)
                    .font(self.font(11.0, false))
                    .color(theme::FG),
            )
            .on_hover_text(t().unwrap_hover)
            .changed()
        {
            if let Ok((saved, ())) = self
                .store
                .update_settings(|s| s.unwrap_wrapped_links = unwrap_enabled)
            {
                self.settings = saved;
            }
        }
        ui.add_space(10.0);

        // Existing rules
        let mut remove: Option<RuleKey> = None;
        let mut edit_request: Option<Rule> = None;
        egui::ScrollArea::vertical()
            .max_height(210.0)
            .scroll_bar_visibility(egui::scroll_area::ScrollBarVisibility::VisibleWhenNeeded)
            .auto_shrink([false, true])
            .show(ui, |ui| {
                if self.rules.is_empty() {
                    ui.label(
                        egui::RichText::new(t().no_rules)
                            .color(theme::FG_DIM)
                            .font(self.font(11.0, false)),
                    );
                }
                for rule in self.rules.clone() {
                    let editing_this = self.is_editing(&rule);
                    let frame = egui::Frame {
                        fill: if editing_this {
                            theme::BG_HOVER
                        } else {
                            theme::BG_CARD
                        },
                        inner_margin: egui::Margin::symmetric(10, 8),
                        corner_radius: egui::CornerRadius::same(theme::RADIUS_SMALL),
                        stroke: egui::Stroke::new(
                            1.0,
                            if editing_this {
                                theme::ACCENT
                            } else {
                                theme::BORDER
                            },
                        ),
                        ..Default::default()
                    };
                    frame.show(ui, |ui| {
                        ui.set_width(ui.available_width());
                        ui.horizontal(|ui| {
                            let kind = match &rule.kind {
                                Kind::Site | Kind::Domain => t().kind_domain,
                                Kind::Pattern => t().kind_pattern,
                                Kind::Url => t().kind_url,
                                Kind::Other(other) => other,
                            };
                            ui.label(
                                egui::RichText::new(format!("[{kind}]"))
                                    .color(theme::FG_DIM)
                                    .font(self.font(10.0, false)),
                            );
                            ui.label(
                                egui::RichText::new(&rule.pattern)
                                    .color(theme::FG)
                                    .font(self.font(11.0, true)),
                            );
                            ui.label(
                                egui::RichText::new(format!(
                                    "\u{2192} {}",
                                    self.label_for_rule(&rule)
                                ))
                                .color(theme::FG_DIM)
                                .font(self.font(11.0, false)),
                            );
                            ui.with_layout(
                                egui::Layout::right_to_left(egui::Align::Center),
                                |ui| {
                                    if ui
                                        .button(
                                            egui::RichText::new("\u{d7}")
                                                .font(self.font(13.0, true))
                                                .color(theme::FG_DIM),
                                        )
                                        .clicked()
                                    {
                                        remove = Some(rule.key());
                                    }
                                    if ui
                                        .button(
                                            egui::RichText::new(if editing_this {
                                                t().editing
                                            } else {
                                                t().edit
                                            })
                                            .font(self.font(10.0, false))
                                            .color(
                                                if editing_this {
                                                    theme::FG
                                                } else {
                                                    theme::FG_DIM
                                                },
                                            ),
                                        )
                                        .clicked()
                                    {
                                        edit_request = Some(rule.clone());
                                    }
                                },
                            );
                        });
                    });
                    ui.add_space(3.0);
                }
            });

        if let Some(key) = remove {
            if let Ok((rules, _)) = self.store.remove_rule(&key) {
                self.rules = rules;
            }
            if self.editing.as_ref() == Some(&key) {
                self.cancel_edit();
            }
        }
        if let Some(rule) = edit_request {
            self.begin_edit(&rule);
        }

        ui.add_space(10.0);
        separator(ui);
        ui.add_space(10.0);

        // Add / edit rule
        let editing = self.editing.clone();
        ui.label(
            egui::RichText::new(if editing.is_some() {
                t().edit_rule
            } else {
                t().add_rule
            })
            .color(theme::FG)
            .font(self.font(11.5, true)),
        );
        ui.add_space(6.0);
        let body_font = self.font(11.0, false);
        ui.add(
            egui::TextEdit::singleline(&mut self.form_pattern)
                .desired_width(ui.available_width())
                .hint_text("github.com  or  *://*.atlassian.net/browse/*")
                .font(body_font),
        );
        ui.add_space(6.0);
        let radio_font = self.font(11.0, false);
        ui.horizontal(|ui| {
            for (value, label) in [
                (Kind::Site, t().kind_domain),
                (Kind::Pattern, t().radio_pattern),
                (Kind::Url, t().kind_url),
            ] {
                ui.radio_value(
                    &mut self.form_kind,
                    value,
                    egui::RichText::new(label)
                        .font(radio_font.clone())
                        .color(theme::FG),
                );
            }
        });

        if self.openables.is_empty() {
            return;
        }
        if self.form_target >= self.openables.len() {
            self.form_target = 0;
        }

        ui.add_space(8.0);
        let combo_font = self.font(11.0, false);
        let selected = self.openables[self.form_target].label.clone();
        let mut cancel = false;
        let mut reset_form = false;
        let reserve = if editing.is_some() { 150.0 } else { 90.0 };
        ui.horizontal(|ui| {
            egui::ComboBox::from_id_salt("profile_pick")
                .selected_text(egui::RichText::new(selected).font(combo_font.clone()))
                .width(ui.available_width() - reserve)
                .show_ui(ui, |ui| {
                    for (slot, Openable { label, .. }) in self.openables.iter().enumerate() {
                        ui.selectable_value(
                            &mut self.form_target,
                            slot,
                            egui::RichText::new(label).font(combo_font.clone()),
                        );
                    }
                });
            let commit = if editing.is_some() { t().save } else { t().add };
            if ui.button(commit).clicked() {
                let pattern = self.form_pattern.trim().to_string();
                if !pattern.is_empty() {
                    let target = self.openables[self.form_target].target.clone();
                    let rule = Rule::new(self.form_kind.clone(), &pattern, target);
                    let saved = match &editing {
                        // Edits replace in place, preserving match priority.
                        Some(old) => self.store.update_rule(old, rule),
                        None => self.store.add_rule(rule).map(|r| r.0),
                    };
                    if let Ok(rules) = saved {
                        self.rules = rules;
                    }
                    // Leaving the edited values in the form invites a stray
                    // "Add" that would re-add the rule at top priority.
                    if editing.is_some() {
                        reset_form = true;
                    }
                    self.editing = None;
                }
            }
            if editing.is_some() && ui.button(t().cancel).clicked() {
                cancel = true;
            }
        });
        if cancel || reset_form {
            self.cancel_edit();
        }

        // Setup verified (we are the default browser) is a good moment; a
        // failed update or custom-browser entry hides the line.
        if self.update_apply_error.is_some() || self.adv_error.is_some() {
            self.rate.bad_moment();
        } else if self.status.is_ok()
            && self
                .rate
                .good_moment(&mut self.state.rate, &self.version, STORE_ID)
        {
            self.save_rate();
        }
        ui.add_space(10.0);
        if self
            .rate
            .show(ui, &mut self.state.rate, STORE_ID, None, false)
        {
            self.save_rate();
        }
        ui.horizontal(|ui| {
            ui.label(
                egui::RichText::new(format!("v{}", self.version))
                    .color(theme::FG_DIM)
                    .font(self.font(9.0, false)),
            );
            ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                if ui.button(t().close).clicked() {
                    ctx.send_viewport_cmd(egui::ViewportCommand::Close);
                }
                self.feedback.link(ui);
                if ui
                    .add(
                        egui::Button::new(
                            egui::RichText::new(t().advanced)
                                .color(theme::FG_DIM)
                                .font(self.font(10.0, false)),
                        )
                        .frame(false),
                    )
                    .on_hover_text(t().advanced_hover)
                    .clicked()
                {
                    self.adv_error = None;
                    self.go_to(Screen::Advanced);
                }
            });
        });
    }

    // ── Advanced: custom browsers ─────────────────────────────────────────

    /// Changes the custom entries on disk and shows the result everywhere.
    fn change_custom(&mut self, change: impl FnOnce(&mut Vec<CustomBrowser>)) {
        if let Ok((saved, ())) = self
            .store
            .update_settings(|s| change(&mut s.custom_browsers))
        {
            self.settings = saved;
            self.openables = openables(&self.settings);
            self.form_target = 0;
        }
    }

    fn exe_of(&self, browser: &str) -> Option<std::path::PathBuf> {
        self.openables
            .iter()
            .find(|o| o.target.browser == browser)
            .and_then(|o| o.exe.clone())
    }

    fn advanced_screen(&mut self, ui: &mut egui::Ui) {
        ui.add_space(12.0);
        ui.label(
            egui::RichText::new(t().custom_title)
                .color(theme::FG)
                .font(self.font(15.0, true)),
        );
        ui.add_space(2.0);
        ui.label(
            egui::RichText::new(t().custom_intro)
                .color(theme::FG_DIM)
                .font(self.font(10.5, false)),
        );
        ui.add_space(10.0);

        let mut remove: Option<usize> = None;
        egui::ScrollArea::vertical()
            .max_height(170.0)
            .auto_shrink([false, true])
            .show(ui, |ui| {
                if self.settings.custom_browsers.is_empty() {
                    ui.label(
                        egui::RichText::new(t().none_yet)
                            .color(theme::FG_DIM)
                            .font(self.font(11.0, false)),
                    );
                }
                for (i, c) in self.settings.custom_browsers.iter().enumerate() {
                    let found = std::path::Path::new(c.exe.trim()).is_file();
                    let frame = egui::Frame {
                        fill: theme::BG_CARD,
                        inner_margin: egui::Margin::symmetric(10, 8),
                        corner_radius: egui::CornerRadius::same(theme::RADIUS_SMALL),
                        stroke: egui::Stroke::new(1.0, theme::BORDER),
                        ..Default::default()
                    };
                    frame.show(ui, |ui| {
                        ui.set_width(ui.available_width());
                        ui.horizontal(|ui| {
                            ui.vertical(|ui| {
                                ui.label(
                                    egui::RichText::new(&c.name)
                                        .color(theme::FG)
                                        .font(self.font(11.0, true)),
                                );
                                let line = format!("{}  {}", c.exe, c.args);
                                ui.label(
                                    egui::RichText::new(line.trim())
                                        .color(if found { theme::FG_DIM } else { theme::BAD })
                                        .font(self.font(9.5, false)),
                                )
                                .on_hover_text(if found {
                                    t().cmd_hover_ok
                                } else {
                                    t().cmd_hover_missing
                                });
                            });
                            ui.with_layout(
                                egui::Layout::right_to_left(egui::Align::Center),
                                |ui| {
                                    if ui
                                        .button(
                                            egui::RichText::new("\u{d7}")
                                                .font(self.font(13.0, true))
                                                .color(theme::FG_DIM),
                                        )
                                        .clicked()
                                    {
                                        remove = Some(i);
                                    }
                                },
                            );
                        });
                    });
                    ui.add_space(3.0);
                }
            });
        if let Some(i) = remove {
            let gone = self.settings.custom_browsers[i].clone();
            self.change_custom(|list| list.retain(|c| *c != gone));
        }

        ui.add_space(10.0);
        separator(ui);
        ui.add_space(10.0);

        ui.label(
            egui::RichText::new(t().add_custom)
                .color(theme::FG)
                .font(self.font(11.5, true)),
        );
        ui.add_space(6.0);
        let f = self.font(11.0, false);
        let small = self.font(10.0, false);
        let width = ui.available_width();
        ui.add(
            egui::TextEdit::singleline(&mut self.adv_name)
                .desired_width(width)
                .hint_text(t().name_hint)
                .font(f.clone()),
        );
        ui.add_space(6.0);
        ui.horizontal(|ui| {
            ui.add(
                egui::TextEdit::singleline(&mut self.adv_exe)
                    .desired_width(width - 130.0)
                    .hint_text(fill(t().program_hint, &[("example", r"C:\...\chrome.exe")]))
                    .font(f.clone()),
            );
            for (label, exe) in [
                ("Chrome", self.exe_of("chrome")),
                ("Edge", self.exe_of("edge")),
            ] {
                if let Some(exe) = exe {
                    if ui
                        .button(egui::RichText::new(label).font(small.clone()))
                        .on_hover_text(fill(t().use_exe, &[("path", &exe.display().to_string())]))
                        .clicked()
                    {
                        self.adv_exe = exe.display().to_string();
                    }
                }
            }
        });
        ui.add_space(6.0);
        ui.add(
            egui::TextEdit::singleline(&mut self.adv_args)
                .desired_width(width)
                .hint_text(fill(
                    t().flags_hint,
                    &[(
                        "example",
                        r#"--remote-debugging-port=9222 --user-data-dir="C:\chrome-debug""#,
                    )],
                ))
                .font(f.clone()),
        );
        ui.add_space(4.0);
        ui.label(
            egui::RichText::new(t().adv_note)
                .color(theme::FG_DIM)
                .font(self.font(9.5, false)),
        );
        ui.add_space(8.0);
        ui.horizontal(|ui| {
            if ui.button(t().add).clicked() {
                let entry = CustomBrowser {
                    name: self.adv_name.trim().to_string(),
                    exe: self.adv_exe.trim().trim_matches('"').to_string(),
                    args: self.adv_args.trim().to_string(),
                };
                self.adv_error = if entry.name.is_empty() {
                    Some(t().err_name.into())
                } else if self
                    .settings
                    .custom_browsers
                    .iter()
                    .any(|c| c.name.eq_ignore_ascii_case(&entry.name))
                {
                    Some(t().err_dup.into())
                } else if !std::path::Path::new(&entry.exe).is_file() {
                    Some(t().err_exe.into())
                } else {
                    None
                };
                if self.adv_error.is_none() {
                    self.change_custom(|list| list.push(entry));
                    self.adv_name.clear();
                    self.adv_exe.clear();
                    self.adv_args.clear();
                }
            }
            if let Some(err) = &self.adv_error {
                ui.label(
                    egui::RichText::new(err)
                        .color(theme::BAD)
                        .font(self.font(10.5, false)),
                );
            }
        });

        ui.add_space(12.0);
        ui.horizontal(|ui| {
            ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                if ui.button(t().back).clicked() {
                    self.go_to(Screen::Rules);
                }
            });
        });
    }
}

impl eframe::App for App {
    fn ui(&mut self, ui_root: &mut egui::Ui, _frame: &mut eframe::Frame) {
        let ctx = ui_root.ctx().clone();
        let ctx = &ctx;
        self.refresh_status(ctx);
        self.poll_update(ctx);
        self.fit.apply(ctx);
        if ctx.input(|i| i.key_pressed(egui::Key::Escape)) {
            ctx.send_viewport_cmd(egui::ViewportCommand::Close);
        }

        let frame = egui::Frame {
            fill: theme::BG,
            inner_margin: egui::Margin::symmetric(PAD as i8, 0),
            ..Default::default()
        };
        egui::CentralPanel::default()
            .frame(frame)
            .show(ui_root, |ui| match self.screen {
                Screen::Rules => self.rules_screen(ui, ctx),
                Screen::Advanced => self.advanced_screen(ui),
            });
        self.feedback.show(ctx, &self.version, false);
    }
}

fn separator(ui: &mut egui::Ui) {
    let (rect, _) =
        ui.allocate_exact_size(egui::vec2(ui.available_width(), 1.0), egui::Sense::hover());
    ui.painter()
        .rect_filled(rect, egui::CornerRadius::ZERO, theme::BORDER);
}

/// Use the real Segoe UI so the app looks like the rest of Windows. Falls back
/// to egui's bundled font if the files aren't there.
fn install_fonts(ctx: &egui::Context) -> egui::FontFamily {
    let mut fonts = egui::FontDefinitions::default();
    let mut bold = egui::FontFamily::Proportional;
    // Add the Windows CJK font as a fallback only when Windows itself is in CJK.
    let cjk: &[&str] = match Lang::system() {
        Lang::Ja => &["YuGothM.ttc", "meiryo.ttc", "msgothic.ttc"],
        Lang::Ko => &["malgun.ttf", "gulim.ttc"],
        Lang::ZhHans => &["msyh.ttc", "simsun.ttc"],
        Lang::ZhHant => &["msjh.ttc", "mingliu.ttc"],
        _ => &[],
    };
    for file in cjk {
        if let Ok(data) = std::fs::read(format!(r"C:\Windows\Fonts\{file}")) {
            let name = format!("cjk_{file}");
            fonts.font_data.insert(
                name.clone(),
                std::sync::Arc::new(egui::FontData::from_owned(data)),
            );
            for family in [egui::FontFamily::Proportional, egui::FontFamily::Monospace] {
                fonts.families.entry(family).or_default().push(name.clone());
            }
            break;
        }
    }

    if let Ok(data) = std::fs::read(r"C:\Windows\Fonts\segoeui.ttf") {
        fonts.font_data.insert(
            "segoe".to_owned(),
            std::sync::Arc::new(egui::FontData::from_owned(data)),
        );
        fonts
            .families
            .entry(egui::FontFamily::Proportional)
            .or_default()
            .insert(0, "segoe".to_owned());
    }
    if let Ok(data) = std::fs::read(r"C:\Windows\Fonts\segoeuib.ttf") {
        fonts.font_data.insert(
            "segoe_bold".to_owned(),
            std::sync::Arc::new(egui::FontData::from_owned(data)),
        );
        fonts.families.insert(
            egui::FontFamily::Name("bold".into()),
            vec!["segoe_bold".to_owned(), "segoe".to_owned()],
        );
        bold = egui::FontFamily::Name("bold".into());
    } else {
        // Keep the "bold" family registered so feedback.rs never asks for a missing one.
        let base = fonts.families[&egui::FontFamily::Proportional].clone();
        fonts
            .families
            .insert(egui::FontFamily::Name("bold".into()), base);
    }

    ctx.set_fonts(fonts);
    bold
}

fn apply_visuals(ctx: &egui::Context) {
    let mut v = egui::Visuals::light();
    v.panel_fill = theme::BG;
    v.window_fill = theme::BG_CARD;
    v.extreme_bg_color = theme::BG_CARD;
    v.override_text_color = Some(theme::FG);
    v.window_stroke = egui::Stroke::new(1.0, theme::BORDER);
    v.selection.bg_fill = theme::ACCENT.gamma_multiply(0.30);
    v.selection.stroke = egui::Stroke::new(1.0, theme::ACCENT);

    let hairline = egui::Stroke::new(1.0, theme::BORDER);
    let radius = egui::CornerRadius::same(theme::RADIUS_SMALL);

    v.widgets.noninteractive.bg_fill = theme::BG_CARD;
    v.widgets.noninteractive.weak_bg_fill = theme::BG_CARD;
    v.widgets.noninteractive.bg_stroke = hairline;
    v.widgets.noninteractive.corner_radius = radius;
    v.widgets.noninteractive.fg_stroke = egui::Stroke::new(1.0, theme::FG_DIM);

    v.widgets.inactive.bg_fill = theme::BG_CARD;
    v.widgets.inactive.weak_bg_fill = theme::BG_CARD;
    v.widgets.inactive.bg_stroke = hairline;
    v.widgets.inactive.corner_radius = radius;
    v.widgets.inactive.fg_stroke = egui::Stroke::new(1.0, theme::FG);

    v.widgets.hovered.bg_fill = theme::BG_HOVER;
    v.widgets.hovered.weak_bg_fill = theme::BG_HOVER;
    v.widgets.hovered.bg_stroke = egui::Stroke::new(1.0, theme::BORDER_STRONG);
    v.widgets.hovered.corner_radius = radius;
    v.widgets.hovered.fg_stroke = egui::Stroke::new(1.0, theme::FG);

    v.widgets.active.bg_fill = theme::BG_ACTIVE;
    v.widgets.active.weak_bg_fill = theme::BG_ACTIVE;
    v.widgets.active.bg_stroke = egui::Stroke::new(1.0, theme::ACCENT);
    v.widgets.active.corner_radius = radius;
    v.widgets.active.fg_stroke = egui::Stroke::new(1.0, theme::FG);

    v.widgets.open.bg_fill = theme::BG_HOVER;
    v.widgets.open.weak_bg_fill = theme::BG_HOVER;
    v.widgets.open.bg_stroke = egui::Stroke::new(1.0, theme::BORDER_STRONG);
    v.widgets.open.corner_radius = radius;

    // set_visuals() only writes the *currently active* theme's style slot, so
    // popups and menus could otherwise resolve against egui's default and come
    // out mismatched. Pin the preference and fill both slots.
    ctx.set_theme(egui::ThemePreference::Light);
    ctx.set_visuals_of(egui::Theme::Light, v.clone());
    ctx.set_visuals_of(egui::Theme::Dark, v);
}
