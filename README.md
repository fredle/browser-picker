# Browser Picker

Click a link, choose which Chrome or Edge profile opens it. Save a rule and that
site skips the picker from then on.

Two programs in one folder: `browser_picker.exe` (about 0.6 MB), which Windows
starts for every link, and `browser_picker_settings.exe`, the settings app. No
background process and no runtime dependency. A link with a rule opens its
browser and never shows a window.

Rules are stored in `%APPDATA%\Highbough\BrowserPicker\rules.json` (versions
before 0.2 used `%LOCALAPPDATA%\BrowserPicker`; they are copied over once).
Installed builds update themselves from dl.highbough.org (Velopack) - see
*Distribution* below. How the code fits together: [docs/ARCHITECTURE.md](docs/ARCHITECTURE.md).

## Usage

```
browser_picker.exe <URL>          pick a profile for this link
browser_picker.exe --manage       opens the settings app (also the default with no args)
browser_picker.exe --install      register with Windows (dev/manual use - an installed
browser_picker.exe --uninstall    build registers itself via Velopack's own hooks)
browser_picker.exe --register     silent --install
browser_picker.exe --unregister   silent --uninstall
```

In the picker: `1`–`9` pick a profile and `Esc` cancels. The settings app has
three tabs: *Rules* (paste a link or type a site; the first matching rule wins;
test a link), *Browsers* (show, hide and order what the picker offers; add your
own programs) and *General*.

**Hold `Shift` while clicking a link** to ignore your saved rules and get the
picker anyway. Keep it held until the window appears (~250 ms): the modifier is
sampled with `GetAsyncKeyState` when the process starts, because the click was
handled by another application and its modifier state never reaches us. The key
is `bypass::KEY_NAME` / `bypass::held()` in `crates/core/src/bypass.rs` if you want a
different one.

**Protected links (SafeLinks, Proofpoint, Mimecast, ...):** when a link carries
its real destination, that is what rules are matched on, without any network
request. The original link is always the one opened, so the mail filter still
checks it. For links that hide the destination, a checkbox in the settings
(off by default) asks the filter's server, which registers as a click.

**Editing a rule:** *Edit* changes it on its row, **in place**: rules match
first to last, so an edit keeps its priority.

Diagnostics (GUI subsystem, so redirect stdout to see them):

```
browser_picker.exe --status > out.txt         what Windows thinks the default browser is
browser_picker.exe --check <URL> > out.txt    which rule matches, and every discovered profile
```

## Default browser detection

Read from `HKCU\...\Shell\Associations\UrlAssociations\{http,https}\UserChoiceLatest\ProgId`
(Windows 11 2025+; the legacy `UserChoice` key can stay stale, so it is only the
fallback). Until Browser Picker holds both, the settings app opens on a setup
page with one button for Windows' default apps page, and looks once a second
until it is done. Windows allows no programmatic way to set the default, so the
last step is always the user's.

## Build

Needs the MSVC Rust toolchain and a Windows SDK (for `rc.exe`, which embeds the
icon - the build degrades to no icon with a warning rather than failing).

```
cargo build --release        # both programs, in target/release
cargo test                   # never touches your rules, browsers or registration
node i18n/gen.mjs            # after changing i18n/popup or i18n/settings
```

Running a development build by hand uses your real rules and browsers unless
the variables in docs/ARCHITECTURE.md ("Data files") are set.

Debug builds accept `BP_FORCE_STATUS=default|partial|notdefault|notregistered`
to exercise the setup-guide states without touching the registry. It is compiled
out of release builds entirely.

## Distribution

Releases are built, signed (Azure Trusted Signing) and published automatically
by `.github/workflows/release.yml` on any `v*` tag, using
[Velopack](https://velopack.io) (`vpk pack` / `vpk upload github`): a per-user
install (no admin) with its own `Setup.exe`, Start Menu shortcut, and
uninstall entry. Both programs are packed; `browser_picker.exe` is the main one.

Velopack also gives installed builds self-update. `browser_picker.exe` answers
Velopack's install/update/uninstall hooks itself (`crates/picker/src/route.rs`)
to keep the Windows browser registration right; the settings app checks the
feed and offers an *Update & restart* button (`crates/settings/src/updates.rs`);
`browser_picker_settings.exe --check-updates` only notes a newer version.
A `cargo build` binary has no installed app for it to find, so the check just
finds nothing.

**Migration note:** existing installs from before Velopack (Inno Setup,
tagged v0.1.4 and earlier) won't self-update into the new layout - those
users need to grab the new installer once by hand.

**Still to do:** a winget manifest — near-free now that releases are signed.
