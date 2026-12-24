//! `settings.json`: the user's preferences.

use crate::state::{RateState, field, put};
use serde::{Deserialize, Serialize};
use serde_json::{Map, Value};

#[derive(Clone, Debug, Default, PartialEq)]
pub struct Settings {
    /// Ask the mail filter's server where an opaque wrapped link goes. Off by
    /// default: asking registers as a click on the original link. Links that
    /// carry their destination are always decoded, without any network.
    pub unwrap_wrapped_links: bool,
    /// The user's own entries: any program with its own flags.
    pub custom_browsers: Vec<CustomBrowser>,
    /// Keys (`Target::key`) of entries not to offer. A browser's id alone
    /// hides all of its profiles. Rules still open hidden entries.
    pub hidden: Vec<String>,
    /// Keys in the user's order. Anything not listed comes after, as found.
    pub order: Vec<String>,
    pub(crate) extra: Map<String, Value>,
}

#[derive(Serialize, Deserialize, Clone, Debug, Default, PartialEq, Eq)]
pub struct CustomBrowser {
    /// Shown on the picker card; also what rules point at, so keep it unique.
    pub name: String,
    pub exe: String,
    /// Passed to the exe verbatim (Windows quoting rules), before the URL.
    #[serde(default)]
    pub args: String,
}

impl Settings {
    /// The settings and how many parts had to be ignored; `None` if `value`
    /// is not a settings file at all.
    pub fn parse(value: &Value) -> Option<(Settings, usize)> {
        let mut extra = value.as_object()?.clone();
        let mut skipped = 0;
        let settings = Settings {
            unwrap_wrapped_links: field(&mut extra, "unwrap_wrapped_links", &mut skipped)
                .unwrap_or(false),
            custom_browsers: list(&mut extra, "custom_browsers", &mut skipped),
            hidden: list(&mut extra, "hidden", &mut skipped),
            order: list(&mut extra, "order", &mut skipped),
            extra,
        };
        Some((settings, skipped))
    }

    pub fn to_value(&self) -> Value {
        let mut out = self.extra.clone();
        out.remove("rate"); // lives in state.json now
        put(
            &mut out,
            "unwrap_wrapped_links",
            Some(&self.unwrap_wrapped_links),
        );
        put(&mut out, "custom_browsers", Some(&self.custom_browsers));
        put(&mut out, "hidden", Some(&self.hidden));
        put(&mut out, "order", Some(&self.order));
        Value::Object(out)
    }

    pub(crate) fn legacy_rate(&self) -> Option<RateState> {
        serde_json::from_value(self.extra.get("rate")?.clone()).ok()
    }
}

/// A list whose bad entries are skipped one by one.
fn list<T: serde::de::DeserializeOwned>(
    map: &mut Map<String, Value>,
    name: &str,
    skipped: &mut usize,
) -> Vec<T> {
    let entries: Vec<Value> = field(map, name, skipped).unwrap_or_default();
    let total = entries.len();
    let out: Vec<T> = entries
        .into_iter()
        .filter_map(|v| serde_json::from_value(v).ok())
        .collect();
    *skipped += total - out.len();
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn tolerant_reading() {
        let v = serde_json::json!({
            "unwrap_wrapped_links": "yes",
            "custom_browsers": [{"name": "A", "exe": "a.exe"}, {"name": 3}, "x"],
            "hidden": ["edge"],
        });
        let (s, skipped) = Settings::parse(&v).unwrap();
        assert_eq!(skipped, 3);
        assert_eq!(s.custom_browsers.len(), 1);
        assert_eq!(s.hidden, ["edge"]);
        assert!(!s.unwrap_wrapped_links);
        assert!(Settings::parse(&serde_json::json!([1])).is_none());
        assert_eq!(
            Settings::parse(&serde_json::json!({})),
            Some((Settings::default(), 0))
        );
    }
}
