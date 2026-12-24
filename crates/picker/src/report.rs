//! Plain-text reports for `--check` and `--status`, in English on purpose:
//! they are for bug reports. This is a windowed program, so the text only
//! appears when redirected: `browser_picker.exe --check <URL> > out.txt`.

use browser_picker_core::browsers::{self, Roots, is_hidden};
use browser_picker_core::link::Link;
use browser_picker_core::rules;
use browser_picker_core::store::Store;
use browser_picker_core::{bypass, launch};
use std::fmt::Write as _;
use std::io::Write as _;

pub fn print(text: &str) {
    let _ = std::io::stdout().write_all(text.as_bytes());
}

/// What would happen to a link, without opening anything.
pub fn check(text: &str, store: &Store, roots: &Roots) -> String {
    let mut out = String::new();
    let _ = write_check(&mut out, text, store, roots);
    out
}

fn write_check(out: &mut String, text: &str, store: &Store, roots: &Roots) -> std::fmt::Result {
    let loaded = store.rules();
    let settings = store.settings();
    let catalog = browsers::discover(roots, &settings.value);

    writeln!(out, "url:    {text}")?;
    match (Link::parse(text), rules::explain(text, &loaded.value)) {
        (Ok(link), Ok(explained)) => {
            writeln!(out, "domain: {}", link.host())?;
            if let Some(to) = &explained.destination {
                writeln!(out, "inside: {to}")?;
            }
            writeln!(
                out,
                "bypass: hold {} at click time to skip rules (held now: {})",
                bypass::KEY_NAME,
                bypass::held()
            )?;
            match explained.winner {
                None => writeln!(out, "rule:   none\naction: show picker")?,
                Some(m) => {
                    let t = &m.rule.target;
                    writeln!(
                        out,
                        "rule:   [{}] {} -> browser={} dir={:?} private={}",
                        m.rule.kind.as_str(),
                        m.rule.pattern,
                        t.browser,
                        t.dir,
                        t.private
                    )?;
                    writeln!(
                        out,
                        "why:    rule {} of {}, {:?}{}",
                        m.index + 1,
                        loaded.value.len(),
                        m.why,
                        if m.on_destination {
                            ", on the address inside"
                        } else {
                            ""
                        }
                    )?;
                    if !explained.also.is_empty() {
                        let later: Vec<String> =
                            explained.also.iter().map(|i| (i + 1).to_string()).collect();
                        writeln!(out, "also:   matched later by rule {}", later.join(", "))?;
                    }
                    match browsers::resolve(t, roots, || settings.value.clone()) {
                        Ok(o) => {
                            let label = catalog.choice(t).map_or_else(|| t.key(), |c| c.label());
                            writeln!(out, "action: launch {label} without showing a window")?;
                            writeln!(
                                out,
                                "        \"{}\" {}",
                                o.exe.display(),
                                launch::arguments(&o, &link)
                            )?;
                        }
                        Err(missing) => writeln!(
                            out,
                            "action: show picker (rule matched but its {missing:?} is gone)"
                        )?,
                    }
                }
            }
        }
        (Err(e), _) | (_, Err(e)) => {
            writeln!(out, "action: refuse, this is not a web link ({e:?})")?
        }
    }

    writeln!(out, "\ndata:   {}", store.dir().display())?;
    for (file, issue) in [("rules", &loaded.issue), ("settings", &settings.issue)] {
        if let Some(issue) = issue {
            writeln!(out, "        problem with {file}: {issue:?}")?;
        }
    }
    let all = catalog.all();
    writeln!(out, "\n{} profiles discovered:", all.len())?;
    for (i, c) in all.iter().enumerate() {
        writeln!(
            out,
            "  {}. {:<28} browser={} dir={:<12} private={} photo={}{}",
            i + 1,
            c.label(),
            c.target.browser,
            c.target.dir.as_deref().unwrap_or("-"),
            c.private.map_or("-", |p| p.name),
            c.picture.is_some(),
            if is_hidden(&c.target, &settings.value) {
                " hidden"
            } else {
                ""
            }
        )?;
    }
    Ok(())
}
