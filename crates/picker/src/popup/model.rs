//! Everything the popup shows and how it reacts, without a window: what
//! [`super::window`] draws, sends keys and clicks to, and acts for.

use super::address::Address;
use super::keys::Key;
use crate::i18n::Texts;
use browser_picker_core::browsers::{self, Catalog, Choice, Missing};
use browser_picker_core::decide::Ask;
use browser_picker_core::lang::fill;
use browser_picker_core::launch::LaunchError;
use browser_picker_core::link::Link;
use browser_picker_core::rules::{self, Kind, Rule, Target};
use browser_picker_core::settings::Settings;
use browser_picker_core::wrapped::is_opaque_wrapper;

/// Everything on screen that can be pointed at, focused or read out.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum Id {
    Title,
    /// How many links wait behind this one.
    More,
    Close,
    Host,
    Path,
    Expand,
    Note,
    Strip(usize),
    List,
    Row(usize),
    Private(usize),
    Thumb,
    Always,
    RuleNote,
    Copy,
    Rules,
    Update,
    Hint,
}

/// What the window must do after a key or click. The model has already
/// changed itself; anything but `None` also means "draw again".
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Action {
    None,
    Redraw,
    Open {
        row: usize,
        private: bool,
    },
    /// Done with this link; the next one, if any, is shown.
    Cancel,
    Copy,
    /// The settings app, starting a rule for this link.
    Rules,
    Settings,
}

/// A line across the popup that says what went wrong or needs attention.
#[derive(Clone, Debug, PartialEq)]
pub struct Strip {
    pub text: String,
    pub error: bool,
    /// Opens the settings app when clicked.
    pub settings: bool,
}

#[derive(Clone, Debug, PartialEq)]
pub struct Row {
    pub choice: Choice,
    pub name: String,
    pub detail: String,
}

impl Row {
    /// For a screen reader and for messages: `Work, Chrome`.
    pub fn spoken(&self) -> String {
        if self.detail.is_empty() {
            self.name.clone()
        } else {
            format!("{}, {}", self.name, self.detail)
        }
    }
}

#[derive(Clone)]
pub struct Model {
    pub texts: &'static Texts,
    pub link: Link,
    pub address: Address,
    /// What "always" makes a rule for: the host without `www.`.
    pub site: String,
    why: Ask,
    rules: Vec<Rule>,
    catalog: Option<Catalog>,
    pub rows: Vec<Row>,
    pub selected: usize,
    pub focus: Id,
    /// Show where the keyboard is: from the first Tab or arrow key on.
    pub ring: bool,
    pub always: bool,
    /// Waiting for the mail filter's answer.
    pub resolving: bool,
    pub expanded: bool,
    /// The address does not fit on its line (set by the layout).
    pub can_expand: bool,
    /// How many of the strips there was room for (likewise).
    pub strips_shown: usize,
    pub copied: bool,
    /// The name of what would not start.
    failed: Option<(String, LaunchError)>,
    /// Something else that went wrong, in full.
    pub problem: Option<String>,
    pub is_default: bool,
    pub update: bool,
    pub more: usize,
    /// The user has begun to choose, so nothing may happen by itself.
    pub touched: bool,
}

impl Model {
    pub fn new(texts: &'static Texts, link: Link, why: Ask, rules: Vec<Rule>) -> Model {
        let mut m = Model {
            texts,
            address: Address::default(),
            site: String::new(),
            link,
            why,
            rules,
            catalog: None,
            rows: Vec::new(),
            selected: 0,
            focus: Id::List,
            ring: false,
            always: false,
            resolving: false,
            expanded: false,
            can_expand: false,
            strips_shown: usize::MAX,
            copied: false,
            failed: None,
            problem: None,
            is_default: true,
            update: false,
            more: 0,
            touched: false,
        };
        m.readdress();
        m
    }

    /// Moves on to another link, keeping the browsers.
    pub fn next(&mut self, link: Link, why: Ask, rules: Vec<Rule>, last_used: Option<&Target>) {
        self.link = link;
        self.why = why;
        self.rules = rules;
        self.failed = None;
        self.problem = None;
        self.always = false;
        self.resolving = false;
        self.expanded = false;
        self.copied = false;
        self.touched = false;
        self.focus = Id::List;
        self.select(last_used);
        self.readdress();
    }

    fn readdress(&mut self) {
        self.address = Address::of(&self.link);
        self.site = rules::site_of(self.link.effective_host());
    }

    pub fn set_catalog(
        &mut self,
        catalog: Catalog,
        settings: &Settings,
        last_used: Option<&Target>,
    ) {
        let before = self
            .rows
            .get(self.selected)
            .map(|r| r.choice.target.clone());
        self.rows = rows(catalog.choices(settings));
        self.catalog = Some(catalog);
        self.select(before.as_ref().filter(|_| self.touched).or(last_used));
        if matches!(self.focus, Id::Private(_)) {
            self.focus = Id::List;
        }
    }

    pub fn set_rules(&mut self, rules: Vec<Rule>) {
        self.rules = rules;
    }

    fn select(&mut self, target: Option<&Target>) {
        self.selected = target
            .and_then(|t| {
                self.rows.iter().position(|r| {
                    r.choice.target.browser == t.browser && r.choice.target.dir == t.dir
                })
            })
            .unwrap_or(0);
    }

    /// The mail filter answered, or never will.
    pub fn resolved(&mut self, url: Option<&str>) {
        self.resolving = false;
        if let Some(url) = url {
            self.link.set_resolved(url);
            self.readdress();
        }
    }

    /// Whether a rule may still open this link by itself.
    pub fn may_open_by_rule(&self) -> bool {
        !self.touched && self.failed.is_none() && !matches!(self.why, Ask::Bypassed)
    }

    /// Why the user is asked, when a late answer changed it.
    pub fn set_why(&mut self, why: Ask) {
        self.why = why;
    }

    pub fn open_failed(&mut self, name: String, error: LaunchError) {
        self.failed = Some((name, error));
        self.touched = true;
    }

    pub fn catalog(&self) -> Option<&Catalog> {
        self.catalog.as_ref()
    }

    pub fn target(&self, row: usize, private: bool) -> Target {
        Target {
            private,
            ..self.rows[row].choice.target.clone()
        }
    }

    /// The rule to save, if the user wants one.
    pub fn new_rule(&self, target: &Target) -> Option<Rule> {
        self.always
            .then(|| Rule::new(Kind::Site, &self.site, target.clone()))
    }

    // ── What it says ──────────────────────────────────────────────────────

    pub fn title(&self) -> String {
        format!(
            "{}: {}",
            browser_picker_core::default_browser::DISPLAY_NAME,
            self.address.host
        )
    }

    /// "Work, Chrome" for whatever a rule opens, even if it is gone.
    fn label(&self, target: &Target) -> String {
        let choice = self.catalog.as_ref().and_then(|c| c.choice(target));
        let name = choice
            .as_ref()
            .map_or_else(|| browsers::name_of(target), Choice::label);
        match choice.and_then(|c| c.private).filter(|_| target.private) {
            Some(mode) => format!("{name} ({})", mode.name),
            None => name,
        }
    }

    /// Under the address: how a wrapped link gets there.
    pub fn note(&self) -> Option<String> {
        let host = self.link.host();
        if self.resolving {
            Some(self.texts.resolving.to_owned())
        } else if self.link.destination().is_some() {
            let plain = [
                "google.",
                "facebook.com",
                "instagram.com",
                "linkedin.com",
                "slack-redir.net",
            ];
            let filter = !plain.iter().any(|p| host.contains(p));
            Some(fill(
                if filter {
                    self.texts.through_filter
                } else {
                    self.texts.through_host
                },
                &[("host", host)],
            ))
        } else {
            is_opaque_wrapper(host).then(|| self.texts.filter_hides.to_owned())
        }
    }

    pub fn strips(&self) -> Vec<Strip> {
        let t = self.texts;
        let error = |text| Strip {
            text,
            error: true,
            settings: false,
        };
        let failed = |name: &str, e: &LaunchError| {
            let mut text = fill(t.launch_failed, &[("name", name)]);
            if let LaunchError::Refused { reason, .. } = e {
                // Windows leaves the place for the program's name open.
                text = format!("{text} {}", reason.trim().replace("%1", name));
            }
            text
        };
        let mut out = Vec::new();
        if let Some((name, e)) = &self.failed {
            out.push(error(failed(name, e)));
        } else {
            match &self.why {
                Ask::TargetMissing { rule, missing } => {
                    let text = match missing {
                        Missing::Browser => t.rule_browser_gone,
                        Missing::Profile => t.rule_profile_gone,
                    };
                    let browser = browsers::name_of(&rule.target);
                    out.push(error(fill(
                        text,
                        &[("site", &rule.pattern), ("browser", &browser)],
                    )));
                }
                Ask::LaunchFailed { rule, error: e } => {
                    out.push(error(failed(&self.label(&rule.target), e)))
                }
                Ask::NoRule | Ask::Bypassed => {}
            }
        }
        out.extend(self.problem.clone().map(error));
        if self.catalog.is_none() {
            out.push(Strip {
                text: t.looking.into(),
                error: false,
                settings: false,
            });
        } else if self.rows.is_empty() {
            out.push(Strip {
                text: t.no_browsers.into(),
                error: true,
                settings: true,
            });
        }
        if !self.is_default {
            out.push(Strip {
                text: t.not_default_warn.into(),
                error: false,
                settings: true,
            });
        }
        out
    }

    pub fn always_text(&self, site: &str) -> String {
        fill(self.texts.always_here, &[("site", site)])
    }

    /// The rule this link has already, under the tick.
    pub fn rule_note(&self) -> Option<String> {
        if matches!(self.why, Ask::TargetMissing { .. }) {
            return None; // the strip above has said it
        }
        let rule = &rules::find(&self.link, &self.rules)?.rule;
        let replaces =
            self.always && rules::for_site(&self.site, &self.rules).is_some_and(|r| r == rule);
        let text = if replaces {
            self.texts.rule_replaced
        } else {
            self.texts.rule_now
        };
        Some(fill(
            text,
            &[
                ("site", &rule.pattern),
                ("browser", &self.label(&rule.target)),
            ],
        ))
    }

    pub fn more_text(&self) -> Option<String> {
        match self.more {
            0 => None,
            1 => Some(self.texts.one_more.to_owned()),
            n => Some(fill(self.texts.many_more, &[("n", &n.to_string())])),
        }
    }

    /// Longer text for a pointer that rests on something.
    pub fn tip(&self, id: Id) -> Option<String> {
        match id {
            Id::Host | Id::Path if !self.expanded => Some(self.address.full.clone()),
            Id::Private(_) => Some(format!("{} (P)", self.texts.open_private)),
            Id::Close => Some(format!("{} (Esc)", self.texts.close)),
            Id::Expand => Some(
                if self.expanded {
                    self.texts.less
                } else {
                    self.texts.full_link
                }
                .to_owned(),
            ),
            Id::Row(i) => self.rows.get(i).map(|r| match &r.choice.email {
                Some(email) if !r.detail.contains(email.as_str()) => {
                    format!("{}\n{email}", r.spoken())
                }
                _ => r.spoken(),
            }),
            _ => None,
        }
    }

    // ── What it does ──────────────────────────────────────────────────────

    pub fn enabled(&self, id: Id) -> bool {
        id != Id::Always || !(self.resolving || self.rows.is_empty())
    }

    /// Stops of the Tab key, top to bottom.
    pub fn stops(&self) -> Vec<Id> {
        let mut out = vec![Id::Close];
        if self.can_expand || self.expanded {
            out.push(Id::Expand);
        }
        out.extend(
            self.strips()
                .iter()
                .enumerate()
                .take(self.strips_shown)
                .filter(|(_, s)| s.settings)
                .map(|(i, _)| Id::Strip(i)),
        );
        if let Some(row) = self.rows.get(self.selected) {
            out.push(Id::List);
            if row.choice.private.is_some() {
                out.push(Id::Private(self.selected));
            }
        }
        if self.enabled(Id::Always) {
            out.push(Id::Always);
        }
        out.extend([Id::Copy, Id::Rules]);
        if self.update {
            out.push(Id::Update);
        }
        out
    }

    pub fn key(&mut self, key: Key) -> Action {
        self.touched = true;
        match key {
            Key::Pick(row) if row < self.rows.len() => {
                self.selected = row;
                Action::Open {
                    row,
                    private: false,
                }
            }
            Key::Pick(_) => Action::None,
            Key::Up => self.go(self.selected.saturating_sub(1)),
            Key::Down => self.go(self.selected + 1),
            Key::PageUp => self.go(self.selected.saturating_sub(5)),
            Key::PageDown => self.go(self.selected + 5),
            Key::Home => self.go(0),
            Key::End => self.go(usize::MAX),
            Key::Right if self.focus == Id::List && self.private_offered(self.selected) => {
                self.ring = true;
                self.focus = Id::Private(self.selected);
                Action::Redraw
            }
            Key::Left if matches!(self.focus, Id::Private(_)) => {
                self.focus = Id::List;
                Action::Redraw
            }
            Key::Left | Key::Right => Action::None,
            Key::Tab { back } => {
                self.ring = true;
                let stops = self.stops();
                let n = stops.len();
                let at = stops.iter().position(|s| *s == self.focus);
                self.focus = match at {
                    Some(i) => stops[(i + if back { n - 1 } else { 1 }) % n],
                    None => stops[0],
                };
                Action::Redraw
            }
            // The tick is not a button: Enter there opens, as in any dialog.
            Key::Enter if matches!(self.focus, Id::List | Id::Always) => {
                self.open(self.selected, false)
            }
            Key::Space if self.focus == Id::List => Action::None,
            Key::Enter | Key::Space => self.press(self.focus),
            Key::Private => self.open(self.selected, true),
            Key::Always => self.press(Id::Always),
            Key::Copy => Action::Copy,
            Key::Escape => Action::Cancel,
        }
    }

    /// A click, or its equivalent from the keyboard or a screen reader.
    pub fn press(&mut self, id: Id) -> Action {
        self.touched = true;
        if !self.enabled(id) {
            return Action::None;
        }
        match id {
            Id::Row(i) => {
                self.focus = Id::List;
                self.open(i, false)
            }
            Id::Private(i) => self.open(i, true),
            Id::Always => {
                self.always = !self.always;
                Action::Redraw
            }
            Id::Expand => {
                self.expanded = !self.expanded;
                Action::Redraw
            }
            Id::Close => Action::Cancel,
            Id::Copy => Action::Copy,
            Id::Rules => Action::Rules,
            Id::Update => Action::Settings,
            Id::Strip(i) if self.strips().get(i).is_some_and(|s| s.settings) => Action::Settings,
            _ => Action::None,
        }
    }

    /// Moves the keyboard to `id`, for a screen reader.
    pub fn focus_on(&mut self, id: Id) {
        match id {
            Id::Row(i) if i < self.rows.len() => {
                self.selected = i;
                self.focus = Id::List;
            }
            Id::Private(i) if self.private_offered(i) => {
                self.selected = i;
                self.focus = id;
            }
            _ if self.stops().contains(&id) => self.focus = id,
            _ => return,
        }
        self.touched = true;
        self.ring = true;
    }

    fn private_offered(&self, row: usize) -> bool {
        self.rows
            .get(row)
            .is_some_and(|r| r.choice.private.is_some())
    }

    fn open(&mut self, row: usize, private: bool) -> Action {
        if row >= self.rows.len() || (private && !self.private_offered(row)) {
            return Action::None;
        }
        self.selected = row;
        Action::Open { row, private }
    }

    fn go(&mut self, row: usize) -> Action {
        if self.rows.is_empty() {
            return Action::None;
        }
        self.ring = true;
        self.selected = row.min(self.rows.len() - 1);
        self.focus = match self.focus {
            Id::Private(_) if self.private_offered(self.selected) => Id::Private(self.selected),
            _ => Id::List,
        };
        Action::Redraw
    }
}

/// Names for the list. A browser with one entry goes by its own name, one of
/// several by its profile's.
fn rows(choices: Vec<Choice>) -> Vec<Row> {
    let mut out: Vec<Row> = choices
        .iter()
        .map(|c| {
            let siblings = choices
                .iter()
                .filter(|o| o.target.browser == c.target.browser && o.exe == c.exe)
                .count();
            let (name, detail) = if c.profile_name.is_empty() || siblings == 1 {
                (&c.browser_name, &c.profile_name)
            } else {
                (&c.profile_name, &c.browser_name)
            };
            Row {
                choice: c.clone(),
                name: name.clone(),
                detail: detail.clone(),
            }
        })
        .collect();
    let clashes: Vec<bool> = out
        .iter()
        .map(|r| {
            out.iter()
                .filter(|o| (&o.name, &o.detail) == (&r.name, &r.detail))
                .count()
                > 1
        })
        .collect();
    for (r, _) in out.iter_mut().zip(clashes).filter(|(_, clash)| *clash) {
        if let Some(extra) = r.choice.email.as_ref().or(r.choice.target.dir.as_ref()) {
            r.detail = if r.detail.is_empty() {
                extra.clone()
            } else {
                format!("{} \u{b7} {extra}", r.detail)
            };
        }
    }
    out
}

/// A made-up set of browsers, for this and the layout's tests.
#[cfg(test)]
pub fn sample(count: usize) -> (Catalog, Settings) {
    use browser_picker_core::browsers::{Browser, Family, PrivateMode, Profile};
    let names = [
        "Work",
        "Home",
        "\u{5c71}\u{7530}\u{592a}\u{90ce}",
        "Client with a remarkably long profile name that never ends",
        "Home",
    ];
    let profile = |i: usize| Profile {
        dir: Some(format!("Profile {i}")),
        name: names[i % names.len()].into(),
        email: (i != 1).then(|| format!("person{i}@example.test")),
        ..Default::default()
    };
    let browser = |id: &str, name: &str, profiles, private| Browser {
        id: id.into(),
        name: name.into(),
        family: Family::Chromium,
        exe: format!(r"C:\{id}.exe").into(),
        profiles,
        private,
        args: String::new(),
    };
    let incognito = Some(PrivateMode {
        name: "Incognito",
        flag: "--incognito",
    });
    let mut browsers = Vec::new();
    if count > 2 {
        browsers.push(browser(
            "chrome",
            "Chrome",
            (0..count - 2).map(profile).collect(),
            incognito,
        ));
    }
    if count > 0 {
        browsers.push(browser(
            "firefox",
            "Firefox",
            vec![Profile {
                dir: Some("x".into()),
                name: "default".into(),
                ..Default::default()
            }],
            incognito,
        ));
    }
    if count > 1 {
        browsers.push(browser("reg:Tool", "Tool", vec![Profile::default()], None));
    }
    (Catalog { browsers }, Settings::default())
}

#[cfg(test)]
pub fn sample_model(texts: &'static Texts, url: &str, count: usize) -> Model {
    let mut m = Model::new(texts, Link::parse(url).unwrap(), Ask::NoRule, Vec::new());
    let (catalog, settings) = sample(count);
    m.set_catalog(catalog, &settings, None);
    m
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::i18n::texts;
    use browser_picker_core::lang::Lang;

    const URL: &str = "https://www.github.com/a/b";
    const MIMECAST: &str = "https://url.uk.m.mimecastprotect.com/s/abc";

    fn model(count: usize) -> Model {
        sample_model(texts(Lang::En), URL, count)
    }

    fn with_rule(why: fn(Rule) -> Ask) -> Model {
        let rule = Rule::new(
            Kind::Site,
            "github.com",
            Target::profile("chrome", "Profile 0"),
        );
        let mut m = Model::new(
            texts(Lang::En),
            Link::parse(URL).unwrap(),
            why(rule.clone()),
            vec![rule],
        );
        let (c, s) = sample(5);
        m.set_catalog(c, &s, None);
        m
    }

    #[test]
    fn names_and_clashes() {
        let m = model(7);
        let names: Vec<_> = m
            .rows
            .iter()
            .map(|r| (r.name.as_str(), r.detail.as_str()))
            .collect();
        assert_eq!(names[0], ("Work", "Chrome"));
        assert_eq!(
            names[1],
            ("Home", "Chrome \u{b7} Profile 1"),
            "no email, so the folder"
        );
        assert_eq!(names[4], ("Home", "Chrome \u{b7} person4@example.test"));
        assert_eq!(names[5], ("Firefox", "default"));
        assert_eq!(names[6], ("Tool", ""));
        assert_eq!(m.rows[6].spoken(), "Tool");
    }

    #[test]
    fn last_used_is_preselected() {
        let (c, s) = sample(6);
        let mut m = model(0);
        let last = Target {
            private: true,
            ..Target::profile("firefox", "x")
        };
        m.set_catalog(c.clone(), &s, Some(&last));
        assert_eq!(m.selected, 4);
        m.set_catalog(c, &s, Some(&Target::browser("gone")));
        assert_eq!(m.selected, 0);
    }

    #[test]
    fn picking() {
        let mut m = model(6);
        assert_eq!(
            m.key(Key::Pick(2)),
            Action::Open {
                row: 2,
                private: false
            }
        );
        assert_eq!(m.key(Key::Pick(6)), Action::None);
        m.selected = 0;
        m.key(Key::Down);
        assert_eq!(
            m.key(Key::Enter),
            Action::Open {
                row: 1,
                private: false
            }
        );
        assert_eq!(
            m.key(Key::Private),
            Action::Open {
                row: 1,
                private: true
            }
        );
        assert_eq!(m.key(Key::End), Action::Redraw);
        assert_eq!(m.selected, 5);
        assert_eq!(m.key(Key::Private), Action::None, "no private mode here");
        assert_eq!(m.key(Key::Down), Action::Redraw);
        assert_eq!(m.selected, 5);
        assert_eq!(m.key(Key::Escape), Action::Cancel);
        assert_eq!(model(0).key(Key::Enter), Action::None);
        assert_eq!(model(0).key(Key::Down), Action::None);
    }

    #[test]
    fn tab_reaches_everything_and_comes_back() {
        let mut m = model(4);
        m.can_expand = true;
        m.update = true;
        m.is_default = false;
        let mut seen = vec![m.focus];
        loop {
            m.key(Key::Tab { back: false });
            if m.focus == Id::List {
                break;
            }
            seen.push(m.focus);
        }
        assert_eq!(
            seen,
            [
                Id::List,
                Id::Private(0),
                Id::Always,
                Id::Copy,
                Id::Rules,
                Id::Update,
                Id::Close,
                Id::Expand,
                Id::Strip(0)
            ]
        );
        m.key(Key::Tab { back: true });
        assert_eq!(m.focus, Id::Strip(0));
        assert_eq!(m.key(Key::Enter), Action::Settings);
        // The private button follows the selection.
        m.focus = Id::List;
        m.key(Key::Right);
        m.key(Key::Down);
        assert_eq!(m.focus, Id::Private(1));
        assert_eq!(
            m.key(Key::Enter),
            Action::Open {
                row: 1,
                private: true
            }
        );
        m.key(Key::End);
        assert_eq!(m.focus, Id::List, "the last row has no private button");
    }

    #[test]
    fn always_makes_a_site_rule() {
        let mut m = model(3);
        let target = m.target(0, false);
        assert_eq!(m.new_rule(&target), None);
        m.key(Key::Always);
        assert_eq!(
            m.new_rule(&target),
            Some(Rule::new(Kind::Site, "github.com", target))
        );
        m.focus = Id::Always;
        m.key(Key::Space);
        assert!(!m.always);
        assert_eq!(
            m.key(Key::Enter),
            Action::Open {
                row: 0,
                private: false
            }
        );
    }

    #[test]
    fn always_waits_for_the_mail_filter() {
        let mut m = sample_model(texts(Lang::En), MIMECAST, 3);
        assert_eq!(m.note().unwrap(), m.texts.filter_hides);
        m.resolving = true;
        assert_eq!(m.note().unwrap(), m.texts.resolving);
        assert_eq!(m.press(Id::Always), Action::None);
        assert!(!m.always && !m.stops().contains(&Id::Always));
        assert_eq!(
            m.key(Key::Pick(0)),
            Action::Open {
                row: 0,
                private: false
            },
            "browsers stay usable"
        );
        m.resolved(Some("https://www.work.example/page"));
        assert_eq!(
            (m.address.host.as_str(), m.site.as_str()),
            ("www.work.example", "work.example")
        );
        assert!(m.note().unwrap().contains("mail filter"));
        assert_eq!(m.press(Id::Always), Action::Redraw);
        assert_eq!(m.link.url(), MIMECAST);
    }

    #[test]
    fn nothing_opens_by_itself_once_touched() {
        let mut m = model(3);
        assert!(m.may_open_by_rule());
        m.key(Key::Down);
        assert!(!m.may_open_by_rule());
        assert!(!with_rule(|_| Ask::Bypassed).may_open_by_rule());
    }

    #[test]
    fn an_existing_rule_is_shown_and_replaced() {
        let mut m = with_rule(|_| Ask::Bypassed);
        assert_eq!(
            m.rule_note().unwrap(),
            "Your rule opens github.com in Chrome \u{2014} Work."
        );
        m.key(Key::Always);
        assert!(m.rule_note().unwrap().contains("will replace"));
        assert!(m.strips().is_empty());
    }

    #[test]
    fn problems_are_explained() {
        let m = with_rule(|rule| Ask::TargetMissing {
            rule,
            missing: Missing::Browser,
        });
        assert!(m.strips()[0].error && m.strips()[0].text.contains("github.com in Chrome"));
        assert_eq!(m.rule_note(), None);
        let refused = LaunchError::Refused {
            exe: "x".into(),
            reason: "%1 is not a program.\r\n".into(),
        };
        let mut m = model(3);
        m.open_failed("Work, Chrome".into(), refused);
        assert_eq!(
            m.strips()[0].text,
            "Couldn't open Work, Chrome. Work, Chrome is not a program."
        );
        let mut m = model(0);
        assert!(m.strips()[0].settings);
        assert_eq!(m.press(Id::Strip(0)), Action::Settings);
        assert_eq!(m.press(Id::Always), Action::None);
        m.next(
            Link::parse("https://b.test").unwrap(),
            Ask::NoRule,
            vec![],
            None,
        );
        assert_eq!(m.address.host, "b.test");
    }

    #[test]
    fn redirectors_are_not_called_mail_filters() {
        let note = |url| sample_model(texts(Lang::En), url, 1).note();
        assert_eq!(
            note("https://www.google.com/url?q=https://a.test/").unwrap(),
            "Goes through www.google.com first"
        );
        assert!(
            note("https://x.safelinks.protection.outlook.com/?url=https%3A%2F%2Fa.test%2F")
                .unwrap()
                .contains("mail filter")
        );
        assert_eq!(note("https://a.test/"), None);
    }
}
