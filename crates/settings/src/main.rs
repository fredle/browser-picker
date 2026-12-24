//! Browser Picker's settings: setup, rules, browsers, updates. Started by the
//! link handler (`browser_picker.exe` with no arguments) or from the popup;
//! Windows itself never starts it.
//!
//!   browser_picker_settings.exe                  setup if needed, else the rules
//!   browser_picker_settings.exe --first-run      just installed
//!   browser_picker_settings.exe --rule <URL>     the rules, with this link typed in
//!   browser_picker_settings.exe --check-updates  no window: note a newer version

#![windows_subsystem = "windows"]

mod avatar;
mod feed;
#[allow(dead_code)] // factory-owned: kept as it comes
mod feedback;
mod fonts;
mod i18n;
mod instance;
mod model;
mod rate;
mod system;
mod theme;
mod trust;
mod ui;
mod updates;

use browser_picker_core::browsers::Roots;
use browser_picker_core::store::Store;
use std::sync::Arc;

#[derive(Debug, PartialEq, Eq)]
enum Command {
    Window { first_run: bool, rule: Option<String> },
    CheckUpdates,
}

fn command(args: &[String]) -> Command {
    match args.first().map(String::as_str) {
        Some("--check-updates") => Command::CheckUpdates,
        Some("--rule") => Command::Window { first_run: false, rule: args.get(1).filter(|r| !r.is_empty()).cloned() },
        first => Command::Window { first_run: first == Some("--first-run"), rule: None },
    }
}

fn main() {
    updates::start();
    let args: Vec<String> = std::env::args_os().skip(1).map(|a| a.to_string_lossy().into_owned()).collect();
    match command(&args) {
        Command::CheckUpdates => updates::check_and_note(&Store::open()),
        Command::Window { first_run, rule } => window(first_run, rule),
    }
}

fn window(first_run: bool, rule: Option<String>) {
    let store = Store::open();
    let Some(instance) = instance::claim(&store, rule.as_deref()) else {
        return; // the window already open has it
    };
    // A release build aborts on a panic: say something first.
    let previous = std::panic::take_hook();
    std::panic::set_hook(Box::new(move |info| {
        previous(info);
        if std::thread::current().name() == Some("main") {
            system::window_failed(&info.to_string());
        }
    }));
    let options = ui::Options { first_run, rule };
    let system = Arc::new(system::Windows);
    if let Err(e) = ui::run(store, Box::new(Roots::system), system, options, instance) {
        system::window_failed(&e.to_string());
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn arguments() {
        let go = |a: &[&str]| command(&a.iter().map(|s| s.to_string()).collect::<Vec<_>>());
        let plain = |first_run| Command::Window { first_run, rule: None };
        assert_eq!(go(&[]), plain(false));
        assert_eq!(go(&["--first-run"]), plain(true));
        assert_eq!(go(&["--check-updates"]), Command::CheckUpdates);
        assert_eq!(go(&["--rule"]), plain(false));
        assert_eq!(go(&["--rule", "https://a.com/"]), Command::Window { first_run: false, rule: Some("https://a.com/".into()) });
    }
}
