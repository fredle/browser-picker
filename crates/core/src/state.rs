//! `state.json`: bookkeeping that changes often, kept apart from the user's
//! settings so writing it can never cost them a preference.

use crate::rules::Target;
use crate::settings::Settings;
use serde::{Deserialize, Serialize};
use serde_json::{Map, Value};

/// "Rate it on the Store" bookkeeping. Local only.
#[derive(Serialize, Deserialize, Clone, Debug, Default, PartialEq)]
pub struct RateState {
    /// Sessions (runs of the app) that had at least one good moment.
    #[serde(default)]
    pub good_sessions: u32,
    /// The version the line was last shown in.
    #[serde(default)]
    pub shown_version: String,
    /// Clicked or dismissed: never ask again.
    #[serde(default)]
    pub closed: bool,
}

#[derive(Clone, Debug, Default, PartialEq)]
pub struct State {
    pub rate: RateState,
    /// What was picked last, for the popup to preselect.
    pub last_used: Option<Target>,
    /// A newer version the settings app has seen, e.g. "0.2.1".
    pub update_available: Option<String>,
    /// When the popup last had the settings app look for an update (seconds
    /// since 1970).
    pub update_checked: Option<u64>,
    pub(crate) extra: Map<String, Value>,
}

impl State {
    pub fn parse(value: &Value) -> Option<(State, usize)> {
        let mut extra = value.as_object()?.clone();
        let mut skipped = 0;
        let state = State {
            rate: field(&mut extra, "rate", &mut skipped).unwrap_or_default(),
            last_used: field(&mut extra, "last_used", &mut skipped),
            update_available: field(&mut extra, "update_available", &mut skipped),
            update_checked: field(&mut extra, "update_checked", &mut skipped),
            extra,
        };
        Some((state, skipped))
    }

    pub fn to_value(&self) -> Value {
        let mut out = self.extra.clone();
        put(&mut out, "rate", Some(&self.rate));
        put(&mut out, "last_used", self.last_used.as_ref());
        put(&mut out, "update_available", self.update_available.as_ref());
        put(&mut out, "update_checked", self.update_checked.as_ref());
        Value::Object(out)
    }

    /// A link was opened, or setup confirmed. The popup calls this once per
    /// run; it never shows the rating line itself.
    pub fn record_good_session(&mut self) {
        self.rate.good_sessions = self.rate.good_sessions.saturating_add(1);
    }

    /// Older versions kept the rating state in settings.json.
    pub(crate) fn take_rate_from(&mut self, settings: &Settings) {
        if let Some(rate) = settings.legacy_rate() {
            self.rate = rate;
        }
    }
}

/// Takes a field out of `map`; one that does not fit counts as skipped.
pub(crate) fn field<T: serde::de::DeserializeOwned>(
    map: &mut Map<String, Value>,
    name: &str,
    skipped: &mut usize,
) -> Option<T> {
    let value = map.remove(name).filter(|v| !v.is_null())?;
    let parsed = serde_json::from_value(value).ok();
    *skipped += parsed.is_none() as usize;
    parsed
}

pub(crate) fn put<T: Serialize>(map: &mut Map<String, Value>, name: &str, value: Option<&T>) {
    if let Some(value) = value.and_then(|v| serde_json::to_value(v).ok()) {
        map.insert(name.to_owned(), value);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn round_trip_and_bad_fields() {
        let mut s = State::default();
        s.last_used = Some(Target::private("edge"));
        s.update_available = Some("0.3.0".into());
        s.update_checked = Some(1_800_000_000);
        assert_eq!(State::parse(&s.to_value()), Some((s, 0)));
        let v = serde_json::json!({"rate": 5, "update_available": "1"});
        let (s, skipped) = State::parse(&v).unwrap();
        assert_eq!((s.update_available.as_deref(), skipped), (Some("1"), 1));
        assert!(State::parse(&serde_json::json!([])).is_none());
    }
}
