//! Browser Picker's link handler.
//!
//! Windows starts this program for every http/https link. A link with a rule
//! is opened and the program ends without ever creating a window; any other
//! link shows the popup. It carries no user interface toolkit, so both are
//! quick. Everything else is `browser_picker_settings.exe`, next to it.
//!
//!   browser_picker.exe <URL>          open by rule, or ask
//!   browser_picker.exe                the settings app (also --manage, -m)
//!   browser_picker.exe --status       default-browser state, as text
//!   browser_picker.exe --check <URL>  what would happen to a link, as text
//!   browser_picker.exe --register     register with Windows, silently
//!   browser_picker.exe --unregister   the reverse
//!   browser_picker.exe --install      register, then guide the user
//!   browser_picker.exe --uninstall    unregister and say so
//!   browser_picker.exe --veloapp-...  Velopack's install and update hooks

#![windows_subsystem = "windows"]

mod i18n;
mod popup;
mod report;
mod route;

use browser_picker_core::browsers::Roots;
use browser_picker_core::decide::{open_anywhere, open_or_ask};
use browser_picker_core::handoff::{self, Claim};
use browser_picker_core::lang::fill;
use browser_picker_core::link::Link;
use browser_picker_core::store::Store;
use browser_picker_core::{bypass, default_browser, launch, registration};
use i18n::t;
use route::{Hook, Route, route};
use std::process::ExitCode;
use windows::Win32::UI::WindowsAndMessaging::{
    MB_ICONERROR, MB_ICONINFORMATION, MB_OK, MB_SETFOREGROUND, MessageBoxW,
};
use windows::core::HSTRING;

fn main() -> ExitCode {
    // Lossy: an argument that is not Unicode cannot be a web link anyway.
    let args: Vec<String> = std::env::args_os()
        .skip(1)
        .map(|a| a.to_string_lossy().into_owned())
        .collect();
    match route(&args, std::env::var_os(route::FIRST_RUN_ENV).is_some()) {
        Route::Link(link) => return open(link),
        Route::Hook(hook) => run_hook(hook),
        Route::Settings { first_run } => {
            let args: &[&str] = if first_run { &["--first-run"] } else { &[] };
            if let Err(e) = launch::open_settings(args) {
                message(&fill(t().settings_failed, &[("err", &e.to_string())]), true);
                return ExitCode::FAILURE;
            }
        }
        Route::Status => report::print(&default_browser::report()),
        Route::Check(text) => {
            report::print(&report::check(&text, &Store::open(), &Roots::system()))
        }
        Route::Register => {
            if let Err(e) = registration::register() {
                eprintln!("register failed: {e}");
                return ExitCode::FAILURE;
            }
        }
        Route::Unregister => registration::unregister(),
        Route::Install => match registration::register() {
            Ok(()) => {
                message(t().install_done, false);
                default_browser::open_default_apps_settings();
            }
            Err(e) => {
                message(&fill(t().install_failed, &[("err", &e.to_string())]), true);
                return ExitCode::FAILURE;
            }
        },
        Route::Uninstall => {
            registration::unregister();
            message(t().uninstall_done, false);
        }
        Route::BadLink(text) => {
            message(&fill(t().bad_link, &[("link", &shorten(&text))]), true);
            return ExitCode::FAILURE;
        }
        Route::UnknownOption(option) => {
            eprintln!("unknown option {option}");
            return ExitCode::from(2);
        }
    }
    ExitCode::SUCCESS
}

/// The link path. Whatever goes wrong, the link ends up somewhere the user
/// can see it.
fn open(link: Link) -> ExitCode {
    // First of all, while the key from the click is still down.
    let bypass = bypass::held();
    let store = Store::open();
    let roots = Roots::system();
    let Some(request) = open_or_ask(link, bypass, &store, &roots) else {
        return ExitCode::SUCCESS;
    };
    let guard = match handoff::claim(&request.link) {
        Claim::HandedOver => return ExitCode::SUCCESS,
        Claim::Ours(guard) => guard,
    };
    let shown = popup::run(&request, &store, &roots);
    drop(guard);
    if shown.is_ok() || open_anywhere(&request.link, &store, &roots) {
        return ExitCode::SUCCESS;
    }
    message(
        &fill(t().no_browser, &[("link", &shorten(request.link.url()))]),
        true,
    );
    ExitCode::FAILURE
}

/// Velopack allows 15 to 30 seconds; these take milliseconds. It judges by
/// the program ending, and nothing here may stop an install or update.
fn run_hook(hook: Hook) {
    match hook {
        Hook::Installed | Hook::Updated => {
            let _ = registration::register();
            // Brings rules over from the program folder, which an uninstall
            // of this or any older version would delete.
            let _ = Store::open();
        }
        Hook::Uninstalling => registration::unregister(),
        Hook::Obsolete => {}
    }
}

fn message(text: &str, error: bool) {
    let icon = if error {
        MB_ICONERROR
    } else {
        MB_ICONINFORMATION
    };
    unsafe {
        MessageBoxW(
            None,
            &HSTRING::from(text),
            &HSTRING::from(default_browser::DISPLAY_NAME),
            MB_OK | MB_SETFOREGROUND | icon,
        );
    }
}

fn shorten(text: &str) -> String {
    match text.char_indices().nth(300) {
        Some((end, _)) => format!("{}\u{2026}", &text[..end]),
        None => text.to_owned(),
    }
}
