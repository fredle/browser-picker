//! Which browsers are installed and which profiles they have.
//!
//! [`discover`] looks at everything, for the popup and the settings app.
//! [`resolve`] answers one question, "what does this rule open?", and looks
//! only at the browser the rule names: it is what runs on every link click.

use crate::registry::{Hive, Registry, Windows, exe_of_command};
use crate::rules::Target;
use crate::settings::{CustomBrowser, Settings};
use serde_json::Value;
use std::cmp::Ordering;
use std::path::{Path, PathBuf};

/// Browser id of the user's own entries; `Target::dir` is the entry's name.
pub const CUSTOM: &str = "custom";
/// Ids of browsers we know only from their registration: `reg:<key name>`.
const REGISTERED: &str = "reg:";

const CLIENTS: &str = r"Software\Clients\StartMenuInternet";
const APP_PATHS: &str = r"Software\Microsoft\Windows\CurrentVersion\App Paths";

/// How a browser takes its profile and private-mode arguments.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Family {
    Chromium,
    Firefox,
    /// Started with just the link (and its private switch, if we know one).
    Plain,
    /// The user's own command line.
    Custom,
}

/// A browser's private mode, under the name the browser itself uses.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct PrivateMode {
    pub name: &'static str,
    pub flag: &'static str,
}

const INCOGNITO: PrivateMode = PrivateMode {
    name: "Incognito",
    flag: "--incognito",
};
const INPRIVATE: PrivateMode = PrivateMode {
    name: "InPrivate",
    flag: "--inprivate",
};
const PRIVATE_WINDOW: PrivateMode = PrivateMode {
    name: "Private window",
    flag: "--incognito",
};
const FIREFOX_PRIVATE: PrivateMode = PrivateMode {
    name: "Private window",
    flag: "-private-window",
};
const OPERA_PRIVATE: PrivateMode = PrivateMode {
    name: "Private window",
    flag: "--private",
};

#[derive(Clone, Debug, PartialEq)]
pub struct Browser {
    /// `chrome`, `edge`, `firefox`, ..., `custom`, or `reg:<key>`.
    pub id: String,
    pub name: String,
    pub family: Family,
    pub exe: PathBuf,
    /// Never empty. A browser without profiles we can read has one entry
    /// with no `dir`, which opens whichever profile it chooses.
    pub profiles: Vec<Profile>,
    pub private: Option<PrivateMode>,
    /// The user's flags; `custom` only.
    pub args: String,
}

#[derive(Clone, Debug, Default, PartialEq)]
pub struct Profile {
    pub dir: Option<String>,
    /// The profile's own name; empty for the no-`dir` entry.
    pub name: String,
    /// Account signed in to the profile.
    pub email: Option<String>,
    /// Picture file (PNG or ICO), if the profile has one.
    pub picture: Option<PathBuf>,
    /// Firefox: the profile's full path, which is how it is started.
    pub path: Option<PathBuf>,
}

/// One thing the user can pick: a card in the popup, a row in a menu.
#[derive(Clone, Debug, PartialEq)]
pub struct Choice {
    pub target: Target,
    pub browser_name: String,
    /// The profile's name; empty when the browser is a single plain entry.
    pub profile_name: String,
    pub email: Option<String>,
    pub picture: Option<PathBuf>,
    pub exe: PathBuf,
    /// Offered as an action on this choice (`target.private = true` on a copy
    /// of `target` opens it).
    pub private: Option<PrivateMode>,
}

impl Choice {
    /// One-line name: `Chrome — Work`, `Firefox`, or a custom entry's name.
    pub fn label(&self) -> String {
        if self.profile_name.is_empty() {
            self.browser_name.clone()
        } else {
            format!("{} \u{2014} {}", self.browser_name, self.profile_name)
        }
    }
}

/// Exactly what to start. Made by [`resolve`] or [`Catalog::opener`], used by
/// [`crate::launch::launch`].
#[derive(Clone, Debug, PartialEq)]
pub struct Opener {
    pub target: Target,
    pub exe: PathBuf,
    pub family: Family,
    pub profile_path: Option<PathBuf>,
    pub private_flag: Option<&'static str>,
    pub custom_args: String,
}

// ── Where to look ─────────────────────────────────────────────────────────

/// The folders and registry to search; tests supply their own.
pub struct Roots {
    /// Program Files, Program Files (x86), and the like.
    pub programs: Vec<PathBuf>,
    /// `%LOCALAPPDATA%`: per-user installs and Chromium profiles.
    pub local: PathBuf,
    /// `%APPDATA%`: Firefox profiles.
    pub roaming: PathBuf,
    pub registry: Box<dyn Registry>,
}

impl Roots {
    pub fn system() -> Roots {
        let env = |name| {
            std::env::var_os(name)
                .filter(|v| !v.is_empty())
                .map(PathBuf::from)
        };
        let mut programs: Vec<PathBuf> = Vec::new();
        for dir in ["ProgramW6432", "ProgramFiles", "ProgramFiles(x86)"]
            .into_iter()
            .filter_map(env)
        {
            if !programs.contains(&dir) {
                programs.push(dir);
            }
        }
        Roots {
            programs,
            local: env("LOCALAPPDATA").unwrap_or_default(),
            roaming: env("APPDATA").unwrap_or_default(),
            registry: Box::new(Windows::new()),
        }
    }
}

// ── The browsers we know ──────────────────────────────────────────────────

struct Known {
    id: &'static str,
    name: &'static str,
    family: Family,
    /// Program paths, below a Program Files folder or `%LOCALAPPDATA%`.
    exes: &'static [&'static str],
    /// Chromium profile folder below `%LOCALAPPDATA%`.
    data: &'static str,
    private: PrivateMode,
}

const fn chromium(
    id: &'static str,
    name: &'static str,
    exes: &'static [&'static str],
    data: &'static str,
    private: PrivateMode,
) -> Known {
    Known {
        id,
        name,
        family: Family::Chromium,
        exes,
        data,
        private,
    }
}

const fn firefox(id: &'static str, name: &'static str, exes: &'static [&'static str]) -> Known {
    Known {
        id,
        name,
        family: Family::Firefox,
        exes,
        data: "",
        private: FIREFOX_PRIVATE,
    }
}

const fn opera(id: &'static str, name: &'static str, exes: &'static [&'static str]) -> Known {
    Known {
        id,
        name,
        family: Family::Plain,
        exes,
        data: "",
        private: OPERA_PRIVATE,
    }
}

/// In the order they are offered before the user arranges them.
const KNOWN: &[Known] = &[
    chromium(
        "chrome",
        "Chrome",
        &[r"Google\Chrome\Application\chrome.exe"],
        r"Google\Chrome\User Data",
        INCOGNITO,
    ),
    chromium(
        "chrome-beta",
        "Chrome Beta",
        &[r"Google\Chrome Beta\Application\chrome.exe"],
        r"Google\Chrome Beta\User Data",
        INCOGNITO,
    ),
    chromium(
        "chrome-dev",
        "Chrome Dev",
        &[r"Google\Chrome Dev\Application\chrome.exe"],
        r"Google\Chrome Dev\User Data",
        INCOGNITO,
    ),
    chromium(
        "chrome-canary",
        "Chrome Canary",
        &[r"Google\Chrome SxS\Application\chrome.exe"],
        r"Google\Chrome SxS\User Data",
        INCOGNITO,
    ),
    chromium(
        "edge",
        "Edge",
        &[r"Microsoft\Edge\Application\msedge.exe"],
        r"Microsoft\Edge\User Data",
        INPRIVATE,
    ),
    chromium(
        "edge-beta",
        "Edge Beta",
        &[r"Microsoft\Edge Beta\Application\msedge.exe"],
        r"Microsoft\Edge Beta\User Data",
        INPRIVATE,
    ),
    chromium(
        "edge-dev",
        "Edge Dev",
        &[r"Microsoft\Edge Dev\Application\msedge.exe"],
        r"Microsoft\Edge Dev\User Data",
        INPRIVATE,
    ),
    chromium(
        "edge-canary",
        "Edge Canary",
        &[r"Microsoft\Edge SxS\Application\msedge.exe"],
        r"Microsoft\Edge SxS\User Data",
        INPRIVATE,
    ),
    chromium(
        "brave",
        "Brave",
        &[r"BraveSoftware\Brave-Browser\Application\brave.exe"],
        r"BraveSoftware\Brave-Browser\User Data",
        PRIVATE_WINDOW,
    ),
    chromium(
        "brave-beta",
        "Brave Beta",
        &[r"BraveSoftware\Brave-Browser-Beta\Application\brave.exe"],
        r"BraveSoftware\Brave-Browser-Beta\User Data",
        PRIVATE_WINDOW,
    ),
    chromium(
        "brave-dev",
        "Brave Dev",
        &[r"BraveSoftware\Brave-Browser-Dev\Application\brave.exe"],
        r"BraveSoftware\Brave-Browser-Dev\User Data",
        PRIVATE_WINDOW,
    ),
    chromium(
        "brave-nightly",
        "Brave Nightly",
        &[r"BraveSoftware\Brave-Browser-Nightly\Application\brave.exe"],
        r"BraveSoftware\Brave-Browser-Nightly\User Data",
        PRIVATE_WINDOW,
    ),
    chromium(
        "vivaldi",
        "Vivaldi",
        &[r"Vivaldi\Application\vivaldi.exe"],
        r"Vivaldi\User Data",
        PRIVATE_WINDOW,
    ),
    chromium(
        "vivaldi-snapshot",
        "Vivaldi Snapshot",
        &[r"Vivaldi Snapshot\Application\vivaldi.exe"],
        r"Vivaldi Snapshot\User Data",
        PRIVATE_WINDOW,
    ),
    chromium(
        "chromium",
        "Chromium",
        &[r"Chromium\Application\chrome.exe"],
        r"Chromium\User Data",
        INCOGNITO,
    ),
    firefox("firefox", "Firefox", &[r"Mozilla Firefox\firefox.exe"]),
    firefox(
        "firefox-dev",
        "Firefox Developer Edition",
        &[r"Firefox Developer Edition\firefox.exe"],
    ),
    firefox(
        "firefox-nightly",
        "Firefox Nightly",
        &[r"Firefox Nightly\firefox.exe"],
    ),
    // Per-user Opera lives in %LOCALAPPDATA%\Programs; launcher.exe is what
    // it registers, and the only one of the two in older versions.
    opera(
        "opera",
        "Opera",
        &[
            r"Programs\Opera\opera.exe",
            r"Opera\opera.exe",
            r"Programs\Opera\launcher.exe",
            r"Opera\launcher.exe",
        ],
    ),
    opera(
        "opera-gx",
        "Opera GX",
        &[
            r"Programs\Opera GX\opera.exe",
            r"Opera GX\opera.exe",
            r"Programs\Opera GX\launcher.exe",
            r"Opera GX\launcher.exe",
        ],
    ),
];

fn known(id: &str) -> Option<&'static Known> {
    KNOWN.iter().find(|k| k.id == id)
}

impl Known {
    fn standard_exe(&self, roots: &Roots) -> Option<PathBuf> {
        self.exes
            .iter()
            .flat_map(|rel| {
                roots
                    .programs
                    .iter()
                    .chain([&roots.local])
                    .map(move |root| root.join(rel))
            })
            .find(|p| p.is_file())
    }

    fn browser(&self, exe: PathBuf, profiles: Vec<Profile>) -> Browser {
        Browser {
            id: self.id.into(),
            name: self.name.into(),
            family: self.family,
            exe,
            profiles: if profiles.is_empty() {
                vec![Profile::default()]
            } else {
                profiles
            },
            private: Some(self.private),
            args: String::new(),
        }
    }
}

/// The product name of a browser id we know, for naming one that has been
/// uninstalled. `None` for custom and registry-only entries.
pub fn known_name(id: &str) -> Option<&'static str> {
    known(id).map(|k| k.name)
}

/// Which known browser a program found in the registry is.
fn identify(exe: &Path, name: &str) -> Option<&'static Known> {
    let path = exe.to_string_lossy().to_lowercase();
    // The usual folder layout, wherever it was installed to.
    if let Some(k) = KNOWN.iter().find(|k| {
        k.exes
            .iter()
            .any(|e| path.ends_with(&format!(r"\{}", e.to_lowercase())))
    }) {
        return Some(k);
    }
    let name = name.to_lowercase();
    let has = |s: &str| name.contains(s) || path.contains(s);
    // Firefox and Opera go wherever the user said: their names tell them apart.
    let id = match path.rsplit('\\').next()? {
        "firefox.exe" if has("developer") => "firefox-dev",
        "firefox.exe" if has("nightly") => "firefox-nightly",
        "firefox.exe" => "firefox",
        "opera.exe" | "launcher.exe" if has("opera") && has("gx") => "opera-gx",
        "opera.exe" | "launcher.exe" if has("opera") => "opera",
        "vivaldi.exe" => "vivaldi",
        _ => return None,
    };
    known(id)
}

/// A browser some installer told Windows about.
struct Registered {
    key: String,
    name: String,
    exe: PathBuf,
}

/// Registered browsers, the user's own before the machine's, without us and
/// without Internet Explorer.
fn registered(roots: &Roots) -> Vec<Registered> {
    let mut out: Vec<Registered> = Vec::new();
    for hive in [Hive::User, Hive::Machine, Hive::Machine32] {
        for key in roots.registry.subkeys(hive, CLIENTS) {
            if !out.iter().any(|r| r.key.eq_ignore_ascii_case(&key))
                && let Some(r) = read_registered(roots, hive, &key)
            {
                out.push(r);
            }
        }
    }
    out
}

fn read_registered(roots: &Roots, hive: Hive, key: &str) -> Option<Registered> {
    let path = format!(r"{CLIENTS}\{key}");
    let command = roots
        .registry
        .string(hive, &format!(r"{path}\shell\open\command"), "")?;
    let exe = exe_of_command(&command)?;
    let file = exe.file_name()?.to_string_lossy().to_lowercase();
    if matches!(
        file.as_str(),
        "browser_picker.exe" | "browser_picker_settings.exe" | "iexplore.exe"
    ) || key.eq_ignore_ascii_case(crate::default_browser::APP_NAME)
        || !exe.is_file()
    {
        return None;
    }
    let name = roots
        .registry
        .string(hive, &format!(r"{path}\Capabilities"), "ApplicationName")
        // "@C:\x.dll,-123" points at a resource; the default value is plain.
        .filter(|n| !n.starts_with('@'))
        .or_else(|| roots.registry.string(hive, &path, ""))
        .filter(|n| !n.starts_with('@'))
        .unwrap_or_else(|| key.to_owned());
    Some(Registered {
        key: key.to_owned(),
        name,
        exe,
    })
}

/// Programs from "App Paths" that are known browsers.
fn app_paths(roots: &Roots) -> impl Iterator<Item = PathBuf> + '_ {
    let names = [
        "chrome.exe",
        "msedge.exe",
        "brave.exe",
        "vivaldi.exe",
        "firefox.exe",
        "opera.exe",
    ];
    names.into_iter().flat_map(move |name| {
        [Hive::User, Hive::Machine, Hive::Machine32]
            .into_iter()
            .filter_map(move |hive| {
                roots
                    .registry
                    .string(hive, &format!(r"{APP_PATHS}\{name}"), "")
            })
            .filter_map(|v| exe_of_command(&v))
            .filter(|p| p.is_file())
    })
}

/// A known browser's program: the usual places first (a file check each),
/// the registry only if it is somewhere else.
fn find_exe(k: &Known, roots: &Roots) -> Option<PathBuf> {
    k.standard_exe(roots)
        .or_else(|| app_paths(roots).find(|exe| identify(exe, "").is_some_and(|f| f.id == k.id)))
        .or_else(|| {
            registered(roots)
                .into_iter()
                .find(|r| identify(&r.exe, &r.name).is_some_and(|f| f.id == k.id))
                .map(|r| r.exe)
        })
}

// ── Everything there is ───────────────────────────────────────────────────

/// All browsers found, custom entries last.
#[derive(Clone, Debug, Default)]
pub struct Catalog {
    pub browsers: Vec<Browser>,
}

/// Looks for every browser. Reads the profile lists, so allow some
/// milliseconds; the rule path uses [`resolve`] instead.
pub fn discover(roots: &Roots, settings: &Settings) -> Catalog {
    let others = registered(roots);
    let from_apps: Vec<PathBuf> = app_paths(roots).collect();
    let mut browsers = Vec::new();
    let mut firefoxes = 0;
    for k in KNOWN {
        let exe = k
            .standard_exe(roots)
            .or_else(|| {
                from_apps
                    .iter()
                    .find(|e| identify(e, "").is_some_and(|f| f.id == k.id))
                    .cloned()
            })
            .or_else(|| {
                others
                    .iter()
                    .find(|r| identify(&r.exe, &r.name).is_some_and(|f| f.id == k.id))
                    .map(|r| r.exe.clone())
            });
        let Some(exe) = exe else { continue };
        let profiles = match k.family {
            Family::Chromium => chromium_profiles(&roots.local.join(k.data)),
            Family::Firefox => {
                // One profiles.ini serves every Firefox on the machine and
                // does not say in a readable way which uses which. The first
                // one found gets the profiles; the rest pick their own.
                firefoxes += 1;
                if firefoxes == 1 {
                    firefox_profiles(&roots.roaming)
                } else {
                    Vec::new()
                }
            }
            _ => Vec::new(),
        };
        browsers.push(k.browser(exe, profiles));
    }
    for r in others {
        let taken = |b: &Browser| same_path(&b.exe, &r.exe);
        if identify(&r.exe, &r.name).is_none() && !browsers.iter().any(taken) {
            browsers.push(plain(&r));
        }
    }
    browsers.extend(settings.custom_browsers.iter().filter_map(custom));
    Catalog { browsers }
}

fn same_path(a: &Path, b: &Path) -> bool {
    a.to_string_lossy()
        .eq_ignore_ascii_case(&b.to_string_lossy())
}

fn plain(r: &Registered) -> Browser {
    Browser {
        id: format!("{REGISTERED}{}", r.key),
        name: r.name.clone(),
        family: Family::Plain,
        exe: r.exe.clone(),
        profiles: vec![Profile::default()],
        private: None,
        args: String::new(),
    }
}

/// A custom entry; one whose program is gone is left out, like an
/// uninstalled browser.
fn custom(c: &CustomBrowser) -> Option<Browser> {
    let (name, exe) = (c.name.trim(), Path::new(c.exe.trim()));
    (!name.is_empty() && exe.is_file()).then(|| Browser {
        id: CUSTOM.into(),
        name: name.into(),
        family: Family::Custom,
        exe: exe.into(),
        profiles: vec![Profile {
            dir: Some(name.into()),
            ..Default::default()
        }],
        private: None,
        args: c.args.clone(),
    })
}

impl Catalog {
    /// Every profile of every browser, hidden or not, in discovery order.
    pub fn all(&self) -> Vec<Choice> {
        self.browsers
            .iter()
            .flat_map(|b| {
                b.profiles.iter().map(move |p| Choice {
                    target: Target {
                        browser: b.id.clone(),
                        dir: p.dir.clone(),
                        private: false,
                    },
                    browser_name: b.name.clone(),
                    profile_name: p.name.clone(),
                    email: p.email.clone(),
                    picture: p.picture.clone(),
                    exe: b.exe.clone(),
                    private: b.private,
                })
            })
            .collect()
    }

    /// What to offer: the user's order, without hidden entries.
    pub fn choices(&self, settings: &Settings) -> Vec<Choice> {
        let mut out: Vec<Choice> = self
            .all()
            .into_iter()
            .filter(|c| !is_hidden(&c.target, settings))
            .collect();
        sort(&mut out, settings);
        for c in &mut out {
            let private = Target {
                private: true,
                ..c.target.clone()
            };
            if settings.hidden.contains(&private.key())
                || settings
                    .hidden
                    .contains(&Target::private(&c.target.browser).key())
            {
                c.private = None;
            }
        }
        out
    }

    /// Finds the choice a target means, for its name and picture.
    pub fn choice(&self, target: &Target) -> Option<Choice> {
        let choices = self.all();
        let of = |c: &&Choice| c.target.browser == target.browser && c.target.dir == target.dir;
        choices
            .iter()
            .find(of)
            .or_else(|| {
                choices
                    .iter()
                    .find(|c| c.target.browser == target.browser && target.dir.is_none())
            })
            .cloned()
    }

    /// How to open a target from this catalog. For a rule prefer
    /// [`resolve`], which answers as the link handler would.
    pub fn opener(&self, target: &Target) -> Option<Opener> {
        self.browsers
            .iter()
            .filter(|b| b.id == target.browser)
            .find_map(|b| {
                let profile = match &target.dir {
                    Some(_) => b.profiles.iter().find(|p| p.dir == target.dir)?,
                    None => &Profile::default(),
                };
                opener(b, profile, target)
            })
    }
}

/// A name for what a target opens when it is not in the catalog any more:
/// the browser's, or the custom entry's own.
pub fn name_of(target: &Target) -> String {
    match (known(&target.browser), &target.dir) {
        (Some(k), _) => k.name.to_owned(),
        (None, Some(name)) if target.browser == CUSTOM => name.clone(),
        _ => target
            .browser
            .strip_prefix(REGISTERED)
            .unwrap_or(&target.browser)
            .to_owned(),
    }
}

/// Sorts choices the way the user arranged them.
pub fn sort(choices: &mut [Choice], settings: &Settings) {
    // Stable, so anything not arranged keeps its place after the rest.
    choices.sort_by_key(|c| {
        settings
            .order
            .iter()
            .position(|k| *k == c.target.key())
            .unwrap_or(usize::MAX)
    });
}

/// Whether the user hid this entry, by itself or with its whole browser.
pub fn is_hidden(target: &Target, settings: &Settings) -> bool {
    settings
        .hidden
        .iter()
        .any(|k| *k == target.browser || *k == target.key())
}

fn opener(b: &Browser, profile: &Profile, target: &Target) -> Option<Opener> {
    let private_flag = match (target.private, b.private) {
        (true, None) => return None,
        (true, Some(mode)) => Some(mode.flag),
        (false, _) => None,
    };
    Some(Opener {
        target: target.clone(),
        exe: b.exe.clone(),
        family: b.family,
        profile_path: profile.path.clone(),
        private_flag,
        custom_args: b.args.clone(),
    })
}

// ── One browser, for a rule ───────────────────────────────────────────────

/// Why a rule cannot be followed.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Missing {
    /// The browser (or custom entry's program) is not installed any more.
    Browser,
    /// The browser is there; the profile is not.
    Profile,
}

/// How to open what a rule names, touching only that browser. `settings` is
/// called only for a custom entry, so other rules never read that file.
pub fn resolve(
    target: &Target,
    roots: &Roots,
    settings: impl FnOnce() -> Settings,
) -> Result<Opener, Missing> {
    if target.browser == CUSTOM {
        let name = target.dir.as_deref().ok_or(Missing::Browser)?;
        let entries = settings().custom_browsers;
        let b = entries
            .iter()
            .filter(|c| c.name.trim() == name)
            .find_map(custom)
            .ok_or(Missing::Browser)?;
        return opener(&b, &b.profiles[0], target).ok_or(Missing::Profile);
    }
    let Some(k) = known(&target.browser) else {
        let key = target
            .browser
            .strip_prefix(REGISTERED)
            .ok_or(Missing::Browser)?;
        let r = [Hive::User, Hive::Machine, Hive::Machine32]
            .into_iter()
            .find_map(|hive| read_registered(roots, hive, key))
            .ok_or(Missing::Browser)?;
        if target.dir.is_some() {
            return Err(Missing::Profile);
        }
        return opener(&plain(&r), &Profile::default(), target).ok_or(Missing::Profile);
    };
    let exe = find_exe(k, roots).ok_or(Missing::Browser)?;
    let profile = match &target.dir {
        None => Profile::default(),
        Some(dir) => match k.family {
            // The folder is what counts, as it always was. Reading the
            // browser's own list as well would cost time on every click.
            Family::Chromium
                if plain_folder(dir) && roots.local.join(k.data).join(dir).is_dir() =>
            {
                Profile {
                    dir: Some(dir.clone()),
                    ..Default::default()
                }
            }
            Family::Firefox => firefox_profile(&roots.roaming, dir).ok_or(Missing::Profile)?,
            _ => return Err(Missing::Profile),
        },
    };
    opener(&k.browser(exe, Vec::new()), &profile, target).ok_or(Missing::Profile)
}

fn plain_folder(dir: &str) -> bool {
    !dir.is_empty() && dir != "." && dir != ".." && !dir.contains(['\\', '/', ':', '"'])
}

// ── Chromium profiles ─────────────────────────────────────────────────────

fn chromium_profiles(user_data: &Path) -> Vec<Profile> {
    let state: Option<Value> = std::fs::read(user_data.join("Local State"))
        .ok()
        .and_then(|b| serde_json::from_slice(&b).ok());
    let cache = state
        .as_ref()
        .and_then(|s| s.get("profile")?.get("info_cache")?.as_object())
        .filter(|c| !c.is_empty());

    let mut profiles: Vec<Profile> = match cache {
        Some(cache) => cache
            .iter()
            .filter(|(dir, _)| plain_folder(dir) && user_data.join(dir).is_dir())
            .map(|(dir, info)| chromium_profile(user_data, dir, info))
            .collect(),
        None => Vec::new(),
    };
    // No usable list: go by the folders, as Chromium names them.
    if profiles.is_empty()
        && let Ok(entries) = std::fs::read_dir(user_data)
    {
        profiles = entries
            .flatten()
            .filter_map(|e| e.file_name().into_string().ok())
            .filter(|n| (n == "Default" || n.starts_with("Profile ")) && user_data.join(n).is_dir())
            .map(|dir| chromium_profile(user_data, &dir, &Value::Null))
            .collect();
    }
    profiles.sort_by(|a, b| {
        natural(
            a.dir.as_deref().unwrap_or(""),
            b.dir.as_deref().unwrap_or(""),
        )
    });
    profiles
}

fn chromium_profile(user_data: &Path, dir: &str, info: &Value) -> Profile {
    let text = |key: &str| {
        info.get(key)
            .and_then(Value::as_str)
            .map(str::trim)
            .filter(|s| !s.is_empty())
    };
    let folder = user_data.join(dir);
    let picture = text("gaia_picture_file_name")
        .filter(|n| plain_folder(n))
        .into_iter()
        .chain([
            "Google Profile Picture.png",
            "Edge Profile Picture.png",
            "Google Profile.ico",
            "Edge Profile.ico",
        ])
        .map(|n| folder.join(n))
        .find(|p| p.is_file());
    Profile {
        dir: Some(dir.to_owned()),
        name: text("name").unwrap_or(dir).to_owned(),
        email: text("user_name").map(str::to_owned),
        picture,
        path: None,
    }
}

/// `Default` first, then numbers by value: `Profile 2` before `Profile 10`.
fn natural(a: &str, b: &str) -> Ordering {
    let split = |s: &str| {
        let digits = s.len() - s.trim_end_matches(|c: char| c.is_ascii_digit()).len();
        let (text, number) = s.split_at(s.len() - digits);
        (
            s != "Default",
            text.to_lowercase(),
            number.parse::<u64>().unwrap_or(0),
        )
    };
    split(a).cmp(&split(b)).then_with(|| a.cmp(b))
}

// ── Firefox profiles ──────────────────────────────────────────────────────

/// Profiles from `profiles.ini`. `dir` is the entry's `Path`, which stays the
/// same when the profile is renamed.
///
/// Since version 138 Firefox can also group several profiles behind one
/// entry here; those live in an SQLite file we do not read, so such a group
/// shows as one entry and opens the group's current profile.
fn firefox_profiles(roaming: &Path) -> Vec<Profile> {
    let base = roaming.join(r"Mozilla\Firefox");
    let Ok(bytes) = std::fs::read(base.join("profiles.ini")) else {
        return Vec::new();
    };
    let text = String::from_utf8_lossy(&bytes);
    let mut found: Vec<Profile> = Vec::new();
    let mut section = Vec::new();
    // One extra header flushes the last section.
    for line in text
        .trim_start_matches('\u{feff}')
        .lines()
        .map(str::trim)
        .chain(["[end]"])
    {
        if line.starts_with('[') {
            found.extend(firefox_entry(&base, &section));
            section.clear();
            if line.to_ascii_lowercase().starts_with("[profile") {
                section.push(("", ""));
            }
        } else if !section.is_empty()
            && let Some((key, value)) = line.split_once('=')
        {
            section.push((key.trim(), value.trim()));
        }
    }
    // Every install also gets a "default" profile that was never started.
    let used = |p: &Profile| {
        p.path
            .as_ref()
            .is_some_and(|d| d.join("prefs.js").is_file())
    };
    if found.iter().any(used) {
        found.retain(used);
    }
    found
}

fn firefox_entry(base: &Path, section: &[(&str, &str)]) -> Option<Profile> {
    let get = |name: &str| {
        section
            .iter()
            .find(|(k, _)| k.eq_ignore_ascii_case(name))
            .map(|(_, v)| *v)
            .filter(|v| !v.is_empty())
    };
    let dir = get("Path")?;
    let path = if get("IsRelative") == Some("0") {
        PathBuf::from(dir)
    } else {
        base.join(dir.replace('/', "\\"))
    };
    path.is_dir().then(|| Profile {
        dir: Some(dir.to_owned()),
        name: get("Name").unwrap_or(dir).to_owned(),
        path: Some(path),
        ..Default::default()
    })
}

fn firefox_profile(roaming: &Path, dir: &str) -> Option<Profile> {
    firefox_profiles(roaming)
        .into_iter()
        .find(|p| p.dir.as_deref() == Some(dir))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::registry::FakeRegistry;
    use crate::store::TestDir;

    fn roots(t: &TestDir, registry: FakeRegistry) -> Roots {
        Roots {
            programs: vec![t.0.join("pf"), t.0.join("pf86")],
            local: t.0.join("local"),
            roaming: t.0.join("roaming"),
            registry: Box::new(registry),
        }
    }

    fn none() -> Settings {
        Settings::default()
    }

    fn ids(c: &Catalog) -> Vec<&str> {
        c.browsers.iter().map(|b| b.id.as_str()).collect()
    }

    const CHROME: &str = r"pf\Google\Chrome\Application\chrome.exe";
    const LOCAL_STATE: &str = r#"{"profile":{"info_cache":{
        "Profile 10":{"name":"Ten"},
        "Profile 2":{"name":"Work","user_name":"me@work.example","gaia_picture_file_name":"Google Profile Picture.png"},
        "Default":{"name":"Home","user_name":""},
        "Profile 3":{"name":"Deleted"},
        "..":{"name":"Trick"}}}}"#;

    fn chrome(t: &TestDir) {
        t.file(CHROME, "");
        t.file(r"local\Google\Chrome\User Data\Local State", LOCAL_STATE);
        for d in [
            "Default",
            "Profile 2",
            "Profile 10",
            "Profile 7",
            "System Profile",
        ] {
            t.file(&format!(r"local\Google\Chrome\User Data\{d}\x"), "");
        }
        t.file(
            r"local\Google\Chrome\User Data\Profile 2\Google Profile Picture.png",
            "png",
        );
    }

    #[test]
    fn chromium_profiles_from_the_browsers_own_list() {
        let t = TestDir::new("chromium");
        chrome(&t);
        let c = discover(&roots(&t, FakeRegistry::default()), &none());
        assert_eq!(ids(&c), ["chrome"]);
        let p = &c.browsers[0].profiles;
        let got: Vec<_> = p
            .iter()
            .map(|p| {
                (
                    p.dir.as_deref().unwrap(),
                    p.name.as_str(),
                    p.email.as_deref(),
                )
            })
            .collect();
        assert_eq!(
            got,
            [
                ("Default", "Home", None),
                ("Profile 2", "Work", Some("me@work.example")),
                ("Profile 10", "Ten", None)
            ]
        );
        assert!(
            p[1].picture
                .as_ref()
                .unwrap()
                .ends_with("Google Profile Picture.png")
                && p[0].picture.is_none()
        );
        assert_eq!(c.all()[1].label(), "Chrome \u{2014} Work");
        assert_eq!(c.browsers[0].private, Some(INCOGNITO));
    }

    #[test]
    fn folders_are_enough_without_a_usable_list() {
        let t = TestDir::new("nolist");
        chrome(&t);
        for broken in ["not json", "{}", r#"{"profile":{"info_cache":{}}}"#] {
            t.file(r"local\Google\Chrome\User Data\Local State", broken);
            let c = discover(&roots(&t, FakeRegistry::default()), &none());
            let dirs: Vec<_> = c.browsers[0]
                .profiles
                .iter()
                .map(|p| p.dir.as_deref().unwrap())
                .collect();
            assert_eq!(
                dirs,
                ["Default", "Profile 2", "Profile 7", "Profile 10"],
                "{broken}"
            );
        }
    }

    #[test]
    fn a_browser_never_started_is_a_plain_entry() {
        let t = TestDir::new("neverrun");
        t.file(CHROME, "");
        let c = discover(&roots(&t, FakeRegistry::default()), &none());
        assert_eq!(c.all().len(), 1);
        assert_eq!(c.all()[0].label(), "Chrome");
        assert!(c.opener(&Target::browser("chrome")).is_some());
    }

    #[test]
    fn channels_per_user_installs_and_the_registry() {
        let t = TestDir::new("places");
        t.file(r"local\Google\Chrome SxS\Application\chrome.exe", "");
        t.file(r"local\Vivaldi\Application\vivaldi.exe", "");
        t.file(r"local\Programs\Opera GX\opera.exe", "");
        t.file(r"pf86\Microsoft\Edge Beta\Application\msedge.exe", "");
        let brave = t.file(
            r"elsewhere\BraveSoftware\Brave-Browser\Application\brave.exe",
            "",
        );
        let fox = t.file(r"elsewhere\My Fox\firefox.exe", "");
        let wolf = t.file(r"elsewhere\LibreWolf\librewolf.exe", "");
        let us = t.file(r"us\browser_picker.exe", "");
        let ie = t.file(r"ie\iexplore.exe", "");
        let cmd = |p: &Path| format!("\"{}\" \"%1\"", p.display());
        let key = |k: &str| format!(r"{CLIENTS}\{k}\shell\open\command");
        let reg = FakeRegistry::default()
            .with(
                Hive::Machine,
                &format!(r"{APP_PATHS}\brave.exe"),
                "",
                &brave.display().to_string(),
            )
            .with(
                Hive::Machine,
                &format!(r"{CLIENTS}\Firefox-308046B0AF4A39CB"),
                "",
                "Mozilla Firefox",
            )
            .with(
                Hive::Machine,
                &key("Firefox-308046B0AF4A39CB"),
                "",
                &cmd(&fox),
            )
            .with(
                Hive::User,
                &format!(r"{CLIENTS}\LibreWolf\Capabilities"),
                "ApplicationName",
                "LibreWolf Browser",
            )
            .with(Hive::User, &key("LibreWolf"), "", &cmd(&wolf))
            .with(Hive::Machine32, &key("LibreWolf"), "", &cmd(&wolf))
            .with(Hive::User, &key("BrowserPicker"), "", &cmd(&us))
            .with(Hive::User, &key("Other name"), "", &cmd(&us))
            .with(
                Hive::Machine,
                &key("IEXPLORE.EXE"),
                "",
                &ie.display().to_string(),
            )
            .with(Hive::Machine, &key("Gone"), "", r#""C:\no\such\gone.exe""#);
        let r = roots(&t, reg);
        let c = discover(&r, &none());
        assert_eq!(
            ids(&c),
            [
                "chrome-canary",
                "edge-beta",
                "brave",
                "vivaldi",
                "firefox",
                "opera-gx",
                "reg:LibreWolf"
            ]
        );
        assert_eq!(c.browsers[6].name, "LibreWolf Browser");
        assert!(c.browsers[6].private.is_none());
        // The one-browser path finds the same programs.
        for b in &c.browsers {
            let o = resolve(&Target::browser(&b.id), &r, || {
                panic!("settings not needed")
            })
            .unwrap();
            assert_eq!(o.exe, b.exe, "{}", b.id);
        }
        assert_eq!(
            resolve(&Target::browser("reg:BrowserPicker"), &r, none),
            Err(Missing::Browser)
        );
        assert_eq!(
            resolve(&Target::browser("reg:Gone"), &r, none),
            Err(Missing::Browser)
        );
        assert_eq!(
            resolve(&Target::private("reg:LibreWolf"), &r, none),
            Err(Missing::Profile)
        );
    }

    #[test]
    fn firefox_profiles_from_the_ini() {
        let t = TestDir::new("firefox");
        t.file(r"pf\Mozilla Firefox\firefox.exe", "");
        t.file(r"pf\Firefox Nightly\firefox.exe", "");
        let elsewhere = t.file(r"ffx\prefs.js", "");
        t.file(
            r"roaming\Mozilla\Firefox\Profiles\abc.default-release\prefs.js",
            "",
        );
        t.file(
            r"roaming\Mozilla\Firefox\Profiles\xyz.default\times.json",
            "",
        );
        t.file(
            r"roaming\Mozilla\Firefox\profiles.ini",
            format!(
                "\u{feff}[Install308046B0AF4A39CB]\r\nDefault=Profiles/abc.default-release\r\nLocked=1\r\n\r\n\
                 [Profile1]\r\nName=default\r\nIsRelative=1\r\nPath=Profiles/xyz.default\r\nDefault=1\r\n\r\n\
                 [Profile0]\r\nName=default-release\r\nIsRelative=1\r\nPath=Profiles/abc.default-release\r\n\r\n\
                 [Profile2]\r\nName=Work\r\nIsRelative=0\r\nPath={}\r\n\r\n\
                 [Profile3]\r\nName=Gone\r\nIsRelative=1\r\nPath=Profiles/gone\r\n[General]\r\nVersion=2\r\n",
                elsewhere.parent().unwrap().display()
            ),
        );
        let r = roots(&t, FakeRegistry::default());
        let c = discover(&r, &none());
        assert_eq!(ids(&c), ["firefox", "firefox-nightly"]);
        let names: Vec<_> = c.browsers[0]
            .profiles
            .iter()
            .map(|p| p.name.as_str())
            .collect();
        assert_eq!(names, ["default-release", "Work"]);
        assert_eq!(c.browsers[1].profiles, [Profile::default()]);
        let o = resolve(
            &Target::profile("firefox", "Profiles/abc.default-release"),
            &r,
            none,
        )
        .unwrap();
        assert!(
            o.profile_path
                .unwrap()
                .ends_with(r"Profiles\abc.default-release")
        );
        assert_eq!(
            resolve(&Target::profile("firefox", "Profiles/gone"), &r, none),
            Err(Missing::Profile)
        );
    }

    #[test]
    fn old_rules_still_resolve() {
        let t = TestDir::new("oldrules");
        chrome(&t);
        let exe = t.file(r"apps\tool.exe", "");
        let r = roots(&t, FakeRegistry::default());
        let settings = || Settings {
            custom_browsers: vec![
                CustomBrowser {
                    name: " Debug ".into(),
                    exe: exe.display().to_string(),
                    args: "--x \"a b\"".into(),
                },
                CustomBrowser {
                    name: "Gone".into(),
                    exe: r"C:\no\such.exe".into(),
                    args: String::new(),
                },
            ],
            ..Default::default()
        };
        let o = resolve(&Target::profile("chrome", "Profile 2"), &r, none).unwrap();
        assert_eq!((o.family, o.private_flag), (Family::Chromium, None));
        let o = resolve(&Target::private("chrome"), &r, none).unwrap();
        assert_eq!(o.private_flag, Some("--incognito"));
        // A folder the browser no longer lists still opens, as before.
        assert!(resolve(&Target::profile("chrome", "Profile 7"), &r, none).is_ok());
        let o = resolve(&Target::profile("custom", "Debug"), &r, settings).unwrap();
        assert_eq!(
            (o.family, o.custom_args.as_str()),
            (Family::Custom, "--x \"a b\"")
        );
        assert_eq!(
            resolve(&Target::profile("chrome", "Profile 9"), &r, none),
            Err(Missing::Profile)
        );
        assert_eq!(
            resolve(&Target::profile("chrome", r"..\User Data"), &r, none),
            Err(Missing::Profile)
        );
        assert_eq!(
            resolve(&Target::profile("edge", "Default"), &r, none),
            Err(Missing::Browser)
        );
        assert_eq!(
            resolve(&Target::profile("custom", "Gone"), &r, settings),
            Err(Missing::Browser)
        );
        assert_eq!(
            resolve(&Target::profile("custom", "debug"), &r, settings),
            Err(Missing::Browser)
        );
        assert_eq!(
            resolve(&Target::browser("who"), &r, none),
            Err(Missing::Browser)
        );
        let c = discover(&r, &settings());
        assert_eq!(c.all().last().unwrap().label(), "Debug");
    }

    #[test]
    fn hiding_and_ordering() {
        let t = TestDir::new("order");
        chrome(&t);
        t.file(r"pf\Microsoft\Edge\Application\msedge.exe", "");
        let c = discover(&roots(&t, FakeRegistry::default()), &none());
        let keys = |s: &Settings| {
            c.choices(s)
                .iter()
                .map(|c| c.target.key())
                .collect::<Vec<_>>()
        };
        let list = |v: &[&str]| v.iter().map(|s| s.to_string()).collect::<Vec<_>>();
        assert_eq!(
            keys(&none()),
            [
                "chrome/Default",
                "chrome/Profile 2",
                "chrome/Profile 10",
                "edge"
            ]
        );
        let s = Settings {
            order: list(&["edge", "gone", "chrome/Profile 10"]),
            hidden: list(&["chrome/Default", "edge|private"]),
            ..none()
        };
        assert_eq!(keys(&s), ["edge", "chrome/Profile 10", "chrome/Profile 2"]);
        assert!(c.choices(&s)[0].private.is_none() && c.choices(&s)[1].private.is_some());
        assert_eq!(
            keys(&Settings {
                hidden: list(&["chrome"]),
                ..none()
            }),
            ["edge"]
        );
        // Hidden entries still open when a rule names them.
        assert!(c.opener(&Target::profile("chrome", "Default")).is_some());
    }
}
