//! Browser Picker's settings: rules, setup guide, custom browsers, updates.
//! Started by the link handler (`browser_picker.exe` with no arguments) or
//! from the popup; Windows itself never starts it.
//!
//!   browser_picker_settings.exe               the rules
//!   browser_picker_settings.exe --first-run   just installed: setup first
//!   browser_picker_settings.exe --rule <URL>  add a rule for this link

#![windows_subsystem = "windows"]

#[allow(dead_code)] // for profile pictures in the new screens
mod avatar;
mod feedback;
mod feedback_i18n;
mod i18n;
mod monitor;
mod rate;
mod theme;
mod ui;
mod update;

fn main() {
    update::start();
    let args: Vec<String> = std::env::args().skip(1).collect();
    let flag = args.first().map(String::as_str);
    if flag == Some("--first-run") {
        // As before: a fresh install goes straight to the Windows page where
        // Browser Picker is made the default.
        browser_picker_core::default_browser::open_default_apps_settings();
    }
    let link = (flag == Some("--rule"))
        .then(|| args.get(1).cloned())
        .flatten();
    let _ = ui::run(link);
}
