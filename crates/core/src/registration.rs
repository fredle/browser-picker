//! Registering as a Windows browser.
//!
//! Everything is per-user (HKCU), so no admin rights are needed. There is no
//! daemon and no autostart entry - Windows launches the link handler
//! directly. The Start Menu shortcut is Velopack's, not ours: it points at
//! the handler with no arguments, which opens the settings app, and Velopack
//! keeps it right across updates.

use crate::default_browser::{APP_NAME, DISPLAY_NAME, PROG_ID};
use crate::launch::{HANDLER_EXE, sibling};
use crate::registry::Windows;
use std::path::Path;

const CLIENTS: &str = r"Software\Clients\StartMenuInternet";

/// One key and the string values to set in it.
type Entry = (String, Vec<(&'static str, String)>);

/// Everything registration writes under HKCU, for the handler at `exe`.
fn entries(exe: &Path) -> Vec<Entry> {
    let command = format!("\"{}\" \"%1\"", exe.display());
    let icon = format!("{},0", exe.display());
    let class = format!(r"Software\Classes\{PROG_ID}");
    let client = format!(r"{CLIENTS}\{APP_NAME}");
    let caps = format!(r"{client}\Capabilities");
    vec![
        (
            class.clone(),
            vec![
                ("", "Browser Picker URL".into()),
                ("URL Protocol", String::new()),
            ],
        ),
        (
            format!(r"{class}\shell\open\command"),
            vec![("", command.clone())],
        ),
        (format!(r"{class}\DefaultIcon"), vec![("", icon.clone())]),
        (client.clone(), vec![("", DISPLAY_NAME.into())]),
        (format!(r"{client}\shell\open\command"), vec![("", command)]),
        (
            caps.clone(),
            vec![
                ("ApplicationName", DISPLAY_NAME.into()),
                (
                    "ApplicationDescription",
                    "Choose which browser profile to open links in".into(),
                ),
                ("ApplicationIcon", icon),
            ],
        ),
        (
            format!(r"{caps}\URLAssociations"),
            vec![("http", PROG_ID.into()), ("https", PROG_ID.into())],
        ),
        // Last, because this is what makes Windows look at the rest.
        (
            r"Software\RegisteredApplications".into(),
            vec![(APP_NAME, caps)],
        ),
    ]
}

/// Registers the link handler next to the running program, whichever of the
/// two programs that is.
pub fn register() -> windows::core::Result<()> {
    register_in(&Windows::new(), &sibling(HANDLER_EXE))
}

fn register_in(registry: &Windows, handler: &Path) -> windows::core::Result<()> {
    for (key, values) in entries(handler) {
        let values: Vec<(&str, &str)> = values.iter().map(|(n, v)| (*n, v.as_str())).collect();
        registry.write(&key, &values)?;
    }
    Ok(())
}

/// Removes everything [`register`] wrote. Parts already gone are fine.
pub fn unregister() {
    unregister_in(&Windows::new());
}

fn unregister_in(registry: &Windows) {
    registry.delete_value(r"Software\RegisteredApplications", APP_NAME);
    registry.delete_tree(&format!(r"Software\Classes\{PROG_ID}"));
    registry.delete_tree(&format!(r"{CLIENTS}\{APP_NAME}"));
}

#[cfg(test)]
mod tests {
    use super::*;

    /// The exact values 0.1.12 wrote: Windows ties the user's choice of
    /// default browser to them.
    #[test]
    fn same_entries_as_before() {
        let all = entries(Path::new(r"C:\A B\current\browser_picker.exe"));
        let get = |key: &str, name: &str| {
            all.iter()
                .find(|(k, _)| k == key)
                .and_then(|(_, v)| v.iter().find(|(n, _)| *n == name))
                .map(|(_, v)| v.as_str())
        };
        let cmd = Some(r#""C:\A B\current\browser_picker.exe" "%1""#);
        assert_eq!(
            get(r"Software\Classes\BrowserPickerURL\shell\open\command", ""),
            cmd
        );
        assert_eq!(
            get(
                r"Software\Clients\StartMenuInternet\BrowserPicker\shell\open\command",
                ""
            ),
            cmd
        );
        assert_eq!(
            get(r"Software\Classes\BrowserPickerURL", "URL Protocol"),
            Some("")
        );
        assert_eq!(
            get(r"Software\Classes\BrowserPickerURL\DefaultIcon", ""),
            Some(r"C:\A B\current\browser_picker.exe,0")
        );
        let caps = r"Software\Clients\StartMenuInternet\BrowserPicker\Capabilities";
        assert_eq!(
            get(r"Software\RegisteredApplications", "BrowserPicker"),
            Some(caps)
        );
        assert_eq!(
            get(&format!(r"{caps}\URLAssociations"), "https"),
            Some("BrowserPickerURL")
        );
        assert_eq!(all.len(), 8);
    }
}
