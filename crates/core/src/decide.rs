//! What to do with a clicked link: open it by a rule, or ask.

use crate::browsers::{self, Catalog, Missing, Opener, Roots};
use crate::launch::{self, LaunchError};
use crate::link::Link;
use crate::rules::{self, Match, Rule};
use crate::store::Store;

/// Why the user is being asked. The popup says so when it is not `NoRule`.
#[derive(Clone, Debug, PartialEq)]
pub enum Ask {
    NoRule,
    /// Shift was held: rules were ignored on purpose.
    Bypassed,
    /// A rule matched, but what it opens is gone.
    TargetMissing {
        rule: Rule,
        missing: Missing,
    },
    /// A rule matched, but its browser did not start.
    LaunchFailed {
        rule: Rule,
        error: LaunchError,
    },
}

#[derive(Clone, Debug, PartialEq)]
pub enum Decision {
    Open { opener: Opener, by: Match },
    Ask(Ask),
}

/// Everything the popup needs to know about one link.
#[derive(Clone, Debug, PartialEq)]
pub struct Request {
    pub link: Link,
    pub why: Ask,
}

/// Applies the saved rules to a link. Reads `rules.json`, and beyond that
/// only what the matching rule needs.
pub fn decide(link: &Link, store: &Store, roots: &Roots) -> Decision {
    decide_with(link, &store.rules().value, store, roots)
}

/// [`decide`] with a rule list already in hand.
pub fn decide_with(link: &Link, rules: &[Rule], store: &Store, roots: &Roots) -> Decision {
    let Some(by) = rules::find(link, rules) else {
        return Decision::Ask(Ask::NoRule);
    };
    match browsers::resolve(&by.rule.target, roots, || store.settings().value) {
        Ok(opener) => Decision::Open { opener, by },
        Err(missing) => Decision::Ask(Ask::TargetMissing {
            rule: by.rule,
            missing,
        }),
    }
}

/// The whole rule path: opens the link and returns `None`, or returns what
/// to ask. A browser that will not start is a reason to ask, so the link is
/// never lost.
pub fn open_or_ask(link: Link, bypass: bool, store: &Store, roots: &Roots) -> Option<Request> {
    let why = if bypass {
        Ask::Bypassed
    } else {
        match decide(&link, store, roots) {
            Decision::Ask(why) => why,
            Decision::Open { opener, by } => match launch::launch(&opener, &link) {
                Ok(()) => return None,
                Err(error) => Ask::LaunchFailed {
                    rule: by.rule,
                    error,
                },
            },
        }
    };
    Some(Request { link, why })
}

/// Last resort when no window can be shown: tries what was used last, then
/// what the user would have been offered, then hidden entries. True if one
/// of them started.
pub fn open_anywhere(link: &Link, store: &Store, roots: &Roots) -> bool {
    let settings = store.settings().value;
    let catalog: Catalog = browsers::discover(roots, &settings);
    let last = store.state().value.last_used;
    let offered = catalog
        .choices(&settings)
        .into_iter()
        .chain(catalog.all())
        .map(|c| c.target);
    last.into_iter()
        .chain(offered)
        .filter_map(|t| catalog.opener(&t))
        .any(|o| launch::launch(&o, link).is_ok())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::registry::FakeRegistry;
    use crate::rules::{Kind, Target};
    use crate::settings::CustomBrowser;
    use crate::store::TestDir;

    struct Rig {
        dir: TestDir,
        store: Store,
        roots: Roots,
    }

    /// `where.exe` stands in for a browser: it starts, prints and ends.
    fn rig(name: &str) -> Rig {
        let dir = TestDir::new(name);
        let store = Store::at(dir.0.join("data"), None);
        let harmless = format!(
            r"{}\System32\where.exe",
            std::env::var("SystemRoot").unwrap()
        );
        store
            .update_settings(|s| {
                s.custom_browsers = vec![
                    CustomBrowser {
                        name: "good".into(),
                        exe: harmless,
                        args: "/q".into(),
                    },
                    CustomBrowser {
                        name: "junk".into(),
                        exe: dir.file("junk.exe", "x").display().to_string(),
                        args: String::new(),
                    },
                ];
            })
            .unwrap();
        for (site, target) in [
            ("good.test", "good"),
            ("junk.test", "junk"),
            ("gone.test", "gone"),
        ] {
            store
                .add_rule(Rule::new(
                    Kind::Site,
                    site,
                    Target::profile("custom", target),
                ))
                .unwrap();
        }
        let roots = Roots {
            programs: vec![dir.0.join("pf")],
            local: dir.0.join("local"),
            roaming: dir.0.join("roaming"),
            registry: Box::new(FakeRegistry::default()),
        };
        Rig { dir, store, roots }
    }

    fn ask(r: &Rig, url: &str, bypass: bool) -> Option<Ask> {
        open_or_ask(Link::parse(url).unwrap(), bypass, &r.store, &r.roots).map(|r| r.why)
    }

    #[test]
    fn a_rule_opens_and_everything_else_asks_with_its_reason() {
        let r = rig("decide");
        assert_eq!(ask(&r, "https://good.test/x", false), None);
        assert_eq!(ask(&r, "https://good.test/x", true), Some(Ask::Bypassed));
        assert_eq!(ask(&r, "https://other.test/x", false), Some(Ask::NoRule));
        assert!(matches!(
            ask(&r, "https://gone.test/", false),
            Some(Ask::TargetMissing {
                missing: Missing::Browser,
                ..
            })
        ));
        assert!(matches!(
            ask(&r, "https://junk.test/", false),
            Some(Ask::LaunchFailed {
                error: LaunchError::Refused { .. },
                ..
            })
        ));
        let url = "https://x.safelinks.protection.outlook.com/?url=https%3A%2F%2Fgood.test%2F";
        let link = Link::parse(url).unwrap();
        let Decision::Open { opener, by } = decide(&link, &r.store, &r.roots) else {
            panic!()
        };
        assert!(by.on_destination);
        assert!(
            launch::arguments(&opener, &link).ends_with(url),
            "the original link is launched"
        );
    }

    #[test]
    fn last_resort() {
        let r = rig("anywhere");
        let link = Link::parse("https://x.test/").unwrap();
        // "junk" was used last but cannot start; "good" can.
        r.store
            .update_state(|s| s.last_used = Some(Target::profile("custom", "junk")))
            .unwrap();
        assert!(open_anywhere(&link, &r.store, &r.roots));
        r.store
            .update_settings(|s| s.hidden = vec!["custom".into()])
            .unwrap();
        assert!(
            open_anywhere(&link, &r.store, &r.roots),
            "hidden beats nothing"
        );
        r.store
            .update_settings(|s| s.custom_browsers.clear())
            .unwrap();
        assert!(!open_anywhere(&link, &r.store, &r.roots));
        assert!(r.dir.0.exists());
    }
}
