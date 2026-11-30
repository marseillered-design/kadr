//! Windows: the monitors through GDI (BitBlt into a top-down DIB, the same way the C# version grabs), and the
//! visible top-level windows front to back (EnumWindows + DWM frame bounds, cloaked windows skipped).

use std::mem::{size_of, zeroed};
use std::ptr::null_mut;

use tiny_skia::Pixmap;
use windows_sys::Win32::Foundation::{BOOL, HWND, LPARAM, RECT, TRUE};
use windows_sys::Win32::Graphics::Dwm::{DwmGetWindowAttribute, DWMWA_CLOAKED, DWMWA_EXTENDED_FRAME_BOUNDS};
use windows_sys::Win32::Graphics::Gdi::*;
use windows_sys::Win32::UI::HiDpi::{GetDpiForMonitor, MDT_EFFECTIVE_DPI};
use windows_sys::Win32::UI::WindowsAndMessaging::*;

use crate::capture::{Shot, WinRect};

unsafe extern "system" fn add_monitor(m: HMONITOR, _dc: HDC, _r: *mut RECT, data: LPARAM) -> BOOL {
    let list = &mut *(data as *mut Vec<(RECT, f32)>);
    let mut mi: MONITORINFO = zeroed();
    mi.cbSize = size_of::<MONITORINFO>() as u32;
    if GetMonitorInfoW(m, &mut mi) != 0 {
        let (mut dx, mut dy) = (96u32, 96u32);
        let scale = if GetDpiForMonitor(m, MDT_EFFECTIVE_DPI, &mut dx, &mut dy) == 0 { dx as f32 / 96.0 } else { 1.0 };
        list.push((mi.rcMonitor, scale));
    }
    TRUE
}

pub fn grab_all() -> Result<Vec<Shot>, String> {
    let mut mons: Vec<(RECT, f32)> = Vec::new();
    unsafe {
        EnumDisplayMonitors(null_mut(), null_mut(), Some(add_monitor), &mut mons as *mut _ as LPARAM);
    }
    if mons.is_empty() {
        return Err("no monitors".into());
    }
    let mut shots = Vec::new();
    unsafe {
        let screen = GetDC(null_mut());
        for (r, scale) in mons {
            let (w, h) = ((r.right - r.left) as u32, (r.bottom - r.top) as u32);
            let dc = CreateCompatibleDC(screen);
            let mut bi: BITMAPINFO = zeroed();
            bi.bmiHeader.biSize = size_of::<BITMAPINFOHEADER>() as u32;
            bi.bmiHeader.biWidth = w as i32;
            bi.bmiHeader.biHeight = -(h as i32); // top-down
            bi.bmiHeader.biPlanes = 1;
            bi.bmiHeader.biBitCount = 32;
            let mut bits: *mut core::ffi::c_void = null_mut();
            let bmp = CreateDIBSection(screen, &bi, DIB_RGB_COLORS, &mut bits, null_mut(), 0);
            if bmp.is_null() || bits.is_null() {
                DeleteDC(dc);
                ReleaseDC(null_mut(), screen);
                return Err("CreateDIBSection failed".into());
            }
            let old = SelectObject(dc, bmp);
            BitBlt(dc, 0, 0, w as i32, h as i32, screen, r.left, r.top, SRCCOPY);
            GdiFlush();
            let src = std::slice::from_raw_parts(bits as *const u8, (w * h * 4) as usize);
            let mut pm = Pixmap::new(w, h).ok_or("monitor size")?;
            // BGRA → RGBA, opaque
            for (d, s) in pm.data_mut().chunks_exact_mut(4).zip(src.chunks_exact(4)) {
                d[0] = s[2];
                d[1] = s[1];
                d[2] = s[0];
                d[3] = 255;
            }
            SelectObject(dc, old);
            DeleteObject(bmp);
            DeleteDC(dc);
            shots.push(Shot { x: r.left, y: r.top, w, h, scale, image: pm });
        }
        ReleaseDC(null_mut(), screen);
    }
    Ok(shots)
}

unsafe extern "system" fn add_window(hwnd: HWND, data: LPARAM) -> BOOL {
    let list = &mut *(data as *mut Vec<WinRect>);
    if IsWindowVisible(hwnd) == 0 || IsIconic(hwnd) != 0 {
        return TRUE;
    }
    let ex = GetWindowLongW(hwnd, GWL_EXSTYLE) as u32;
    if ex & WS_EX_TOOLWINDOW != 0 && ex & WS_EX_APPWINDOW == 0 {
        return TRUE;
    }
    let mut cloaked: u32 = 0;
    if DwmGetWindowAttribute(hwnd, DWMWA_CLOAKED as u32, &mut cloaked as *mut _ as *mut _, 4) == 0 && cloaked != 0 {
        return TRUE; // hidden by the system (other virtual desktops, suspended Store apps)
    }
    let mut r: RECT = zeroed();
    if DwmGetWindowAttribute(hwnd, DWMWA_EXTENDED_FRAME_BOUNDS as u32, &mut r as *mut _ as *mut _, size_of::<RECT>() as u32) != 0
        && GetWindowRect(hwnd, &mut r) == 0
    {
        return TRUE;
    }
    let (w, h) = (r.right - r.left, r.bottom - r.top);
    if w >= 40 && h >= 30 {
        list.push(WinRect { x: r.left, y: r.top, w, h });
    }
    TRUE
}

/// Visible windows, front to back (EnumWindows goes in z-order). Kadr's overlay is not open yet.
pub fn windows() -> Vec<WinRect> {
    let mut list: Vec<WinRect> = Vec::new();
    unsafe {
        EnumWindows(Some(add_window), &mut list as *mut _ as LPARAM);
    }
    list
}
