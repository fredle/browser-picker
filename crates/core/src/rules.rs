//! "Always open this in profile X" rules: matching, explaining, editing.
//!
//! Rules are tried in order and the first match wins. The functions here work
//! on a plain list; [`crate::store::Store`] applies them to the saved one.

use crate::glob::{glob_match, is_glob};
use crate::link::{Link, LinkError, ascii_host, host_of, strip_web_scheme};
use crate::wrapped::under;
use serde::{Deserialize, Serialize};
use serde_json::{Map, Value};

/// How a rule's pattern is compared with a link.
#[derive(Serialize, Deserialize, Clone, Debug, PartialEq, Eq)]
#[serde(from = "String", into = "String")]
pub enum Kind {
    /// The host is this site or a subdomain of it. What new rules use.
    Site,
    /// Glob over the host only: `github.com` does not cover `gist.github.com`.
    Domain,
    /// Glob over the whole link.
    Pattern,
    /// The whole link, exactly (or as a glob, as it always was).
    Url,
    /// From a newer version: kept, but never matches.
    Other(String),
}

impl From<String> for Kind {
    fn from(s: String) -> Self {
        match s.as_str() {
            "site" => Kind::Site,
            "domain" => Kind::Domain,
            "pattern" => Kind::Pattern,
            "url" => Kind::Url,
            _ => Kind::Other(s),
        }
    }
}

impl From<Kind> for String {
    fn from(k: Kind) -> Self {
        k.as_str().to_owned()
    }
}

impl Kind {
    pub fn as_str(&self) -> &str {
        match self {
            Kind::Site => "site",
            Kind::Domain => "domain",
            Kind::Pattern => "pattern",
            Kind::Url => "url",
            Kind::Other(s) => s,
        }
    }
}

/// What a rule opens: a browser, one of its profiles, or its private mode.
#[derive(Serialize, Deserialize, Clone, Debug, PartialEq, Eq, Default)]
pub struct Target {
    /// Browser id: `chrome`, `edge`, `firefox`, ... or `custom`.
    pub browser: String,
    /// Profile folder; for `custom`, the entry's name.
    #[serde(default)]
    pub dir: Option<String>,
    #[serde(default)]
    pub private: bool,
}

impl Target {
    /// The browser itself, with whichever profile it chooses.
    pub fn browser(id: &str) -> Target {
        Target {
            browser: id.into(),
            dir: None,
            private: false,
        }
    }

    pub fn profile(id: &str, dir: &str) -> Target {
        Target {
            browser: id.into(),
            dir: Some(dir.into()),
            private: false,
        }
    }

    pub fn private(id: &str) -> Target {
        Target {
            browser: id.into(),
            dir: None,
            private: true,
        }
    }

    /// Stable text form, used in `Settings::hidden` and `order`: `chrome`,
    /// `chrome/Profile 1`, `edge|private`.
    pub fn key(&self) -> String {
        let mut key = self.browser.clone();
        if let Some(dir) = &self.dir {
            key.push('/');
            key.push_str(dir);
        }
        if self.private {
            key.push_str("|private");
        }
        key
    }
}

#[derive(Serialize, Deserialize, Clone, Debug, PartialEq)]
pub struct Rule {
    pub pattern: String,
    #[serde(rename = "type")]
    pub kind: Kind,
    #[serde(flatten)]
    pub target: Target,
    /// Fields this version does not know, written back unchanged.
    #[serde(flatten)]
    extra: Map<String, Value>,
}

impl Rule {
    pub fn new(kind: Kind, pattern: &str, target: Target) -> Rule {
        Rule {
            pattern: pattern.trim().to_owned(),
            kind,
            target,
            extra: Map::new(),
        }
    }

    pub fn key(&self) -> RuleKey {
        RuleKey {
            kind: self.kind.clone(),
            pattern: self.pattern.clone(),
        }
    }
}

/// Identifies a rule. Two keys are equal when the rules would match the same
/// links: capitals never matter, nor does `www.` for a site.
#[derive(Clone, Debug)]
pub struct RuleKey {
    pub kind: Kind,
    pub pattern: String,
}

impl RuleKey {
    pub fn new(kind: Kind, pattern: &str) -> RuleKey {
        RuleKey {
            kind,
            pattern: pattern.trim().to_owned(),
        }
    }

    fn is(&self, rule: &Rule) -> bool {
        self.kind == rule.kind
            && normal(&self.kind, &self.pattern) == normal(&rule.kind, &rule.pattern)
    }
}

impl PartialEq for RuleKey {
    fn eq(&self, other: &Self) -> bool {
        self.kind == other.kind
            && normal(&self.kind, &self.pattern) == normal(&other.kind, &other.pattern)
    }
}

fn normal(kind: &Kind, pattern: &str) -> String {
    if *kind == Kind::Site {
        site_of(pattern)
    } else {
        pattern.to_lowercase()
    }
}

/// A site pattern as it is compared: the bare host, without `www.`.
pub fn site_of(pattern: &str) -> String {
    let pattern = pattern.trim();
    if pattern.parse::<std::net::Ipv6Addr>().is_ok() {
        return pattern.to_lowercase();
    }
    let host = ascii_host(&host_of(pattern));
    match host.strip_prefix("www.") {
        Some(rest) if rest.contains('.') => rest.to_owned(),
        _ => host,
    }
}

/// Reads the saved list, skipping (and counting) entries that make no sense.
pub fn parse(value: &Value) -> Option<(Vec<Rule>, usize)> {
    let entries = value.as_array()?;
    let list: Vec<Rule> = entries
        .iter()
        .filter_map(|v| Rule::deserialize(v).ok())
        .collect();
    let skipped = entries.len() - list.len();
    Some((list, skipped))
}

pub(crate) fn to_value(list: &Vec<Rule>) -> Value {
    serde_json::to_value(list).unwrap_or(Value::Array(Vec::new()))
}

// ── Matching ──────────────────────────────────────────────────────────────

/// How a rule came to match.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Why {
    /// The link's host is the rule's site itself.
    SameSite,
    /// The link's host is a subdomain of the rule's site.
    Subdomain,
    /// The host fits the rule's domain pattern.
    Host,
    /// The whole link fits the rule's pattern.
    Address,
    /// The link is exactly the rule's address.
    ExactAddress,
}

fn why(rule: &Rule, url: &str, host: &str, host_only: bool) -> Option<Why> {
    match &rule.kind {
        Kind::Site => {
            let site = site_of(&rule.pattern);
            let host = ascii_host(host);
            if site.is_empty() {
                None
            } else if host == site {
                Some(Why::SameSite)
            } else if under(&host, &site) && host.parse::<std::net::Ipv4Addr>().is_err() {
                Some(Why::Subdomain)
            } else {
                None
            }
        }
        Kind::Domain => (!host.is_empty() && glob_match(&rule.pattern, host)).then_some(Why::Host),
        Kind::Pattern if !host_only => glob_match(&rule.pattern, url).then_some(Why::Address),
        Kind::Url if !host_only => {
            if url == rule.pattern {
                Some(Why::ExactAddress)
            } else {
                glob_match(&rule.pattern, url).then_some(Why::Address)
            }
        }
        _ => None,
    }
}

/// The rule that decides a link.
#[derive(Clone, Debug, PartialEq)]
pub struct Match {
    /// Position in the list.
    pub index: usize,
    pub rule: Rule,
    pub why: Why,
    /// It matched the address inside a wrapped link, not the link itself.
    pub on_destination: bool,
}

/// The first matching rule: judged on the real destination if the link is
/// wrapped and says so, then on the link as clicked.
pub fn find(link: &Link, rules: &[Rule]) -> Option<Match> {
    let first = |url: &str, host: &str, host_only: bool, on_destination: bool| {
        rules.iter().enumerate().find_map(|(index, rule)| {
            why(rule, url, host, host_only).map(|why| Match {
                index,
                rule: rule.clone(),
                why,
                on_destination,
            })
        })
    };
    link.destination()
        .and_then(|d| first(&d.url, &d.host, d.host_only, true))
        .or_else(|| first(link.url(), link.host(), false, false))
}

/// The full story of one link, for the "test a link" box and `--check`.
#[derive(Clone, Debug)]
pub struct Explanation {
    /// The host that was judged (the destination's, if the link is wrapped).
    pub host: String,
    /// Where a wrapped link really goes.
    pub destination: Option<String>,
    pub winner: Option<Match>,
    /// Positions of later rules that match too but lose to the winner.
    pub also: Vec<usize>,
}

pub fn explain(text: &str, rules: &[Rule]) -> Result<Explanation, LinkError> {
    let link = parse_loosely(text)?;
    let winner = find(&link, rules);
    let also = winner.as_ref().map_or(Vec::new(), |w| {
        let (url, host, host_only) = match link.destination() {
            Some(d) if w.on_destination => (d.url.as_str(), d.host.as_str(), d.host_only),
            _ => (link.url(), link.host(), false),
        };
        (w.index + 1..rules.len())
            .filter(|&i| why(&rules[i], url, host, host_only).is_some())
            .collect()
    });
    Ok(Explanation {
        host: link.effective_host().to_owned(),
        destination: link.destination().map(|d| d.url.clone()),
        winner,
        also,
    })
}

/// A link, or the same without `https://`, as people type it.
fn parse_loosely(text: &str) -> Result<Link, LinkError> {
    let text = text.trim();
    match Link::parse(text) {
        Err(LinkError::NotWeb) if bare_address(text) => Link::parse(&format!("https://{text}")),
        other => other,
    }
}

/// `host`, `host:8080` or either with a path; not `mailto:x@y` or `C:\x`.
fn bare_address(text: &str) -> bool {
    let authority = text.split(['/', '\\', '?', '#']).next().unwrap_or("");
    let port_ok = authority.starts_with('[')
        || authority
            .split_once(':')
            .is_none_or(|(_, port)| !port.is_empty() && port.bytes().all(|b| b.is_ascii_digit()));
    port_ok && !authority.contains('@') && looks_like_host(&host_of(authority))
}

/// The rule for exactly this site, if there is one: what "always use" set.
/// Covers old `domain` rules for the plain host as well.
pub fn for_site<'a>(host: &str, rules: &'a [Rule]) -> Option<&'a Rule> {
    let site = site_of(host);
    rules.iter().find(|r| is_for_site(r, &site))
}

fn is_for_site(rule: &Rule, site: &str) -> bool {
    !site.is_empty()
        && match rule.kind {
            Kind::Site => site_of(&rule.pattern) == site,
            Kind::Domain => !is_glob(&rule.pattern) && site_of(&rule.pattern) == site,
            _ => false,
        }
}

// ── Editing ───────────────────────────────────────────────────────────────

/// What [`add`] pushed out: rules the new one makes pointless, with their old
/// positions in ascending order. Undo is `remove` then `restore` of each.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Added {
    pub replaced: Vec<(usize, Rule)>,
}

/// Adds a rule at the top, replacing any for the same thing. A new site rule
/// also replaces an old `domain` rule for that plain host.
pub fn add(list: &mut Vec<Rule>, new: Rule) -> Added {
    let key = new.key();
    let site = (new.kind == Kind::Site).then(|| site_of(&new.pattern));
    let mut replaced = Vec::new();
    let mut kept = Vec::with_capacity(list.len() + 1);
    kept.push(new);
    for (i, r) in std::mem::take(list).into_iter().enumerate() {
        if key.is(&r) || site.as_ref().is_some_and(|s| is_for_site(&r, s)) {
            replaced.push((i, r));
        } else {
            kept.push(r);
        }
    }
    *list = kept;
    Added { replaced }
}

/// Replaces the rule `old` **in place**: rules match first to last, so an
/// edit must not change its priority. If the edit makes it equal to another
/// rule, that other one goes. If `old` has vanished, this is `add`.
pub fn update(list: &mut Vec<Rule>, old: &RuleKey, mut new: Rule) {
    let Some(at) = list.iter().position(|r| old.is(r)) else {
        add(list, new);
        return;
    };
    if new.extra.is_empty() {
        new.extra = list[at].extra.clone();
    }
    let key = new.key();
    list[at] = new;
    let mut i = 0;
    list.retain(|r| {
        let keep = i == at || !key.is(r);
        i += 1;
        keep
    });
}

pub fn remove(list: &mut Vec<Rule>, key: &RuleKey) -> Option<(usize, Rule)> {
    let at = list.iter().position(|r| key.is(r))?;
    Some((at, list.remove(at)))
}

/// Moves a rule so that it ends up at `index`. False if it is gone.
pub fn move_to(list: &mut Vec<Rule>, key: &RuleKey, index: usize) -> bool {
    let Some((_, rule)) = remove(list, key) else {
        return false;
    };
    list.insert(index.min(list.len()), rule);
    true
}

/// Puts a rule back at `index`, in place of any equal one made meanwhile.
pub fn restore(list: &mut Vec<Rule>, index: usize, rule: Rule) {
    let key = rule.key();
    list.retain(|r| !key.is(r));
    list.insert(index.min(list.len()), rule);
}

// ── Making a rule from what someone pasted ────────────────────────────────

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Problem {
    Empty,
    /// An address, but not a web one (`mailto:`, `file:`, ...).
    NotWeb,
    /// Not something a link could ever match.
    NotAnAddress,
}

/// A rule suggestion for some text.
#[derive(Clone, Debug, PartialEq)]
pub struct Inferred {
    pub kind: Kind,
    pub pattern: String,
    pub problem: Option<Problem>,
    /// Narrower choices for a full address: under this path, or only it.
    pub alternatives: Vec<(Kind, String)>,
}

impl Inferred {
    pub fn is_valid(&self) -> bool {
        self.problem.is_none()
    }
}

/// Turns anything pasted (a link, a site, a wrapped link, a pattern) into a
/// suggested rule.
pub fn infer(text: &str) -> Inferred {
    let text = text.trim().trim_matches(['<', '>', '"', '\'']).trim();
    let give = |kind: Kind, pattern: &str, problem| Inferred {
        kind,
        pattern: pattern.to_owned(),
        problem,
        alternatives: Vec::new(),
    };
    if text.is_empty() {
        return give(Kind::Site, "", Some(Problem::Empty));
    }
    // `?` alone is a query string, and brackets are IPv6: only `*` says glob.
    if text.contains('*') {
        // `*.github.com` is how people write "github.com and below".
        if let Some(site) = text.strip_prefix("*.")
            && looks_like_host(site)
        {
            return give(Kind::Site, &site_of(site), None);
        }
        let kind = if text.contains(['/', ':']) {
            Kind::Pattern
        } else {
            Kind::Domain
        };
        let problem = validate(&kind, text);
        return give(kind, text, problem);
    }
    let link = match parse_loosely(text) {
        Ok(link) => link,
        Err(e) => {
            let other_scheme = text.split_once(':').is_some_and(|(s, rest)| {
                s.len() > 1
                    && s.bytes()
                        .all(|b| b.is_ascii_alphanumeric() || b"+-.".contains(&b))
                    && !rest.is_empty()
            });
            let problem = match e {
                LinkError::NotWeb if other_scheme => Problem::NotWeb,
                _ => Problem::NotAnAddress,
            };
            return give(Kind::Site, text, Some(problem));
        }
    };
    let site = site_of(link.effective_host());
    let mut out = give(Kind::Site, &site, validate(&Kind::Site, &site));
    // The page itself, unless only the front page was given.
    let url = link.effective_url();
    if out.is_valid() && link.destination().is_none_or(|d| !d.host_only) {
        let after = strip_web_scheme(url)
            .unwrap_or(url)
            .trim_start_matches(['/', '\\']);
        let path = after.find(['/', '?', '#']).map_or("", |i| &after[i..]);
        let folders = path.split(['?', '#']).next().unwrap_or("");
        if let Some(first) = folders.split('/').find(|s| !s.is_empty()) {
            out.alternatives.push((
                Kind::Pattern,
                format!("*://{}/{first}*", link.effective_host()),
            ));
        }
        if !matches!(path, "" | "/") {
            out.alternatives.push((Kind::Url, url.to_owned()));
        }
    }
    out
}

/// Why a rule could never match anything, if so. For the edit form.
pub fn validate(kind: &Kind, pattern: &str) -> Option<Problem> {
    let pattern = pattern.trim();
    if pattern.is_empty() {
        return Some(Problem::Empty);
    }
    let ok = match kind {
        Kind::Site => looks_like_host(&host_of(pattern)),
        // A host never contains these.
        Kind::Domain => !pattern.contains(|c: char| c.is_whitespace() || "/\\@#".contains(c)),
        // Links are never handed over with spaces or without a scheme.
        Kind::Pattern | Kind::Url => {
            !pattern.contains(char::is_whitespace)
                && (is_glob(pattern) || Link::parse(pattern).is_ok())
        }
        Kind::Other(_) => true,
    };
    (!ok).then_some(Problem::NotAnAddress)
}

fn looks_like_host(host: &str) -> bool {
    if host.parse::<std::net::Ipv6Addr>().is_ok() {
        return true;
    }
    host.len() <= 253
        && host.split('.').all(|label| {
            !label.is_empty()
                && label.len() <= 63
                && !label.starts_with('-')
                && label
                    .chars()
                    .all(|c| c.is_alphanumeric() || c == '-' || c == '_')
        })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn rule(kind: &str, pattern: &str, browser: &str, dir: Option<&str>) -> Rule {
        Rule::new(
            Kind::from(kind.to_owned()),
            pattern,
            Target {
                browser: browser.into(),
                dir: dir.map(Into::into),
                private: false,
            },
        )
    }

    fn site(pattern: &str) -> Rule {
        rule("site", pattern, "chrome", Some("Default"))
    }

    fn hit(url: &str, list: &[Rule]) -> Option<usize> {
        find(&Link::parse(url).unwrap(), list).map(|m| m.index)
    }

    fn patterns(list: &[Rule]) -> Vec<&str> {
        list.iter().map(|r| r.pattern.as_str()).collect()
    }

    #[test]
    fn saved_format_is_unchanged() {
        let old = r#"[{"pattern":"github.com","type":"domain","browser":"chrome","dir":"Profile 1","private":false},{"pattern":"x","type":"url","browser":"edge","dir":null,"private":true}]"#;
        let (list, skipped) = parse(&serde_json::from_str(old).unwrap()).unwrap();
        assert_eq!(skipped, 0);
        assert_eq!(list[1].target, Target::private("edge"));
        assert_eq!(to_value(&list), serde_json::from_str::<Value>(old).unwrap());
    }

    #[test]
    fn old_kinds_behave_as_before() {
        let list = [
            rule("domain", "*.example.com", "chrome", Some("Profile 1")),
            rule("pattern", "*/secret/*", "edge", Some("Default")),
            rule("domain", "github.com", "chrome", None),
            rule("url", "https://a.com/x", "edge", None),
        ];
        // First match in list order wins.
        assert_eq!(hit("https://a.example.com/secret/x", &list), Some(0));
        assert_eq!(hit("https://other.net/secret/x", &list), Some(1));
        assert_eq!(hit("https://nope.net/", &list), None);
        // Domain rules see the host only, and exactly.
        assert_eq!(hit("https://github.com/x", &list), Some(2));
        assert_eq!(hit("https://GitHub.com:443/x", &list), Some(2));
        assert_eq!(hit("https://gist.github.com/x", &list), None);
        assert_eq!(hit("https://www.github.com/x", &list), None);
        assert_eq!(hit("https://evil.net/?q=github.com", &list), None);
        assert_eq!(hit("https://a.com/x", &list), Some(3));
        assert_eq!(hit("https://a.com/x/y", &list), None);
        assert_eq!(hit("https://example.com/", &list), None);
        // A kind from the future is carried along and never matches.
        assert_eq!(
            hit("https://a.com/", &[rule("regex", "*", "edge", None)]),
            None
        );
    }

    #[test]
    fn site_rules() {
        let list = [site("GitHub.com")];
        assert_eq!(hit("https://github.com/", &list), Some(0));
        assert_eq!(hit("https://www.github.com/", &list), Some(0));
        assert_eq!(hit("https://gist.GITHUB.com./x", &list), Some(0));
        assert_eq!(hit("https://notgithub.com/", &list), None);
        assert_eq!(hit("https://github.com.evil.net/", &list), None);
        assert_eq!(hit("https://github.com\\@evil.net/", &list), Some(0));
        assert_eq!(hit("https://github.com@evil.net/", &list), None);
        // A leading www. on the pattern is ignored; a deeper one is not.
        assert_eq!(
            hit("https://github.com/", &[site("www.github.com")]),
            Some(0)
        );
        assert_eq!(hit("https://github.com/", &[site("gist.github.com")]), None);
        // Addresses are not families of names.
        assert_eq!(hit("http://10.0.0.1/", &[site("0.0.1")]), None);
        assert_eq!(hit("http://10.0.0.1:8080/", &[site("10.0.0.1")]), Some(0));
        assert_eq!(hit("http://localhost:3000/", &[site("localhost")]), Some(0));
        assert_eq!(hit("http://[::1]/", &[site("[::1]")]), Some(0));
        assert_eq!(
            hit("https://xn--mller-kva.de/", &[site("müller.de")]),
            Some(0)
        );
        assert_eq!(hit("https://a.com/", &[site("")]), None);
    }

    #[test]
    fn wrapped_links_are_judged_by_destination_first() {
        let url = "https://eur01.safelinks.protection.outlook.com/?url=https%3A%2F%2Fwork.example%2Fdoc&data=1";
        let outlook = rule("domain", "*.outlook.com", "edge", None);
        let list = [outlook.clone(), site("work.example")];
        let m = find(&Link::parse(url).unwrap(), &list).unwrap();
        assert_eq!((m.index, m.on_destination), (1, true));
        // No rule for the destination: the wrapper's own rule still counts.
        let m = find(&Link::parse(url).unwrap(), &[outlook]).unwrap();
        assert_eq!((m.index, m.on_destination), (0, false));
        // Only the site is known: rules about pages must not guess.
        let url = "https://url.uk.m.mimecastprotect.com/s/abc?domain=work.example";
        assert_eq!(
            hit(
                url,
                &[
                    rule("pattern", "https://work.example/*", "edge", None),
                    site("work.example")
                ]
            ),
            Some(1)
        );
    }

    #[test]
    fn explaining() {
        let list = [
            rule("domain", "docs.*", "edge", None),
            site("example.com"),
            rule("pattern", "*docs*", "chrome", None),
        ];
        let e = explain("https://docs.example.com/x", &list).unwrap();
        let w = e.winner.unwrap();
        assert_eq!((w.index, w.why), (0, Why::Host));
        assert_eq!(e.also, [1, 2]);
        let e = explain("www.example.com/x", &list).unwrap();
        assert_eq!(e.winner.unwrap().why, Why::Subdomain);
        assert_eq!(
            explain("example.com", &list).unwrap().winner.unwrap().why,
            Why::SameSite
        );
        assert!(explain("https://nope.net", &list).unwrap().winner.is_none());
        assert_eq!(
            explain("mailto:a@b.com", &list).unwrap_err(),
            LinkError::NotWeb
        );
        let e = explain(
            "https://x.safelinks.protection.outlook.com/?url=https%3A%2F%2Fexample.com%2F",
            &list,
        )
        .unwrap();
        assert_eq!(e.destination.as_deref(), Some("https://example.com/"));
        assert!(e.winner.unwrap().on_destination);
    }

    #[test]
    fn adding_replaces_equals_whatever_the_capitals() {
        let mut list = vec![
            rule("domain", "b.com", "edge", None),
            rule("domain", "A.com", "edge", None),
        ];
        let added = add(&mut list, rule("domain", "a.COM", "chrome", None));
        assert_eq!(patterns(&list), ["a.COM", "b.com"]);
        assert_eq!(added.replaced[0].0, 1);
        // The same text as another kind is a different rule...
        add(&mut list, rule("pattern", "a.com", "chrome", None));
        assert_eq!(list.len(), 3);
        // ...except a site rule, which covers the plain host rule.
        let added = add(&mut list, site("www.a.com"));
        assert_eq!(patterns(&list), ["www.a.com", "a.com", "b.com"]);
        assert_eq!(added.replaced.len(), 1);
        add(&mut list, rule("domain", "*.a.com", "chrome", None));
        add(&mut list, site("a.com"));
        assert_eq!(patterns(&list), ["a.com", "*.a.com", "a.com", "b.com"]);
    }

    #[test]
    fn editing_keeps_the_position() {
        let mut list = vec![site("a.com"), site("b.com"), site("c.com")];
        update(
            &mut list,
            &RuleKey::new(Kind::Site, "B.com"),
            rule("pattern", "*://b.com/app/*", "edge", Some("Profile 1")),
        );
        assert_eq!(patterns(&list), ["a.com", "*://b.com/app/*", "c.com"]);
        assert_eq!(list[1].target, Target::profile("edge", "Profile 1"));
        // Editing into an equal rule absorbs it, before or after.
        let c = list[2].key();
        update(&mut list, &c, rule("site", "A.com", "edge", None));
        assert_eq!(patterns(&list), ["*://b.com/app/*", "A.com"]);
        // A vanished rule is added.
        update(
            &mut list,
            &RuleKey::new(Kind::Site, "gone.com"),
            site("new.com"),
        );
        assert_eq!(patterns(&list), ["new.com", "*://b.com/app/*", "A.com"]);
    }

    #[test]
    fn moving_removing_and_undoing() {
        let mut list = vec![site("a.com"), site("b.com"), site("c.com")];
        let k = |p: &str| RuleKey::new(Kind::Site, p);
        assert!(move_to(&mut list, &k("a.com"), 2));
        assert_eq!(patterns(&list), ["b.com", "c.com", "a.com"]);
        assert!(move_to(&mut list, &k("a.com"), 0));
        assert!(move_to(&mut list, &k("b.com"), 99));
        assert_eq!(patterns(&list), ["a.com", "c.com", "b.com"]);
        assert!(!move_to(&mut list, &k("x.com"), 0));
        let before = list.clone();
        let (at, gone) = remove(&mut list, &k("C.COM")).unwrap();
        assert_eq!((at, list.len()), (1, 2));
        restore(&mut list, at, gone);
        assert_eq!(list, before);
        assert!(remove(&mut list, &k("x.com")).is_none());
        restore(&mut list, 50, site("z.com"));
        assert_eq!(list.len(), 4);
    }

    #[test]
    fn what_was_set_for_a_site() {
        let list = [
            rule("domain", "*.a.com", "edge", None),
            rule("domain", "a.com", "edge", None),
            site("b.com"),
        ];
        assert_eq!(for_site("a.com", &list).unwrap().pattern, "a.com");
        assert_eq!(for_site("www.b.com", &list).unwrap().pattern, "b.com");
        assert!(for_site("x.a.com", &list).is_none());
        assert!(for_site("", &list).is_none());
    }

    #[test]
    fn inferring() {
        for (text, kind, pattern) in [
            ("https://github.com/foo/bar?x=1", "site", "github.com"),
            ("https://www.GitHub.com", "site", "github.com"),
            ("  <https://github.com/> ", "site", "github.com"),
            ("github.com", "site", "github.com"),
            ("github.com/foo", "site", "github.com"),
            ("localhost:3000", "site", "localhost"),
            ("http://192.168.1.1/admin", "site", "192.168.1.1"),
            ("*.github.com", "site", "github.com"),
            (
                "*://*.atlassian.net/browse/*",
                "pattern",
                "*://*.atlassian.net/browse/*",
            ),
            ("git*.corp", "domain", "git*.corp"),
            (
                "https://x.safelinks.protection.outlook.com/?url=https%3A%2F%2Fwork.example%2Fdoc",
                "site",
                "work.example",
            ),
            (
                "https://url.uk.m.mimecastprotect.com/s/abc?domain=work.example",
                "site",
                "work.example",
            ),
        ] {
            let i = infer(text);
            assert_eq!(
                (i.kind.as_str(), i.pattern.as_str(), i.problem),
                (kind, pattern, None),
                "{text}"
            );
        }
        for (text, problem) in [
            ("", Problem::Empty),
            ("  ", Problem::Empty),
            ("mailto:a@b.com", Problem::NotWeb),
            ("file:///c:/x", Problem::NotWeb),
            ("ftp://x.com", Problem::NotWeb),
            ("not an address", Problem::NotAnAddress),
            ("a..b", Problem::NotAnAddress),
            ("https://", Problem::NotAnAddress),
        ] {
            assert_eq!(infer(text).problem, Some(problem), "{text}");
        }
        let i = infer("https://github.com/foo/bar?x=1");
        assert_eq!(
            i.alternatives,
            [
                (Kind::Pattern, "*://github.com/foo*".to_owned()),
                (Kind::Url, "https://github.com/foo/bar?x=1".to_owned())
            ]
        );
        assert!(infer("https://github.com/").alternatives.is_empty());
        // Every suggestion matches the link it came from.
        for (kind, pattern) in i.alternatives {
            let r = Rule::new(kind, &pattern, Target::browser("edge"));
            assert_eq!(
                hit("https://github.com/foo/bar?x=1", &[r]),
                Some(0),
                "{pattern}"
            );
        }
    }

    #[test]
    fn rules_that_could_never_match() {
        assert_eq!(
            validate(&Kind::Domain, "https://github.com/x"),
            Some(Problem::NotAnAddress)
        );
        assert_eq!(
            validate(&Kind::Pattern, "github.com"),
            Some(Problem::NotAnAddress)
        );
        assert_eq!(validate(&Kind::Url, "https://a.com/x"), None);
        assert_eq!(validate(&Kind::Pattern, "*github*"), None);
        assert_eq!(validate(&Kind::Domain, "*.corp"), None);
        assert_eq!(validate(&Kind::Site, " "), Some(Problem::Empty));
    }
}
