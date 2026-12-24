//! fnmatch-style globbing: `*`, `?`, `[abc]`, `[a-z]`, `[!x]`.
//!
//! Case-insensitive, because the first version used Python's fnmatch on
//! Windows and saved rules were written against that behaviour. A pattern is
//! matched left to right, going back only to the last `*`, so a hostile
//! pattern or a very long link cannot make it blow up.

enum Token {
    Char(char),
    Any,
    Star,
    Class {
        negate: bool,
        ranges: Vec<(char, char)>,
    },
}

fn tokens(pattern: &str) -> Vec<Token> {
    let p: Vec<char> = pattern.to_lowercase().chars().collect();
    let mut out = Vec::with_capacity(p.len());
    let mut i = 0;
    while i < p.len() {
        match p[i] {
            '*' => {
                if !matches!(out.last(), Some(Token::Star)) {
                    out.push(Token::Star);
                }
            }
            '?' => out.push(Token::Any),
            '[' => {
                // A bracket that is never closed is an ordinary character.
                if let Some(len) = class_end(&p[i..]) {
                    out.push(class(&p[i + 1..i + len]));
                    i += len;
                } else {
                    out.push(Token::Char('['));
                }
            }
            c => out.push(Token::Char(c)),
        }
        i += 1;
    }
    out
}

/// Index of the `]` that closes the class starting at `p[0]`. A `]` straight
/// after the opening (or after a negation) is a member, not the end.
fn class_end(p: &[char]) -> Option<usize> {
    let mut i = 1;
    if matches!(p.get(i), Some('!' | '^')) {
        i += 1;
    }
    if p.get(i) == Some(&']') {
        i += 1;
    }
    p.iter().skip(i).position(|&c| c == ']').map(|at| at + i)
}

fn class(body: &[char]) -> Token {
    let negate = matches!(body.first(), Some('!' | '^'));
    let set = if negate { &body[1..] } else { body };
    let mut ranges = Vec::new();
    let mut i = 0;
    while i < set.len() {
        if i + 2 < set.len() && set[i + 1] == '-' {
            ranges.push((set[i], set[i + 2]));
            i += 3;
        } else {
            ranges.push((set[i], set[i]));
            i += 1;
        }
    }
    Token::Class { negate, ranges }
}

impl Token {
    fn takes(&self, c: char) -> bool {
        match self {
            Token::Char(x) => *x == c,
            Token::Any => true,
            Token::Star => false,
            Token::Class { negate, ranges } => {
                ranges.iter().any(|&(a, b)| a <= c && c <= b) != *negate
            }
        }
    }
}

pub fn glob_match(pattern: &str, text: &str) -> bool {
    let p = tokens(pattern);
    let t: Vec<char> = text.to_lowercase().chars().collect();
    let (mut pi, mut ti) = (0, 0);
    let mut retry: Option<(usize, usize)> = None;
    while ti < t.len() {
        match p.get(pi) {
            Some(Token::Star) => {
                retry = Some((pi + 1, ti));
                pi += 1;
            }
            Some(token) if token.takes(t[ti]) => {
                pi += 1;
                ti += 1;
            }
            _ => match retry {
                Some((after_star, from)) => {
                    retry = Some((after_star, from + 1));
                    pi = after_star;
                    ti = from + 1;
                }
                None => return false,
            },
        }
    }
    p[pi..].iter().all(|t| matches!(t, Token::Star))
}

/// Whether `pattern` uses any wildcard at all.
pub fn is_glob(pattern: &str) -> bool {
    tokens(pattern).iter().any(|t| !matches!(t, Token::Char(_)))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn globs() {
        for (p, t, want) in [
            ("github.com", "github.com", true),
            ("github.com", "gist.github.com", false),
            ("*.github.com", "gist.github.com", true),
            ("*", "anything", true),
            ("*", "", true),
            ("", "", true),
            ("", "x", false),
            (
                "*://*.atlassian.net/browse/*",
                "https://x.atlassian.net/browse/AB-1",
                true,
            ),
            (
                "*://*.atlassian.net/browse/*",
                "https://x.atlassian.net/wiki/AB-1",
                false,
            ),
            ("GitHub.com", "github.com", true),
            ("a?c", "abc", true),
            ("a?c", "ac", false),
            ("item[0-9]", "item7", true),
            ("item[0-9]", "itemx", false),
            ("item[!0-9]", "itemx", true),
            ("item[^0-9]", "item7", false),
            ("a[bc", "a[bc", true),
            ("a[]b]c", "a]c", true),
        ] {
            assert_eq!(glob_match(p, t), want, "{p} vs {t}");
        }
    }

    /// The recursive matcher the app shipped with, kept as the reference.
    fn old(p: &[char], t: &[char]) -> bool {
        if p.is_empty() {
            return t.is_empty();
        }
        match p[0] {
            '*' => (0..=t.len()).any(|i| old(&p[1..], &t[i..])),
            '?' => !t.is_empty() && old(&p[1..], &t[1..]),
            '[' => {
                if t.is_empty() {
                    return false;
                }
                let Some(close) = class_end(p) else {
                    return t[0] == '[' && old(&p[1..], &t[1..]);
                };
                let mut set = &p[1..close];
                let mut negate = false;
                if !set.is_empty() && (set[0] == '!' || set[0] == '^') {
                    negate = true;
                    set = &set[1..];
                }
                let mut hit = false;
                let mut i = 0;
                while i < set.len() {
                    if i + 2 < set.len() && set[i + 1] == '-' {
                        hit |= t[0] >= set[i] && t[0] <= set[i + 2];
                        i += 3;
                    } else {
                        hit |= t[0] == set[i];
                        i += 1;
                    }
                }
                hit != negate && old(&p[close + 1..], &t[1..])
            }
            c => !t.is_empty() && t[0] == c && old(&p[1..], &t[1..]),
        }
    }

    #[test]
    fn same_answers_as_the_old_matcher() {
        // Small alphabet, so random patterns hit often. xorshift: no crate.
        let mut seed = 0x9e37_79b9_7f4a_7c15u64;
        let mut next = move |n: usize| {
            seed ^= seed << 13;
            seed ^= seed >> 7;
            seed ^= seed << 17;
            (seed % n as u64) as usize
        };
        let (pc, tc) = (
            ['a', 'b', '*', '?', '[', ']', '!', '-', '^', 'c'],
            ['a', 'b', 'c', '[', ']', '-', '!'],
        );
        let mut hits = 0;
        for _ in 0..200_000 {
            let p: String = (0..next(9)).map(|_| pc[next(pc.len())]).collect();
            let t: String = (0..next(7)).map(|_| tc[next(tc.len())]).collect();
            let want = old(
                &p.chars().collect::<Vec<_>>(),
                &t.chars().collect::<Vec<_>>(),
            );
            assert_eq!(glob_match(&p, &t), want, "{p:?} vs {t:?}");
            hits += want as u32;
        }
        assert!(hits > 5_000, "too few matches to mean anything: {hits}");
    }

    #[test]
    fn no_blow_up() {
        let started = std::time::Instant::now();
        assert!(!glob_match(
            &"*a".repeat(60),
            &"a".repeat(50).replace("aa", "ab").repeat(40)
        ));
        assert!(!glob_match(
            &format!("{}b", "*a".repeat(30)),
            &"a".repeat(5_000)
        ));
        assert!(started.elapsed().as_millis() < 2_000);
    }
}
