//! Pictures for browsers and profiles: a profile photo cropped to a circle,
//! or the program's own icon.

use eframe::egui;
use std::path::Path;
use windows::Win32::Graphics::Gdi::{
    BI_RGB, BITMAP, BITMAPINFO, BITMAPINFOHEADER, DIB_RGB_COLORS, DeleteObject, GetDC, GetDIBits, GetObjectW,
    HBITMAP, ReleaseDC,
};
use windows::Win32::UI::Shell::SHDefExtractIconW;
use windows::Win32::UI::WindowsAndMessaging::{DestroyIcon, GetIconInfo, HICON, ICONINFO};
use windows::core::HSTRING;

const SIZE: usize = 64;

/// A profile picture as a circular texture. `None` if missing or undecodable.
pub fn load(ctx: &egui::Context, path: &Path) -> Option<egui::TextureHandle> {
    let img = image::ImageReader::open(path).ok()?.with_guessed_format().ok()?.decode().ok()?;
    let img = img.resize_exact(SIZE as u32, SIZE as u32, image::imageops::FilterType::Lanczos3);
    let mut px = img.to_rgba8().into_raw();

    // Circular alpha mask, feathered by one pixel so the edge isn't jagged.
    let r = SIZE as f32 / 2.0;
    for y in 0..SIZE {
        for x in 0..SIZE {
            let (dx, dy) = (x as f32 + 0.5 - r, y as f32 + 0.5 - r);
            let coverage = (r - (dx * dx + dy * dy).sqrt()).clamp(0.0, 1.0);
            let a = (y * SIZE + x) * 4 + 3;
            px[a] = (px[a] as f32 * coverage) as u8;
        }
    }
    let image = egui::ColorImage::from_rgba_unmultiplied([SIZE, SIZE], &px);
    Some(ctx.load_texture(path.to_string_lossy(), image, egui::TextureOptions::LINEAR))
}

/// The icon inside a program. `None` if it has none.
pub fn exe_icon(ctx: &egui::Context, exe: &Path) -> Option<egui::TextureHandle> {
    let mut icon = HICON::default();
    let found = unsafe {
        SHDefExtractIconW(&HSTRING::from(exe.as_os_str()), 0, 0, Some(&mut icon), None, SIZE as u32)
    };
    if found.is_err() || icon.is_invalid() {
        return None;
    }
    let image = unsafe { pixels(icon) };
    unsafe {
        let _ = DestroyIcon(icon);
    }
    Some(ctx.load_texture(exe.to_string_lossy(), image?, egui::TextureOptions::LINEAR))
}

unsafe fn pixels(icon: HICON) -> Option<egui::ColorImage> {
    let mut info = ICONINFO::default();
    unsafe { GetIconInfo(icon, &mut info) }.ok()?;
    let image = unsafe { bitmap(info.hbmColor) };
    unsafe {
        let _ = DeleteObject(info.hbmColor.into());
        let _ = DeleteObject(info.hbmMask.into());
    }
    image
}

unsafe fn bitmap(handle: HBITMAP) -> Option<egui::ColorImage> {
    let mut shape = BITMAP::default();
    let size = size_of::<BITMAP>() as i32;
    if unsafe { GetObjectW(handle.into(), size, Some(&raw mut shape as *mut _)) } != size {
        return None;
    }
    let (w, h) = (shape.bmWidth, shape.bmHeight);
    if w <= 0 || h <= 0 || w > 512 || h > 512 {
        return None;
    }
    let mut info = BITMAPINFO {
        bmiHeader: BITMAPINFOHEADER {
            biSize: size_of::<BITMAPINFOHEADER>() as u32,
            biWidth: w,
            biHeight: -h, // top row first
            biPlanes: 1,
            biBitCount: 32,
            biCompression: BI_RGB.0,
            ..Default::default()
        },
        ..Default::default()
    };
    let mut px = vec![0u8; w as usize * h as usize * 4];
    let dc = unsafe { GetDC(None) };
    let lines = unsafe { GetDIBits(dc, handle, 0, h as u32, Some(px.as_mut_ptr().cast()), &mut info, DIB_RGB_COLORS) };
    unsafe { ReleaseDC(None, dc) };
    if lines != h {
        return None;
    }
    // Icons from before Windows XP have no alpha at all.
    let opaque = px.chunks_exact(4).all(|p| p[3] == 0);
    for p in px.chunks_exact_mut(4) {
        p.swap(0, 2);
        if opaque {
            p[3] = 255;
        }
    }
    Some(egui::ColorImage::from_rgba_unmultiplied([w as usize, h as usize], &px))
}
