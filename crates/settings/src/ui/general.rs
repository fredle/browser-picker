//! The General tab.

use super::widgets::{self, link, muted};
use super::{App, Page, STORE_ID, Updates, setup};
use crate::rate;
use browser_picker_core::bypass;
use browser_picker_core::lang::fill;
use eframe::egui;

impl App {
    pub(super) fn general_tab(&mut self, ui: &mut egui::Ui) {
        let t = self.t;
        widgets::section(ui, t.default_heading, |ui| {
            setup::status_card(self, ui);
            ui.horizontal_wrapped(|ui| {
                if !self.registration.status.is_ok() && ui.button(t.finish_setup).clicked() {
                    self.page = Page::Setup;
                }
                if ui.button(t.open_settings).clicked() {
                    self.open_windows_settings();
                }
                if self.registration.status.is_ok() && ui.button(t.try_link).clicked() {
                    self.try_link();
                }
            });
        });
        widgets::section(ui, t.protected_heading, |ui| {
            muted(ui, t.protected_body);
            let mut on = self.data.settings.unwrap_wrapped_links;
            if ui.checkbox(&mut on, t.protected_check).changed() {
                let result = self.data.set_unwrap(on);
                self.saved(result);
            }
        });
        widgets::section(ui, t.tip_heading, |ui| {
            ui.label(fill(t.rules_intro, &[("key", bypass::KEY_NAME)]));
            muted(ui, t.language_note);
        });
        widgets::section(ui, t.updates_heading, |ui| {
            ui.label(fill(t.version_line, &[("version", &self.version)]));
            match &self.updates {
                Updates::UpToDate => {
                    muted(ui, t.up_to_date);
                }
                Updates::Failed => {
                    muted(ui, t.check_failed);
                }
                Updates::Found(_) | Updates::Installing(..) | Updates::InstallFailed(..) => {
                    if !self.update_dismissed {
                        self.update_notice(ui);
                        return;
                    }
                }
                Updates::Idle | Updates::Checking { .. } => {}
            }
            let checking = matches!(self.updates, Updates::Checking { .. });
            let label = if checking { t.checking } else { t.check_updates };
            if ui.add_enabled(!checking, egui::Button::new(label)).clicked() {
                let ctx = ui.ctx().clone();
                self.check_for_updates(&ctx, true);
            }
        });
        widgets::section(ui, t.stop_heading, |ui| {
            muted(ui, t.stop_body);
            if ui.button(t.open_settings).clicked() {
                self.system.open_default_apps();
            }
        });
        if crate::feedback::enabled() && link(ui, t.fb_link).clicked() {
            self.feedback.open();
        }
        self.rating(ui);
    }

    fn rating(&mut self, ui: &mut egui::Ui) {
        let t = self.t;
        let (show, changed) = self.rate.offer(&mut self.data.state.rate, &self.version, STORE_ID);
        if changed {
            self.data.save_rate();
        }
        if !show {
            return;
        }
        ui.horizontal_wrapped(|ui| {
            muted(ui, t.rate_question);
            let go = link(ui, t.rate_action).clicked();
            if go && let Some(url) = rate::review_url(STORE_ID) {
                self.system.open_store(&url);
            }
            if go || link(ui, t.dismiss).clicked() {
                self.rate.close(&mut self.data.state.rate);
                self.data.save_rate();
            }
        });
    }
}
