//! Links: what counts as a web link, and which host it goes to.
//!
//! The host is read the way a browser reads it (WHATWG URL rules for http and
//! https), because a rule must judge the site the browser will really open:
//! `https://good.com\@evil.com` goes to good.com, not evil.com.

use crate::wrapped;

/// Why an argument is not something we would ever hand to a browser.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum LinkError {
    Empty,
    /// Not http or https (including flags such as `--foo`).
    NotWeb,
    /// http(s) but with no usable host.
    NoHost,
}

/// A checked http(s) link. The only thing `launch` accepts, so nothing else
/// can reach a browser's command line.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Link {
    url: String,
    host: String,
    destination: Option<Destination>,
}

/// The real address inside a mail filter's or redirector's link.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Destination {
    pub url: String,
    pub host: String,
    /// The wrapper told us only the site, not the page (Mimecast's
    /// `?domain=`): `url` is then just `https://host/`, and only rules that
    /// look at the host may use it.
    pub host_only: bool,
}

impl Link {
    /// Checks `text` and decodes a wrapped destination when the link carries
    /// one. No network.
    pub fn parse(text: &str) -> Result<Link, LinkError> {
        let url = clean(text);
        if url.is_empty() {
            return Err(LinkError::Empty);
        }
        let host = web_host(&url)?;
        let destination = wrapped::decode(&url, &host);
        Ok(Link {
            url,
            host,
            destination,
        })
    }

    /// The link as it was clicked. This, never the destination, is launched.
    pub fn url(&self) -> &str {
        &self.url
    }

    /// Host of the clicked link (lower case, no port, no trailing dot).
    pub fn host(&self) -> &str {
        &self.host
    }

    pub fn destination(&self) -> Option<&Destination> {
        self.destination.as_ref()
    }

    /// The host to show and to make rules for: the destination's if known.
    pub fn effective_host(&self) -> &str {
        self.destination.as_ref().map_or(&self.host, |d| &d.host)
    }

    /// The address to show: the destination's if known in full.
    pub fn effective_url(&self) -> &str {
        match &self.destination {
            Some(d) if !d.host_only => &d.url,
            _ => &self.url,
        }
    }

    /// Whether only the network resolver can tell where this really goes.
    pub fn needs_resolver(&self) -> bool {
        match &self.destination {
            Some(d) => d.host_only || wrapped::is_opaque_wrapper(&d.host),
            None => wrapped::is_opaque_wrapper(&self.host),
        }
    }

    /// Records what the resolver found. Ignored if it is not a web link.
    pub fn set_resolved(&mut self, url: &str) {
        let url = clean(url);
        if let Ok(host) = web_host(&url) {
            self.destination = Some(wrapped::decode(&url, &host).unwrap_or(Destination {
                url,
                host,
                host_only: false,
            }));
        }
    }
}

/// Removes what a browser removes before reading a URL: surrounding control
/// characters and spaces, and tabs and line breaks anywhere.
fn clean(text: &str) -> String {
    text.trim_matches(|c: char| c <= ' ')
        .chars()
        .filter(|c| !matches!(c, '\t' | '\r' | '\n' | '\0'))
        .collect()
}

fn web_host(url: &str) -> Result<String, LinkError> {
    let rest = strip_web_scheme(url).ok_or(LinkError::NotWeb)?;
    // Browsers accept any number of slashes, either way round, after http(s):
    let host = authority_host(rest.trim_start_matches(['/', '\\']));
    if host.is_empty() || host.contains(|c: char| c.is_whitespace() || "/\\@?#%<>|\"".contains(c)) {
        return Err(LinkError::NoHost);
    }
    Ok(host)
}

/// What follows `http:` or `https:` (any case), if that is the scheme.
pub(crate) fn strip_web_scheme(url: &str) -> Option<&str> {
    let (scheme, rest) = url.split_once(':')?;
    (scheme.eq_ignore_ascii_case("http") || scheme.eq_ignore_ascii_case("https")).then_some(rest)
}

/// Host part of any URL or bare `host/path`, lower case, without user info,
/// port, IPv6 brackets or trailing dot. Empty when there is none.
pub fn host_of(url: &str) -> String {
    let rest = match strip_web_scheme(url) {
        Some(rest) if rest.starts_with(['/', '\\']) => rest.trim_start_matches(['/', '\\']),
        _ => url.find("://").map_or(url, |i| &url[i + 3..]),
    };
    authority_host(rest)
}

fn authority_host(rest: &str) -> String {
    let authority = rest.split(['/', '\\', '?', '#']).next().unwrap_or("");
    let host_port = authority.rsplit('@').next().unwrap_or("");
    let host = match host_port.strip_prefix('[') {
        Some(v6) => v6.split(']').next().unwrap_or(""),
        None => host_port.split(':').next().unwrap_or(""),
    };
    let host = if host.contains('%') {
        percent_decode(host)
    } else {
        host.to_owned()
    };
    let host = host.strip_suffix('.').unwrap_or(&host);
    host.to_lowercase()
}

/// Decodes `%41` sequences; anything malformed is kept as it is.
pub(crate) fn percent_decode(text: &str) -> String {
    let bytes = text.as_bytes();
    let hex = |b: u8| (b as char).to_digit(16).map(|d| d as u8);
    let mut out = Vec::with_capacity(bytes.len());
    let mut i = 0;
    while i < bytes.len() {
        if bytes[i] == b'%'
            && let (Some(h), Some(l)) = (
                bytes.get(i + 1).copied().and_then(hex),
                bytes.get(i + 2).copied().and_then(hex),
            )
        {
            out.push(h << 4 | l);
            i += 3;
        } else {
            out.push(bytes[i]);
            i += 1;
        }
    }
    String::from_utf8(out).unwrap_or_else(|e| String::from_utf8_lossy(e.as_bytes()).into_owned())
}

/// Punycode form of an international host name, so `müller.de` and
/// `xn--mller-kva.de` compare equal. ASCII names come back unchanged.
pub fn ascii_host(host: &str) -> String {
    if host.is_ascii() {
        return host.to_owned();
    }
    let wide: Vec<u16> = host.encode_utf16().collect();
    let mut buf = [0u16; 512];
    let n = unsafe { windows::Win32::Globalization::IdnToAscii(0, &wide, Some(&mut buf)) };
    if n > 0 {
        String::from_utf16_lossy(&buf[..n as usize]).to_lowercase()
    } else {
        host.to_owned()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn hosts() {
        for (url, host) in [
            ("https://github.com/foo/bar", "github.com"),
            ("http://Example.COM", "example.com"),
            ("https://user:pw@host.dev:8443/x", "host.dev"),
            ("https://a@b@host.dev/x", "host.dev"),
            ("https://[::1]:8080/x", "::1"),
            ("https://[2001:DB8::1]/", "2001:db8::1"),
            ("github.com/foo", "github.com"),
            ("localhost:3000/x", "localhost"),
            ("https://host.dev./x", "host.dev"),
            ("https://good.com\\@evil.com/x", "good.com"),
            ("https:\\\\good.com\\x", "good.com"),
            ("https://git%68ub.com/", "github.com"),
            ("https://a.com?x=@b.com", "a.com"),
            ("https://a.com#@b.com", "a.com"),
            ("", ""),
        ] {
            assert_eq!(host_of(url), host, "{url}");
        }
    }

    #[test]
    fn only_web_links_parse() {
        for ok in [
            "https://a.com",
            "HTTP://A.com/x",
            "  https://a.com/x \r\n",
            "https:a.com",
            "https:///a.com/x",
            "http://localhost:3000",
            "http://[::1]/",
        ] {
            assert!(Link::parse(ok).is_ok(), "{ok}");
        }
        for (bad, why) in [
            ("", LinkError::Empty),
            ("   ", LinkError::Empty),
            ("--incognito", LinkError::NotWeb),
            ("-https://a.com", LinkError::NotWeb),
            ("file:///C:/x.html", LinkError::NotWeb),
            ("javascript:alert(1)", LinkError::NotWeb),
            ("chrome://settings", LinkError::NotWeb),
            ("ms-settings:defaultapps", LinkError::NotWeb),
            ("C:\\x\\https://a.com", LinkError::NotWeb),
            ("github.com", LinkError::NotWeb),
            ("https://", LinkError::NoHost),
            ("https://?x", LinkError::NoHost),
            ("https:// a.com", LinkError::NoHost),
            ("https://a.com%2F.b.com", LinkError::NoHost),
        ] {
            assert_eq!(Link::parse(bad), Err(why), "{bad}");
        }
    }

    #[test]
    fn a_link_is_cleaned_like_a_browser_does() {
        let l = Link::parse(" https://a.com/x\ny ").unwrap();
        assert_eq!(l.url(), "https://a.com/xy");
    }

    #[test]
    fn international_names() {
        assert_eq!(ascii_host("müller.de"), "xn--mller-kva.de");
        assert_eq!(ascii_host("plain.de"), "plain.de");
    }

    #[test]
    fn resolver_result_is_checked() {
        let mut l = Link::parse("https://url.uk.m.mimecastprotect.com/s/abc").unwrap();
        assert!(l.needs_resolver());
        l.set_resolved("file:///c:/x");
        assert!(l.destination().is_none());
        l.set_resolved("https://work.example/page");
        assert_eq!(l.effective_host(), "work.example");
        assert_eq!(l.url(), "https://url.uk.m.mimecastprotect.com/s/abc");
        assert!(!l.needs_resolver());
    }
}
