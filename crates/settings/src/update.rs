//! Self-update via Velopack from the download mirror on R2 (dl.highbough.org).
//!
//! `check()` / `install_and_restart()` back the "check for updates" UI. They
//! only work on a build that was installed by Velopack - a `cargo run` dev
//! build has no app id or install root for `UpdateManager` to find, and
//! `check()` then finds nothing rather than panicking.

use velopack::sources::HttpSource;
use velopack::{UpdateCheck, UpdateInfo, UpdateManager, VelopackApp};

/// The update feed: the release workflow copies each release here (R2, no
/// egress charge).
const FEED_URL: &str = "https://dl.highbough.org/browser-picker/updates";

/// Velopack's own start-up work for this program: the taskbar identity and
/// clearing out old packages. Nothing is applied here: updates are installed
/// only by [`install_and_restart`]. The install, update and uninstall hooks
/// go to the main program, `browser_picker.exe`, which answers them itself.
pub fn start() {
    VelopackApp::build().set_auto_apply_on_startup(false).run();
}

/// The running version, for display. Reads Velopack's local install manifest
/// when there is one (no network call); falls back to the version baked in
/// at compile time for a `cargo run` dev build, which Velopack doesn't know
/// about.
pub fn current_version() -> String {
    manager()
        .map(|um| um.get_current_version_as_string())
        .unwrap_or_else(|_| format!("{} (dev)", browser_picker_core::VERSION))
}

fn manager() -> Result<UpdateManager, String> {
    let source = HttpSource::new(FEED_URL);
    UpdateManager::new(source, None, None).map_err(|e| e.to_string())
}

/// Checks the feed for a newer version. `Ok(None)` covers both "up to
/// date" and "not an installed Velopack build" alike - there is nothing
/// actionable to show the user either way.
pub fn check() -> Option<UpdateInfo> {
    let um = manager().ok()?;
    match um.check_for_updates().ok()? {
        UpdateCheck::UpdateAvailable(info) => Some(*info),
        _ => None,
    }
}

/// Downloads the update and relaunches into it. Does not return on success -
/// the whole point is that the running process gets replaced.
pub fn install_and_restart(info: &UpdateInfo) -> Result<(), String> {
    let um = manager()?;
    um.download_updates(info, None).map_err(|e| e.to_string())?;
    // Velopack restarts the main program, which opens this one again.
    um.apply_updates_and_restart(&info.TargetFullRelease)
        .map_err(|e| e.to_string())
}
