//! Profile photos and browser icons, read on a thread of their own once the
//! popup is on screen.

use super::paint::{Bitmap, Face};
use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::sync::Arc;
use windows::Win32::Foundation::GENERIC_READ;
use windows::Win32::Graphics::Imaging::*;
use windows::Win32::System::Com::{
    CLSCTX_INPROC_SERVER, COINIT_MULTITHREADED, CoCreateInstance, CoInitializeEx,
};
use windows::Win32::UI::WindowsAndMessaging::{DestroyIcon, HICON, PrivateExtractIconsW};
use windows::core::{HSTRING, Interface, Result};

pub struct Wanted {
    pub photo: Option<PathBuf>,
    pub exe: PathBuf,
}

/// Sizes in pixels.
#[derive(Clone, Copy)]
pub struct Sizes {
    pub photo: i32,
    pub icon: i32,
    pub badge: i32,
}

/// Reads what each row shows and hands it to `done`, one row at a time.
pub fn load(wanted: Vec<Wanted>, sizes: Sizes, mut done: impl FnMut(usize, Face) -> bool) {
    let factory: IWICImagingFactory = unsafe {
        let _ = CoInitializeEx(None, COINIT_MULTITHREADED);
        match CoCreateInstance(&CLSID_WICImagingFactory, None, CLSCTX_INPROC_SERVER) {
            Ok(f) => f,
            Err(_) => return,
        }
    };
    let mut icons: HashMap<(PathBuf, i32), Option<Arc<Bitmap>>> = HashMap::new();
    for (i, w) in wanted.into_iter().enumerate() {
        let photo = w
            .photo
            .and_then(|p| picture(&factory, &p, sizes.photo).ok())
            .map(Arc::new);
        let size = if photo.is_some() {
            sizes.badge
        } else {
            sizes.icon
        };
        let browser = icons
            .entry((w.exe, size))
            .or_insert_with_key(|(exe, size)| icon(&factory, exe, *size).map(Arc::new))
            .clone();
        if !done(i, Face { photo, browser }) {
            return;
        }
    }
}

fn picture(factory: &IWICImagingFactory, path: &Path, size: i32) -> Result<Bitmap> {
    unsafe {
        let decoder = factory.CreateDecoderFromFilename(
            &HSTRING::from(path.as_os_str()),
            None,
            GENERIC_READ,
            WICDecodeMetadataCacheOnDemand,
        )?;
        // An icon file holds several sizes: the largest looks best.
        let mut best: Option<(u32, IWICBitmapFrameDecode)> = None;
        for i in 0..decoder.GetFrameCount()?.min(32) {
            let frame = decoder.GetFrame(i)?;
            let (mut w, mut h) = (0, 0);
            frame.GetSize(&mut w, &mut h)?;
            if best.as_ref().is_none_or(|(b, _)| w > *b) {
                best = Some((w, frame));
            }
        }
        let (_, frame) = best.ok_or_else(windows::core::Error::empty)?;
        convert(factory, &frame.cast()?, size)
    }
}

fn icon(factory: &IWICImagingFactory, exe: &Path, size: i32) -> Option<Bitmap> {
    use std::os::windows::ffi::OsStrExt;
    let mut name = [0u16; 260];
    let path: Vec<u16> = exe.as_os_str().encode_wide().collect();
    name.get_mut(..path.len())
        .filter(|_| path.len() < 260)?
        .copy_from_slice(&path);
    let mut icons = [HICON::default()];
    unsafe {
        let n = PrivateExtractIconsW(&name, 0, size, size, Some(&mut icons), None, 0);
        if n != 1 || icons[0].is_invalid() {
            return None;
        }
        let bitmap = factory
            .CreateBitmapFromHICON(icons[0])
            .and_then(|b| convert(factory, &b.cast()?, size));
        let _ = DestroyIcon(icons[0]);
        bitmap.ok()
    }
}

fn convert(factory: &IWICImagingFactory, source: &IWICBitmapSource, size: i32) -> Result<Bitmap> {
    unsafe {
        // Premultiplied before scaling, or see-through pixels tint the edge.
        let format = factory.CreateFormatConverter()?;
        format.Initialize(
            source,
            &GUID_WICPixelFormat32bppPBGRA,
            WICBitmapDitherTypeNone,
            None,
            0.0,
            WICBitmapPaletteTypeCustom,
        )?;
        let scaler = factory.CreateBitmapScaler()?;
        scaler.Initialize(
            &format,
            size as u32,
            size as u32,
            WICBitmapInterpolationModeFant,
        )?;
        let mut pixels = vec![[0u8; 4]; (size * size) as usize];
        scaler.CopyPixels(std::ptr::null(), size as u32 * 4, pixels.as_flattened_mut())?;
        Ok(Bitmap { size, pixels })
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use browser_picker_core::store::TestDir;
    use std::sync::Mutex;

    #[test]
    fn photos_icons_and_neither() {
        let dir = TestDir::new("pictures");
        let ico = dir.file(
            "p.ico",
            include_bytes!("../../../../assets/browser_picker.ico"),
        );
        let junk = dir.file("junk.png", "not a picture");
        let explorer = PathBuf::from(std::env::var("SystemRoot").unwrap()).join("explorer.exe");
        let gone = PathBuf::from(r"C:\no\such.exe");
        let wanted = vec![
            Wanted {
                photo: Some(ico),
                exe: explorer.clone(),
            },
            Wanted {
                photo: Some(junk),
                exe: explorer,
            },
            Wanted {
                photo: None,
                exe: gone,
            },
        ];
        let got = Mutex::new(Vec::new());
        load(
            wanted,
            Sizes {
                photo: 48,
                icon: 40,
                badge: 24,
            },
            |i, f| {
                got.lock().unwrap().push((
                    i,
                    f.photo.as_ref().map(|b| b.size),
                    f.browser.as_ref().map(|b| b.size),
                ));
                for b in [f.photo, f.browser].into_iter().flatten() {
                    assert!(
                        b.pixels.iter().any(|p| p[3] == 255)
                            && b.pixels.iter().all(|p| p[0] <= p[3])
                    );
                }
                true
            },
        );
        assert_eq!(
            *got.lock().unwrap(),
            [
                (0, Some(48), Some(24)),
                (1, None, Some(40)),
                (2, None, None)
            ]
        );
    }
}
