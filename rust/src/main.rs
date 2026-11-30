//! Kadr in Rust: one program for Windows, macOS and Linux. Lives in the tray; the hotkey (Shift+PageUp, or the
//! one in settings.json) freezes the screens, you pick an area, then copy, save or upload it.
#![cfg_attr(all(not(debug_assertions), windows), windows_subsystem = "windows")]

mod capture;
#[cfg(windows)]
mod capture_win;
mod gfx;
mod i18n;
mod instance;
mod overlay;
mod settings;
mod shapes;
mod toast;
mod upload;

use std::time::Instant;

use global_hotkey::hotkey::{Code, HotKey, Modifiers};
use global_hotkey::{GlobalHotKeyEvent, GlobalHotKeyManager, HotKeyState};
use tray_icon::menu::{Menu, MenuEvent, MenuId, MenuItem, PredefinedMenuItem};
use tray_icon::{MouseButton as TrayButton, MouseButtonState, TrayIcon, TrayIconBuilder, TrayIconEvent};
use winit::application::ApplicationHandler;
use winit::event::{StartCause, WindowEvent};
use winit::event_loop::{ActiveEventLoop, ControlFlow, EventLoop, EventLoopProxy};
use winit::window::WindowId;

use i18n::{f, t};
use overlay::{Outcome, Overlay, Pen};
use settings::Settings;
use toast::{Click, Toast};

#[derive(Debug)]
enum UserEvent {
    Hotkey,
    TrayClick,
    Menu(MenuId),
    /// A second launch asked the running copy for something ("capture").
    Remote(String),
    Uploaded { toast: u64, dest: String, result: Result<(String, Option<String>), String> },
}

struct App {
    s: Settings,
    proxy: EventLoopProxy<UserEvent>,
    tray: Option<TrayIcon>,
    menu_shot: Option<MenuId>,
    menu_settings: Option<MenuId>,
    menu_quit: Option<MenuId>,
    hotkeys: Option<GlobalHotKeyManager>,
    hotkey_busy: bool,
    overlay: Option<Overlay>,
    toasts: Vec<Toast>,
    next_toast: u64,
    selftest: Option<String>,
}

fn main() {
    let s = Settings::load();
    i18n::set_language(&s.language);
    // build checks: --upload-test file [destination] uploads one file and prints the link or the error
    let args: Vec<String> = std::env::args().collect();
    if args.len() >= 3 && args[1] == "--upload-test" {
        let data = std::fs::read(&args[2]).expect("file");
        let name = std::path::Path::new(&args[2]).file_name().map(|n| n.to_string_lossy().to_string()).unwrap_or_default();
        let dest = args.get(3).cloned().unwrap_or_else(|| s.default_dest());
        match upload::upload(&s, &dest, &data, &name) {
            Ok(d) => println!("URL={}", d.url),
            Err(e) => println!("ERROR={e}"),
        }
        return;
    }
    let selftest = std::env::var("KADR_SELFTEST").ok();
    // one copy at a time: a second launch makes the running one take a screenshot (unless it is a --tray start)
    let tray_only = args.iter().any(|a| a == "--tray");
    let wait = if args.iter().any(|a| a == "--updated") { std::time::Duration::from_secs(20) } else { std::time::Duration::ZERO };
    let listener = if selftest.is_some() {
        None
    } else {
        match instance::start(if tray_only { "tray" } else { "capture" }, wait) {
            instance::Start::First(l) => Some(l),
            instance::Start::Other => return,
            instance::Start::Alone => None,
        }
    };
    let event_loop = EventLoop::<UserEvent>::with_user_event().build().expect("event loop");
    event_loop.set_control_flow(ControlFlow::Wait);
    let proxy = event_loop.create_proxy();
    if let Some(l) = listener {
        let p = proxy.clone();
        instance::serve(l, move |cmd| {
            let _ = p.send_event(UserEvent::Remote(cmd));
        });
    }
    let mut app = App {
        s, proxy, tray: None, menu_shot: None, menu_settings: None, menu_quit: None, hotkeys: None, hotkey_busy: false,
        overlay: None, toasts: Vec::new(), next_toast: 1, selftest,
    };
    let _ = event_loop.run_app(&mut app);
}

impl App {
    fn start(&mut self, el: &ActiveEventLoop) {
        // tray icon and menu
        let menu = Menu::new();
        let shot = MenuItem::new(t("Сделать снимок"), true, None);
        let settings = MenuItem::new(t("Настройки"), true, None);
        let quit = MenuItem::new(t("Выход"), true, None);
        let _ = menu.append_items(&[&shot, &PredefinedMenuItem::separator(), &settings, &PredefinedMenuItem::separator(), &quit]);
        self.menu_shot = Some(shot.id().clone());
        self.menu_settings = Some(settings.id().clone());
        self.menu_quit = Some(quit.id().clone());
        let icon = image::load_from_memory(include_bytes!("../../icons/kadr-32.png")).ok().map(|i| i.to_rgba8())
            .and_then(|i| tray_icon::Icon::from_rgba(i.as_raw().clone(), i.width(), i.height()).ok());
        let mut b = TrayIconBuilder::new().with_menu(Box::new(menu)).with_tooltip(t("Кадр")).with_menu_on_left_click(false);
        if let Some(icon) = icon {
            b = b.with_icon(icon);
        }
        self.tray = b.build().ok();

        let p = self.proxy.clone();
        TrayIconEvent::set_event_handler(Some(move |e: TrayIconEvent| {
            if let TrayIconEvent::Click { button: TrayButton::Left, button_state: MouseButtonState::Up, .. } = e {
                let _ = p.send_event(UserEvent::TrayClick);
            }
        }));
        let p = self.proxy.clone();
        MenuEvent::set_event_handler(Some(std::sync::Arc::new(move |e: MenuEvent| {
            let _ = p.send_event(UserEvent::Menu(e.id));
        })));

        // the screenshot hotkey
        if self.s.hook_print_screen {
            if let Ok(m) = GlobalHotKeyManager::new() {
                if let Some(hk) = hotkey(&self.s) {
                    self.hotkey_busy = m.register(hk).is_err();
                }
                self.hotkeys = Some(m);
            }
            let p = self.proxy.clone();
            GlobalHotKeyEvent::set_event_handler(Some(move |e: GlobalHotKeyEvent| {
                if e.state == HotKeyState::Pressed {
                    let _ = p.send_event(UserEvent::Hotkey);
                }
            }));
        }
        if self.hotkey_busy {
            let text = f("Сочетание {0} занято другой программой. Выбери другое в настройках.", &[&hotkey_text(&self.s)]);
            self.toast(el, &t("Кадр"), &text, None, Click::None, true, 12);
        }
    }

    fn capture(&mut self, el: &ActiveEventLoop) {
        if self.overlay.is_some() {
            return;
        }
        let started = Instant::now();
        let shots = match capture::grab_all() {
            Ok(s) => s,
            Err(e) => {
                self.toast(el, &t("Не удалось снять экран"), &e, None, Click::None, true, 8);
                return;
            }
        };
        let grabbed = started.elapsed();
        let wins = capture::windows();
        let pen = Pen { color: self.s.pen_color(), size: self.s.pen_size(), palette: self.s.palette() };
        match Overlay::open(el, shots, wins, self.s.default_dest(), pen) {
            Ok(o) => self.overlay = Some(o),
            Err(e) => {
                self.toast(el, &t("Не удалось снять экран"), &e, None, Click::None, true, 8);
            }
        }
        if let Ok(path) = std::env::var("KADR_TIMING") {
            let line = format!("grab={} total={}\n", grabbed.as_millis(), started.elapsed().as_millis());
            let _ = std::fs::OpenOptions::new().create(true).append(true).open(path).and_then(|mut f| std::io::Write::write_all(&mut f, line.as_bytes()));
        }
    }

    fn toast(&mut self, el: &ActiveEventLoop, title: &str, text: &str, thumb: Option<&image::RgbaImage>, click: Click, error: bool, secs: u64) -> Option<u64> {
        let id = self.next_toast;
        self.next_toast += 1;
        let slot = self.toasts.len();
        let mut tst = Toast::open(el, slot, title, text, thumb, false, id)?;
        tst.done(title, text, click, error, secs);
        self.toasts.push(tst);
        Some(id)
    }

    fn handle_outcome(&mut self, el: &ActiveEventLoop, out: Outcome) {
        let Outcome::Done(img, action) = out else { return };
        match action {
            "copy" => {
                if let Ok(mut cb) = arboard::Clipboard::new() {
                    let data = arboard::ImageData { width: img.width() as usize, height: img.height() as usize, bytes: img.as_raw().as_slice().into() };
                    let _ = cb.set_image(data);
                }
            }
            "save" => {
                let name = shot_name(&self.s);
                let folder = std::path::PathBuf::from(&self.s.save_folder);
                let _ = std::fs::create_dir_all(&folder);
                let path = folder.join(&name);
                match std::fs::write(&path, encode(&img, &self.s)) {
                    Ok(_) => {
                        if self.s.show_notifications {
                            let p = path.to_string_lossy().to_string();
                            self.toast(el, &t("Снимок сохранён"), &p, Some(&img), Click::Open(p.clone()), false, 8);
                        }
                    }
                    Err(e) => {
                        self.toast(el, &t("Не удалось сохранить"), &e.to_string(), None, Click::None, true, 10);
                    }
                }
            }
            _ => {
                let dest = self.s.default_dest();
                let name = shot_name(&self.s);
                let data = encode(&img, &self.s);
                let id = self.next_toast;
                self.next_toast += 1;
                let slot = self.toasts.len();
                if let Some(tst) = Toast::open(el, slot, &f("Загружаю в {0}…", &[&dest]), &name, Some(&img), true, id) {
                    self.toasts.push(tst);
                }
                let s = self.s.clone();
                let p = self.proxy.clone();
                std::thread::spawn(move || {
                    let result = upload::upload(&s, &dest, &data, &name).map(|d| (d.url, d.delete_url));
                    let _ = p.send_event(UserEvent::Uploaded { toast: id, dest, result });
                });
            }
        }
    }
}

impl ApplicationHandler<UserEvent> for App {
    fn new_events(&mut self, el: &ActiveEventLoop, cause: StartCause) {
        if cause == StartCause::Init {
            self.start(el);
            if self.selftest.is_some() {
                self.capture(el);
            }
        }
    }

    fn resumed(&mut self, _el: &ActiveEventLoop) {}

    fn user_event(&mut self, el: &ActiveEventLoop, ev: UserEvent) {
        match ev {
            UserEvent::Hotkey | UserEvent::TrayClick => self.capture(el),
            UserEvent::Remote(cmd) => {
                if cmd == "capture" {
                    self.capture(el);
                }
            }
            UserEvent::Menu(id) => {
                if Some(&id) == self.menu_shot.as_ref() {
                    self.capture(el);
                } else if Some(&id) == self.menu_settings.as_ref() {
                    self.s.save();
                    let _ = opener::open(Settings::path());
                } else if Some(&id) == self.menu_quit.as_ref() {
                    el.exit();
                }
            }
            UserEvent::Uploaded { toast, dest, result } => {
                let pos = self.toasts.iter().position(|x| x.id == toast);
                match result {
                    Ok((url, _del)) => {
                        if self.s.copy_link {
                            if let Ok(mut cb) = arboard::Clipboard::new() {
                                let _ = cb.set_text(url.clone());
                            }
                        }
                        if self.s.open_in_browser {
                            let _ = opener::open(&url);
                        }
                        let title = if self.s.copy_link { t("Ссылка скопирована") } else { f("Загружено в {0}", &[&dest]) };
                        if let Some(i) = pos {
                            self.toasts[i].done(&title, &url, Click::Open(url.clone()), false, 7);
                        }
                    }
                    Err(msg) => {
                        if let Some(i) = pos {
                            self.toasts[i].done(&t("Не получилось загрузить"), &msg, Click::None, true, 15);
                        }
                    }
                }
            }
        }
    }

    fn window_event(&mut self, el: &ActiveEventLoop, id: WindowId, ev: WindowEvent) {
        if let Some(o) = self.overlay.as_mut() {
            if let Some(i) = o.owns(id) {
                o.event(i, ev);
                if let Some(out) = o.outcome.take() {
                    // the last colour and size are remembered for next time
                    if (o.pen.color, o.pen.size) != (self.s.pen_color(), self.s.pen_size()) {
                        self.s.set_pen(o.pen.color, o.pen.size);
                        self.s.save();
                    }
                    self.overlay = None;
                    self.handle_outcome(el, out);
                }
                return;
            }
        }
        if let Some(tst) = self.toasts.iter_mut().find(|x| x.id() == id) {
            tst.event(ev);
        }
    }

    fn about_to_wait(&mut self, el: &ActiveEventLoop) {
        if self.selftest.is_some() && self.overlay.is_some() {
            // build check: the overlay opened; note it and stop
            if let Some(dir) = self.selftest.take() {
                let _ = std::fs::write(std::path::Path::new(&dir).join("rust-selftest.txt"), "overlay opened\n");
            }
            el.exit();
            return;
        }
        let now = Instant::now();
        for tst in self.toasts.iter_mut() {
            if !tst.closed && now >= tst.until {
                tst.close();
            }
        }
        self.toasts.retain(|x| !x.closed);
        match self.toasts.iter().map(|x| x.until).min() {
            Some(next) => el.set_control_flow(ControlFlow::WaitUntil(next)),
            None => el.set_control_flow(ControlFlow::Wait),
        }
    }
}

fn shot_name(s: &Settings) -> String {
    format!("{} {}.{}", t("Снимок"), chrono::Local::now().format("%Y-%m-%d %H-%M-%S"), if s.jpeg() { "jpg" } else { "png" })
}

fn encode(img: &image::RgbaImage, s: &Settings) -> Vec<u8> {
    let mut out = std::io::Cursor::new(Vec::new());
    if s.jpeg() {
        let rgb = image::DynamicImage::ImageRgba8(img.clone()).to_rgb8();
        let _ = image::codecs::jpeg::JpegEncoder::new_with_quality(&mut out, s.jpeg_quality).encode_image(&rgb);
    } else {
        let _ = image::DynamicImage::ImageRgba8(img.clone()).write_to(&mut out, image::ImageFormat::Png);
    }
    out.into_inner()
}

fn hotkey(s: &Settings) -> Option<HotKey> {
    let (ctrl, alt, shift, meta, key) = s.hotkey_parts();
    let code = match key.to_lowercase().as_str() {
        "pgup" | "pageup" => Code::PageUp,
        "pgdown" | "pagedown" => Code::PageDown,
        "print" | "prtscn" => Code::PrintScreen,
        "ins" | "insert" => Code::Insert,
        "pause" => Code::Pause,
        "scrolllock" => Code::ScrollLock,
        "home" => Code::Home,
        "end" => Code::End,
        k => {
            let fnum = k.strip_prefix('f').and_then(|n| n.parse::<usize>().ok());
            let first = k.chars().next();
            if let Some(n) = fnum {
                *[Code::F1, Code::F2, Code::F3, Code::F4, Code::F5, Code::F6, Code::F7, Code::F8, Code::F9, Code::F10, Code::F11, Code::F12].get(n.checked_sub(1)?)?
            } else if k.len() == 1 && first?.is_ascii_digit() {
                [Code::Digit0, Code::Digit1, Code::Digit2, Code::Digit3, Code::Digit4, Code::Digit5, Code::Digit6, Code::Digit7, Code::Digit8, Code::Digit9][first? as usize - '0' as usize]
            } else if k.len() == 1 && first?.is_ascii_alphabetic() {
                [Code::KeyA, Code::KeyB, Code::KeyC, Code::KeyD, Code::KeyE, Code::KeyF, Code::KeyG, Code::KeyH, Code::KeyI, Code::KeyJ, Code::KeyK, Code::KeyL, Code::KeyM,
                 Code::KeyN, Code::KeyO, Code::KeyP, Code::KeyQ, Code::KeyR, Code::KeyS, Code::KeyT, Code::KeyU, Code::KeyV, Code::KeyW, Code::KeyX, Code::KeyY, Code::KeyZ]
                    [first? as usize - 'a' as usize]
            } else {
                return None;
            }
        }
    };
    let mut m = Modifiers::empty();
    // the Qt version's "Ctrl" means ⌘ on a Mac
    let (cmd, control) = if cfg!(target_os = "macos") { (ctrl, meta) } else { (meta, ctrl) };
    if control { m |= Modifiers::CONTROL; }
    if cmd { m |= Modifiers::META; }
    if alt { m |= Modifiers::ALT; }
    if shift { m |= Modifiers::SHIFT; }
    Some(HotKey::new(if m.is_empty() { None } else { Some(m) }, code))
}

fn hotkey_text(s: &Settings) -> String {
    let (ctrl, alt, shift, meta, key) = s.hotkey_parts();
    let mut parts = Vec::new();
    if ctrl { parts.push("Ctrl".to_string()); }
    if alt { parts.push("Alt".into()); }
    if shift { parts.push("Shift".into()); }
    if meta { parts.push("Meta".into()); }
    parts.push(key);
    parts.join("+")
}
