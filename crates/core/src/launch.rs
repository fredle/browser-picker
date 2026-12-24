//! Starting a browser with a link.

use crate::browsers::{Family, Opener};
use crate::link::Link;
use std::path::{Path, PathBuf};
use windows::Win32::Foundation::CloseHandle;
use windows::Win32::System::Diagnostics::Debug::{
    SEM_FAILCRITICALERRORS, SEM_NOOPENFILEERRORBOX, SetThreadErrorMode, THREAD_ERROR_MODE,
};
use windows::Win32::System::Threading::{
    CREATE_NEW_PROCESS_GROUP, CreateProcessW, DETACHED_PROCESS, PROCESS_INFORMATION,
    STARTF_USESHOWWINDOW, STARTUPINFOW,
};
use windows::core::{HSTRING, PCWSTR, PWSTR};

/// Why a browser did not start.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum LaunchError {
    /// The program is not there any more.
    NotFound(PathBuf),
    /// Windows refused, with its reason in the user's language.
    Refused { exe: PathBuf, reason: String },
}

impl std::fmt::Display for LaunchError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            LaunchError::NotFound(exe) => write!(f, "{} was not found", exe.display()),
            LaunchError::Refused { reason, .. } => f.write_str(reason),
        }
    }
}

/// Opens the link, always the one that was clicked. Taking a [`Link`] means
/// only checked http(s) addresses get here.
pub fn launch(opener: &Opener, link: &Link) -> Result<(), LaunchError> {
    if is_batch(&opener.exe) {
        return start_batch(opener, link);
    }
    start(&opener.exe, &arguments(opener, link))
}

/// The command line after the program's own name.
pub fn arguments(o: &Opener, link: &Link) -> String {
    let mut args = Args::default();
    match o.family {
        // Verbatim, so the user's own quoting (paths with spaces) survives.
        Family::Custom => args.raw(o.custom_args.trim()),
        Family::Chromium => {
            if let Some(dir) = &o.target.dir {
                args.quoted(&format!("--profile-directory={dir}"));
            }
            if let Some(flag) = o.private_flag {
                args.raw(flag);
            }
        }
        Family::Firefox => {
            if let Some(path) = &o.profile_path {
                args.raw("--profile");
                args.quoted(&path.to_string_lossy());
            }
            // Both take the link as their value.
            args.raw(o.private_flag.unwrap_or("-url"));
        }
        Family::Plain => {
            if let Some(flag) = o.private_flag {
                args.raw(flag);
            }
        }
    }
    args.quoted(link.url());
    args.0
}

#[derive(Default)]
struct Args(String);

impl Args {
    fn raw(&mut self, text: &str) {
        if !text.is_empty() {
            if !self.0.is_empty() {
                self.0.push(' ');
            }
            self.0.push_str(text);
        }
    }

    /// One argument, quoted so that the program reads back exactly `text`.
    fn quoted(&mut self, text: &str) {
        if !text.is_empty() && !text.contains([' ', '\t', '"']) {
            return self.raw(text);
        }
        let mut out = String::from("\"");
        let mut slashes = 0;
        for c in text.chars() {
            match c {
                '\\' => slashes += 1,
                '"' => {
                    // Backslashes before a quote count double, plus one for it.
                    out.extend(std::iter::repeat_n('\\', slashes + 1));
                    slashes = 0;
                }
                _ => slashes = 0,
            }
            out.push(c);
        }
        out.extend(std::iter::repeat_n('\\', slashes));
        out.push('"');
        self.raw(&out);
    }
}

fn is_batch(exe: &Path) -> bool {
    exe.extension()
        .is_some_and(|e| e.eq_ignore_ascii_case("bat") || e.eq_ignore_ascii_case("cmd"))
}

/// A custom entry may be a batch file. cmd.exe would read characters in the
/// link (`&`, `|`, `%`) as commands; the standard library escapes them.
fn start_batch(o: &Opener, link: &Link) -> Result<(), LaunchError> {
    use std::os::windows::process::CommandExt;
    if !o.exe.is_file() {
        return Err(LaunchError::NotFound(o.exe.clone()));
    }
    let mut command = std::process::Command::new(&o.exe);
    if !o.custom_args.trim().is_empty() {
        command.raw_arg(o.custom_args.trim());
    }
    command
        .arg(link.url())
        .creation_flags((DETACHED_PROCESS | CREATE_NEW_PROCESS_GROUP).0)
        .spawn()
        .map(drop)
        .map_err(|e| LaunchError::Refused {
            exe: o.exe.clone(),
            reason: e.to_string(),
        })
}

/// Starts `exe` on its own: no console, no inherited handles, not tied to us.
pub fn start(exe: &Path, args: &str) -> Result<(), LaunchError> {
    start_as(exe, args, false)
}

/// `hidden` asks the program not to show its first window.
fn start_as(exe: &Path, args: &str, hidden: bool) -> Result<(), LaunchError> {
    if !exe.is_file() {
        return Err(LaunchError::NotFound(exe.into()));
    }
    let command = format!("\"{}\" {args}", exe.display());
    let mut command: Vec<u16> = command.encode_utf16().chain([0]).collect();
    let mut startup = STARTUPINFOW {
        cb: size_of::<STARTUPINFOW>() as u32,
        ..Default::default()
    };
    if hidden {
        // wShowWindow is 0 by default, which is SW_HIDE.
        startup.dwFlags = STARTF_USESHOWWINDOW;
    }
    let mut process = PROCESS_INFORMATION::default();
    unsafe {
        // For some damaged programs Windows shows a message and does not come
        // back until it is closed. We say it ourselves. Only for this thread:
        // the browser would inherit the setting for the whole process.
        let mut before = THREAD_ERROR_MODE::default();
        let quiet = SetThreadErrorMode(
            SEM_FAILCRITICALERRORS | SEM_NOOPENFILEERRORBOX,
            Some(&mut before),
        )
        .is_ok();
        let started = CreateProcessW(
            &HSTRING::from(exe.as_os_str()),
            Some(PWSTR(command.as_mut_ptr())),
            None,
            None,
            false,
            DETACHED_PROCESS | CREATE_NEW_PROCESS_GROUP,
            None,
            PCWSTR::null(),
            &startup,
            &mut process,
        );
        if quiet {
            let _ = SetThreadErrorMode(before, None);
        }
        started.map_err(|e| LaunchError::Refused {
            exe: exe.into(),
            reason: e.message(),
        })?;
        let _ = CloseHandle(process.hThread);
        let _ = CloseHandle(process.hProcess);
    }
    Ok(())
}

/// File name of the settings app, which sits next to the link handler.
pub const SETTINGS_EXE: &str = "browser_picker_settings.exe";
/// File name of the link handler, the program Windows knows.
pub const HANDLER_EXE: &str = "browser_picker.exe";

/// Path of our other program, in the folder this one runs from.
pub fn sibling(name: &str) -> PathBuf {
    std::env::current_exe()
        .unwrap_or_default()
        .with_file_name(name)
}

/// Opens the settings app. `args` are its own, e.g. `["--first-run"]`; see
/// docs/ARCHITECTURE.md.
pub fn open_settings(args: &[&str]) -> Result<(), LaunchError> {
    let mut line = Args::default();
    for a in args {
        line.quoted(a);
    }
    start(&sibling(SETTINGS_EXE), &line.0)
}

/// Has the settings app look for an update, without a window. It notes what it
/// finds in `State::update_available` and ends; it installs nothing.
pub fn check_for_updates() -> Result<(), LaunchError> {
    start_as(&sibling(SETTINGS_EXE), "--check-updates", true)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::rules::Target;

    const URL: &str = "https://a.com/x?y=1&z=%20";

    fn line(
        family: Family,
        target: Target,
        private: Option<&'static str>,
        custom: &str,
        profile: Option<&str>,
    ) -> String {
        let o = Opener {
            target,
            exe: "x.exe".into(),
            family,
            profile_path: profile.map(PathBuf::from),
            private_flag: private,
            custom_args: custom.into(),
        };
        arguments(&o, &Link::parse(URL).unwrap())
    }

    #[test]
    fn command_lines() {
        let chromium = |t, p| line(Family::Chromium, t, p, "", None);
        assert_eq!(
            chromium(Target::profile("chrome", "Default"), None),
            format!("--profile-directory=Default {URL}")
        );
        assert_eq!(
            chromium(Target::profile("chrome", "Profile 1"), None),
            format!("\"--profile-directory=Profile 1\" {URL}")
        );
        assert_eq!(
            chromium(Target::private("edge"), Some("--inprivate")),
            format!("--inprivate {URL}")
        );
        assert_eq!(chromium(Target::browser("chrome"), None), URL);
        let both = Target {
            private: true,
            ..Target::profile("chrome", "Default")
        };
        assert_eq!(
            chromium(both, Some("--incognito")),
            format!("--profile-directory=Default --incognito {URL}")
        );

        let fox = |p, private| line(Family::Firefox, Target::browser("firefox"), private, "", p);
        assert_eq!(fox(None, None), format!("-url {URL}"));
        assert_eq!(
            fox(Some(r"C:\a b\p"), None),
            format!(r#"--profile "C:\a b\p" -url {URL}"#)
        );
        assert_eq!(
            fox(Some(r"C:\p"), Some("-private-window")),
            format!(r"--profile C:\p -private-window {URL}")
        );

        assert_eq!(
            line(
                Family::Plain,
                Target::browser("opera"),
                Some("--private"),
                "",
                None
            ),
            format!("--private {URL}")
        );
        let custom = r#"  --user-data-dir="C:\chrome debug" --x "#;
        assert_eq!(
            line(
                Family::Custom,
                Target::profile("custom", "n"),
                None,
                custom,
                None
            ),
            format!("{} {URL}", custom.trim())
        );
        assert_eq!(
            line(
                Family::Custom,
                Target::profile("custom", "n"),
                None,
                " ",
                None
            ),
            URL
        );
    }

    #[test]
    fn quoting() {
        for (text, want) in [
            ("plain", "plain"),
            ("", "\"\""),
            ("a b", "\"a b\""),
            (r#"a"b"#, r#""a\"b""#),
            (r"C:\a b\", r#""C:\a b\\""#),
            (r#"a\"b"#, r#""a\\\"b""#),
        ] {
            let mut a = Args::default();
            a.quoted(text);
            assert_eq!(a.0, want);
        }
    }

    #[test]
    fn a_batch_file_gets_the_link_and_cannot_be_tricked_by_it() {
        let t = crate::store::TestDir::new("batch");
        let bat = t.file(
            "my tool.bat",
            "@echo off\r\n>\"%~dp0out.tmp\" echo [%1] [%2]\r\nren \"%~dp0out.tmp\" out.txt\r\n",
        );
        let o = Opener {
            target: Target::profile("custom", "n"),
            exe: bat,
            family: Family::Custom,
            profile_path: None,
            private_flag: None,
            custom_args: "--flag".into(),
        };
        // If any part of the link were run, it would leave this file in the
        // folder the batch file runs in, which is ours.
        let name = format!("bp-hacked-{}.txt", std::process::id());
        let trap = format!("https://a.invalid/?x=1&echo>{name}&y=%TEMP%^|z");
        let link = Link::parse(&trap).unwrap();
        launch(&o, &link).unwrap();
        let out = t.0.join("out.txt");
        for _ in 0..200 {
            if out.exists() {
                break;
            }
            std::thread::sleep(std::time::Duration::from_millis(25));
        }
        let text = std::fs::read_to_string(out).unwrap();
        let ran = Path::new(&name).exists();
        let _ = std::fs::remove_file(&name);
        assert!(!ran, "part of the link was run as a command");
        assert_eq!(text.trim_end(), format!("[--flag] [\"{}\"]", link.url()));
    }

    #[test]
    fn failures_are_told_apart() {
        assert!(matches!(
            start(Path::new(r"C:\no\such.exe"), ""),
            Err(LaunchError::NotFound(_))
        ));
        let t = crate::store::TestDir::new("launch");
        let junk = t.file("junk.exe", "not a program");
        assert!(matches!(start(&junk, ""), Err(LaunchError::Refused { .. })));
    }
}
