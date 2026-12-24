# Browser Picker 0.2: how it is put together

Two programs and a library, in one Cargo workspace. Both programs install into the same folder.

| Crate | Output | What it is |
|---|---|---|
| `crates/core` | library | All logic, no UI: links, rules, browsers, storage, launching, registration. Only `serde`, `serde_json`, `windows`. |
| `crates/picker` | `browser_picker.exe` | What Windows starts for every link, and Velopack's main exe. Opens by rule and exits, or shows the native popup. No egui, wgpu, velopack or HTTP crate here: every import is paid for on every click. |
| `crates/settings` | `browser_picker_settings.exe` | Rules, setup guide, custom browsers, updates (egui + velopack). |

Both link the C runtime statically (`.cargo/config.toml`). The picker loads `winhttp`, `shell32`, `advapi32` and other
rarely used DLLs only on first use (`crates/picker/build.rs`); add any DLL the rule path does not need to that list.

## What happens to a link

`picker/main.rs::open`: sample Shift, `Store::open`, `decide::open_or_ask`.

1. `Link::parse` accepts http(s) only; nothing else can reach a browser, because `launch` takes a `Link`.
2. If the link is wrapped and carries its destination, it is decoded offline (always on; `google.` only with one of
   the fixed list of Google's own endings in `wrapped.rs`). Rules are tried on the
   destination first, then on the link as clicked. **The clicked link is always what is launched.**
3. First matching rule wins. `browsers::resolve` probes only the browser that rule names.
4. Otherwise a `decide::Request { link, why }` goes to the popup. `why` is `NoRule`, `Bypassed` (Shift),
   `TargetMissing` (the rule's browser or profile is gone) or `LaunchFailed`: tell the user about the last two.
5. If the popup cannot be shown, `decide::open_anywhere` opens the link in the first browser that works.

## The network resolver

Off unless the user turns it on (`core::resolver`). It asks only hosts on the filter list in `wrapped.rs`, and connects to
the host `Link::parse` checked, never a second reading of the text. Its own request is always https, also for a plain-http
wrapper link; the link the user opens stays exactly as clicked. It follows redirects by hand and stops as soon as one
leaves the list.

## Data files

`%APPDATA%\Highbough\BrowserPicker` (roaming, and outside the Velopack folder, which an uninstall deletes):

| File | Holds | Written by |
|---|---|---|
| `rules.json` | array of `{pattern, type, browser, dir, private}` | user actions |
| `settings.json` | `unwrap_wrapped_links`, `custom_browsers`, `hidden`, `order` | user actions |
| `state.json` | `rate`, `last_used`, `update_available`, `update_checked` | often, by itself |
| `*.bad` | copy of a file that was damaged | automatic |

First use copies the old files from `%LOCALAPPDATA%\BrowserPicker` and leaves them there. `state.json` is written last and
marks that as done. Unknown fields are preserved.

Overrides for tests and development. **Set all of them**, or a run uses real rules, real browsers or the real registration:

| Variable | Effect |
|---|---|
| `BROWSER_PICKER_DATA` | data folder (also turns migration off) |
| `BROWSER_PICKER_LEGACY_DATA` | folder to migrate from |
| `BROWSER_PICKER_REG` | subkey of HKCU used instead of the whole registry, e.g. `Software\Highbough\Test` (delete it afterwards) |
| `BROWSER_PICKER_LANG` | language, e.g. `de`, `zh-Hant` |
| `LOCALAPPDATA`, `APPDATA`, `ProgramFiles`, `ProgramFiles(x86)`, `ProgramW6432` | where browsers and profiles are looked for |

## Core API

```rust
let store = Store::open();                        // cheap; migrates once
let Loaded { value, issue } = store.rules();      // also .settings(), .state(); issue: tell the user
store.update_settings(|s| s.hidden.push(key))?;   // lock, fresh read, your change, atomic write
store.add_rule(rule)?;                            // -> (rules, Added { replaced })
store.update_rule(&old_key, rule)?;               // in place, keeps priority
store.remove_rule(&key)?;                         // -> (rules, Option<(index, rule)>), for Undo:
store.restore_rule(index, rule)?;
store.move_rule(&key, new_index)?;
```

There is no "save": never keep a list and write it back. Change it through `update_*` and show what comes back.

- **`rules`**: `Rule::new(Kind::Site, "github.com", target)`, `RuleKey`, `Target { browser, dir, private }`.
  Kinds: `Site` (host or any subdomain, for all new rules), `Domain` (glob on host), `Pattern` (glob on the link), `Url`.
  `infer(text)` suggests a rule from anything pasted, with `problem` and narrower `alternatives`; `validate(kind, pattern)`
  for the edit form; `explain(url, rules)` names the winner, why, and later rules that also match;
  `for_site(host, rules)` finds what "always use" set.
- **`browsers`**: `discover(&Roots::system(), &settings)` gives a `Catalog`. `catalog.choices(&settings)` is what to offer
  (user's order, hidden removed); `catalog.all()` is everything, for the settings lists. A `Choice` has `target`,
  `browser_name`, `profile_name`, `email`, `picture` (PNG or ICO), `exe` (for its icon) and `private`. Private mode is an
  action on a choice: open `Target { private: true, ..choice.target }`. `catalog.opener(&target)` then `launch::launch`.
  For a rule use `browsers::resolve(&target, &roots, || settings)`, which answers exactly as the link handler will.
- Keys for `hidden` and `order` come from `Target::key()`: `chrome/Profile 1`, `firefox`, `edge|private`. A browser's id
  alone in `hidden` hides all of it. Rules still open hidden entries.
- **`launch`**: `launch(&opener, &link) -> Result<(), LaunchError>`, `open_settings(&["--rule", url])`.
- **`default_browser`**: `status()`, `current_default_name()`, `missing_schemes()`, `open_default_apps_settings()`.
  **`registration::register()`** always registers `browser_picker.exe`, from either program.
- **`lang`**: `Lang::system()`, `fill("{x}", ..)`, `runs("**bold**")`.

## The popup

`crates/picker/src/popup/`, entered through `popup::run(&request, &store, &roots) -> Result<(), NotShown>`. It returns when
the window has closed; `Err(NotShown)` only if no window ever appeared (the caller then opens the link elsewhere). A plain
Win32 window that draws itself with GDI: no toolkit, no GPU.

| File | Holds | Needs a window |
|---|---|---|
| `address.rs` | the host, its owner's part, and tricks made harmless | no |
| `keys.rs` | which key was meant: digits by position, held keys ignored | no |
| `model.rs` | everything shown, and what a key or click does (`Action`) | no |
| `layout.rs` | where it goes, from measured text; also the window's place | no |
| `theme.rs`, `paint.rs` | Windows' colours and text size; drawing into a bitmap | no |
| `pictures.rs` | photos and icons (WIC), on a thread after the first paint | no |
| `uia.rs` | UI Automation: a snapshot for screen readers | reads one |
| `window.rs` | messages, focus, launching, the queue | is it |

- To add something on screen: an `Id` and its behaviour in `model.rs`, its place in `layout.rs`, its name in `uia.rs`. The tests
  then check it for overlaps in all languages, scalings and text sizes.
- `App` is never borrowed while calling anything that can send the window a message (`SetWindowPos`, `ShowWindow`, ...).
- The link is launched first; `last_used`, the rule and the rating count are saved after. A rule is saved only if the launch worked.
- Links are opened through `Shell::launch` only: Windows can hand our window messages from inside `CreateProcess`, and it must not
  close or act until the result is known. `core::launch` also stops Windows' own message about a damaged program, which would
  block us, with the *thread* error mode; the browser would inherit the process one.
- Losing the front closes the popup, except after a launch that failed (Windows shows a message of its own), in its first 500 ms, for 4 s after a browser start when more links wait, and
  while the settings app it started is open.
- Keys held from before the popup only repeat, and are ignored. After a program that hangs had the keyboard, Windows can call a
  new press a repeat, and `GetAsyncKeyState` is wrong too; a "repeat" first heard after the repeat delay counts as a press.
- Once a day, after the popup has closed, it notes `update_checked` in `state.json` and starts the settings app hidden with
  `--check-updates`, which must only look, write `update_available`, and end.
- Looking at it: `BP_SAMPLES=<folder> cargo test -p browser_picker samples -- --ignored` draws every language, high contrast and
  200 % text without a window. Debug builds take `BP_FAKE_ANSWER=2000|https://a.test/` for the mail filter's answer. Light or
  dark comes from the (stand-in) registry.
**One popup at a time.** `main` calls `handoff::claim` before `run`, so `run` is only reached by the process that owns the
popup. A second click hands its link over instead. The window must therefore:

- register its class as `handoff::CLASS_NAME`, and be a top-level window (not message-only);
- answer `WM_COPYDATA` with `handoff::receive(lparam)`: `Some(link)` means take it and return 1, `None` means return 0.
  Only checked http(s) links come out. Add the link to a queue; the sender has already tried the rules.
- answer quickly. After 1.5 s the sender gives up and shows its own window.

If the window closes between two clicks, the next process becomes the popup.

## The settings app

Arguments: none, `--first-run` (straight after install), `--rule <url>` (the Rules tab with this typed in),
`--check-updates` (no window: note a newer version in `state.json` or clear it, then exit; never installs).

| Path in `crates/settings/src` | What it holds |
|---|---|
| `model/` | Data loaded from disk, every change to it, and rules in words. No drawing; tested. |
| `ui/` | One file per page (`setup`, `rules`, `browsers`, `general`), shared widgets, and `tests.rs` (egui_kittest). |
| `system.rs` | Everything that reaches outside the data: registration, other programs, the file dialog, updates. Faked in tests. |
| `instance.rs` | One window: a second start hands over its `--rule` and ends. Named after the data folder. |
| `updates.rs` | The only place updates are applied. `VelopackApp` runs with auto-apply off. |
| `trust.rs` | Refuses a downloaded package that is not signed by us. |
| `feed.rs` | Velopack's `UpdateSource`: fetches `releases.<channel>.json` and packages. |

- Nothing is read while drawing. `Data` loads once, again when the window gets focus, and after each change.
  The window redraws only on input; the setup page also looks once a second until the default is set.
- Setup shows on `--first-run`, or whenever not the default browser (not with `--rule`).
- A custom browser renamed here takes its rules, its place and its visibility with it.
- **The update check sends no identifier.** Never use velopack's `HttpSource`: it adds the version, app id and a random
  per-install `stagingId` as a query. `feed.rs` asks for the file alone (https only, `User-Agent: Browser Picker`);
  velopack still checks the hashes. So staged roll-outs are not available. It needs velopack's `public-utils` feature,
  only to name the trait's types.
- After an update Velopack restarts `browser_picker.exe` with no arguments, which opens the settings app again.
- wgpu is limited to DX12 (AMD's OpenGL driver crashed at start) and the low-power adapter; accesskit is on.
- `BROWSER_PICKER_THEME=dark|light` overrides Windows' theme, for test runs.

## An update must be signed by us

The hashes in the feed come from the same bucket as the packages, so `updates::install` checks the package itself after
velopack has downloaded it and before anything from it is used (`trust::check`):

- Every program in it (by name or by content) is extracted to a private temp folder and must pass `WinVerifyTrust`, have
  a timestamp, and be signed with our publisher EKU (`1.3.6.1.4.1.311.97.228...`) by the organisation `FBL Consulting Ltd`.
  Trusted Signing changes certificates every few days: never pin a thumbprint. **A new identity validation in Azure would
  change that EKU**: ship a release that accepts both before signing with the new one.
- Id `BrowserPicker`, the offered version, newer than the running one, both programs present and carrying that version in
  their resources (the manifest is not signed).
- No entry that writes outside the app folder or redirects what it loads (`..`, symlinks, `.local`, `.manifest`).
- Revocation is checked; if it cannot be asked, the file is judged without it, so being offline never blocks a good update.
- The package stays open, unwritable, until the updater has been started. A refused one is deleted, and nothing else changes.
- Velopack's downloader copies the package's `Squirrel.exe` over `Update.exe`, so it is given a stand-in path; the checked
  one is copied into place. Deltas are not used: the patcher would read downloads nobody has checked.

Never turn auto-apply on, in either program: it would apply a waiting package without any of this.

## Velopack

`browser_picker.exe` answers the hooks itself (`route.rs`, checked against velopack 1.2.0 `app.rs`):
`--veloapp-install`, `--veloapp-updated` (register, move the data), `--veloapp-obsolete` (nothing), `--veloapp-uninstall`
(unregister; the user's data stays), each followed by a version. `VELOPACK_FIRSTRUN` in the environment opens the settings app
with `--first-run`.

## Text

`i18n/popup/<lang>.json` and `i18n/settings/<lang>.json`; run `node i18n/gen.mjs` after a change. A missing translation is
English with a warning; `--strict` (used by the release) makes it an error. Use `i18n::t().key` in either program.

## Not handled

Firefox's new profile groups (one entry per group: they live in SQLite), Opera's own profiles, browsers installed as Store
packages that do not register under `StartMenuInternet`, and which Firefox profile belongs to which of several installs.

A custom browser may be a batch file. The link reaches it quoted and escaped, but a batch file that strips the quotes
(`%~1` instead of `%1`) lets cmd.exe run whatever follows an `&` in a link. The settings app should say so when a `.bat` or
`.cmd` is added.
