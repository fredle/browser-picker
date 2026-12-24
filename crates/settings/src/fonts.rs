//! Segoe UI, plus Windows' CJK fonts only when something needs them: they are
//! tens of megabytes.

use browser_picker_core::lang::Lang;
use eframe::egui;
use std::sync::Arc;

/// Yu Gothic sits higher on the line than Segoe UI does: it is moved down by
/// this share of the text size so mixed text shares a baseline. The Korean and
/// Chinese fonts line up as they are.
const DROPPED: (&str, f32) = ("YuGothM.ttc", 0.2);

/// Which CJK fonts are needed, as bits.
#[derive(Clone, Copy, Default, PartialEq, Eq, Debug)]
pub struct Scripts(u8);

const JAPANESE: u8 = 1;
const KOREAN: u8 = 2;
const SIMPLIFIED: u8 = 4;
const TRADITIONAL: u8 = 8;

const FILES: [(u8, &[&str]); 4] = [
    (JAPANESE, &["YuGothM.ttc", "meiryo.ttc", "msgothic.ttc"]),
    (KOREAN, &["malgun.ttf", "gulim.ttc"]),
    (SIMPLIFIED, &["msyh.ttc", "simsun.ttc"]),
    (TRADITIONAL, &["msjh.ttc", "mingliu.ttc"]),
];

impl Scripts {
    pub fn of_language(lang: Lang) -> Scripts {
        Scripts(match lang {
            Lang::Ja => JAPANESE,
            Lang::Ko => KOREAN,
            Lang::ZhHans => SIMPLIFIED,
            Lang::ZhHant => TRADITIONAL,
            _ => 0,
        })
    }

    /// Adds what `text` needs. Han characters get the Chinese font, unless a
    /// CJK font is coming anyway.
    pub fn add(&mut self, text: &str) {
        for c in text.chars() {
            match c as u32 {
                0x3040..=0x30FF | 0xFF66..=0xFF9F => self.0 |= JAPANESE,
                0x1100..=0x11FF | 0x3130..=0x318F | 0xAC00..=0xD7AF => self.0 |= KOREAN,
                0x2E80..=0x303F | 0x3400..=0x4DBF | 0x4E00..=0x9FFF | 0xF900..=0xFAFF | 0xFF00..=0xFF65
                | 0x20000..=0x3FFFF
                    if self.0 == 0 =>
                {
                    self.0 |= SIMPLIFIED;
                }
                _ => {}
            }
        }
    }
}

pub fn bold() -> egui::FontFamily {
    egui::FontFamily::Name("bold".into())
}

pub fn install(ctx: &egui::Context, scripts: Scripts) {
    let windows = std::env::var("WINDIR").unwrap_or_else(|_| r"C:\Windows".into());
    let read = |file: &str| std::fs::read(format!(r"{windows}\Fonts\{file}")).ok();
    let mut fonts = egui::FontDefinitions::default();
    let add = |fonts: &mut egui::FontDefinitions, name: &str, data: Vec<u8>| {
        fonts.font_data.insert(name.into(), Arc::new(egui::FontData::from_owned(data)));
    };
    if let Some(data) = read("segoeui.ttf") {
        add(&mut fonts, "segoe", data);
        fonts.families.entry(egui::FontFamily::Proportional).or_default().insert(0, "segoe".into());
    }
    let mut heavy = fonts.families[&egui::FontFamily::Proportional].clone();
    if let Some(data) = read("segoeuib.ttf") {
        add(&mut fonts, "segoe_bold", data);
        heavy.insert(0, "segoe_bold".into());
    }
    fonts.families.insert(bold(), heavy);
    for (bit, files) in FILES {
        if scripts.0 & bit == 0 {
            continue;
        }
        if let Some((file, data)) = files.iter().find_map(|f| read(f).map(|d| (*f, d))) {
            let drop = if file == DROPPED.0 { DROPPED.1 } else { 0.0 };
            let tweak = egui::FontTweak { y_offset_factor: drop, ..Default::default() };
            fonts.font_data.insert(file.into(), Arc::new(egui::FontData::from_owned(data).tweak(tweak)));
            for family in [egui::FontFamily::Proportional, egui::FontFamily::Monospace, bold()] {
                fonts.families.entry(family).or_default().push(file.into());
            }
        }
    }
    ctx.set_fonts(fonts);
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_what_the_text_needs() {
        let of = |text: &str| {
            let mut s = Scripts::default();
            s.add(text);
            s.0
        };
        assert_eq!(of("Work — Zoë, Алиса"), 0);
        assert_eq!(of("仕事のプロフィール"), JAPANESE | SIMPLIFIED);
        assert_eq!(of("업무"), KOREAN);
        assert_eq!(of("工作"), SIMPLIFIED);
        let mut ja = Scripts::of_language(Lang::Ja);
        ja.add("工作");
        assert_eq!(ja.0, JAPANESE);
    }
}
