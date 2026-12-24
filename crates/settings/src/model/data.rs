//! Everything read from disk, the registry and the browsers' folders: loaded
//! once, again when the window gets focus, and again after each change. The
//! drawing code never reads anything itself.

use browser_picker_core::browsers::{self, CUSTOM, Catalog, Choice, Roots};
use browser_picker_core::rules::{Added, Rule, RuleKey, Target};
use browser_picker_core::settings::{CustomBrowser, Settings};
use browser_picker_core::state::State;
use browser_picker_core::store::{Issue, Store, StoreError};
use std::collections::HashSet;
use std::path::Path;

/// How to look for browsers, asked afresh on each reload.
pub type FindRoots = Box<dyn Fn() -> Roots>;

/// Something wrong with a data file, to tell the user once.
#[derive(Clone, Debug, PartialEq)]
pub struct Damage {
    pub file: &'static str,
    pub issue: Issue,
}

pub struct Data {
    pub store: Store,
    roots: FindRoots,
    pub rules: Vec<Rule>,
    pub settings: Settings,
    pub state: State,
    pub catalog: Catalog,
    /// Every profile found, as the catalog lists them.
    pub all: Vec<Choice>,
    /// Keys of rule targets that no longer open anything.
    gone: HashSet<String>,
    /// Every problem seen this session, even once a change has replaced the file.
    pub damage: Vec<Damage>,
    /// Goes up whenever anything may have changed, for cached answers.
    pub revision: u64,
}

/// Why a custom browser cannot be saved.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum CustomError {
    Name,
    Duplicate,
    Program,
    Save(String),
}

/// A custom entry as typed, checked. `others` are the existing entries, `old`
/// the name being edited.
pub fn check_custom(
    name: &str,
    exe: &str,
    args: &str,
    others: &[CustomBrowser],
    old: Option<&str>,
) -> Result<CustomBrowser, CustomError> {
    let name = name.trim();
    if name.is_empty() {
        return Err(CustomError::Name);
    }
    let taken = others.iter().filter(|c| Some(c.name.trim()) != old).any(|c| c.name.trim().eq_ignore_ascii_case(name));
    if taken {
        return Err(CustomError::Duplicate);
    }
    // "Copy as path" in Explorer adds quotes.
    let exe = exe.trim().trim_matches('"').trim();
    let path = Path::new(exe);
    let program = path.extension().is_some_and(|e| ["exe", "bat", "cmd", "com"].iter().any(|x| e.eq_ignore_ascii_case(x)));
    if !(program && path.is_absolute() && path.is_file()) {
        return Err(CustomError::Program);
    }
    Ok(CustomBrowser { name: name.into(), exe: exe.into(), args: args.trim().into() })
}

/// Whether a program is run by cmd.exe, which may cut a link apart at `&`.
pub fn is_batch(exe: &str) -> bool {
    let exe = exe.trim().trim_matches('"').to_ascii_lowercase();
    exe.ends_with(".bat") || exe.ends_with(".cmd")
}

/// `list` with the item at `from` moved so that it ends up at `to`.
pub fn moved<T>(mut list: Vec<T>, from: usize, to: usize) -> Vec<T> {
    if from < list.len() {
        let item = list.remove(from);
        list.insert(to.min(list.len()), item);
    }
    list
}

fn custom_key(name: &str) -> String {
    Target::profile(CUSTOM, name).key()
}

impl Data {
    pub fn load(store: Store, roots: FindRoots) -> Data {
        let mut data = Data {
            store,
            roots,
            rules: Vec::new(),
            settings: Settings::default(),
            state: State::default(),
            catalog: Catalog::default(),
            all: Vec::new(),
            gone: HashSet::new(),
            damage: Vec::new(),
            revision: 0,
        };
        data.reload();
        data
    }

    pub fn reload(&mut self) {
        let rules = self.store.rules();
        let settings = self.store.settings();
        let state = self.store.state();
        for (file, issue) in [("rules.json", rules.issue), ("settings.json", settings.issue), ("state.json", state.issue)] {
            if let Some(issue) = issue {
                let damage = Damage { file, issue };
                if !self.damage.contains(&damage) {
                    self.damage.push(damage);
                }
            }
        }
        (self.rules, self.settings, self.state) = (rules.value, settings.value, state.value);
        self.discover();
    }

    fn discover(&mut self) {
        self.catalog = browsers::discover(&(self.roots)(), &self.settings);
        self.all = self.catalog.all();
        self.check_targets();
    }

    /// Asks the same question the link handler will, once per distinct target.
    fn check_targets(&mut self) {
        let roots = (self.roots)();
        let mut seen = HashSet::new();
        self.gone.clear();
        for rule in &self.rules {
            let key = rule.target.key();
            if seen.insert(key.clone())
                && browsers::resolve(&rule.target, &roots, || self.settings.clone()).is_err()
            {
                self.gone.insert(key);
            }
        }
        self.revision += 1;
    }

    pub fn is_gone(&self, target: &Target) -> bool {
        self.gone.contains(&target.key())
    }

    // ── Rules ─────────────────────────────────────────────────────────────

    fn rules_changed<R>(&mut self, result: Result<(Vec<Rule>, R), StoreError>) -> Result<R, String> {
        let (rules, out) = result.map_err(|e| e.to_string())?;
        self.rules = rules;
        self.check_targets();
        Ok(out)
    }

    pub fn add_rule(&mut self, rule: Rule) -> Result<Added, String> {
        let result = self.store.add_rule(rule);
        self.rules_changed(result)
    }

    pub fn update_rule(&mut self, old: &RuleKey, new: Rule) -> Result<(), String> {
        let result = self.store.update_rule(old, new).map(|r| (r, ()));
        self.rules_changed(result)
    }

    pub fn remove_rule(&mut self, key: &RuleKey) -> Result<Option<(usize, Rule)>, String> {
        let result = self.store.remove_rule(key);
        self.rules_changed(result)
    }

    pub fn restore_rule(&mut self, index: usize, rule: Rule) -> Result<(), String> {
        let result = self.store.restore_rule(index, rule).map(|r| (r, ()));
        self.rules_changed(result)
    }

    pub fn move_rule(&mut self, key: &RuleKey, index: usize) -> Result<(), String> {
        let result = self.store.move_rule(key, index).map(|r| (r, ()));
        self.rules_changed(result)
    }

    /// Undoes an add: takes the new rule out and puts back what it pushed out.
    pub fn undo_add(&mut self, key: &RuleKey, replaced: &[(usize, Rule)]) -> Result<(), String> {
        let result = self.store.update_rules(|list| {
            browser_picker_core::rules::remove(list, key);
            for (index, rule) in replaced {
                browser_picker_core::rules::restore(list, *index, rule.clone());
            }
        });
        self.rules_changed(result)
    }

    // ── Browsers ──────────────────────────────────────────────────────────

    fn change_settings(&mut self, change: impl FnOnce(&mut Settings)) -> Result<(), String> {
        let (settings, ()) = self.store.update_settings(change).map_err(|e| e.to_string())?;
        self.settings = settings;
        self.discover();
        Ok(())
    }

    /// Every profile found, hidden or not, in the order the popup uses.
    pub fn ordered(&self) -> Vec<Choice> {
        let mut all = self.all.clone();
        browsers::sort(&mut all, &self.settings);
        all
    }

    pub fn is_shown(&self, target: &Target) -> bool {
        !browsers::is_hidden(target, &self.settings)
    }

    pub fn set_shown(&mut self, target: &Target, shown: bool) -> Result<(), String> {
        let siblings: Vec<String> = self
            .all
            .iter()
            .filter(|c| c.target.browser == target.browser && c.target != *target)
            .map(|c| c.target.key())
            .collect();
        let (key, browser) = (target.key(), target.browser.clone());
        self.change_settings(|s| {
            if shown {
                // Hidden as a whole browser: hide its others one by one instead.
                if s.hidden.contains(&browser) && browser != key {
                    s.hidden.retain(|k| *k != browser);
                    s.hidden.extend(siblings);
                }
                s.hidden.retain(|k| *k != key);
            } else if !s.hidden.contains(&key) {
                s.hidden.push(key);
            }
        })
    }

    /// Moves the entry at `from` in [`Data::ordered`] to `to`.
    pub fn move_choice(&mut self, from: usize, to: usize) -> Result<(), String> {
        let keys: Vec<String> = self.ordered().iter().map(|c| c.target.key()).collect();
        let keys = moved(keys, from, to);
        self.change_settings(|s| {
            // Entries of browsers not installed just now keep their places at the end.
            let away: Vec<String> = s.order.iter().filter(|k| !keys.contains(k)).cloned().collect();
            s.order = keys.into_iter().chain(away).collect();
        })
    }

    /// Adds a custom browser, or changes the one called `old`. Renaming one
    /// takes its rules, place and visibility with it.
    pub fn save_custom(&mut self, old: Option<&str>, name: &str, exe: &str, args: &str) -> Result<(), CustomError> {
        let entry = check_custom(name, exe, args, &self.settings.custom_browsers, old)?;
        let new = entry.name.clone();
        let old_name = old.map(str::to_owned);
        self.change_settings(|s| {
            let at = old_name.as_ref().and_then(|o| s.custom_browsers.iter().position(|c| c.name.trim() == o));
            match at {
                Some(at) => s.custom_browsers[at] = entry,
                None => s.custom_browsers.push(entry),
            }
            if let Some(old) = &old_name {
                let (from, to) = (custom_key(old), custom_key(&new));
                for key in s.hidden.iter_mut().chain(s.order.iter_mut()) {
                    if *key == from {
                        key.clone_from(&to);
                    }
                }
            }
        })
        .map_err(CustomError::Save)?;
        if let Some(old) = old.filter(|o| *o != new) {
            let renamed = |t: &mut Target| {
                if t.browser == CUSTOM && t.dir.as_deref() == Some(old) {
                    t.dir = Some(new.clone());
                }
            };
            let result = self.store.update_rules(|list| list.iter_mut().for_each(|r| renamed(&mut r.target)));
            self.rules_changed(result).map_err(CustomError::Save)?;
            if self.state.last_used.as_ref().is_some_and(|t| t.browser == CUSTOM && t.dir.as_deref() == Some(old)) {
                let result = self.store.update_state(|s| s.last_used.iter_mut().for_each(renamed));
                if let Ok((state, ())) = result {
                    self.state = state;
                }
            }
        }
        Ok(())
    }

    /// Removes a custom browser; gives back what and where it was, for Undo.
    pub fn delete_custom(&mut self, name: &str) -> Result<Option<(usize, CustomBrowser)>, String> {
        let mut taken = None;
        self.change_settings(|s| {
            if let Some(at) = s.custom_browsers.iter().position(|c| c.name.trim() == name) {
                taken = Some((at, s.custom_browsers.remove(at)));
            }
        })?;
        Ok(taken)
    }

    pub fn restore_custom(&mut self, index: usize, entry: CustomBrowser) -> Result<(), String> {
        self.change_settings(|s| {
            if !s.custom_browsers.iter().any(|c| c.name.trim() == entry.name.trim()) {
                s.custom_browsers.insert(index.min(s.custom_browsers.len()), entry);
            }
        })
    }

    /// Custom entries whose program is gone: not in the catalog, still ours
    /// to show.
    pub fn broken_customs(&self) -> Vec<CustomBrowser> {
        let found = |name: &str| self.catalog.browsers.iter().any(|b| b.id == CUSTOM && b.name == name);
        self.settings.custom_browsers.iter().filter(|c| !found(c.name.trim())).cloned().collect()
    }

    pub fn set_unwrap(&mut self, on: bool) -> Result<(), String> {
        self.change_settings(|s| s.unwrap_wrapped_links = on)
    }

    // ── State ─────────────────────────────────────────────────────────────

    pub fn save_rate(&mut self) {
        let rate = self.state.rate.clone();
        // Bookkeeping: nothing to bother the user with.
        let _ = self.store.update_state(|s| s.rate = rate);
    }
}
