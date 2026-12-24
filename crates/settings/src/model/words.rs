//! Rules and what they open, in words.

use crate::i18n::Texts;
use browser_picker_core::browsers::{self, CUSTOM, Catalog, Choice, PrivateMode};
use browser_picker_core::lang::fill;
use browser_picker_core::rules::{Kind, Target};

/// What a pattern covers: "github.com and all its subdomains".
pub fn rule(t: &Texts, kind: &Kind, pattern: &str) -> String {
    let template = match kind {
        Kind::Site => t.words_site,
        // Without a `*` a domain pattern is exactly one host.
        Kind::Domain if !pattern.contains(['*', '?']) => t.words_host,
        Kind::Domain => t.words_domain,
        Kind::Pattern => t.words_pattern,
        Kind::Url => t.words_url,
        Kind::Other(_) => t.words_other,
    };
    // One placeholder per template, under different names.
    fill(template, &[("site", pattern), ("host", pattern), ("pattern", pattern)])
}

/// The name of a browser's private mode. The others are product names.
pub fn private_mode<'a>(t: &'a Texts, mode: &PrivateMode) -> &'a str {
    if mode.name == "Private window" { t.private_window } else { mode.name }
}

/// "Chrome — Work", "Edge — InPrivate"; says so when the browser or the
/// profile is not there.
pub fn target(t: &Texts, catalog: &Catalog, choices: &[Choice], target: &Target) -> String {
    let found = choices.iter().find(|c| {
        c.target.browser == target.browser && (target.dir.is_none() || c.target.dir == target.dir)
    });
    let browser = found
        .map(|c| c.browser_name.clone())
        .or_else(|| catalog.browsers.iter().find(|b| b.id == target.browser).map(|b| b.name.clone()))
        .or_else(|| browsers::known_name(&target.browser).map(str::to_owned));
    let custom = target.browser == CUSTOM;
    let name = match (&target.dir, found) {
        _ if custom => target.dir.clone().unwrap_or_else(|| t.custom_browser.into()),
        (Some(_), Some(c)) => c.label(),
        (Some(dir), None) => format!("{} \u{2014} {dir}", browser.clone().unwrap_or_else(|| target.browser.clone())),
        (None, _) => browser.clone().unwrap_or_else(|| target.browser.trim_start_matches("reg:").to_owned()),
    };
    if found.is_none() {
        let gone = if custom || browser.is_some() && target.dir.is_some() { t.rule_not_found } else { t.rule_not_installed };
        return fill(gone, &[("name", &name)]);
    }
    match found.and_then(|c| c.private) {
        Some(mode) if target.private => format!("{name} ({})", private_mode(t, &mode)),
        _ => name,
    }
}
