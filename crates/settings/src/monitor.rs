//! Multi-monitor placement: centre on whichever monitor the cursor is on.

use windows::Win32::Foundation::POINT;
use windows::Win32::Graphics::Gdi::{
    GetMonitorInfoW, MONITOR_DEFAULTTONEAREST, MONITORINFO, MonitorFromPoint,
};
use windows::Win32::UI::HiDpi::{GetDpiForMonitor, MDT_EFFECTIVE_DPI};
use windows::Win32::UI::WindowsAndMessaging::GetCursorPos;

struct WorkArea {
    left: f32,
    top: f32,
    width: f32,
    height: f32,
    /// Physical pixels per logical point on that monitor.
    scale: f32,
}

fn cursor_monitor_workarea() -> Option<WorkArea> {
    unsafe {
        let mut pt = POINT::default();
        GetCursorPos(&mut pt).ok()?;
        let hmon = MonitorFromPoint(pt, MONITOR_DEFAULTTONEAREST);

        let mut mi = MONITORINFO {
            cbSize: std::mem::size_of::<MONITORINFO>() as u32,
            ..Default::default()
        };
        if !GetMonitorInfoW(hmon, &mut mi).as_bool() {
            return None;
        }

        let mut dpi_x = 0u32;
        let mut dpi_y = 0u32;
        let scale = match GetDpiForMonitor(hmon, MDT_EFFECTIVE_DPI, &mut dpi_x, &mut dpi_y) {
            Ok(()) if dpi_x > 0 => dpi_x as f32 / 96.0,
            _ => 1.0,
        };

        let r = mi.rcWork;
        Some(WorkArea {
            left: r.left as f32,
            top: r.top as f32,
            width: (r.right - r.left) as f32,
            height: (r.bottom - r.top) as f32,
            scale,
        })
    }
}

/// Top-left position, in logical points, that centres a `w` x `h` logical-point
/// window on the cursor's monitor. The Win32 work area is in physical pixels, so
/// it has to be divided back out by the monitor's scale factor.
pub fn centered_pos(w: f32, h: f32) -> Option<[f32; 2]> {
    let a = cursor_monitor_workarea()?;
    let x = a.left + (a.width - w * a.scale) / 2.0;
    let y = a.top + (a.height - h * a.scale) / 2.0;
    Some([x / a.scale, y / a.scale])
}

// ---------------------------------------------------------------------------
// Keep the window on a monitor (standard "fit to work area" check).
//
// Windows' own rule (and what Chromium, VS Code, Qt's restoreGeometry etc. do):
// find the monitor nearest the window (MonitorFromRect + MONITOR_DEFAULTTONEAREST),
// take its *work area* (GetMonitorInfo.rcWork: excludes the taskbar), and move the
// window inside it, in physical pixels. Never trust a logical-point position
// computed with another monitor's DPI scale. Do this at startup, after a resize,
// and on a saved position before restoring it (monitors come and go).

/// Integer rectangle in physical pixels (virtual-screen coordinates).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct PxRect {
    pub left: i32,
    pub top: i32,
    pub right: i32,
    pub bottom: i32,
}

impl PxRect {
    fn width(&self) -> i32 {
        self.right - self.left
    }
    fn height(&self) -> i32 {
        self.bottom - self.top
    }
}

/// Top-left that puts `win` fully inside `work`. A window bigger than the work
/// area is pinned to its top-left, so the title bar (top edge) stays reachable.
pub fn clamp_into(win: PxRect, work: PxRect) -> (i32, i32) {
    let x = win.left.min(work.right - win.width()).max(work.left);
    let y = win.top.min(work.bottom - win.height()).max(work.top);
    (x, y)
}

fn nearest_work_area(win: PxRect) -> Option<PxRect> {
    use windows::Win32::Foundation::RECT;
    use windows::Win32::Graphics::Gdi::{MONITOR_DEFAULTTONEAREST, MonitorFromRect};
    unsafe {
        let r = RECT {
            left: win.left,
            top: win.top,
            right: win.right,
            bottom: win.bottom,
        };
        let hmon = MonitorFromRect(&r, MONITOR_DEFAULTTONEAREST);
        let mut mi = MONITORINFO {
            cbSize: std::mem::size_of::<MONITORINFO>() as u32,
            ..Default::default()
        };
        if !GetMonitorInfoW(hmon, &mut mi).as_bool() {
            return None;
        }
        let w = mi.rcWork;
        Some(PxRect {
            left: w.left,
            top: w.top,
            right: w.right,
            bottom: w.bottom,
        })
    }
}

/// Where the window must move to be on a monitor, or `None` if it already is.
pub fn fit_correction(win: PxRect) -> Option<(i32, i32)> {
    let work = nearest_work_area(win)?;
    let (x, y) = clamp_into(win, work);
    ((x, y) != (win.left, win.top)).then_some((x, y))
}

/// Per-frame helper: for the first frames after start (and after `recheck`)
/// compare the window's real outer rect with its monitor's work area and move
/// it back if needed. Stops asking once settled, so the user can still drag the
/// window freely afterwards.
pub struct FitToScreen {
    frames_left: u32,
}

impl FitToScreen {
    pub fn new() -> Self {
        Self { frames_left: 30 }
    }

    /// Call after anything that resizes or repositions the window.
    pub fn recheck(&mut self) {
        self.frames_left = 30;
    }

    pub fn apply(&mut self, ctx: &eframe::egui::Context) {
        if self.frames_left == 0 {
            return;
        }
        self.frames_left -= 1;
        let (outer, ppp) = ctx.input(|i| {
            let v = i.viewport();
            (v.outer_rect, v.native_pixels_per_point)
        });
        if let (Some(r), Some(ppp)) = (outer, ppp) {
            let win = PxRect {
                left: (r.min.x * ppp).round() as i32,
                top: (r.min.y * ppp).round() as i32,
                right: (r.max.x * ppp).round() as i32,
                bottom: (r.max.y * ppp).round() as i32,
            };
            if let Some((x, y)) = fit_correction(win) {
                ctx.send_viewport_cmd(eframe::egui::ViewportCommand::OuterPosition(
                    eframe::egui::pos2(x as f32 / ppp, y as f32 / ppp),
                ));
            }
        }
        if self.frames_left > 0 {
            ctx.request_repaint();
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const WORK: PxRect = PxRect {
        left: 0,
        top: 0,
        right: 1920,
        bottom: 1040,
    };
    fn win(l: i32, t: i32, w: i32, h: i32) -> PxRect {
        PxRect {
            left: l,
            top: t,
            right: l + w,
            bottom: t + h,
        }
    }

    #[test]
    fn inside_stays() {
        assert_eq!(clamp_into(win(100, 100, 400, 300), WORK), (100, 100));
    }
    #[test]
    fn off_bottom_right_pulled_in() {
        assert_eq!(clamp_into(win(1800, 900, 400, 300), WORK), (1520, 740));
    }
    #[test]
    fn above_top_pulled_down_so_title_bar_reachable() {
        assert_eq!(clamp_into(win(100, -80, 400, 300), WORK), (100, 0));
    }
    #[test]
    fn off_left_pulled_in() {
        assert_eq!(clamp_into(win(-350, 100, 400, 300), WORK), (0, 100));
    }
    #[test]
    fn taller_than_work_area_pins_top() {
        assert_eq!(clamp_into(win(50, 500, 400, 2000), WORK), (50, 0));
    }
    #[test]
    fn secondary_monitor_with_negative_origin() {
        let left = PxRect {
            left: -1920,
            top: 0,
            right: 0,
            bottom: 1080,
        };
        assert_eq!(clamp_into(win(-100, 900, 400, 300), left), (-400, 780));
    }
    #[test]
    fn taskbar_excluded_by_work_area() {
        // 1080-high monitor, 40 px taskbar: work bottom is 1040.
        assert_eq!(clamp_into(win(0, 800, 400, 300), WORK), (0, 740));
    }
}
