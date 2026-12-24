//! The popup that asks which browser opens a link.
//!
//! A plain window that draws itself: this program starts for every link, so
//! it carries no toolkit. [`model`] is what is shown and how it reacts,
//! [`layout`] where it goes, [`paint`] how it looks; none of them needs a
//! window. [`window`] connects them to Windows, [`uia`] to screen readers.

mod address;
mod keys;
mod layout;
mod model;
mod paint;
mod pictures;
mod theme;
mod uia;
mod window;

use browser_picker_core::browsers::Roots;
use browser_picker_core::decide::Request;
use browser_picker_core::launch;
use browser_picker_core::store::Store;
use std::time::{SystemTime, UNIX_EPOCH};

/// The window could not be created. The caller then opens the link in the
/// first browser that works.
#[derive(Debug)]
pub struct NotShown;

/// Shows the popup and returns when it has closed, having opened the link or
/// been cancelled. `Err` only if no window ever appeared: once the user has
/// seen it, the popup deals with every problem itself.
pub fn run(request: &Request, store: &Store, roots: &Roots) -> Result<(), NotShown> {
    window::show(request, store, roots)?;
    look_for_updates(store);
    Ok(())
}

/// Someone who only ever sees the popup would never hear of a new version:
/// the settings app, which knows how to look, is asked to once a day.
fn look_for_updates(store: &Store) {
    let now = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map_or(0, |d| d.as_secs());
    // Noted first: if that fails, it would be asked on every link.
    if due(store.state().value.update_checked, now)
        && store.update_state(|s| s.update_checked = Some(now)).is_ok()
    {
        let _ = launch::check_for_updates();
    }
}

fn due(last: Option<u64>, now: u64) -> bool {
    // A time in the future is from a clock that has been put right since.
    last.is_none_or(|last| last > now || now - last >= 24 * 60 * 60)
}

#[cfg(test)]
mod tests {
    use super::due;

    #[test]
    fn updates_are_looked_for_once_a_day() {
        assert!(due(None, 1_000_000));
        assert!(!due(Some(1_000_000), 1_000_000 + 86_399));
        assert!(due(Some(1_000_000), 1_000_000 + 86_400));
        assert!(due(Some(2_000_000), 1_000_000));
    }
}
