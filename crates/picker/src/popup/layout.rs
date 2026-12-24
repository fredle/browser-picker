//! Where everything goes. Sizes come from measuring the text itself, so
//! nothing overlaps in any language, at any scaling or text size: text wraps,
//! or ends in an ellipsis, and the window grows to hold it.

use super::model::{Id, Model};

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Rect {
    pub x: i32,
    pub y: i32,
    pub w: i32,
    pub h: i32,
}

impl Rect {
    pub fn new(x: i32, y: i32, w: i32, h: i32) -> Rect {
        Rect { x, y, w, h }
    }

    pub fn right(self) -> i32 {
        self.x + self.w
    }

    pub fn bottom(self) -> i32 {
        self.y + self.h
    }

    pub fn contains(self, x: i32, y: i32) -> bool {
        x >= self.x && x < self.right() && y >= self.y && y < self.bottom()
    }

    pub fn intersect(self, o: Rect) -> Rect {
        let (x, y) = (self.x.max(o.x), self.y.max(o.y));
        Rect::new(
            x,
            y,
            (self.right().min(o.right()) - x).max(0),
            (self.bottom().min(o.bottom()) - y).max(0),
        )
    }

    pub fn moved(self, dy: i32) -> Rect {
        Rect {
            y: self.y + dy,
            ..self
        }
    }

    pub fn inset(self, by: i32) -> Rect {
        Rect::new(
            self.x + by,
            self.y + by,
            (self.w - 2 * by).max(0),
            (self.h - 2 * by).max(0),
        )
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum Font {
    Caption,
    Body,
    Strong,
    Host,
    HostStrong,
    /// Symbols; the text is a code point of the icon font.
    Icon,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Tone {
    Text,
    Dim,
    Accent,
}

/// How large text comes out; a window's fonts, or made up in tests.
pub trait Measure {
    fn width(&self, font: Font, text: &str) -> i32;
    fn height(&self, font: Font) -> i32;
}

/// Pixels per 1/96 inch, and Windows' "text size" on top for text.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Scale {
    pub dpi: u32,
    pub text: f32,
}

impl Scale {
    pub fn px(self, n: i32) -> i32 {
        (n * self.dpi as i32 + 48) / 96
    }
}

#[derive(Clone, Debug)]
pub struct Line {
    pub x: i32,
    pub y: i32,
    pub text: String,
    pub font: Font,
    pub tone: Tone,
}

/// One thing on screen: what it is, where, and its text.
#[derive(Clone, Debug)]
pub struct Placed {
    pub id: Id,
    pub rect: Rect,
    pub lines: Vec<Line>,
}

#[derive(Clone, Debug, Default)]
pub struct Parts {
    pub avatar: Rect,
    /// The number to press; the first ten rows have one.
    pub key: Option<Rect>,
    pub private: Option<Rect>,
}

#[derive(Clone, Debug)]
pub struct Layout {
    pub size: (i32, i32),
    pub items: Vec<Placed>,
    /// Rows as if the list were scrolled to the top.
    pub rows: Vec<(Placed, Parts)>,
    /// The part of the window rows are visible in.
    pub list: Rect,
    pub content: i32,
    pub tick: Rect,
    /// Height of the line above the footer.
    pub divider: i32,
    pub scale: Scale,
}

const MARGIN: i32 = 16;

impl Layout {
    pub fn max_scroll(&self) -> i32 {
        (self.content - self.list.h).max(0)
    }

    /// The scroll position nearest `now` that shows row `i` whole.
    pub fn reveal(&self, i: usize, now: i32) -> i32 {
        let Some((row, _)) = self.rows.get(i) else {
            return 0;
        };
        let top = row.rect.y - self.list.y;
        now.min(top)
            .max(top + row.rect.h - self.list.h)
            .clamp(0, self.max_scroll())
    }

    pub fn thumb(&self, scroll: i32) -> Option<Rect> {
        let max = self.max_scroll();
        (max > 0).then(|| {
            let h = (self.list.h * self.list.h / self.content).max(self.scale.px(24));
            let y = self.list.y + (self.list.h - h) * scroll / max;
            let w = self.scale.px(10);
            Rect::new(self.size.0 - w, y, w, h)
        })
    }

    pub fn hit(&self, x: i32, y: i32, scroll: i32) -> Option<Id> {
        if self.thumb(scroll).is_some_and(|t| t.contains(x, y)) {
            return Some(Id::Thumb);
        }
        if self.list.contains(x, y) {
            let y = y + scroll;
            let (row, parts) = self.rows.iter().find(|(r, _)| r.rect.contains(x, y))?;
            let Id::Row(i) = row.id else { return None };
            return Some(if parts.private.is_some_and(|p| p.contains(x, y)) {
                Id::Private(i)
            } else {
                row.id
            });
        }
        self.items
            .iter()
            .find(|p| p.rect.contains(x, y))
            .map(|p| p.id)
    }

    /// Where something is now, and whether any of it can be seen.
    pub fn rect_of(&self, id: Id, scroll: i32) -> Option<(Rect, bool)> {
        let in_list = |r: Rect| {
            let r = r.moved(-scroll);
            (r, r.intersect(self.list).h > 0)
        };
        match id {
            Id::List => (!self.rows.is_empty()).then_some((self.list, true)),
            Id::Row(i) => self.rows.get(i).map(|(r, _)| in_list(r.rect)),
            Id::Private(i) => self.rows.get(i).and_then(|(_, p)| p.private).map(in_list),
            Id::Thumb => self.thumb(scroll).map(|r| (r, true)),
            _ => self
                .items
                .iter()
                .find(|p| p.id == id)
                .map(|p| (p.rect, true)),
        }
    }
}

/// Lays the popup out to fit a work area of `room`.
pub fn layout(m: &Model, measure: &dyn Measure, scale: Scale, room: (i32, i32)) -> Layout {
    // Rows give way first; on a very small screen with very large text the
    // hint goes, then the note about a rule, then all but the first message.
    let mut out = arrange(m, measure, scale, room, 0);
    for less in 1..=3 {
        if out.size.1 <= room.1 {
            break;
        }
        out = arrange(m, measure, scale, room, less);
    }
    out
}

fn arrange(m: &Model, measure: &dyn Measure, scale: Scale, room: (i32, i32), less: u8) -> Layout {
    let px = |n| scale.px(n);
    let line_height = |f| measure.height(f);
    let w = ((px(384) as f32 * (1.0 + (scale.text - 1.0) * 0.6)) as i32).min(room.0);
    let (left, inner) = (px(MARGIN), w - 2 * px(MARGIN));
    let mut items: Vec<Placed> = Vec::new();
    let text = |x, y, text: String, font, tone| Line {
        x,
        y,
        text,
        font,
        tone,
    };
    let paragraph = |x: i32,
                     y: i32,
                     words: &str,
                     font: Font,
                     tone,
                     width: i32,
                     max: usize|
     -> (Vec<Line>, i32) {
        let h = measure.height(font);
        let lines: Vec<Line> = wrap(measure, font, words, width, max)
            .into_iter()
            .enumerate()
            .map(|(i, words)| text(x, y + i as i32 * h, words, font, tone))
            .collect();
        let bottom = y + lines.len() as i32 * h;
        (lines, bottom)
    };

    // The top line: what this is, how many wait, and the way out.
    let small = line_height(Font::Caption);
    let button = px(28).max(line_height(Font::Icon) + px(8)).max(small);
    let top = px(8);
    let close = Rect::new(w - px(8) - button, top, button, button);
    items.push(icon(measure, Id::Close, close, "\u{e8bb}"));
    let caption_y = top + (button - small) / 2;
    let mut end = close.x - px(6);
    if let Some(words) = m.more_text() {
        let ww = measure.width(Font::Caption, &words);
        let words = fit(measure, Font::Caption, &words, inner / 2);
        let ww = ww.min(inner / 2);
        items.push(Placed {
            id: Id::More,
            rect: Rect::new(end - ww, caption_y, ww, small),
            lines: vec![text(
                end - ww,
                caption_y,
                words,
                Font::Caption,
                Tone::Accent,
            )],
        });
        end -= ww + px(10);
    }
    let words = fit(measure, Font::Caption, m.texts.open_link_in, end - left);
    items.push(Placed {
        id: Id::Title,
        rect: Rect::new(left, caption_y, end - left, small),
        lines: vec![text(left, caption_y, words, Font::Caption, Tone::Dim)],
    });

    // Room for a symbol in front of text; symbols grow with the text too.
    let sign_width = measure.width(Font::Icon, "\u{e713}").max(px(16));

    // Where the link goes.
    let mut y = top + button + px(2);
    let host_height = line_height(Font::HostStrong);
    items.push(Placed {
        id: Id::Host,
        rect: Rect::new(left, y, inner, host_height),
        lines: host_line(m, measure, left, y, inner),
    });
    y += host_height;
    let fits = measure.width(Font::Caption, &m.address.rest) <= inner
        && m.address.host.len()
            == items
                .last()
                .map_or(0, |p| p.lines.iter().map(|l| l.text.len()).sum());
    let side = if fits && !m.expanded { 0 } else { button };
    if !m.address.rest.is_empty() || side > 0 {
        let (lines, bottom) = if m.expanded {
            paragraph(
                left,
                y + px(2),
                &m.address.full,
                Font::Caption,
                Tone::Dim,
                inner - side,
                8,
            )
        } else {
            paragraph(
                left,
                y + px(2),
                &m.address.rest,
                Font::Caption,
                Tone::Dim,
                inner - side,
                1,
            )
        };
        let bottom = bottom.max(y + px(2) + small);
        if side > 0 {
            let at = Rect::new(
                w - px(8) - button,
                y + px(2) + (small - button) / 2,
                button,
                button,
            );
            // May not reach up into the host's line.
            let at = Rect {
                y: at.y.max(y),
                ..at
            };
            items.push(icon(
                measure,
                Id::Expand,
                at,
                if m.expanded { "\u{e70e}" } else { "\u{e70d}" },
            ));
            y = bottom.max(at.bottom());
        } else {
            y = bottom;
        }
        let height = bottom - lines.first().map_or(bottom, |l| l.y);
        items.push(Placed {
            id: Id::Path,
            rect: Rect::new(left, bottom - height, inner - side, height),
            lines,
        });
    }
    if less < 3
        && let Some(note) = m.note()
    {
        let (lines, bottom) =
            paragraph(left, y + px(4), &note, Font::Caption, Tone::Text, inner, 3);
        items.push(Placed {
            id: Id::Note,
            rect: Rect::new(left, y + px(4), inner, bottom - y - px(4)),
            lines,
        });
        y = bottom;
    }
    y += px(10);

    for (i, strip) in m
        .strips()
        .iter()
        .take(if less < 3 { 9 } else { 1 })
        .enumerate()
    {
        let (pad, arrow) = (px(10), if strip.settings { px(20) } else { 0 });
        let mark = sign_width + px(8);
        let (mut lines, bottom) = paragraph(
            left + pad + mark,
            y + px(8),
            &strip.text,
            Font::Body,
            Tone::Text,
            inner - 2 * pad - mark - arrow,
            4,
        );
        let rect = Rect::new(left, y, inner, bottom + px(8) - y);
        let sign = if strip.error { "\u{e783}" } else { "\u{e946}" };
        lines.push(centred(
            measure,
            sign,
            Rect::new(left + pad, y + px(8), sign_width, line_height(Font::Body)),
            Tone::Accent,
        ));
        if strip.settings {
            lines.push(centred(
                measure,
                "\u{e76c}",
                Rect::new(rect.right() - pad - px(12), y, px(12), rect.h),
                Tone::Dim,
            ));
        }
        items.push(Placed {
            id: Id::Strip(i),
            rect,
            lines,
        });
        y = rect.bottom() + px(8);
    }

    // The list takes its place once the height of the rest is known.
    let list_y = y;
    let mut below: Vec<Placed> = Vec::new();
    let mut y = 0;
    let mut tick = Rect::default();
    if !m.rows.is_empty() {
        let body = line_height(Font::Body);
        tick = Rect::new(
            left + px(4),
            y + px(8) + (body - px(18)) / 2,
            px(18),
            px(18),
        );
        let x = tick.right() + px(10);
        let width = left + inner - x - px(4);
        let (lines, bottom) = paragraph(
            x,
            y + px(8),
            &always_line(m, measure, width),
            Font::Body,
            Tone::Text,
            width,
            3,
        );
        below.push(Placed {
            id: Id::Always,
            rect: Rect::new(left - px(4), y, inner + px(8), bottom + px(8) - y),
            lines,
        });
        y = bottom + px(8);
        if less < 2
            && let Some(note) = m.rule_note()
        {
            let (lines, bottom) =
                paragraph(x, y - px(4), &note, Font::Caption, Tone::Dim, width, 4);
            below.push(Placed {
                id: Id::RuleNote,
                rect: Rect::new(x, y, width, bottom - y),
                lines,
            });
            y = bottom + px(6);
        }
    }
    y += px(4);
    let mut divider = y;
    y += px(6);
    let high = line_height(Font::Body) + px(12);
    let mut x = px(8);
    let mut buttons = vec![
        (
            Id::Copy,
            if m.copied { "\u{e73e}" } else { "\u{e8c8}" },
            if m.copied {
                m.texts.copied
            } else {
                m.texts.copy_link
            },
        ),
        (Id::Rules, "\u{e713}", m.texts.rules_button),
    ];
    if m.update {
        buttons.push((Id::Update, "\u{e896}", m.texts.update_ready));
    }
    for (id, sign, words) in buttons {
        let words = fit(measure, Font::Body, words, w - px(16) - sign_width - px(26));
        let mut wide = measure.width(Font::Body, &words);
        if id == Id::Copy {
            // As wide as either wording, so nothing moves when it changes.
            wide = wide
                .max(measure.width(Font::Body, m.texts.copied))
                .max(measure.width(Font::Body, m.texts.copy_link));
        }
        let wide = (wide + sign_width + px(26)).min(w - px(16));
        if x + wide > w - px(8) && x > px(8) {
            x = px(8);
            y += high;
        }
        let rect = Rect::new(x, y, wide, high);
        let tone = if id == Id::Update {
            Tone::Accent
        } else {
            Tone::Text
        };
        below.push(Placed {
            id,
            rect,
            lines: vec![
                centred(
                    measure,
                    sign,
                    Rect::new(x + px(8), y, sign_width, high),
                    tone,
                ),
                text(x + sign_width + px(16), y + px(6), words, Font::Body, tone),
            ],
        });
        x += wide;
    }
    y += high;
    if less < 1 && !m.rows.is_empty() {
        let (lines, bottom) = paragraph(
            left,
            y + px(4),
            m.texts.hint_shift,
            Font::Caption,
            Tone::Dim,
            inner,
            2,
        );
        below.push(Placed {
            id: Id::Hint,
            rect: Rect::new(left, y + px(4), inner, bottom - y - px(4)),
            lines,
        });
        y = bottom + px(4);
    }
    y += px(8);

    let row_height = px(48).max(line_height(Font::Strong) + small + px(12));
    let content = row_height * m.rows.len() as i32;
    let spare = room.1 - list_y - y;
    // Half a row at the end says that there is more.
    let most = (row_height * 17 / 2).min(spare / row_height * row_height + row_height / 2);
    let most = if most > spare {
        most - row_height
    } else {
        most
    };
    let list_height = content.min(most.max(row_height));
    let list = Rect::new(px(8), list_y, w - px(16), list_height);
    let rows = (0..m.rows.len())
        .map(|i| {
            row(
                m,
                measure,
                scale,
                i,
                Rect::new(list.x, list_y + i as i32 * row_height, list.w, row_height),
            )
        })
        .collect();
    let down = list_y + list_height;
    for p in &mut below {
        p.rect = p.rect.moved(down);
        p.lines.iter_mut().for_each(|l| l.y += down);
    }
    tick = tick.moved(down);
    divider += down;
    items.extend(below);
    Layout {
        size: (w, down + y),
        items,
        rows,
        list,
        content,
        tick,
        divider,
        scale,
    }
}

fn row(m: &Model, measure: &dyn Measure, scale: Scale, i: usize, rect: Rect) -> (Placed, Parts) {
    let px = |n| scale.px(n);
    let r = &m.rows[i];
    let middle = |size: i32| rect.y + (rect.h - size) / 2;
    let avatar = Rect::new(rect.x + px(12), middle(px(32)), px(32), px(32));
    // Every row keeps the same columns, with or without a button in them.
    let button = px(32);
    let private = Rect::new(
        rect.right() - px(4) - button,
        middle(button),
        button,
        button,
    );
    let cap = px(20).max(measure.height(Font::Caption) + px(4));
    let key = Rect::new(private.x - px(6) - cap, middle(cap), cap, cap);
    let x = avatar.right() + px(12);
    let width = key.x - px(8) - x;
    let (name, detail) = (measure.height(Font::Strong), measure.height(Font::Caption));
    let mut y = middle(if r.detail.is_empty() {
        name
    } else {
        name + detail
    });
    let mut lines = vec![Line {
        x,
        y,
        text: fit(measure, Font::Strong, &r.name, width),
        font: Font::Strong,
        tone: Tone::Text,
    }];
    if !r.detail.is_empty() {
        y += name;
        lines.push(Line {
            x,
            y,
            text: fit(measure, Font::Caption, &r.detail, width),
            font: Font::Caption,
            tone: Tone::Dim,
        });
    }
    let parts = Parts {
        avatar,
        key: (i < 10).then_some(key),
        private: r.choice.private.map(|_| private),
    };
    (
        Placed {
            id: Id::Row(i),
            rect,
            lines,
        },
        parts,
    )
}

/// The host on one line, its owner's part strong. When it is too long the
/// front goes: the end is what says whose site it is.
fn host_line(m: &Model, measure: &dyn Measure, x: i32, y: i32, width: i32) -> Vec<Line> {
    let (sub, main) = m.address.host.split_at(m.address.main.start);
    let main = fit_end(measure, Font::HostStrong, main, width);
    let left = width - measure.width(Font::HostStrong, &main);
    let sub = if main.starts_with('\u{2026}') {
        String::new()
    } else {
        fit_end(measure, Font::Host, sub, left)
    };
    let at = x + measure.width(Font::Host, &sub);
    let base = measure.height(Font::HostStrong) - measure.height(Font::Host);
    let mut out = Vec::new();
    if !sub.is_empty() {
        out.push(Line {
            x,
            y: y + base,
            text: sub,
            font: Font::Host,
            tone: Tone::Dim,
        });
    }
    out.push(Line {
        x: at,
        y,
        text: main,
        font: Font::HostStrong,
        tone: Tone::Text,
    });
    out
}

/// "Always open ... here", with the front of a long host left out so that it
/// takes two lines at most.
fn always_line(m: &Model, measure: &dyn Measure, width: i32) -> String {
    let whole = m.always_text(&m.site);
    if wrap(measure, Font::Body, &whole, width, 9).len() <= 2 {
        return whole;
    }
    m.always_text(&fit_end(measure, Font::Body, &m.site, width))
}

fn icon(measure: &dyn Measure, id: Id, rect: Rect, sign: &str) -> Placed {
    Placed {
        id,
        rect,
        lines: vec![centred(measure, sign, rect, Tone::Dim)],
    }
}

pub fn centred(measure: &dyn Measure, sign: &str, rect: Rect, tone: Tone) -> Line {
    let (w, h) = (measure.width(Font::Icon, sign), measure.height(Font::Icon));
    Line {
        x: rect.x + (rect.w - w) / 2,
        y: rect.y + (rect.h - h) / 2,
        text: sign.into(),
        font: Font::Icon,
        tone,
    }
}

// ── Fitting text ──────────────────────────────────────────────────────────

/// How many bytes of `text` fit in `width`, at a character boundary.
fn fitting(measure: &dyn Measure, font: Font, text: &str, width: i32) -> usize {
    // No line on any screen holds more characters than this.
    let ends: Vec<usize> = text
        .char_indices()
        .map(|(i, c)| i + c.len_utf8())
        .take(1000)
        .collect();
    let n = ends.partition_point(|&end| measure.width(font, &text[..end]) <= width);
    if n == 0 { 0 } else { ends[n - 1] }
}

/// `text`, or its beginning and an ellipsis.
pub fn fit(measure: &dyn Measure, font: Font, text: &str, width: i32) -> String {
    if measure.width(font, text) <= width {
        return text.to_owned();
    }
    let n = fitting(measure, font, text, width - measure.width(font, "\u{2026}"));
    format!("{}\u{2026}", text[..n].trim_end())
}

/// `text`, or an ellipsis and its end.
fn fit_end(measure: &dyn Measure, font: Font, text: &str, width: i32) -> String {
    if measure.width(font, text) <= width {
        return text.to_owned();
    }
    let starts: Vec<usize> = text.char_indices().map(|(i, _)| i).collect();
    let n = starts
        .partition_point(|&s| measure.width(font, &format!("\u{2026}{}", &text[s..])) > width);
    starts.get(n).map_or_else(String::new, |&s| {
        format!("\u{2026}{}", text[s..].trim_start_matches('.'))
    })
}

/// Breaks text into lines, at most `max`, the last one shortened if need be.
/// Chinese, Japanese and Korean break anywhere, and so does a word longer
/// than a line.
pub fn wrap(measure: &dyn Measure, font: Font, text: &str, width: i32, max: usize) -> Vec<String> {
    let wide = |c: char| matches!(c as u32, 0x2e80..=0x9fff | 0xac00..=0xd7af | 0xf900..=0xfaff | 0xff00..=0xffef);
    let clings = |c: char| {
        "\u{3001}\u{3002}\u{ff0c}\u{ff0e}\u{ff1a}\u{ff1b}\u{ff01}\u{ff1f}\u{300d}\u{300f}\u{ff09}\u{30fc}\u{3063}\u{3083}\u{3085}\u{3087}".contains(c)
    };
    let mut out: Vec<String> = Vec::new();
    for mut rest in text.lines() {
        loop {
            rest = rest.trim_start();
            if out.len() + 1 == max {
                out.push(fit(measure, font, rest, width));
                return out;
            }
            let n = fitting(measure, font, rest, width);
            if n == rest.len() {
                out.push(rest.to_owned());
                break;
            }
            let next = rest[n..].chars().next().unwrap_or(' ');
            let last = rest[..n].chars().next_back();
            let mut cut =
                if next == ' ' || (!clings(next) && (wide(next) || last.is_some_and(wide))) {
                    n
                } else {
                    // After a space, or between two wide characters.
                    let mut before = None;
                    let mut best = None;
                    for (i, c) in rest[..n].char_indices() {
                        if c == ' '
                            || (before.is_some_and(|b| wide(b) || wide(c))
                                && !clings(c)
                                && before != Some(' '))
                        {
                            best = Some(i);
                        }
                        before = Some(c);
                    }
                    best.unwrap_or(n)
                };
            if cut == 0 {
                // Not even one character fits: show it anyway.
                cut = rest.chars().next().map_or(rest.len(), char::len_utf8);
            }
            out.push(rest[..cut].trim_end().to_owned());
            rest = &rest[cut..];
            if rest.trim().is_empty() {
                break;
            }
        }
    }
    out
}

// ── On the screen ─────────────────────────────────────────────────────────

/// Next to the pointer and inside its monitor's work area: below and to the
/// right if there is room, otherwise on the other side, never under it.
pub fn place(pointer: (i32, i32), size: (i32, i32), work: Rect, gap: i32) -> (i32, i32) {
    let side = |at: i32, size: i32, from: i32, to: i32| {
        if at + gap + size <= to {
            (at + gap, true)
        } else if at - gap - size >= from {
            (at - gap - size, true)
        } else {
            ((to - size).max(from), false)
        }
    };
    let (x, clear) = side(pointer.0, size.0, work.x, work.right());
    let (mut y, _) = side(pointer.1, size.1, work.y, work.bottom());
    if clear {
        // Beside the pointer already: rather slide than jump above it.
        y = (pointer.1 + gap).min(work.bottom() - size.1).max(work.y);
    }
    (x, y)
}

/// Keeps a window that changed size inside the work area, moving it no more
/// than that takes.
pub fn keep_inside(at: (i32, i32), size: (i32, i32), work: Rect) -> (i32, i32) {
    (
        at.0.min(work.right() - size.0).max(work.x),
        at.1.min(work.bottom() - size.1).max(work.y),
    )
}

#[cfg(test)]
pub mod tests {
    use super::super::model::sample_model;
    use super::*;
    use crate::i18n::texts;
    use crate::popup::keys::Key;
    use browser_picker_core::lang::Lang;
    use browser_picker_core::launch::LaunchError;

    /// Wide characters one em, others a little over half.
    pub struct Fake(pub Scale);

    impl Fake {
        fn em(&self, font: Font) -> f32 {
            let size = match font {
                Font::Caption => 12,
                Font::Host | Font::HostStrong => 20,
                Font::Icon => 14,
                _ => 14,
            };
            self.0.px(size) as f32 * if font == Font::Icon { 1.0 } else { self.0.text }
        }
    }

    impl Measure for Fake {
        fn width(&self, font: Font, text: &str) -> i32 {
            text.chars()
                .map(|c| self.em(font) * if c as u32 >= 0x2e80 { 1.0 } else { 0.56 })
                .sum::<f32>()
                .ceil() as i32
        }
        fn height(&self, font: Font) -> i32 {
            (self.em(font) * 1.36).ceil() as i32
        }
    }

    pub fn scales() -> Vec<Scale> {
        [
            (96, 1.0),
            (120, 1.0),
            (144, 1.0),
            (192, 1.0),
            (96, 2.25),
            (144, 1.5),
        ]
        .map(|(dpi, text)| Scale { dpi, text })
        .to_vec()
    }

    /// Every text there is, at its most crowded.
    pub fn crowded(lang: Lang, count: usize) -> Model {
        let mut m = sample_model(
            texts(lang),
            "https://eur01.safelinks.protection.outlook.com/?url=https%3A%2F%2Fsome.very.long.subdomain.of.an.example.co.uk%2Fa%2Flong%2Fpath%2Fthat%2Fgoes%2Fon%3Fand%3Don",
            count,
        );
        m.is_default = false;
        m.update = true;
        m.more = 12;
        m.open_failed("Work, Chrome".into(), LaunchError::NotFound("x".into()));
        m
    }

    /// Nothing overlaps, nothing sticks out.
    pub fn check(l: &Layout, measure: &dyn Measure, what: &str) {
        let window = Rect::new(0, 0, l.size.0, l.size.1);
        let inside = |r: Rect, o: Rect| r.intersect(o) == r;
        for (i, p) in l.items.iter().enumerate() {
            assert!(
                inside(p.rect, window),
                "{what}: {:?} {:?} leaves {window:?}",
                p.id,
                p.rect
            );
            assert!(
                p.rect.intersect(l.list).h == 0 || p.rect.intersect(l.list).w == 0,
                "{what}: {:?} is on the list",
                p.id
            );
            for q in &l.items[i + 1..] {
                let both = p.rect.intersect(q.rect);
                assert!(
                    both.w == 0 || both.h == 0,
                    "{what}: {:?} {:?} and {:?} {:?} overlap",
                    p.id,
                    p.rect,
                    q.id,
                    q.rect
                );
            }
        }
        let rows = l.rows.iter().map(|(p, _)| p);
        for p in l.items.iter().chain(rows) {
            for line in &p.lines {
                let r = Rect::new(
                    line.x,
                    line.y,
                    measure.width(line.font, &line.text),
                    measure.height(line.font),
                );
                // Symbols are centred in a box of their own.
                let slack = if line.font == Font::Icon {
                    l.scale.px(4)
                } else {
                    1
                };
                assert!(
                    r.x >= p.rect.x - slack
                        && r.right() <= p.rect.right() + slack
                        && r.y >= p.rect.y - l.scale.px(5)
                        && r.bottom() <= p.rect.bottom() + slack,
                    "{what}: {:?} {r:?} is outside {:?} {:?}",
                    line.text,
                    p.id,
                    p.rect
                );
            }
        }
        for (p, parts) in &l.rows {
            for line in &p.lines {
                let end = line.x + measure.width(line.font, &line.text);
                assert!(
                    end <= parts.key.or(parts.private).map_or(p.rect.right(), |k| k.x),
                    "{what}: {} is under a button",
                    line.text
                );
            }
        }
    }

    #[test]
    fn nothing_overlaps_in_any_language_or_size() {
        for lang in Lang::ALL {
            for scale in scales() {
                for count in [0, 1, 4, 14] {
                    let f = Fake(scale);
                    let mut m = crowded(lang, count);
                    let what = format!("{lang:?} {scale:?} {count}");
                    let l = layout(&m, &f, scale, (4000, 4000));
                    check(&l, &f, &what);
                    m.expanded = true;
                    check(&layout(&m, &f, scale, (4000, 4000)), &f, &what);
                    let m = sample_model(texts(lang), "https://a.test/", count);
                    check(&layout(&m, &f, scale, (4000, 4000)), &f, &what);
                }
            }
        }
    }

    #[test]
    fn a_long_list_scrolls_on_a_small_screen() {
        let scale = Scale { dpi: 96, text: 1.0 };
        let f = Fake(scale);
        let m = sample_model(texts(Lang::En), "https://a.test/x", 30);
        let l = layout(&m, &f, scale, (1366, 728));
        assert!(l.size.1 <= 728 && l.max_scroll() > 0);
        assert!(
            l.list.h % l.rows[0].0.rect.h != 0,
            "a cut row shows there is more"
        );
        let l = layout(&m, &f, scale, (1024, 420));
        assert!(l.size.1 <= 420, "{:?}", l.size);
        assert_eq!(l.reveal(0, 500), 0);
        let end = l.reveal(29, 0);
        assert_eq!(end, l.max_scroll());
        let (last, seen) = l.rect_of(Id::Row(29), end).unwrap();
        assert!(seen && last.bottom() == l.list.bottom());
        assert!(!l.rect_of(Id::Row(29), 0).unwrap().1);
        assert_eq!(l.hit(last.x + 20, last.y + 5, end), Some(Id::Row(29)));
        assert_eq!(l.thumb(end).unwrap().bottom(), l.list.bottom());
        // Text at 225 % on a laptop still fits.
        let scale = Scale {
            dpi: 144,
            text: 2.25,
        };
        let f = Fake(scale);
        let l = layout(&crowded(Lang::De, 9), &f, scale, (1920, 1040));
        assert!(l.size.1 <= 1040, "{:?}", l.size);
    }

    #[test]
    fn clicks_find_what_is_drawn() {
        let scale = Scale {
            dpi: 144,
            text: 1.0,
        };
        let f = Fake(scale);
        let mut m = crowded(Lang::En, 4);
        m.key(Key::Tab { back: false });
        let l = layout(&m, &f, scale, (4000, 4000));
        for id in m
            .stops()
            .into_iter()
            .chain([Id::Row(1), Id::Private(2), Id::Expand])
        {
            let (r, _) = l.rect_of(id, 0).unwrap();
            let hit = l.hit(r.x + r.w / 2, r.y + r.h / 2, 0);
            assert!(hit == Some(id) || id == Id::List, "{id:?} {hit:?}");
        }
        assert_eq!(l.hit(0, 0, 0), None);
    }

    #[test]
    fn a_long_host_keeps_its_end() {
        let scale = Scale { dpi: 96, text: 1.0 };
        let f = Fake(scale);
        let m = sample_model(
            texts(Lang::En),
            "https://github.com.login.secure.account.verify.now.please.evil.test/x",
            1,
        );
        let l = layout(&m, &f, scale, (4000, 4000));
        let host = l.items.iter().find(|p| p.id == Id::Host).unwrap();
        assert!(host.lines[0].text.starts_with('\u{2026}'));
        assert_eq!(host.lines[1].text, "evil.test");
        assert!(l.rect_of(Id::Expand, 0).is_some(), "the rest can be read");
        let m = sample_model(
            texts(Lang::En),
            &format!("https://{}.test/", "x".repeat(60)),
            1,
        );
        let l = layout(&m, &f, scale, (4000, 4000));
        let host = l.items.iter().find(|p| p.id == Id::Host).unwrap();
        assert!(host.lines.len() == 1 && host.lines[0].text.ends_with("x.test"));
    }

    #[test]
    fn wrapping() {
        let f = Fake(Scale { dpi: 96, text: 1.0 });
        let w = |text: &str, chars: i32, max| wrap(&f, Font::Caption, text, chars * 7, max);
        assert_eq!(w("aa bb cc", 5, 9), ["aa bb", "cc"]);
        assert_eq!(w("aaaaaaaa", 5, 9), ["aaaaa", "aaa"]);
        assert_eq!(w("aa bb cc dd", 5, 1), ["aa b\u{2026}"]);
        assert_eq!(w("a\nb", 5, 9), ["a", "b"]);
        assert_eq!(
            w("\u{65e5}\u{672c}\u{8a9e}\u{3002}\u{65e5}", 6, 9),
            ["\u{65e5}\u{672c}", "\u{8a9e}\u{3002}\u{65e5}"]
        );
        assert_eq!(w("abc", 0, 9), ["a", "b", "c"]);
        assert!(w("", 5, 9).is_empty());
    }

    #[test]
    fn beside_the_pointer_inside_the_work_area() {
        let work = Rect::new(-1920, 0, 1920, 1040);
        let size = (400, 500);
        let at = |x, y| place((x, y), size, work, 12);
        assert_eq!(at(-1500, 100), (-1488, 112));
        assert_eq!(at(-100, 100), (-512, 112), "no room to the right");
        assert_eq!(
            at(-1500, 1000),
            (-1488, 540),
            "slides up beside the pointer"
        );
        assert_eq!(at(-1920, 0), (-1908, 12));
        // A window as wide as the screen can only avoid the pointer by height.
        let wide = place((-900, 900), (1900, 500), work, 12);
        assert_eq!(wide, (-1900, 388));
        for x in (-1920..0).step_by(97) {
            for y in (0..1040).step_by(61) {
                let p = at(x, y);
                let r = Rect::new(p.0, p.1, size.0, size.1);
                assert_eq!(r.intersect(work), r);
                assert!(!r.contains(x, y));
            }
        }
        assert_eq!(keep_inside((-100, 900), size, work), (-400, 540));
        assert_eq!(keep_inside((-1900, 20), size, work), (-1900, 20));
    }
}
