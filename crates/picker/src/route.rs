//! What the command line asks for. No side effects, so all of it is tested.

use browser_picker_core::link::{Link, LinkError};

/// Set by Velopack for the first start after an install.
pub const FIRST_RUN_ENV: &str = "VELOPACK_FIRSTRUN";

#[derive(Debug, PartialEq)]
pub enum Route {
    Link(Link),
    Settings {
        first_run: bool,
    },
    Hook(Hook),
    Status,
    Check(String),
    Register,
    Unregister,
    Install,
    Uninstall,
    /// Something that is neither an option nor a web link.
    BadLink(String),
    UnknownOption(String),
}

/// Velopack runs the main program with one of these and a version, and waits
/// for it to end (`velopack` crate, `app.rs` and `constants.rs`).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Hook {
    Installed,
    Updated,
    /// Sent to the old version, just before it is replaced.
    Obsolete,
    Uninstalling,
}

pub fn route(args: &[String], first_run: bool) -> Route {
    let Some(first) = args.first() else {
        return Route::Settings { first_run };
    };
    let hook = match first.to_ascii_lowercase().as_str() {
        "--veloapp-install" => Some(Hook::Installed),
        "--veloapp-updated" => Some(Hook::Updated),
        "--veloapp-obsolete" => Some(Hook::Obsolete),
        "--veloapp-uninstall" => Some(Hook::Uninstalling),
        _ => None,
    };
    // Like the crate, only with a version behind it.
    if let (Some(hook), Some(_version)) = (hook, args.get(1)) {
        return Route::Hook(hook);
    }
    match first.as_str() {
        "--manage" | "-m" => Route::Settings { first_run },
        "--status" => Route::Status,
        "--check" => Route::Check(args.get(1).cloned().unwrap_or_default()),
        "--register" => Route::Register,
        "--unregister" => Route::Unregister,
        "--install" => Route::Install,
        "--uninstall" => Route::Uninstall,
        text => match Link::parse(text) {
            Ok(link) => Route::Link(link),
            Err(LinkError::Empty) => Route::Settings { first_run },
            Err(_) if text.trim_start().starts_with('-') => Route::UnknownOption(text.to_owned()),
            Err(_) => Route::BadLink(text.to_owned()),
        },
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn go(args: &[&str]) -> Route {
        route(
            &args.iter().map(|s| s.to_string()).collect::<Vec<_>>(),
            false,
        )
    }

    #[test]
    fn options() {
        assert_eq!(go(&[]), Route::Settings { first_run: false });
        assert_eq!(route(&[], true), Route::Settings { first_run: true });
        assert_eq!(go(&["--manage"]), Route::Settings { first_run: false });
        assert_eq!(go(&["-m"]), Route::Settings { first_run: false });
        assert_eq!(go(&["--status"]), Route::Status);
        assert_eq!(
            go(&["--check", "https://a.com"]),
            Route::Check("https://a.com".into())
        );
        assert_eq!(go(&["--check"]), Route::Check(String::new()));
        assert_eq!(go(&["--register"]), Route::Register);
        assert_eq!(go(&["--unregister"]), Route::Unregister);
        assert_eq!(go(&["--install"]), Route::Install);
        assert_eq!(go(&["--uninstall"]), Route::Uninstall);
    }

    #[test]
    fn velopack_hooks() {
        assert_eq!(
            go(&["--veloapp-install", "0.2.0"]),
            Route::Hook(Hook::Installed)
        );
        assert_eq!(
            go(&["--veloapp-updated", "0.2.0"]),
            Route::Hook(Hook::Updated)
        );
        assert_eq!(
            go(&["--VeloApp-Obsolete", "0.2.0"]),
            Route::Hook(Hook::Obsolete)
        );
        assert_eq!(
            go(&["--veloapp-uninstall", "0.2.0"]),
            Route::Hook(Hook::Uninstalling)
        );
        assert!(matches!(
            go(&["--veloapp-uninstall"]),
            Route::UnknownOption(_)
        ));
    }

    #[test]
    fn links_and_what_is_not_one() {
        assert_eq!(
            go(&["https://a.com/x"]),
            Route::Link(Link::parse("https://a.com/x").unwrap())
        );
        // Only the first argument counts, whatever was smuggled in after it.
        assert_eq!(
            go(&["https://a.com/x", "--uninstall"]),
            Route::Link(Link::parse("https://a.com/x").unwrap())
        );
        assert_eq!(
            route(&["https://a.com/x".into()], true),
            Route::Link(Link::parse("https://a.com/x").unwrap())
        );
        assert_eq!(go(&[""]), Route::Settings { first_run: false });
        assert_eq!(
            go(&["file:///C:/x.html"]),
            Route::BadLink("file:///C:/x.html".into())
        );
        assert_eq!(go(&["C:\\x.html"]), Route::BadLink("C:\\x.html".into()));
        assert_eq!(
            go(&["--incognito"]),
            Route::UnknownOption("--incognito".into())
        );
        assert_eq!(go(&[" -x"]), Route::UnknownOption(" -x".into()));
    }
}
