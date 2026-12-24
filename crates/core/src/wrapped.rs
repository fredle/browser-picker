//! Mail filters and redirectors that carry the real address in their own
//! link: read it out, offline.
//!
//! Only used to choose a rule and to show where a link goes. The link that is
//! opened is always the original one, so the mail filter still checks the
//! click.

use crate::link::{Destination, host_of, percent_decode, strip_web_scheme};

/// Wrappers whose links are opaque: only their server knows the destination.
/// The network resolver talks to these hosts and no others.
const RESOLVABLE: &[&str] = &[
    "mimecastprotect.com",
    "safelinks.protection.outlook.com",
    "urldefense.com",
    "urldefense.proofpoint.com",
    "linkprotect.cudasvc.com",
    "clicktime.symantec.com",
];

/// `host` is `domain` or a subdomain of it.
pub(crate) fn under(host: &str, domain: &str) -> bool {
    host.strip_suffix(domain)
        .is_some_and(|rest| rest.is_empty() || rest.ends_with('.'))
}

/// Whether this host belongs to the resolver's fixed list.
pub fn is_opaque_wrapper(host: &str) -> bool {
    RESOLVABLE.iter().any(|d| under(host, d))
}

/// The address inside a wrapped link, following wrappers inside wrappers.
/// `None` for an ordinary link or one that does not say.
pub fn decode(url: &str, host: &str) -> Option<Destination> {
    let mut found = decode_once(url, host)?;
    for _ in 0..3 {
        if found.host_only {
            break;
        }
        match decode_once(&found.url, &found.host) {
            Some(inner) => found = inner,
            None => break,
        }
    }
    Some(found)
}

fn decode_once(url: &str, host: &str) -> Option<Destination> {
    let path = path_of(url);
    let q = |name: &str| query(url, name);
    let inner = if under(host, "safelinks.protection.outlook.com")
        || under(host, "safelinks.protection.office365.us")
        || (host == "statics.teams.cdn.office.net" && path.contains("/safelinks/"))
    {
        q("url")
    } else if under(host, "urldefense.proofpoint.com")
        || under(host, "urldefense.com")
        || under(host, "urldefense.us")
    {
        if let Some(v3) = path.find("/v3/__") {
            // v3 puts the address in the path, `?` and all.
            let from = url.find("/v3/__").unwrap_or(v3) + "/v3/__".len();
            proofpoint_v3(&url[from..])
        } else if path.starts_with("/v2/") {
            raw_query(url, "u").map(|u| percent_decode(&u.replace('-', "%").replace('_', "/")))
        } else if path.starts_with("/v1/") {
            q("u")
        } else {
            None
        }
    } else if under(host, "linkprotect.cudasvc.com") {
        q("a")
    } else if under(host, "clicktime.symantec.com") {
        q("u")
    } else if under(host, "protection.sophos.com") {
        q("u")
            .and_then(|u| base64(&u))
            .and_then(|b| String::from_utf8(b).ok())
    } else if host == "secure-web.cisco.com" {
        // /<token>/https%3A%2F%2Fsite%2Fpath
        path.splitn(3, '/').nth(2).map(percent_decode)
    } else if under(host, "mimecastprotect.com") {
        // Newer Mimecast links name the site, not the page.
        let site = host_of(&q("domain")?);
        return web(&format!("https://{site}/"), true);
    } else if under(host, "slack-redir.net") {
        q("url")
    } else if path == "/url" && google(host) {
        q("url").or_else(|| q("q"))
    } else if path == "/l.php"
        && matches!(
            host,
            "l.facebook.com" | "lm.facebook.com" | "l.instagram.com"
        )
    {
        q("u")
    } else if under(host, "linkedin.com") && (path == "/safety/go" || path == "/redir/redirect") {
        q("url")
    } else {
        None
    };
    web(&inner?, false)
}

/// Accepts a decoded address only if it is itself a web link.
fn web(url: &str, host_only: bool) -> Option<Destination> {
    let url: String = url.trim().chars().filter(|c| !c.is_control()).collect();
    strip_web_scheme(&url)?;
    let host = host_of(&url);
    let ok =
        !host.is_empty() && !host.contains(|c: char| c.is_whitespace() || "/\\@?#%".contains(c));
    ok.then_some(Destination {
        url,
        host,
        host_only,
    })
}

/// The endings of Google's own domains: `google.<xx>` or `google.com`,
/// `google.com.<xx>`, `google.co.<xx>`. A shape test would also take google.xyz.
const GOOGLE: &str = "com cat ad ae al am as at az ba be bf bg bi bj bs bt by ca cd cf cg ch ci \
    cl cm cn cv cz de dj dk dm dz ee es fi fm fr ga ge gg gl gm gr gy hn hr ht hu ie im iq is it \
    je jo kg ki kz la li lk lt lu lv md me mg mk ml mn mu mv mw ne nl no nr nu pl pn ps pt ro rs \
    ru rw sc se sh si sk sm sn so sr st td tg tl tm tn to tt vu ws";
const GOOGLE_COM: &str = "af ag ai ar au bd bh bn bo br bz co cu cy do ec eg et fj gh gi gt hk jm kh \
    kw lb ly mm mt mx my na ng ni np om pa pe pg ph pk pr py qa sa sb sg sl sv tj tr tw ua uy vc \
    vn";
const GOOGLE_CO: &str = "ao bw ck cr id il in jp ke kr ls ma mz nz th tz ug uk uz ve vi za zm zw";

fn google(host: &str) -> bool {
    let host = host.strip_prefix("www.").unwrap_or(host);
    host.strip_prefix("google.").is_some_and(|end| {
        let (list, end) = if let Some(cc) = end.strip_prefix("com.") {
            (GOOGLE_COM, cc)
        } else if let Some(cc) = end.strip_prefix("co.") {
            (GOOGLE_CO, cc)
        } else {
            (GOOGLE, end)
        };
        list.split_ascii_whitespace().any(|known| known == end)
    })
}

fn after_host(url: &str) -> &str {
    let rest = strip_web_scheme(url)
        .unwrap_or(url)
        .trim_start_matches(['/', '\\']);
    rest.find(['/', '?', '#']).map_or("", |i| &rest[i..])
}

fn path_of(url: &str) -> &str {
    after_host(url).split(['?', '#']).next().unwrap_or("")
}

fn raw_query<'a>(url: &'a str, name: &str) -> Option<&'a str> {
    let (_, query) = after_host(url).split_once('?')?;
    // `&amp;` appears when a mail's HTML was copied as text.
    query.split('#').next()?.split('&').find_map(|pair| {
        let pair = pair.strip_prefix("amp;").unwrap_or(pair);
        let (key, value) = pair.split_once('=')?;
        (key.eq_ignore_ascii_case(name) && !value.is_empty()).then_some(value)
    })
}

fn query(url: &str, name: &str) -> Option<String> {
    raw_query(url, name).map(percent_decode)
}

/// Proofpoint's v3 format: `<address with * for each replaced character>__;
/// <base64 of those characters>!...`. `**X` stands for a run whose length
/// is given by X.
fn proofpoint_v3(rest: &str) -> Option<String> {
    let (body, tail) = rest.split_once("__;")?;
    let removed = String::from_utf8(base64(tail.split('!').next()?)?).ok()?;
    let mut removed = removed.chars();
    // Mail gateways fold "//" to "/" on the way through.
    let mut address = percent_decode(body);
    if let Some(i) = address.find(":/")
        && !address[i + 2..].starts_with('/')
    {
        address.insert(i + 1, '/');
    }
    const RUNS: &str = "ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789-_";
    let mut out = String::with_capacity(address.len());
    let mut chars = address.chars().peekable();
    while let Some(c) = chars.next() {
        if c != '*' {
            out.push(c);
        } else if chars.peek() == Some(&'*') {
            chars.next();
            let run = RUNS.find(chars.next()?)? + 2;
            for _ in 0..run {
                out.push(removed.next()?);
            }
        } else {
            out.push(removed.next()?);
        }
    }
    Some(out)
}

/// Base64, either alphabet, padding optional.
fn base64(text: &str) -> Option<Vec<u8>> {
    let mut out = Vec::with_capacity(text.len() * 3 / 4);
    let (mut acc, mut bits) = (0u32, 0);
    for b in text.bytes() {
        let v = match b {
            b'A'..=b'Z' => b - b'A',
            b'a'..=b'z' => b - b'a' + 26,
            b'0'..=b'9' => b - b'0' + 52,
            b'+' | b'-' => 62,
            b'/' | b'_' => 63,
            b'=' => continue,
            _ => return None,
        };
        acc = (acc << 6 | v as u32) & 0xff_ffff;
        bits += 6;
        if bits >= 8 {
            bits -= 8;
            out.push((acc >> bits) as u8);
        }
    }
    Some(out)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn dest(url: &str) -> Option<String> {
        decode(url, &host_of(url)).map(|d| d.url)
    }

    #[test]
    fn safelinks() {
        assert_eq!(
            dest("https://eur01.safelinks.protection.outlook.com/?url=https%3A%2F%2Fwww.example.com%2Fa%3Fb%3D1%26c%3D2&data=05%7C01%7Cx&sdata=abc%3D&reserved=0").as_deref(),
            Some("https://www.example.com/a?b=1&c=2")
        );
        assert_eq!(
            dest("https://EUR01.safelinks.protection.outlook.com/ap/w-59584e83/?url=https%3A%2F%2Fcontoso.sharepoint.com%2Fx&amp;data=1").as_deref(),
            Some("https://contoso.sharepoint.com/x")
        );
        assert_eq!(
            dest("https://statics.teams.cdn.office.net/evergreen-assets/safelinks/1/atp-safelinks.html?url=https%3A%2F%2Fa.example%2F&locale=en").as_deref(),
            Some("https://a.example/")
        );
        // Not theirs, or nothing usable inside.
        assert_eq!(
            dest("https://safelinks.protection.outlook.com.evil.net/?url=https%3A%2F%2Fa.com"),
            None
        );
        assert_eq!(
            dest("https://eur01.safelinks.protection.outlook.com/?data=1"),
            None
        );
        assert_eq!(
            dest("https://eur01.safelinks.protection.outlook.com/?url=javascript%3Aalert(1)"),
            None
        );
        assert_eq!(
            dest("https://eur01.safelinks.protection.outlook.com/?url=file%3A%2F%2F%2Fc%3A%2Fx"),
            None
        );
    }

    #[test]
    fn proofpoint() {
        assert_eq!(
            dest("https://urldefense.proofpoint.com/v2/url?u=https-3A__www.example.com_a-2Db_c-3Fd-3D1&d=DwMFaQ&c=x&r=y").as_deref(),
            Some("https://www.example.com/a-b/c?d=1")
        );
        assert_eq!(
            dest("https://urldefense.proofpoint.com/v1/url?u=http://www.example.com/x&k=abc")
                .as_deref(),
            Some("http://www.example.com/x")
        );
        assert_eq!(
            dest("https://urldefense.com/v3/__https://www.example.com/path?x=1__;!!abc!def$")
                .as_deref(),
            Some("https://www.example.com/path?x=1")
        );
        // Two single replacements (#, +) and a folded slash.
        assert_eq!(
            dest("https://urldefense.com/v3/__https:/example.com/a*b*c__;Iys!!abc!def$").as_deref(),
            Some("https://example.com/a#b+c")
        );
        // A run: `**B` is three characters ("###").
        assert_eq!(
            dest("https://urldefense.com/v3/__https://example.com/a**Bz__;IyMj!!abc!def$")
                .as_deref(),
            Some("https://example.com/a###z")
        );
        // Damaged: more stars than characters.
        assert_eq!(
            dest("https://urldefense.com/v3/__https://example.com/a*b*c__;Iw!!abc$"),
            None
        );
        assert_eq!(dest("https://urldefense.com/v3/nonsense"), None);
    }

    #[test]
    fn others_that_say_where_they_go() {
        for (url, want) in [
            (
                "https://linkprotect.cudasvc.com/url?a=https%3a%2f%2fexample.com%2fx&c=E,1,abc",
                "https://example.com/x",
            ),
            (
                "https://clicktime.symantec.com/3Abc?u=https%3A%2F%2Fexample.com%2Fx",
                "https://example.com/x",
            ),
            (
                "https://eu-west-1.protection.sophos.com?d=example.com&u=aHR0cHM6Ly9leGFtcGxlLmNvbS94&i=1",
                "https://example.com/x",
            ),
            (
                "https://secure-web.cisco.com/1abcDEF-_/https%3A%2F%2Fexample.com%2Fx",
                "https://example.com/x",
            ),
            (
                "https://www.google.com/url?sa=t&url=https%3A%2F%2Fexample.com%2F&usg=1",
                "https://example.com/",
            ),
            (
                "https://www.google.co.uk/url?q=https://example.com/",
                "https://example.com/",
            ),
            (
                "https://slack-redir.net/link?url=https%3A%2F%2Fexample.com",
                "https://example.com",
            ),
            (
                "https://l.facebook.com/l.php?u=https%3A%2F%2Fexample.com%2F&h=1",
                "https://example.com/",
            ),
        ] {
            assert_eq!(dest(url).as_deref(), Some(want), "{url}");
        }
        for plain in [
            "https://www.google.com/search?q=https://x.com",
            "https://github.com/?url=https://x.com",
            "https://google.evil.com/url?q=https://x.com",
        ] {
            assert_eq!(dest(plain), None, "{plain}");
        }
    }

    #[test]
    fn only_googles_own_endings() {
        let via = |host: &str| dest(&format!("https://{host}/url?q=https://example.com/"));
        for host in [
            "google.com", "www.google.de", "google.co.uk", "google.com.au", "google.co.jp",
            "google.cat", "google.com.vn",
        ] {
            assert!(via(host).is_some(), "{host}");
        }
        for host in [
            "google.xyz", "google.top", "www.google.xyz", "google.com.xyz", "google.co.top",
            "google.app", "google.dev", "google.de.com", "google.",
        ] {
            assert_eq!(via(host), None, "{host}");
        }
    }

    #[test]
    fn mimecast_names_only_the_site() {
        let url =
            "https://url.uk.m.mimecastprotect.com/s/JLznCqly3cJLE7qU?domain=click.example.co.uk";
        let d = decode(url, &host_of(url)).unwrap();
        assert!(d.host_only);
        assert_eq!(d.host, "click.example.co.uk");
        assert_eq!(dest("https://url.uk.m.mimecastprotect.com/s/abc"), None);
    }

    #[test]
    fn wrappers_inside_wrappers() {
        assert_eq!(
            dest("https://eur01.safelinks.protection.outlook.com/?url=https%3A%2F%2Furldefense.com%2Fv3%2F__https%3A%2F%2Fexample.com%2Fx__%3B!!a!b%24&data=1").as_deref(),
            Some("https://example.com/x")
        );
    }

    #[test]
    fn resolver_hosts() {
        assert!(is_opaque_wrapper("url.uk.m.mimecastprotect.com"));
        assert!(is_opaque_wrapper("mimecastprotect.com"));
        assert!(is_opaque_wrapper("eur01.safelinks.protection.outlook.com"));
        assert!(!is_opaque_wrapper("mimecastprotect.com.evil.net"));
        assert!(!is_opaque_wrapper("notmimecastprotect.com"));
        assert!(!is_opaque_wrapper("github.com"));
    }
}
