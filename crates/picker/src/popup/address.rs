//! How a link is written in the popup: the host, with the part that says who
//! owns the site picked out, and the rest of the address after it.

use browser_picker_core::link::{Link, ascii_host};
use std::ops::Range;

/// More than fits any window; a link can be megabytes long.
const MAX_SHOWN: usize = 2000;

#[derive(Clone, Debug, Default, PartialEq)]
pub struct Address {
    pub host: String,
    /// The part of `host` that names the owner of the site.
    pub main: Range<usize>,
    /// Port, path and query; empty when there is nothing worth showing.
    pub rest: String,
    /// The whole address, user name and all.
    pub full: String,
}

impl Address {
    pub fn of(link: &Link) -> Address {
        // An international name is shown the way browsers show a suspicious
        // one: `xn--...` cannot be mistaken for the name it imitates.
        let host = ascii_host(link.effective_host());
        let host = if host.contains(':') {
            format!("[{host}]")
        } else {
            plain(&host)
        };
        let known_page = !link.destination().is_some_and(|d| d.host_only);
        let full = if known_page {
            plain(link.effective_url())
        } else {
            format!("https://{host}/")
        };
        let rest = if known_page {
            plain(after_host(link.effective_url()))
        } else {
            String::new()
        };
        Address {
            main: main_domain(&host),
            host,
            rest: if rest == "/" { String::new() } else { rest },
            full,
        }
    }
}

/// Everything after the host name: `:8443/path?query`.
fn after_host(url: &str) -> &str {
    let rest = url
        .split_once(':')
        .map_or(url, |(_, r)| r)
        .trim_start_matches(['/', '\\']);
    let end = rest.find(['/', '\\', '?', '#']).unwrap_or(rest.len());
    let user = rest[..end].rfind('@').map_or(0, |i| i + 1);
    let v6 = rest[user..end].rfind(']').map_or(0, |i| i + 1);
    let from = user + v6;
    rest[from..end]
        .find(':')
        .map_or(&rest[end..], |port| &rest[from + port..])
}

/// Escapes characters that would hide or rearrange what is on screen, and
/// cuts an endless link short.
fn plain(text: &str) -> String {
    let mut out = String::new();
    for (i, c) in text.chars().enumerate() {
        if i == MAX_SHOWN {
            out.push('\u{2026}');
            break;
        }
        let hides = c.is_control()
            || matches!(c, '\u{ad}' | '\u{61c}' | '\u{180e}' | '\u{200b}'..='\u{200f}' | '\u{2028}'..='\u{202f}'
                | '\u{2060}'..='\u{206f}' | '\u{3000}' | '\u{3164}' | '\u{feff}' | '\u{fff0}'..='\u{fff8}');
        if hides {
            for b in c.encode_utf8(&mut [0; 4]).bytes() {
                out.push_str(&format!("%{b:02X}"));
            }
        } else {
            out.push(c);
        }
    }
    out
}

/// Endings under which every name belongs to someone else, besides the
/// one-label ones: countries' own second levels, and hosts where anyone can
/// have a site. A missing one makes the emphasis fall on too little, never on
/// a name the site's owner made up.
const SHARED: &[(&str, &str)] = &[
    ("uk", "co org ac gov ltd plc me net sch nhs police"),
    ("au", "com net org edu gov asn id"),
    ("nz", "co net org ac govt school geek"),
    ("za", "co org ac gov net web"),
    ("jp", "co ne or ac go ad ed gr lg"),
    ("kr", "co or go ac ne re pe"),
    ("cn", "com net org gov edu ac"),
    ("tw", "com net org gov edu idv"),
    ("hk", "com net org gov edu idv"),
    ("sg", "com net org gov edu per"),
    ("my", "com net org gov edu name"),
    ("th", "co or ac go in mi net"),
    ("id", "co or ac go web sch my"),
    ("ph", "com net org gov edu"),
    ("vn", "com net org gov edu"),
    ("in", "co net org ac gov edu res firm gen ind nic"),
    ("pk", "com net org gov edu"),
    ("bd", "com net org gov edu ac"),
    ("lk", "com org gov ac"),
    ("np", "com net org gov edu"),
    ("br", "com net org gov edu blog art eco ind adv jus leg mil"),
    ("ar", "com net org gob gov edu int tur"),
    ("mx", "com net org gob edu"),
    ("co", "com net org gov edu"),
    ("pe", "com net org gob edu"),
    ("ve", "com net org gob co"),
    ("ec", "com net org gob edu fin"),
    ("uy", "com net org gub edu"),
    ("tr", "com net org gov edu bel k12 av dr gen web"),
    ("il", "co org ac gov net muni k12"),
    ("sa", "com net org gov edu"),
    ("ae", "co net org gov ac sch"),
    ("eg", "com net org gov edu"),
    ("ng", "com net org gov edu"),
    ("ke", "co or ac go ne sc"),
    ("gh", "com org gov edu"),
    ("ua", "com net org gov edu in kiev kyiv lviv"),
    ("pl", "com net org gov edu info biz waw"),
    ("es", "com nom org gob edu"),
    ("pt", "com org gov edu"),
    ("it", "gov edu"),
    ("fr", "gouv asso com nom"),
    ("at", "co or ac gv"),
    ("hu", "co org gov"),
    ("gr", "com net org gov edu"),
    ("cy", "com net org gov ac"),
    ("ro", "com org"),
    ("rs", "co org edu gov ac in"),
    ("ru", "com net org pp msk spb"),
    ("com", "blogspot herokuapp firebaseapp azurewebsites"),
    ("app", "web vercel netlify fly"),
    ("dev", "pages workers"),
    ("io", "github gitlab ngrok"),
    ("net", "cloudfront azurewebsites azureedge"),
    ("site", "notion"),
];

fn main_domain(host: &str) -> Range<usize> {
    let whole = 0..host.len();
    // An address in numbers has no owner's name in it.
    if host.starts_with('[')
        || host
            .rsplit('.')
            .next()
            .is_none_or(|l| l.bytes().all(|b| b.is_ascii_digit()))
    {
        return whole;
    }
    let dots: Vec<usize> = host.match_indices('.').map(|(i, _)| i).collect();
    let label = |back: usize| -> &str {
        let end = if back == 0 {
            host.len()
        } else {
            dots[dots.len() - back]
        };
        let start = if back < dots.len() {
            dots[dots.len() - 1 - back] + 1
        } else {
            0
        };
        &host[start..end]
    };
    if dots.len() < 2 {
        return whole;
    }
    let shared = SHARED
        .iter()
        .any(|(top, seconds)| *top == label(0) && seconds.split(' ').any(|s| s == label(1)));
    let labels = if shared { 3 } else { 2 };
    match dots.len().checked_sub(labels) {
        Some(i) => dots[i] + 1..host.len(),
        None => whole,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn shown(url: &str) -> (String, String, String) {
        let a = Address::of(&Link::parse(url).unwrap());
        (a.host.clone(), a.host[a.main].to_owned(), a.rest)
    }

    #[test]
    fn the_owner_is_picked_out() {
        for (url, host, main, rest) in [
            (
                "https://github.com/a/b?c=1#d",
                "github.com",
                "github.com",
                "/a/b?c=1#d",
            ),
            (
                "https://www.github.com/",
                "www.github.com",
                "github.com",
                "",
            ),
            (
                "https://github.com.login.evil.test/x",
                "github.com.login.evil.test",
                "evil.test",
                "/x",
            ),
            ("https://news.bbc.co.uk", "news.bbc.co.uk", "bbc.co.uk", ""),
            ("https://co.uk/", "co.uk", "co.uk", ""),
            ("https://paypal.abc.de/", "paypal.abc.de", "abc.de", ""),
            (
                "https://github.evil.github.io/",
                "github.evil.github.io",
                "evil.github.io",
                "",
            ),
            (
                "http://localhost:3000/x",
                "localhost",
                "localhost",
                ":3000/x",
            ),
            (
                "http://192.168.0.1:8080/",
                "192.168.0.1",
                "192.168.0.1",
                ":8080/",
            ),
            ("http://[::1]:80/a", "[::1]", "[::1]", ":80/a"),
        ] {
            assert_eq!(shown(url), (host.into(), main.into(), rest.into()), "{url}");
        }
    }

    #[test]
    fn tricks_do_not_work() {
        // A user name that looks like a site is not shown as one.
        assert_eq!(shown("https://github.com@evil.test/x").0, "evil.test");
        assert_eq!(
            shown("https://github.com:x@evil.test:8/x"),
            ("evil.test".into(), "evil.test".into(), ":8/x".into())
        );
        assert_eq!(shown(r"https://good.test\@evil.test/x").0, "good.test");
        // Names that imitate others, and names that are already encoded.
        assert!(
            shown("https://\u{433}ithub.com/")
                .0
                .starts_with("xn--ithub-")
        );
        assert_eq!(shown("https://xn--mller-kva.de/").0, "xn--mller-kva.de");
        // Text that would be drawn backwards or not at all.
        assert_eq!(
            shown("https://a.test/x\u{202e}gpj.exe").2,
            "/x%E2%80%AEgpj.exe"
        );
    }

    #[test]
    fn only_the_site_is_known() {
        let link =
            Link::parse("https://url.uk.m.mimecastprotect.com/s/abc?domain=work.example").unwrap();
        let a = Address::of(&link);
        assert_eq!(
            (a.host.as_str(), a.rest.as_str(), a.full.as_str()),
            ("work.example", "", "https://work.example/")
        );
    }

    #[test]
    fn endless_links_are_cut() {
        let link = Link::parse(&format!("https://a.test/{}", "x".repeat(100_000))).unwrap();
        assert!(Address::of(&link).full.chars().count() <= MAX_SHOWN + 1);
    }
}
