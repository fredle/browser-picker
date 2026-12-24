//! A quiet "Enjoying this? Rate it on the Store" line.
//!
//! Rules (owner, 2026-12-09; Microsoft Store policy: no incentives, no
//! pressure, no star-rating question of our own):
//! - only when the app has a valid Store id;
//! - only after a genuinely good moment (`good_moment`), and never right
//!   after an error (`bad_moment` hides it);
//! - never in the first sessions: the line needs `MIN_GOOD_SESSIONS` sessions
//!   that each had a good moment;
//! - once per version at most, and never again after a click or a dismiss;
//! - state is kept in `state.json` only (core's `RateState`). Nothing is sent anywhere.

use browser_picker_core::state::RateState;

/// Sessions with a good moment needed before the line first appears.
pub const MIN_GOOD_SESSIONS: u32 = 3;

/// The Store's "write a review" page for `store_id`, when it looks like a
/// real Store id (12 or 14 letters and digits).
pub fn review_url(store_id: &str) -> Option<String> {
    let valid = matches!(store_id.len(), 12 | 14) && store_id.chars().all(|c| c.is_ascii_alphanumeric());
    valid.then(|| format!("ms-windows-store://review/?ProductId={store_id}"))
}

/// Whether the line may be offered now, ignoring this session's events.
fn eligible(state: &RateState, version: &str, store_id: &str) -> bool {
    review_url(store_id).is_some()
        && !state.closed
        && state.good_sessions >= MIN_GOOD_SESSIONS
        && state.shown_version != version
}

/// This session's side of the prompt. A good moment may happen on one tab and
/// the line is shown on another, so "shown" is only noted once it really is.
#[derive(Default)]
pub struct RatePrompt {
    counted: bool,
    earned: bool,
    visible: bool,
}

impl RatePrompt {
    /// A task just succeeded with nothing wrong. Returns true when `state`
    /// changed and should be saved.
    pub fn good_moment(&mut self, state: &mut RateState, store_id: &str) -> bool {
        if review_url(store_id).is_none() {
            return false;
        }
        self.earned = true;
        if self.counted {
            return false;
        }
        self.counted = true;
        state.good_sessions = state.good_sessions.saturating_add(1);
        true
    }

    /// Something failed: take the line away for this session.
    pub fn bad_moment(&mut self) {
        self.earned = false;
        self.visible = false;
    }

    /// Call where the line would be drawn. Returns whether to draw it, and
    /// whether `state` changed and should be saved.
    pub fn offer(&mut self, state: &mut RateState, version: &str, store_id: &str) -> (bool, bool) {
        if state.closed {
            return (false, false);
        }
        if !self.visible && self.earned && eligible(state, version, store_id) {
            self.visible = true;
            state.shown_version = version.to_owned();
            return (true, true);
        }
        (self.visible, false)
    }

    /// Clicked or dismissed: never ask again.
    pub fn close(&mut self, state: &mut RateState) {
        state.closed = true;
        self.visible = false;
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const ID: &str = "9NBLGGH4NNS1";

    /// One session: a good moment, then a look at where the line goes.
    fn session(state: &mut RateState, version: &str) -> bool {
        let mut prompt = RatePrompt::default();
        prompt.good_moment(state, ID);
        prompt.offer(state, version, ID).0
    }

    fn ready() -> RateState {
        RateState { good_sessions: MIN_GOOD_SESSIONS - 1, ..Default::default() }
    }

    #[test]
    fn needs_a_real_store_id() {
        assert_eq!(review_url(""), None);
        assert_eq!(review_url("9NBLGGH4NNS"), None);
        assert_eq!(review_url("9N-LGGH4NNS1"), None);
        assert!(review_url("XP99D661MJWKBX").is_some());
        assert_eq!(review_url(ID).as_deref(), Some("ms-windows-store://review/?ProductId=9NBLGGH4NNS1"));
        let mut state = ready();
        let mut prompt = RatePrompt::default();
        assert!(!prompt.good_moment(&mut state, ""));
        assert_eq!(state.good_sessions, MIN_GOOD_SESSIONS - 1);
    }

    #[test]
    fn not_in_the_first_sessions_and_once_per_session() {
        let mut state = RateState::default();
        for n in 1..MIN_GOOD_SESSIONS {
            assert!(!session(&mut state, "1.0.0"), "session {n} must stay quiet");
        }
        assert!(session(&mut state, "1.0.0"));
        assert_eq!(state.shown_version, "1.0.0");
        let mut prompt = RatePrompt::default();
        let before = state.good_sessions;
        prompt.good_moment(&mut state, ID);
        prompt.good_moment(&mut state, ID);
        assert_eq!(state.good_sessions, before + 1);
    }

    #[test]
    fn once_per_version_and_never_once_closed() {
        let mut state = ready();
        assert!(session(&mut state, "1.0.0"));
        assert!(!session(&mut state, "1.0.0"));
        assert!(session(&mut state, "1.1.0"));
        state.closed = true;
        assert!(!session(&mut state, "9.9.9"));
    }

    #[test]
    fn nothing_without_a_good_moment_or_after_an_error() {
        let mut state = RateState { good_sessions: MIN_GOOD_SESSIONS, ..Default::default() };
        let mut prompt = RatePrompt::default();
        assert_eq!(prompt.offer(&mut state, "1.0.0", ID), (false, false));
        prompt.good_moment(&mut state, ID);
        prompt.bad_moment();
        assert_eq!(prompt.offer(&mut state, "1.0.0", ID), (false, false));
    }
}
