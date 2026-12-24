//! Asks a mail filter's own server where one of its opaque links goes.
//!
//! Opt-in (`Settings::unwrap_wrapped_links`), because asking registers as a
//! click. Requests only ever go to the fixed list of filter hosts in
//! [`crate::wrapped`]; the moment a redirect leaves that list we have the
//! answer and stop, so the destination itself is never contacted.
//!
//! WinHTTP is used for its certificates and proxy settings: the same ones
//! the browser will see on a company network.

use crate::link::{Link, strip_web_scheme};
use crate::wrapped::{self, is_opaque_wrapper};
use std::ffi::c_void;
use std::sync::mpsc::{Receiver, TryRecvError, channel};
use std::time::{Duration, Instant};
use windows::Win32::Networking::WinHttp::*;
use windows::core::{HSTRING, PCWSTR, w};

const MAX_HOPS: u32 = 4;
const PER_HOP: Duration = Duration::from_millis(1500);
/// After this the popup stops waiting, whatever the network does.
const TOTAL: Duration = Duration::from_millis(1500 * MAX_HOPS as u64);

/// A lookup running on its own thread.
pub struct Resolver {
    answer: Receiver<Option<String>>,
    started: Instant,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Progress {
    Waiting,
    /// The real address, for [`Link::set_resolved`].
    Found(String),
    /// Failed, timed out, or the server did not say. Do not poll again.
    Unknown,
}

impl Resolver {
    /// Starts a lookup if this link needs one. The caller checks the setting.
    /// `wake` runs on the lookup's thread when the answer is ready (post
    /// yourself a message there), so there is no need to poll on a timer.
    pub fn start(link: &Link, wake: impl FnOnce() + Send + 'static) -> Option<Resolver> {
        if !link.needs_resolver() {
            return None;
        }
        // A wrapper inside a wrapper: ask about the inner one.
        let url = link.effective_url().to_owned();
        let (tx, answer) = channel();
        std::thread::Builder::new()
            .spawn(move || {
                let _ = tx.send(pretend().unwrap_or_else(|| resolve(&url)));
                wake();
            })
            .ok()?;
        Some(Resolver {
            answer,
            started: Instant::now(),
        })
    }

    /// Never blocks.
    pub fn poll(&self) -> Progress {
        match self.answer.try_recv() {
            Ok(Some(url)) => Progress::Found(url),
            Err(TryRecvError::Empty) if self.started.elapsed() < TOTAL => Progress::Waiting,
            _ => Progress::Unknown,
        }
    }
}

/// Debug builds only: `BP_FAKE_ANSWER=2000|https://a.test/` answers after two
/// seconds, so the popup's waiting can be tried without asking anyone.
fn pretend() -> Option<Option<String>> {
    #[cfg(debug_assertions)]
    if let Ok(text) = std::env::var("BP_FAKE_ANSWER") {
        let (wait, url) = text.split_once('|')?;
        std::thread::sleep(Duration::from_millis(wait.parse().ok()?));
        return Some((!url.is_empty()).then(|| url.to_owned()));
    }
    None
}

fn resolve(url: &str) -> Option<String> {
    follow(url, location)
}

/// Follows redirects while they stay on filter hosts. `ask` makes one request
/// and returns where it redirects to.
fn follow(url: &str, ask: impl Fn(&Link, Duration) -> Option<String>) -> Option<String> {
    let started = Instant::now();
    let mut current = Link::parse(url).ok()?;
    for _ in 0..MAX_HOPS {
        if !is_opaque_wrapper(current.host()) {
            break;
        }
        // The answer may be readable without asking.
        if let Some(d) = wrapped::decode(current.url(), current.host())
            && !d.host_only
        {
            current = Link::parse(&d.url).ok()?;
            continue;
        }
        let left = TOTAL.checked_sub(started.elapsed())?;
        match ask(&current, left.min(PER_HOP)).and_then(|to| Link::parse(&to).ok()) {
            Some(next) => current = next,
            None => break,
        }
    }
    (current.url() != url && !is_opaque_wrapper(current.host())).then(|| current.url().to_owned())
}

struct Handle(*mut c_void);

impl Handle {
    fn new(raw: *mut c_void) -> Option<Handle> {
        (!raw.is_null()).then_some(Handle(raw))
    }
}

impl Drop for Handle {
    fn drop(&mut self) {
        unsafe {
            let _ = WinHttpCloseHandle(self.0);
        }
    }
}

/// Asks where `link` redirects to, always over https: a plain-http wrapper link
/// is upgraded for this request only.
fn location(link: &Link, timeout: Duration) -> Option<String> {
    let (host, port, path) = target(link)?;
    get(&host, port, true, &path, timeout)
}

/// Where the request for `link` goes: (host, port, path and query). The host is
/// the one the link was checked by, never a second reading of the text.
fn target(link: &Link) -> Option<(String, u16, String)> {
    let url = link.url();
    let secure = url.get(..6)?.eq_ignore_ascii_case("https:");
    let rest = strip_web_scheme(url)?.trim_start_matches(['/', '\\']);
    let end = rest.find(['/', '\\', '?', '#']).unwrap_or(rest.len());
    let (authority, path) = rest.split_at(end);
    // A port written for plain http means nothing over https.
    let port = authority
        .rsplit('@')
        .next()?
        .split_once(':')
        .and_then(|(_, p)| p.parse().ok())
        .filter(|_| secure)
        .unwrap_or(443);
    let host = crate::link::ascii_host(link.host());
    let mut path = path.split('#').next()?.to_owned();
    if !path.starts_with('/') {
        path.insert(0, '/');
    }
    Some((host, port, path))
}

/// One GET, body unread: the redirect target, if the reply is a redirect.
/// `secure` is off only for the tests' local server.
fn get(host: &str, port: u16, secure: bool, path: &str, timeout: Duration) -> Option<String> {
    let ms = timeout.as_millis() as i32;
    unsafe {
        let session = Handle::new(WinHttpOpen(
            w!("Mozilla/5.0"),
            WINHTTP_ACCESS_TYPE_AUTOMATIC_PROXY,
            PCWSTR::null(),
            PCWSTR::null(),
            0,
        ))?;
        WinHttpSetTimeouts(session.0, ms, ms, ms, ms).ok()?;
        let connection = Handle::new(WinHttpConnect(session.0, &HSTRING::from(host), port, 0))?;
        let request = Handle::new(WinHttpOpenRequest(
            connection.0,
            w!("GET"),
            &HSTRING::from(path),
            PCWSTR::null(),
            PCWSTR::null(),
            std::ptr::null(),
            if secure {
                WINHTTP_FLAG_SECURE
            } else {
                WINHTTP_OPEN_REQUEST_FLAGS(0)
            },
        ))?;
        // We follow redirects ourselves, and never send who the user is.
        let off =
            WINHTTP_DISABLE_REDIRECTS | WINHTTP_DISABLE_COOKIES | WINHTTP_DISABLE_AUTHENTICATION;
        WinHttpSetOption(
            Some(request.0),
            WINHTTP_OPTION_DISABLE_FEATURE,
            Some(&off.to_le_bytes()),
        )
        .ok()?;
        WinHttpSendRequest(request.0, None, None, 0, 0, 0).ok()?;
        WinHttpReceiveResponse(request.0, std::ptr::null_mut()).ok()?;

        let mut status = 0u32;
        let mut size = 4u32;
        WinHttpQueryHeaders(
            request.0,
            WINHTTP_QUERY_STATUS_CODE | WINHTTP_QUERY_FLAG_NUMBER,
            PCWSTR::null(),
            Some((&raw mut status).cast()),
            &mut size,
            std::ptr::null_mut(),
        )
        .ok()?;
        if !(300..400).contains(&status) {
            return None;
        }
        let mut buf = vec![0u16; 16 * 1024];
        let mut size = (buf.len() * 2) as u32;
        WinHttpQueryHeaders(
            request.0,
            WINHTTP_QUERY_LOCATION,
            PCWSTR::null(),
            Some(buf.as_mut_ptr().cast()),
            &mut size,
            std::ptr::null_mut(),
        )
        .ok()?;
        Some(String::from_utf16_lossy(&buf[..size as usize / 2]))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::cell::RefCell;

    const M: &str = "https://url.uk.m.mimecastprotect.com/s/abc?domain=work.example";

    #[test]
    fn follows_only_filter_hosts() {
        let asked = RefCell::new(Vec::new());
        let ask = |link: &Link, _: Duration| {
            asked.borrow_mut().push(link.url().to_owned());
            Some(match link.url() {
                M => "https://security.mimecastprotect.com/next".to_owned(),
                _ => "https://work.example/page".to_owned(),
            })
        };
        assert_eq!(follow(M, ask).as_deref(), Some("https://work.example/page"));
        assert_eq!(
            *asked.borrow(),
            [M, "https://security.mimecastprotect.com/next"]
        );
    }

    #[test]
    fn gives_up_quietly() {
        assert_eq!(follow(M, |_, _| None), None);
        assert_eq!(follow(M, |_, _| Some("file:///c:/x".into())), None);
        // Round and round: the hop limit ends it.
        let count = RefCell::new(0);
        let ask = |_: &Link, _: Duration| {
            *count.borrow_mut() += 1;
            Some(format!("https://a.mimecastprotect.com/{}", count.borrow()))
        };
        assert_eq!(follow(M, ask), None);
        assert_eq!(*count.borrow(), MAX_HOPS);
        // Not a filter's link: nothing is asked.
        assert_eq!(follow("https://a.com/", |_, _| panic!()), None);
        assert!(Resolver::start(&Link::parse("https://a.com/").unwrap(), || {}).is_none());
    }

    #[test]
    fn one_real_request_to_a_local_server() {
        use std::io::{Read, Write};
        let server = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
        let port = server.local_addr().unwrap().port();
        let seen = std::thread::spawn(move || {
            let (mut c, _) = server.accept().unwrap();
            let mut buf = [0u8; 2048];
            let n = c.read(&mut buf).unwrap();
            c.write_all(b"HTTP/1.1 302 Found\r\nLocation: https://work.example/a?b=1\r\nContent-Length: 0\r\n\r\n").unwrap();
            String::from_utf8_lossy(&buf[..n]).into_owned()
        });
        let link = Link::parse(&format!("http://127.0.0.1:{port}/s/abc?x=1#frag")).unwrap();
        let (host, _, path) = target(&link).unwrap();
        let to = get(&host, port, false, &path, PER_HOP);
        assert_eq!(to.as_deref(), Some("https://work.example/a?b=1"));
        assert!(seen.join().unwrap().starts_with("GET /s/abc?x=1 HTTP/1.1"));
    }

    #[test]
    fn a_plain_http_link_is_asked_over_https() {
        use std::io::Read;
        let server = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
        let port = server.local_addr().unwrap().port();
        let seen = std::thread::spawn(move || {
            let (mut c, _) = server.accept().unwrap();
            let mut first = [0u8; 1];
            c.read_exact(&mut first).unwrap();
            first[0]
        });
        let link = Link::parse(&format!("http://127.0.0.1:{port}/s/abc")).unwrap();
        let (host, to, path) = target(&link).unwrap();
        assert_eq!((host.as_str(), to, path.as_str()), ("127.0.0.1", 443, "/s/abc"));
        // The same request on the test's port: what arrives is a TLS handshake.
        assert_eq!(get(&host, port, true, &path, PER_HOP), None);
        assert_eq!(seen.join().unwrap(), 0x16);
    }

    #[test]
    fn asks_the_host_that_was_checked() {
        // Read a second time as "has a `://`", this would name other.example.
        let odd = "https:url.uk.m.mimecastprotect.com/s/abc?u=://other.example";
        let link = Link::parse(odd).unwrap();
        let (host, port, path) = target(&link).unwrap();
        assert_eq!(host, "url.uk.m.mimecastprotect.com");
        assert_eq!((port, path.as_str()), (443, "/s/abc?u=://other.example"));
    }

    #[test]
    fn a_redirect_off_the_list_is_never_asked() {
        for to in [
            "https://evil.example/x",
            "http://evilmimecastprotect.com/x",
            "https://mimecastprotect.com.evil.example/x",
            "https://a.mimecastprotect.com@evil.example/x",
            "https://evil.example\\@a.mimecastprotect.com/x",
            "https:evil.example/x?u=://a.mimecastprotect.com",
        ] {
            let asked = RefCell::new(Vec::new());
            let found = follow(M, |link, _| {
                asked.borrow_mut().push(link.url().to_owned());
                Some(to.to_owned())
            });
            assert_eq!(*asked.borrow(), [M], "{to}");
            assert_eq!(found.as_deref(), Some(to));
        }
    }
}
