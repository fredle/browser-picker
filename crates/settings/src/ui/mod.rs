//! The window: what is shared between the pages, and the frame around them.

mod browsers;
mod general;
mod rules;
mod setup;
mod widgets;

#[cfg(test)]
mod tests;

use crate::feedback::{Feedback, Texts as FeedbackTexts};
use crate::fonts::{self, Scripts};
use crate::i18n::{Texts, texts};
use crate::instance::Instance;
use crate::model::data::{Data, FindRoots};
use crate::rate::RatePrompt;
use crate::system::{Registration, System};
use crate::updates::{self, Checked, InstallError, Update};
use crate::{avatar, theme};
use browser_picker_core::browsers::Choice;
use browser_picker_core::default_browser::Status;
use browser_picker_core::lang::{Lang, fill};
use browser_picker_core::rules::{Rule, RuleKey};
use browser_picker_core::settings::CustomBrowser;
use browser_picker_core::store::{Issue, Store};
use eframe::egui;
use raw_window_handle::{HasWindowHandle, RawWindowHandle};
use std::collections::HashMap;
use std::path::PathBuf;
use std::sync::Arc;
use std::sync::mpsc::{self, Receiver, TryRecvError};
use std::time::{Duration, Instant};

/// The app's Microsoft Store ID, for the "Rate it on the Store" line.
const STORE_ID: &str = "XP8C1R1TMPBW1L";
/// How often the setup page looks whether the user has set the default.
const POLL: Duration = Duration::from_secs(1);

pub struct Options {
    pub first_run: bool,
    pub rule: Option<String>,
}

#[derive(Clone, Copy, PartialEq, Eq, Hash, Debug)]
pub enum Tab {
    Rules,
    Browsers,
    General,
}

#[derive(Clone, Copy, PartialEq, Eq, Hash, Debug)]
pub enum Page {
    Setup,
    Main,
}

/// Something done that can be taken back.
enum Undo {
    Added { key: RuleKey, replaced: Vec<(usize, Rule)> },
    Rule { index: usize, rule: Rule },
    Custom { index: usize, entry: CustomBrowser },
}

struct Toast {
    text: String,
    undo: Undo,
}

enum Updates {
    Idle,
    /// `asked` by the user: then a failure is worth saying.
    Checking { asked: bool, answer: Receiver<Checked> },
    UpToDate,
    Failed,
    Found(Update),
    Installing(Update, Receiver<Result<(), InstallError>>),
    InstallFailed(Update, InstallError),
}

pub struct App {
    t: &'static Texts,
    data: Data,
    system: Arc<dyn System>,
    instance: Instance,
    page: Page,
    tab: Tab,
    registration: Registration,
    polled: Instant,
    focused: bool,
    /// The last thing that went wrong, until dismissed.
    error: Option<String>,
    toast: Option<Toast>,
    rate: RatePrompt,
    feedback: Feedback,
    version: String,
    updates: Updates,
    update_dismissed: bool,
    damage_seen: usize,
    rules: rules::RulesTab,
    browsers: browsers::BrowsersTab,
    pictures: HashMap<PathBuf, Option<egui::TextureHandle>>,
    fonts: Option<Scripts>,
    fonts_revision: u64,
    /// Our window, to own dialogs; 0 in tests.
    window: isize,
}

/// The app icon, for the title bar and taskbar.
fn window_icon() -> egui::IconData {
    let ico = include_bytes!("../../../../assets/browser_picker.ico");
    let picture = image::load_from_memory_with_format(ico, image::ImageFormat::Ico)
        .map(|i| i.into_rgba8())
        .unwrap_or_default();
    let (width, height) = picture.dimensions();
    egui::IconData { rgba: picture.into_raw(), width, height }
}

pub fn run(
    store: Store,
    roots: FindRoots,
    system: Arc<dyn System>,
    options: Options,
    instance: Instance,
) -> eframe::Result<()> {
    let viewport = egui::ViewportBuilder::default()
        .with_title("Browser Picker")
        .with_inner_size([780.0, 700.0])
        .with_min_inner_size([520.0, 440.0])
        // Without this the title bar and taskbar show eframe's own logo.
        .with_icon(Arc::new(window_icon()));

    // DX12 only: the default also probes OpenGL/Vulkan, and AMD's OpenGL driver
    // (atio6axx.dll) access-violates at startup on some machines, which killed
    // the process before any window appeared.
    let mut wgpu_options = eframe::egui_wgpu::WgpuConfiguration::default();
    if let eframe::egui_wgpu::WgpuSetup::CreateNew(setup) = &mut wgpu_options.wgpu_setup {
        setup.instance_descriptor.backends = eframe::wgpu::Backends::DX12;
        // A form with text: no reason to wake a laptop's big graphics chip.
        setup.power_preference = eframe::wgpu::PowerPreference::LowPower;
    }
    let native = eframe::NativeOptions { viewport, wgpu_options, centered: true, ..Default::default() };

    eframe::run_native(
        "Browser Picker",
        native,
        Box::new(move |cc| {
            let window = match cc.window_handle().map(|h| h.as_raw()) {
                Ok(RawWindowHandle::Win32(h)) => h.hwnd.get(),
                _ => 0,
            };
            let ctx = cc.egui_ctx.clone();
            Instance::attach(window, move || ctx.request_repaint());
            let mut app = App::new(store, roots, system, options, instance, Lang::system());
            app.window = window;
            app.set_up(&cc.egui_ctx);
            app.check_for_updates(&cc.egui_ctx, false);
            Ok(Box::new(app))
        }),
    )
}

impl eframe::App for App {
    fn ui(&mut self, ui: &mut egui::Ui, _frame: &mut eframe::Frame) {
        self.draw(ui);
    }
}

impl App {
    pub fn new(
        store: Store,
        roots: FindRoots,
        system: Arc<dyn System>,
        options: Options,
        instance: Instance,
        lang: Lang,
    ) -> App {
        let t = texts(lang);
        let data = Data::load(store, roots);
        let registration = system.registration();
        let setup = options.rule.is_none() && (options.first_run || !registration.status.is_ok());
        let mut feedback = Feedback::default();
        feedback.set_texts(FeedbackTexts {
            link: t.fb_link,
            title: t.fb_title,
            intro: t.fb_intro,
            hint: t.fb_hint,
            send: t.fb_send,
            sending: t.fb_sending,
            cancel: t.cancel,
            close: t.close,
            thanks: t.fb_thanks,
            failed: t.fb_failed,
        });
        let version = system.version();
        App {
            t,
            rules: rules::RulesTab::new(options.rule),
            browsers: Default::default(),
            data,
            system,
            instance,
            page: if setup { Page::Setup } else { Page::Main },
            tab: Tab::Rules,
            registration,
            polled: Instant::now(),
            focused: true,
            error: None,
            toast: None,
            rate: Default::default(),
            feedback,
            version,
            updates: Updates::Idle,
            update_dismissed: false,
            damage_seen: 0,
            pictures: HashMap::new(),
            fonts: None,
            fonts_revision: 0,
            window: 0,
        }
    }

    /// The look, once there is an egui to give it to.
    pub fn set_up(&mut self, ctx: &egui::Context) {
        theme::apply(ctx);
        // A blinking cursor would redraw the window for ever.
        ctx.all_styles_mut(|s| s.visuals.text_cursor.blink = false);
        ctx.set_zoom_factor(theme::text_scale());
        self.load_fonts(ctx);
    }

    /// Loads CJK fonts the first time something on screen needs them.
    fn load_fonts(&mut self, ctx: &egui::Context) {
        let mut needed = self.fonts.unwrap_or_else(|| Scripts::of_language(Lang::system()));
        if self.fonts.is_none() || self.fonts_revision != self.data.revision {
            self.fonts_revision = self.data.revision;
            for c in &self.data.all {
                needed.add(&c.browser_name);
                needed.add(&c.profile_name);
                needed.add(c.email.as_deref().unwrap_or(""));
            }
            for c in &self.data.settings.custom_browsers {
                needed.add(&c.name);
            }
            for r in &self.data.rules {
                needed.add(&r.pattern);
                needed.add(r.target.dir.as_deref().unwrap_or(""));
            }
        }
        for text in self.rules.typed().into_iter().chain(self.browsers.typed()) {
            needed.add(text);
        }
        if self.fonts != Some(needed) {
            fonts::install(ctx, needed);
            self.fonts = Some(needed);
        }
    }

    /// Reads everything again: after time away anything may have changed.
    fn refresh(&mut self) {
        self.data.reload();
        self.registration = self.system.registration();
    }

    fn fail(&mut self, template: &str, error: &str) {
        self.error = Some(fill(template, &[("err", error)]));
        self.rate.bad_moment();
    }

    /// For a change that could not be saved.
    fn saved<T>(&mut self, result: Result<T, String>) -> Option<T> {
        match result {
            Ok(value) => Some(value),
            Err(e) => {
                let t = self.t;
                self.fail(t.save_failed, &e);
                None
            }
        }
    }

    fn good_moment(&mut self) {
        if self.rate.good_moment(&mut self.data.state.rate, STORE_ID) {
            self.data.save_rate();
        }
    }

    fn open_windows_settings(&mut self) {
        // Not listed there until registered.
        if self.registration.status == Status::NotRegistered {
            if let Err(e) = self.system.register() {
                let t = self.t;
                self.fail(t.register_failed, &e);
                return;
            }
            self.error = None;
            self.registration = self.system.registration();
        }
        self.system.open_default_apps();
    }

    fn try_link(&mut self) {
        if let Err(e) = self.system.try_link() {
            let t = self.t;
            self.fail(t.open_failed, &e);
        }
    }

    fn picture(&mut self, ctx: &egui::Context, choice: &Choice) -> Option<egui::TextureHandle> {
        if let Some(path) = &choice.picture {
            let got = self.pictures.entry(path.clone()).or_insert_with(|| avatar::load(ctx, path));
            if got.is_some() {
                return got.clone();
            }
        }
        self.pictures.entry(choice.exe.clone()).or_insert_with(|| avatar::exe_icon(ctx, &choice.exe)).clone()
    }

    // ── Updates ───────────────────────────────────────────────────────────

    fn check_for_updates(&mut self, ctx: &egui::Context, asked: bool) {
        if matches!(self.updates, Updates::Checking { .. } | Updates::Installing(..)) {
            return;
        }
        let (tx, answer) = mpsc::channel();
        let (system, ctx) = (self.system.clone(), ctx.clone());
        std::thread::spawn(move || {
            let _ = tx.send(system.check_update());
            ctx.request_repaint();
        });
        self.updates = Updates::Checking { asked, answer };
        self.update_dismissed = false;
    }

    fn install_update(&mut self, ctx: &egui::Context, update: Update) {
        let (tx, done) = mpsc::channel();
        let (system, ctx, job) = (self.system.clone(), ctx.clone(), update.clone());
        std::thread::spawn(move || {
            let _ = tx.send(system.install_update(&job));
            ctx.request_repaint();
        });
        self.updates = Updates::Installing(update, done);
    }

    fn poll_updates(&mut self) {
        let next = match &self.updates {
            Updates::Checking { asked, answer } => match answer.try_recv() {
                Err(TryRecvError::Empty) => return,
                got => {
                    let checked = got.unwrap_or(Checked::Failed);
                    updates::note(&self.data.store, &checked, &self.version);
                    match checked {
                        Checked::Newer(u) => Updates::Found(u),
                        Checked::UpToDate => Updates::UpToDate,
                        Checked::Failed if *asked => Updates::Failed,
                        Checked::Failed => Updates::Idle,
                    }
                }
            },
            Updates::Installing(update, done) => match done.try_recv() {
                Err(TryRecvError::Empty) => return,
                // About to be replaced.
                Ok(Ok(())) => return,
                Ok(Err(e)) => Updates::InstallFailed(update.clone(), e),
                Err(e) => Updates::InstallFailed(update.clone(), InstallError::Failed(e.to_string())),
            },
            _ => return,
        };
        self.updates = next;
    }

    // ── Each frame ────────────────────────────────────────────────────────

    pub fn draw(&mut self, ui: &mut egui::Ui) {
        let ctx = ui.ctx().clone();
        while let Ok(rule) = self.instance.messages.try_recv() {
            if let Some(rule) = rule {
                self.rules.prefill(rule);
                (self.page, self.tab) = (Page::Main, Tab::Rules);
            }
            ctx.send_viewport_cmd(egui::ViewportCommand::Focus);
            self.refresh();
        }
        let focused = ctx.input(|i| i.viewport().focused.unwrap_or(true));
        if focused && !self.focused {
            self.refresh();
            ctx.set_zoom_factor(theme::text_scale());
        }
        self.focused = focused;
        self.poll_updates();
        self.poll_registration(&ctx);
        self.load_fonts(&ctx);

        // Esc closes only what is on top; dropdowns and the feedback box see
        // to themselves, and nothing typed is thrown away.
        let covered = egui::Popup::is_any_open(&ctx) || ctx.memory(|m| m.top_modal_layer().is_some());
        if ctx.input(|i| i.key_pressed(egui::Key::Escape)) && !covered && self.page == Page::Main {
            match self.tab {
                Tab::Rules => self.rules.escape(),
                Tab::Browsers => self.browsers.escape(),
                Tab::General => {}
            }
        }

        let p = theme::palette(&ctx);
        let frame = egui::Frame::new().fill(p.bg).inner_margin(egui::Margin::symmetric(16, 8));
        if self.page == Page::Main {
            egui::Panel::top("tabs").frame(frame).show_separator_line(false).show(ui, |ui| self.header(ui));
        }
        if self.toast.is_some() {
            egui::Panel::bottom("toast").frame(frame).show(ui, |ui| self.toast_bar(ui));
        }
        egui::CentralPanel::default().frame(frame).show(ui, |ui| {
            egui::ScrollArea::vertical().id_salt((self.page, self.tab)).auto_shrink([false, false]).show(ui, |ui| {
                ui.set_max_width(ui.available_width().min(860.0));
                self.notices(ui);
                match (self.page, self.tab) {
                    (Page::Setup, _) => self.setup_page(ui),
                    (Page::Main, Tab::Rules) => self.rules_tab(ui),
                    (Page::Main, Tab::Browsers) => self.browsers_tab(ui),
                    (Page::Main, Tab::General) => self.general_tab(ui),
                }
            });
        });
        self.feedback.show(&ctx, &self.version, false);
    }

    fn header(&mut self, ui: &mut egui::Ui) {
        let t = self.t;
        ui.horizontal(|ui| {
            for (tab, name) in [(Tab::Rules, t.tab_rules), (Tab::Browsers, t.tab_browsers), (Tab::General, t.tab_general)] {
                let text = egui::RichText::new(name).size(15.0);
                if ui.add(egui::Button::selectable(self.tab == tab, text).min_size(egui::vec2(90.0, 32.0))).clicked() {
                    self.tab = tab;
                }
            }
        });
        if !self.registration.status.is_ok() {
            let p = theme::palette(ui.ctx());
            widgets::banner(ui, p.warn, |ui| {
                ui.horizontal_wrapped(|ui| {
                    ui.label(t.slim_banner);
                    if ui.button(t.finish_setup).clicked() {
                        self.page = Page::Setup;
                    }
                });
            });
        }
        // General says the same in its own words.
        if self.tab != Tab::General && !self.update_dismissed {
            self.update_notice(ui);
        }
    }

    /// The newer version, if there is one, with what can be done about it.
    fn update_notice(&mut self, ui: &mut egui::Ui) {
        let t = self.t;
        let (update, error, installing) = match &self.updates {
            Updates::Found(u) => (u.clone(), None, false),
            Updates::Installing(u, _) => (u.clone(), None, true),
            Updates::InstallFailed(u, e) => (u.clone(), Some(e.clone()), false),
            _ => return,
        };
        let p = theme::palette(ui.ctx());
        widgets::banner(ui, if error.is_some() { p.error } else { p.accent }, |ui| {
            if let Some(e) = &error {
                let text = match e {
                    InstallError::NotTrusted => t.update_not_trusted.to_owned(),
                    InstallError::Failed(e) => fill(t.update_failed, &[("err", e)]),
                };
                ui.label(egui::RichText::new(text).color(p.error));
            }
            ui.horizontal_wrapped(|ui| {
                ui.label(fill(t.update_available, &[("version", &update.version)]));
                let label = match (installing, &error) {
                    (true, _) => t.updating,
                    (_, Some(_)) => t.retry,
                    _ => t.update_restart,
                };
                if ui.add_enabled(!installing, egui::Button::new(label)).clicked() {
                    let ctx = ui.ctx().clone();
                    self.install_update(&ctx, update.clone());
                }
                if !installing && ui.button(t.dismiss).clicked() {
                    self.update_dismissed = true;
                }
            });
        });
    }

    /// Damaged files and failures, at the top of whatever is showing.
    fn notices(&mut self, ui: &mut egui::Ui) {
        let t = self.t;
        let p = theme::palette(ui.ctx());
        if let Some(error) = self.error.clone() {
            widgets::banner(ui, p.error, |ui| {
                ui.label(egui::RichText::new(&error).color(p.error));
                if ui.button(t.dismiss).clicked() {
                    self.error = None;
                }
            });
        }
        if self.data.damage.len() > self.damage_seen {
            let lines: Vec<String> = self.data.damage[self.damage_seen..]
                .iter()
                .map(|d| {
                    let file = d.file;
                    match &d.issue {
                        Issue::Corrupt { backup: Some(path) } => {
                            fill(t.issue_corrupt, &[("file", file), ("path", &path.display().to_string())])
                        }
                        Issue::Corrupt { backup: None } => fill(t.issue_blocked, &[("file", file)]),
                        Issue::Skipped(n) => fill(t.issue_skipped, &[("file", file), ("n", &n.to_string())]),
                        Issue::Unreadable(why) => fill(t.issue_unreadable, &[("file", file), ("why", why)]),
                    }
                })
                .collect();
            widgets::banner(ui, p.warn, |ui| {
                for line in &lines {
                    ui.label(line);
                }
                if ui.button(t.dismiss).clicked() {
                    self.damage_seen = self.data.damage.len();
                }
            });
        }
    }

    fn toast_bar(&mut self, ui: &mut egui::Ui) {
        let t = self.t;
        let Some(toast) = &self.toast else { return };
        let text = toast.text.clone();
        let (mut undo, mut close) = (false, false);
        ui.horizontal(|ui| {
            let buttons = widgets::width_of(ui, t.undo) + widgets::width_of(ui, t.dismiss) + 16.0;
            let room = (ui.available_width() - buttons).max(80.0);
            ui.allocate_ui_with_layout(egui::vec2(room, 28.0), egui::Layout::left_to_right(egui::Align::Center), |ui| {
                ui.add(egui::Label::new(&text).truncate()).on_hover_text(&text);
            });
            undo = ui.button(t.undo).clicked();
            close = ui.button(t.dismiss).clicked();
        });
        if undo && let Some(toast) = self.toast.take() {
            let result = match toast.undo {
                Undo::Added { key, replaced } => self.data.undo_add(&key, &replaced),
                Undo::Rule { index, rule } => self.data.restore_rule(index, rule),
                Undo::Custom { index, entry } => self.data.restore_custom(index, entry),
            };
            self.saved(result);
        }
        if close {
            self.toast = None;
        }
    }
}
