//! The popup that asks which browser opens a link.
//!
//! Not built yet: this is the agreed entry point. See "The popup" in
//! docs/ARCHITECTURE.md for what it is given and what it must do.

use browser_picker_core::browsers::Roots;
use browser_picker_core::decide::Request;
use browser_picker_core::store::Store;

/// The window could not be created. The caller then opens the link in the
/// first browser that works.
#[derive(Debug)]
pub struct NotShown;

/// Shows the popup and returns when it has closed, having opened the link or
/// been cancelled. `Err` only if no window ever appeared: once the user has
/// seen it, the popup deals with every problem itself.
pub fn run(_request: &Request, _store: &Store, _roots: &Roots) -> Result<(), NotShown> {
    Err(NotShown)
}
