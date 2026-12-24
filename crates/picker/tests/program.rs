//! Runs the real program. Every run gets its own data folder, its own empty
//! machine (Program Files, AppData) and its own stand-in registry, so nothing
//! here can touch the user's browsers, rules or registration.
//!
//! Only cases that never need the popup belong here; the rest is tested in
//! the core's `decide`.

use browser_picker_core::store::TestDir;
use std::path::{Path, PathBuf};
use std::process::{Command, Output};
use std::time::{Duration, Instant};

struct Machine {
    dir: TestDir,
    reg: String,
}

impl Machine {
    fn new(name: &str) -> Machine {
        let reg = format!(
            r"Software\Highbough\BrowserPickerTest\{}-{name}",
            std::process::id()
        );
        Machine {
            dir: TestDir::new(name),
            reg,
        }
    }

    fn run(&self, args: &[&str]) -> Output {
        let at = |p: &str| self.dir.0.join(p);
        Command::new(env!("CARGO_BIN_EXE_browser_picker"))
            .args(args)
            .env("BROWSER_PICKER_DATA", at("data"))
            .env("BROWSER_PICKER_LEGACY_DATA", at("old"))
            .env("BROWSER_PICKER_REG", &self.reg)
            .env("LOCALAPPDATA", at("local"))
            .env("APPDATA", at("roaming"))
            .env("ProgramFiles", at("pf"))
            .env("ProgramFiles(x86)", at("pf86"))
            .env("ProgramW6432", at("pf"))
            .env_remove("VELOPACK_FIRSTRUN")
            .output()
            .unwrap()
    }

    fn text(&self, args: &[&str]) -> String {
        String::from_utf8(self.run(args).stdout).unwrap()
    }

    /// Puts the recorder at `path` as a browser.
    fn browser(&self, path: &str) -> PathBuf {
        let recorder = Path::new(env!("CARGO_BIN_EXE_browser_picker"))
            .with_file_name("examples")
            .join("recorder.exe");
        let to = self.dir.0.join(path);
        std::fs::create_dir_all(to.parent().unwrap()).unwrap();
        std::fs::copy(recorder, &to).unwrap();
        to
    }

    /// A value under the stand-in for HKEY_CURRENT_USER.
    fn registry(&self, key: &str) -> Option<String> {
        let key = format!(r"HKCU\{}\User\{key}", self.reg);
        let out = Command::new("reg").args(["query", &key]).output().unwrap();
        out.status
            .success()
            .then(|| String::from_utf8_lossy(&out.stdout).into_owned())
    }
}

impl Drop for Machine {
    fn drop(&mut self) {
        let _ = Command::new("reg")
            .args(["delete", &format!(r"HKCU\{}", self.reg), "/f"])
            .output();
    }
}

/// What the browser was started with.
fn arguments(browser: &Path) -> Vec<String> {
    let file = browser.with_extension("args");
    let started = Instant::now();
    while started.elapsed() < Duration::from_secs(10) {
        if let Ok(text) = std::fs::read_to_string(&file) {
            std::fs::remove_file(&file).unwrap();
            return text.lines().map(str::to_owned).collect();
        }
        std::thread::sleep(Duration::from_millis(10));
    }
    panic!("the browser was never started");
}

const SAFELINK: &str = "https://eur01.safelinks.protection.outlook.com/?url=https%3A%2F%2Fdocs.work.test%2Fa%20b&data=1";

#[test]
fn a_rule_opens_its_browser_with_the_original_link() {
    let m = Machine::new("rule");
    let tool = m.browser(r"apps\my tool.exe");
    let chrome = m.browser(r"pf\Google\Chrome\Application\chrome.exe");
    m.dir
        .file(r"local\Google\Chrome\User Data\Profile 2\Preferences", "{}");
    let exe = tool.display().to_string().replace('\\', "\\\\");
    m.dir.file(
        r"data\settings.json",
        format!(r#"{{"custom_browsers":[{{"name":"Tool","exe":"{exe}","args":"--dir=\"C:\\a b\" -x"}}]}}"#),
    );
    m.dir.file(
        r"data\rules.json",
        r#"[{"pattern":"tool.test","type":"domain","browser":"custom","dir":"Tool","private":false},
            {"pattern":"private.test","type":"domain","browser":"chrome","dir":null,"private":true},
            {"pattern":"work.test","type":"site","browser":"chrome","dir":"Profile 2"}]"#,
    );
    assert!(m.run(&["https://tool.test/?a=1&b=%20"]).status.success());
    assert_eq!(
        arguments(&tool),
        [r"--dir=C:\a b", "-x", "https://tool.test/?a=1&b=%20"]
    );
    assert!(m.run(&["https://private.test/"]).status.success());
    assert_eq!(arguments(&chrome), ["--incognito", "https://private.test/"]);
    assert!(m.run(&[SAFELINK]).status.success());
    assert_eq!(
        arguments(&chrome),
        ["--profile-directory=Profile 2", SAFELINK]
    );
    // Following a rule writes nothing.
    let mut files: Vec<_> = std::fs::read_dir(m.dir.0.join("data"))
        .unwrap()
        .flatten()
        .map(|e| e.file_name())
        .collect();
    files.sort();
    assert_eq!(files, ["rules.json", "settings.json", "state.json"]);
}

#[test]
fn install_over_an_old_copy_keeps_the_users_files() {
    let m = Machine::new("setup-over");
    // What Velopack's Setup leaves while the install hook runs: a fresh
    // install folder, and the old one renamed beside it.
    m.dir.file(r"old\current\browser_picker.exe", "");
    m.dir.file(
        r"old.Ab3dEf6hIj9lMn2p\rules.json",
        r#"[{"pattern":"a.com","type":"domain","browser":"edge","dir":"Default","private":false}]"#,
    );
    m.dir.file(
        r"old.Ab3dEf6hIj9lMn2p\settings.json",
        r#"{"unwrap_wrapped_links":true}"#,
    );
    assert!(m.run(&["--veloapp-install", "0.2.1"]).status.success());
    // Setup deletes the renamed folder once the hook has ended.
    std::fs::remove_dir_all(m.dir.0.join("old.Ab3dEf6hIj9lMn2p")).unwrap();
    let text = |name: &str| std::fs::read_to_string(m.dir.0.join("data").join(name)).unwrap();
    assert!(text("rules.json").contains("a.com"));
    assert!(text("settings.json").contains("unwrap_wrapped_links"));
}

#[test]
fn velopack_hooks_register_move_the_data_and_unregister() {
    let m = Machine::new("hooks");
    m.dir.file(
        r"old\rules.json",
        r#"[{"pattern":"a.com","type":"domain","browser":"edge","dir":"Default","private":false}]"#,
    );
    for hook in ["--veloapp-install", "--veloapp-updated"] {
        let started = Instant::now();
        assert!(m.run(&[hook, "0.2.0"]).status.success());
        assert!(started.elapsed() < Duration::from_secs(5));
        let command = m
            .registry(r"Software\Classes\BrowserPickerURL\shell\open\command")
            .unwrap();
        assert!(
            command.contains(&format!(
                "\"{}\" \"%1\"",
                env!("CARGO_BIN_EXE_browser_picker").replace('/', "\\")
            )),
            "{command}"
        );
        assert!(
            m.registry(r"Software\RegisteredApplications")
                .unwrap()
                .contains("BrowserPicker")
        );
    }
    assert!(m.dir.0.join(r"data\rules.json").exists());
    assert!(m.text(&["--status"]).contains("registered:      true"));
    assert!(m.run(&["--veloapp-obsolete", "0.1.12"]).status.success());
    assert!(m.registry(r"Software\Classes\BrowserPickerURL").is_some());
    assert!(m.run(&["--veloapp-uninstall", "0.2.0"]).status.success());
    assert!(m.registry(r"Software\Classes\BrowserPickerURL").is_none());
    assert!(
        m.registry(r"Software\Clients\StartMenuInternet\BrowserPicker")
            .is_none()
    );
    assert!(
        m.dir.0.join(r"data\rules.json").exists(),
        "uninstalling keeps the user's rules"
    );
}

#[test]
fn silent_registration() {
    let m = Machine::new("register");
    assert!(m.run(&["--register"]).status.success());
    assert!(m.registry(r"Software\Classes\BrowserPickerURL").is_some());
    assert!(m.run(&["--unregister"]).status.success());
    assert!(m.registry(r"Software\Classes\BrowserPickerURL").is_none());
}

#[test]
fn reports() {
    let m = Machine::new("reports");
    m.browser(r"pf\Google\Chrome\Application\chrome.exe");
    m.dir.file(r"local\Google\Chrome\User Data\Default\x", "");
    m.dir.file(
        r"local\Google\Chrome\User Data\Local State",
        r#"{"profile":{"info_cache":{"Default":{"name":"Home"}}}}"#,
    );
    m.dir.file(
        r"data\rules.json",
        r#"[{"pattern":"work.test","type":"site","browser":"chrome","dir":"Default"},{"pattern":"gone.test","type":"site","browser":"edge"}]"#,
    );
    let out = m.text(&["--check", SAFELINK]);
    for part in [
        "domain: eur01.safelinks",
        "inside: https://docs.work.test/a b",
        "rule:   [site] work.test",
        "launch Chrome \u{2014} Home",
        "1 profiles discovered",
    ] {
        assert!(out.contains(part), "{part} missing from:\n{out}");
    }
    assert!(
        m.text(&["--check", "https://gone.test"])
            .contains("its Browser is gone")
    );
    assert!(
        m.text(&["--check", "https://other.test"])
            .contains("action: show picker")
    );
    assert!(
        m.text(&["--check", "file:///c:/x"])
            .contains("not a web link")
    );
    assert!(m.text(&["--status"]).contains("NotRegistered"));
    assert_eq!(m.run(&["--no-such-option"]).status.code(), Some(2));
}
