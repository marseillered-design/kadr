//! While a video records: a thin red frame around the area (clicks go through it) and a small panel with the
//! time, pause, stop-and-save and stop-and-delete. Both are kept out of the video itself.

use std::num::NonZeroU32;
use std::rc::Rc;
use std::time::Duration;

use winit::dpi::{PhysicalPosition, PhysicalSize};
use winit::event::{ElementState, MouseButton, WindowEvent};
use winit::event_loop::ActiveEventLoop;
use winit::window::{CursorIcon, Window, WindowId, WindowLevel};

use crate::gfx::{self, rgba};
use crate::i18n::{f, t};

pub enum Action {
    Pause,
    Stop,
    Discard,
}

struct Win {
    window: Rc<Window>,
    surface: softbuffer::Surface<Rc<Window>, Rc<Window>>,
}

impl Win {
    fn open(el: &ActiveEventLoop, x: i32, y: i32, w: u32, h: u32) -> Option<Win> {
        let mut attrs = Window::default_attributes()
            .with_title("Kadr")
            .with_decorations(false)
            .with_resizable(false)
            .with_window_level(WindowLevel::AlwaysOnTop)
            .with_position(PhysicalPosition::new(x, y))
            .with_inner_size(PhysicalSize::new(w.max(1), h.max(1)))
            .with_active(false);
        #[cfg(windows)]
        {
            use winit::platform::windows::WindowAttributesExtWindows;
            attrs = attrs.with_skip_taskbar(true);
        }
        let window = Rc::new(el.create_window(attrs).ok()?);
        hide_from_capture(&window);
        let context = softbuffer::Context::new(window.clone()).ok()?;
        let surface = softbuffer::Surface::new(&context, window.clone()).ok()?;
        window.request_redraw();
        Some(Win { window, surface })
    }

    fn show(&mut self, pm: &tiny_skia::Pixmap) {
        let (Some(w), Some(h)) = (NonZeroU32::new(pm.width()), NonZeroU32::new(pm.height())) else { return };
        if self.surface.resize(w, h).is_ok() {
            if let Ok(mut buf) = self.surface.buffer_mut() {
                gfx::present(pm, &mut buf);
                let _ = buf.present();
            }
        }
    }
}

/// Windows 10 2004+: the window is not in screenshots or videos (not even Kadr's own).
fn hide_from_capture(_w: &Window) {
    #[cfg(windows)]
    {
        use winit::raw_window_handle::{HasWindowHandle, RawWindowHandle};
        if let Ok(h) = _w.window_handle() {
            if let RawWindowHandle::Win32(h) = h.as_raw() {
                crate::video_win::hide_from_capture(h.hwnd.get());
            }
        }
    }
}

pub struct RecUi {
    strips: Vec<Win>,
    panel: Win,
    k: f32,
    size: (u32, u32),
    mouse: (f32, f32),
    hover: Option<usize>,
    pub elapsed: Duration,
    pub paused: bool,
    stop_key: String,
    /// The recorder can pause (Windows, Linux); macOS' screencapture cannot, so there is no pause button.
    can_pause: bool,
}

const BORDER: f32 = 3.0;

impl RecUi {
    /// area = screen pixels (x, y, w, h); stop_key = the video hotkey's text, shown on the stop button's tip.
    pub fn open(el: &ActiveEventLoop, area: (i32, i32, i32, i32), stop_key: String, can_pause: bool) -> Option<RecUi> {
        let (x, y, w, h) = area;
        let mon = el
            .available_monitors()
            .find(|m| {
                let (p, s) = (m.position(), m.size());
                x >= p.x && y >= p.y && x < p.x + s.width as i32 && y < p.y + s.height as i32
            })
            .or_else(|| el.primary_monitor())?;
        let k = mon.scale_factor() as f32;
        let b = (BORDER * k).round().max(2.0) as i32;
        // no outline around the area: it would be on the screen people watch while it records (meetings);
        // the tray icon shows the recording instead
        let mut strips = Vec::new();
        let show_frame = false;
        if show_frame {
            for (sx, sy, sw, sh) in [(x - b, y - b, w + 2 * b, b), (x - b, y + h, w + 2 * b, b), (x - b, y, b, h), (x + w, y, b, h)] {
                if let Some(s) = Win::open(el, sx, sy, sw as u32, sh as u32) {
                    s.window.set_cursor_hittest(false).ok();
                    strips.push(s);
                }
            }
        }
        // the panel under the area, right-aligned; above it, or inside its corner, when the monitor has no room
        let (pw, ph) = ((210.0 * k) as i32, (40.0 * k) as i32);
        let gap = (8.0 * k) as i32;
        let (mx, my, mw, mh) = (mon.position().x, mon.position().y, mon.size().width as i32, mon.size().height as i32);
        let px = (x + w - pw).clamp(mx + gap, mx + mw - pw - gap);
        let py = if y + h + gap + ph <= my + mh - (48.0 * k) as i32 {
            y + h + gap
        } else if y - gap - ph >= my {
            y - gap - ph
        } else {
            (y + h).min(my + mh) - ph - 3 * gap
        };
        let panel = Win::open(el, px, py, pw as u32, ph as u32)?;
        panel.window.set_cursor(CursorIcon::Move);
        Some(RecUi { strips, panel, k, size: (pw as u32, ph as u32), mouse: (-1.0, -1.0), hover: None, elapsed: Duration::ZERO, paused: false, stop_key, can_pause })
    }

    pub fn owns(&self, id: WindowId) -> bool {
        self.panel.window.id() == id || self.strips.iter().any(|s| s.window.id() == id)
    }

    /// New time / pause state: repaint.
    pub fn update(&mut self, elapsed: Duration, paused: bool) {
        let recolor = paused != self.paused;
        self.elapsed = elapsed;
        self.paused = paused;
        self.panel.window.request_redraw();
        if recolor {
            for s in &self.strips {
                s.window.request_redraw();
            }
        }
    }

    pub fn close(&mut self) {
        for s in &self.strips {
            s.window.set_visible(false);
        }
        self.panel.window.set_visible(false);
    }

    /// The buttons: pause/continue, stop and save, stop and delete.
    /// The buttons: pause/continue, stop and save, stop and delete (index 0 is off-panel when pausing can't be done).
    fn buttons(&self) -> [(f32, f32, f32, f32); 3] {
        let k = self.k;
        let (w, h) = (self.size.0 as f32, self.size.1 as f32);
        let bs = 30.0 * k;
        let y = (h - bs) / 2.0;
        let right = w - 5.0 * k;
        let pause = if self.can_pause { (right - 3.0 * bs, y, bs, bs) } else { (-100.0, -100.0, 0.0, 0.0) };
        [pause, (right - 2.0 * bs, y, bs, bs), (right - bs, y, bs, bs)]
    }

    pub fn event(&mut self, id: WindowId, ev: WindowEvent) -> Option<Action> {
        if let Ok(path) = std::env::var("KADR_RECLOG") {
            if !matches!(ev, WindowEvent::RedrawRequested) {
                let line = format!("{} panel={} {:?} hover={:?}
", chrono::Local::now().format("%H:%M:%S%.3f"), id == self.panel.window.id(), ev, self.hover);
                let _ = std::fs::OpenOptions::new().create(true).append(true).open(path).and_then(|mut f| std::io::Write::write_all(&mut f, line.as_bytes()));
            }
        }
        if let Some(s) = self.strips.iter_mut().find(|s| s.window.id() == id) {
            if let WindowEvent::RedrawRequested = ev {
                let size = s.window.inner_size();
                if let Some(mut pm) = tiny_skia::Pixmap::new(size.width.max(1), size.height.max(1)) {
                    pm.fill(if self.paused { rgba(251, 140, 0, 255) } else { rgba(229, 57, 53, 255) });
                    s.show(&pm);
                }
            }
            return None;
        }
        match ev {
            WindowEvent::RedrawRequested => self.paint(),
            WindowEvent::CursorMoved { position, .. } => {
                self.mouse = (position.x as f32, position.y as f32);
                let hover = self.buttons().iter().position(|(x, y, w, h)| self.mouse.0 >= *x && self.mouse.0 < x + w && self.mouse.1 >= *y && self.mouse.1 < y + h);
                if hover != self.hover {
                    self.hover = hover;
                    self.panel.window.set_cursor(if hover.is_some() { CursorIcon::Pointer } else { CursorIcon::Move });
                    let tip = match hover {
                        Some(0) => if self.paused { t("Продолжить") } else { t("Пауза") },
                        Some(1) if !self.stop_key.is_empty() => f("Остановить и сохранить ({0})", &[&self.stop_key]),
                        Some(1) => t("Остановить и сохранить"),
                        Some(2) => t("Остановить и удалить"),
                        _ => String::new(),
                    };
                    self.panel.window.set_title(&tip);
                    self.panel.window.request_redraw();
                }
            }
            WindowEvent::CursorLeft { .. } => {
                self.hover = None;
                self.panel.window.request_redraw();
            }
            WindowEvent::MouseInput { state: ElementState::Pressed, button: MouseButton::Left, .. } => {
                if self.hover.is_none() {
                    let _ = self.panel.window.drag_window(); // move the panel out of the way
                }
            }
            WindowEvent::MouseInput { state: ElementState::Released, button: MouseButton::Left, .. } => {
                return match self.hover {
                    Some(0) => Some(Action::Pause),
                    Some(1) => Some(Action::Stop),
                    Some(2) => Some(Action::Discard),
                    _ => None,
                };
            }
            _ => {}
        }
        None
    }

    fn paint(&mut self) {
        let k = self.k;
        let (w, h) = self.size;
        let Some(mut pm) = tiny_skia::Pixmap::new(w, h) else { return };
        pm.fill(rgba(32, 32, 34, 255));
        gfx::stroke_round(&mut pm, 0.5, 0.5, w as f32 - 1.0, h as f32 - 1.0, 0.0, rgba(70, 70, 74, 255), 1.0);
        let cy = h as f32 / 2.0;
        let dot = if self.paused { rgba(251, 140, 0, 255) } else { rgba(229, 57, 53, 255) };
        gfx::circle(&mut pm, 16.0 * k, cy, 6.0 * k, dot);
        let s = self.elapsed.as_secs();
        let time = if s >= 3600 { format!("{}:{:02}:{:02}", s / 3600, s / 60 % 60, s % 60) } else { format!("{}:{:02}", s / 60, s % 60) };
        let px = 15.0 * k;
        let ink = if self.paused { rgba(251, 180, 80, 255) } else { rgba(255, 255, 255, 255) };
        gfx::ui_font().draw(&mut pm, &time, 30.0 * k, cy + px * 0.36, px, ink);
        for (i, (x, y, bw, bh)) in self.buttons().iter().enumerate() {
            if *bw <= 0.0 {
                continue;
            }
            if self.hover == Some(i) {
                gfx::fill_round(&mut pm, x + 2.0 * k, y + 2.0 * k, bw - 4.0 * k, bh - 4.0 * k, 5.0 * k, rgba(62, 62, 66, 255));
            }
            let (cx, cy) = (x + bw / 2.0, y + bh / 2.0);
            let white = rgba(235, 235, 238, 255);
            match i {
                0 if self.paused => {
                    // continue: a triangle
                    let mut pb = tiny_skia::PathBuilder::new();
                    pb.move_to(cx - 4.0 * k, cy - 6.0 * k);
                    pb.line_to(cx + 6.0 * k, cy);
                    pb.line_to(cx - 4.0 * k, cy + 6.0 * k);
                    pb.close();
                    if let Some(p) = pb.finish() {
                        pm.fill_path(&p, &gfx::paint(white), tiny_skia::FillRule::Winding, tiny_skia::Transform::identity(), None);
                    }
                }
                0 => {
                    gfx::fill_rect(&mut pm, cx - 5.0 * k, cy - 6.0 * k, 3.5 * k, 12.0 * k, white);
                    gfx::fill_rect(&mut pm, cx + 1.5 * k, cy - 6.0 * k, 3.5 * k, 12.0 * k, white);
                }
                1 => gfx::fill_round(&mut pm, cx - 6.0 * k, cy - 6.0 * k, 12.0 * k, 12.0 * k, 2.0 * k, rgba(229, 57, 53, 255)),
                _ => {
                    // delete: a bin
                    gfx::stroke_round(&mut pm, cx - 5.0 * k, cy - 4.0 * k, 10.0 * k, 11.0 * k, 1.5 * k, white, 1.6 * k);
                    gfx::line(&mut pm, cx - 7.0 * k, cy - 6.0 * k, cx + 7.0 * k, cy - 6.0 * k, white, 1.6 * k);
                    gfx::line(&mut pm, cx - 2.0 * k, cy - 8.0 * k, cx + 2.0 * k, cy - 8.0 * k, white, 1.6 * k);
                }
            }
        }
        self.panel.show(&pm);
    }
}
