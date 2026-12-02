//! The capture overlay: one borderless window per monitor showing its frozen picture, dimmed outside the
//! selection. Drag to select (or click a window / the desktop), move and resize with the grips, a magnifier
//! near the cursor, the drawing tools beside the selection and the action bar: upload, copy, save, close.

use std::num::NonZeroU32;
use std::rc::Rc;
use std::time::{Duration, Instant};

use tiny_skia::{Color, FillRule, Mask, Pixmap, PixmapPaint, Transform};
use winit::dpi::{PhysicalPosition, PhysicalSize};
use winit::event::{ElementState, KeyEvent, MouseButton, MouseScrollDelta, WindowEvent};
use winit::event_loop::ActiveEventLoop;
use winit::keyboard::{Key, KeyCode, ModifiersState, NamedKey, PhysicalKey};
use winit::window::{CursorIcon, Window, WindowId, WindowLevel};

use crate::capture::{Shot, WinRect};
use crate::gfx::{self, rgba};
use crate::i18n::{f, t};
use crate::shapes::{self, Shape, Tool, TOOLS};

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
    /// Video mode: record this area (screen pixels: x, y, w, h) with or without the computer's sound and the mic.
    Record { area: (i32, i32, i32, i32), mon: (i32, i32, i32, i32), scale: f32, sys: bool, mic: bool },
}

#[derive(PartialEq, Clone, Copy)]
enum Mode {
    Idle,
    Selecting,
    Moving,
    Resizing(usize),
    Drawing,
}

struct Win {
    window: Rc<Window>,
    surface: softbuffer::Surface<Rc<Window>, Rc<Window>>,
    dimmed: Pixmap,
    frame: Pixmap,
}

#[derive(Clone, Copy, PartialEq)]
enum Btn {
    Tool(Tool),
    Color,
    Undo,
    Swatch(usize),
    Upload,
    Copy,
    Save,
    Print,
    /// The small arrow next to Upload: choose where to upload.
    UpMenu,
    /// An entry of that list (index into `dests`).
    Dest(usize),
    Close,
    Record,
    Sound,
    Mic,
}

/// The drawing colour and size the overlay starts with (from settings) and ends with (saved back).
#[derive(Clone)]
pub struct Pen {
    pub color: (u8, u8, u8),
    pub size: u32,
    pub palette: Vec<(u8, u8, u8)>,
}

/// Where the bars and their buttons are for the current selection.
struct Layout {
    bars: Vec<R>,
    btns: Vec<(Btn, R)>,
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
    /// Every place an upload can go (for the list next to Upload); empty = no list.
    pub dests: Vec<String>,
    /// Chosen from that list for this picture (else `dest`).
    pub upload_to: Option<String>,
    dest_menu: bool,
    pub outcome: Option<Outcome>,
    pub pen: Pen,
    /// Video mode: (computer sound, microphone) switches; None = a screenshot.
    pub video: Option<(bool, bool)>,
    tool: Option<Tool>,
    palette_open: bool,
    shapes: Vec<Shape>,
    cur: Option<Shape>,
    /// The text being typed: its index in `shapes`.
    editing: Option<usize>,
    size_tip_until: Option<Instant>,
    /// The size the tip shows (the pen's, or a step's being resized).
    size_tip_value: u32,
    last_click: Option<Instant>,
    /// The selection as a clip mask (shapes stay inside it), remade when the selection changes.
    mask: Option<(R, usize, Mask)>,
}

const DIM: u8 = 115;
const ACCENT: (u8, u8, u8) = (30, 136, 229);

impl Overlay {
    pub fn open(el: &ActiveEventLoop, shots: Vec<Shot>, windows: Vec<WinRect>, dest: String, pen: Pen, video: Option<(bool, bool)>) -> Result<Overlay, String> {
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
            // Wayland places windows itself: ask for full screen on the right monitor instead
            #[cfg(target_os = "linux")]
            if crate::capture_linux::wayland() {
                let mon = el.available_monitors().find(|m| m.position() == PhysicalPosition::new(s.x, s.y));
                attrs = attrs.with_fullscreen(Some(winit::window::Fullscreen::Borderless(mon)));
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
            pen, video, dests: Vec::new(), upload_to: None, dest_menu: false, tool: None, palette_open: false, shapes: Vec::new(), cur: None, editing: None, size_tip_until: None, size_tip_value: 0,
            last_click: None, mask: None,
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

    /// Selects the whole monitor that holds this screen point (the first one when none does).
    pub fn select_screen_at(&mut self, x: i32, y: i32) {
        let i = self.shots.iter().position(|s| x >= s.x && y >= s.y && x < s.x + s.w as i32 && y < s.y + s.h as i32).unwrap_or(0);
        self.active = i;
        self.mouse_win = i;
        self.sel = Some(self.screen(i));
        self.hover_win = None;
        self.redraw_all();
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
                (ElementState::Pressed, MouseButton::Right) => self.right_click(),
                _ => {}
            },
            WindowEvent::MouseWheel { delta, .. } => {
                let up = match delta {
                    MouseScrollDelta::LineDelta(_, y) => y > 0.0,
                    MouseScrollDelta::PixelDelta(p) => p.y > 0.0,
                };
                self.wheel(up);
            }
            WindowEvent::KeyboardInput { event, .. } if event.state == ElementState::Pressed => self.key(event),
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

    fn bars_visible(&self) -> bool {
        self.sel.is_some() && matches!(self.mode, Mode::Idle | Mode::Drawing)
    }

    fn layout(&self) -> Layout {
        let mut out = Layout { bars: vec![], btns: vec![] };
        let Some(s) = self.sel else { return out };
        if !self.bars_visible() {
            return out;
        }
        let k = self.k(self.active);
        let (bs, pad, gap) = (34.0 * k, 4.0 * k, 8.0 * k);
        let mon = self.screen(self.active);

        // the action bar under the selection (above it, or inside, when there is no room)
        let with_menu = self.dests.len() > 1;
        let actions: &[Btn] = if self.video.is_some() {
            &[Btn::Record, Btn::Sound, Btn::Mic, Btn::Close]
        } else if with_menu {
            &[Btn::Upload, Btn::UpMenu, Btn::Copy, Btn::Save, Btn::Print, Btn::Close]
        } else {
            &[Btn::Upload, Btn::Copy, Btn::Save, Btn::Print, Btn::Close]
        };
        let narrow = 18.0 * k;
        let bw = |b: &Btn| if *b == Btn::UpMenu { narrow } else { bs };
        let (aw, ah) = (actions.iter().map(bw).sum::<f32>() + 2.0 * pad, bs + 2.0 * pad);
        let mut ay = s.y + s.h + gap;
        if ay + ah > mon.h - gap {
            ay = s.y - gap - ah;
            if ay < gap {
                ay = s.y + s.h - ah - gap;
            }
        }
        let ax = (s.x + s.w - aw).clamp(gap, (mon.w - aw - gap).max(gap));
        let abar = R { x: ax, y: ay, w: aw, h: ah };
        if self.video.is_some() {
            // video: no drawing tools, just the action bar
            out.bars.push(R { x: 0.0, y: 0.0, w: 0.0, h: 0.0 });
            out.bars.push(abar);
            for (n, b) in actions.iter().enumerate() {
                out.btns.push((*b, R { x: abar.x + pad + n as f32 * bs, y: abar.y + pad, w: bs, h: bs }));
            }
            return out;
        }

        // the tools to the right of the selection (left, or inside, when there is no room), bottoms aligned
        let mut tools: Vec<Btn> = TOOLS.iter().map(|t| Btn::Tool(*t)).collect();
        tools.push(Btn::Color);
        tools.push(Btn::Undo);
        let (tw, th) = (bs + 2.0 * pad, tools.len() as f32 * bs + 2.0 * pad);
        let mut tx = s.x + s.w + gap;
        if tx + tw > mon.w - gap {
            tx = s.x - gap - tw;
            if tx < gap {
                tx = s.x + s.w - tw - gap;
            }
        }
        let ty = (s.y + s.h - th).min(mon.h - th - gap).max(gap);
        let mut tbar = R { x: tx, y: ty, w: tw, h: th };
        let overlap = tbar.x < abar.x + abar.w && abar.x < tbar.x + tbar.w && tbar.y < abar.y + abar.h && abar.y < tbar.y + tbar.h;
        if overlap {
            tbar.y = (abar.y - gap - th).max(gap);
        }
        out.bars.push(tbar);
        out.bars.push(abar);
        for (n, b) in tools.iter().enumerate() {
            out.btns.push((*b, R { x: tbar.x + pad, y: tbar.y + pad + n as f32 * bs, w: bs, h: bs }));
        }
        let mut x = abar.x + pad;
        for b in actions {
            out.btns.push((*b, R { x, y: abar.y + pad, w: bw(b), h: bs }));
            x += bw(b);
        }

        // where to upload: a list under the action bar (above it when there is no room)
        if self.dest_menu {
            let font = gfx::ui_font();
            let (ih, px) = (30.0 * k, 13.0 * k);
            let labels: Vec<String> = self.dests.iter().map(|d| f("Загрузить в {0}", &[d])).collect();
            let hint = t("Свои сервисы добавляются в настройках");
            let mw = labels.iter().chain(std::iter::once(&hint)).map(|l| font.width(l, px)).fold(0.0, f32::max) + 40.0 * k;
            let mh = (labels.len() as f32 + 1.0) * ih + 2.0 * pad;
            let mut my = abar.y + abar.h + 4.0 * k;
            if my + mh > mon.h - gap {
                my = abar.y - 4.0 * k - mh;
            }
            let mx = (abar.x).clamp(gap, (mon.w - mw - gap).max(gap));
            let menu = R { x: mx, y: my, w: mw, h: mh };
            out.bars.push(menu);
            for i in 0..labels.len() {
                out.btns.push((Btn::Dest(i), R { x: mx + pad, y: my + pad + i as f32 * ih, w: mw - 2.0 * pad, h: ih }));
            }
        }

        // the colours, in a row beside the colour button
        if self.palette_open {
            let cb = out.btns.iter().find(|(b, _)| *b == Btn::Color).map(|(_, r)| *r).unwrap_or(tbar);
            let sw = 26.0 * k;
            let n = self.pen.palette.len();
            let (pw, ph) = (n as f32 * sw + 2.0 * pad, sw + 2.0 * pad);
            let mut px = tbar.x - gap - pw;
            if px < gap {
                px = tbar.x + tbar.w + gap;
            }
            let pr = R { x: px, y: cb.y + (cb.h - ph) / 2.0, w: pw, h: ph };
            out.bars.push(pr);
            for i in 0..n {
                out.btns.push((Btn::Swatch(i), R { x: pr.x + pad + i as f32 * sw, y: pr.y + pad, w: sw, h: sw }));
            }
        }
        out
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
            Mode::Drawing => {
                if let Some(c) = self.cur.as_mut() {
                    match c {
                        Shape::Stroke { pts, .. } => {
                            if pts.last().map(|p| (p.0 - x).abs() + (p.1 - y).abs() >= 1.0).unwrap_or(true) {
                                pts.push((x, y));
                            }
                        }
                        Shape::Line { a, b, .. } => {
                            *b = (x, y);
                            if self.mods.shift_key() {
                                let (dx, dy) = (x - a.0, y - a.1);
                                let len = (dx * dx + dy * dy).sqrt();
                                let ang = (dy.atan2(dx) / std::f32::consts::FRAC_PI_4).round() * std::f32::consts::FRAC_PI_4;
                                *b = (a.0 + len * ang.cos(), a.1 + len * ang.sin());
                            }
                        }
                        Shape::Rect { a, b, .. } => {
                            *b = (x, y);
                            if self.mods.shift_key() {
                                let side = (x - a.0).abs().max((y - a.1).abs());
                                *b = (a.0 + side * (x - a.0).signum(), a.1 + side * (y - a.1).signum());
                            }
                        }
                        Shape::Hide { b, .. } => *b = (x, y),
                        _ => {}
                    }
                }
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
                self.hover_btn = if i == self.active { self.layout().btns.iter().find(|(_, r)| r.contains(x, y)).map(|(b, _)| *b) } else { None };
                let in_sel = i == self.active && self.sel.map(|s| s.contains(x, y)).unwrap_or(false);
                let cursor = if self.hover_btn.is_some() {
                    CursorIcon::Pointer
                } else if in_sel && self.tool == Some(Tool::Text) {
                    CursorIcon::Text
                } else if in_sel && self.tool.is_some() {
                    CursorIcon::Crosshair
                } else if self.tool.is_some() && self.sel.is_some() {
                    CursorIcon::Default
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
            let lay = self.layout();
            if let Some(b) = lay.btns.iter().find(|(_, r)| r.contains(x, y)).map(|(b, _)| *b) {
                self.press(b);
                return;
            }
            let on_bar = lay.bars.iter().any(|r| r.contains(x, y));
            if self.dest_menu {
                self.dest_menu = false;
                self.redraw_all();
            }
            if self.palette_open {
                self.palette_open = false;
                self.redraw_all();
            }
            if on_bar {
                return;
            }
        }
        self.down = (x, y);
        self.dragged = false;
        if let (Some(s), true) = (self.sel, i == self.active) {
            let grip = self.hit_grip(x, y);
            if let Some(tool) = self.tool {
                if s.contains(x, y) {
                    self.start_shape(tool, x, y);
                    return;
                }
            }
            if let Some(g) = grip {
                self.commit_text();
                self.sel_down = s;
                self.mode = Mode::Resizing(g);
                return;
            }
            self.commit_text();
            if self.tool.is_some() {
                return; // with a tool, clicks outside the selection do nothing (the drawing stays)
            }
            if s.contains(x, y) {
                self.sel_down = s;
                self.mode = Mode::Moving;
                return;
            }
        } else if self.sel.is_some() && self.tool.is_some() {
            return;
        }
        self.active = i;
        self.down_win = self.hover_win;
        self.hover_win = None;
        self.sel = None;
        self.shapes.clear();
        self.mode = Mode::Selecting;
        self.redraw_all();
    }

    fn mouse_up(&mut self, i: usize) {
        match self.mode {
            Mode::Selecting => {
                let tiny = self.sel.map(|s| s.w < 3.0 || s.h < 3.0).unwrap_or(true);
                if !self.dragged || tiny {
                    // a click: the window under it, or the whole monitor
                    self.sel = Some(self.down_win.unwrap_or(self.screen(i)));
                    self.active = i;
                }
            }
            Mode::Drawing => {
                if let Some(mut c) = self.cur.take() {
                    if !c.trivial() {
                        c.bake(&self.shots[self.active].image);
                        self.shapes.push(c);
                    }
                }
            }
            Mode::Moving if !self.dragged => {
                // a double click inside the selection copies it
                let now = Instant::now();
                if self.last_click.map(|t| now - t < Duration::from_millis(450)).unwrap_or(false) {
                    self.mode = Mode::Idle;
                    if self.video.is_some() {
                        self.record();
                    } else {
                        self.finish("copy");
                    }
                    return;
                }
                self.last_click = Some(now);
            }
            _ => {}
        }
        self.mode = Mode::Idle;
        self.redraw_all();
    }

    fn right_click(&mut self) {
        if self.mode == Mode::Drawing {
            self.cur = None;
            self.mode = Mode::Idle;
        } else if self.editing.is_some() {
            self.commit_text();
        } else if self.sel.is_some() {
            self.sel = None;
            self.shapes.clear();
            self.tool = None;
            self.palette_open = false;
            self.mode = Mode::Idle;
        } else {
            self.finish_cancel();
            return;
        }
        self.redraw_all();
    }

    fn wheel(&mut self, up: bool) {
        // over a numbered step that is already placed: that step gets bigger or smaller
        let k = self.k(self.active);
        let (mx, my) = self.mouse;
        if self.mouse_win == self.active {
            let hit = self.shapes.iter_mut().rev().find_map(|s| match s {
                Shape::Step { c, size, .. } if ((c.0 - mx).powi(2) + (c.1 - my).powi(2)).sqrt() <= shapes::step_r(*size) => Some(size),
                _ => None,
            });
            if let Some(size) = hit {
                let n = ((*size / k).round() as i32 + if up { 1 } else { -1 }).clamp(1, 20);
                *size = n as f32 * k;
                self.size_tip_value = n as u32;
                self.size_tip_until = Some(Instant::now() + Duration::from_millis(1200));
                self.redraw_all();
                return;
            }
        }
        let n = (self.pen.size as i32 + if up { 1 } else { -1 }).clamp(1, 20) as u32;
        self.size_tip_value = n;
        self.pen.size = n;
        let px = n as f32 * self.k(self.active);
        if let Some(Shape::Text { size, .. }) = self.editing.and_then(|e| self.shapes.get_mut(e)) {
            *size = px;
        }
        self.size_tip_until = Some(Instant::now() + Duration::from_millis(1200));
        self.redraw_all();
    }

    fn color(&self) -> Color {
        rgba(self.pen.color.0, self.pen.color.1, self.pen.color.2, 255)
    }

    fn start_shape(&mut self, tool: Tool, x: f32, y: f32) {
        self.commit_text();
        let (color, size) = (self.color(), self.pen.size as f32 * self.k(self.active));
        let p = (x, y);
        let shape = match tool {
            Tool::Pen | Tool::Marker => Shape::Stroke { pts: vec![p], color, size, marker: tool == Tool::Marker },
            Tool::Line | Tool::Arrow => Shape::Line { a: p, b: p, color, size, arrow: tool == Tool::Arrow },
            Tool::Rect | Tool::Ellipse => Shape::Rect { a: p, b: p, color, size, ellipse: tool == Tool::Ellipse },
            Tool::Pixelate | Tool::Blur => Shape::Hide { a: p, b: p, smooth: tool == Tool::Blur, patch: None },
            Tool::Step => {
                let n = self.shapes.iter().filter(|s| matches!(s, Shape::Step { .. })).count() as u32 + 1;
                self.shapes.push(Shape::Step { c: p, n, color, size });
                self.redraw_all();
                return;
            }
            Tool::Text => {
                let pos = (x, y - shapes::text_px(size) * 0.8);
                self.shapes.push(Shape::Text { pos, text: String::new(), color, size, editing: true });
                self.editing = Some(self.shapes.len() - 1);
                self.redraw_all();
                return;
            }
        };
        self.cur = Some(shape);
        self.mode = Mode::Drawing;
        self.redraw_all();
    }

    /// Ends typing: the text stays (or goes, when empty).
    fn commit_text(&mut self) {
        let Some(e) = self.editing.take() else { return };
        let mut empty = false;
        if let Some(Shape::Text { editing, text, .. }) = self.shapes.get_mut(e) {
            *editing = false;
            empty = text.trim().is_empty();
        }
        if empty {
            self.shapes.remove(e);
        }
        self.redraw_all();
    }

    fn undo(&mut self) {
        match self.editing.take() {
            Some(e) => {
                self.shapes.remove(e);
            }
            None => {
                self.shapes.pop();
            }
        }
        self.redraw_all();
    }

    /// Typing into the text being edited; true when the key was used.
    fn type_key(&mut self, ev: &KeyEvent) -> bool {
        let Some(e) = self.editing else { return false };
        let ctrl = self.mods.control_key() || self.mods.super_key();
        if ctrl {
            if matches!(ev.physical_key, PhysicalKey::Code(KeyCode::KeyV)) {
                if let Ok(clip) = arboard::Clipboard::new().and_then(|mut c| c.get_text()) {
                    if let Some(Shape::Text { text, .. }) = self.shapes.get_mut(e) {
                        text.push_str(&clip.replace("\r\n", "\n").replace('\r', "\n"));
                    }
                    self.redraw_all();
                }
                return true;
            }
            return false;
        }
        let shift = self.mods.shift_key();
        match ev.logical_key.as_ref() {
            Key::Named(NamedKey::Escape) => {
                self.commit_text();
                return true;
            }
            Key::Named(NamedKey::Enter) if !shift => {
                self.commit_text();
                return true;
            }
            _ => {}
        }
        let Some(Shape::Text { text, .. }) = self.shapes.get_mut(e) else { return false };
        match ev.logical_key.as_ref() {
            Key::Named(NamedKey::Enter) => text.push('\n'),
            Key::Named(NamedKey::Backspace) => {
                text.pop();
            }
            _ => match ev.text.as_ref() {
                Some(s) if s.chars().all(|c| !c.is_control()) => text.push_str(s),
                _ => return false,
            },
        }
        self.redraw_all();
        true
    }

    fn key(&mut self, ev: KeyEvent) {
        if self.type_key(&ev) {
            return;
        }
        let ctrl = self.mods.control_key() || self.mods.super_key();
        let code = match ev.physical_key {
            PhysicalKey::Code(c) => Some(c),
            _ => None,
        };
        if self.video.is_some() {
            match ev.logical_key.as_ref() {
                Key::Named(NamedKey::Escape) => self.finish_cancel(),
                Key::Named(NamedKey::Enter) => self.record(),
                _ if ctrl && code == Some(KeyCode::KeyA) => {
                    self.active = self.mouse_win;
                    self.sel = Some(self.screen(self.active));
                    self.redraw_all();
                }
                _ => {}
            }
            return;
        }
        // letters by their place on the keyboard, so they work in any layout
        if ctrl {
            match code {
                Some(KeyCode::KeyC) => return self.finish("copy"),
                Some(KeyCode::KeyS) => return self.finish("save"),
                Some(KeyCode::KeyD) => return self.finish("upload"),
                Some(KeyCode::KeyP) => return self.finish("print"),
                Some(KeyCode::KeyZ) => return self.undo(),
                Some(KeyCode::KeyA) => {
                    if self.mouse_win != self.active {
                        self.shapes.clear();
                    }
                    self.active = self.mouse_win;
                    self.sel = Some(self.screen(self.active));
                    self.redraw_all();
                    return;
                }
                _ => {}
            }
        } else if self.sel.is_some() && !self.mods.alt_key() {
            let tool = match code {
                Some(KeyCode::KeyP) => Some(Tool::Pen),
                Some(KeyCode::KeyL) => Some(Tool::Line),
                Some(KeyCode::KeyA) => Some(Tool::Arrow),
                Some(KeyCode::KeyR) => Some(Tool::Rect),
                Some(KeyCode::KeyE) => Some(Tool::Ellipse),
                Some(KeyCode::KeyM) => Some(Tool::Marker),
                Some(KeyCode::KeyT) => Some(Tool::Text),
                Some(KeyCode::KeyN) => Some(Tool::Step),
                Some(KeyCode::KeyB) => Some(Tool::Pixelate),
                Some(KeyCode::KeyU) => Some(Tool::Blur),
                _ => None,
            };
            if let Some(tl) = tool {
                return self.press(Btn::Tool(tl));
            }
        }
        match ev.logical_key.as_ref() {
            Key::Named(NamedKey::Escape) => self.finish_cancel(),
            Key::Named(NamedKey::Enter) => self.finish("copy"),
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
            Btn::Record => self.record(),
            Btn::Sound | Btn::Mic => {
                if let Some((sys, mic)) = self.video.as_mut() {
                    if b == Btn::Sound {
                        *sys = !*sys;
                    } else {
                        *mic = !*mic;
                    }
                }
                self.redraw_all();
            }
            Btn::Tool(tl) => {
                self.commit_text();
                self.tool = if self.tool == Some(tl) { None } else { Some(tl) };
                self.redraw_all();
            }
            Btn::Color => {
                self.palette_open = !self.palette_open;
                self.redraw_all();
            }
            Btn::Undo => self.undo(),
            Btn::Swatch(n) => {
                if let Some(c) = self.pen.palette.get(n).copied() {
                    self.pen.color = c;
                    let col = self.color();
                    if let Some(Shape::Text { color, .. }) = self.editing.and_then(|e| self.shapes.get_mut(e)) {
                        *color = col;
                    }
                }
                self.palette_open = false;
                self.redraw_all();
            }
            Btn::Upload => self.finish("upload"),
            Btn::UpMenu => {
                self.dest_menu = !self.dest_menu;
                self.redraw_all();
            }
            Btn::Dest(i) => {
                self.upload_to = self.dests.get(i).cloned();
                self.dest_menu = false;
                self.finish("upload");
            }
            Btn::Print => self.finish("print"),
            Btn::Copy => self.finish("copy"),
            Btn::Save => self.finish("save"),
            Btn::Close => self.finish_cancel(),
        }
    }

    fn finish(&mut self, action: &'static str) {
        self.commit_text();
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
        if !self.shapes.is_empty() {
            // the drawing on top, moved so the selection's corner is (0, 0)
            if let Some(mut pm) = Pixmap::new(w, h) {
                pm.data_mut().copy_from_slice(out.as_raw());
                for sh in &self.shapes {
                    sh.draw(&mut pm, &shot.image, (x as f32, y as f32), None);
                }
                for px in pm.data_mut().chunks_exact_mut(4) {
                    px[3] = 255;
                }
                out.as_mut().copy_from_slice(pm.data());
            }
        }
        self.outcome = Some(Outcome::Done(out, action));
        self.close();
    }

    /// Video mode: the selection in screen pixels goes to the recorder.
    fn record(&mut self) {
        let (Some(s), Some((sys, mic))) = (self.sel, self.video) else { return };
        let shot = &self.shots[self.active];
        let area = (shot.x + s.x.round() as i32, shot.y + s.y.round() as i32, s.w.round().max(2.0) as i32, s.h.round().max(2.0) as i32);
        let mon = (shot.x, shot.y, shot.w as i32, shot.h as i32);
        self.outcome = Some(Outcome::Record { area, mon, scale: shot.scale, sys, mic });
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
        let lay = if active { self.layout() } else { Layout { bars: vec![], btns: vec![] } };
        // the selection as a clip mask for the drawing (made again only when it changes)
        if let (true, Some(s)) = (active, sel) {
            let stale = !matches!(&self.mask, Some((r, n, _)) if *r == s && *n == i);
            if stale {
                let (w, h) = (self.shots[i].w, self.shots[i].h);
                if let (Some(mut m), Some(rect)) = (Mask::new(w, h), gfx::rect(s.x, s.y, s.w, s.h)) {
                    m.fill_path(&tiny_skia::PathBuilder::from_rect(rect), FillRule::Winding, false, Transform::identity());
                    self.mask = Some((s, i, m));
                }
            }
        }
        let tip_size = self.size_tip_until.map(|u| Instant::now() < u).unwrap_or(false);
        let hover_btn = self.hover_btn;
        let hover_win = if i == self.mouse_win && self.sel.is_none() && self.mode == Mode::Idle { self.hover_win } else { None };
        let (mx, my) = self.mouse;
        let show_loupe = i == self.mouse_win && (self.mode == Mode::Selecting || self.mode == Mode::Idle && self.sel.is_none() || matches!(self.mode, Mode::Resizing(_)));
        let shot = &self.shots[i];
        let win = &mut self.wins[i];
        win.frame.data_mut().copy_from_slice(win.dimmed.data());
        let fr = &mut win.frame;

        // the selection (or the window under the cursor) bright
        for r in [sel, hover_win].into_iter().flatten() {
            copy_rect(fr, &shot.image, r);
        }
        if sel.is_some() {
            let clip = self.mask.as_ref().filter(|(_, n, _)| *n == i).map(|(_, _, m)| m);
            for sh in self.shapes.iter().chain(self.cur.iter()) {
                sh.draw(fr, &shot.image, (0.0, 0.0), clip);
            }
        }
        if let Some(r) = hover_win {
            gfx::stroke_round(fr, r.x + 1.0, r.y + 1.0, r.w - 2.0, r.h - 2.0, 0.0, rgba(ACCENT.0, ACCENT.1, ACCENT.2, 255), (2.0 * k).max(2.0));
            label(fr, font, r.x, r.y, &format!("{} × {}", r.w as i32, r.h as i32), rgba(ACCENT.0, ACCENT.1, ACCENT.2, 225), k);
        }
        if let Some(s) = sel {
            // dashed frame: black under white
            gfx::stroke_round(fr, s.x - 0.5, s.y - 0.5, s.w + 1.0, s.h + 1.0, 0.0, rgba(0, 0, 0, 170), 1.0);
            dashed(fr, s, rgba(255, 255, 255, 255));
            if self.mode == Mode::Idle && self.tool.is_none() {
                for (gx, gy) in grips_of(s) {
                    let g = 7.0 * k;
                    gfx::fill_rect(fr, gx - g / 2.0, gy - g / 2.0, g, g, rgba(255, 255, 255, 255));
                    gfx::stroke_round(fr, gx - g / 2.0, gy - g / 2.0, g, g, 0.0, rgba(40, 40, 40, 200), 1.0);
                }
            }
            label(fr, font, s.x, s.y, &format!("{} × {}", s.w.round() as i32, s.h.round() as i32), rgba(20, 20, 20, 200), k);
        } else if i == self.mouse_win {
            let text = if self.video.is_some() { t("Выдели область для видео или щёлкни по окну · Esc — отмена") } else { t("Выдели область мышью или щёлкни по окну · Esc — отмена") };
            let px = 13.0 * k;
            let tw = font.width(&text, px) + 28.0 * k;
            let (hx, hy) = ((w as f32 - tw) / 2.0, 40.0 * k);
            gfx::fill_round(fr, hx, hy, tw, 44.0 * k, 10.0 * k, rgba(20, 20, 20, 215));
            font.draw(fr, &text, hx + 14.0 * k, hy + 27.0 * k, px, rgba(255, 255, 255, 255));
        }
        let pal = crate::theme::palette();
        for (n, b) in lay.bars.iter().enumerate() {
            if b.w <= 0.0 {
                continue;
            }
            let r = if n == 2 { 7.0 * k } else { 8.0 * k };
            gfx::fill_round(fr, b.x - 1.0, b.y + 2.0, b.w + 2.0, b.h + 2.0, r + 1.0, pal.shadow);
            gfx::fill_round(fr, b.x, b.y, b.w, b.h, r, pal.bar);
        }
        let ink = pal.ink;
        let pen_color = rgba(self.pen.color.0, self.pen.color.1, self.pen.color.2, 255);
        for (btn, r) in &lay.btns {
            let (cx, cy) = (r.x + r.w / 2.0, r.y + r.h / 2.0);
            let on = matches!(btn, Btn::Tool(tl) if Some(*tl) == self.tool) || (*btn == Btn::Color && self.palette_open);
            if on {
                gfx::fill_round(fr, r.x + 2.0 * k, r.y + 2.0 * k, r.w - 4.0 * k, r.h - 4.0 * k, 6.0 * k, rgba(ACCENT.0, ACCENT.1, ACCENT.2, 255));
            } else if Some(*btn) == hover_btn && !matches!(btn, Btn::Swatch(_)) {
                gfx::fill_round(fr, r.x + 2.0 * k, r.y + 2.0 * k, r.w - 4.0 * k, r.h - 4.0 * k, 6.0 * k, pal.hover);
            }
            let ink = if on { rgba(255, 255, 255, 255) } else { ink };
            match btn {
                Btn::Tool(tl) => shapes::draw_tool_icon(fr, *tl, cx, cy, ink, k),
                Btn::Color => {
                    gfx::circle(fr, cx, cy, 9.0 * k, rgba(255, 255, 255, 255));
                    gfx::circle(fr, cx, cy, 8.0 * k, pen_color);
                    if let Some(p) = tiny_skia::PathBuilder::from_circle(cx, cy, 9.0 * k) {
                        fr.stroke_path(&p, &gfx::paint(rgba(0, 0, 0, 90)), &tiny_skia::Stroke { width: 1.0, ..Default::default() }, Transform::identity(), None);
                    }
                }
                Btn::Undo => gfx::icon(fr, "undo", cx, cy, ink),
                Btn::Swatch(n) => {
                    let (cr, cg, cb) = self.pen.palette[*n];
                    let rad = if Some(*btn) == hover_btn { 10.0 * k } else { 9.0 * k };
                    gfx::circle(fr, cx, cy, rad, rgba(cr, cg, cb, 255));
                    if let Some(p) = tiny_skia::PathBuilder::from_circle(cx, cy, rad) {
                        fr.stroke_path(&p, &gfx::paint(rgba(0, 0, 0, 70)), &tiny_skia::Stroke { width: 1.0, ..Default::default() }, Transform::identity(), None);
                    }
                    if (cr, cg, cb) == self.pen.color {
                        let dot = if cr as u32 + cg as u32 + cb as u32 > 600 { rgba(40, 40, 40, 255) } else { rgba(255, 255, 255, 255) };
                        gfx::circle(fr, cx, cy, 3.0 * k, dot);
                    }
                }
                Btn::Upload => gfx::icon(fr, "upload", cx, cy, ink),
                Btn::Copy => gfx::icon(fr, "copy", cx, cy, ink),
                Btn::Save => gfx::icon(fr, "save", cx, cy, ink),
                Btn::Print => gfx::icon(fr, "print", cx, cy, ink),
                Btn::UpMenu => {
                    let mut pb = tiny_skia::PathBuilder::new();
                    pb.move_to(cx - 4.0 * k, cy - 2.0 * k);
                    pb.line_to(cx, cy + 2.5 * k);
                    pb.line_to(cx + 4.0 * k, cy - 2.0 * k);
                    gfx::stroke_path(fr, pb, ink, 1.6 * k);
                }
                Btn::Dest(i) => {
                    let px = 13.0 * k;
                    let label = f("Загрузить в {0}", &[&self.dests[*i]]);
                    let ink = if self.dests[*i] == self.dest { rgba(ACCENT.0, ACCENT.1, ACCENT.2, 255) } else { pal.ink };
                    font.draw(fr, &label, r.x + 10.0 * k, cy + px * 0.36, px, ink);
                }
                Btn::Close => gfx::icon(fr, "close", cx, cy, ink),
                Btn::Record => {
                    gfx::circle(fr, cx, cy, 8.0 * k, rgba(229, 57, 53, 255));
                    gfx::circle(fr, cx, cy, 3.0 * k, rgba(255, 255, 255, 230));
                }
                Btn::Sound | Btn::Mic => {
                    let (sys, mic) = self.video.unwrap_or((false, false));
                    let on = if *btn == Btn::Sound { sys } else { mic };
                    let c = if on { ink } else { pal.ink_off };
                    gfx::icon(fr, if *btn == Btn::Sound { "speaker" } else { "mic" }, cx, cy, c);
                    if !on {
                        gfx::line(fr, cx - 9.0, cy + 9.0, cx + 9.0, cy - 9.0, rgba(229, 57, 53, 255), 2.0);
                    }
                }
            }
        }
        // the hint under the list of places to upload to
        if let Some((_, last)) = lay.btns.iter().filter(|(b, _)| matches!(b, Btn::Dest(_))).last() {
            let px = 12.0 * k;
            font.draw(fr, &t("Свои сервисы добавляются в настройках"), last.x + 10.0 * k, last.y + last.h + 19.0 * k, px, pal.hint);
        }
        // the tip of the button under the cursor: beside a tool, under an action
        if let Some((btn, r)) = lay.btns.iter().find(|(b, _)| Some(*b) == hover_btn && !(self.dest_menu && *b == Btn::UpMenu)) {
            let tip = match btn {
                Btn::Tool(tl) => t(tl.tip()),
                Btn::Color => t("Цвет"),
                Btn::Undo => t("Отменить (Ctrl+Z)"),
                Btn::Swatch(_) => String::new(),
                Btn::Upload => f("Загрузить в {0} (Ctrl+D)", &[&self.dest]),
                Btn::Copy => t("Копировать (Ctrl+C)"),
                Btn::Save => t("Сохранить (Ctrl+S)"),
                Btn::Print => t("Печать (Ctrl+P)"),
                Btn::UpMenu => t("Выбрать, куда загрузить"),
                Btn::Dest(_) => String::new(),
                Btn::Close => t("Закрыть (Esc)"),
                Btn::Record => t("Начать запись (Enter)"),
                Btn::Sound => t(if self.video.map(|v| v.0).unwrap_or(false) { "Звук компьютера: вкл." } else { "Звук компьютера: выкл." }),
                Btn::Mic => t(if self.video.map(|v| v.1).unwrap_or(false) { "Микрофон: вкл." } else { "Микрофон: выкл." }),
            };
            if !tip.is_empty() {
                let px = 12.0 * k;
                let (tw, th) = (font.width(&tip, px) + 14.0 * k, 24.0 * k);
                let vertical = matches!(btn, Btn::Tool(_) | Btn::Color | Btn::Undo);
                let (tx, ty) = if vertical {
                    let bar = lay.bars[0];
                    let mut tx = bar.x - 6.0 * k - tw;
                    if tx < 4.0 {
                        tx = bar.x + bar.w + 6.0 * k;
                    }
                    (tx, r.y + (r.h - th) / 2.0)
                } else {
                    let bar = lay.bars[1];
                    let mut ty = bar.y + bar.h + 6.0 * k;
                    if ty + th > h as f32 {
                        ty = bar.y - th - 6.0 * k;
                    }
                    ((r.x + r.w / 2.0 - tw / 2.0).clamp(4.0, w as f32 - tw - 4.0), ty)
                };
                gfx::fill_round(fr, tx, ty, tw, th, 5.0 * k, pal.tip_bg);
                font.draw(fr, &tip, tx + 7.0 * k, ty + 16.5 * k, px, pal.tip_fg);
            }
        }
        if tip_size && active && i == self.mouse_win {
            let text = f("Размер {0}", &[&self.size_tip_value.to_string()]);
            let px = 13.0 * k;
            let tw = font.width(&text, px) + 14.0 * k;
            let (tx, ty) = ((mx + 16.0 * k).min(w as f32 - tw - 4.0), (my + 16.0 * k).min(h as f32 - 30.0 * k));
            gfx::fill_round(fr, tx, ty, tw, 26.0 * k, 5.0 * k, pal.tip_bg);
            font.draw(fr, &text, tx + 7.0 * k, ty + 18.0 * k, px, pal.tip_fg);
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
