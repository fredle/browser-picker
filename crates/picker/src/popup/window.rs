//! The popup's window: messages in, [`Model`] in the middle, pixels and
//! started browsers out.
//!
//! Windows may call back into the window procedure from inside almost any
//! call that concerns a window. So [`App`] is only borrowed while nothing
//! like that is called: methods of [`Shell`] first change the app, let go of
//! it, and then act.

use super::NotShown;
use super::keys::{Keyboard, Press};
use super::layout::{Font, Layout, Line, Rect, Scale, Tone, keep_inside, layout, place, wrap};
use super::model::{Action, Id, Model};
use super::paint::{Canvas, Face, Fonts, View, draw, draw_tip};
use super::pictures::{self, Sizes, Wanted};
use super::theme::{Palette, text_scale};
use super::uia::{self, Snapshot, Uia};
use crate::i18n::t;
use browser_picker_core::browsers::{self, Catalog, Roots};
use browser_picker_core::decide::{Ask, Decision, Request, decide_with};
use browser_picker_core::lang::fill;
use browser_picker_core::launch::{self, LaunchError};
use browser_picker_core::link::Link;
use browser_picker_core::resolver::{Progress, Resolver};
use browser_picker_core::rules::{Rule, Target};
use browser_picker_core::settings::Settings;
use browser_picker_core::state::State;
use browser_picker_core::store::Store;
use browser_picker_core::{default_browser, handoff};
use std::cell::{Cell, RefCell};
use std::collections::VecDeque;
use std::sync::mpsc::{Receiver, channel};
use std::time::{Duration, Instant};
use windows::Win32::Foundation::*;
use windows::Win32::Graphics::Dwm::*;
use windows::Win32::Graphics::Gdi::*;
use windows::Win32::System::DataExchange::{
    CloseClipboard, EmptyClipboard, OpenClipboard, SetClipboardData,
};
use windows::Win32::System::LibraryLoader::GetModuleHandleW;
use windows::Win32::System::Memory::{GMEM_MOVEABLE, GlobalAlloc, GlobalLock, GlobalUnlock};
use windows::Win32::System::SystemInformation::GetTickCount;
use windows::Win32::System::Threading::{AttachThreadInput, GetCurrentThreadId};
use windows::Win32::UI::Accessibility::UiaRootObjectId;
use windows::Win32::UI::HiDpi::{
    DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2, GetDpiForWindow, SetProcessDpiAwarenessContext,
};
use windows::Win32::UI::Input::Ime::ImmDisableIME;
use windows::Win32::UI::Input::KeyboardAndMouse::*;
use windows::Win32::UI::WindowsAndMessaging::*;
use windows::core::{BOOL, HSTRING, PCWSTR, w};

const CATALOG: u32 = WM_APP + 1;
const FACES: u32 = WM_APP + 2;
/// The mail filter's server answered; `wparam` says for which link.
const RESOLVED: u32 = WM_APP + 3;
const ASSIST: u32 = WM_APP + 4;
const QUEUED: u32 = WM_APP + 5;
const CLOSE_ALL: u32 = WM_APP + 6;
const ANNOUNCE: u32 = WM_APP + 7;

/// Named in a part of the Windows bindings we need for nothing else.
const WM_MOUSELEAVE: u32 = 0x02a3;

const TIMER_TIP: usize = 1;
const TIMER_COPIED: usize = 2;
const TIMER_RESOLVE: usize = 3;
const TIMER_FOCUS: usize = 4;

/// Losing the keyboard this soon after appearing is not the user clicking
/// away, but another window still busy with the click that opened the link.
const SETTLE: Duration = Duration::from_millis(500);
/// A browser that was just started takes the front while it opens; the popup
/// is still needed if more links wait.
const SETTLE_AFTER_BROWSER: Duration = Duration::from_millis(4000);
/// How long to wait for the list of browsers before showing without it.
const PATIENCE: Duration = Duration::from_millis(60);

/// What the disk knows about browsers and preferences.
struct Found {
    settings: Settings,
    catalog: Catalog,
    state: State,
    is_default: bool,
}

fn look(store: &Store, roots: &Roots) -> Found {
    let settings = store.settings().value;
    Found {
        catalog: browsers::discover(roots, &settings),
        state: store.state().value,
        is_default: default_browser::status().is_ok(),
        settings,
    }
}

struct App {
    model: Model,
    layout: Layout,
    fonts: Fonts,
    palette: Palette,
    scale: Scale,
    work: Rect,
    /// Where the pointer was; the window's place follows from it until the
    /// window has been seen.
    pointer: (i32, i32),
    at: (i32, i32),
    shown: bool,

    scroll: i32,
    /// Grip of the scroll bar: pointer and scroll position when taken.
    grip: Option<(i32, i32)>,
    wheel: i32,
    hover: Option<Id>,
    pressed: Option<Id>,
    keyboard: Keyboard,
    /// When the keyboard became ours, on the clock of `GetMessageTime`.
    keyboard_since: u32,
    /// A second click of a double click must not choose for the next link.
    deaf_until: Instant,

    faces: Vec<Face>,
    face_feed: Option<Receiver<(usize, Face)>>,
    found: Option<Receiver<Found>>,
    settings: Settings,
    last_used: Option<Target>,

    queue: VecDeque<Link>,
    last_arrival: (Instant, String),
    resolver: Option<Resolver>,
    /// Counts links, so that a late answer is not taken for the wrong one.
    serial: usize,
    /// Rules made here: links that waited may follow them.
    made: Vec<Rule>,
    counted: bool,

    closing: bool,
    /// This link could not be opened. Windows may put a message of its own in
    /// front, so losing the front is no longer a wish to cancel.
    failed: bool,
    /// A browser is being started. Windows can show a message about a broken one
    /// from inside that call and pass us messages meanwhile: nothing may close
    /// the popup or start another before we know how it went.
    launching: bool,
    active: bool,
    /// Losing the front does not close the window before this.
    settle: Instant,
    took_back: bool,
    /// The settings app is open in front of us.
    aside: bool,
    outline: bool,
    uia: Option<Uia>,
}

struct Shell<'a> {
    hwnd: Cell<HWND>,
    tip: Cell<HWND>,
    store: &'a Store,
    roots: &'a Roots,
    app: RefCell<App>,
}

/// Creates and runs the window until it closes.
pub fn show(request: &Request, store: &Store, roots: &Roots) -> Result<(), NotShown> {
    unsafe {
        let _ = SetProcessDpiAwarenessContext(DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2);
        // Keys choose things here; an input method must not take them.
        let _ = ImmDisableIME(0);
    }
    std::thread::scope(|scope| {
        let (tell, found) = channel();
        let window = std::sync::Arc::new(std::sync::Mutex::new(0isize));
        let to = window.clone();
        scope.spawn(move || {
            let _ = tell.send(look(store, roots));
            // Zero until there is a window, which then looks for itself.
            let hwnd = *to.lock().unwrap_or_else(|e| e.into_inner());
            if hwnd != 0 {
                post(HWND(hwnd as _), CATALOG, 0);
            }
        });
        let shell = Shell::new(request, store, roots, found);
        let hwnd = shell.create()?;
        *window.lock().unwrap_or_else(|e| e.into_inner()) = hwnd.0 as isize;
        shell.appear();
        unsafe {
            let mut msg = MSG::default();
            while GetMessageW(&mut msg, None, 0, 0).0 > 0 {
                DispatchMessageW(&msg);
            }
        }
        Ok(())
    })
}

fn post(hwnd: HWND, msg: u32, w: usize) {
    unsafe {
        let _ = PostMessageW(Some(hwnd), msg, WPARAM(w), LPARAM(0));
    }
}

impl<'a> Shell<'a> {
    fn new(
        request: &Request,
        store: &'a Store,
        roots: &'a Roots,
        found: Receiver<Found>,
    ) -> Shell<'a> {
        let model = Model::new(
            t(),
            request.link.clone(),
            request.why.clone(),
            store.rules().value,
        );
        let mut p = POINT::default();
        let work = unsafe {
            let _ = GetCursorPos(&mut p);
            work_area(MonitorFromPoint(p, MONITOR_DEFAULTTONEAREST))
        };
        let scale = Scale {
            dpi: 96,
            text: text_scale(),
        };
        let now = Instant::now();
        let fonts = Fonts::new(scale);
        let layout = layout(&model, &fonts, scale, (work.w, work.h));
        Shell {
            hwnd: Cell::new(HWND::default()),
            tip: Cell::new(HWND::default()),
            store,
            roots,
            app: RefCell::new(App {
                layout,
                model,
                fonts,
                palette: Palette::system(),
                scale,
                work,
                pointer: (p.x, p.y),
                at: (0, 0),
                shown: false,
                scroll: 0,
                grip: None,
                wheel: 0,
                hover: None,
                pressed: None,
                keyboard: Keyboard::default(),
                keyboard_since: 0,
                deaf_until: now,
                faces: Vec::new(),
                face_feed: None,
                found: Some(found),
                settings: Settings::default(),
                last_used: None,
                queue: VecDeque::new(),
                last_arrival: (now, request.link.url().to_owned()),
                resolver: None,
                serial: 0,
                made: Vec::new(),
                counted: false,
                closing: false,
                launching: false,
                failed: matches!(request.why, Ask::LaunchFailed { .. }),
                active: false,
                settle: now,
                took_back: false,
                aside: false,
                outline: false,
                uia: None,
            }),
        }
    }

    fn create(&self) -> Result<HWND, NotShown> {
        let class = HSTRING::from(handoff::CLASS_NAME);
        let (title, at) = {
            let app = self.app.borrow();
            // Where the pointer is, so that the window has that monitor's DPI.
            (
                app.model.title(),
                (app.pointer.0.max(app.work.x), app.pointer.1.max(app.work.y)),
            )
        };
        let hwnd = unsafe {
            let instance: HINSTANCE = GetModuleHandleW(None).map_err(|_| NotShown)?.into();
            let icon = LoadIconW(Some(instance), PCWSTR(1 as _)).unwrap_or_default();
            RegisterClassW(&WNDCLASSW {
                style: CS_DROPSHADOW,
                lpfnWndProc: Some(procedure),
                hInstance: instance,
                hIcon: icon,
                hCursor: LoadCursorW(None, IDC_ARROW).unwrap_or_default(),
                lpszClassName: PCWSTR(class.as_ptr()),
                ..Default::default()
            });
            CreateWindowExW(
                WS_EX_TOPMOST,
                &class,
                &HSTRING::from(title),
                WS_POPUP,
                at.0,
                at.1,
                1,
                1,
                None,
                None,
                Some(instance),
                Some((self as *const Shell<'a>).cast()),
            )
        }
        .map_err(|_| NotShown)?;
        self.hwnd.set(hwnd);
        // Windows 11 rounds the corners and draws the edge.
        let rounded = unsafe {
            let corner = DWMWCP_ROUND;
            DwmSetWindowAttribute(
                hwnd,
                DWMWA_WINDOW_CORNER_PREFERENCE,
                (&raw const corner).cast(),
                4,
            )
            .is_ok()
        };
        let mut app = self.app.borrow_mut();
        app.outline = !rounded || app.palette.contrast;
        let dpi = unsafe { GetDpiForWindow(hwnd) }.max(96);
        app.rescale(dpi);
        Ok(hwnd)
    }

    /// The first time on screen, with the browsers if they were found quickly.
    fn appear(&self) {
        let found = self
            .app
            .borrow()
            .found
            .as_ref()
            .and_then(|f| f.recv_timeout(PATIENCE).ok());
        if let Some(found) = found {
            self.take(found);
        }
        let hwnd = self.hwnd.get();
        self.edge();
        self.arrange();
        {
            let mut app = self.app.borrow_mut();
            app.shown = true;
            let now = Instant::now();
            app.settle = now + SETTLE;
            let (w, h) = app.layout.size;
            if Rect::new(app.at.0, app.at.1, w, h).contains(app.pointer.0, app.pointer.1) {
                app.deaf_until = now + Duration::from_millis(400);
            }
        }
        unsafe {
            // Shown with its contents: painted before anything else happens.
            let _ = ShowWindow(hwnd, SW_SHOWNOACTIVATE);
            let _ = UpdateWindow(hwnd);
        }
        self.come_forward();
        if !self.app.borrow().active {
            unsafe { SetTimer(Some(hwnd), TIMER_FOCUS, 150, None) };
        }
        self.resolve();
        self.load_faces();
    }

    fn take(&self, found: Found) {
        let mut app = self.app.borrow_mut();
        app.found = None;
        app.last_used = found.state.last_used;
        app.settings = found.settings;
        app.model.is_default = found.is_default;
        app.model.update = found
            .state
            .update_available
            .is_some_and(|v| newer(&v, browser_picker_core::VERSION));
        let App {
            model,
            settings,
            last_used,
            ..
        } = &mut *app;
        model.set_catalog(found.catalog, settings, last_used.as_ref());
        app.faces = vec![Face::default(); app.model.rows.len()];
        app.reveal();
    }

    /// Lays out again, moves and resizes the window, and has it repainted.
    fn arrange(&self) {
        let hwnd = self.hwnd.get();
        let (at, size, title) = {
            let mut app = self.app.borrow_mut();
            app.lay_out();
            (app.at, app.layout.size, app.model.title())
        };
        unsafe {
            let _ = SetWindowTextW(hwnd, &HSTRING::from(title));
            let _ = SetWindowPos(
                hwnd,
                None,
                at.0,
                at.1,
                size.0,
                size.1,
                SWP_NOZORDER | SWP_NOACTIVATE,
            );
        }
        self.redraw();
    }

    fn redraw(&self) {
        unsafe {
            let _ = InvalidateRect(Some(self.hwnd.get()), None, false);
        }
        let published = {
            let app = self.app.borrow();
            app.uia
                .clone()
                .map(|u| (u, Snapshot::of(&app.model, &app.layout, app.scroll)))
        };
        if let Some((uia, snapshot)) = published {
            uia.publish(snapshot);
        }
    }

    fn paint(&self) {
        let hwnd = self.hwnd.get();
        let mut ps = PAINTSTRUCT::default();
        unsafe {
            let dc = BeginPaint(hwnd, &mut ps);
            if let Ok(app) = self.app.try_borrow() {
                let (w, h) = app.layout.size;
                if let Some(mut canvas) = Canvas::new(w, h) {
                    let view = View {
                        scroll: app.scroll,
                        hover: app.hover,
                        pressed: app.pressed,
                        faces: &app.faces,
                        outline: app.outline,
                    };
                    draw(
                        &mut canvas,
                        &app.fonts,
                        &app.palette,
                        &app.model,
                        &app.layout,
                        &view,
                    );
                    let _ = BitBlt(dc, 0, 0, w, h, Some(canvas.dc), 0, 0, SRCCOPY);
                }
            }
            let _ = EndPaint(hwnd, &ps);
        }
    }

    // ── The front ─────────────────────────────────────────────────────────

    /// Takes the keyboard. Windows lets a program do that only if it was
    /// started by the click, or was the last to get input.
    fn come_forward(&self) {
        let hwnd = self.hwnd.get();
        unsafe {
            if SetForegroundWindow(hwnd).as_bool() && GetForegroundWindow() == hwnd {
                return;
            }
            // A mouse event that does nothing makes us the last to get input.
            let nothing = INPUT {
                r#type: INPUT_MOUSE,
                ..Default::default()
            };
            SendInput(&[nothing], size_of::<INPUT>() as i32);
            if SetForegroundWindow(hwnd).as_bool() && GetForegroundWindow() == hwnd {
                return;
            }
            let front = GetForegroundWindow();
            if front.is_invalid() || IsHungAppWindow(front).as_bool() {
                return;
            }
            let (theirs, ours) = (GetWindowThreadProcessId(front, None), GetCurrentThreadId());
            if theirs != ours && AttachThreadInput(ours, theirs, true).as_bool() {
                let _ = SetForegroundWindow(hwnd);
                let _ = AttachThreadInput(ours, theirs, false);
            }
        }
    }

    fn activated(&self, active: bool) {
        let hwnd = self.hwnd.get();
        let mut back = false;
        {
            let Ok(mut app) = self.app.try_borrow_mut() else {
                return;
            };
            let was = std::mem::replace(&mut app.active, active);
            if active {
                app.keyboard_since = unsafe { GetTickCount() };
                app.took_back = false;
                back = std::mem::take(&mut app.aside);
            } else {
                app.keyboard.forget();
                if was && !app.closing && !app.aside && !app.failed && !app.launching {
                    if Instant::now() >= app.settle {
                        post(hwnd, CLOSE_ALL, 0);
                    } else if !std::mem::replace(&mut app.took_back, true) {
                        unsafe { SetTimer(Some(hwnd), TIMER_FOCUS, 120, None) };
                    }
                }
            }
        }
        if back {
            // Rules or browsers may be different now.
            unsafe {
                let _ = SetWindowPos(
                    hwnd,
                    Some(HWND_TOPMOST),
                    0,
                    0,
                    0,
                    0,
                    SWP_NOMOVE | SWP_NOSIZE | SWP_NOACTIVATE,
                );
            }
            self.app
                .borrow_mut()
                .model
                .set_rules(self.store.rules().value);
            self.take(look(self.store, self.roots));
            self.arrange();
            self.load_faces();
        }
    }

    // ── Acting ────────────────────────────────────────────────────────────

    fn act(&self, action: Action) {
        if self.app.borrow().launching {
            return;
        }
        match action {
            Action::None => {}
            Action::Redraw => {
                self.app.borrow_mut().reveal();
                self.arrange();
            }
            Action::Open { row, private } => self.open(row, private),
            Action::Cancel => self.next(),
            Action::Copy => self.copy(),
            Action::Rules => self.settings(true),
            Action::Settings => self.settings(false),
        }
    }

    fn open(&self, row: usize, private: bool) {
        let (link, target, opener, exe, name) = {
            let app = self.app.borrow();
            let r = &app.model.rows[row];
            let target = app.model.target(row, private);
            let opener = app.model.catalog().and_then(|c| c.opener(&target));
            (
                app.model.link.clone(),
                target,
                opener,
                r.choice.exe.clone(),
                r.choice.label(),
            )
        };
        match opener
            .ok_or(LaunchError::NotFound(exe))
            .and_then(|o| self.launch(&o, &link))
        {
            Ok(()) => self.opened(target),
            Err(e) => {
                self.app.borrow_mut().model.open_failed(name, e);
                self.arrange();
                self.announce();
            }
        }
    }

    /// The only way a link is opened from the popup.
    fn launch(&self, opener: &browsers::Opener, link: &Link) -> Result<(), LaunchError> {
        self.app.borrow_mut().launching = true;
        let result = start(opener, link);
        let mut app = self.app.borrow_mut();
        app.launching = false;
        app.failed = result.is_err();
        result
    }

    /// The browser is starting. Get out of its way first, then keep books.
    fn opened(&self, target: Target) {
        let (rule, count) = {
            let mut app = self.app.borrow_mut();
            app.last_used = Some(target.clone());
            let rule = app.model.new_rule(&target);
            app.made.extend(rule.clone());
            // From here on a link that arrives opens a window of its own.
            app.closing = app.queue.is_empty();
            (rule, !std::mem::replace(&mut app.counted, true))
        };
        let last = self.app.borrow().closing;
        if last {
            unsafe {
                let _ = ShowWindow(self.hwnd.get(), SW_HIDE);
            }
        }
        let saved = rule.map(|r| self.store.add_rule(r));
        let _ = self.store.update_state(|s| {
            s.last_used = Some(target);
            if count {
                s.record_good_session();
            }
        });
        if let Some(Err(e)) = saved {
            crate::message(&fill(t().rule_not_saved, &[("err", &e.to_string())]), true);
        }
        self.next();
    }

    /// Done with this link: shows the next, or closes.
    fn next(&self) {
        self.hide_tip();
        loop {
            let link = {
                let mut app = self.app.borrow_mut();
                let link = app.queue.pop_front();
                app.closing = link.is_none();
                link
            };
            let Some(link) = link else {
                unsafe {
                    let _ = DestroyWindow(self.hwnd.get());
                }
                return;
            };
            let rules = self.store.rules().value;
            // The program that sent it found no rule to follow, so one that
            // fits now was ignored on purpose, unless it was made since.
            let why = match decide_with(&link, &rules, self.store, self.roots) {
                Decision::Ask(why) => why,
                Decision::Open { opener, by } if self.app.borrow().made.contains(&by.rule) => {
                    match self.launch(&opener, &link) {
                        Ok(()) => continue,
                        Err(error) => Ask::LaunchFailed {
                            rule: by.rule,
                            error,
                        },
                    }
                }
                Decision::Open { .. } => Ask::Bypassed,
            };
            let mut app = self.app.borrow_mut();
            let now = Instant::now();
            let more = app.queue.len();
            app.failed = matches!(why, Ask::LaunchFailed { .. });
            let App {
                model, last_used, ..
            } = &mut *app;
            model.next(link, why, rules, last_used.as_ref());
            model.more = more;
            app.serial += 1;
            app.resolver = None;
            app.settle = now + SETTLE_AFTER_BROWSER;
            app.took_back = false;
            app.deaf_until = now + Duration::from_millis(500);
            app.pressed = None;
            app.scroll = 0;
            app.reveal();
            break;
        }
        self.arrange();
        self.resolve();
        self.announce();
    }

    fn settings(&self, for_link: bool) {
        let hwnd = self.hwnd.get();
        let url = {
            let mut app = self.app.borrow_mut();
            app.aside = true;
            app.model.link.url().to_owned()
        };
        unsafe {
            let _ = AllowSetForegroundWindow(ASFW_ANY);
        }
        let args: &[&str] = if for_link { &["--rule", &url] } else { &[] };
        match launch::open_settings(args) {
            // Stay open, but not on top of it.
            Ok(()) => unsafe {
                let _ = SetWindowPos(
                    hwnd,
                    Some(HWND_NOTOPMOST),
                    0,
                    0,
                    0,
                    0,
                    SWP_NOMOVE | SWP_NOSIZE | SWP_NOACTIVATE,
                );
            },
            Err(e) => {
                let mut app = self.app.borrow_mut();
                app.aside = false;
                app.model.problem = Some(fill(t().settings_failed, &[("err", &e.to_string())]));
                drop(app);
                self.arrange();
                self.announce();
            }
        }
    }

    fn copy(&self) {
        let url = self.app.borrow().model.link.url().to_owned();
        if to_clipboard(self.hwnd.get(), &url) {
            self.app.borrow_mut().model.copied = true;
            unsafe { SetTimer(Some(self.hwnd.get()), TIMER_COPIED, 1500, None) };
            self.arrange();
        }
    }

    // ── What arrives later ────────────────────────────────────────────────

    fn late_catalog(&self) {
        let found = self
            .app
            .borrow()
            .found
            .as_ref()
            .and_then(|f| f.try_recv().ok());
        if let Some(found) = found {
            self.take(found);
            self.arrange();
            self.resolve();
            self.load_faces();
        }
    }

    fn load_faces(&self) {
        let (tell, feed) = channel();
        let (wanted, sizes) = {
            let mut app = self.app.borrow_mut();
            app.face_feed = Some(feed);
            let px = |n| app.scale.px(n);
            let wanted: Vec<Wanted> = app
                .model
                .rows
                .iter()
                .map(|r| Wanted {
                    photo: r.choice.picture.clone(),
                    exe: r.choice.exe.clone(),
                })
                .collect();
            (
                wanted,
                Sizes {
                    photo: px(32),
                    icon: px(28),
                    badge: px(16),
                },
            )
        };
        if wanted.is_empty() {
            return;
        }
        let hwnd = self.hwnd.get().0 as isize;
        // A thread of its own, not waited for: closing must not wait for it.
        let _ = std::thread::Builder::new().spawn(move || {
            let mut drawn = Instant::now();
            pictures::load(wanted, sizes, |i, face| {
                let going = tell.send((i, face)).is_ok();
                // Not one repaint per picture.
                if drawn.elapsed() > Duration::from_millis(30) {
                    post(HWND(hwnd as _), FACES, 0);
                    drawn = Instant::now();
                }
                going
            });
            post(HWND(hwnd as _), FACES, 0);
        });
    }

    fn take_faces(&self) {
        let mut app = self.app.borrow_mut();
        let App {
            face_feed, faces, ..
        } = &mut *app;
        let Some(feed) = face_feed else { return };
        for (i, face) in feed.try_iter() {
            if let Some(slot) = faces.get_mut(i) {
                *slot = face;
            }
        }
        drop(app);
        unsafe {
            let _ = InvalidateRect(Some(self.hwnd.get()), None, false);
        }
    }

    /// Asks where a wrapped link goes, if the user wants that.
    fn resolve(&self) {
        let hwnd = self.hwnd.get().0 as isize;
        {
            let mut app = self.app.borrow_mut();
            if !app.settings.unwrap_wrapped_links || app.resolver.is_some() {
                return;
            }
            let serial = app.serial;
            app.resolver = Resolver::start(&app.model.link, move || {
                post(HWND(hwnd as _), RESOLVED, serial)
            });
            if app.resolver.is_none() {
                return;
            }
            app.model.resolving = true;
        }
        // In case the network never says anything at all.
        unsafe { SetTimer(Some(self.hwnd.get()), TIMER_RESOLVE, 6100, None) };
        self.arrange();
    }

    fn resolved(&self) {
        let rule = {
            let mut app = self.app.borrow_mut();
            let answer = match app
                .resolver
                .as_ref()
                .filter(|_| app.model.resolving)
                .map(Resolver::poll)
            {
                None | Some(Progress::Waiting) => return,
                Some(Progress::Found(url)) => Some(url),
                Some(Progress::Unknown) => None,
            };
            app.model.resolved(answer.as_deref());
            answer.is_some() && app.model.may_open_by_rule()
        };
        unsafe {
            let _ = KillTimer(Some(self.hwnd.get()), TIMER_RESOLVE);
        }
        if rule {
            let link = self.app.borrow().model.link.clone();
            let why = match decide_with(&link, &self.store.rules().value, self.store, self.roots) {
                Decision::Ask(why) => why,
                Decision::Open { opener, by } => match self.launch(&opener, &link) {
                    Ok(()) => return self.next(),
                    Err(error) => Ask::LaunchFailed {
                        rule: by.rule,
                        error,
                    },
                },
            };
            self.app.borrow_mut().model.set_why(why);
        }
        self.arrange();
        self.announce();
    }

    /// Another link was clicked while this one is open.
    fn queued(&self) {
        {
            let mut app = self.app.borrow_mut();
            app.model.more = app.queue.len();
        }
        self.arrange();
        if !self.app.borrow().active {
            self.come_forward();
        }
        self.announce();
    }

    fn accept(&self, l: LPARAM) -> bool {
        let Some(link) = (unsafe { handoff::receive(l) }) else {
            return false;
        };
        let Ok(mut app) = self.app.try_borrow_mut() else {
            return false;
        };
        if app.closing {
            return false; // it opens a window of its own
        }
        let now = Instant::now();
        // A double click on a link opens it twice; that is one question.
        let twice = app.last_arrival.1 == link.url()
            && now.duration_since(app.last_arrival.0) < Duration::from_secs(1);
        app.last_arrival = (now, link.url().to_owned());
        if !twice {
            app.queue.push_back(link);
            drop(app);
            post(self.hwnd.get(), QUEUED, 0);
        }
        true
    }

    // ── Assistive programs ────────────────────────────────────────────────

    fn object(&self, w: WPARAM, l: LPARAM) -> Option<LRESULT> {
        if l.0 as i32 != UiaRootObjectId {
            return None;
        }
        let hwnd = self.hwnd.get();
        {
            let mut app = self.app.try_borrow_mut().ok()?;
            if app.uia.is_none() {
                let uia = Uia::new(hwnd, ASSIST);
                uia.publish(Snapshot::of(&app.model, &app.layout, app.scroll));
                app.uia = Some(uia);
                post(hwnd, ANNOUNCE, 0);
            }
        }
        let uia = self.app.borrow().uia.clone();
        uia.map(|u| u.answer(w, l))
    }

    /// Reads out what a sighted user would notice first: what went wrong,
    /// or that this is a different link now.
    fn announce(&self) {
        let (uia, words) = {
            let app = self.app.borrow();
            let Some(uia) = app.uia.clone() else { return };
            let mut words = vec![app.model.address.host.clone()];
            words.extend(
                app.model
                    .strips()
                    .into_iter()
                    .filter(|s| s.error)
                    .map(|s| s.text),
            );
            words.extend(app.model.more_text());
            (uia, words.join(". "))
        };
        uia.announce(&words);
    }

    fn assist(&self, what: usize, id: Option<Id>) {
        let Some(id) = id else { return };
        let action = {
            let mut app = self.app.borrow_mut();
            if app.layout.rect_of(id, 0).is_none() {
                return;
            }
            match what {
                uia::PRESS => app.model.press(id),
                uia::FOCUS => {
                    app.model.focus_on(id);
                    app.reveal();
                    Action::Redraw
                }
                _ => {
                    if let Id::Row(i) = id {
                        app.scroll = app.layout.reveal(i, app.scroll);
                    }
                    drop(app);
                    return self.redraw();
                }
            }
        };
        self.act(action);
    }

    // ── Keys and mouse ────────────────────────────────────────────────────

    fn key(&self, vk: u16, l: LPARAM) {
        let down = |k: VIRTUAL_KEY| unsafe { GetKeyState(k.0 as i32) } < 0;
        let press = Press {
            vk,
            scan: (l.0 >> 16) as u8,
            extended: l.0 & (1 << 24) != 0,
            repeat: l.0 & (1 << 30) != 0,
            ctrl: down(VK_CONTROL),
            alt: down(VK_MENU),
            shift: down(VK_SHIFT),
            num_lock: unsafe { GetKeyState(VK_NUMLOCK.0 as i32) } & 1 != 0,
            late: {
                let had = unsafe { GetMessageTime() } as u32;
                let had = had.wrapping_sub(self.app.borrow().keyboard_since) as i32;
                had > repeat_delay() + 150
            },
        };
        self.hide_tip();
        let action = {
            let mut app = self.app.borrow_mut();
            match app.keyboard.down(press) {
                Some(key) => app.model.key(key),
                None => return,
            }
        };
        self.act(action);
    }

    fn hover(&self, x: i32, y: i32) {
        let hwnd = self.hwnd.get();
        let changed = {
            let mut app = self.app.borrow_mut();
            if let Some((from, scroll)) = app.grip {
                let track = app.layout.list.h - app.layout.thumb(app.scroll).map_or(0, |t| t.h);
                let max = app.layout.max_scroll();
                app.scroll = (scroll + (y - from) * max / track.max(1)).clamp(0, max);
                drop(app);
                return self.redraw();
            }
            let hit = app.layout.hit(x, y, app.scroll);
            let changed = app.hover != hit;
            app.hover = hit;
            changed
        };
        if changed {
            self.hide_tip();
            unsafe {
                let mut track = TRACKMOUSEEVENT {
                    cbSize: size_of::<TRACKMOUSEEVENT>() as u32,
                    dwFlags: TME_LEAVE,
                    hwndTrack: hwnd,
                    dwHoverTime: 0,
                };
                let _ = TrackMouseEvent(&mut track);
                let _ = InvalidateRect(Some(hwnd), None, false);
                SetTimer(Some(hwnd), TIMER_TIP, 600, None);
            }
        }
    }

    fn mouse_down(&self, x: i32, y: i32) {
        self.hide_tip();
        {
            let mut app = self.app.borrow_mut();
            if Instant::now() < app.deaf_until {
                return;
            }
            app.model.ring = false;
            app.pressed = app.layout.hit(x, y, app.scroll);
            if app.pressed == Some(Id::Thumb) {
                app.grip = Some((y, app.scroll));
            }
        }
        unsafe { SetCapture(self.hwnd.get()) };
        self.redraw();
    }

    fn mouse_up(&self, x: i32, y: i32) {
        let action = {
            let mut app = self.app.borrow_mut();
            app.grip = None;
            let hit = app.layout.hit(x, y, app.scroll);
            match app.pressed.take() {
                Some(id) if hit == Some(id) => app.model.press(id),
                _ => Action::None,
            }
        };
        unsafe {
            let _ = ReleaseCapture();
        }
        self.redraw();
        self.act(action);
    }

    fn wheel(&self, delta: i32) {
        self.hide_tip();
        {
            let mut lines = 3u32;
            unsafe {
                let _ = SystemParametersInfoW(
                    SPI_GETWHEELSCROLLLINES,
                    0,
                    Some((&raw mut lines).cast()),
                    Default::default(),
                );
            }
            let mut app = self.app.borrow_mut();
            let max = app.layout.max_scroll();
            if max == 0 {
                return;
            }
            // Three "lines" are a row; touchpads send small steps.
            let row = app.layout.content / app.model.rows.len().max(1) as i32;
            app.wheel += delta * row * lines.min(30) as i32 / 3;
            let step = app.wheel / WHEEL_DELTA as i32;
            app.wheel -= step * WHEEL_DELTA as i32;
            app.scroll = (app.scroll - step).clamp(0, max);
            app.model.touched = true;
        }
        self.redraw();
    }

    // ── The longer text for the thing under the pointer ───────────────────

    fn show_tip(&self) {
        let hwnd = self.hwnd.get();
        let (canvas, size, at) = {
            let app = self.app.borrow();
            let Some((id, words)) = app.hover.and_then(|id| Some((id, app.model.tip(id)?))) else {
                return;
            };
            let Some((rect, _)) = app.layout.rect_of(id, app.scroll) else {
                return;
            };
            let px = |n| app.scale.px(n);
            let texts = wrap(&app.fonts, Font::Caption, &words, px(420), 12);
            let h = super::layout::Measure::height(&app.fonts, Font::Caption);
            let width = |s: &String| super::layout::Measure::width(&app.fonts, Font::Caption, s);
            let size = (
                texts.iter().map(width).max().unwrap_or(0) + px(18),
                texts.len() as i32 * h + px(12),
            );
            let lines: Vec<Line> = texts
                .into_iter()
                .enumerate()
                .map(|(i, text)| Line {
                    x: px(9),
                    y: px(6) + i as i32 * h,
                    text,
                    font: Font::Caption,
                    tone: Tone::Text,
                })
                .collect();
            let Some(mut canvas) = Canvas::new(size.0, size.1) else {
                return;
            };
            draw_tip(&mut canvas, &app.fonts, &app.palette, &lines, true);
            // Below what it is about, or above when there is no room.
            let below = app.at.1 + rect.bottom() + px(6);
            let above = app.at.1 + rect.y - px(6) - size.1;
            let y = if below + size.1 <= app.work.bottom() || above < app.work.y {
                below
            } else {
                above
            };
            (
                canvas,
                size,
                keep_inside((app.at.0 + rect.x, y), size, app.work),
            )
        };
        unsafe {
            if self.tip.get().is_invalid() {
                let class = w!("Highbough.BrowserPicker.Tip");
                let instance = GetModuleHandleW(None).unwrap_or_default().into();
                RegisterClassW(&WNDCLASSW {
                    lpfnWndProc: Some(plain_procedure),
                    hInstance: instance,
                    lpszClassName: class,
                    ..Default::default()
                });
                let style = WS_EX_LAYERED
                    | WS_EX_TRANSPARENT
                    | WS_EX_TOPMOST
                    | WS_EX_TOOLWINDOW
                    | WS_EX_NOACTIVATE;
                let tip = CreateWindowExW(
                    style,
                    class,
                    None,
                    WS_POPUP,
                    0,
                    0,
                    0,
                    0,
                    Some(hwnd),
                    None,
                    Some(instance),
                    None,
                );
                let Ok(tip) = tip else { return };
                self.tip.set(tip);
            }
            let solid = BLENDFUNCTION {
                BlendOp: AC_SRC_OVER as u8,
                SourceConstantAlpha: 255,
                ..Default::default()
            };
            let _ = UpdateLayeredWindow(
                self.tip.get(),
                None,
                Some(&POINT { x: at.0, y: at.1 }),
                Some(&SIZE {
                    cx: size.0,
                    cy: size.1,
                }),
                Some(canvas.dc),
                Some(&POINT::default()),
                COLORREF(0),
                Some(&solid),
                ULW_ALPHA,
            );
            let _ = ShowWindow(self.tip.get(), SW_SHOWNOACTIVATE);
        }
    }

    fn hide_tip(&self) {
        unsafe {
            let _ = KillTimer(Some(self.hwnd.get()), TIMER_TIP);
            if !self.tip.get().is_invalid() {
                let _ = ShowWindow(self.tip.get(), SW_HIDE);
            }
        }
    }

    // ── Windows' own changes ──────────────────────────────────────────────

    fn timer(&self, id: usize) {
        unsafe {
            let _ = KillTimer(Some(self.hwnd.get()), id);
        }
        match id {
            TIMER_TIP => self.show_tip(),
            TIMER_COPIED => {
                self.app.borrow_mut().model.copied = false;
                self.arrange();
            }
            TIMER_RESOLVE => self.resolved(),
            TIMER_FOCUS if !self.app.borrow().active => {
                self.come_forward();
                if !self.app.borrow().active {
                    // It stays open and on top, and its taskbar button asks.
                    let flash = FLASHWINFO {
                        cbSize: size_of::<FLASHWINFO>() as u32,
                        hwnd: self.hwnd.get(),
                        dwFlags: FLASHW_TRAY,
                        uCount: 3,
                        dwTimeout: 0,
                    };
                    unsafe {
                        let _ = FlashWindowEx(&flash);
                    }
                }
            }
            _ => {}
        }
    }

    fn edge(&self) {
        let (dark, contrast) = {
            let app = self.app.borrow();
            (app.palette.dark, app.palette.contrast)
        };
        unsafe {
            let dark = BOOL::from(dark);
            let _ = DwmSetWindowAttribute(
                self.hwnd.get(),
                DWMWA_USE_IMMERSIVE_DARK_MODE,
                (&raw const dark).cast(),
                4,
            );
            // In high contrast we draw a stronger one ourselves.
            let edge = if contrast {
                DWMWA_COLOR_NONE
            } else {
                DWMWA_COLOR_DEFAULT
            };
            let _ = DwmSetWindowAttribute(
                self.hwnd.get(),
                DWMWA_BORDER_COLOR,
                (&raw const edge).cast(),
                4,
            );
        }
    }

    fn restyle(&self) {
        {
            let mut app = self.app.borrow_mut();
            app.palette = Palette::system();
            let dpi = app.scale.dpi;
            app.rescale(dpi);
        }
        self.edge();
        self.arrange();
    }

    fn moved_to_other_dpi(&self, dpi: u32, l: LPARAM) {
        {
            let mut app = self.app.borrow_mut();
            if let Some(r) = unsafe { (l.0 as *const RECT).as_ref() }.filter(|_| app.shown) {
                app.at = (r.left, r.top);
                app.work = work_area(unsafe { MonitorFromRect(r, MONITOR_DEFAULTTONEAREST) });
            }
            app.rescale(dpi);
        }
        if self.app.borrow().shown {
            self.arrange();
            self.load_faces();
        }
    }

    fn message(&self, msg: u32, w: WPARAM, l: LPARAM) -> Option<LRESULT> {
        let (x, y) = (l.0 as i16 as i32, (l.0 >> 16) as i16 as i32);
        match msg {
            WM_PAINT => self.paint(),
            WM_ERASEBKGND => return Some(LRESULT(1)),
            WM_COPYDATA => return Some(LRESULT(self.accept(l) as isize)),
            WM_GETOBJECT => return self.object(w, l),
            WM_ACTIVATE => {
                self.activated(w.0 & 0xffff != WA_INACTIVE as usize);
                return None; // the default gives us the keyboard
            }
            // While a browser is being started, or later messages of a
            // window that is going away.
            _ if self.app.try_borrow_mut().map_or(true, |a| a.closing) => return None,
            WM_KEYDOWN => self.key(w.0 as u16, l),
            WM_KEYUP => {
                self.app
                    .borrow_mut()
                    .keyboard
                    .up((l.0 >> 16) as u8, l.0 & (1 << 24) != 0);
            }
            WM_MOUSEMOVE => self.hover(x, y),
            WM_MOUSELEAVE => {
                self.hide_tip();
                self.app.borrow_mut().hover = None;
                self.redraw();
            }
            WM_LBUTTONDOWN => self.mouse_down(x, y),
            WM_LBUTTONUP => self.mouse_up(x, y),
            WM_CAPTURECHANGED => {
                let mut app = self.app.borrow_mut();
                app.grip = None;
                app.pressed = None;
            }
            WM_MOUSEWHEEL => self.wheel((w.0 >> 16) as i16 as i32),
            WM_TIMER => self.timer(w.0),
            WM_SETTINGCHANGE
            | WM_SYSCOLORCHANGE
            | WM_THEMECHANGED
            | WM_DWMCOLORIZATIONCOLORCHANGED => {
                if self.app.borrow().shown {
                    self.restyle();
                }
                return None;
            }
            WM_DPICHANGED => self.moved_to_other_dpi(w.0 as u32 & 0xffff, l),
            WM_DISPLAYCHANGE => {
                let work = work_area(unsafe {
                    MonitorFromWindow(self.hwnd.get(), MONITOR_DEFAULTTONEAREST)
                });
                self.app.borrow_mut().work = work;
                self.arrange();
            }
            WM_CLOSE | CLOSE_ALL if self.app.borrow().launching => {}
            WM_CLOSE | CLOSE_ALL => {
                self.app.borrow_mut().queue.clear();
                self.next();
            }
            CATALOG => self.late_catalog(),
            FACES => self.take_faces(),
            RESOLVED if self.app.borrow().serial == w.0 => self.resolved(),
            RESOLVED => {}
            QUEUED => self.queued(),
            ANNOUNCE => self.announce(),
            ASSIST => self.assist(w.0, uia::decode(l.0 as i32)),
            _ => return None,
        }
        Some(LRESULT(0))
    }
}

impl App {
    fn rescale(&mut self, dpi: u32) {
        self.scale = Scale {
            dpi,
            text: text_scale(),
        };
        self.fonts = Fonts::new(self.scale);
    }

    fn lay_out(&mut self) {
        let room = (
            self.work.w - self.scale.px(16),
            self.work.h - self.scale.px(16),
        );
        self.layout = layout(&self.model, &self.fonts, self.scale, room);
        self.model.can_expand = self.layout.rect_of(Id::Expand, 0).is_some();
        self.model.strips_shown = self
            .layout
            .items
            .iter()
            .filter(|p| matches!(p.id, Id::Strip(_)))
            .count();
        self.scroll = self.scroll.clamp(0, self.layout.max_scroll());
        self.at = if self.shown {
            keep_inside(self.at, self.layout.size, self.work)
        } else {
            self.reveal();
            place(self.pointer, self.layout.size, self.work, self.scale.px(12))
        };
    }

    /// Scrolls to the selected row.
    fn reveal(&mut self) {
        self.scroll = self.layout.reveal(self.model.selected, self.scroll);
    }
}

extern "system" fn plain_procedure(hwnd: HWND, msg: u32, w: WPARAM, l: LPARAM) -> LRESULT {
    unsafe { DefWindowProcW(hwnd, msg, w, l) }
}

extern "system" fn procedure(hwnd: HWND, msg: u32, w: WPARAM, l: LPARAM) -> LRESULT {
    unsafe {
        if msg == WM_NCCREATE {
            let create = &*(l.0 as *const CREATESTRUCTW);
            SetWindowLongPtrW(hwnd, GWLP_USERDATA, create.lpCreateParams as isize);
        }
        // Set above, and cleared below before the shell goes.
        let shell = GetWindowLongPtrW(hwnd, GWLP_USERDATA) as *const Shell<'static>;
        if msg == WM_DESTROY {
            SetWindowLongPtrW(hwnd, GWLP_USERDATA, 0);
            let uia = shell.as_ref().and_then(|s| s.app.borrow_mut().uia.take());
            if let Some(uia) = uia {
                uia.close();
            }
            PostQuitMessage(0);
            return LRESULT(0);
        }
        // Before `create` has returned there is nothing to answer for.
        if let Some(shell) = shell.as_ref().filter(|s| s.hwnd.get() == hwnd)
            && let Some(result) = shell.message(msg, w, l)
        {
            return result;
        }
        DefWindowProcW(hwnd, msg, w, l)
    }
}

fn start(opener: &browsers::Opener, link: &Link) -> Result<(), LaunchError> {
    unsafe {
        // The browser may pass the link to a window that is already open,
        // which then wants to come to the front.
        let _ = AllowSetForegroundWindow(ASFW_ANY);
    }
    launch::launch(opener, link)
}

/// Milliseconds a key is held before it repeats, from Windows' settings.
fn repeat_delay() -> i32 {
    let mut step = 1i32; // 0 to 3, a quarter of a second each
    let asked = Some(&raw mut step as *mut _);
    let _ = unsafe {
        SystemParametersInfoW(
            SPI_GETKEYBOARDDELAY,
            0,
            asked,
            SYSTEM_PARAMETERS_INFO_UPDATE_FLAGS(0),
        )
    };
    (step.clamp(0, 3) + 1) * 250
}

fn work_area(monitor: HMONITOR) -> Rect {
    let mut info = MONITORINFO {
        cbSize: size_of::<MONITORINFO>() as u32,
        ..Default::default()
    };
    unsafe {
        let _ = GetMonitorInfoW(monitor, &mut info);
    }
    let r = info.rcWork;
    if r.right > r.left {
        Rect::new(r.left, r.top, r.right - r.left, r.bottom - r.top)
    } else {
        Rect::new(0, 0, 1024, 720)
    }
}

fn to_clipboard(hwnd: HWND, text: &str) -> bool {
    let wide: Vec<u16> = text.encode_utf16().chain([0]).collect();
    unsafe {
        // Another program may have it open for a moment.
        if !(0..5).any(|i| {
            if i > 0 {
                std::thread::sleep(Duration::from_millis(10));
            }
            OpenClipboard(Some(hwnd)).is_ok()
        }) {
            return false;
        }
        let done = (|| {
            EmptyClipboard()?;
            let memory = GlobalAlloc(GMEM_MOVEABLE, wide.len() * 2)?;
            let to = GlobalLock(memory).cast::<u16>();
            if to.is_null() {
                return Err(windows::core::Error::from_thread());
            }
            std::ptr::copy_nonoverlapping(wide.as_ptr(), to, wide.len());
            let _ = GlobalUnlock(memory);
            const TEXT: u32 = 13; // CF_UNICODETEXT
            SetClipboardData(TEXT, Some(HANDLE(memory.0)))
        })();
        let _ = CloseClipboard();
        done.is_ok()
    }
}

/// Whether version `a` is newer than `b`: `0.10.0` than `0.9.1`.
fn newer(a: &str, b: &str) -> bool {
    let parts = |v: &str| -> Vec<u32> {
        v.trim_start_matches('v')
            .split(['.', '-'])
            .map_while(|p| p.parse().ok())
            .collect()
    };
    parts(a) > parts(b)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn versions() {
        assert!(newer("0.10.0", "0.9.1") && newer("v1.0", "0.9.9"));
        assert!(!newer("0.2.0", "0.2.0") && !newer("junk", "0.2.0") && !newer("0.1.12", "0.2.0"));
    }
}
