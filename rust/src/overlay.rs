//! The capture overlay: one borderless window per monitor showing its frozen picture, dimmed outside the
//! selection. Drag to select (or click a window / the desktop), move and resize with the grips, a magnifier
//! near the cursor, and the action bar: upload, copy, save, close.

use std::num::NonZeroU32;
use std::rc::Rc;

use tiny_skia::{Pixmap, PixmapPaint, Transform};
use winit::dpi::{PhysicalPosition, PhysicalSize};
use winit::event::{ElementState, MouseButton, WindowEvent};
use winit::event_loop::ActiveEventLoop;
use winit::keyboard::{Key, ModifiersState, NamedKey};
use winit::window::{CursorIcon, Window, WindowId, WindowLevel};

use crate::capture::{Shot, WinRect};
use crate::gfx::{self, rgba};
use crate::i18n::{f, t};

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct R {
    pub x: f32,
    pub y: f32,
    pub w: f32,
    pub h: f32,
}

impl R {
    fn contains(&self, px: f32, py: f32) -> bool {
        px >= self.x && py >= self.y && px < self.x + self.w && py < self.y + self.h
    }
    fn norm(ax: f32, ay: f32, bx: f32, by: f32) -> R {
        R { x: ax.min(bx), y: ay.min(by), w: (ax - bx).abs(), h: (ay - by).abs() }
    }
    fn clamp(self, w: f32, h: f32) -> R {
        let x = self.x.clamp(0.0, w);
        let y = self.y.clamp(0.0, h);
        R { x, y, w: (self.x + self.w).min(w) - x, h: (self.y + self.h).min(h) - y }
    }
}

pub enum Outcome {
    Cancel,
    /// The cropped picture and what to do with it: "copy", "save" or "upload".
    Done(image::RgbaImage, &'static str),
}

#[derive(PartialEq, Clone, Copy)]
enum Mode {
    Idle,
    Selecting,
    Moving,
    Resizing(usize),
}

struct Win {
    window: Rc<Window>,
    surface: softbuffer::Surface<Rc<Window>, Rc<Window>>,
    dimmed: Pixmap,
    frame: Pixmap,
}

#[derive(Clone, Copy, PartialEq)]
enum Btn {
    Upload,
    Copy,
    Save,
    Close,
}

pub struct Overlay {
    shots: Vec<Shot>,
    windows: Vec<WinRect>,
    wins: Vec<Win>,
    active: usize,
    sel: Option<R>,
    mode: Mode,
    down: (f32, f32),
    sel_down: R,
    dragged: bool,
    mouse: (f32, f32),
    mouse_win: usize,
    hover_win: Option<R>,
    down_win: Option<R>,
    hover_btn: Option<Btn>,
    mods: ModifiersState,
    pub dest: String,
    pub outcome: Option<Outcome>,
}

const DIM: u8 = 115;
const ACCENT: (u8, u8, u8) = (30, 136, 229);

impl Overlay {
    pub fn open(el: &ActiveEventLoop, shots: Vec<Shot>, windows: Vec<WinRect>, dest: String) -> Result<Overlay, String> {
        let mut wins = Vec::new();
        for s in &shots {
            let mut attrs = Window::default_attributes()
                .with_title("Kadr")
                .with_decorations(false)
                .with_resizable(false)
                .with_window_level(WindowLevel::AlwaysOnTop)
                .with_position(PhysicalPosition::new(s.x, s.y))
                .with_inner_size(PhysicalSize::new(s.w, s.h))
                .with_visible(false);
            #[cfg(windows)]
            {
                use winit::platform::windows::WindowAttributesExtWindows;
                attrs = attrs.with_skip_taskbar(true);
            }
            let window = Rc::new(el.create_window(attrs).map_err(|e| e.to_string())?);
            let context = softbuffer::Context::new(window.clone()).map_err(|e| e.to_string())?;
            let surface = softbuffer::Surface::new(&context, window.clone()).map_err(|e| e.to_string())?;
            // the dimmed picture is made once; only the selection is copied bright on each repaint
            let mut dimmed = s.image.clone();
            gfx::fill_rect(&mut dimmed, 0.0, 0.0, s.w as f32, s.h as f32, rgba(0, 0, 0, DIM));
            let frame = Pixmap::new(s.w, s.h).ok_or("monitor size")?;
            window.set_cursor(CursorIcon::Crosshair);
            wins.push(Win { window, surface, dimmed, frame });
        }
        // where the mouse is now
        let mut ov = Overlay {
            shots, windows, wins, active: 0, sel: None, mode: Mode::Idle, down: (0.0, 0.0),
            sel_down: R { x: 0.0, y: 0.0, w: 0.0, h: 0.0 }, dragged: false, mouse: (-1000.0, -1000.0), mouse_win: 0,
            hover_win: None, down_win: None, hover_btn: None, mods: ModifiersState::empty(), dest, outcome: None,
        };
        for w in &ov.wins {
            w.window.set_visible(true);
            w.window.request_redraw();
        }
        if let Some(w) = ov.wins.first() {
            w.window.focus_window();
        }
        ov.active = 0;
        Ok(ov)
    }

    pub fn owns(&self, id: WindowId) -> Option<usize> {
        self.wins.iter().position(|w| w.window.id() == id)
    }

    fn k(&self, i: usize) -> f32 {
        self.shots[i].scale.max(1.0)
    }

    fn screen(&self, i: usize) -> R {
        R { x: 0.0, y: 0.0, w: self.shots[i].w as f32, h: self.shots[i].h as f32 }
    }

    fn redraw_all(&self) {
        for w in &self.wins {
            w.window.request_redraw();
        }
    }

    // ---------------- events ----------------

    pub fn event(&mut self, i: usize, ev: WindowEvent) {
        match ev {
            WindowEvent::RedrawRequested => self.paint(i),
            WindowEvent::CloseRequested => self.finish_cancel(),
            WindowEvent::ModifiersChanged(m) => self.mods = m.state(),
            WindowEvent::CursorMoved { position, .. } => self.mouse_move(i, position.x as f32, position.y as f32),
            WindowEvent::MouseInput { state, button, .. } => match (state, button) {
                (ElementState::Pressed, MouseButton::Left) => self.mouse_down(i),
                (ElementState::Released, MouseButton::Left) => self.mouse_up(i),
                (ElementState::Pressed, MouseButton::Right) => {
                    if self.sel.is_some() {
                        self.sel = None;
                        self.mode = Mode::Idle;
                        self.redraw_all();
                    } else {
                        self.finish_cancel();
                    }
                }
                _ => {}
            },
            WindowEvent::KeyboardInput { event, .. } if event.state == ElementState::Pressed => self.key(event.logical_key),
            _ => {}
        }
    }

    fn grips(&self) -> Vec<(f32, f32)> {
        let Some(s) = self.sel else { return vec![] };
        let (l, t, r, b) = (s.x, s.y, s.x + s.w, s.y + s.h);
        let (mx, my) = ((l + r) / 2.0, (t + b) / 2.0);
        vec![(l, t), (mx, t), (r, t), (r, my), (r, b), (mx, b), (l, b), (l, my)]
    }

    fn hit_grip(&self, x: f32, y: f32) -> Option<usize> {
        let k = self.k(self.active);
        self.grips().iter().position(|(gx, gy)| (x - gx).abs() <= 7.0 * k && (y - gy).abs() <= 7.0 * k)
    }

    fn buttons(&self) -> Vec<(Btn, R)> {
        let Some(s) = self.sel else { return vec![] };
        if self.mode != Mode::Idle {
            return vec![];
        }
        let k = self.k(self.active);
        let (bs, pad, gap) = (34.0 * k, 4.0 * k, 8.0 * k);
        let list = [Btn::Upload, Btn::Copy, Btn::Save, Btn::Close];
        let (aw, ah) = (list.len() as f32 * bs + 2.0 * pad, bs + 2.0 * pad);
        let mon = self.screen(self.active);
        let mut ay = s.y + s.h + gap;
        if ay + ah > mon.h - gap {
            ay = s.y - gap - ah;
            if ay < gap {
                ay = s.y + s.h - ah - gap;
            }
        }
        let ax = (s.x + s.w - aw).clamp(gap, mon.w - aw - gap);
        list.iter().enumerate().map(|(n, b)| (*b, R { x: ax + pad + n as f32 * bs, y: ay + pad, w: bs, h: bs })).collect()
    }

    fn bar(&self) -> Option<R> {
        let b = self.buttons();
        let k = self.k(self.active);
        let (first, last) = (b.first()?, b.last()?);
        Some(R { x: first.1.x - 4.0 * k, y: first.1.y - 4.0 * k, w: last.1.x + last.1.w - first.1.x + 8.0 * k, h: first.1.h + 8.0 * k })
    }

    fn mouse_move(&mut self, i: usize, x: f32, y: f32) {
        self.mouse = (x, y);
        self.mouse_win = i;
        if (x - self.down.0).abs() + (y - self.down.1).abs() > 3.0 {
            self.dragged = true;
        }
        let (dx, dy) = (x - self.down.0, y - self.down.1);
        let mon = self.screen(self.active);
        match self.mode {
            Mode::Selecting if i == self.active => {
                self.sel = Some(R::norm(self.down.0, self.down.1, x.clamp(0.0, mon.w), y.clamp(0.0, mon.h)));
            }
            Mode::Moving => {
                let s = self.sel_down;
                self.sel = Some(R { x: (s.x + dx).clamp(0.0, mon.w - s.w), y: (s.y + dy).clamp(0.0, mon.h - s.h), ..s });
            }
            Mode::Resizing(g) => {
                let s = self.sel_down;
                let (mut l, mut t, mut r, mut b) = (s.x, s.y, s.x + s.w, s.y + s.h);
                if [0, 6, 7].contains(&g) { l += dx; }
                if [2, 3, 4].contains(&g) { r += dx; }
                if [0, 1, 2].contains(&g) { t += dy; }
                if [4, 5, 6].contains(&g) { b += dy; }
                self.sel = Some(R::norm(l, t, r, b).clamp(mon.w, mon.h));
            }
            _ => {
                if self.sel.is_none() {
                    // the window under the cursor (screen pixels → this monitor's pixels)
                    let (sx, sy) = (self.shots[i].x as f32 + x, self.shots[i].y as f32 + y);
                    self.hover_win = self.windows.iter().find(|w| sx >= w.x as f32 && sy >= w.y as f32 && sx < (w.x + w.w) as f32 && sy < (w.y + w.h) as f32)
                        .map(|w| R { x: (w.x - self.shots[i].x) as f32, y: (w.y - self.shots[i].y) as f32, w: w.w as f32, h: w.h as f32 }.clamp(self.shots[i].w as f32, self.shots[i].h as f32));
                }
                self.hover_btn = if i == self.active { self.buttons().iter().find(|(_, r)| r.contains(x, y)).map(|(b, _)| *b) } else { None };
                let cursor = if self.hover_btn.is_some() {
                    CursorIcon::Pointer
                } else if i == self.active && self.hit_grip(x, y).is_some() {
                    match self.hit_grip(x, y).unwrap() { 0 | 4 => CursorIcon::NwseResize, 2 | 6 => CursorIcon::NeswResize, 1 | 5 => CursorIcon::NsResize, _ => CursorIcon::EwResize }
                } else if i == self.active && self.sel.map(|s| s.contains(x, y)).unwrap_or(false) {
                    CursorIcon::Move
                } else {
                    CursorIcon::Crosshair
                };
                self.wins[i].window.set_cursor(cursor);
            }
        }
        self.redraw_all();
    }

    fn mouse_down(&mut self, i: usize) {
        let (x, y) = self.mouse;
        if i == self.active {
            if let Some(b) = self.hover_btn {
                self.press(b);
                return;
            }
            if self.bar().map(|r| r.contains(x, y)).unwrap_or(false) {
                return;
            }
        }
        self.down = (x, y);
        self.dragged = false;
        if self.sel.is_some() && i == self.active {
            if let Some(g) = self.hit_grip(x, y) {
                self.sel_down = self.sel.unwrap();
                self.mode = Mode::Resizing(g);
                return;
            }
            if self.sel.unwrap().contains(x, y) {
                self.sel_down = self.sel.unwrap();
                self.mode = Mode::Moving;
                return;
            }
        }
        self.active = i;
        self.down_win = self.hover_win;
        self.hover_win = None;
        self.sel = None;
        self.mode = Mode::Selecting;
        self.redraw_all();
    }

    fn mouse_up(&mut self, i: usize) {
        if self.mode == Mode::Selecting {
            let tiny = self.sel.map(|s| s.w < 3.0 || s.h < 3.0).unwrap_or(true);
            if !self.dragged || tiny {
                // a click: the window under it, or the whole monitor
                self.sel = Some(self.down_win.unwrap_or(self.screen(i)));
                self.active = i;
            }
        }
        self.mode = Mode::Idle;
        self.redraw_all();
    }

    fn key(&mut self, key: Key) {
        let ctrl = self.mods.control_key() || self.mods.super_key();
        match key.as_ref() {
            Key::Named(NamedKey::Escape) => self.finish_cancel(),
            Key::Named(NamedKey::Enter) => self.finish("copy"),
            Key::Character(c) if ctrl => match c.to_lowercase().as_str() {
                "c" | "с" => self.finish("copy"),
                "s" | "ы" => self.finish("save"),
                "d" | "в" => self.finish("upload"),
                "a" | "ф" => {
                    self.active = self.mouse_win;
                    self.sel = Some(self.screen(self.active));
                    self.redraw_all();
                }
                _ => {}
            },
            Key::Named(n @ (NamedKey::ArrowLeft | NamedKey::ArrowRight | NamedKey::ArrowUp | NamedKey::ArrowDown)) => {
                if let Some(mut s) = self.sel {
                    let step = if ctrl { 10.0 } else { 1.0 };
                    let (dx, dy) = match n {
                        NamedKey::ArrowLeft => (-step, 0.0),
                        NamedKey::ArrowRight => (step, 0.0),
                        NamedKey::ArrowUp => (0.0, -step),
                        _ => (0.0, step),
                    };
                    if self.mods.shift_key() {
                        s.w = (s.w + dx).max(1.0);
                        s.h = (s.h + dy).max(1.0);
                    } else {
                        s.x += dx;
                        s.y += dy;
                    }
                    let mon = self.screen(self.active);
                    self.sel = Some(s.clamp(mon.w, mon.h));
                    self.redraw_all();
                }
            }
            _ => {}
        }
    }

    fn press(&mut self, b: Btn) {
        match b {
            Btn::Upload => self.finish("upload"),
            Btn::Copy => self.finish("copy"),
            Btn::Save => self.finish("save"),
            Btn::Close => self.finish_cancel(),
        }
    }

    fn finish(&mut self, action: &'static str) {
        let Some(s) = self.sel else { return };
        let shot = &self.shots[self.active];
        let (x, y, w, h) = (s.x.round() as u32, s.y.round() as u32, s.w.round().max(1.0) as u32, s.h.round().max(1.0) as u32);
        let mut out = image::RgbaImage::new(w, h);
        let src = shot.image.data();
        for row in 0..h {
            let sy = (y + row).min(shot.h - 1);
            let start = ((sy * shot.w + x) * 4) as usize;
            let len = (w.min(shot.w - x) * 4) as usize;
            let dst = (row * w * 4) as usize;
            out.as_mut()[dst..dst + len].copy_from_slice(&src[start..start + len]);
        }
        self.outcome = Some(Outcome::Done(out, action));
        self.close();
    }

    fn finish_cancel(&mut self) {
        self.outcome = Some(Outcome::Cancel);
        self.close();
    }

    fn close(&mut self) {
        for w in &self.wins {
            w.window.set_visible(false);
        }
    }

    // ---------------- painting ----------------

    fn paint(&mut self, i: usize) {
        let k = self.k(i);
        let (w, h) = (self.shots[i].w, self.shots[i].h);
        let font = gfx::ui_font();
        let active = i == self.active;
        let sel = if active { self.sel } else { None };
        let buttons = if active { self.buttons() } else { vec![] };
        let bar = if active { self.bar() } else { None };
        let hover_btn = self.hover_btn;
        let hover_win = if i == self.mouse_win && self.sel.is_none() && self.mode == Mode::Idle { self.hover_win } else { None };
        let (mx, my) = self.mouse;
        let show_loupe = i == self.mouse_win && (self.mode == Mode::Selecting || self.mode != Mode::Moving && self.sel.is_none() || matches!(self.mode, Mode::Resizing(_)));
        let shot = &self.shots[i];
        let win = &mut self.wins[i];
        win.frame.data_mut().copy_from_slice(win.dimmed.data());
        let fr = &mut win.frame;

        // the selection (or the window under the cursor) bright
        for r in [sel, hover_win].into_iter().flatten() {
            copy_rect(fr, &shot.image, r);
        }
        if let Some(r) = hover_win {
            gfx::stroke_round(fr, r.x + 1.0, r.y + 1.0, r.w - 2.0, r.h - 2.0, 0.0, rgba(ACCENT.0, ACCENT.1, ACCENT.2, 255), (2.0 * k).max(2.0));
            label(fr, font, r.x, r.y, &format!("{} × {}", r.w as i32, r.h as i32), rgba(ACCENT.0, ACCENT.1, ACCENT.2, 225), k);
        }
        if let Some(s) = sel {
            // dashed frame: black under white
            gfx::stroke_round(fr, s.x - 0.5, s.y - 0.5, s.w + 1.0, s.h + 1.0, 0.0, rgba(0, 0, 0, 170), 1.0);
            dashed(fr, s, rgba(255, 255, 255, 255));
            if self.mode == Mode::Idle {
                for (gx, gy) in grips_of(s) {
                    let g = 7.0 * k;
                    gfx::fill_rect(fr, gx - g / 2.0, gy - g / 2.0, g, g, rgba(255, 255, 255, 255));
                    gfx::stroke_round(fr, gx - g / 2.0, gy - g / 2.0, g, g, 0.0, rgba(40, 40, 40, 200), 1.0);
                }
            }
            label(fr, font, s.x, s.y, &format!("{} × {}", s.w.round() as i32, s.h.round() as i32), rgba(20, 20, 20, 200), k);
        } else if i == self.mouse_win {
            let text = t("Выдели область мышью или щёлкни по окну · Esc — отмена");
            let px = 13.0 * k;
            let tw = font.width(&text, px) + 28.0 * k;
            let (hx, hy) = ((w as f32 - tw) / 2.0, 40.0 * k);
            gfx::fill_round(fr, hx, hy, tw, 44.0 * k, 10.0 * k, rgba(20, 20, 20, 215));
            font.draw(fr, &text, hx + 14.0 * k, hy + 27.0 * k, px, rgba(255, 255, 255, 255));
        }
        if let Some(b) = bar {
            gfx::fill_round(fr, b.x - 1.0, b.y + 2.0, b.w + 2.0, b.h + 2.0, 9.0 * k, rgba(0, 0, 0, 60));
            gfx::fill_round(fr, b.x, b.y, b.w, b.h, 8.0 * k, rgba(250, 251, 252, 255));
            for (btn, r) in &buttons {
                if Some(*btn) == hover_btn {
                    gfx::fill_round(fr, r.x + 2.0 * k, r.y + 2.0 * k, r.w - 4.0 * k, r.h - 4.0 * k, 6.0 * k, rgba(232, 236, 242, 255));
                }
                let name = match btn { Btn::Upload => "upload", Btn::Copy => "copy", Btn::Save => "save", Btn::Close => "close" };
                gfx::icon(fr, name, r.x + r.w / 2.0, r.y + r.h / 2.0, rgba(45, 45, 48, 255));
            }
            if let Some((btn, r)) = buttons.iter().find(|(b, _)| Some(*b) == hover_btn) {
                let tip = match btn {
                    Btn::Upload => f("Загрузить в {0} (Ctrl+D)", &[&self.dest]),
                    Btn::Copy => t("Копировать (Ctrl+C)"),
                    Btn::Save => t("Сохранить (Ctrl+S)"),
                    Btn::Close => t("Закрыть (Esc)"),
                };
                let px = 12.0 * k;
                let tw = font.width(&tip, px) + 14.0 * k;
                let mut ty = b.y + b.h + 6.0 * k;
                if ty + 24.0 * k > h as f32 {
                    ty = b.y - 30.0 * k;
                }
                let tx = (r.x + r.w / 2.0 - tw / 2.0).clamp(4.0, w as f32 - tw - 4.0);
                gfx::fill_round(fr, tx, ty, tw, 24.0 * k, 5.0 * k, rgba(32, 32, 34, 235));
                font.draw(fr, &tip, tx + 7.0 * k, ty + 16.5 * k, px, rgba(255, 255, 255, 255));
            }
        }
        if show_loupe && mx >= 0.0 && my >= 0.0 && mx < w as f32 && my < h as f32 {
            loupe(fr, &shot.image, mx, my, k, (shot.x as f32 + mx) as i32, (shot.y as f32 + my) as i32);
        }

        // to the screen
        let (Some(nw), Some(nh)) = (NonZeroU32::new(w), NonZeroU32::new(h)) else { return };
        if win.surface.resize(nw, nh).is_ok() {
            if let Ok(mut buf) = win.surface.buffer_mut() {
                gfx::present(&win.frame, &mut buf);
                let _ = buf.present();
            }
        }
    }
}

fn grips_of(s: R) -> Vec<(f32, f32)> {
    let (l, t, r, b) = (s.x, s.y, s.x + s.w, s.y + s.h);
    let (mx, my) = ((l + r) / 2.0, (t + b) / 2.0);
    vec![(l, t), (mx, t), (r, t), (r, my), (r, b), (mx, b), (l, b), (l, my)]
}

/// Copies a rectangle of the bright picture over the dimmed one.
fn copy_rect(dst: &mut Pixmap, src: &Pixmap, r: R) {
    let w = dst.width() as i32;
    let (x0, y0) = (r.x.max(0.0) as i32, r.y.max(0.0) as i32);
    let (x1, y1) = (((r.x + r.w) as i32).min(w), ((r.y + r.h) as i32).min(dst.height() as i32));
    if x1 <= x0 || y1 <= y0 {
        return;
    }
    let (s, d) = (src.data(), dst.data_mut());
    for y in y0..y1 {
        let a = ((y * w + x0) * 4) as usize;
        let b = ((y * w + x1) * 4) as usize;
        d[a..b].copy_from_slice(&s[a..b]);
    }
}

fn dashed(fr: &mut Pixmap, s: R, c: tiny_skia::Color) {
    let mut pb = tiny_skia::PathBuilder::new();
    pb.push_rect(tiny_skia::Rect::from_xywh(s.x - 0.5, s.y - 0.5, s.w + 1.0, s.h + 1.0).unwrap_or(tiny_skia::Rect::from_xywh(0.0, 0.0, 1.0, 1.0).unwrap()));
    if let Some(p) = pb.finish() {
        let mut st = tiny_skia::Stroke { width: 1.0, ..Default::default() };
        st.dash = tiny_skia::StrokeDash::new(vec![4.0, 4.0], 0.0);
        let mut paint = gfx::paint(c);
        paint.anti_alias = false;
        fr.stroke_path(&p, &paint, &st, Transform::identity(), None);
    }
}

fn label(fr: &mut Pixmap, font: &gfx::Font, x: f32, top: f32, text: &str, bg: tiny_skia::Color, k: f32) {
    let px = 13.0 * k;
    let (w, h) = (font.width(text, px) + 12.0 * k, 24.0 * k);
    let mut y = top - h - 6.0 * k;
    if y < 0.0 {
        y = top + 6.0 * k;
    }
    gfx::fill_round(fr, x, y, w, h, 5.0 * k, bg);
    font.draw(fr, text, x + 6.0 * k, y + 16.5 * k, px, rgba(255, 255, 255, 255));
}

/// 15×15 pixels around the cursor, enlarged, with the coordinates and the colour under the cursor.
fn loupe(fr: &mut Pixmap, img: &Pixmap, mx: f32, my: f32, k: f32, gx: i32, gy: i32) {
    const CELLS: i32 = 15;
    let z = (8.0 * k).round().max(6.0) as i32;
    let size = (CELLS * z) as f32;
    let info = 42.0 * k;
    let gap = 22.0 * k;
    let (w, h) = (fr.width() as f32, fr.height() as f32);
    let mut x = mx + gap;
    let mut y = my + gap;
    if x + size > w {
        x = mx - gap - size;
    }
    if y + size + info > h {
        y = my - gap - size - info;
    }
    gfx::fill_rect(fr, x + 2.0, y + 2.0, size, size + info, rgba(0, 0, 0, 70));
    gfx::fill_rect(fr, x, y, size, size + info, rgba(32, 32, 34, 255));
    let (cx, cy) = (mx as i32, my as i32);
    let src = img.data();
    let iw = img.width() as i32;
    for j in 0..CELLS {
        for i in 0..CELLS {
            let (px, py) = (cx - CELLS / 2 + i, cy - CELLS / 2 + j);
            let c = if px >= 0 && py >= 0 && px < iw && py < img.height() as i32 {
                let o = ((py * iw + px) * 4) as usize;
                rgba(src[o], src[o + 1], src[o + 2], 255)
            } else {
                rgba(0, 0, 0, 255)
            };
            gfx::fill_rect(fr, x + (i * z) as f32, y + (j * z) as f32, z as f32, z as f32, c);
        }
    }
    for n in 1..CELLS {
        let o = (n * z) as f32;
        gfx::fill_rect(fr, x + o, y, 1.0, size, rgba(255, 255, 255, 38));
        gfx::fill_rect(fr, x, y + o, size, 1.0, rgba(255, 255, 255, 38));
    }
    let c0 = ((CELLS / 2) * z) as f32;
    gfx::stroke_round(fr, x + c0 - 0.5, y + c0 - 0.5, z as f32 + 1.0, z as f32 + 1.0, 0.0, rgba(0, 0, 0, 255), 1.0);
    gfx::stroke_round(fr, x + c0 + 0.5, y + c0 + 0.5, z as f32 - 1.0, z as f32 - 1.0, 0.0, rgba(255, 255, 255, 255), 1.0);
    gfx::stroke_round(fr, x + 0.5, y + 0.5, size - 1.0, size + info - 1.0, 0.0, rgba(255, 255, 255, 150), 1.0);
    let font = gfx::ui_font();
    let px = 12.0 * k;
    font.draw(fr, &format!("{gx}, {gy}"), x + 6.0 * k, y + size + 16.0 * k, px, rgba(255, 255, 255, 255));
    let (hx, hy) = (cx.clamp(0, iw - 1), cy.clamp(0, img.height() as i32 - 1));
    let o = ((hy * iw + hx) * 4) as usize;
    let (r, g, b) = (src[o], src[o + 1], src[o + 2]);
    gfx::fill_rect(fr, x + 7.0 * k, y + size + 23.0 * k, 11.0 * k, 11.0 * k, rgba(r, g, b, 255));
    font.draw(fr, &format!("#{r:02X}{g:02X}{b:02X}"), x + 23.0 * k, y + size + 34.0 * k, px, rgba(255, 255, 255, 255));
    let _ = PixmapPaint::default();
}
