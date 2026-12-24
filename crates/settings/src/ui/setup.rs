//! The one page shown until Browser Picker is the default browser.

use super::widgets::{self, muted, primary, step};
use super::{App, POLL, Page};
use crate::theme;
use browser_picker_core::default_browser::Status;
use browser_picker_core::lang::fill;
use eframe::egui::{self, RichText};
use std::time::Instant;

/// Headline and explanation for the current state.
pub(super) fn status_words(app: &App) -> (String, String) {
    let t = app.t;
    let r = &app.registration;
    let (title, body) = match r.status {
        Status::Default => (t.banner_default_title.into(), t.banner_default_body.into()),
        Status::Partial => {
            let body = match (&r.current, r.missing.is_empty()) {
                (Some(owner), false) => {
                    fill(t.banner_partial_body, &[("schemes", &r.missing.join("/")), ("owner", owner)])
                }
                _ => t.banner_partial_body_unknown.into(),
            };
            (t.banner_partial_title.into(), body)
        }
        Status::NotDefault => match &r.current {
            Some(name) => (fill(t.banner_other_title, &[("name", name)]), t.banner_other_body.into()),
            None => (t.banner_none_title.into(), t.banner_none_body.into()),
        },
        Status::NotRegistered => (t.banner_unreg_title.into(), t.banner_unreg_body.into()),
    };
    (title, body)
}

pub(super) fn status_card(app: &App, ui: &mut egui::Ui) {
    let p = theme::palette(ui.ctx());
    let colour = if app.registration.status.is_ok() { p.ok } else { p.warn };
    let (title, body) = status_words(app);
    widgets::banner(ui, colour, |ui| {
        ui.horizontal(|ui| {
            let dot = ui.allocate_space(egui::vec2(10.0, 18.0)).1;
            ui.painter().circle_filled(dot.center(), 5.0, colour);
            ui.add(egui::Label::new(RichText::new(title).family(theme::semibold())).wrap());
        });
        muted(ui, &body);
    });
}

impl App {
    /// While the setup page waits for the user, look once a second.
    pub(super) fn poll_registration(&mut self, ctx: &egui::Context) {
        if self.page != Page::Setup || self.registration.status.is_ok() {
            return;
        }
        if self.polled.elapsed() >= POLL {
            self.polled = Instant::now();
            self.registration = self.system.registration();
            if self.registration.status.is_ok() {
                self.good_moment();
                return;
            }
        }
        ctx.request_repaint_after(POLL.saturating_sub(self.polled.elapsed()));
    }

    pub(super) fn setup_page(&mut self, ui: &mut egui::Ui) {
        let t = self.t;
        ui.add_space(12.0);
        let done = self.registration.status.is_ok();
        let title = if done { t.setup_done } else { t.setup_title };
        ui.add(egui::Label::new(RichText::new(title).heading()).wrap());
        ui.add_space(8.0);
        if done {
            status_card(self, ui);
            ui.horizontal_wrapped(|ui| {
                if primary(ui, t.try_link, true).clicked() {
                    self.try_link();
                }
                if ui.button(t.go_rules).clicked() {
                    self.page = Page::Main;
                }
            });
            return;
        }
        widgets::section(ui, "", |ui| {
            muted(ui, t.confirm_intro);
            for (n, text) in [t.settings_step1, t.settings_step2, t.settings_step3].into_iter().enumerate() {
                step(ui, n + 1, text);
            }
            ui.add_space(8.0);
            if primary(ui, t.open_settings, true).clicked() {
                self.open_windows_settings();
            }
            ui.add_space(4.0);
            muted(ui, t.older_windows);
        });
        status_card(self, ui);
        if widgets::link(ui, t.skip_setup).clicked() {
            self.page = Page::Main;
        }
    }
}
