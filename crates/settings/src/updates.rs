//! Self-update via Velopack from the download mirror on R2 (dl.highbough.org).
//! This is the only place updates are applied.
//!
//! It only works on a build Velopack installed: a `cargo run` build has no app
//! id or install root for `UpdateManager` to find, so checking fails without
//! touching the network.

use browser_picker_core::store::Store;
use std::sync::mpsc;
use std::time::Duration;
use velopack::sources::HttpSource;
use velopack::{UpdateCheck, UpdateInfo, UpdateManager, VelopackApp};

/// The update feed: the release workflow copies each release here (R2, no
/// egress charge).
const FEED_URL: &str = "https://dl.highbough.org/browser-picker/updates";
/// Velopack sets no time limit of its own.
const PATIENCE: Duration = Duration::from_secs(20);

/// Velopack's own start-up work for this program. Nothing is applied here.
/// The install, update and uninstall hooks go to the main program,
/// `browser_picker.exe`, which answers them itself.
pub fn start() {
    VelopackApp::build().set_auto_apply_on_startup(false).run();
}

fn manager() -> Result<UpdateManager, String> {
    UpdateManager::new(HttpSource::new(FEED_URL), None, None).map_err(|e| e.to_string())
}

/// The running version: Velopack's install manifest when there is one (no
/// network), else the one built in.
pub fn current_version() -> String {
    manager().map(|um| um.get_current_version_as_string()).unwrap_or_else(|_| browser_picker_core::VERSION.into())
}

/// A newer version, ready to be installed.
#[derive(Clone)]
pub struct Update {
    pub version: String,
    /// `None` only in tests.
    pub info: Option<Box<UpdateInfo>>,
}

#[derive(Clone)]
pub enum Checked {
    Newer(Update),
    UpToDate,
    /// Offline, the feed is down, or not an installed build.
    Failed,
}

/// Asks the feed. Gives up after [`PATIENCE`].
pub fn check() -> Checked {
    let (tx, rx) = mpsc::channel();
    std::thread::spawn(move || {
        let answer = manager().and_then(|um| um.check_for_updates().map_err(|e| e.to_string()));
        let _ = tx.send(match answer {
            Ok(UpdateCheck::UpdateAvailable(info)) => {
                Checked::Newer(Update { version: info.TargetFullRelease.Version.clone(), info: Some(info) })
            }
            Ok(_) => Checked::UpToDate,
            Err(_) => Checked::Failed,
        });
    });
    rx.recv_timeout(PATIENCE).unwrap_or(Checked::Failed)
}

/// Downloads the update and restarts into it: does not return on success.
pub fn install(update: &Update) -> Result<(), String> {
    let info = update.info.as_ref().ok_or("nothing to install")?;
    let um = manager()?;
    um.download_updates(info, None).map_err(|e| e.to_string())?;
    // Velopack restarts the main program, which opens this one again.
    um.apply_updates_and_restart(&info.TargetFullRelease).map_err(|e| e.to_string())
}

/// What `state.update_available` should become after a check: `None` to leave
/// it, `Some(value)` to write `value`.
pub fn new_note(stored: Option<&str>, checked: &Checked, current: &str) -> Option<Option<String>> {
    let new = match checked {
        Checked::Newer(u) => Some(u.version.clone()),
        Checked::UpToDate => None,
        // Unknown: keep the note, unless we are that version by now.
        Checked::Failed => match stored {
            Some(v) if numbers(v) <= numbers(current) => None,
            _ => return None,
        },
    };
    (new.as_deref() != stored).then_some(new)
}

fn numbers(version: &str) -> [u64; 3] {
    let mut out = [0; 3];
    for (slot, part) in out.iter_mut().zip(version.split(['.', '-', '+', ' '])) {
        *slot = part.parse().unwrap_or(0);
    }
    out
}

/// Writes the result of a check to state.json, for the popup to mention.
pub fn note(store: &Store, checked: &Checked, current: &str) {
    let stored = store.state().value.update_available;
    if let Some(new) = new_note(stored.as_deref(), checked, current) {
        // Nothing to tell anyone if it cannot be saved.
        let _ = store.update_state(|s| s.update_available = new);
    }
}

/// `--check-updates`: no window, never installs.
pub fn check_and_note(store: &Store) {
    note(store, &check(), &current_version());
}

#[cfg(test)]
mod tests {
    use super::*;
    use browser_picker_core::store::TestDir;

    fn newer(v: &str) -> Checked {
        Checked::Newer(Update { version: v.into(), info: None })
    }

    #[test]
    fn what_a_check_leaves_behind() {
        let n = |stored, checked, current| new_note(stored, &checked, current);
        assert_eq!(n(None, newer("0.3.0"), "0.2.0"), Some(Some("0.3.0".into())));
        assert_eq!(n(Some("0.3.0"), newer("0.3.0"), "0.2.0"), None);
        assert_eq!(n(Some("0.3.0"), Checked::UpToDate, "0.2.0"), Some(None));
        assert_eq!(n(None, Checked::UpToDate, "0.2.0"), None);
        // Offline: only forget a version we already have.
        assert_eq!(n(Some("0.3.0"), Checked::Failed, "0.2.0"), None);
        assert_eq!(n(Some("0.3.0"), Checked::Failed, "0.10.0"), Some(None));
        assert_eq!(n(None, Checked::Failed, "0.2.0"), None);
    }

    #[test]
    fn noted_in_state_without_losing_the_rest() {
        let dir = TestDir::new("updates");
        let store = Store::at(dir.0.clone(), None);
        store.update_state(|s| s.record_good_session()).unwrap();
        note(&store, &newer("9.0.0"), "0.2.0");
        let state = store.state().value;
        assert_eq!((state.update_available.as_deref(), state.rate.good_sessions), (Some("9.0.0"), 1));
        note(&store, &Checked::UpToDate, "0.2.0");
        assert_eq!(store.state().value.update_available, None);
    }
}
