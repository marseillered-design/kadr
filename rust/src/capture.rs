//! Frozen pictures of every monitor and the windows on them, for "click a window to take exactly it".
//! Windows: GDI (capture_win.rs). Linux: X11 or the Wayland portal (capture_linux.rs). macOS: xcap.

use tiny_skia::Pixmap;

pub struct Shot {
    /// Monitor position and size in screen pixels (physical).
    pub x: i32,
    pub y: i32,
    pub w: u32,
    pub h: u32,
    pub scale: f32,
    /// The picture, premultiplied RGBA (opaque, so the same as straight RGBA).
    pub image: Pixmap,
}

#[derive(Clone, Copy, Debug)]
pub struct WinRect {
    pub x: i32,
    pub y: i32,
    pub w: i32,
    pub h: i32,
}

#[cfg(windows)]
pub use crate::capture_win::{grab_all, windows};

/// Where the mouse is, in screen pixels (Windows; elsewhere unknown and the first monitor is used).
pub fn cursor() -> Option<(i32, i32)> {
    #[cfg(windows)]
    unsafe {
        let mut p = windows_sys::Win32::Foundation::POINT { x: 0, y: 0 };
        if windows_sys::Win32::UI::WindowsAndMessaging::GetCursorPos(&mut p) != 0 {
            return Some((p.x, p.y));
        }
    }
    None
}

#[cfg(target_os = "linux")]
pub use crate::capture_linux::{grab_all, windows};

#[cfg(target_os = "macos")]
pub fn grab_all() -> Result<Vec<Shot>, String> {
    let monitors = xcap::Monitor::all().map_err(|e| e.to_string())?;
    let mut shots = Vec::new();
    for m in monitors {
        let img = match m.capture_image() {
            Ok(i) => i,
            Err(e) => return Err(e.to_string()),
        };
        let (w, h) = (img.width(), img.height());
        let mut pm = Pixmap::new(w, h).ok_or("empty monitor")?;
        pm.data_mut().copy_from_slice(&img.into_raw());
        for px in pm.data_mut().chunks_exact_mut(4) {
            px[3] = 255; // screens are opaque; some systems leave alpha at 0
        }
        shots.push(Shot {
            x: m.x().unwrap_or(0),
            y: m.y().unwrap_or(0),
            w,
            h,
            scale: m.scale_factor().unwrap_or(1.0),
            image: pm,
        });
    }
    if shots.is_empty() {
        return Err("no monitors".into());
    }
    Ok(shots)
}

/// Visible windows, front to back, in screen pixels (Kadr's own overlay is not open yet when this runs).
#[cfg(target_os = "macos")]
pub fn windows() -> Vec<WinRect> {
    let mut list: Vec<(i32, WinRect)> = Vec::new();
    if let Ok(all) = xcap::Window::all() {
        for w in all {
            if w.is_minimized().unwrap_or(true) {
                continue;
            }
            let (x, y, ww, hh) = (w.x().unwrap_or(0), w.y().unwrap_or(0), w.width().unwrap_or(0) as i32, w.height().unwrap_or(0) as i32);
            if ww < 40 || hh < 30 {
                continue;
            }
            if w.app_name().map(|a| a.to_lowercase().contains("kadr")).unwrap_or(false) {
                continue;
            }
            list.push((w.z().unwrap_or(0), WinRect { x, y, w: ww, h: hh }));
        }
    }
    list.sort_by(|a, b| b.0.cmp(&a.0));
    list.into_iter().map(|(_, r)| r).collect()
}
