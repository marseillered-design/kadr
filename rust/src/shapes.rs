//! What can be drawn on a screenshot: pen, line, arrow, rectangle, ellipse, highlighter, text, numbered steps,
//! pixelate and blur — the same tools as the other Kadr versions. Coordinates are the monitor's pixels.

use tiny_skia::{Color, FillRule, LineCap, LineJoin, PathBuilder, Pixmap, PixmapPaint, Rect, Stroke, Transform};

use crate::gfx::{self, rgba};

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Tool {
    Pen,
    Line,
    Arrow,
    Rect,
    Ellipse,
    Marker,
    Text,
    Step,
    Pixelate,
    Blur,
}

pub const TOOLS: [Tool; 10] = [Tool::Pen, Tool::Line, Tool::Arrow, Tool::Rect, Tool::Ellipse, Tool::Marker, Tool::Text, Tool::Step, Tool::Pixelate, Tool::Blur];

impl Tool {
    pub fn tip(self) -> &'static str {
        match self {
            Tool::Pen => "Карандаш (P)",
            Tool::Line => "Линия (L)",
            Tool::Arrow => "Стрелка (A)",
            Tool::Rect => "Прямоугольник (R)",
            Tool::Ellipse => "Овал (E)",
            Tool::Marker => "Маркер (M)",
            Tool::Text => "Текст (T)",
            Tool::Step => "Шаги 1, 2, 3 (N)",
            Tool::Pixelate => "Скрыть пикселями (B)",
            Tool::Blur => "Размытие (U)",
        }
    }
}

#[derive(Clone)]
pub enum Shape {
    Stroke { pts: Vec<(f32, f32)>, color: Color, size: f32, marker: bool },
    Line { a: (f32, f32), b: (f32, f32), color: Color, size: f32, arrow: bool },
    Rect { a: (f32, f32), b: (f32, f32), color: Color, size: f32, ellipse: bool },
    Text { pos: (f32, f32), text: String, color: Color, size: f32, editing: bool },
    Step { c: (f32, f32), n: u32, color: Color, size: f32 },
    /// `patch` is the hidden picture, made once the shape is finished (until then it is made on each paint).
    Hide { a: (f32, f32), b: (f32, f32), smooth: bool, patch: Option<Pixmap> },
}

fn norm(a: (f32, f32), b: (f32, f32)) -> (f32, f32, f32, f32) {
    (a.0.min(b.0), a.1.min(b.1), (a.0 - b.0).abs(), (a.1 - b.1).abs())
}

fn stroke(width: f32) -> Stroke {
    Stroke { width, line_cap: LineCap::Round, line_join: LineJoin::Round, ..Stroke::default() }
}

/// `size` is already in screen pixels (the 1–20 setting times the monitor's scale).
pub fn text_px(size: f32) -> f32 {
    8.0 + size * 4.0
}

pub fn step_r(size: f32) -> f32 {
    8.0 + size * 3.25
}

impl Shape {
    /// Too small to keep (a click without dragging).
    pub fn trivial(&self) -> bool {
        match self {
            Shape::Stroke { pts, .. } => pts.len() < 2,
            Shape::Line { a, b, .. } => (a.0 - b.0).abs() + (a.1 - b.1).abs() < 3.0,
            Shape::Rect { a, b, .. } | Shape::Hide { a, b, .. } => (a.0 - b.0).abs() < 3.0 || (a.1 - b.1).abs() < 3.0,
            Shape::Text { text, .. } => text.trim().is_empty(),
            Shape::Step { .. } => false,
        }
    }

    /// Draws onto pm; `src` is the screen picture (for pixelate/blur), `off` moves everything (for the final crop).
    pub fn draw(&self, pm: &mut Pixmap, src: &Pixmap, off: (f32, f32), clip: Option<&tiny_skia::Mask>) {
        let tr = Transform::from_translate(-off.0, -off.1);
        match self {
            Shape::Stroke { pts, color, size, marker } => {
                if pts.is_empty() {
                    return;
                }
                let mut pb = PathBuilder::new();
                pb.move_to(pts[0].0, pts[0].1);
                if pts.len() == 1 {
                    pb.line_to(pts[0].0 + 0.1, pts[0].1);
                }
                for p in &pts[1..] {
                    pb.line_to(p.0, p.1);
                }
                let (c, w) = if *marker {
                    let mut c = *color;
                    c.set_alpha(0.38);
                    (c, (size * 5.0).max(12.0))
                } else {
                    (*color, *size)
                };
                if let Some(p) = pb.finish() {
                    let mut st = stroke(w);
                    if *marker {
                        st.line_cap = LineCap::Square;
                    }
                    pm.stroke_path(&p, &gfx::paint(c), &st, tr, clip);
                }
            }
            Shape::Line { a, b, color, size, arrow } => {
                let mut end = *b;
                if *arrow {
                    // the head: a filled triangle sized by the line width
                    let (dx, dy) = (b.0 - a.0, b.1 - a.1);
                    let len = (dx * dx + dy * dy).sqrt().max(1.0);
                    let (ux, uy) = (dx / len, dy / len);
                    let head = (size * 4.0 + 8.0).min(len * 0.6);
                    let half = head * 0.55;
                    let base = (b.0 - ux * head, b.1 - uy * head);
                    let mut pb = PathBuilder::new();
                    pb.move_to(b.0 + ux * size * 0.5, b.1 + uy * size * 0.5);
                    pb.line_to(base.0 - uy * half, base.1 + ux * half);
                    pb.line_to(base.0 + uy * half, base.1 - ux * half);
                    pb.close();
                    if let Some(p) = pb.finish() {
                        pm.fill_path(&p, &gfx::paint(*color), FillRule::Winding, tr, clip);
                    }
                    end = (base.0 + ux * 1.0, base.1 + uy * 1.0);
                }
                let mut pb = PathBuilder::new();
                pb.move_to(a.0, a.1);
                pb.line_to(end.0, end.1);
                if let Some(p) = pb.finish() {
                    pm.stroke_path(&p, &gfx::paint(*color), &stroke(*size), tr, clip);
                }
            }
            Shape::Rect { a, b, color, size, ellipse } => {
                let (x, y, w, h) = norm(*a, *b);
                let Some(r) = Rect::from_xywh(x, y, w.max(1.0), h.max(1.0)) else { return };
                let path = if *ellipse { PathBuilder::from_oval(r) } else { PathBuilder::from_rect(r).into() };
                if let Some(p) = path {
                    let mut st = stroke(*size);
                    if !*ellipse {
                        st.line_join = LineJoin::Miter;
                    }
                    pm.stroke_path(&p, &gfx::paint(*color), &st, tr, clip);
                }
            }
            Shape::Step { c, n, color, size } => {
                let r = step_r(*size);
                if let Some(p) = PathBuilder::from_circle(c.0, c.1, r) {
                    pm.fill_path(&p, &gfx::paint(*color), FillRule::Winding, tr, clip);
                }
                let font = gfx::ui_font();
                let px = r * 1.15;
                let label = n.to_string();
                let w = font.width(&label, px);
                let ink = if color.red() + color.green() + color.blue() > 2.4 { rgba(30, 30, 30, 255) } else { rgba(255, 255, 255, 255) };
                font.draw(pm, &label, c.0 - w / 2.0 - off.0, c.1 + px * 0.36 - off.1, px, ink);
            }
            Shape::Text { pos, text, color, size, editing } => {
                let font = gfx::ui_font();
                let px = text_px(*size);
                let lines: Vec<&str> = text.split('\n').collect();
                let mut last_w = 0.0;
                for (i, line) in lines.iter().enumerate() {
                    let y = pos.1 + px * (i as f32 + 1.0) * 1.2;
                    // a thin dark outline keeps light text readable on light screens
                    if color.red() + color.green() + color.blue() > 2.2 {
                        for (dx, dy) in [(-1.0, 0.0), (1.0, 0.0), (0.0, -1.0), (0.0, 1.0)] {
                            font.draw(pm, line, pos.0 + dx - off.0, y + dy - off.1, px, rgba(0, 0, 0, 160));
                        }
                    }
                    last_w = font.draw(pm, line, pos.0 - off.0, y - off.1, px, *color);
                }
                if *editing {
                    let y = pos.1 + px * lines.len() as f32 * 1.2;
                    let x = pos.0 + last_w + 2.0;
                    gfx::fill_rect(pm, x - off.0, y - px * 0.95 - off.1, 2.0, px * 1.1, *color);
                    if text.is_empty() {
                        gfx::stroke_round(pm, pos.0 - 4.0 - off.0, pos.1 - off.1, px * 4.0, px * 1.5, 3.0, rgba(255, 255, 255, 160), 1.0);
                    }
                }
            }
            Shape::Hide { a, b, smooth, patch } => {
                let (x, y, w, h) = norm(*a, *b);
                let fresh;
                let p = match patch {
                    Some(p) => p,
                    None => match hidden(src, x as i32, y as i32, w as i32, h as i32, *smooth) {
                        Some(p) => {
                            fresh = p;
                            &fresh
                        }
                        None => return,
                    },
                };
                pm.draw_pixmap((x.max(0.0) - off.0) as i32, (y.max(0.0) - off.1) as i32, p.as_ref(), &PixmapPaint::default(), Transform::identity(), clip);
            }
        }
    }

    /// Called when the shape is finished: pixelate/blur keep their picture instead of making it on each paint.
    pub fn bake(&mut self, src: &Pixmap) {
        if let Shape::Hide { a, b, smooth, patch } = self {
            let (x, y, w, h) = norm(*a, *b);
            *patch = hidden(src, x as i32, y as i32, w as i32, h as i32, *smooth);
        }
    }
}

/// The screen picture under (x, y, w, h), made unreadable: big squares (pixelate) or a strong blur.
fn hidden(src: &Pixmap, x: i32, y: i32, w: i32, h: i32, smooth: bool) -> Option<Pixmap> {
    let (sw, sh) = (src.width() as i32, src.height() as i32);
    let (x0, y0) = (x.max(0), y.max(0));
    let (x1, y1) = ((x + w).min(sw), (y + h).min(sh));
    let (w, h) = (x1 - x0, y1 - y0);
    if w < 2 || h < 2 {
        return None;
    }
    let mut out = Pixmap::new(w as u32, h as u32)?;
    let s = src.data();
    let get = |px: i32, py: i32| -> [u32; 3] {
        let o = (((py.clamp(0, sh - 1)) * sw + px.clamp(0, sw - 1)) * 4) as usize;
        [s[o] as u32, s[o + 1] as u32, s[o + 2] as u32]
    };
    let d = out.data_mut();
    if !smooth {
        let cell = 12;
        let mut by = 0;
        while by < h {
            let mut bx = 0;
            while bx < w {
                let (cw, ch) = (cell.min(w - bx), cell.min(h - by));
                let mut sum = [0u32; 3];
                for yy in 0..ch {
                    for xx in 0..cw {
                        let p = get(x0 + bx + xx, y0 + by + yy);
                        sum[0] += p[0]; sum[1] += p[1]; sum[2] += p[2];
                    }
                }
                let n = (cw * ch) as u32;
                for yy in 0..ch {
                    for xx in 0..cw {
                        let o = (((by + yy) * w + bx + xx) * 4) as usize;
                        d[o] = (sum[0] / n) as u8; d[o + 1] = (sum[1] / n) as u8; d[o + 2] = (sum[2] / n) as u8; d[o + 3] = 255;
                    }
                }
                bx += cell;
            }
            by += cell;
        }
    } else {
        // a strong blur: shrink 16×, then smooth back up (cheap and wipes any text out)
        let k = 16;
        let (tw, th) = ((w + k - 1) / k, (h + k - 1) / k);
        let mut small = vec![[0u32; 3]; (tw * th) as usize];
        for ty in 0..th {
            for tx in 0..tw {
                let mut sum = [0u32; 3];
                let mut n = 0;
                for yy in 0..k {
                    for xx in 0..k {
                        let (px, py) = (tx * k + xx, ty * k + yy);
                        if px < w && py < h {
                            let p = get(x0 + px, y0 + py);
                            sum[0] += p[0]; sum[1] += p[1]; sum[2] += p[2];
                            n += 1;
                        }
                    }
                }
                small[(ty * tw + tx) as usize] = [sum[0] / n.max(1), sum[1] / n.max(1), sum[2] / n.max(1)];
            }
        }
        let at = |tx: i32, ty: i32| small[(ty.clamp(0, th - 1) * tw + tx.clamp(0, tw - 1)) as usize];
        for py in 0..h {
            for px in 0..w {
                // bilinear between the small cells' centres
                let fx = (px as f32 + 0.5) / k as f32 - 0.5;
                let fy = (py as f32 + 0.5) / k as f32 - 0.5;
                let (ix, iy) = (fx.floor() as i32, fy.floor() as i32);
                let (ax, ay) = (fx - ix as f32, fy - iy as f32);
                let (c00, c10, c01, c11) = (at(ix, iy), at(ix + 1, iy), at(ix, iy + 1), at(ix + 1, iy + 1));
                let o = ((py * w + px) * 4) as usize;
                for ch in 0..3 {
                    let top = c00[ch] as f32 * (1.0 - ax) + c10[ch] as f32 * ax;
                    let bot = c01[ch] as f32 * (1.0 - ax) + c11[ch] as f32 * ax;
                    d[o + ch] = (top * (1.0 - ay) + bot * ay) as u8;
                }
                d[o + 3] = 255;
            }
        }
    }
    Some(out)
}

pub fn draw_tool_icon(pm: &mut Pixmap, tool: Tool, cx: f32, cy: f32, ink: Color, k: f32) {
    let u = 7.5 * k;
    let w = 1.8 * k;
    match tool {
        Tool::Pen => {
            let mut pb = PathBuilder::new();
            pb.move_to(cx - u, cy + u);
            pb.line_to(cx - u + k, cy + u - 4.0 * k);
            pb.line_to(cx + u - 3.0 * k, cy - u);
            pb.line_to(cx + u, cy - u + 3.0 * k);
            pb.line_to(cx - u + 4.0 * k, cy + u - k);
            pb.close();
            gfx::stroke_path(pm, pb, ink, w);
        }
        Tool::Line => gfx::line(pm, cx - u, cy + u, cx + u, cy - u, ink, w),
        Tool::Arrow => {
            gfx::line(pm, cx - u, cy + u, cx + u - k, cy - u + k, ink, w);
            let mut pb = PathBuilder::new();
            pb.move_to(cx + u + k, cy - u - k);
            pb.line_to(cx + u + k - 7.0 * k, cy - u - k);
            pb.line_to(cx + u + k, cy - u - k + 7.0 * k);
            pb.close();
            if let Some(p) = pb.finish() {
                pm.fill_path(&p, &gfx::paint(ink), FillRule::Winding, Transform::identity(), None);
            }
        }
        Tool::Rect => gfx::stroke_round(pm, cx - u, cy - u * 0.72, 2.0 * u, 1.44 * u, 0.0, ink, w),
        Tool::Ellipse => {
            if let Some(r) = Rect::from_xywh(cx - u, cy - u * 0.75, 2.0 * u, 1.5 * u) {
                if let Some(p) = PathBuilder::from_oval(r) {
                    pm.stroke_path(&p, &gfx::paint(ink), &stroke(w), Transform::identity(), None);
                }
            }
        }
        Tool::Marker => {
            let mut c = ink;
            c.set_alpha(0.45);
            gfx::line(pm, cx - u, cy + u * 0.2, cx + u, cy - u * 0.2, c, 6.0 * k);
            gfx::line(pm, cx - u, cy + u - k, cx + k, cy + u - k, ink, 2.5 * k);
        }
        Tool::Text => {
            let font = gfx::ui_font();
            let px = 18.0 * k;
            let tw = font.width("A", px);
            font.draw(pm, "A", cx - tw / 2.0, cy + px * 0.36, px, ink);
        }
        Tool::Step => {
            gfx::circle(pm, cx, cy, u, ink);
            let font = gfx::ui_font();
            let px = 11.0 * k;
            let tw = font.width("1", px);
            // the digit in the opposite of the circle: dark on a light circle (dark theme, chosen tool), else white
            let light = ink.red() + ink.green() + ink.blue() > 1.8;
            let digit = if light { rgba(40, 40, 44, 255) } else { rgba(255, 255, 255, 255) };
            font.draw(pm, "1", cx - tw / 2.0, cy + px * 0.36, px, digit);
        }
        Tool::Pixelate => {
            let c = 2.0 * u / 3.0;
            for i in 0..3 {
                for j in 0..3 {
                    let s = if (i + j) % 2 == 0 { 60 } else { 165 };
                    gfx::fill_rect(pm, cx - u + i as f32 * c, cy - u + j as f32 * c, c, c, rgba(s, s, s, 255));
                }
            }
        }
        Tool::Blur => {
            for (r, a) in [(u * 1.1, 40u8), (u * 0.8, 70), (u * 0.5, 120), (u * 0.25, 200)] {
                let mut c = ink;
                c.set_alpha(a as f32 / 255.0);
                gfx::circle(pm, cx, cy, r, c);
            }
        }
    }
}
