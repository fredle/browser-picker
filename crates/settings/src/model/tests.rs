use super::data::*;
use super::words;
use crate::i18n::texts;
use browser_picker_core::browsers::{CUSTOM, Roots};
use browser_picker_core::lang::Lang;
use browser_picker_core::registry::FakeRegistry;
use browser_picker_core::rules::{Kind, Rule, Target};
use browser_picker_core::store::{Store, TestDir};

/// A machine with Chrome (two profiles) and nothing else.
pub fn machine(name: &str) -> (TestDir, Data) {
    let dir = TestDir::new(name);
    dir.file(r"pf\Google\Chrome\Application\chrome.exe", "");
    dir.file(
        r"local\Google\Chrome\User Data\Local State",
        r#"{"profile":{"info_cache":{"Default":{"name":"Home"},"Profile 2":{"name":"Work"}}}}"#,
    );
    dir.file(r"local\Google\Chrome\User Data\Default\x", "");
    dir.file(r"local\Google\Chrome\User Data\Profile 2\x", "");
    let data = load(&dir);
    (dir, data)
}

pub fn load(dir: &TestDir) -> Data {
    let base = dir.0.clone();
    let roots: FindRoots = Box::new(move || Roots {
        programs: vec![base.join("pf")],
        local: base.join("local"),
        roaming: base.join("roaming"),
        registry: Box::new(FakeRegistry::default()),
    });
    Data::load(Store::at(dir.0.join("data"), None), roots)
}

fn work() -> Target {
    Target::profile("chrome", "Profile 2")
}

fn site(pattern: &str, target: Target) -> Rule {
    Rule::new(Kind::Site, pattern, target)
}

fn patterns(data: &Data) -> Vec<&str> {
    data.rules.iter().map(|r| r.pattern.as_str()).collect()
}

#[test]
fn rules_in_words() {
    let t = texts(Lang::En);
    assert_eq!(words::rule(t, &Kind::Site, "github.com"), "github.com and all its subdomains");
    assert_eq!(words::rule(t, &Kind::Domain, "github.com"), "github.com only, not its subdomains");
    assert_eq!(words::rule(t, &Kind::Domain, "*.corp"), "sites matching *.corp");
    assert_eq!(words::rule(t, &Kind::Pattern, "*://a.com/x*"), "links matching *://a.com/x*");
    assert_eq!(words::rule(t, &Kind::Url, "https://a.com/x"), "only https://a.com/x");
    for lang in Lang::ALL {
        for kind in [Kind::Site, Kind::Domain, Kind::Pattern, Kind::Url] {
            assert!(words::rule(texts(lang), &kind, "a.com").contains("a.com"), "{lang:?} {kind:?}");
        }
    }
}

#[test]
fn targets_in_words_present_or_gone() {
    let (_dir, data) = machine("words");
    let t = texts(Lang::En);
    let say = |target: &Target| words::target(t, &data.catalog, &data.all, target);
    assert_eq!(say(&work()), "Chrome \u{2014} Work");
    assert_eq!(say(&Target::private("chrome")), "Chrome (Incognito)");
    assert_eq!(say(&Target::profile("chrome", "Profile 9")), "Chrome \u{2014} Profile 9 (not found)");
    assert_eq!(say(&Target::browser("brave")), "Brave (not installed)");
    assert_eq!(say(&Target::profile(CUSTOM, "Tool")), "Tool (not found)");
}

#[test]
fn a_rule_for_something_gone_is_flagged_and_left_alone() {
    let (_dir, mut data) = machine("gone");
    let gone = Target::profile("chrome", "Profile 9");
    data.add_rule(site("a.com", gone.clone())).unwrap();
    data.add_rule(site("b.com", work())).unwrap();
    assert!(data.is_gone(&gone));
    assert!(!data.is_gone(&work()));
    data.reload();
    assert_eq!(data.rules[1].target, gone, "never retargeted");
}

#[test]
fn reorder_delete_and_undo_put_rules_back_where_they_were() {
    let (_dir, mut data) = machine("order");
    for p in ["c.com", "b.com", "a.com"] {
        data.add_rule(site(p, work())).unwrap();
    }
    assert_eq!(patterns(&data), ["a.com", "b.com", "c.com"]);
    let key = data.rules[2].key();
    data.move_rule(&key, 0).unwrap();
    assert_eq!(patterns(&data), ["c.com", "a.com", "b.com"]);
    let (at, rule) = data.remove_rule(&data.rules[1].key()).unwrap().unwrap();
    assert_eq!(patterns(&data), ["c.com", "b.com"]);
    data.restore_rule(at, rule).unwrap();
    assert_eq!(patterns(&data), ["c.com", "a.com", "b.com"]);
    // Adding over an existing rule, then taking that back.
    let added = data.add_rule(site("b.com", Target::private("chrome"))).unwrap();
    assert_eq!(patterns(&data), ["b.com", "c.com", "a.com"]);
    data.undo_add(&data.rules[0].key(), &added.replaced).unwrap();
    assert_eq!(patterns(&data), ["c.com", "a.com", "b.com"]);
    assert_eq!(data.rules[2].target, work());
}

#[test]
fn moving_in_a_list() {
    assert_eq!(moved(vec![1, 2, 3], 0, 2), [2, 3, 1]);
    assert_eq!(moved(vec![1, 2, 3], 2, 0), [3, 1, 2]);
    assert_eq!(moved(vec![1, 2, 3], 1, 9), [1, 3, 2]);
    assert_eq!(moved(vec![1, 2, 3], 7, 0), [1, 2, 3]);
}

#[test]
fn custom_browsers_are_checked() {
    let dir = TestDir::new("check");
    let exe = dir.file("tool.exe", "").display().to_string();
    let other = browser_picker_core::settings::CustomBrowser { name: "Tool".into(), exe: exe.clone(), args: String::new() };
    let others = [other];
    let check = |name: &str, exe: &str, old| check_custom(name, exe, "", &others, old);
    assert_eq!(check(" ", &exe, None), Err(CustomError::Name));
    assert_eq!(check("tool", &exe, None), Err(CustomError::Duplicate));
    assert_eq!(check("tool", &exe, Some("Tool")).unwrap().name, "tool", "recapitalising itself is fine");
    assert_eq!(check("B", "tool.exe", None), Err(CustomError::Program));
    assert_eq!(check("B", r"C:\no\such.exe", None), Err(CustomError::Program));
    let note = dir.file("note.txt", "").display().to_string();
    assert_eq!(check("B", &note, None), Err(CustomError::Program));
    assert_eq!(check("B", &format!("\"{exe}\""), None).unwrap().exe, exe);
    assert!(is_batch("C:\\x\\Run.BAT") && is_batch("\"a.cmd\"") && !is_batch("a.cmd.exe"));
}

#[test]
fn renaming_a_custom_browser_takes_everything_with_it() {
    let (dir, mut data) = machine("rename");
    let exe = dir.file("tool.exe", "").display().to_string();
    data.save_custom(None, "Tool", &exe, "-x").unwrap();
    let tool = Target::profile(CUSTOM, "Tool");
    data.add_rule(site("a.com", tool.clone())).unwrap();
    data.set_shown(&tool, false).unwrap();
    data.move_choice(2, 0).unwrap();
    data.store.update_state(|s| s.last_used = Some(tool.clone())).unwrap();
    data.reload();

    data.save_custom(Some("Tool"), "New", &exe, "-y").unwrap();
    let new = Target::profile(CUSTOM, "New");
    assert_eq!(data.rules[0].target, new);
    assert!(!data.is_gone(&new));
    assert!(!data.is_shown(&new));
    assert_eq!(data.settings.order[0], "custom/New");
    assert_eq!(data.state.last_used, Some(new));
    assert_eq!(data.settings.custom_browsers.len(), 1);
}

#[test]
fn deleting_a_custom_browser_can_be_undone() {
    let (dir, mut data) = machine("delete");
    let exe = dir.file("tool.exe", "").display().to_string();
    for name in ["One", "Two", "Three"] {
        data.save_custom(None, name, &exe, "").unwrap();
    }
    let (at, entry) = data.delete_custom("Two").unwrap().unwrap();
    data.restore_custom(at, entry).unwrap();
    let names: Vec<_> = data.settings.custom_browsers.iter().map(|c| c.name.as_str()).collect();
    assert_eq!(names, ["One", "Two", "Three"]);
    // A program that vanishes leaves the entry listed.
    std::fs::remove_file(&exe).unwrap();
    data.reload();
    assert_eq!(data.broken_customs().len(), 3);
}

#[test]
fn showing_one_profile_of_a_hidden_browser() {
    let (_dir, mut data) = machine("hidden");
    data.store.update_settings(|s| s.hidden.push("chrome".into())).unwrap();
    data.reload();
    data.set_shown(&work(), true).unwrap();
    assert!(data.is_shown(&work()));
    assert!(!data.is_shown(&Target::profile("chrome", "Default")));
}

#[test]
fn damaged_files_are_reported_and_stay_reported() {
    let dir = TestDir::new("damaged");
    dir.file(r"data\rules.json", "not json");
    let mut data = load(&dir);
    assert_eq!(data.damage.len(), 1);
    assert_eq!(data.damage[0].file, "rules.json");
    data.add_rule(site("a.com", work())).unwrap();
    data.reload();
    assert_eq!(data.damage.len(), 1);
}
