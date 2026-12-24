//! Windows' own look: light or dark, accent colour, high contrast, text size.

use browser_picker_core::registry::{Hive, Windows};
use windows::Win32::Graphics::Gdi::{
    COLOR_HIGHLIGHT, COLOR_HIGHLIGHTTEXT, COLOR_HOTLIGHT, COLOR_WINDOW, COLOR_WINDOWTEXT,
    GetSysColor, SYS_COLOR_INDEX,
};
use windows::Win32::UI::Accessibility::{HCF_HIGHCONTRASTON, HIGHCONTRASTW};
use windows::Win32::UI::WindowsAndMessaging::{SPI_GETHIGHCONTRAST, SystemParametersInfoW};

pub type Rgb = [u8; 3];

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Palette {
    pub dark: bool,
    /// High contrast: plain system colours and outlines instead of shades.
    pub contrast: bool,
    pub back: Rgb,
    pub text: Rgb,
    pub dim: Rgb,
    pub accent: Rgb,
    pub on_accent: Rgb,
    pub error: Rgb,
    pub hover: Rgb,
    pub selected: Rgb,
    /// Text on `selected`; differs from `text` only in high contrast.
    pub on_selected: Rgb,
    pub strip: Rgb,
    pub strip_error: Rgb,
    pub line: Rgb,
}

/// Windows' accent when nothing says otherwise.
const BLUE: Rgb = [0x00, 0x67, 0xc0];

impl Palette {
    pub fn system() -> Palette {
        if let Some(p) = high_contrast() {
            return p;
        }
        let reg = Windows::new();
        let themes = r"Software\Microsoft\Windows\CurrentVersion\Themes\Personalize";
        let dark = reg.number(Hive::User, themes, "AppsUseLightTheme") == Some(0);
        // Stored as 0xAABBGGRR.
        let accent = reg
            .number(Hive::User, r"Software\Microsoft\Windows\DWM", "AccentColor")
            .map_or(BLUE, |c| [c as u8, (c >> 8) as u8, (c >> 16) as u8]);
        Palette::of(dark, accent)
    }

    pub fn of(dark: bool, accent: Rgb) -> Palette {
        let (back, text, dim, error) = if dark {
            ([0x2b, 0x2b, 0x2b], [0xff; 3], [0xc8; 3], [0xff, 0x99, 0xa4])
        } else {
            ([0xfa, 0xfa, 0xfa], [0x1a; 3], [0x5c; 3], [0xb3, 0x1b, 0x1b])
        };
        let strip = mix(back, text, 0.06);
        let strip_error = mix(back, error, if dark { 0.16 } else { 0.1 });
        // Readable on the darkest or lightest shade it is used on.
        let accent = readable(accent, strip, text);
        Palette {
            dark,
            contrast: false,
            back,
            text,
            dim,
            accent,
            on_accent: if contrast(accent, [0xff; 3]) >= 4.5 {
                [0xff; 3]
            } else {
                [0; 3]
            },
            error,
            hover: mix(back, text, 0.05),
            selected: mix(back, accent, if dark { 0.16 } else { 0.13 }),
            on_selected: text,
            strip,
            strip_error,
            line: mix(back, text, 0.14),
        }
    }
}

fn high_contrast() -> Option<Palette> {
    let mut hc = HIGHCONTRASTW {
        cbSize: size_of::<HIGHCONTRASTW>() as u32,
        ..Default::default()
    };
    unsafe {
        SystemParametersInfoW(
            SPI_GETHIGHCONTRAST,
            hc.cbSize,
            Some((&raw mut hc).cast()),
            Default::default(),
        )
    }
    .ok()?;
    hc.dwFlags.contains(HCF_HIGHCONTRASTON).then(|| {
        let c = |i: SYS_COLOR_INDEX| {
            let c = unsafe { GetSysColor(i) };
            [c as u8, (c >> 8) as u8, (c >> 16) as u8]
        };
        contrast_palette(
            c(COLOR_WINDOW),
            c(COLOR_WINDOWTEXT),
            c(COLOR_HOTLIGHT),
            c(COLOR_HIGHLIGHT),
            c(COLOR_HIGHLIGHTTEXT),
        )
    })
}

pub fn contrast_palette(
    back: Rgb,
    text: Rgb,
    link: Rgb,
    highlight: Rgb,
    on_highlight: Rgb,
) -> Palette {
    Palette {
        dark: luminance(back) < 0.5,
        contrast: true,
        back,
        text,
        // Smaller text is still text: no shades here.
        dim: text,
        accent: link,
        on_accent: back,
        error: text,
        hover: back,
        selected: highlight,
        on_selected: on_highlight,
        strip: back,
        strip_error: back,
        line: text,
    }
}

/// How much larger the user wants text, from "Text size" in Settings.
pub fn text_scale() -> f32 {
    let percent = Windows::new().number(
        Hive::User,
        r"Software\Microsoft\Accessibility",
        "TextScaleFactor",
    );
    percent.unwrap_or(100).clamp(100, 225) as f32 / 100.0
}

pub fn mix(a: Rgb, b: Rgb, t: f32) -> Rgb {
    std::array::from_fn(|i| (a[i] as f32 + (b[i] as f32 - a[i] as f32) * t).round() as u8)
}

fn luminance(c: Rgb) -> f32 {
    let part = |v: u8| {
        let v = v as f32 / 255.0;
        if v <= 0.04045 {
            v / 12.92
        } else {
            ((v + 0.055) / 1.055).powf(2.4)
        }
    };
    0.2126 * part(c[0]) + 0.7152 * part(c[1]) + 0.0722 * part(c[2])
}

fn contrast(a: Rgb, b: Rgb) -> f32 {
    let (a, b) = (luminance(a), luminance(b));
    (a.max(b) + 0.05) / (a.min(b) + 0.05)
}

/// The accent colour, moved towards the text colour until it can be read.
fn readable(accent: Rgb, on: Rgb, towards: Rgb) -> Rgb {
    (0..=20)
        .map(|i| mix(accent, towards, i as f32 / 20.0))
        .find(|c| contrast(*c, on) >= 4.6)
        .unwrap_or(towards)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn everything_can_be_read_with_any_accent() {
        for dark in [false, true] {
            for accent in [
                BLUE,
                [0xff, 0xff, 0],
                [0; 3],
                [0xff; 3],
                [0xe8, 0x11, 0x23],
                [0x10, 0x7c, 0x10],
                [0x80; 3],
            ] {
                let p = Palette::of(dark, accent);
                for (what, a, b) in [
                    ("text", p.text, p.selected),
                    ("dim", p.dim, p.back),
                    ("dim on a hovered row", p.dim, p.hover),
                    ("dim on the selected row", p.dim, p.selected),
                    ("dim on a strip", p.dim, p.strip),
                    ("accent", p.accent, p.back),
                    ("tick", p.on_accent, p.accent),
                    ("error", p.error, p.strip_error),
                    ("text on an error", p.text, p.strip_error),
                ] {
                    assert!(
                        contrast(a, b) >= 4.5,
                        "{what} {dark} {accent:?}: {}",
                        contrast(a, b)
                    );
                }
            }
        }
        assert!((contrast([0; 3], [0xff; 3]) - 21.0).abs() < 0.01);
    }
}
