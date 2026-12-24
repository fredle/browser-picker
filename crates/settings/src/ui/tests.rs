//! The window driven through its accessibility tree, on a made-up machine:
//! temporary data and browsers, and a stand-in for Windows.

use super::{App, Options, Page, Tab};
use crate::instance::Instance;
use crate::model::data::FindRoots;
use crate::system::{Registration, System};
use crate::updates::{Checked, InstallError, Update};
use browser_picker_core::browsers::Roots;
use browser_picker_core::default_browser::Status;
use browser_picker_core::lang::Lang;
use browser_picker_core::registry::FakeRegistry;
use browser_picker_core::rules::{Kind, Rule, Target};
use browser_picker_core::store::{Store, TestDir};
use eframe::egui::{self, Key, accesskit::Role};
use egui_kittest::Harness;
use egui_kittest::kittest::Queryable;
use std::path::PathBuf;
use std::sync::{Arc, Mutex, mpsc};

struct Fake {
    status: Mutex<Status>,
    calls: Mutex<Vec<String>>,
    register_error: Mutex<Option<String>>,
    newer: Mutex<Option<String>>,
    program: Mutex<Option<PathBuf>>,
}

impl Fake {
    fn new(status: Status) -> Arc<Fake> {
        Arc::new(Fake {
            status: Mutex::new(status),
            calls: Default::default(),
            register_error: Default::default(),
            newer: Default::default(),
            program: Default::default(),
        })
    }

    fn called(&self) -> Vec<String> {
        self.calls.lock().unwrap().clone()
    }

    fn call(&self, what: &str) {
        self.calls.lock().unwrap().push(what.into());
    }
}

impl System for Fake {
    fn registration(&self) -> Registration {
        Registration { status: *self.status.lock().unwrap(), current: Some("Chrome".into()), missing: vec![] }
    }
    fn register(&self) -> Result<(), String> {
        self.call("register");
        match self.register_error.lock().unwrap().clone() {
            Some(e) => Err(e),
            None => {
                *self.status.lock().unwrap() = Status::NotDefault;
                Ok(())
            }
        }
    }
    fn open_default_apps(&self) {
        self.call("open default apps");
    }
    fn try_link(&self) -> Result<(), String> {
        self.call("try link");
        Ok(())
    }
    fn choose_program(&self, _: isize, _: &str, _: &str) -> Option<PathBuf> {
        self.program.lock().unwrap().clone()
    }
    fn open_store(&self, url: &str) {
        self.call(url);
    }
    fn version(&self) -> String {
        "0.2.0".into()
    }
    fn check_update(&self) -> Checked {
        match self.newer.lock().unwrap().clone() {
            Some(version) => Checked::Newer(Update { version, info: None }),
            None => Checked::UpToDate,
        }
    }
    fn install_update(&self, _: &Update) -> Result<(), InstallError> {
        self.call("install");
        match self.called().len() {
            1 | 2 => Err(InstallError::Failed("no network".into())),
            _ => Err(InstallError::NotTrusted),
        }
    }
}

fn machine(name: &str) -> TestDir {
    let dir = TestDir::new(name);
    dir.file(r"pf\Google\Chrome\Application\chrome.exe", "");
    dir.file(
        r"local\Google\Chrome\User Data\Local State",
        r#"{"profile":{"info_cache":{"Default":{"name":"Home"},"Profile 2":{"name":"Work"}}}}"#,
    );
    dir.file(r"local\Google\Chrome\User Data\Default\x", "");
    dir.file(r"local\Google\Chrome\User Data\Profile 2\x", "");
    dir
}

fn store(dir: &TestDir) -> Store {
    Store::at(dir.0.join("data"), None)
}

fn rules(dir: &TestDir) -> Vec<String> {
    store(dir).rules().value.into_iter().map(|r| r.pattern).collect()
}

/// Saved top to bottom in this order, all opening Chrome's "Work".
fn with_rules(dir: &TestDir, patterns: &[&str]) {
    for p in patterns.iter().rev() {
        store(dir).add_rule(Rule::new(Kind::Site, p, Target::profile("chrome", "Profile 2"))).unwrap();
    }
}

fn app(dir: &TestDir, fake: &Arc<Fake>, rule: Option<&str>, instance: Instance) -> Harness<'static, App> {
    let base = dir.0.clone();
    let roots: FindRoots = Box::new(move || Roots {
        programs: vec![base.join("pf")],
        local: base.join("local"),
        roaming: base.join("roaming"),
        registry: Box::new(FakeRegistry::default()),
    });
    let options = Options { first_run: false, rule: rule.map(str::to_owned) };
    let app = App::new(store(dir), roots, fake.clone(), options, instance, Lang::En);
    let mut ready = false;
    let mut harness = Harness::builder().with_size(egui::vec2(780.0, 700.0)).build_ui_state(
        move |ui, app: &mut App| {
            // Fonts take a frame to arrive.
            if ready {
                app.draw(ui);
            } else {
                app.set_up(ui.ctx());
                ui.ctx().request_repaint();
                ready = true;
            }
        },
        app,
    );
    harness.run_steps(4);
    harness
}

fn open(dir: &TestDir, fake: &Arc<Fake>) -> Harness<'static, App> {
    app(dir, fake, None, Instance::none())
}

fn click(h: &mut Harness<'_, App>, label: &str) {
    h.get_by_role_and_label(Role::Button, label).click();
    h.run_steps(4);
}

fn type_into(h: &mut Harness<'_, App>, label: &str, text: &str) {
    h.get_by_role_and_label(Role::TextInput, label).focus();
    h.run_steps(4);
    h.get_by_role_and_label(Role::TextInput, label).type_text(text);
    h.run_steps(4);
}

fn press(h: &mut Harness<'_, App>, key: Key) {
    h.key_press(key);
    h.run_steps(4);
}

fn sees(h: &Harness<'_, App>, text: &str) -> bool {
    h.query_all_by_label_contains(text).next().is_some() || h.query_all_by_value(text).next().is_some()
}

const INPUT: &str = "Always open a site";

#[test]
fn setup_registers_opens_windows_and_finishes() {
    let dir = machine("ui-setup");
    let fake = Fake::new(Status::NotRegistered);
    *fake.register_error.lock().unwrap() = Some("access denied".into());
    let mut h = open(&dir, &fake);
    assert_eq!(h.state().page, Page::Setup);
    click(&mut h, "Open Windows settings");
    assert!(sees(&h, "Couldn't register with Windows: access denied"));
    assert_eq!(fake.called(), ["register"]);

    *fake.register_error.lock().unwrap() = None;
    click(&mut h, "Open Windows settings");
    assert_eq!(fake.called(), ["register", "register", "open default apps"]);
    assert!(!sees(&h, "access denied"));

    // The user sets it in Windows; the page notices within a second or so.
    *fake.status.lock().unwrap() = Status::Default;
    h.state_mut().polled = std::time::Instant::now() - std::time::Duration::from_secs(2);
    h.run_steps(3);
    assert!(sees(&h, "Browser Picker is your default browser"));
    click(&mut h, "Try a link");
    assert_eq!(fake.called().last().unwrap(), "try link");
    click(&mut h, "Go to rules");
    assert_eq!(h.state().page, Page::Main);
    assert!(!sees(&h, "isn't your default browser yet"));
}

#[test]
fn setup_can_be_skipped_and_a_banner_stays() {
    let dir = machine("ui-skip");
    let mut h = open(&dir, &Fake::new(Status::NotDefault));
    click(&mut h, "Skip to rules");
    assert!(sees(&h, "isn't your default browser yet"));
    click(&mut h, "Finish setup");
    assert_eq!(h.state().page, Page::Setup);
}

#[test]
fn a_pasted_link_becomes_a_rule_with_enter_and_undo_takes_it_back() {
    let dir = machine("ui-add");
    let fake = Fake::new(Status::Default);
    // With --rule the rules show even when not the default, and prefilled.
    let mut h = app(&dir, &fake, Some("https://github.com/acme/repo"), Instance::none());
    assert!(sees(&h, "github.com and all its subdomains"));
    h.get_by_label("links matching *://github.com/acme*").click();
    h.run_steps(4);
    h.get_by_role_and_label(Role::TextInput, INPUT).focus();
    h.run_steps(4);
    press(&mut h, Key::Enter);
    assert_eq!(rules(&dir), ["*://github.com/acme*"]);
    assert!(sees(&h, "Added: links matching *://github.com/acme*"));
    click(&mut h, "Undo");
    assert!(rules(&dir).is_empty());
    assert!(sees(&h, "No rules yet."));
}

#[test]
fn something_that_is_not_a_link_says_why() {
    let dir = machine("ui-bad");
    let mut h = open(&dir, &Fake::new(Status::Default));
    type_into(&mut h, INPUT, "mailto:a@b.com");
    assert!(sees(&h, "Only web links"));
    assert!(h.query_by_role_and_label(Role::Button, "Add").is_none());
    press(&mut h, Key::Enter);
    assert!(rules(&dir).is_empty());
    // Esc leaves the text where it is and the window open.
    press(&mut h, Key::Escape);
    assert_eq!(h.state().rules.input, "mailto:a@b.com");
}

#[test]
fn reorder_by_keyboard_delete_and_undo() {
    let dir = machine("ui-order");
    with_rules(&dir, &["a.com", "b.com", "c.com"]);
    let mut h = open(&dir, &Fake::new(Status::Default));
    let down = "Move a.com and all its subdomains down";
    h.get_by_role_and_label(Role::Button, down).focus();
    h.run_steps(4);
    press(&mut h, Key::Enter);
    assert_eq!(rules(&dir), ["b.com", "a.com", "c.com"]);
    // The focus went with the row: again moves the same rule.
    press(&mut h, Key::Enter);
    assert_eq!(rules(&dir), ["b.com", "c.com", "a.com"]);
    click(&mut h, "Delete c.com and all its subdomains");
    assert_eq!(rules(&dir), ["b.com", "a.com"]);
    click(&mut h, "Undo");
    assert_eq!(rules(&dir), ["b.com", "c.com", "a.com"]);
}

#[test]
fn editing_in_place_keeps_the_order_and_esc_never_loses_typing() {
    let dir = machine("ui-edit");
    with_rules(&dir, &["a.com", "b.com"]);
    let mut h = open(&dir, &Fake::new(Status::Default));
    click(&mut h, "Edit b.com and all its subdomains");
    press(&mut h, Key::Escape);
    assert!(h.query_by_role_and_label(Role::Button, "Save").is_none(), "untouched: Esc closes it");
    click(&mut h, "Edit b.com and all its subdomains");
    type_into(&mut h, "Site or address", "x");
    press(&mut h, Key::Escape);
    press(&mut h, Key::Escape);
    assert!(h.query_by_role_and_label(Role::Button, "Save").is_some(), "changed: it stays");
    click(&mut h, "Save");
    let saved = rules(&dir);
    assert_eq!(saved.len(), 2);
    assert_eq!(saved[0], "a.com");
    assert!(saved[1].contains('x'), "{saved:?}");
}

#[test]
fn a_gone_target_is_flagged_not_replaced() {
    let dir = machine("ui-gone");
    let gone = Target::profile("chrome", "Profile 9");
    store(&dir).add_rule(Rule::new(Kind::Site, "a.com", gone.clone())).unwrap();
    let mut h = open(&dir, &Fake::new(Status::Default));
    assert!(sees(&h, "Chrome \u{2014} Profile 9 (not found)"));
    click(&mut h, "Choose another browser for a.com and all its subdomains");
    click(&mut h, "Save");
    assert_eq!(store(&dir).rules().value[0].target, gone);
}

#[test]
fn testing_a_link_names_the_winner() {
    let dir = machine("ui-test");
    with_rules(&dir, &["docs.a.com", "a.com"]);
    let mut h = open(&dir, &Fake::new(Status::Default));
    type_into(&mut h, "Test a link", "docs.a.com/page");
    assert!(sees(&h, "Rule 1 wins (docs.a.com and all its subdomains): opens in Chrome \u{2014} Work."));
    assert!(sees(&h, "Also matching, but lower in the list: rule 2."));
}

#[test]
fn hundreds_of_rules_stay_quick_and_can_be_filtered() {
    let dir = machine("ui-many");
    store(&dir)
        .update_rules(|list| {
            *list = (0..500)
                .map(|i| Rule::new(Kind::Site, &format!("site{i}.test"), Target::profile("chrome", "Default")))
                .collect();
        })
        .unwrap();
    let mut h = open(&dir, &Fake::new(Status::Default));
    let started = std::time::Instant::now();
    for _ in 0..10 {
        h.step();
    }
    let each = started.elapsed() / 10;
    println!("500 rules: {each:?} a frame (debug build)");
    let rows = h.query_all_by_label_contains("Delete site").count();
    assert!(rows < 30, "only rows near the view are laid out, got {rows}");
    type_into(&mut h, "Filter rules", "site499");
    assert!(sees(&h, "site499.test and all its subdomains"));
    assert_eq!(h.query_all_by_label_contains("Delete site").count(), 1);
}

#[test]
fn browsers_can_be_hidden_added_renamed_and_deleted() {
    let dir = machine("ui-browsers");
    let tool = dir.file("tool.exe", "");
    let fake = Fake::new(Status::Default);
    *fake.program.lock().unwrap() = Some(tool.clone());
    let mut h = open(&dir, &fake);
    click(&mut h, "Browsers");
    h.get_by_role_and_label(Role::CheckBox, "Show Chrome \u{2014} Home").click();
    h.run_steps(4);
    assert_eq!(store(&dir).settings().value.hidden, ["chrome/Default"]);
    click(&mut h, "Move Chrome \u{2014} Work up");
    assert_eq!(store(&dir).settings().value.order[0], "chrome/Profile 2");

    click(&mut h, "Add custom browser");
    click(&mut h, "Add");
    assert!(sees(&h, "Give it a name."));
    type_into(&mut h, "Name", "Mine");
    click(&mut h, "Add");
    assert!(sees(&h, "Program not found"));
    click(&mut h, "Browse…");
    click(&mut h, "Add");
    let saved = store(&dir).settings().value.custom_browsers;
    assert_eq!((saved[0].name.as_str(), saved[0].exe.as_str()), ("Mine", tool.to_str().unwrap()));

    click(&mut h, "Edit Mine");
    type_into(&mut h, "Name", "2");
    click(&mut h, "Save");
    assert!(store(&dir).settings().value.custom_browsers[0].name.contains('2'));
    let name = store(&dir).settings().value.custom_browsers[0].name.clone();
    click(&mut h, &format!("Delete {name}"));
    assert!(store(&dir).settings().value.custom_browsers.is_empty());
    click(&mut h, "Undo");
    assert_eq!(store(&dir).settings().value.custom_browsers.len(), 1);
}

#[test]
fn general_protected_links_and_updates() {
    let dir = machine("ui-general");
    let fake = Fake::new(Status::Default);
    let mut h = open(&dir, &fake);
    click(&mut h, "General");
    h.get_by_role_and_label(Role::CheckBox, "Ask the filter's server where those go (this counts as a click on the link)")
        .click();
    h.run_steps(4);
    assert!(store(&dir).settings().value.unwrap_wrapped_links);

    *fake.newer.lock().unwrap() = Some("0.3.0".into());
    click(&mut h, "Check for updates");
    wait(&mut h, "Browser Picker 0.3.0 is available");
    assert_eq!(store(&dir).state().value.update_available.as_deref(), Some("0.3.0"));
    click(&mut h, "Update & restart");
    wait(&mut h, "Couldn't install the update: no network");
    click(&mut h, "Try again");
    wait(&mut h, "Couldn't install the update: no network");
    assert_eq!(fake.called(), ["install", "install"]);
    click(&mut h, "Try again");
    wait(&mut h, "This update isn't signed by Highbough, so it wasn't installed.");
    click(&mut h, "Dismiss");
    assert!(!sees(&h, "0.3.0 is available"));

    *fake.newer.lock().unwrap() = None;
    click(&mut h, "Check for updates");
    wait(&mut h, "You have the newest version.");
    assert_eq!(store(&dir).state().value.update_available, None);
}

/// For answers that come from another thread.
fn wait(h: &mut Harness<'_, App>, text: &str) {
    for _ in 0..200 {
        h.run_steps(4);
        if sees(h, text) {
            return;
        }
        std::thread::sleep(std::time::Duration::from_millis(10));
    }
    panic!("never saw {text}");
}

#[test]
fn a_second_start_hands_over_its_rule() {
    let dir = machine("ui-second");
    let (send, messages) = mpsc::channel();
    let mut h = app(&dir, &Fake::new(Status::NotDefault), None, Instance { messages });
    assert_eq!(h.state().page, Page::Setup);
    send.send(Some("https://news.test/x".into())).unwrap();
    h.run_steps(4);
    assert_eq!((h.state().page, h.state().rules.input.as_str()), (Page::Main, "https://news.test/x"));
}

#[test]
fn rules_can_be_dragged_into_a_new_order() {
    let dir = machine("ui-drag");
    with_rules(&dir, &["a.com", "b.com", "c.com"]);
    let mut h = open(&dir, &Fake::new(Status::Default));
    let handles: Vec<egui::Pos2> = h.query_all_by_label("\u{2261}").map(|n| n.rect().center()).collect();
    let (from, to) = (handles[0], handles[2] + egui::vec2(0.0, 12.0));
    h.drag_at(from);
    h.run_steps(2);
    h.hover_at(to);
    h.run_steps(2);
    h.drop_at(to);
    h.run_steps(4);
    assert_eq!(rules(&dir), ["b.com", "c.com", "a.com"]);
}

/// At the smallest window, everything on a row stays inside the card's padding.
#[test]
fn row_controls_stay_inside_their_cards_at_the_smallest_width() {
    let dir = machine("ui-narrow");
    with_rules(&dir, &["a.com", "a-rather-long-subdomain-name.of-some-company.example"]);
    let exe = dir.0.join(r"pf\Google\Chrome\Application\chrome.exe").display().to_string();
    let entry = crate::model::data::check_custom("Debug", &exe, "", &[], None).ok().unwrap();
    store(&dir).update_settings(|s| s.custom_browsers.push(entry)).unwrap();
    for lang in [Lang::En, Lang::De] {
        let mut h = open(&dir, &Fake::new(Status::Default));
        h.state_mut().t = crate::i18n::texts(lang);
        h.set_size(egui::vec2(520.0, 900.0));
        h.run_steps(4);
        for tab in [Tab::Rules, Tab::Browsers] {
            h.state_mut().tab = tab;
            h.run_steps(4);
            assert_rows_hold_their_controls(&h, tab);
        }
    }
}

fn assert_rows_hold_their_controls(h: &Harness<'_, App>, tab: Tab) {
    let cards: Vec<egui::Rect> = h
        .output()
        .shapes
        .iter()
        .filter_map(|c| match &c.shape {
            egui::Shape::Rect(r) if [52.0, 54.0].contains(&r.rect.height()) => Some(r.rect),
            _ => None,
        })
        .collect();
    assert!(cards.len() >= 2, "no row cards found on {tab:?}");
    let mut checked = 0;
    for role in [Role::Button, Role::CheckBox] {
        for node in h.query_all_by_role(role) {
            let rect = node.rect();
            let Some(card) = cards.iter().find(|c| c.y_range().contains(rect.center().y)) else { continue };
            let inside = card.shrink2(egui::vec2(8.0, 0.0)).expand(0.5);
            assert!(inside.contains_rect(rect), "{tab:?}: {rect:?} sticks out of {card:?}");
            checked += 1;
        }
    }
    assert!(checked >= 8, "only {checked} row controls found on {tab:?}");
}
