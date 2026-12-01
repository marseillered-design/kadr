//! Drawing helpers on top of tiny-skia: rounded boxes, text (fontdue with a system font), icons, and the copy
//! of a finished picture into a window's softbuffer.

use std::collections::HashMap;
use std::sync::OnceLock;

use tiny_skia::{Color, FillRule, LineCap, LineJoin, Paint, PathBuilder, Pixmap, Rect, Stroke, Transform};

pub fn rgba(r: u8, g: u8, b: u8, a: u8) -> Color {
    Color::from_rgba8(r, g, b, a)
}

pub fn paint(c: Color) -> Paint<'static> {
    let mut p = Paint::default();
    p.set_color(c);
    p.anti_alias = true;
    p
}

pub fn rect(x: f32, y: f32, w: f32, h: f32) -> Option<Rect> {
    Rect::from_xywh(x, y, w.max(0.0), h.max(0.0))
}

pub fn fill_rect(pm: &mut Pixmap, x: f32, y: f32, w: f32, h: f32, c: Color) {
    if let Some(r) = rect(x, y, w, h) {
        pm.fill_rect(r, &paint(c), Transform::identity(), None);
    }
}

pub fn round_rect(x: f32, y: f32, w: f32, h: f32, r: f32) -> Option<tiny_skia::Path> {
    let r = r.min(w / 2.0).min(h / 2.0);
    let k = 0.5523 * r;
    let mut pb = PathBuilder::new();
    pb.move_to(x + r, y);
    pb.line_to(x + w - r, y);
    pb.cubic_to(x + w - r + k, y, x + w, y + r - k, x + w, y + r);
    pb.line_to(x + w, y + h - r);
    pb.cubic_to(x + w, y + h - r + k, x + w - r + k, y + h, x + w - r, y + h);
    pb.line_to(x + r, y + h);
    pb.cubic_to(x + r - k, y + h, x, y + h - r + k, x, y + h - r);
    pb.line_to(x, y + r);
    pb.cubic_to(x, y + r - k, x + r - k, y, x + r, y);
    pb.close();
    pb.finish()
}

pub fn fill_round(pm: &mut Pixmap, x: f32, y: f32, w: f32, h: f32, r: f32, c: Color) {
    if let Some(p) = round_rect(x, y, w, h, r) {
        pm.fill_path(&p, &paint(c), FillRule::Winding, Transform::identity(), None);
    }
}

pub fn stroke_round(pm: &mut Pixmap, x: f32, y: f32, w: f32, h: f32, r: f32, c: Color, width: f32) {
    if let Some(p) = round_rect(x, y, w, h, r) {
        let st = Stroke { width, ..Stroke::default() };
        pm.stroke_path(&p, &paint(c), &st, Transform::identity(), None);
    }
}

pub fn line(pm: &mut Pixmap, x1: f32, y1: f32, x2: f32, y2: f32, c: Color, width: f32) {
    let mut pb = PathBuilder::new();
    pb.move_to(x1, y1);
    pb.line_to(x2, y2);
    if let Some(p) = pb.finish() {
        let st = Stroke { width, line_cap: LineCap::Round, line_join: LineJoin::Round, ..Stroke::default() };
        pm.stroke_path(&p, &paint(c), &st, Transform::identity(), None);
    }
}

pub fn stroke_path(pm: &mut Pixmap, pb: PathBuilder, c: Color, width: f32) {
    if let Some(p) = pb.finish() {
        let st = Stroke { width, line_cap: LineCap::Round, line_join: LineJoin::Round, ..Stroke::default() };
        pm.stroke_path(&p, &paint(c), &st, Transform::identity(), None);
    }
}

pub fn circle(pm: &mut Pixmap, cx: f32, cy: f32, r: f32, c: Color) {
    if let Some(p) = PathBuilder::from_circle(cx, cy, r) {
        pm.fill_path(&p, &paint(c), FillRule::Winding, Transform::identity(), None);
    }
}

// ---------------- text ----------------

pub struct Font {
    font: fontdue::Font,
}

/// The system font files to try, best first: ones with Latin and Cyrillic (Segoe UI, Arial/Helvetica, DejaVu/Noto).
pub fn font_candidates() -> Vec<String> {
    let mut candidates: Vec<String> = Vec::new();
    if cfg!(windows) {
        let win = std::env::var("WINDIR").unwrap_or_else(|_| "C:\\Windows".into());
        candidates.push(format!("{win}\\Fonts\\segoeui.ttf"));
        candidates.push(format!("{win}\\Fonts\\arial.ttf"));
    } else if cfg!(target_os = "macos") {
        for p in ["/System/Library/Fonts/Supplemental/Arial.ttf", "/Library/Fonts/Arial Unicode.ttf", "/System/Library/Fonts/Helvetica.ttc"] {
            candidates.push(p.into());
        }
    } else {
        if let Ok(out) = std::process::Command::new("fc-match").args(["-f", "%{file}", "sans:lang=ru"]).output() {
            candidates.push(String::from_utf8_lossy(&out.stdout).trim().to_string());
        }
        for p in ["/usr/share/fonts/truetype/dejavu/DejaVuSans.ttf", "/usr/share/fonts/TTF/DejaVuSans.ttf",
                  "/usr/share/fonts/dejavu-sans-fonts/DejaVuSans.ttf", "/usr/share/fonts/noto/NotoSans-Regular.ttf",
                  "/usr/share/fonts/truetype/noto/NotoSans-Regular.ttf"] {
            candidates.push(p.into());
        }
    }
    candidates.retain(|p| !p.is_empty());
    candidates
}

/// A system font that has Latin and Cyrillic, found once.
pub fn ui_font() -> &'static Font {
    static F: OnceLock<Font> = OnceLock::new();
    F.get_or_init(|| {
        for path in font_candidates() {
            if let Ok(bytes) = std::fs::read(&path) {
                if let Ok(font) = fontdue::Font::from_bytes(bytes, fontdue::FontSettings::default()) {
                    return Font { font };
                }
            }
        }
        panic!("no usable system font found");
    })
}

thread_local! {
    static GLYPHS: std::cell::RefCell<HashMap<(char, u32), (fontdue::Metrics, Vec<u8>)>> = std::cell::RefCell::new(HashMap::new());
}

impl Font {
    fn glyph(&self, ch: char, px: f32) -> (fontdue::Metrics, Vec<u8>) {
        let key = (ch, (px * 4.0) as u32);
        GLYPHS.with(|g| {
            g.borrow_mut().entry(key).or_insert_with(|| self.font.rasterize(ch, px)).clone()
        })
    }

    pub fn width(&self, text: &str, px: f32) -> f32 {
        text.chars().map(|c| self.font.metrics(c, px).advance_width).sum()
    }

    /// Draws text with its baseline at y; returns the width.
    pub fn draw(&self, pm: &mut Pixmap, text: &str, x: f32, y: f32, px: f32, color: Color) -> f32 {
        let (w, h) = (pm.width() as i32, pm.height() as i32);
        let c = color.to_color_u8();
        let mut pen = x;
        let data = pm.data_mut();
        for ch in text.chars() {
            let (m, bitmap) = self.glyph(ch, px);
            let gx = (pen + m.xmin as f32).round() as i32;
            let gy = (y - m.height as f32 - m.ymin as f32).round() as i32;
            for row in 0..m.height as i32 {
                let py = gy + row;
                if py < 0 || py >= h {
                    continue;
                }
                for col in 0..m.width as i32 {
                    let px_ = gx + col;
                    if px_ < 0 || px_ >= w {
                        continue;
                    }
                    let cov = bitmap[(row * m.width as i32 + col) as usize] as u32 * c.alpha() as u32 / 255;
                    if cov == 0 {
                        continue;
                    }
                    let i = ((py * w + px_) * 4) as usize;
                    // source-over in premultiplied RGBA
                    let inv = 255 - cov;
                    data[i] = ((c.red() as u32 * cov + data[i] as u32 * inv) / 255) as u8;
                    data[i + 1] = ((c.green() as u32 * cov + data[i + 1] as u32 * inv) / 255) as u8;
                    data[i + 2] = ((c.blue() as u32 * cov + data[i + 2] as u32 * inv) / 255) as u8;
                    data[i + 3] = (cov + data[i + 3] as u32 * inv / 255) as u8;
                }
            }
            pen += m.advance_width;
        }
        pen - x
    }

    /// The text cut with "…" to fit max_w.
    pub fn elide(&self, text: &str, px: f32, max_w: f32) -> String {
        if self.width(text, px) <= max_w {
            return text.to_string();
        }
        let mut s: String = text.to_string();
        while !s.is_empty() && self.width(&format!("{s}…"), px) > max_w {
            s.pop();
        }
        format!("{s}…")
    }
}

/// Premultiplied RGBA pixmap → the 0RGB words softbuffer shows.
pub fn present(pm: &Pixmap, out: &mut [u32]) {
    for (dst, px) in out.iter_mut().zip(pm.data().chunks_exact(4)) {
        *dst = (px[0] as u32) << 16 | (px[1] as u32) << 8 | px[2] as u32;
    }
}

// ---------------- icons (drawn, the same on every system) ----------------

pub fn icon(pm: &mut Pixmap, name: &str, cx: f32, cy: f32, ink: Color) {
    let u = 7.5;
    match name {
        "upload" => {
            line(pm, cx - u, cy - u, cx + u, cy - u, ink, 1.8);
            line(pm, cx, cy + u, cx, cy - u + 4.0, ink, 1.8);
            line(pm, cx - 4.5, cy - u + 8.5, cx, cy - u + 4.0, ink, 1.8);
            line(pm, cx + 4.5, cy - u + 8.5, cx, cy - u + 4.0, ink, 1.8);
        }
        "copy" => {
            stroke_round(pm, cx - u + 3.0, cy - u + 3.0, 2.0 * u - 3.0, 2.0 * u - 3.0, 2.0, ink, 1.8);
            let mut pb = PathBuilder::new();
            pb.move_to(cx - u, cy + u - 5.0);
            pb.line_to(cx - u, cy - u);
            pb.line_to(cx + u - 5.0, cy - u);
            stroke_path(pm, pb, ink, 1.8);
        }
        "save" => {
            stroke_round(pm, cx - u, cy - u, 2.0 * u, 2.0 * u, 2.0, ink, 1.8);
            stroke_round(pm, cx - u + 3.5, cy - u, 2.0 * u - 7.0, 5.0, 0.5, ink, 1.6);
            stroke_round(pm, cx - u + 3.0, cy + 1.5, 2.0 * u - 6.0, u - 1.5, 0.5, ink, 1.6);
        }
        "print" => {
            stroke_round(pm, cx - u * 0.55, cy - u, u * 1.1, u * 0.7, 0.5, ink, 1.6);
            stroke_round(pm, cx - u, cy - u * 0.3, 2.0 * u, u * 1.0, 2.0, ink, 1.6);
            fill_rect(pm, cx - u * 0.55, cy + u * 0.35, u * 1.1, u * 0.7, rgba(255, 255, 255, 255));
            stroke_round(pm, cx - u * 0.55, cy + u * 0.35, u * 1.1, u * 0.7, 0.5, ink, 1.6);
        }
        "close" => {
            line(pm, cx - u * 0.8, cy - u * 0.8, cx + u * 0.8, cy + u * 0.8, ink, 1.8);
            line(pm, cx + u * 0.8, cy - u * 0.8, cx - u * 0.8, cy + u * 0.8, ink, 1.8);
        }
        "speaker" => {
            let mut pb = PathBuilder::new();
            pb.move_to(cx - u, cy - u * 0.35);
            pb.line_to(cx - u * 0.45, cy - u * 0.35);
            pb.line_to(cx + u * 0.15, cy - u * 0.9);
            pb.line_to(cx + u * 0.15, cy + u * 0.9);
            pb.line_to(cx - u * 0.45, cy + u * 0.35);
            pb.line_to(cx - u, cy + u * 0.35);
            pb.close();
            stroke_path(pm, pb, ink, 1.6);
            let mut pb = PathBuilder::new();
            pb.move_to(cx + u * 0.5, cy - u * 0.45);
            pb.quad_to(cx + u * 0.85, cy, cx + u * 0.5, cy + u * 0.45);
            stroke_path(pm, pb, ink, 1.6);
            let mut pb = PathBuilder::new();
            pb.move_to(cx + u * 0.75, cy - u * 0.8);
            pb.quad_to(cx + u * 1.3, cy, cx + u * 0.75, cy + u * 0.8);
            stroke_path(pm, pb, ink, 1.6);
        }
        "mic" => {
            stroke_round(pm, cx - u * 0.35, cy - u, u * 0.7, u * 1.25, u * 0.35, ink, 1.6);
            let mut pb = PathBuilder::new();
            pb.move_to(cx - u * 0.7, cy - u * 0.05);
            pb.quad_to(cx - u * 0.7, cy + u * 0.65, cx, cy + u * 0.65);
            pb.quad_to(cx + u * 0.7, cy + u * 0.65, cx + u * 0.7, cy - u * 0.05);
            stroke_path(pm, pb, ink, 1.6);
            line(pm, cx, cy + u * 0.65, cx, cy + u, ink, 1.6);
            line(pm, cx - u * 0.4, cy + u, cx + u * 0.4, cy + u, ink, 1.6);
        }
        "undo" => {
            let mut pb = PathBuilder::new();
            pb.move_to(cx - u * 0.6, cy - u * 0.35);
            pb.line_to(cx + u * 0.2, cy - u * 0.35);
            pb.cubic_to(cx + u * 1.05, cy - u * 0.35, cx + u * 1.05, cy + u * 0.8, cx + u * 0.2, cy + u * 0.8);
            pb.line_to(cx - u * 0.4, cy + u * 0.8);
            stroke_path(pm, pb, ink, 1.8);
            let mut pb = PathBuilder::new();
            pb.move_to(cx - u * 0.1, cy - u * 0.85);
            pb.line_to(cx - u * 0.65, cy - u * 0.35);
            pb.line_to(cx - u * 0.1, cy + u * 0.15);
            stroke_path(pm, pb, ink, 1.8);
        }
        "folder" => {
            let mut pb = PathBuilder::new();
            pb.move_to(cx - u, cy + u * 0.8);
            pb.line_to(cx - u, cy - u * 0.7);
            pb.line_to(cx - u * 0.25, cy - u * 0.7);
            pb.line_to(cx + u * 0.05, cy - u * 0.35);
            pb.line_to(cx + u, cy - u * 0.35);
            pb.line_to(cx + u, cy + u * 0.8);
            pb.close();
            stroke_path(pm, pb, ink, 1.6);
        }
        _ => {}
    }
}
