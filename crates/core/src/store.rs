//! Where data lives and how it is read and written.
//!
//! `%APPDATA%\Highbough\BrowserPicker` holds `rules.json`, `settings.json`
//! and `state.json`. It is deliberately not next to the program: Velopack
//! owns `%LOCALAPPDATA%\BrowserPicker` and removes it on uninstall, which is
//! where older versions kept their files. Those are copied across once.
//!
//! - Reads take no lock: writes replace the whole file, so a reader sees the
//!   old one or the new one, never half of one.
//! - Changes go through `update_*`: a mutex shared by every process, a fresh
//!   read, the caller's change, then the replacement. There is no "save what
//!   I have in memory", so two programs cannot undo each other's work.
//! - A file that cannot be understood is copied to `<name>.bad` before
//!   anything replaces it, and the caller is told through [`Issue`].

use crate::rules::{self, Added, Rule, RuleKey};
use crate::settings::Settings;
use crate::state::State;
use serde_json::Value;
use std::io::{self, ErrorKind, Write};
use std::path::{Path, PathBuf};
use std::time::Duration;

/// Overrides the data folder. Every test sets it; nothing is migrated then,
/// unless [`LEGACY_ENV`] names a folder to migrate from.
pub const DATA_ENV: &str = "BROWSER_PICKER_DATA";
/// Overrides the folder older versions used, for migration tests.
pub const LEGACY_ENV: &str = "BROWSER_PICKER_LEGACY_DATA";

pub const RULES: &str = "rules.json";
pub const SETTINGS: &str = "settings.json";
pub const STATE: &str = "state.json";

/// Something to tell the user about a file that was read.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Issue {
    /// Not readable as our file at all; the contents are kept in `backup`.
    Corrupt { backup: Option<PathBuf> },
    /// This many entries made no sense and are ignored.
    Skipped(usize),
    /// Windows would not let us read it. Changes are refused meanwhile.
    Unreadable(String),
}

/// A file's contents, defaults where it had none.
#[derive(Debug, Clone)]
pub struct Loaded<T> {
    pub value: T,
    pub issue: Option<Issue>,
}

#[derive(Debug)]
pub enum StoreError {
    /// Another program held the data for too long.
    Busy,
    /// The file on disk cannot be read or backed up, so it was left alone.
    Protected(String),
    Io(io::Error),
}

impl std::fmt::Display for StoreError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            StoreError::Busy => f.write_str("the data files are in use by another program"),
            StoreError::Protected(why) => write!(f, "the existing file was left alone: {why}"),
            StoreError::Io(e) => e.fmt(f),
        }
    }
}

impl std::error::Error for StoreError {}

impl From<io::Error> for StoreError {
    fn from(e: io::Error) -> Self {
        StoreError::Io(e)
    }
}

type Parsed<T> = Option<(T, usize)>;

/// Whether an old data folder holds anything worth copying.
fn has_data(dir: &Path) -> bool {
    dir.join(RULES).exists() || dir.join(SETTINGS).exists()
}

/// Velopack's Setup renames the folder it installs over to `<name>.<16 random
/// characters>` next to it, runs our install hook, then deletes it. Returns the
/// newest such folder that holds the user's files.
fn rollback_copy(legacy: &Path) -> Option<PathBuf> {
    let prefix = format!("{}.", legacy.file_name()?.to_str()?);
    let written = |dir: &Path| {
        [RULES, SETTINGS]
            .iter()
            .filter_map(|name| dir.join(name).metadata().ok()?.modified().ok())
            .max()
    };
    std::fs::read_dir(legacy.parent()?)
        .ok()?
        .flatten()
        .filter(|entry| {
            entry.file_name().to_str().is_some_and(|name| {
                name.strip_prefix(&prefix).is_some_and(|random| {
                    random.len() == 16 && random.bytes().all(|b| b.is_ascii_alphanumeric())
                })
            })
        })
        .map(|entry| entry.path())
        .filter(|dir| has_data(dir))
        .max_by_key(|dir| written(dir))
}

/// The data folder. Cheap to open and to clone.
#[derive(Clone, Debug)]
pub struct Store {
    dir: PathBuf,
    /// Set only while the old folder could not be copied: read from there.
    fallback: Option<PathBuf>,
}

impl Store {
    /// The user's data, migrated from the old folder on first use.
    pub fn open() -> Store {
        let env = |name: &str| {
            std::env::var_os(name)
                .filter(|v| !v.is_empty())
                .map(PathBuf::from)
        };
        let data = env(DATA_ENV);
        let legacy = env(LEGACY_ENV).or_else(|| match data {
            Some(_) => None,
            None => env("LOCALAPPDATA").map(|d| d.join("BrowserPicker")),
        });
        let dir = data.unwrap_or_else(|| {
            env("APPDATA")
                .unwrap_or_else(|| PathBuf::from("."))
                .join("Highbough")
                .join("BrowserPicker")
        });
        Store::at(dir, legacy)
    }

    /// A data folder at a given place; `legacy` is the old one to copy from.
    pub fn at(dir: impl Into<PathBuf>, legacy: Option<PathBuf>) -> Store {
        let mut store = Store {
            dir: dir.into(),
            fallback: None,
        };
        // state.json is written last by a migration, so its presence means
        // there is nothing left to do. One file check per start.
        if !store.dir.join(STATE).exists()
            && let Some(legacy) = legacy
            && let Err(_failed) = store.migrate(&legacy)
        {
            store.fallback = Some(legacy);
        }
        store
    }

    pub fn dir(&self) -> &Path {
        &self.dir
    }

    fn migrate(&self, legacy: &Path) -> Result<(), StoreError> {
        let _lock = self.lock()?;
        if self.dir.join(STATE).exists() {
            return Ok(()); // another process got here first
        }
        // Setup.exe run over an installed copy has by now renamed that folder
        // aside, and deletes it when the install ends: copy from there.
        let rollback = match has_data(legacy) {
            true => None,
            false => rollback_copy(legacy),
        };
        let legacy = rollback.as_deref().unwrap_or(legacy);
        let mut state = State::default();
        for name in [RULES, SETTINGS] {
            let old = match read(&legacy.join(name)) {
                Ok(Some(bytes)) => bytes,
                Ok(None) => continue,
                Err(e) => return Err(e.into()),
            };
            if name == SETTINGS
                && let Some((settings, _)) = decode(&old).and_then(|v| Settings::parse(&v))
            {
                state.take_rate_from(&settings);
            }
            // The bytes as they are: damage is dealt with when it is read.
            if !self.dir.join(name).exists() {
                write_atomic(&self.dir.join(name), &old)?;
            }
        }
        write_atomic(&self.dir.join(STATE), &encode(&state.to_value()))?;
        Ok(())
    }

    // ── Reading ───────────────────────────────────────────────────────────

    pub fn rules(&self) -> Loaded<Vec<Rule>> {
        self.load(RULES, rules::parse)
    }

    pub fn settings(&self) -> Loaded<Settings> {
        self.load(SETTINGS, Settings::parse)
    }

    pub fn state(&self) -> Loaded<State> {
        self.load(STATE, State::parse)
    }

    fn load<T: Default>(&self, name: &str, parse: fn(&Value) -> Parsed<T>) -> Loaded<T> {
        let mut path = self.dir.join(name);
        if let Some(old) = &self.fallback
            && !path.exists()
        {
            path = old.join(name);
        }
        let bytes = match read(&path) {
            Ok(Some(bytes)) => bytes,
            Ok(None) => {
                return Loaded {
                    value: T::default(),
                    issue: None,
                };
            }
            Err(e) => {
                return Loaded {
                    value: T::default(),
                    issue: Some(Issue::Unreadable(e.to_string())),
                };
            }
        };
        match decode(&bytes).as_ref().and_then(parse) {
            Some((value, 0)) => Loaded { value, issue: None },
            Some((value, skipped)) => Loaded {
                value,
                issue: Some(Issue::Skipped(skipped)),
            },
            None => Loaded {
                value: T::default(),
                issue: Some(Issue::Corrupt {
                    backup: self.keep_bad(name, &bytes).ok(),
                }),
            },
        }
    }

    /// Keeps a copy of a damaged file as `<name>.bad` (`.bad2`, ... if that
    /// already holds something else).
    fn keep_bad(&self, name: &str, bytes: &[u8]) -> io::Result<PathBuf> {
        for n in 1..100 {
            let suffix = if n == 1 { String::new() } else { n.to_string() };
            let path = self.dir.join(format!("{name}.bad{suffix}"));
            match read(&path)? {
                Some(same) if same == bytes => return Ok(path),
                Some(_) => continue,
                None => {
                    write_atomic(&path, bytes)?;
                    return Ok(path);
                }
            }
        }
        Err(io::Error::other("too many damaged copies"))
    }

    // ── Changing ──────────────────────────────────────────────────────────

    /// Applies `change` to the rules as they are on disk now and saves the
    /// result. Returns the saved list and whatever `change` returned.
    pub fn update_rules<R>(
        &self,
        change: impl FnOnce(&mut Vec<Rule>) -> R,
    ) -> Result<(Vec<Rule>, R), StoreError> {
        self.update(RULES, rules::parse, |v| rules::to_value(v), change)
    }

    pub fn update_settings<R>(
        &self,
        change: impl FnOnce(&mut Settings) -> R,
    ) -> Result<(Settings, R), StoreError> {
        self.update(SETTINGS, Settings::parse, Settings::to_value, change)
    }

    pub fn update_state<R>(
        &self,
        change: impl FnOnce(&mut State) -> R,
    ) -> Result<(State, R), StoreError> {
        self.update(STATE, State::parse, State::to_value, change)
    }

    fn update<T: Default, R>(
        &self,
        name: &str,
        parse: fn(&Value) -> Parsed<T>,
        to_value: fn(&T) -> Value,
        change: impl FnOnce(&mut T) -> R,
    ) -> Result<(T, R), StoreError> {
        let _lock = self.lock()?;
        let loaded = self.load(name, parse);
        match &loaded.issue {
            None | Some(Issue::Corrupt { backup: Some(_) }) => {}
            Some(Issue::Skipped(_)) => {
                // The entries we could not read are about to disappear.
                let bytes = read(&self.dir.join(name))?.unwrap_or_default();
                self.keep_bad(name, &bytes)
                    .map_err(|e| StoreError::Protected(e.to_string()))?;
            }
            Some(Issue::Corrupt { backup: None }) => {
                return Err(StoreError::Protected(
                    "it is damaged and could not be copied".into(),
                ));
            }
            Some(Issue::Unreadable(why)) => return Err(StoreError::Protected(why.clone())),
        }
        let mut value = loaded.value;
        let result = change(&mut value);
        write_atomic(&self.dir.join(name), &encode(&to_value(&value)))?;
        Ok((value, result))
    }

    // ── Rules, one call each ──────────────────────────────────────────────

    /// Adds a rule at the top. See [`rules::add`].
    pub fn add_rule(&self, rule: Rule) -> Result<(Vec<Rule>, Added), StoreError> {
        self.update_rules(|list| rules::add(list, rule))
    }

    /// Replaces the rule `old` in place. See [`rules::update`].
    pub fn update_rule(&self, old: &RuleKey, new: Rule) -> Result<Vec<Rule>, StoreError> {
        self.update_rules(|list| rules::update(list, old, new))
            .map(|r| r.0)
    }

    /// Removes a rule; gives back what and where it was, for Undo.
    pub fn remove_rule(
        &self,
        key: &RuleKey,
    ) -> Result<(Vec<Rule>, Option<(usize, Rule)>), StoreError> {
        self.update_rules(|list| rules::remove(list, key))
    }

    /// Moves a rule to `index` (its position in the resulting list).
    pub fn move_rule(&self, key: &RuleKey, index: usize) -> Result<Vec<Rule>, StoreError> {
        self.update_rules(|list| rules::move_to(list, key, index))
            .map(|r| r.0)
    }

    /// Puts a removed rule back where it was (Undo).
    pub fn restore_rule(&self, index: usize, rule: Rule) -> Result<Vec<Rule>, StoreError> {
        self.update_rules(|list| rules::restore(list, index, rule))
            .map(|r| r.0)
    }

    fn lock(&self) -> Result<Lock, StoreError> {
        // One lock per data folder, so test runs never wait for the real app.
        let id = fnv(&self.dir.to_string_lossy().to_lowercase());
        Lock::take(
            &format!(r"Local\Highbough.BrowserPicker.Data.{id:016x}"),
            Duration::from_secs(3),
        )
        .ok_or(StoreError::Busy)
    }
}

pub(crate) fn fnv(text: &str) -> u64 {
    text.bytes().fold(0xcbf2_9ce4_8422_2325, |h, b| {
        (h ^ b as u64).wrapping_mul(0x100_0000_01b3)
    })
}

/// A named Windows mutex, held until dropped.
pub(crate) struct Lock(windows::Win32::Foundation::HANDLE);

impl Lock {
    pub(crate) fn take(name: &str, wait: Duration) -> Option<Lock> {
        use windows::Win32::Foundation::{CloseHandle, WAIT_ABANDONED, WAIT_OBJECT_0};
        use windows::Win32::System::Threading::{CreateMutexW, WaitForSingleObject};
        unsafe {
            let handle = CreateMutexW(None, false, &windows::core::HSTRING::from(name)).ok()?;
            // Abandoned: the owner died. Files are replaced whole, so what it
            // left behind is still consistent.
            let got = WaitForSingleObject(handle, wait.as_millis() as u32);
            if got == WAIT_OBJECT_0 || got == WAIT_ABANDONED {
                Some(Lock(handle))
            } else {
                let _ = CloseHandle(handle);
                None
            }
        }
    }
}

impl Drop for Lock {
    fn drop(&mut self) {
        unsafe {
            let _ = windows::Win32::System::Threading::ReleaseMutex(self.0);
            let _ = windows::Win32::Foundation::CloseHandle(self.0);
        }
    }
}

// ── Files ─────────────────────────────────────────────────────────────────

/// Antivirus and backup programs hold files for a moment; give them one.
fn patiently<T>(mut attempt: impl FnMut() -> io::Result<T>) -> io::Result<T> {
    let mut tries = 0;
    loop {
        match attempt() {
            Err(e) if tries < 8 && busy(&e) => {
                tries += 1;
                std::thread::sleep(Duration::from_millis(4 << tries.min(5)));
            }
            done => return done,
        }
    }
}

fn busy(e: &io::Error) -> bool {
    const ACCESS_DENIED: i32 = 5;
    const SHARING_VIOLATION: i32 = 32;
    const LOCK_VIOLATION: i32 = 33;
    matches!(
        e.raw_os_error(),
        Some(ACCESS_DENIED | SHARING_VIOLATION | LOCK_VIOLATION)
    )
}

/// `None` when the file does not exist.
fn read(path: &Path) -> io::Result<Option<Vec<u8>>> {
    match patiently(|| std::fs::read(path)) {
        Ok(bytes) => Ok(Some(bytes)),
        Err(e) if e.kind() == ErrorKind::NotFound => Ok(None),
        Err(e) => Err(e),
    }
}

/// Writes next to the target, then replaces it in one step.
fn write_atomic(path: &Path, bytes: &[u8]) -> io::Result<()> {
    static COUNT: std::sync::atomic::AtomicU32 = std::sync::atomic::AtomicU32::new(0);
    if let Some(dir) = path.parent() {
        std::fs::create_dir_all(dir)?;
    }
    let n = COUNT.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
    let temp = path.with_extension(format!("{}-{n}.tmp", std::process::id()));
    let written = (|| {
        let mut file = std::fs::File::create(&temp)?;
        file.write_all(bytes)?;
        file.sync_all()?;
        drop(file);
        patiently(|| std::fs::rename(&temp, path))
    })();
    if written.is_err() {
        let _ = std::fs::remove_file(&temp);
    }
    written
}

/// JSON from UTF-8 or UTF-16, with or without a byte order mark: Notepad and
/// PowerShell both leave one.
fn decode(bytes: &[u8]) -> Option<Value> {
    let utf16 = |rest: &[u8], unit: fn([u8; 2]) -> u16| {
        let units: Vec<u16> = rest.chunks_exact(2).map(|c| unit([c[0], c[1]])).collect();
        String::from_utf16(&units).ok()
    };
    let text = match bytes {
        [0xEF, 0xBB, 0xBF, rest @ ..] => String::from_utf8(rest.to_vec()).ok()?,
        [0xFF, 0xFE, rest @ ..] => utf16(rest, u16::from_le_bytes)?,
        [0xFE, 0xFF, rest @ ..] => utf16(rest, u16::from_be_bytes)?,
        _ => String::from_utf8(bytes.to_vec()).ok()?,
    };
    serde_json::from_str(&text).ok()
}

fn encode(value: &Value) -> Vec<u8> {
    serde_json::to_vec_pretty(value).unwrap_or_default()
}

/// A temporary folder for tests, removed when dropped.
#[doc(hidden)]
pub struct TestDir(pub PathBuf);

#[doc(hidden)]
impl TestDir {
    pub fn new(name: &str) -> TestDir {
        static COUNT: std::sync::atomic::AtomicU32 = std::sync::atomic::AtomicU32::new(0);
        let n = COUNT.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
        let dir = std::env::temp_dir().join(format!(
            "browser-picker-test-{}-{n}-{name}",
            std::process::id()
        ));
        std::fs::create_dir_all(&dir).unwrap();
        TestDir(dir)
    }

    /// Writes a file, creating its folders.
    pub fn file(&self, path: &str, contents: impl AsRef<[u8]>) -> PathBuf {
        let path = self.0.join(path);
        std::fs::create_dir_all(path.parent().unwrap()).unwrap();
        std::fs::write(&path, contents).unwrap();
        path
    }
}

impl Drop for TestDir {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::rules::{Kind, Target};

    const OLD_RULES: &str = r#"[{"pattern":"github.com","type":"domain","browser":"chrome","dir":"Profile 1","private":false,"note":"mine"}]"#;
    const OLD_SETTINGS: &str = r#"{"unwrap_wrapped_links":true,"custom_browsers":[{"name":"X","exe":"C:\\x.exe","args":"-a"}],"rate":{"good_sessions":7,"shown_version":"0.1.12","closed":true},"later":1}"#;

    fn store(t: &TestDir) -> Store {
        Store::at(t.0.join("data"), None)
    }

    fn rule(pattern: &str) -> Rule {
        Rule::new(Kind::Site, pattern, Target::profile("chrome", "Default"))
    }

    #[test]
    fn empty_folder_reads_as_defaults_and_writes_nothing() {
        let t = TestDir::new("empty");
        let s = store(&t);
        assert!(s.rules().value.is_empty() && s.rules().issue.is_none());
        assert!(!s.settings().value.unwrap_wrapped_links);
        assert!(!s.dir().exists());
    }

    #[test]
    fn migrates_once_and_leaves_the_originals() {
        let t = TestDir::new("migrate");
        t.file("old/rules.json", OLD_RULES);
        t.file("old/settings.json", OLD_SETTINGS);
        let old = t.0.join("old");
        let s = Store::at(t.0.join("data"), Some(old.clone()));
        assert_eq!(s.rules().value[0].pattern, "github.com");
        assert_eq!(s.settings().value.custom_browsers[0].name, "X");
        assert!(s.settings().value.unwrap_wrapped_links);
        let state = s.state().value;
        assert_eq!((state.rate.good_sessions, state.rate.closed), (7, true));
        assert_eq!(
            std::fs::read_to_string(old.join("rules.json")).unwrap(),
            OLD_RULES
        );
        assert_eq!(
            std::fs::read_to_string(old.join("settings.json")).unwrap(),
            OLD_SETTINGS
        );

        // The rate state has moved for good once settings are saved again.
        s.update_settings(|x| x.unwrap_wrapped_links = false)
            .unwrap();
        let text = std::fs::read_to_string(s.dir().join(SETTINGS)).unwrap();
        assert!(!text.contains("rate") && text.contains("later"), "{text}");

        // Later changes to the old files, or deleted rules, do not come back.
        s.remove_rule(&RuleKey::new(Kind::Domain, "github.com"))
            .unwrap();
        let s = Store::at(t.0.join("data"), Some(old));
        assert!(s.rules().value.is_empty());
    }

    #[test]
    fn nothing_to_migrate_is_remembered() {
        let t = TestDir::new("fresh");
        let s = Store::at(t.0.join("data"), Some(t.0.join("missing")));
        assert!(s.dir().join(STATE).exists());
        assert!(!s.dir().join(RULES).exists());
    }

    #[test]
    fn a_failed_migration_still_reads_the_old_rules() {
        let t = TestDir::new("blocked");
        t.file("old/rules.json", OLD_RULES);
        // A file where the data folder should be: it cannot be created.
        let blocked = t.file("data", "x");
        let s = Store::at(blocked, Some(t.0.join("old")));
        assert_eq!(s.rules().value.len(), 1);
        assert!(s.add_rule(rule("a.com")).is_err());
        assert_eq!(
            std::fs::read_to_string(t.0.join("old/rules.json")).unwrap(),
            OLD_RULES
        );
    }

    #[test]
    fn byte_order_marks() {
        let t = TestDir::new("bom");
        let s = store(&t);
        t.file("data/rules.json", format!("\u{feff}{OLD_RULES}"));
        assert_eq!(s.rules().value.len(), 1);
        let wide: Vec<u8> = "\u{feff}"
            .encode_utf16()
            .chain(OLD_RULES.encode_utf16())
            .flat_map(u16::to_le_bytes)
            .collect();
        t.file("data/rules.json", wide);
        assert_eq!(s.rules().value.len(), 1);
        assert!(s.rules().issue.is_none());
    }

    #[test]
    fn one_bad_entry_does_not_lose_the_rest() {
        let t = TestDir::new("skip");
        let bad = r#"[{"pattern":"a.com","type":"domain","browser":"chrome"},{"pattern":5},null,{"pattern":"b.com","type":"domain","browser":"edge","dir":null,"private":true}]"#;
        t.file("data/rules.json", bad);
        let s = store(&t);
        let loaded = s.rules();
        assert_eq!(loaded.issue, Some(Issue::Skipped(2)));
        assert_eq!(loaded.value.len(), 2);
        // Saving drops the bad ones, so the file is kept first.
        s.add_rule(rule("c.com")).unwrap();
        assert_eq!(s.rules().value.len(), 3);
        assert_eq!(s.rules().issue, None);
        assert_eq!(
            std::fs::read_to_string(s.dir().join("rules.json.bad")).unwrap(),
            bad
        );
    }

    #[test]
    fn a_damaged_file_is_kept_and_reported() {
        let t = TestDir::new("corrupt");
        t.file("data/rules.json", "[{\"pattern\":");
        let s = store(&t);
        let bad = s.dir().join("rules.json.bad");
        assert_eq!(
            s.rules().issue,
            Some(Issue::Corrupt {
                backup: Some(bad.clone())
            })
        );
        // Reading again makes no second copy, and leaves the file in place.
        s.rules();
        assert!(!s.dir().join("rules.json.bad2").exists());
        assert!(s.dir().join(RULES).exists());
        s.add_rule(rule("a.com")).unwrap();
        assert_eq!(s.rules().value.len(), 1);
        assert_eq!(std::fs::read_to_string(&bad).unwrap(), "[{\"pattern\":");
        // Different damage later gets its own copy.
        t.file("data/rules.json", "{}");
        s.rules();
        assert_eq!(
            std::fs::read_to_string(s.dir().join("rules.json.bad2")).unwrap(),
            "{}"
        );
    }

    #[test]
    fn unknown_fields_survive_a_change() {
        let t = TestDir::new("unknown");
        t.file("data/rules.json", OLD_RULES);
        t.file("data/settings.json", OLD_SETTINGS);
        t.file("data/state.json", r#"{"future":[1]}"#);
        let s = store(&t);
        s.add_rule(rule("a.com")).unwrap();
        s.update_settings(|x| x.hidden.push("edge".into())).unwrap();
        s.update_state(|x| x.record_good_session()).unwrap();
        let text = |n: &str| std::fs::read_to_string(s.dir().join(n)).unwrap();
        assert!(text(RULES).contains(r#""note": "mine""#));
        assert!(text(SETTINGS).contains(r#""later": 1"#));
        assert!(text(STATE).contains("future"));
    }

    #[test]
    fn a_locked_file_is_never_overwritten() {
        use std::os::windows::fs::OpenOptionsExt;
        let t = TestDir::new("locked");
        let path = t.file("data/rules.json", OLD_RULES);
        let held = std::fs::OpenOptions::new()
            .read(true)
            .share_mode(0)
            .open(&path)
            .unwrap();
        let s = store(&t);
        assert!(matches!(s.rules().issue, Some(Issue::Unreadable(_))));
        assert!(matches!(
            s.add_rule(rule("a.com")),
            Err(StoreError::Protected(_))
        ));
        drop(held);
        assert_eq!(std::fs::read_to_string(&path).unwrap(), OLD_RULES);
    }

    #[test]
    fn changes_from_many_threads_all_land() {
        let t = TestDir::new("threads");
        let s = store(&t);
        std::thread::scope(|scope| {
            for n in 0..8 {
                let s = s.clone();
                scope.spawn(move || {
                    for i in 0..10 {
                        s.add_rule(rule(&format!("t{n}-{i}.com"))).unwrap();
                        assert!(s.rules().issue.is_none(), "a reader saw half a file");
                    }
                });
            }
        });
        assert_eq!(s.rules().value.len(), 80);
        let left: Vec<_> = std::fs::read_dir(s.dir())
            .unwrap()
            .flatten()
            .map(|e| e.file_name())
            .collect();
        assert_eq!(left.len(), 1, "temporary files left behind: {left:?}");
    }

    /// Not a test by itself: one of the processes started below.
    #[test]
    #[ignore]
    fn child_writer() {
        let Ok(name) = std::env::var("BP_TEST_CHILD") else {
            return;
        };
        let s = Store::open();
        for i in 0..15 {
            s.add_rule(rule(&format!("{name}-{i}.com"))).unwrap();
        }
    }

    #[test]
    fn changes_from_many_processes_all_land() {
        let t = TestDir::new("processes");
        let children: Vec<_> = (0..5)
            .map(|n| {
                std::process::Command::new(std::env::current_exe().unwrap())
                    .args(["store::tests::child_writer", "--exact", "--ignored"])
                    .env("BP_TEST_CHILD", format!("p{n}"))
                    .env(DATA_ENV, t.0.join("data"))
                    .stdout(std::process::Stdio::null())
                    .spawn()
                    .unwrap()
            })
            .collect();
        for mut c in children {
            assert!(c.wait().unwrap().success());
        }
        assert_eq!(store(&t).rules().value.len(), 75);
    }
}
