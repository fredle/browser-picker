//! One popup at a time: a second link goes to the popup already open.
//!
//! The link handler calls [`claim`] before showing a window. Either this
//! process becomes the popup, or the link has been handed over and it exits.
//! The popup window registers the class [`CLASS_NAME`] and answers
//! `WM_COPYDATA` with [`receive`]:
//!
//! ```ignore
//! WM_COPYDATA => match unsafe { handoff::receive(lparam) } {
//!     Some(link) => { add(link); LRESULT(1) }
//!     None => LRESULT(0),
//! }
//! ```

use crate::link::Link;
use crate::store::Lock;
use std::path::PathBuf;
use std::time::{Duration, Instant};
use windows::Win32::Foundation::{CloseHandle, HWND, LPARAM, WPARAM};
use windows::Win32::System::DataExchange::COPYDATASTRUCT;
use windows::Win32::System::Threading::{
    OpenProcess, PROCESS_NAME_WIN32, PROCESS_QUERY_LIMITED_INFORMATION, QueryFullProcessImageNameW,
};
use windows::Win32::UI::WindowsAndMessaging::{
    AllowSetForegroundWindow, FindWindowExW, GetWindowThreadProcessId, SMTO_ABORTIFHUNG,
    SendMessageTimeoutW, WM_COPYDATA,
};
use windows::core::{HSTRING, PCWSTR, PWSTR};

/// Window class of the popup.
pub const CLASS_NAME: &str = "Highbough.BrowserPicker.Popup";
/// `dwData` of our message ("BPL1": a link, UTF-8).
const LINK: usize = 0x4250_4c31;
/// Longer than any link a browser accepts.
const MAX_BYTES: usize = 2 * 1024 * 1024;

/// Held by the process showing the popup; keep it until the window closes.
pub struct Popup(#[allow(dead_code)] Option<Lock>);

pub enum Claim {
    /// Show the popup.
    Ours(Popup),
    /// The open popup has the link; nothing more to do.
    HandedOver,
}

/// Becomes the popup, or gives the link to the one that is open. Never fails:
/// if the other process does not answer, a second window beats a lost link.
pub fn claim(link: &Link) -> Claim {
    let name = lock_name();
    if let Some(lock) = Lock::take(&name, Duration::ZERO) {
        return Claim::Ours(Popup(Some(lock)));
    }
    // Someone is the popup. Its window may still be on its way.
    let started = Instant::now();
    while started.elapsed() < Duration::from_millis(1500) {
        if let Some(window) = popup_window() {
            if send(window, link) {
                return Claim::HandedOver;
            }
            break;
        }
        // It may also have closed meanwhile.
        if let Some(lock) = Lock::take(&name, Duration::from_millis(15)) {
            return Claim::Ours(Popup(Some(lock)));
        }
    }
    Claim::Ours(Popup(None))
}

/// One popup per program file, so a development build and the installed one
/// do not take each other's links.
fn lock_name() -> String {
    let exe = std::env::current_exe().unwrap_or_default();
    format!(
        r"Local\Highbough.BrowserPicker.Popup.{:016x}",
        crate::store::fnv(&exe.to_string_lossy().to_lowercase())
    )
}

/// The open popup, if it belongs to this same program: another program could
/// register the class name, and must not be given links.
fn popup_window() -> Option<HWND> {
    let ours = std::env::current_exe().ok()?;
    let class = HSTRING::from(CLASS_NAME);
    let mut after = None;
    loop {
        let window = unsafe { FindWindowExW(None, after, &class, PCWSTR::null()) }
            .ok()
            .filter(|w| !w.is_invalid())?;
        if program_of(window).is_some_and(|p| p.as_os_str().eq_ignore_ascii_case(ours.as_os_str()))
        {
            return Some(window);
        }
        after = Some(window);
    }
}

fn process_id(window: HWND) -> u32 {
    let mut pid = 0;
    unsafe { GetWindowThreadProcessId(window, Some(&mut pid)) };
    pid
}

fn program_of(window: HWND) -> Option<PathBuf> {
    unsafe {
        let process =
            OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION, false, process_id(window)).ok()?;
        let mut buf = vec![0u16; 32 * 1024];
        let mut len = buf.len() as u32;
        let ok = QueryFullProcessImageNameW(
            process,
            PROCESS_NAME_WIN32,
            PWSTR(buf.as_mut_ptr()),
            &mut len,
        );
        let _ = CloseHandle(process);
        ok.ok()?;
        Some(PathBuf::from(String::from_utf16_lossy(
            &buf[..len as usize],
        )))
    }
}

fn send(window: HWND, link: &Link) -> bool {
    let bytes = link.url().as_bytes();
    let data = COPYDATASTRUCT {
        dwData: LINK,
        cbData: bytes.len() as u32,
        lpData: bytes.as_ptr() as *mut _,
    };
    let mut taken = 0usize;
    unsafe {
        // The click gave this process the right to come to the front; pass it on.
        let _ = AllowSetForegroundWindow(process_id(window));
        SendMessageTimeoutW(
            window,
            WM_COPYDATA,
            WPARAM(0),
            LPARAM(&raw const data as isize),
            SMTO_ABORTIFHUNG,
            1500,
            Some(&mut taken),
        );
    }
    taken == 1
}

/// Reads a `WM_COPYDATA` message. Only a well-formed web link comes back;
/// any program can send this message, so nothing else is believed.
///
/// # Safety
/// `lparam` must be the one Windows passed with `WM_COPYDATA`.
pub unsafe fn receive(lparam: LPARAM) -> Option<Link> {
    let data = unsafe { (lparam.0 as *const COPYDATASTRUCT).as_ref() }?;
    if data.lpData.is_null() || data.cbData as usize > MAX_BYTES {
        return None;
    }
    let bytes =
        unsafe { std::slice::from_raw_parts(data.lpData as *const u8, data.cbData as usize) };
    accept(data.dwData, bytes)
}

fn accept(kind: usize, bytes: &[u8]) -> Option<Link> {
    (kind == LINK).then_some(())?;
    Link::parse(std::str::from_utf8(bytes).ok()?).ok()
}

#[cfg(test)]
mod tests {
    use super::*;
    use windows::Win32::Foundation::LRESULT;
    use windows::Win32::UI::WindowsAndMessaging::*;

    #[test]
    fn only_web_links_are_accepted() {
        assert_eq!(
            accept(LINK, b"https://a.com/x").unwrap().url(),
            "https://a.com/x"
        );
        assert!(accept(LINK + 1, b"https://a.com/x").is_none());
        for bad in [&b"--incognito"[..], b"file:///c:/x", b"", b"\xff\xfe"] {
            assert!(accept(LINK, bad).is_none());
        }
        assert!(unsafe { receive(LPARAM(0)) }.is_none());
    }

    static GOT: std::sync::Mutex<Vec<String>> = std::sync::Mutex::new(Vec::new());

    extern "system" fn proc(window: HWND, msg: u32, w: WPARAM, l: LPARAM) -> LRESULT {
        if msg == WM_COPYDATA {
            return match unsafe { receive(l) } {
                Some(link) => {
                    GOT.lock().unwrap().push(link.url().to_owned());
                    LRESULT(1)
                }
                None => LRESULT(0),
            };
        }
        unsafe { DefWindowProcW(window, msg, w, l) }
    }

    /// The whole exchange, with a hidden window on another thread as popup.
    #[test]
    fn a_second_link_goes_to_the_open_popup() {
        let first = Link::parse("https://first.test/").unwrap();
        let second = Link::parse("https://second.test/?a=1&b=\u{e9}").unwrap();
        let (tell, told) = std::sync::mpsc::channel();
        let popup = std::thread::spawn(move || unsafe {
            let Claim::Ours(guard) = claim(&first) else {
                panic!("nobody else is open")
            };
            // Slower than the second click, as a real window is.
            tell.send(windows::Win32::System::Threading::GetCurrentThreadId())
                .unwrap();
            std::thread::sleep(Duration::from_millis(120));
            let class = HSTRING::from(CLASS_NAME);
            let wc = WNDCLASSW {
                lpfnWndProc: Some(proc),
                lpszClassName: PCWSTR(class.as_ptr()),
                ..Default::default()
            };
            RegisterClassW(&wc);
            CreateWindowExW(
                WINDOW_EX_STYLE(0),
                &class,
                None,
                WINDOW_STYLE(0),
                0,
                0,
                0,
                0,
                None,
                None,
                None,
                None,
            )
            .unwrap();
            let mut msg = MSG::default();
            while GetMessageW(&mut msg, None, 0, 0).as_bool() {
                DispatchMessageW(&msg);
            }
            drop(guard);
        });
        let thread = told.recv().unwrap();
        assert!(matches!(claim(&second), Claim::HandedOver));
        assert_eq!(*GOT.lock().unwrap(), [second.url()]);
        unsafe { PostThreadMessageW(thread, WM_QUIT, WPARAM(0), LPARAM(0)).unwrap() };
        popup.join().unwrap();
        assert!(
            matches!(claim(&second), Claim::Ours(_)),
            "closed, so the next link opens its own"
        );
    }
}
