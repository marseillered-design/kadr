//! Kadr in Rust: one program for Windows, macOS and Linux. Lives in the tray; the hotkey (Shift+PageUp, or the
//! one in settings.json) freezes the screens, you pick an area, then copy, save or upload it.
#![cfg_attr(all(not(debug_assertions), windows), windows_subsystem = "windows")]

mod capture;
#[cfg(target_os = "linux")]
mod capture_linux;
#[cfg(target_os = "linux")]
mod linux_keys;
#[cfg(windows)]
mod capture_win;
mod gfx;
mod history;
mod i18n;
mod instance;
mod log;
mod overlay;
mod secret;
mod settings;
mod shapes;
mod system;
mod theme;
mod toast;
mod ui;
mod updater;
mod rec_ui;
mod upload;
#[cfg(target_os = "linux")]
mod video_linux;
#[cfg(target_os = "macos")]
mod video_mac;
#[cfg(windows)]
mod video_win;
#[cfg(windows)]
mod win_extra;
#[cfg(target_os = "linux")]
use video_linux as video;
#[cfg(target_os = "macos")]
use video_mac as video;
#[cfg(windows)]
use video_win as video;

use std::time::Instant;

use global_hotkey::hotkey::{Code, HotKey, Modifiers};
use global_hotkey::{GlobalHotKeyEvent, GlobalHotKeyManager, HotKeyState};
use tray_icon::menu::{CheckMenuItem, Menu, MenuEvent, MenuId, MenuItem, PredefinedMenuItem, Submenu};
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
    Hotkey(u32),
    /// A recording finished on its thread (keep = saved, not discarded).
    Recorded(video::Result, bool),
    TrayClick,
    Menu(MenuId),
    /// A second launch asked the running copy for something ("capture").
    Remote(String),
    Update(Upd),
    Uploaded { toast: u64, dest: String, result: Result<(String, Option<String>), String> },
}

/// What an update check on its thread found.
#[derive(Debug)]
enum Upd {
    Current(bool),
    Error(bool, String),
    /// .deb / .rpm: offered with a click, as they need the system password
    Ask(updater::Release),
    Ready(updater::Release, std::path::PathBuf, bool),
    Installed,
    Failed(String),
}

struct App {
    s: Settings,
    proxy: EventLoopProxy<UserEvent>,
    tray: Option<TrayIcon>,
    menu_shot: Option<MenuId>,
    menu_settings: Option<MenuId>,
    menu_history: Option<MenuId>,
    /// The settings or history window (its own process), so a second click does not open another.
    window: Option<std::process::Child>,
    menu_quit: Option<MenuId>,
    hotkeys: Option<GlobalHotKeyManager>,
    hotkey_busy: bool,
    registered: Option<HotKey>,
    registered_video: Option<HotKey>,
    /// The keys were handed to a remote desktop: register them again at this moment.
    rereg_at: Option<Instant>,
    menu_video: Option<MenuId>,
    /// The recording in progress and its frame and panel.
    rec: Option<(video::Recorder, rec_ui::RecUi)>,
    rec_tick: Instant,
    /// The settings window asked to stop the hotkey; it comes back when that window closes.
    paused: bool,
    menu_update: Option<MenuId>,
    /// When to make sure the tray icon is really there (soon after start).
    tray_checks: Vec<Instant>,
    menu_full: Option<MenuId>,
    menu_file: Option<MenuId>,
    menu_clip: Option<MenuId>,
    menu_add_dest: Option<MenuId>,
    /// "Where to upload" entries: menu id → destination.
    menu_dests: Vec<(MenuId, String)>,
    /// A .deb / .rpm update offered with a click.
    asked: Option<updater::Release>,
    updating: bool,
    /// Uploads in progress (an update waits for them).
    uploads: usize,
    next_check: Instant,
    /// A downloaded update waiting for Kadr to be idle.
    pending: Option<(updater::Release, std::path::PathBuf, bool)>,
    quit_at: Option<Instant>,
    /// Give memory back to the system at this moment (a moment after a big window or the last notice closed).
    trim_at: Option<Instant>,
    next_try: Instant,
    updated: bool,
    /// Started with --capture (a desktop shortcut) and no Kadr was running: take the screenshot at once.
    capture_at_start: bool,
    /// Started with image files: upload them, then quit (no tray).
    files: Vec<std::path::PathBuf>,
    files_mode: bool,
    overlay: Option<Overlay>,
    toasts: Vec<Toast>,
    next_toast: u64,
    selftest: Option<String>,
}

fn main() {
    log::on_panic();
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
    // build check: --record-test out.mp4 seconds [x y w h] [sys] [mic] records the screen and reports
    if args.len() >= 4 && args[1] == "--record-test" {
        let n: Vec<i32> = args.iter().skip(3).filter_map(|a| a.parse().ok()).collect();
        let secs = *n.first().unwrap_or(&2) as u64;
        let (x, y, w, h) = if n.len() >= 5 { (n[1], n[2], n[3], n[4]) } else { (0, 0, 1280, 720) };
        let area = video::Area { x, y, w, h, mon: (0, 0, x + w, y + h), scale: 1.0 };
        let fps = args.iter().find_map(|a| a.strip_prefix("fps=")).and_then(|v| v.parse().ok()).unwrap_or(30);
        let started = Instant::now();
        match video::Recorder::start(area, std::path::PathBuf::from(&args[2]), fps, args.iter().any(|a| a == "sys"), args.iter().any(|a| a == "mic")) {
            Ok(r) => {
                let (sys, mic) = (r.sys_on, r.mic_on);
                std::thread::sleep(std::time::Duration::from_secs(secs));
                #[cfg(windows)]
                let (frames, same) = r.counts();
                #[cfg(not(windows))]
                let (frames, same) = (0, 0);
                let res = r.stop();
                let size = std::fs::metadata(&res.path).map(|m| m.len()).unwrap_or(0);
                println!("RECORDED={:.1}s FRAMES={frames} UNCHANGED={same} BYTES={size} SYS={sys} MIC={mic} FILE={} ERROR={} TOTAL={}ms", res.duration.as_secs_f32(), res.path.display(), res.error.unwrap_or_default(), started.elapsed().as_millis());
            }
            Err(e) => println!("ERROR={e}"),
        }
        return;
    }
    #[cfg(windows)]
    if args.len() >= 3 && args[1] == "--video-check" {
        match video_win::check(std::path::Path::new(&args[2])) {
            Ok(s) => println!("{s}"),
            Err(e) => println!("ERROR={e}"),
        }
        return;
    }
    // build check: --capture-test file.png grabs the screens, saves the first one and counts the windows
    if args.len() >= 3 && args[1] == "--capture-test" {
        match capture::grab_all() {
            Ok(shots) => {
                let s = &shots[0];
                let img = image::RgbaImage::from_raw(s.w, s.h, s.image.data().to_vec()).expect("size");
                let _ = img.save(&args[2]);
                let dark = s.image.data().chunks_exact(4).filter(|p| p[0] as u32 + p[1] as u32 + p[2] as u32 == 0).count();
                println!("SHOTS={} FIRST={}x{} at {},{} scale {} BLACK={}% WINDOWS={}", shots.len(), s.w, s.h, s.x, s.y, s.scale,
                         dark * 100 / (s.w * s.h).max(1) as usize, capture::windows().len());
            }
            Err(e) => println!("ERROR={e}"),
        }
        return;
    }
    let files: Vec<std::path::PathBuf> = args.iter().skip(1).filter(|a| !a.starts_with("--")).map(std::path::PathBuf::from).filter(|p| p.is_file()).collect();
    if let Some(w) = args.iter().find_map(|a| a.strip_prefix("--").filter(|w| *w == "settings" || *w == "history")) {
        ui::run(w);
        return;
    }
    let selftest = std::env::var("KADR_SELFTEST").ok();
    // every step of starting goes to kadr.log, so a start that ends early or hangs shows where
    let t0 = Instant::now();
    log::line(&format!("launch {} pid {} [{}]", updater::version(), std::process::id(), args.iter().skip(1).cloned().collect::<Vec<_>>().join(" ")));
    // one copy at a time: a second launch makes the running one take a screenshot (unless it is a --tray start)
    let tray_only = args.iter().any(|a| a == "--tray");
    let wait = if args.iter().any(|a| a == "--updated") { std::time::Duration::from_secs(20) } else { std::time::Duration::ZERO };
    let listener = if selftest.is_some() || !files.is_empty() {
        None
    } else {
        let cmd = if tray_only { "tray" } else if args.iter().any(|a| a == "--video") { "video" } else { "capture" };
        match instance::start(cmd, wait) {
            instance::Start::First(l) => Some(l),
            instance::Start::Other => return,
            instance::Start::Alone => None,
        }
    };
    log::line(&format!("one-copy check done ({} ms)", t0.elapsed().as_millis()));
    let event_loop = EventLoop::<UserEvent>::with_user_event().build().expect("event loop");
    log::line(&format!("event loop ready ({} ms)", t0.elapsed().as_millis()));
    event_loop.set_control_flow(ControlFlow::Wait);
    let proxy = event_loop.create_proxy();
    if let Some(l) = listener {
        let p = proxy.clone();
        instance::serve(l, move |cmd| {
            let _ = p.send_event(UserEvent::Remote(cmd));
        });
    }
    let mut app = App {
        s, proxy, tray: None, menu_shot: None, menu_settings: None, menu_history: None, window: None, menu_quit: None, hotkeys: None, hotkey_busy: false, registered: None, registered_video: None, rereg_at: None, menu_video: None, rec: None, rec_tick: Instant::now(), paused: false,
        menu_update: None, tray_checks: Vec::new(), menu_full: None, menu_file: None, menu_clip: None, menu_add_dest: None, menu_dests: Vec::new(), updating: false, uploads: 0, next_check: Instant::now() + std::time::Duration::from_secs(if std::env::var_os("KADR_UPDATE_TEST").is_some() { 3 } else { 60 }), pending: None, quit_at: None, trim_at: None, next_try: Instant::now(),
        updated: args.iter().any(|a| a == "--updated"), capture_at_start: args.iter().any(|a| a == "--capture"), files, files_mode: false, asked: None,
        overlay: None, toasts: Vec::new(), next_toast: 1, selftest,
    };
    let r = event_loop.run_app(&mut app);
    log::line(&format!("exit {r:?}"));
}

impl App {
    /// The tray icon with its menu (again, when the taskbar lost it).
    fn build_tray(&mut self) {
        self.tray = None;
        let menu = self.menu();
        let icon = tray_picture(self.rec.is_some());
        let mut b = TrayIconBuilder::new().with_menu(Box::new(menu)).with_tooltip(t("Кадр")).with_menu_on_left_click(false);
        if let Some(icon) = icon {
            b = b.with_icon(icon);
        }
        match b.build() {
            Ok(t) => self.tray = Some(t),
            Err(e) => log::line(&format!("tray icon: {e}")),
        }
    }

    /// Is the icon really in the tray? (Windows can tell; elsewhere it is taken as there.)
    fn tray_shown(&self) -> bool {
        match self.tray.as_ref() {
            None => false,
            Some(t) => !cfg!(windows) || t.rect().is_some(),
        }
    }

    /// The tray menu in the current language.
    fn menu(&mut self) -> Menu {
        let menu = Menu::new();
        let shot = MenuItem::new(t("Сделать снимок"), true, None);
        let video = MenuItem::new(if self.rec.is_some() { t("Остановить запись") } else { t("Записать видео") }, true, None);
        let history = MenuItem::new(t("История загрузок"), true, None);
        let settings = MenuItem::new(t("Настройки"), true, None);
        let update = MenuItem::new(format!("{}   ({})", t("Проверить обновления"), if updater::is_dev() { "dev" } else { updater::version() }), true, None);
        let quit = MenuItem::new(t("Выход"), true, None);
        let full = MenuItem::new(t("Снимок экрана целиком"), true, None);
        let file = MenuItem::new(t("Загрузить картинку с компьютера…"), true, None);
        let clip = MenuItem::new(t("Загрузить картинку из буфера"), true, None);
        let dests = Submenu::new(t("Куда загружать"), true);
        self.menu_dests.clear();
        let current = self.s.default_dest();
        for d in self.s.destinations() {
            let item = CheckMenuItem::new(d.clone(), true, d == current, None);
            self.menu_dests.push((item.id().clone(), d));
            let _ = dests.append(&item);
        }
        let add = MenuItem::new(t("Добавить свой сервис…"), true, None);
        let _ = dests.append_items(&[&PredefinedMenuItem::separator(), &add]);
        let _ = menu.append_items(&[&shot, &full, &video]);
        self.menu_video = Some(video.id().clone());
        let _ = menu.append_items(&[&PredefinedMenuItem::separator(), &file, &clip, &dests, &PredefinedMenuItem::separator(), &history, &settings, &update, &PredefinedMenuItem::separator(), &quit]);
        self.menu_full = Some(full.id().clone());
        self.menu_file = Some(file.id().clone());
        self.menu_clip = Some(clip.id().clone());
        self.menu_add_dest = Some(add.id().clone());
        self.menu_update = Some(update.id().clone());
        self.menu_shot = Some(shot.id().clone());
        self.menu_history = Some(history.id().clone());
        self.menu_settings = Some(settings.id().clone());
        self.menu_quit = Some(quit.id().clone());
        menu
    }

    fn start(&mut self, el: &ActiveEventLoop) {
        log::line("start: theme");
        theme::refresh(&self.s.theme());
        if !self.files.is_empty() {
            for path in std::mem::take(&mut self.files) {
                let name = path.file_name().map(|n| n.to_string_lossy().to_string()).unwrap_or_default();
                match std::fs::read(&path).map_err(|e| e.to_string()).and_then(|d| image::load_from_memory(&d).map(|i| (d, i.to_rgba8())).map_err(|e| e.to_string())) {
                    Ok((data, img)) => self.upload(el, data, name, Some(img), None),
                    Err(e) => {
                        self.toast(el, &t("Не получилось загрузить"), &format!("{name}: {e}"), None, Click::None, true, 10);
                    }
                }
            }
            self.files_mode = true;
            return;
        }
        updater::cleanup();
        if self.updated {
            let page = format!("https://github.com/{}/releases/tag/v{}", updater::repo(), updater::version());
            self.toast(el, &f("Кадр обновлён до {0}", &[updater::version()]), &t("Щёлкни, чтобы посмотреть, что нового."), None, Click::Open(page), false, 10);
        }
        // tray icon and menu
        log::line("adding the tray icon");
        self.build_tray();
        log::line(if self.tray.is_some() { "tray icon added; Kadr is ready" } else { "no tray icon yet" });
        // right after signing in the taskbar may not take icons yet, and then it never tells us it is ready:
        // look again a little later and add the icon once more if it is not there
        let now = Instant::now();
        self.tray_checks = [5, 15, 45, 120].iter().map(|s| now + std::time::Duration::from_secs(*s)).collect();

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
        let p = self.proxy.clone();
        GlobalHotKeyEvent::set_event_handler(Some(move |e: GlobalHotKeyEvent| {
            if e.state == HotKeyState::Pressed {
                let _ = p.send_event(UserEvent::Hotkey(e.id));
            }
        }));
        self.register_hotkey(el);
    }

    /// (Re)registers the screenshot hotkey from settings; tells when another program holds it.
    fn register_hotkey(&mut self, el: &ActiveEventLoop) {
        self.unregister_hotkey();
        // Wayland: no program may catch keys; GNOME runs "kadr --capture" for a shortcut in its own settings
        #[cfg(target_os = "linux")]
        if capture_linux::wayland() {
            if linux_keys::gnome() {
                let binding = if self.s.hook_print_screen { linux_keys::accel(&self.s.hotkey_parts()) } else { None };
                let video = if self.s.video_hotkey_on() { linux_keys::accel(&self.s.video_hotkey_parts()) } else { None };
                let r = linux_keys::set("kadr", "Kadr", "--capture", binding).and_then(|_| linux_keys::set("kadr-video", "Kadr video", "--video", video));
                if let Err(e) = r {
                    self.toast(el, &t("Кадр"), &e, None, Click::None, true, 10);
                }
            }
            return;
        }
        self.hotkey_busy = false;
        if self.s.hook_print_screen {
            if self.hotkeys.is_none() {
                self.hotkeys = GlobalHotKeyManager::new().ok();
            }
            if let (Some(m), Some(hk)) = (self.hotkeys.as_ref(), hotkey(self.s.hotkey_parts())) {
                self.hotkey_busy = m.register(hk).is_err();
                if !self.hotkey_busy {
                    self.registered = Some(hk);
                }
            }
        }
        // the video hotkey
        let mut video_busy = false;
        if self.s.video_hotkey_on() {
            if self.hotkeys.is_none() {
                self.hotkeys = GlobalHotKeyManager::new().ok();
            }
            if let (Some(m), Some(hk)) = (self.hotkeys.as_ref(), hotkey(self.s.video_hotkey_parts())) {
                if Some(hk.id()) != self.registered.map(|h| h.id()) {
                    video_busy = m.register(hk).is_err();
                    if !video_busy {
                        self.registered_video = Some(hk);
                    }
                }
            }
        }
        if video_busy && !self.hotkey_busy {
            let text = f("Сочетание {0} занято другой программой. Выбери другое в настройках.", &[&self.s.video_hotkey_text()]);
            self.toast(el, &t("Кадр"), &text, None, Click::None, true, 12);
        }
        if self.hotkey_busy {
            let text = f("Сочетание {0} занято другой программой. Выбери другое в настройках.", &[&self.s.hotkey_text()]);
            self.toast(el, &t("Кадр"), &text, None, Click::None, true, 12);
        }
    }

    /// A capture, an upload or the settings window is open: an update must wait.
    fn busy(&mut self) -> bool {
        let window = self.window.as_mut().map(|c| matches!(c.try_wait(), Ok(None))).unwrap_or(false);
        self.overlay.is_some() || self.uploads > 0 || window || self.paused || self.rec.is_some()
    }

    /// Asks GitHub for the newest release on a thread; manual = from the menu (also says when there is nothing new).
    fn check_updates(&mut self, el: &ActiveEventLoop, manual: bool) {
        if self.updating || (!manual && (!self.s.auto_update() || updater::is_dev())) {
            return;
        }
        if updater::is_dev() {
            self.toast(el, &t("Проверить обновления"), &t("Это сборка для разработки — обновления выключены."), None, Click::None, false, 6);
            return;
        }
        let Some(kind) = updater::kind() else {
            if manual {
                let page = format!("https://github.com/{}/releases", updater::repo());
                self.toast(el, &t("Не удалось обновить"), &page, None, Click::Open(page.clone()), true, 10);
            }
            return;
        };
        self.updating = true;
        let p = self.proxy.clone();
        std::thread::spawn(move || {
            let msg = match updater::latest(kind) {
                Err(e) => Upd::Error(manual, e),
                Ok(r) if updater::compare(&r.version, updater::version()) != std::cmp::Ordering::Greater => Upd::Current(manual),
                Ok(r) if kind.needs_password() => Upd::Ask(r),
                Ok(r) => match updater::download(&r) {
                    Ok(path) => Upd::Ready(r, path, manual),
                    Err(e) => Upd::Error(manual, e),
                },
            };
            let _ = p.send_event(UserEvent::Update(msg));
        });
    }

    fn update_event(&mut self, el: &ActiveEventLoop, m: Upd) {
        match m {
            Upd::Current(manual) => {
                self.updating = false;
                if manual {
                    self.toast(el, &t("Проверить обновления"), &f("У тебя последняя версия ({0}).", &[updater::version()]), None, Click::None, false, 6);
                }
            }
            Upd::Error(manual, e) => {
                self.updating = false;
                if manual {
                    self.toast(el, &t("Не удалось проверить обновления"), &e, None, Click::None, true, 10);
                }
            }
            Upd::Ask(r) => {
                self.updating = false;
                let title = f("Есть обновление {0}", &[&r.version]);
                self.toast(el, &title, &t("Щёлкни, чтобы установить (система спросит пароль)."), None, Click::Command("update-install".into()), false, 30);
                self.pending = None;
                self.asked = Some(r);
            }
            Upd::Ready(r, path, manual) => {
                self.pending = Some((r, path, manual));
                self.install_when_idle(el);
            }
            Upd::Installed => self.quit_at = Some(Instant::now() + std::time::Duration::from_millis(500)),
            Upd::Failed(e) => {
                self.updating = false;
                self.toast(el, &t("Не удалось обновить"), &e, None, Click::None, true, 12);
            }
        }
    }

    /// Installs a downloaded update unless Kadr is busy (then about_to_wait tries again every 30 s).
    fn install_when_idle(&mut self, el: &ActiveEventLoop) {
        if self.pending.is_none() || self.busy() {
            return;
        }
        let (r, path, manual) = self.pending.take().unwrap();
        if self.s.show_notifications || manual {
            self.toast(el, &f("Обновляю Кадр до {0}…", &[&r.version]), "", None, Click::None, false, 5);
        }
        match updater::install(&r, &path) {
            Ok(()) => self.quit_at = Some(Instant::now() + std::time::Duration::from_millis(1200)),
            Err(e) => {
                self.updating = false;
                self.toast(el, &t("Не удалось обновить"), &e, None, Click::None, true, 12);
            }
        }
    }

    fn unregister_hotkey(&mut self) {
        if let (Some(m), Some(hk)) = (self.hotkeys.as_ref(), self.registered.take()) {
            let _ = m.unregister(hk);
        }
        if let (Some(m), Some(hk)) = (self.hotkeys.as_ref(), self.registered_video.take()) {
            let _ = m.unregister(hk);
        }
    }

    /// Opens the settings or history window, unless one is open already.
    fn open_window(&mut self, which: &str) {
        if let Some(c) = self.window.as_mut() {
            if matches!(c.try_wait(), Ok(None)) {
                return;
            }
        }
        if let Ok(exe) = std::env::current_exe() {
            self.window = std::process::Command::new(exe).arg(format!("--{which}")).spawn().ok();
        }
    }

    /// Windows: a remote desktop or virtual machine is in front, so the key is theirs. The hotkeys step aside,
    /// the key is pressed again for that window, and they come back a moment later.
    fn pass_to_remote(&mut self, id: u32) -> bool {
        #[cfg(windows)]
        {
            if !self.s.pass_keys_to_remote() || !win_extra::remote_in_front() {
                return false;
            }
            let video = self.registered_video.map(|h| h.id()) == Some(id);
            let key = if video { self.s.video_hotkey_parts().4 } else { self.s.hotkey_parts().4 };
            let Some(vk) = win_extra::vk_of(&key) else { return false };
            self.unregister_hotkey();
            win_extra::send_key(vk);
            self.rereg_at = Some(Instant::now() + std::time::Duration::from_millis(400));
            return true;
        }
        #[allow(unreachable_code)]
        {
            let _ = id;
            false
        }
    }

    /// The overlay with the whole monitor under the mouse already selected.
    fn capture_full(&mut self, el: &ActiveEventLoop) {
        self.capture(el, false);
        if let (Some(o), Some((x, y))) = (self.overlay.as_mut(), capture::cursor()) {
            o.select_screen_at(x, y);
        }
    }

    /// Tray: pick pictures on disk and upload them.
    fn upload_from_disk(&mut self, el: &ActiveEventLoop) {
        let Some(files) = rfd::FileDialog::new().set_title(f("Какие картинки загрузить в {0}?", &[&self.s.default_dest()])).add_filter(t("Картинки"), &["png", "jpg", "jpeg", "gif", "webp", "bmp"]).pick_files() else { return };
        for path in files {
            let name = path.file_name().map(|n| n.to_string_lossy().to_string()).unwrap_or_default();
            match std::fs::read(&path).map_err(|e| e.to_string()).and_then(|d| image::load_from_memory(&d).map(|i| (d, i.to_rgba8())).map_err(|e| e.to_string())) {
                Ok((data, img)) => self.upload(el, data, name, Some(img), None),
                Err(e) => {
                    self.toast(el, &t("Не получилось загрузить"), &format!("{name}: {e}"), None, Click::None, true, 10);
                }
            }
        }
    }

    /// Tray: the picture on the clipboard.
    fn upload_from_clipboard(&mut self, el: &ActiveEventLoop) {
        let got = arboard::Clipboard::new().and_then(|mut c| c.get_image());
        match got.ok().and_then(|i| image::RgbaImage::from_raw(i.width as u32, i.height as u32, i.bytes.into_owned())) {
            Some(img) => {
                let name = shot_name(&self.s);
                let data = encode(&img, &self.s);
                self.upload(el, data, name, Some(img), None);
            }
            None => {
                self.toast(el, &t("Загрузить картинку из буфера"), &t("В буфере нет картинки"), None, Click::None, true, 6);
            }
        }
    }

    /// The video hotkey: stops a recording, or opens the area picker in video mode.
    fn video_key(&mut self, el: &ActiveEventLoop) {
        if self.rec.is_some() {
            self.stop_recording(true);
        } else {
            self.capture(el, true);
        }
    }

    fn capture(&mut self, el: &ActiveEventLoop, video: bool) {
        if self.overlay.is_some() || self.rec.is_some() {
            return;
        }
        theme::refresh(&self.s.theme()); // the system's theme may have changed since
        let started = Instant::now();
        let shots = match capture::grab_all() {
            Ok(s) => s,
            Err(e) => {
                self.toast(el, &t("Не удалось снять экран"), &e, None, Click::None, true, 8);
                return;
            }
        };
        // Wayland: the portal gives one picture of the whole desktop; cut it per monitor
        #[cfg(target_os = "linux")]
        let shots = if capture_linux::wayland() {
            let mons: Vec<(i32, i32, u32, u32, f32)> = el.available_monitors().map(|m| (m.position().x, m.position().y, m.size().width, m.size().height, m.scale_factor() as f32)).collect();
            capture_linux::split(shots, &mons)
        } else {
            shots
        };
        let grabbed = started.elapsed();
        let wins = capture::windows();
        let pen = Pen { color: self.s.pen_color(), size: self.s.pen_size(), palette: self.s.palette() };
        let video = video.then(|| (self.s.video_sys(), self.s.video_mic()));
        match Overlay::open(el, shots, wins, self.s.default_dest(), pen, video) {
            Ok(mut o) => {
                o.dests = self.s.destinations();
                self.overlay = Some(o);
            }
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

    /// Starts recording the area the overlay gave.
    fn start_recording(&mut self, el: &ActiveEventLoop, area: (i32, i32, i32, i32), mon: (i32, i32, i32, i32), scale: f32, sys: bool, mic: bool) {
        if (sys, mic) != (self.s.video_sys(), self.s.video_mic()) {
            self.s.set_video_sound(sys, mic);
            self.s.save();
        }
        let name = format!("{} {}.mp4", t("Видео"), chrono::Local::now().format("%Y-%m-%d %H-%M-%S"));
        let path = std::path::PathBuf::from(self.s.video_folder()).join(name);
        let a = video::Area { x: area.0, y: area.1, w: area.2, h: area.3, mon, scale };
        match video::Recorder::start(a, path, self.s.video_fps(), sys, mic) {
            Err(e) => {
                self.toast(el, &t("Не удалось начать запись"), &e, None, Click::None, true, 15);
            }
            Ok(r) => {
                let missing = if sys && !r.sys_on { Some(t("звук компьютера")) } else if mic && !r.mic_on { Some(t("микрофон")) } else { None };
                let key = if self.registered_video.is_some() { self.s.video_hotkey_text() } else { String::new() };
                let Some(ui) = rec_ui::RecUi::open(el, area, key, video::CAN_PAUSE) else {
                    let res = r.stop();
                    let _ = std::fs::remove_file(res.path);
                    return;
                };
                self.rec = Some((r, ui));
                self.rec_tick = Instant::now();
                if let Some(m) = missing {
                    self.toast(el, &t("Запись идёт без части звука"), &f("Не нашлось устройство: {0}.", &[&m]), None, Click::None, false, 8);
                }
                self.refresh_tray();
            }
        }
    }

    /// The tray menu and tooltip follow the recording state.
    fn refresh_tray(&mut self) {
        let menu = self.menu();
        let tip = if self.rec.is_some() {
            if self.registered_video.is_some() { f("Кадр — идёт запись ({0} — стоп)", &[&self.s.video_hotkey_text()]) } else { t("Кадр — идёт запись") }
        } else {
            t("Кадр")
        };
        if let Some(tr) = self.tray.as_ref() {
            tr.set_menu(Some(Box::new(menu)));
            let _ = tr.set_tooltip(Some(tip));
            let _ = tr.set_icon(tray_picture(self.rec.is_some()));
        }
    }

    /// Stops the recording; the file is finished on a thread (keep = false deletes it).
    fn stop_recording(&mut self, keep: bool) {
        let Some((r, mut ui)) = self.rec.take() else { return };
        ui.close();
        let p = self.proxy.clone();
        std::thread::spawn(move || {
            let res = r.stop();
            let _ = p.send_event(UserEvent::Recorded(res, keep));
        });
        self.refresh_tray();
    }

    fn recorded(&mut self, el: &ActiveEventLoop, r: video::Result, keep: bool) {
        self.trim_at = Some(Instant::now() + std::time::Duration::from_millis(1500));
        if !keep {
            let _ = std::fs::remove_file(&r.path);
            return;
        }
        let file = r.path.to_string_lossy().to_string();
        let exists = r.path.exists();
        if let Some(e) = r.error {
            let click = if exists { Click::Open(file) } else { Click::None };
            self.toast(el, &t("Запись прервалась"), &e, r.thumb.as_ref(), click, true, 15);
            return;
        }
        let bytes = std::fs::metadata(&r.path).map(|m| m.len()).unwrap_or(0);
        let size = if bytes < 1024 * 1024 { f("{0} КБ", &[&(bytes / 1024).max(1).to_string()]) } else { f("{0} МБ", &[&format!("{:.1}", bytes as f64 / 1048576.0)]) };
        let s = r.duration.as_secs();
        let dur = if s >= 3600 { format!("{}:{:02}:{:02}", s / 3600, s / 60 % 60, s % 60) } else { format!("{}:{:02}", s / 60, s % 60) };
        let name = r.path.file_name().map(|n| n.to_string_lossy().to_string()).unwrap_or_default();
        if let Some(id) = self.toast(el, &t("Видео записано"), &format!("{dur} · {size} · {name}"), r.thumb.as_ref(), Click::Open(file.clone()), false, 20) {
            toast::set_buttons(&mut self.toasts, id, vec![("upload", Click::Command(format!("upload-video:{file}"))), ("folder", Click::Reveal(file))]);
        }
    }

    fn handle_outcome(&mut self, el: &ActiveEventLoop, out: Outcome, to: Option<String>) {
        if let Outcome::Record { area, mon, scale, sys, mic } = out {
            self.start_recording(el, area, mon, scale, sys, mic);
            return;
        }
        let Outcome::Done(img, action) = out else { return };
        match action {
            "copy" => {
                if let Ok(mut cb) = arboard::Clipboard::new() {
                    let data = arboard::ImageData { width: img.width() as usize, height: img.height() as usize, bytes: img.as_raw().as_slice().into() };
                    match cb.set_image(data) {
                        Ok(()) => {
                            if self.s.show_notifications {
                                let size = format!("{} × {}", img.width(), img.height());
                                self.toast(el, &t("Снимок скопирован в буфер обмена"), &size, Some(&img), Click::None, false, 4);
                            }
                        }
                        Err(e) => {
                            self.toast(el, &t("Не удалось скопировать"), &e.to_string(), None, Click::None, true, 8);
                        }
                    }
                }
            }
            "print" => {
                let path = std::env::temp_dir().join(format!("{}.png", t("Кадр")));
                let printed = img.save(&path).map_err(|e| e.to_string()).and_then(|_| print_file(&path));
                if let Err(e) = printed {
                    self.toast(el, &t("Не удалось напечатать"), &e, None, Click::None, true, 10);
                }
            }
            "save" => {
                let name = shot_name(&self.s);
                let folder = std::path::PathBuf::from(&self.s.save_folder);
                let _ = std::fs::create_dir_all(&folder);
                let mut path = folder.join(&name);
                if self.s.ask_file_name() {
                    // the system's Save dialog; the folder chosen there is remembered
                    let jpg = self.s.jpeg();
                    let pick = rfd::FileDialog::new().set_directory(&folder).set_file_name(&name);
                    let pick = if jpg { pick.add_filter("JPEG", &["jpg"]).add_filter("PNG", &["png"]) } else { pick.add_filter("PNG", &["png"]).add_filter("JPEG", &["jpg"]) };
                    let Some(p) = pick.save_file() else { return };
                    if let Some(dir) = p.parent() {
                        self.s.save_folder = dir.to_string_lossy().to_string();
                        self.s.save();
                    }
                    path = p;
                }
                let as_jpg = path.extension().map(|e| e.eq_ignore_ascii_case("jpg") || e.eq_ignore_ascii_case("jpeg")).unwrap_or(false);
                let bytes = if as_jpg == self.s.jpeg() {
                    encode(&img, &self.s)
                } else {
                    let mut other = self.s.clone();
                    other.image_format = if as_jpg { "jpg".into() } else { "png".into() };
                    encode(&img, &other)
                };
                match std::fs::write(&path, bytes) {
                    Ok(_) => {
                        if self.s.show_notifications {
                            let p = path.to_string_lossy().to_string();
                            if let Some(id) = self.toast(el, &t("Снимок сохранён"), &p, Some(&img), Click::Open(p.clone()), false, 8) {
                                toast::set_buttons(&mut self.toasts, id, vec![("folder", Click::Reveal(p))]);
                            }
                        }
                    }
                    Err(e) => {
                        self.toast(el, &t("Не удалось сохранить"), &e.to_string(), None, Click::None, true, 10);
                    }
                }
            }
            _ => {
                let name = shot_name(&self.s);
                let data = encode(&img, &self.s);
                self.upload(el, data, name, Some(img), to);
            }
        }
    }

    /// Uploads to the default destination on a thread, with a notice that turns into the link.
    fn upload(&mut self, el: &ActiveEventLoop, data: Vec<u8>, name: String, img: Option<image::RgbaImage>, to: Option<String>) {
        {
            {
                let dest = to.filter(|d| self.s.destinations().contains(d)).unwrap_or_else(|| self.s.default_dest());
                let id = self.next_toast;
                self.next_toast += 1;
                let slot = self.toasts.len();
                if let Some(tst) = Toast::open(el, slot, &f("Загружаю в {0}…", &[&dest]), &name, img.as_ref(), true, id) {
                    self.toasts.push(tst);
                }
                let s = self.s.clone();
                let p = self.proxy.clone();
                self.uploads += 1;
                std::thread::spawn(move || {
                    let result = upload::upload(&s, &dest, &data, &name).map(|d| {
                        history::add(&dest, &d.url, d.delete_url.clone(), d.imgur_hash.clone(), img.as_ref());
                        (d.url, d.delete_url)
                    });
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
            if self.selftest.is_some() || self.capture_at_start {
                self.capture(el, false);
            }
        }
    }

    fn resumed(&mut self, _el: &ActiveEventLoop) {}

    fn user_event(&mut self, el: &ActiveEventLoop, ev: UserEvent) {
        match ev {
            UserEvent::Hotkey(id) if self.pass_to_remote(id) => {}
            UserEvent::Hotkey(id) if self.registered_video.map(|h| h.id()) == Some(id) => self.video_key(el),
            UserEvent::Hotkey(_) => self.capture(el, false),
            UserEvent::TrayClick => {
                if self.rec.is_some() {
                    self.stop_recording(true); // a click on the tray icon while recording stops it
                } else {
                    self.capture(el, false);
                }
            }
            UserEvent::Recorded(r, keep) => self.recorded(el, r, keep),
            UserEvent::Remote(cmd) => match cmd.as_str() {
                "capture" => self.capture(el, false),
                "video" => self.video_key(el),
                // the settings window is open: the hotkey is being changed there
                "pause" => {
                    self.unregister_hotkey();
                    self.paused = true;
                }
                // settings were saved (or the window closed): read them again
                "reload" => {
                    self.paused = false;
                    self.s = Settings::load();
                    i18n::set_language(&self.s.language);
                    theme::refresh(&self.s.theme());
                    let menu = self.menu();
                    if let Some(tr) = self.tray.as_ref() {
                        tr.set_menu(Some(Box::new(menu)));
                        let _ = tr.set_tooltip(Some(t("Кадр")));
                    }
                    self.register_hotkey(el);
                }
                _ => {}
            },
            UserEvent::Menu(id) => {
                if Some(&id) == self.menu_shot.as_ref() {
                    self.capture(el, false);
                } else if Some(&id) == self.menu_video.as_ref() {
                    self.video_key(el);
                } else if Some(&id) == self.menu_settings.as_ref() {
                    self.open_window("settings");
                } else if Some(&id) == self.menu_history.as_ref() {
                    self.open_window("history");
                } else if Some(&id) == self.menu_full.as_ref() {
                    self.capture_full(el);
                } else if Some(&id) == self.menu_file.as_ref() {
                    self.upload_from_disk(el);
                } else if Some(&id) == self.menu_clip.as_ref() {
                    self.upload_from_clipboard(el);
                } else if Some(&id) == self.menu_add_dest.as_ref() {
                    self.open_window("settings");
                } else if let Some(d) = self.menu_dests.iter().find(|(m, _)| *m == id).map(|(_, d)| d.clone()) {
                    self.s.default_destination = d;
                    self.s.save();
                    self.refresh_tray();
                } else if Some(&id) == self.menu_update.as_ref() {
                    self.check_updates(el, true);
                } else if Some(&id) == self.menu_quit.as_ref() {
                    el.exit();
                }
            }
            UserEvent::Update(m) => self.update_event(el, m),
            UserEvent::Uploaded { toast, dest, result } => {
                self.uploads = self.uploads.saturating_sub(1);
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
                            self.toasts[i].buttons = vec![("copy", Click::Copy(url.clone()))];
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
        if let Some((r, ui)) = self.rec.as_mut() {
            if ui.owns(id) {
                match ui.event(id, ev) {
                    Some(rec_ui::Action::Pause) => {
                        r.set_paused(!r.paused());
                        ui.update(r.elapsed(), r.paused());
                    }
                    Some(rec_ui::Action::Stop) => self.stop_recording(true),
                    Some(rec_ui::Action::Discard) => self.stop_recording(false),
                    None => {}
                }
                return;
            }
        }
        if let Some(o) = self.overlay.as_mut() {
            if let Some(i) = o.owns(id) {
                o.event(i, ev);
                if let Some(out) = o.outcome.take() {
                    // the last colour and size are remembered for next time
                    if (o.pen.color, o.pen.size) != (self.s.pen_color(), self.s.pen_size()) {
                        self.s.set_pen(o.pen.color, o.pen.size);
                        self.s.save();
                    }
                    let to = o.upload_to.take();
                    self.overlay = None;
                    self.trim_at = Some(Instant::now() + std::time::Duration::from_millis(1500));
                    self.handle_outcome(el, out, to);
                }
                return;
            }
        }
        let cmd = self.toasts.iter_mut().find(|x| x.id() == id).and_then(|tst| tst.event(ev));
        if let Some(path) = cmd.as_deref().and_then(|c| c.strip_prefix("upload-video:")) {
            // videos go to Catbox when the usual place takes only pictures (ImgBB, Imgur)
            let dest = self.s.default_dest();
            let dest = if dest == settings::IMGBB || dest == settings::IMGUR { settings::CATBOX.to_string() } else { dest };
            let name = std::path::Path::new(path).file_name().map(|n| n.to_string_lossy().to_string()).unwrap_or_default();
            match std::fs::read(path) {
                Ok(data) => self.upload(el, data, name, None, Some(dest)),
                Err(e) => {
                    self.toast(el, &t("Не открылся файл"), &e.to_string(), None, Click::None, true, 10);
                }
            }
        }
        if cmd.as_deref() == Some("update-install") {
            // .deb / .rpm: download and install with the system's password dialog
            if let Some(r) = self.asked.take() {
                self.updating = true;
                let p = self.proxy.clone();
                std::thread::spawn(move || {
                    let msg = match updater::download(&r).and_then(|path| updater::install(&r, &path)) {
                        Ok(()) => Upd::Installed,
                        Err(e) => Upd::Failed(e),
                    };
                    let _ = p.send_event(UserEvent::Update(msg));
                });
            }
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
        // the settings window went away without saying so (closed by force): the hotkey comes back
        if self.paused {
            let gone = match self.window.as_mut() {
                Some(c) => !matches!(c.try_wait(), Ok(None)),
                None => true,
            };
            if gone {
                self.paused = false;
                self.register_hotkey(el);
            }
        }
        let now = Instant::now();
        if self.quit_at.map(|q| now >= q).unwrap_or(false) {
            el.exit();
            return;
        }
        // uploading files from the command line: done when the last notice has gone
        if self.files_mode {
            if self.uploads == 0 && self.toasts.iter().all(|x| x.closed || now >= x.until) {
                el.exit();
                return;
            }
        } else if now >= self.next_check {
            self.next_check = now + std::time::Duration::from_secs(6 * 3600);
            self.check_updates(el, false);
        }
        if self.pending.is_some() && now >= self.next_try {
            self.next_try = now + std::time::Duration::from_secs(30);
            self.install_when_idle(el);
        }
        for tst in self.toasts.iter_mut() {
            if !tst.closed && now >= tst.until {
                tst.close();
            }
        }
        let had = self.toasts.len();
        self.toasts.retain(|x| !x.closed);
        if had > 0 && self.toasts.is_empty() {
            self.trim_at = Some(now + std::time::Duration::from_millis(1500));
        }
        if self.trim_at.map(|t| now >= t).unwrap_or(false) && self.overlay.is_none() && self.rec.is_none() {
            self.trim_at = None;
            trim_memory(self.toasts.is_empty());
        }
        if self.tray_checks.first().map(|t| now >= *t).unwrap_or(false) {
            self.tray_checks.remove(0);
            if !self.tray_shown() {
                log::line("tray icon missing: adding it again");
                self.build_tray();
            }
        }
        if self.rereg_at.map(|t| now >= t).unwrap_or(false) {
            self.rereg_at = None;
            self.register_hotkey(el);
        }
        // recording: the panel's clock every half second; a broken recording (disk full…) stops itself
        if let Some((r, ui)) = self.rec.as_mut() {
            if r.failed() {
                self.stop_recording(true);
            } else if now >= self.rec_tick {
                ui.update(r.elapsed(), r.paused());
                self.rec_tick = now + std::time::Duration::from_millis(500);
            }
        }
        // wake for the next notice to close, the update check, a waiting install, or the paused hotkey
        let mut next = self.toasts.iter().map(|x| x.until).min().unwrap_or(self.next_check).min(self.next_check);
        if self.rec.is_some() {
            next = next.min(self.rec_tick);
        }
        if let Some(t) = self.rereg_at {
            next = next.min(t);
        }
        if let Some(t) = self.trim_at {
            next = next.min(t);
        }
        if let Some(t) = self.tray_checks.first() {
            next = next.min(*t);
        }
        if self.pending.is_some() {
            next = next.min(self.next_try);
        }
        if self.paused {
            next = next.min(now + std::time::Duration::from_secs(1));
        }
        if let Some(q) = self.quit_at {
            next = next.min(q);
        }
        el.set_control_flow(ControlFlow::WaitUntil(next));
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

fn hotkey(parts: (bool, bool, bool, bool, String)) -> Option<HotKey> {
    let (ctrl, alt, shift, meta, key) = parts;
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

/// Prints a picture: Windows' own "print pictures" dialog; on macOS and Linux the default printer (CUPS).
fn print_file(path: &std::path::Path) -> Result<(), String> {
    #[cfg(windows)]
    {
        use windows::core::HSTRING;
        use windows::Win32::UI::Shell::ShellExecuteW;
        use windows::Win32::UI::WindowsAndMessaging::SW_SHOWNORMAL;
        let r = unsafe { ShellExecuteW(None, &HSTRING::from("print"), &HSTRING::from(path.as_os_str()), None, None, SW_SHOWNORMAL) };
        if r.0 as isize > 32 { Ok(()) } else { Err(format!("error {}", r.0 as isize)) }
    }
    #[cfg(not(windows))]
    {
        let out = std::process::Command::new("lp").arg(path).output().map_err(|e| e.to_string())?;
        if out.status.success() { Ok(()) } else { Err(String::from_utf8_lossy(&out.stderr).trim().to_string()) }
    }
}

/// Gives memory back to the system after a screenshot, a recording or the last notice: the rasterised letters go
/// (no window shows text now), the heap returns its free blocks, and on Windows the working set is emptied, so
/// Kadr waiting in the tray takes almost nothing (the pages come back by themselves when they are needed).
fn trim_memory(no_text_on_screen: bool) {
    if no_text_on_screen {
        gfx::forget_glyphs();
    }
    #[cfg(windows)]
    unsafe {
        use windows_sys::Win32::System::Memory::{GetProcessHeap, HeapCompact};
        use windows_sys::Win32::System::ProcessStatus::K32EmptyWorkingSet;
        use windows_sys::Win32::System::Threading::GetCurrentProcess;
        HeapCompact(GetProcessHeap(), 0);
        K32EmptyWorkingSet(GetCurrentProcess());
    }
}

/// The tray icon; while a video records it carries a red dot (the area has no outline then).
fn tray_picture(recording: bool) -> Option<tray_icon::Icon> {
    let mut img = image::load_from_memory(include_bytes!("../../icons/kadr-32.png")).ok()?.to_rgba8();
    if recording {
        let (w, h) = (img.width() as f32, img.height() as f32);
        let r = w * 0.27;
        let (cx, cy) = (w - r - 0.5, h - r - 0.5);
        for (x, y, px) in img.enumerate_pixels_mut() {
            let d = ((x as f32 + 0.5 - cx).powi(2) + (y as f32 + 0.5 - cy).powi(2)).sqrt();
            if d <= r + 1.5 {
                // a white ring, then the red dot, smooth at the edge
                let (c, a) = if d <= r { ([229u8, 57, 53], (r + 0.5 - d).clamp(0.0, 1.0)) } else { ([255u8, 255, 255], (r + 1.5 - d).clamp(0.0, 1.0)) };
                let k = a;
                for i in 0..3 {
                    px[i] = (c[i] as f32 * k + px[i] as f32 * (1.0 - k)) as u8;
                }
                px[3] = ((255.0 * k) + px[3] as f32 * (1.0 - k)) as u8;
            }
        }
    }
    tray_icon::Icon::from_rgba(img.as_raw().clone(), img.width(), img.height()).ok()
}
