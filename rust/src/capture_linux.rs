//! Linux. X11: every monitor (RandR) read from the root window with GetImage, and the windows front to back
//! from _NET_CLIENT_LIST_STACKING (with their frames). Wayland: programs may not read the screen themselves,
//! so the desktop's screenshot portal (org.freedesktop.portal.Screenshot) takes the picture, which is then cut
//! per monitor. All in Rust: no PipeWire or other C libraries needed, so one build runs on old and new systems.

use tiny_skia::Pixmap;
use x11rb::connection::Connection;
use x11rb::protocol::randr::ConnectionExt as _;
use x11rb::protocol::xproto::{AtomEnum, ConnectionExt as _, ImageFormat, ImageOrder, Window};

use crate::capture::{Shot, WinRect};

/// A Wayland session (Kadr's windows are Wayland windows then, and X11 would see only XWayland apps).
pub fn wayland() -> bool {
    std::env::var_os("WAYLAND_DISPLAY").is_some() && std::env::var("XDG_SESSION_TYPE").map(|t| t != "x11").unwrap_or(true)
}

pub fn grab_all() -> Result<Vec<Shot>, String> {
    if wayland() {
        portal()
    } else {
        x11()
    }
}

pub fn windows() -> Vec<WinRect> {
    if wayland() {
        return Vec::new(); // Wayland does not tell programs where other windows are
    }
    x11_windows().unwrap_or_default()
}

/// The scale the desktop uses (X11 has no per-monitor scale; GNOME/KDE export it for toolkits).
fn x11_scale() -> f32 {
    for v in ["GDK_SCALE", "QT_SCALE_FACTOR"] {
        if let Some(k) = std::env::var(v).ok().and_then(|s| s.parse::<f32>().ok()).filter(|k| *k >= 1.0 && *k <= 4.0) {
            return k;
        }
    }
    1.0
}

fn x11() -> Result<Vec<Shot>, String> {
    let (conn, n) = x11rb::connect(None).map_err(|e| format!("X11: {e}"))?;
    let setup = conn.setup();
    let screen = &setup.roots[n];
    let root = screen.root;
    let bpp = setup.pixmap_formats.iter().find(|f| f.depth == screen.root_depth).map(|f| f.bits_per_pixel).unwrap_or(32);
    if bpp != 32 {
        return Err(format!("X11: {bpp}-bit screens are not supported"));
    }
    let lsb = setup.image_byte_order == ImageOrder::LSB_FIRST;

    let mut rects: Vec<(i32, i32, u32, u32)> = Vec::new();
    if let Ok(reply) = conn.randr_get_monitors(root, true).map_err(|e| e.to_string()).and_then(|c| c.reply().map_err(|e| e.to_string())) {
        for m in reply.monitors {
            if m.width > 0 && m.height > 0 {
                rects.push((m.x as i32, m.y as i32, m.width as u32, m.height as u32));
            }
        }
    }
    if rects.is_empty() {
        rects.push((0, 0, screen.width_in_pixels as u32, screen.height_in_pixels as u32));
    }
    let scale = x11_scale();
    let mut shots = Vec::new();
    for (x, y, w, h) in rects {
        let mut pm = Pixmap::new(w, h).ok_or("monitor size")?;
        // in strips, so no single reply gets huge
        let strip = (4 * 1024 * 1024 / (w * 4)).clamp(1, h);
        let mut row = 0;
        while row < h {
            let rows = strip.min(h - row);
            let img = conn
                .get_image(ImageFormat::Z_PIXMAP, root, x as i16, (y + row as i32) as i16, w as u16, rows as u16, !0)
                .map_err(|e| format!("X11: {e}"))?
                .reply()
                .map_err(|e| format!("X11: {e}"))?;
            let stride = img.data.len() / rows as usize;
            let dst = pm.data_mut();
            for r in 0..rows as usize {
                let src = &img.data[r * stride..r * stride + w as usize * 4];
                let out = &mut dst[((row as usize + r) * w as usize) * 4..((row as usize + r + 1) * w as usize) * 4];
                for (d, s) in out.chunks_exact_mut(4).zip(src.chunks_exact(4)) {
                    // 0xXXRRGGBB words: B G R X in memory on little-endian servers
                    let (b, g, rr) = if lsb { (s[0], s[1], s[2]) } else { (s[3], s[2], s[1]) };
                    d[0] = rr;
                    d[1] = g;
                    d[2] = b;
                    d[3] = 255;
                }
            }
            row += rows;
        }
        shots.push(Shot { x, y, w, h, scale, image: pm });
    }
    Ok(shots)
}

fn x11_windows() -> Result<Vec<WinRect>, String> {
    let (conn, n) = x11rb::connect(None).map_err(|e| e.to_string())?;
    let root = conn.setup().roots[n].root;
    let atom = |name: &str| -> Option<u32> { conn.intern_atom(false, name.as_bytes()).ok()?.reply().ok().map(|r| r.atom) };
    let (Some(stacking), Some(state), Some(hidden), Some(extents)) =
        (atom("_NET_CLIENT_LIST_STACKING"), atom("_NET_WM_STATE"), atom("_NET_WM_STATE_HIDDEN"), atom("_NET_FRAME_EXTENTS"))
    else {
        return Err("atoms".into());
    };
    let list: Vec<Window> = conn
        .get_property(false, root, stacking, AtomEnum::WINDOW, 0, 4096)
        .map_err(|e| e.to_string())?
        .reply()
        .map_err(|e| e.to_string())?
        .value32()
        .map(|v| v.collect())
        .unwrap_or_default();
    let mut out = Vec::new();
    // the list goes bottom to top; Kadr wants front to back
    for &w in list.iter().rev() {
        let states: Vec<u32> = conn.get_property(false, w, state, AtomEnum::ATOM, 0, 64).ok().and_then(|c| c.reply().ok()).and_then(|r| r.value32().map(|v| v.collect())).unwrap_or_default();
        if states.contains(&hidden) {
            continue;
        }
        let Some(geo) = conn.get_geometry(w).ok().and_then(|c| c.reply().ok()) else { continue };
        let Some(pos) = conn.translate_coordinates(w, root, 0, 0).ok().and_then(|c| c.reply().ok()) else { continue };
        let ext: Vec<u32> = conn.get_property(false, w, extents, AtomEnum::CARDINAL, 0, 4).ok().and_then(|c| c.reply().ok()).and_then(|r| r.value32().map(|v| v.collect())).unwrap_or_default();
        let (l, r, t, b) = if ext.len() == 4 { (ext[0] as i32, ext[1] as i32, ext[2] as i32, ext[3] as i32) } else { (0, 0, 0, 0) };
        let rect = WinRect { x: pos.dst_x as i32 - l, y: pos.dst_y as i32 - t, w: geo.width as i32 + l + r, h: geo.height as i32 + t + b };
        if rect.w >= 40 && rect.h >= 30 {
            out.push(rect);
        }
    }
    Ok(out)
}

/// Wayland: the portal's picture of the whole desktop, as one shot; `split` cuts it per monitor afterwards.
fn portal() -> Result<Vec<Shot>, String> {
    let resp = pollster::block_on(async {
        ashpd::desktop::screenshot::Screenshot::request().interactive(false).modal(false).send().await?.response()
    })
    .map_err(|e| format!("screenshot portal: {e}"))?;
    let path = resp.uri().to_file_path().map_err(|_| format!("portal: {}", resp.uri()))?;
    let img = image::open(&path).map_err(|e| e.to_string())?.to_rgba8();
    // the portal leaves its file (GNOME: in Pictures); Kadr's picture is already in memory
    let _ = std::fs::remove_file(&path);
    let (w, h) = (img.width(), img.height());
    let mut pm = Pixmap::new(w, h).ok_or("empty picture")?;
    pm.data_mut().copy_from_slice(img.as_raw());
    for px in pm.data_mut().chunks_exact_mut(4) {
        px[3] = 255;
    }
    Ok(vec![Shot { x: 0, y: 0, w, h, scale: 1.0, image: pm }])
}

/// Cuts the portal's whole-desktop picture into the monitors winit sees (physical position and size, scale).
/// When the picture does not match their layout, it stays one picture for the first monitor.
pub fn split(shots: Vec<Shot>, monitors: &[(i32, i32, u32, u32, f32)]) -> Vec<Shot> {
    if shots.len() != 1 || monitors.is_empty() {
        return shots;
    }
    let whole = shots.into_iter().next().unwrap();
    let (x0, y0) = (monitors.iter().map(|m| m.0).min().unwrap_or(0), monitors.iter().map(|m| m.1).min().unwrap_or(0));
    let x1 = monitors.iter().map(|m| m.0 + m.2 as i32).max().unwrap_or(0);
    let y1 = monitors.iter().map(|m| m.1 + m.3 as i32).max().unwrap_or(0);
    let fits = (x1 - x0) as u32 == whole.w && (y1 - y0) as u32 == whole.h;
    if !fits || monitors.len() == 1 {
        let m = monitors[0];
        return vec![Shot { x: m.0, y: m.1, scale: m.4, ..whole }];
    }
    let mut out = Vec::new();
    for &(mx, my, mw, mh, scale) in monitors {
        let Some(mut pm) = Pixmap::new(mw, mh) else { continue };
        let (ox, oy) = ((mx - x0) as usize, (my - y0) as usize);
        let src = whole.image.data();
        let dst = pm.data_mut();
        for r in 0..mh as usize {
            let s = ((oy + r) * whole.w as usize + ox) * 4;
            dst[r * mw as usize * 4..(r + 1) * mw as usize * 4].copy_from_slice(&src[s..s + mw as usize * 4]);
        }
        out.push(Shot { x: mx, y: my, w: mw, h: mh, scale, image: pm });
    }
    out
}
