//! Small notices in the bottom-right corner: "uploading…", "link copied", "saved", errors.
//! A click runs the notice's action (open the link or the file); they hide by themselves.

use std::num::NonZeroU32;
use std::rc::Rc;
use std::time::{Duration, Instant};

use tiny_skia::{Pixmap, PixmapPaint, Transform};
use winit::dpi::{PhysicalPosition, PhysicalSize};
use winit::event::{ElementState, MouseButton, WindowEvent};
use winit::event_loop::ActiveEventLoop;
use winit::window::{CursorIcon, Window, WindowId, WindowLevel};

use crate::gfx::{self, rgba};

#[derive(Clone)]
pub enum Click {
    Open(String),
    /// Copies the text (a link).
    Copy(String),
    /// Shows the file in its folder.
    Reveal(String),
    /// Tells the app (e.g. "update-install").
    Command(String),
    None,
}

pub struct Toast {
    window: Rc<Window>,
    surface: softbuffer::Surface<Rc<Window>, Rc<Window>>,
    title: String,
    text: String,
    thumb: Option<Pixmap>,
    error: bool,
    busy: bool,
    pub click: Click,
    /// Small buttons on the right (icon name, what it does), e.g. copy the link, show in folder.
    pub buttons: Vec<(&'static str, Click)>,
    pub until: Instant,
    k: f32,
    mouse: (f32, f32),
    pub closed: bool,
    pub id: u64,
}

const W: f32 = 400.0;
const H: f32 = 88.0;

impl Toast {
    pub fn open(el: &ActiveEventLoop, slot: usize, title: &str, text: &str, thumb: Option<&image::RgbaImage>, busy: bool, id: u64) -> Option<Toast> {
        let mon = el.primary_monitor().or_else(|| el.available_monitors().next())?;
        let k = mon.scale_factor() as f32;
        let (w, h) = ((W * k) as u32, (H * k) as u32);
        let gap = (12.0 * k) as i32;
        let taskbar = (48.0 * k) as i32;
        let x = mon.position().x + mon.size().width as i32 - w as i32 - gap;
        let y = mon.position().y + mon.size().height as i32 - taskbar - (slot as i32 + 1) * (h as i32 + gap);
        let mut attrs = Window::default_attributes()
            .with_title("Kadr")
            .with_decorations(false)
            .with_resizable(false)
            .with_window_level(WindowLevel::AlwaysOnTop)
            .with_position(PhysicalPosition::new(x, y))
            .with_inner_size(PhysicalSize::new(w, h))
            .with_active(false);
        #[cfg(windows)]
        {
            use winit::platform::windows::WindowAttributesExtWindows;
            attrs = attrs.with_skip_taskbar(true);
        }
        let window = Rc::new(el.create_window(attrs).ok()?);
        window.set_cursor(CursorIcon::Pointer);
        let context = softbuffer::Context::new(window.clone()).ok()?;
        let surface = softbuffer::Surface::new(&context, window.clone()).ok()?;
        let thumb = thumb.and_then(|img| fit(img, (88.0 * k) as u32, (64.0 * k) as u32));
        let t = Toast {
            window, surface, title: title.into(), text: text.into(), thumb, error: false, busy,
            click: Click::None, buttons: Vec::new(), until: Instant::now() + Duration::from_secs(if busy { 3600 } else { 6 }), k, mouse: (0.0, 0.0), closed: false, id,
        };
        t.window.request_redraw();
        Some(t)
    }

    pub fn done(&mut self, title: &str, text: &str, click: Click, error: bool, seconds: u64) {
        self.title = title.into();
        self.text = text.into();
        self.click = click;
        self.error = error;
        self.busy = false;
        self.until = Instant::now() + Duration::from_secs(seconds);
        self.window.request_redraw();
    }

    pub fn id(&self) -> WindowId {
        self.window.id()
    }

    pub fn close(&mut self) {
        self.closed = true;
        self.window.set_visible(false);
    }

    /// Returns the command of a Click::Command notice that was clicked.
    pub fn event(&mut self, ev: WindowEvent) -> Option<String> {
        let mut cmd = None;
        match ev {
            WindowEvent::RedrawRequested => self.paint(),
            WindowEvent::CursorMoved { position, .. } => {
                self.mouse = (position.x as f32, position.y as f32);
                if !self.buttons.is_empty() {
                    self.window.request_redraw(); // the button under the mouse lights up
                }
                // keep it while the mouse is over it
                self.until = self.until.max(Instant::now() + Duration::from_millis(1500));
            }
            WindowEvent::MouseInput { state: ElementState::Released, button, .. } => {
                let close_hit = self.mouse.0 > (W - 30.0) * self.k && self.mouse.1 < 30.0 * self.k;
                if button == MouseButton::Left && !close_hit {
                    let hit = self.button_rects().into_iter().position(|(x, y, w, h)| self.mouse.0 >= x && self.mouse.0 < x + w && self.mouse.1 >= y && self.mouse.1 < y + h);
                    let click = match hit {
                        Some(i) => self.buttons[i].1.clone(),
                        None => self.click.clone(),
                    };
                    match click {
                        Click::Open(target) => {
                            let _ = opener::open(&target);
                        }
                        Click::Copy(text) => {
                            if let Ok(mut c) = arboard::Clipboard::new() {
                                let _ = c.set_text(text);
                            }
                        }
                        Click::Reveal(path) => reveal(&path),
                        Click::Command(c) => cmd = Some(c),
                        Click::None => {}
                    }
                }
                if !self.busy || close_hit {
                    self.close();
                }
            }
            _ => {}
        }
        cmd
    }

    /// Where the buttons are: bottom right, side by side.
    fn button_rects(&self) -> Vec<(f32, f32, f32, f32)> {
        let k = self.k;
        let bs = 30.0 * k;
        let n = self.buttons.len() as f32;
        (0..self.buttons.len()).map(|i| ((W - 8.0) * k - (n - i as f32) * bs, (H - 8.0) * k - bs, bs, bs)).collect()
    }

    fn paint(&mut self) {
        let k = self.k;
        let (w, h) = ((W * k) as u32, (H * k) as u32);
        let Some(mut pm) = Pixmap::new(w, h) else { return };
        let dark = false;
        let (bg, fg) = if dark { (rgba(43, 43, 46, 255), rgba(240, 240, 240, 255)) } else { (rgba(255, 255, 255, 255), rgba(28, 28, 30, 255)) };
        let sub = if self.busy { rgba(110, 110, 110, 255) } else if self.error { rgba(229, 57, 53, 255) } else { rgba(25, 103, 210, 255) };
        gfx::fill_rect(&mut pm, 0.0, 0.0, w as f32, h as f32, bg);
        gfx::stroke_round(&mut pm, 0.5, 0.5, w as f32 - 1.0, h as f32 - 1.0, 0.0, rgba(215, 215, 220, 255), 1.0);
        let mut x = 12.0 * k;
        if let Some(t) = &self.thumb {
            let ty = (h as f32 - t.height() as f32) / 2.0;
            pm.draw_pixmap(x as i32, ty as i32, t.as_ref(), &PixmapPaint::default(), Transform::identity(), None);
            x += 88.0 * k + 12.0 * k;
        }
        let font = gfx::ui_font();
        let right = w as f32 - 34.0 * k;
        let title = font.elide(&self.title, 14.0 * k, right - x);
        font.draw(&mut pm, &title, x, 32.0 * k, 14.0 * k, fg);
        // two lines of text at most
        let px = 12.5 * k;
        let max = w as f32 - 12.0 * k - x - self.buttons.len() as f32 * 30.0 * k;
        let mut lines: Vec<String> = Vec::new();
        let mut cur = String::new();
        for word in self.text.split(' ') {
            let try_ = if cur.is_empty() { word.to_string() } else { format!("{cur} {word}") };
            if font.width(&try_, px) > max && !cur.is_empty() {
                lines.push(cur);
                cur = word.to_string();
            } else {
                cur = try_;
            }
        }
        lines.push(cur);
        for (n, l) in lines.iter().take(2).enumerate() {
            let l = if n == 1 && lines.len() > 2 { font.elide(&format!("{l} …"), px, max) } else { font.elide(l, px, max) };
            font.draw(&mut pm, &l, x, 56.0 * k + n as f32 * 17.0 * k, px, sub);
        }
        gfx::icon(&mut pm, "close", w as f32 - 17.0 * k, 17.0 * k, rgba(120, 120, 120, 255));
        for (i, (x, y, bw, bh)) in self.button_rects().into_iter().enumerate() {
            let over = self.mouse.0 >= x && self.mouse.0 < x + bw && self.mouse.1 >= y && self.mouse.1 < y + bh;
            if over {
                gfx::fill_round(&mut pm, x + 2.0 * k, y + 2.0 * k, bw - 4.0 * k, bh - 4.0 * k, 5.0 * k, rgba(232, 236, 242, 255));
            }
            gfx::icon(&mut pm, self.buttons[i].0, x + bw / 2.0, y + bh / 2.0, rgba(60, 60, 66, 255));
        }
        if self.busy {
            gfx::fill_rect(&mut pm, 0.0, h as f32 - 3.0 * k, w as f32 / 3.0, 3.0 * k, rgba(61, 90, 254, 255));
        }
        let (Some(nw), Some(nh)) = (NonZeroU32::new(w), NonZeroU32::new(h)) else { return };
        if self.surface.resize(nw, nh).is_ok() {
            if let Ok(mut buf) = self.surface.buffer_mut() {
                gfx::present(&pm, &mut buf);
                let _ = buf.present();
            }
        }
    }
}

/// A small copy of the picture for the notice.
fn fit(img: &image::RgbaImage, mw: u32, mh: u32) -> Option<Pixmap> {
    let k = (mw as f32 / img.width() as f32).min(mh as f32 / img.height() as f32).min(1.0);
    let (w, h) = (((img.width() as f32 * k) as u32).max(1), ((img.height() as f32 * k) as u32).max(1));
    let small = image::imageops::thumbnail(img, w, h);
    let mut pm = Pixmap::new(w, h)?;
    pm.data_mut().copy_from_slice(small.as_raw());
    Some(pm)
}

/// Opens the file's folder with the file selected (Explorer, Finder; on Linux the folder).
pub fn reveal(path: &str) {
    if cfg!(windows) {
        let _ = std::process::Command::new("explorer").arg(format!("/select,{path}")).spawn();
    } else if cfg!(target_os = "macos") {
        let _ = std::process::Command::new("open").args(["-R", path]).spawn();
    } else if let Some(dir) = std::path::Path::new(path).parent() {
        let _ = opener::open(dir);
    }
}

/// Adds buttons to a notice that is already open.
pub fn set_buttons(toasts: &mut [Toast], id: u64, buttons: Vec<(&'static str, Click)>) {
    if let Some(t) = toasts.iter_mut().find(|t| t.id == id) {
        t.buttons = buttons;
        t.window.request_redraw();
    }
}
