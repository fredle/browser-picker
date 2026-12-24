//! Drawing, with GDI for text (it finds a font for every script by itself)
//! and a few lines of our own for smooth round shapes, into a bitmap that is
//! copied to the window in one go.

use super::layout::{Font, Layout, Line, Measure, Placed, Rect, Scale, Tone, centred};
use super::model::{Id, Model};
use super::theme::{Palette, Rgb, mix};
use std::sync::Arc;
use windows::Win32::Foundation::{COLORREF, SIZE};
use windows::Win32::Graphics::Gdi::*;
use windows::Win32::UI::WindowsAndMessaging::{
    NONCLIENTMETRICSW, SPI_GETNONCLIENTMETRICS, SystemParametersInfoW,
};
use windows::core::HSTRING;

/// A square picture, premultiplied BGRA, top row first.
#[derive(Clone, Debug, PartialEq)]
pub struct Bitmap {
    pub size: i32,
    pub pixels: Vec<[u8; 4]>,
}

/// What a row shows once it has been read.
#[derive(Clone, Debug, Default)]
pub struct Face {
    pub photo: Option<Arc<Bitmap>>,
    pub browser: Option<Arc<Bitmap>>,
}

// ── Fonts ─────────────────────────────────────────────────────────────────

pub struct Fonts {
    dc: HDC,
    fonts: [HFONT; 6],
}

impl Fonts {
    pub fn new(scale: Scale) -> Fonts {
        let mut metrics = NONCLIENTMETRICSW {
            cbSize: size_of::<NONCLIENTMETRICSW>() as u32,
            ..Default::default()
        };
        unsafe {
            let _ = SystemParametersInfoW(
                SPI_GETNONCLIENTMETRICS,
                metrics.cbSize,
                Some((&raw mut metrics).cast()),
                Default::default(),
            );
        }
        // The font of Windows' own messages suits the language it runs in.
        let face = &metrics.lfMessageFont.lfFaceName;
        let face = String::from_utf16_lossy(
            &face[..face.iter().position(|&c| c == 0).unwrap_or(face.len())],
        );
        let face = if face.is_empty() {
            "Segoe UI".to_owned()
        } else {
            face
        };
        let strong = if face == "Segoe UI" {
            "Segoe UI Semibold".to_owned()
        } else {
            face.clone()
        };
        let make = |face: &str, size: i32, weight: i32, text: f32| unsafe {
            CreateFontW(
                -((size as f32 * scale.dpi as f32 / 96.0 * text).round() as i32),
                0,
                0,
                0,
                weight,
                0,
                0,
                0,
                DEFAULT_CHARSET,
                OUT_DEFAULT_PRECIS,
                CLIP_DEFAULT_PRECIS,
                DEFAULT_QUALITY,
                0,
                &HSTRING::from(face),
            )
        };
        let t = scale.text;
        Fonts {
            dc: unsafe { CreateCompatibleDC(None) },
            fonts: [
                make(&face, 12, 400, t),
                make(&face, 14, 400, t),
                make(&strong, 14, 600, t),
                make(&face, 20, 400, t),
                make(&strong, 20, 600, t),
                make("Segoe MDL2 Assets", 14, 400, 1.0 + (t - 1.0) / 2.0),
            ],
        }
    }

    fn get(&self, font: Font) -> HFONT {
        self.fonts[font as usize]
    }
}

impl Drop for Fonts {
    fn drop(&mut self) {
        unsafe {
            let _ = DeleteDC(self.dc);
            for f in self.fonts {
                let _ = DeleteObject(f.into());
            }
        }
    }
}

impl Measure for Fonts {
    fn width(&self, font: Font, text: &str) -> i32 {
        if text.is_empty() {
            return 0;
        }
        let wide: Vec<u16> = text.encode_utf16().take(4000).collect();
        let mut size = SIZE::default();
        unsafe {
            SelectObject(self.dc, self.get(font).into());
            let _ = GetTextExtentPoint32W(self.dc, &wide, &mut size);
        }
        size.cx
    }

    fn height(&self, font: Font) -> i32 {
        let mut m = TEXTMETRICW::default();
        unsafe {
            SelectObject(self.dc, self.get(font).into());
            let _ = GetTextMetricsW(self.dc, &mut m);
        }
        m.tmHeight
    }
}

// ── The bitmap ────────────────────────────────────────────────────────────

pub struct Canvas {
    pub dc: HDC,
    bitmap: HBITMAP,
    old: HGDIOBJ,
    bits: *mut [u8; 4],
    pub w: i32,
    pub h: i32,
    clip: Rect,
}

impl Canvas {
    pub fn new(w: i32, h: i32) -> Option<Canvas> {
        let (w, h) = (w.max(1), h.max(1));
        let info = BITMAPINFO {
            bmiHeader: BITMAPINFOHEADER {
                biSize: size_of::<BITMAPINFOHEADER>() as u32,
                biWidth: w,
                biHeight: -h,
                biPlanes: 1,
                biBitCount: 32,
                ..Default::default()
            },
            ..Default::default()
        };
        unsafe {
            let dc = CreateCompatibleDC(None);
            let mut bits = std::ptr::null_mut();
            let Ok(bitmap) = CreateDIBSection(Some(dc), &info, DIB_RGB_COLORS, &mut bits, None, 0)
            else {
                let _ = DeleteDC(dc);
                return None;
            };
            let old = SelectObject(dc, bitmap.into());
            SetBkMode(dc, TRANSPARENT);
            Some(Canvas {
                dc,
                bitmap,
                old,
                bits: bits.cast(),
                w,
                h,
                clip: Rect::new(0, 0, w, h),
            })
        }
    }

    pub fn pixels(&mut self) -> &mut [[u8; 4]] {
        unsafe {
            // GDI draws when it likes; not after this.
            let _ = GdiFlush();
            std::slice::from_raw_parts_mut(self.bits, (self.w * self.h) as usize)
        }
    }

    fn clip(&mut self, to: Option<Rect>) {
        self.clip = to
            .unwrap_or_default()
            .intersect(Rect::new(0, 0, self.w, self.h));
        unsafe {
            SelectClipRgn(self.dc, None);
            match to {
                Some(r) => {
                    IntersectClipRect(self.dc, r.x, r.y, r.right(), r.bottom());
                }
                None => self.clip = Rect::new(0, 0, self.w, self.h),
            }
        }
    }

    /// Runs over the pixels of `area`, mixing in a colour as `cover` says.
    fn shade(&mut self, area: Rect, color: Rgb, cover: impl Fn(f32, f32) -> f32) {
        let (area, w) = (area.intersect(self.clip), self.w);
        let pixels = self.pixels();
        for y in area.y..area.bottom() {
            for x in area.x..area.right() {
                let c = cover(x as f32 + 0.5, y as f32 + 0.5).clamp(0.0, 1.0);
                if c > 0.0 {
                    let p = &mut pixels[(y * w + x) as usize];
                    let m = mix([p[2], p[1], p[0]], color, c);
                    *p = [m[2], m[1], m[0], 255];
                }
            }
        }
    }

    pub fn fill(&mut self, r: Rect, color: Rgb) {
        self.shade(r, color, |_, _| 1.0);
    }

    pub fn round(&mut self, r: Rect, radius: i32, color: Rgb) {
        self.shade(r, color, |x, y| 0.5 - distance(r, radius as f32, x, y));
    }

    /// An outline just inside `r`.
    pub fn ring(&mut self, r: Rect, radius: i32, thick: f32, color: Rgb) {
        self.shade(r, color, |x, y| {
            let d = distance(r, radius as f32, x, y);
            (0.5 - d).min(0.5 + d + thick)
        });
    }

    pub fn picture(&mut self, at: Rect, b: &Bitmap, circle: bool) {
        let (area, w, radius) = (at.intersect(self.clip), self.w, at.w as f32 / 2.0);
        let pixels = self.pixels();
        for y in area.y..area.bottom() {
            for x in area.x..area.right() {
                // Made for this size, so the nearest pixel is the pixel.
                let (sx, sy) = ((x - at.x) * b.size / at.w, (y - at.y) * b.size / at.h);
                let from = b.pixels[(sy * b.size + sx) as usize];
                let cover = if circle {
                    (0.5 - distance(at, radius, x as f32 + 0.5, y as f32 + 0.5)).clamp(0.0, 1.0)
                } else {
                    1.0
                };
                let keep = 1.0 - from[3] as f32 / 255.0 * cover;
                let p = &mut pixels[(y * w + x) as usize];
                for i in 0..3 {
                    p[i] = (p[i] as f32 * keep + from[i] as f32 * cover)
                        .round()
                        .min(255.0) as u8;
                }
            }
        }
    }

    pub fn text(&mut self, fonts: &Fonts, line: &Line, dy: i32, color: Rgb) {
        let wide: Vec<u16> = line.text.encode_utf16().take(4000).collect();
        unsafe {
            SelectObject(self.dc, fonts.get(line.font).into());
            SetTextColor(
                self.dc,
                COLORREF(u32::from_le_bytes([color[0], color[1], color[2], 0])),
            );
            let _ = TextOutW(self.dc, line.x, line.y + dy, &wide);
        }
    }
}

impl Drop for Canvas {
    fn drop(&mut self) {
        unsafe {
            SelectObject(self.dc, self.old);
            let _ = DeleteObject(self.bitmap.into());
            let _ = DeleteDC(self.dc);
        }
    }
}

/// Distance of a point to the edge of a rounded box; negative inside.
fn distance(r: Rect, radius: f32, x: f32, y: f32) -> f32 {
    let (hw, hh) = (r.w as f32 / 2.0, r.h as f32 / 2.0);
    let radius = radius.min(hw).min(hh);
    let dx = (x - r.x as f32 - hw).abs() - (hw - radius);
    let dy = (y - r.y as f32 - hh).abs() - (hh - radius);
    dx.max(0.0).hypot(dy.max(0.0)) + dx.max(dy).min(0.0) - radius
}

// ── The popup ─────────────────────────────────────────────────────────────

/// What only the window knows.
#[derive(Default)]
pub struct View<'a> {
    pub scroll: i32,
    pub hover: Option<Id>,
    pub pressed: Option<Id>,
    pub faces: &'a [Face],
    /// Draw an outline: Windows 10 gives the window none.
    pub outline: bool,
}

pub fn draw(c: &mut Canvas, fonts: &Fonts, p: &Palette, m: &Model, l: &Layout, v: &View) {
    let px = |n| l.scale.px(n);
    c.clip(None);
    c.fill(Rect::new(0, 0, c.w, c.h), p.back);
    let ring_on = |id: Id| m.ring && m.focus == id;
    let lit = |id: Id| v.hover == Some(id) && m.enabled(id);

    // The list first: its cut-off rows must not cover anything.
    c.clip(Some(l.list));
    for (i, (row, parts)) in l.rows.iter().enumerate() {
        let r = row.rect.moved(-v.scroll);
        if r.intersect(l.list).h == 0 {
            continue;
        }
        let selected = i == m.selected;
        let hovered = matches!(v.hover, Some(Id::Row(n) | Id::Private(n)) if n == i);
        let card = Rect::new(r.x, r.y + px(1), r.w, r.h - px(2));
        let back = if selected {
            p.selected
        } else if hovered {
            p.hover
        } else {
            p.back
        };
        if selected || hovered {
            c.round(card, px(5), back);
        }
        if selected && !p.contrast {
            let h = r.h * 2 / 5;
            c.round(
                Rect::new(r.x, r.y + (r.h - h) / 2, px(3), h),
                px(2),
                p.accent,
            );
        } else if hovered && p.contrast {
            c.ring(card, px(5), px(1) as f32, p.selected);
        }
        let (text, dim) = if selected {
            (
                p.on_selected,
                if p.contrast { p.on_selected } else { p.dim },
            )
        } else {
            (p.text, p.dim)
        };
        face(
            c,
            fonts,
            p,
            l,
            m,
            i,
            parts.avatar.moved(-v.scroll),
            v.faces.get(i),
            back,
        );
        for line in &row.lines {
            c.text(
                fonts,
                line,
                -v.scroll,
                if line.tone == Tone::Dim { dim } else { text },
            );
        }
        if let Some(key) = parts.key {
            let key = key.moved(-v.scroll);
            c.ring(
                key,
                px(4),
                px(1) as f32,
                if p.contrast {
                    text
                } else {
                    mix(back, text, 0.3)
                },
            );
            let digit = ((i + 1) % 10).to_string();
            let (w, h) = (
                fonts.width(Font::Caption, &digit),
                fonts.height(Font::Caption),
            );
            let line = Line {
                x: key.x + (key.w - w) / 2,
                y: key.y + (key.h - h) / 2,
                text: digit,
                font: Font::Caption,
                tone: Tone::Dim,
            };
            c.text(fonts, &line, 0, dim);
        }
        if let Some(b) = parts.private {
            let b = b.moved(-v.scroll);
            if lit(Id::Private(i)) {
                c.round(
                    b,
                    px(4),
                    if p.contrast {
                        back
                    } else {
                        mix(back, text, 0.1)
                    },
                );
                if p.contrast {
                    c.ring(b, px(4), px(1) as f32, text);
                }
            }
            let sign = centred(fonts, "\u{ed1a}", b, Tone::Text);
            c.text(
                fonts,
                &sign,
                0,
                if lit(Id::Private(i)) { text } else { dim },
            );
            if ring_on(Id::Private(i)) {
                c.ring(b, px(4), px(2) as f32, text);
            }
        }
        if selected && ring_on(Id::List) {
            c.ring(card, px(5), px(2) as f32, text);
        }
    }
    c.clip(None);
    if let Some(t) = l.thumb(v.scroll) {
        let wide = v.hover == Some(Id::Thumb) || v.pressed == Some(Id::Thumb);
        let w = px(if wide { 5 } else { 3 });
        let bar = Rect::new(t.right() - w - px(2), t.y + px(2), w, t.h - px(4));
        c.round(
            bar,
            w / 2,
            if p.contrast {
                p.text
            } else {
                mix(p.back, p.text, 0.45)
            },
        );
    }

    c.fill(Rect::new(0, l.divider, c.w, px(1)), p.line);
    for item in &l.items {
        draw_item(c, fonts, p, m, l, v, item);
        if ring_on(item.id) {
            c.ring(item.rect, px(4), px(2) as f32, p.text);
        }
    }
    if v.outline {
        c.ring(
            Rect::new(0, 0, c.w, c.h),
            0,
            1.0,
            if p.contrast {
                p.text
            } else {
                mix(p.back, p.text, 0.25)
            },
        );
    }
}

fn draw_item(
    c: &mut Canvas,
    fonts: &Fonts,
    p: &Palette,
    m: &Model,
    l: &Layout,
    v: &View,
    item: &Placed,
) {
    let px = |n| l.scale.px(n);
    let lit = v.hover == Some(item.id) && m.enabled(item.id);
    let mut mark = p.accent;
    match item.id {
        Id::Strip(i) => {
            let error = m.strips().get(i).is_some_and(|s| s.error);
            let back = if error { p.strip_error } else { p.strip };
            let clickable = m.strips().get(i).is_some_and(|s| s.settings);
            c.round(
                item.rect,
                px(5),
                if lit && clickable {
                    mix(back, p.text, 0.06)
                } else {
                    back
                },
            );
            if p.contrast {
                c.ring(item.rect, px(5), px(1) as f32, p.line);
            }
            if error {
                mark = p.error;
            }
        }
        Id::Close | Id::Expand | Id::Copy | Id::Rules | Id::Update | Id::Always if lit => {
            let back = if v.pressed == Some(item.id) {
                mix(p.back, p.text, 0.1)
            } else {
                p.hover
            };
            c.round(item.rect, px(4), back);
            if p.contrast {
                c.ring(item.rect, px(4), px(1) as f32, p.selected);
            }
        }
        _ => {}
    }
    if item.id == Id::Always {
        if m.always {
            c.round(l.tick, px(4), p.accent);
            c.text(
                fonts,
                &centred(fonts, "\u{e73e}", l.tick, Tone::Text),
                0,
                p.on_accent,
            );
        } else {
            let edge = if m.enabled(Id::Always) { p.dim } else { p.line };
            c.ring(l.tick, px(4), px(1) as f32, edge);
        }
    }
    for line in &item.lines {
        let color = match line.tone {
            _ if !m.enabled(item.id) => p.dim,
            Tone::Text => p.text,
            Tone::Dim => p.dim,
            Tone::Accent => mark,
        };
        c.text(fonts, line, 0, color);
    }
}

/// The profile's photo with the browser's icon on its corner, or just the
/// icon; until they are read, a disc with the first letter.
#[allow(clippy::too_many_arguments)]
fn face(
    c: &mut Canvas,
    fonts: &Fonts,
    p: &Palette,
    l: &Layout,
    m: &Model,
    i: usize,
    at: Rect,
    face: Option<&Face>,
    back: Rgb,
) {
    let px = |n| l.scale.px(n);
    match face {
        Some(Face {
            photo: Some(photo),
            browser,
        }) => {
            c.picture(at, photo, true);
            if let Some(icon) = browser {
                let size = px(16);
                let badge = Rect::new(
                    at.right() - size + px(3),
                    at.bottom() - size + px(3),
                    size,
                    size,
                );
                c.round(badge.inset(-px(1)), size, back);
                c.picture(badge, icon, false);
            }
        }
        Some(Face {
            photo: None,
            browser: Some(icon),
        }) => c.picture(at.inset(px(2)), icon, false),
        _ => {
            let name = &m.rows[i].name;
            const DISCS: [Rgb; 6] = [
                [0x3b, 0x6f, 0xb6],
                [0x2f, 0x7d, 0x5b],
                [0xa3, 0x4f, 0x3a],
                [0x7a, 0x52, 0xa8],
                [0x8a, 0x6a, 0x1f],
                [0x4f, 0x5f, 0x78],
            ];
            let n = name.bytes().fold(0usize, |a, b| a * 31 % 9973 + b as usize);
            let (disc, ink) = if p.contrast {
                (p.text, p.back)
            } else {
                (DISCS[n % DISCS.len()], [0xff; 3])
            };
            c.round(at, at.w, disc);
            let letter: String = name.chars().next().unwrap_or('?').to_uppercase().collect();
            let (w, h) = (
                fonts.width(Font::Strong, &letter),
                fonts.height(Font::Strong),
            );
            let line = Line {
                x: at.x + (at.w - w) / 2,
                y: at.y + (at.h - h) / 2,
                text: letter,
                font: Font::Strong,
                tone: Tone::Text,
            };
            c.text(fonts, &line, 0, ink);
        }
    }
}

/// The small window with the longer text.
pub fn draw_tip(c: &mut Canvas, fonts: &Fonts, p: &Palette, lines: &[Line], outline: bool) {
    c.fill(
        Rect::new(0, 0, c.w, c.h),
        if p.contrast {
            p.back
        } else {
            mix(p.back, p.text, 0.05)
        },
    );
    for line in lines {
        c.text(fonts, line, 0, p.text);
    }
    if outline {
        c.ring(Rect::new(0, 0, c.w, c.h), 0, 1.0, p.line);
    }
}

#[cfg(test)]
mod tests {
    use super::super::layout::{
        layout,
        tests::{check, crowded, scales},
    };
    use super::super::model::sample_model;
    use super::super::theme::contrast_palette;
    use super::*;
    use crate::i18n::texts;
    use browser_picker_core::lang::Lang;

    /// The same check as with made-up text sizes, with the real fonts.
    #[test]
    fn nothing_overlaps_with_the_real_fonts() {
        for scale in scales() {
            let fonts = Fonts::new(scale);
            for lang in Lang::ALL {
                let mut m = crowded(lang, 9);
                m.expanded = true;
                let l = layout(&m, &fonts, scale, (6000, 6000));
                check(&l, &fonts, &format!("{lang:?} {scale:?}"));
            }
        }
    }

    fn render(m: &Model, p: &Palette, scale: Scale, room: (i32, i32)) -> Canvas {
        let fonts = Fonts::new(scale);
        let l = layout(m, &fonts, scale, room);
        let mut c = Canvas::new(l.size.0, l.size.1).unwrap();
        draw(
            &mut c,
            &fonts,
            p,
            m,
            &l,
            &View {
                hover: Some(Id::Private(0)),
                ..Default::default()
            },
        );
        c
    }

    #[test]
    fn something_is_drawn_in_the_right_colours() {
        let m = sample_model(texts(Lang::En), "https://www.github.com/a", 4);
        for p in [
            Palette::of(false, [0, 0x67, 0xc0]),
            Palette::of(true, [0, 0x67, 0xc0]),
        ] {
            let mut c = render(
                &m,
                &p,
                Scale {
                    dpi: 144,
                    text: 1.0,
                },
                (3000, 3000),
            );
            let bgr = |c: Rgb| [c[2], c[1], c[0]];
            let pixels = c.pixels();
            assert_eq!(pixels[0][..3], bgr(p.back));
            for (what, color) in [
                ("text", p.text),
                ("selection", p.selected),
                ("bar", p.accent),
            ] {
                assert!(pixels.iter().any(|x| x[..3] == bgr(color)), "no {what}");
            }
        }
    }

    /// Writes pictures to look at: `BP_SAMPLES=<folder> cargo test -p
    /// browser_picker samples -- --ignored`.
    #[test]
    #[ignore = "writes files"]
    fn samples() {
        let Ok(to) = std::env::var("BP_SAMPLES") else {
            return;
        };
        let save = |name: &str, mut c: Canvas| {
            let (w, h) = (c.w, c.h);
            let body: Vec<u8> = c.pixels().iter().flatten().copied().collect();
            let mut out = b"BM".to_vec();
            for n in [
                54 + body.len() as u32,
                0,
                54,
                40,
                w as u32,
                (-h) as u32,
                0x0020_0001,
                0,
                body.len() as u32,
                0,
                0,
                0,
                0,
            ] {
                out.extend(n.to_le_bytes());
            }
            out.extend(body);
            std::fs::write(format!(r"{to}\{name}.bmp"), out).unwrap();
        };
        let light = Palette::of(false, [0, 0x67, 0xc0]);
        let normal = Scale {
            dpi: 144,
            text: 1.0,
        };
        for lang in Lang::ALL {
            save(
                &format!("crowded-{lang:?}"),
                render(&crowded(lang, 5), &light, normal, (3000, 3000)),
            );
        }
        let hc = contrast_palette(
            [0; 3],
            [0xff; 3],
            [0xff, 0xff, 0],
            [0x1a, 0xeb, 0xff],
            [0; 3],
        );
        save(
            "contrast",
            render(&crowded(Lang::En, 4), &hc, normal, (3000, 3000)),
        );
        save(
            "text-200",
            render(
                &crowded(Lang::De, 9),
                &light,
                Scale {
                    dpi: 144,
                    text: 2.0,
                },
                (2880, 1700),
            ),
        );
    }
}
