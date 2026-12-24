//! Everything Browser Picker knows that is not a window: links, rules,
//! browsers, storage, launching and the Windows registration. Shared by the
//! link handler (`crates/picker`) and the settings app (`crates/settings`).
//!
//! Start with [`link::Link`], [`store::Store`] and [`decide::decide`]; the
//! overview is in `docs/ARCHITECTURE.md`.

pub mod browsers;
pub mod bypass;
pub mod decide;
pub mod default_browser;
pub mod glob;
pub mod handoff;
pub mod lang;
pub mod launch;
pub mod link;
pub mod registration;
pub mod registry;
pub mod resolver;
pub mod rules;
pub mod settings;
pub mod state;
pub mod store;
pub mod wrapped;

/// The app's version (both programs share it).
pub const VERSION: &str = env!("CARGO_PKG_VERSION");
