//! One settings window: a second start brings the first to the front, passing
//! on its `--rule`, and ends.
//!
//! The first holds a named mutex and has a message-only window on a thread of
//! its own that takes `WM_COPYDATA`. Both are named after the data folder, so
//! test runs never talk to the user's own window.

use browser_picker_core::store::Store;
use std::sync::atomic::{AtomicIsize, Ordering};
use std::sync::mpsc;
use std::sync::{Arc, Mutex, OnceLock};
use std::time::{Duration, Instant};
use windows::Win32::Foundation::{ERROR_ALREADY_EXISTS, GetLastError, HWND, LPARAM, LRESULT, WPARAM};
use windows::Win32::System::DataExchange::COPYDATASTRUCT;
use windows::Win32::System::Threading::CreateMutexW;
use windows::Win32::UI::WindowsAndMessaging::*;
use windows::core::{HSTRING, PCWSTR};

/// `dwData` of our message.
const MAGIC: usize = 0x4250_5331;
/// Longer than any link a browser accepts.
const MAX_BYTES: usize = 2 * 1024 * 1024;

/// Another start of the program: bring the window up, and type this in.
pub type Message = Option<String>;

struct Shared {
    send: Mutex<mpsc::Sender<Message>>,
    /// Wakes the UI once there is one.
    wake: OnceLock<Box<dyn Fn() + Send + Sync>>,
    window: AtomicIsize,
}

static SHARED: OnceLock<Arc<Shared>> = OnceLock::new();

/// Held by the running window.
pub struct Instance {
    pub messages: mpsc::Receiver<Message>,
}

impl Instance {
    /// Tells the listener about the window, once it exists.
    pub fn attach(window: isize, wake: impl Fn() + Send + Sync + 'static) {
        if let Some(shared) = SHARED.get() {
            shared.window.store(window, Ordering::SeqCst);
            let _ = shared.wake.set(Box::new(wake));
        }
    }

    /// For tests: no mutex, no window, nothing ever arrives.
    #[cfg(test)]
    pub fn none() -> Instance {
        Instance { messages: mpsc::channel().1 }
    }
}

fn name(store: &Store) -> String {
    let id = store
        .dir()
        .to_string_lossy()
        .to_lowercase()
        .bytes()
        .fold(0xcbf2_9ce4_8422_2325_u64, |h, b| (h ^ b as u64).wrapping_mul(0x100_0000_01b3));
    format!("Highbough.BrowserPicker.Settings.{id:016x}")
}

/// `None`: another window is open and now has `rule`.
pub fn claim(store: &Store, rule: Option<&str>) -> Option<Instance> {
    let name = name(store);
    // Never closed: it goes when the process does.
    let first = unsafe {
        let mutex = CreateMutexW(None, false, &HSTRING::from(format!(r"Local\{name}")));
        !(mutex.is_ok() && GetLastError() == ERROR_ALREADY_EXISTS)
    };
    if !first && hand_over(&name, rule) {
        return None;
    }
    // A first window that does not answer is no reason to show nothing.
    let (send, messages) = mpsc::channel();
    let shared = Arc::new(Shared { send: Mutex::new(send), wake: OnceLock::new(), window: AtomicIsize::new(0) });
    let _ = SHARED.set(shared);
    std::thread::spawn(move || listen(&name));
    Some(Instance { messages })
}

fn listen(class: &str) {
    let class = HSTRING::from(class);
    unsafe {
        let wc = WNDCLASSW { lpfnWndProc: Some(proc), lpszClassName: PCWSTR(class.as_ptr()), ..Default::default() };
        RegisterClassW(&wc);
        let made = CreateWindowExW(
            WINDOW_EX_STYLE(0),
            &class,
            None,
            WINDOW_STYLE(0),
            0,
            0,
            0,
            0,
            Some(HWND_MESSAGE),
            None,
            None,
            None,
        );
        if made.is_err() {
            return;
        }
        let mut msg = MSG::default();
        while GetMessageW(&mut msg, None, 0, 0).0 > 0 {
            DispatchMessageW(&msg);
        }
    }
}

extern "system" fn proc(window: HWND, msg: u32, w: WPARAM, l: LPARAM) -> LRESULT {
    if msg != WM_COPYDATA {
        return unsafe { DefWindowProcW(window, msg, w, l) };
    }
    let Some(shared) = SHARED.get() else { return LRESULT(0) };
    let data = unsafe { (l.0 as *const COPYDATASTRUCT).as_ref() };
    let Some(data) = data.filter(|d| d.dwData == MAGIC && d.cbData as usize <= MAX_BYTES) else {
        return LRESULT(0);
    };
    let text = if data.lpData.is_null() || data.cbData == 0 {
        String::new()
    } else {
        let bytes = unsafe { std::slice::from_raw_parts(data.lpData as *const u8, data.cbData as usize) };
        String::from_utf8_lossy(bytes).into_owned()
    };
    let main = HWND(shared.window.load(Ordering::SeqCst) as *mut _);
    if !main.is_invalid() {
        unsafe {
            // A minimised window draws nothing, so restore it from here.
            if IsIconic(main).as_bool() {
                let _ = ShowWindow(main, SW_RESTORE);
            }
            let _ = SetForegroundWindow(main);
        }
    }
    let sent = shared.send.lock().is_ok_and(|s| s.send((!text.is_empty()).then_some(text)).is_ok());
    if let Some(wake) = shared.wake.get() {
        wake();
    }
    LRESULT(sent as isize)
}

fn hand_over(class: &str, rule: Option<&str>) -> bool {
    let class = HSTRING::from(class);
    let text = rule.unwrap_or("").as_bytes();
    let data = COPYDATASTRUCT { dwData: MAGIC, cbData: text.len() as u32, lpData: text.as_ptr() as *mut _ };
    let started = Instant::now();
    // The first window may still be on its way.
    while started.elapsed() < Duration::from_secs(3) {
        let found = unsafe { FindWindowExW(Some(HWND_MESSAGE), None, &class, PCWSTR::null()) };
        if let Ok(window) = found
            && !window.is_invalid()
        {
            let mut taken = 0usize;
            unsafe {
                let mut pid = 0;
                GetWindowThreadProcessId(window, Some(&mut pid));
                let _ = AllowSetForegroundWindow(pid);
                SendMessageTimeoutW(
                    window,
                    WM_COPYDATA,
                    WPARAM(0),
                    LPARAM(&raw const data as isize),
                    SMTO_ABORTIFHUNG,
                    3000,
                    Some(&mut taken),
                );
            }
            return taken == 1;
        }
        std::thread::sleep(Duration::from_millis(30));
    }
    false
}
