//! The settings and history windows (egui). They run as their own process — `kadr --settings` and
//! `kadr --history` — so the tray app's event loop stays simple; when settings are saved the running copy is
//! told to read them again.

use std::sync::mpsc::{channel, Receiver};
use std::sync::Arc;
use std::time::Duration;

use eframe::egui::{self, Color32, RichText, TextureHandle, Vec2};
use serde_json::{Map, Value};

use crate::history::{self, Item};
use crate::i18n::{self, f, t};
use crate::instance;
use crate::settings::{Settings, Uploader, CATBOX, IMGBB, IMGUR};
use crate::system;

fn options(title: &str, size: [f32; 2]) -> eframe::NativeOptions {
    let mut vp = egui::ViewportBuilder::default().with_title(title).with_inner_size(size).with_min_inner_size([size[0] * 0.7, size[1] * 0.6]);
    if let Ok(img) = image::load_from_memory(include_bytes!("../../icons/kadr-48.png")) {
        let img = img.to_rgba8();
        vp = vp.with_icon(egui::IconData { width: img.width(), height: img.height(), rgba: img.into_raw() });
    }
    eframe::NativeOptions { viewport: vp, centered: true, ..Default::default() }
}

/// The same system font as the overlay first, egui's own fonts after it for anything it lacks.
fn setup(ctx: &egui::Context) {
    let mut fonts = egui::FontDefinitions::default();
    if let Some(bytes) = crate::gfx::font_candidates().iter().find_map(|p| std::fs::read(p).ok()) {
        fonts.font_data.insert("system".into(), Arc::new(egui::FontData::from_owned(bytes)));
        for fam in [egui::FontFamily::Proportional, egui::FontFamily::Monospace] {
            if let Some(list) = fonts.families.get_mut(&fam) {
                let at = if fam == egui::FontFamily::Monospace { list.len().min(1) } else { 0 };
                list.insert(at, "system".into());
            }
        }
    }
    ctx.set_fonts(fonts);
    apply_theme(ctx, &crate::settings::Settings::load().theme());
    ctx.global_style_mut(|s| {
        s.spacing.item_spacing = egui::vec2(8.0, 6.0);
        s.spacing.button_padding = egui::vec2(10.0, 4.0);
        for (_, font) in s.text_styles.iter_mut() {
            font.size = (font.size * 1.08).round();
        }
    });
}

pub fn run(which: &str) {
    match which {
        "history" => {
            let _ = eframe::run_native(
                "kadr-history",
                options(&t("Кадр — история загрузок"), [760.0, 520.0]),
                Box::new(|cc| {
                    setup(&cc.egui_ctx);
                    Ok(Box::new(HistoryApp::new()))
                }),
            );
        }
        _ => {
            // while this window is open the screenshot hotkey must not fire (it is being changed here)
            instance::signal("pause");
            let _ = eframe::run_native(
                "kadr-settings",
                options(&t("Кадр — настройки"), [940.0, 860.0]),
                Box::new(|cc| {
                    setup(&cc.egui_ctx);
                    Ok(Box::new(SettingsApp::new()))
                }),
            );
            instance::signal("reload");
        }
    }
}

/// The windows follow Kadr's theme setting (the system's by default).
fn apply_theme(ctx: &egui::Context, theme: &str) {
    ctx.set_theme(match theme {
        "light" => egui::ThemePreference::Light,
        "dark" => egui::ThemePreference::Dark,
        _ => egui::ThemePreference::System,
    });
}

fn hint(ui: &mut egui::Ui, text: &str) {
    ui.add(egui::Label::new(RichText::new(text).size(12.0).color(ui.visuals().weak_text_color())).wrap());
}

fn group(ui: &mut egui::Ui, title: &str, body: impl FnOnce(&mut egui::Ui)) {
    egui::Frame::group(ui.style()).inner_margin(egui::Margin::same(10)).show(ui, |ui| {
        ui.set_width(ui.available_width());
        ui.label(RichText::new(title).strong());
        ui.add_space(2.0);
        body(ui);
    });
    ui.add_space(8.0);
}

// ---------------- settings ----------------

struct Edit {
    index: Option<usize>,
    u: Uploader,
    headers: String,
    args: String,
    binary: bool,
    test: Option<Receiver<Result<String, String>>>,
    result: Option<(bool, String)>,
}

impl Edit {
    fn new(index: Option<usize>, u: Uploader) -> Edit {
        let lines = |m: &Map<String, Value>, sep: &str| m.iter().map(|(k, v)| format!("{k}{sep}{}", v.as_str().map(str::to_string).unwrap_or_else(|| v.to_string()))).collect::<Vec<_>>().join("\n");
        Edit {
            index,
            headers: lines(&u.headers, ": "),
            args: lines(&u.arguments, "="),
            binary: u.body.eq_ignore_ascii_case("binary"),
            u,
            test: None,
            result: None,
        }
    }

    /// The form's text fields back into the uploader.
    fn built(&self) -> Uploader {
        let mut u = self.u.clone();
        let parse = |text: &str, sep: char| {
            let mut m = Map::new();
            for line in text.lines() {
                if let Some((k, v)) = line.split_once(sep) {
                    if !k.trim().is_empty() {
                        m.insert(k.trim().to_string(), Value::String(v.trim().to_string()));
                    }
                }
            }
            m
        };
        u.headers = parse(&self.headers, ':');
        u.arguments = parse(&self.args, '=');
        u.body = if self.binary { "Binary".into() } else { "MultipartFormData".into() };
        if u.request_method.trim().is_empty() {
            u.request_method = "POST".into();
        }
        if u.file_form_name.trim().is_empty() && !self.binary {
            u.file_form_name = "file".into();
        }
        u.name = if u.name.trim().is_empty() { t("Мой сервис") } else { u.name.trim().to_string() };
        u
    }
}

struct SettingsApp {
    s: Settings,
    lang: usize,
    hotkey: String,
    capturing: bool,
    video_on: bool,
    video_key: String,
    capturing_video: bool,
    video_sys: bool,
    video_mic: bool,
    video_fps: u32,
    video_folder: String,
    autostart: bool,
    autostart_was: bool,
    send_to: bool,
    send_to_was: bool,
    proxy_mode: String,
    proxy_addr: String,
    proxy_user: String,
    /// Typed in this window; empty = keep the stored password.
    proxy_pass: String,
    proxy_test: Option<std::sync::mpsc::Receiver<Result<(), String>>>,
    proxy_result: Option<(bool, String)>,
    selected: Option<usize>,
    edit: Option<Edit>,
    confirm_delete: Option<usize>,
    message: Option<String>,
}

impl SettingsApp {
    fn new() -> SettingsApp {
        let s = Settings::load();
        let lang = i18n::index();
        let auto = system::autostart();
        SettingsApp {
            hotkey: s.hotkey_text(),
            video_on: s.video_hotkey_on(),
            video_key: s.video_hotkey_text(),
            capturing_video: false,
            video_sys: s.video_sys(),
            video_mic: s.video_mic(),
            video_fps: s.video_fps(),
            video_folder: s.video_folder(),
            proxy_mode: s.extra.get("ProxyMode").and_then(|v| v.as_str()).filter(|m| ["none", "custom"].contains(m)).unwrap_or("system").to_string(),
            proxy_addr: s.extra.get("ProxyAddress").and_then(|v| v.as_str()).unwrap_or("").to_string(),
            proxy_user: s.extra.get("ProxyUser").and_then(|v| v.as_str()).unwrap_or("").to_string(),
            proxy_pass: String::new(),
            proxy_test: None,
            proxy_result: None,
            send_to: send_to_now(),
            send_to_was: send_to_now(),
            s,
            lang,
            capturing: false, autostart: auto, autostart_was: auto, selected: None, edit: None, confirm_delete: None, message: None }
    }

    fn unique_name(&self, name: &str, skip: Option<usize>) -> String {
        let mut n = if name.trim().is_empty() { t("Мой сервис") } else { name.trim().to_string() };
        if [CATBOX, IMGUR, IMGBB].contains(&n.as_str()) {
            n += &t(" (свой)");
        }
        let taken = |c: &str| self.s.uploaders.iter().enumerate().any(|(i, u)| Some(i) != skip && u.name == c);
        if !taken(&n) {
            return n;
        }
        (2..).map(|i| format!("{n} {i}")).find(|c| !taken(c)).unwrap_or(n)
    }

    fn import(&mut self) {
        let Some(files) = rfd::FileDialog::new().add_filter(t("Настройки ShareX"), &["sxcu"]).add_filter("JSON", &["json"]).add_filter(t("Все файлы"), &["*"]).pick_files() else { return };
        let mut errors = Vec::new();
        for file in files {
            let name = file.file_name().map(|n| n.to_string_lossy().to_string()).unwrap_or_default();
            let parsed = std::fs::read_to_string(&file).map_err(|e| e.to_string()).and_then(|text| serde_json::from_str::<Uploader>(text.trim_start_matches('\u{feff}')).map_err(|e| e.to_string()));
            match parsed {
                Ok(mut u) if !u.request_url.trim().is_empty() => {
                    if u.name.trim().is_empty() {
                        u.name = file.file_stem().map(|n| n.to_string_lossy().to_string()).unwrap_or_default();
                    }
                    u.name = self.unique_name(&u.name, None);
                    self.s.uploaders.push(u);
                }
                Ok(_) => errors.push(format!("{name}: {}", t("в файле нет адреса загрузки (RequestURL)"))),
                Err(e) => errors.push(format!("{name}: {e}")),
            }
        }
        if !errors.is_empty() {
            self.message = Some(format!("{}\n\n{}", t("Не всё удалось импортировать:"), errors.join("\n")));
        }
    }

    fn save(&mut self, ctx: &egui::Context) {
        let (ctrl, alt, shift, meta, key) = parts(&self.hotkey);
        let free_key = key.starts_with('F') && key.len() > 1 || ["PgUp", "PgDown", "Print", "Ins", "Pause", "ScrollLock", "Home", "End"].contains(&key.as_str());
        if self.s.hook_print_screen && !(ctrl || alt || shift || meta || free_key) {
            self.message = Some(f("Сочетание «{0}» мешало бы печатать. Добавь Ctrl, Alt или Shift (например Shift+PageUp) или возьми F1–F12, PrtScn, Pause, Insert, PageUp.", &[&self.hotkey]));
            return;
        }
        {
            if self.video_on && self.s.hook_print_screen && parts(&self.video_key) == parts(&self.hotkey) {
                self.message = Some(t("Для снимка и для видео нужны разные сочетания клавиш."));
                return;
            }
            self.s.set_video_hotkey(self.video_on, &self.video_key);
            self.s.set_video_sound(self.video_sys, self.video_mic);
            self.s.extra.insert("VideoFps".into(), Value::from(self.video_fps));
            self.s.extra.insert("VideoFolder".into(), Value::String(self.video_folder.trim().to_string()));
        }
        if self.proxy_mode == "custom" && crate::upload::proxy_url(&self.proxy_addr).is_none() {
            self.message = Some(t("Адрес прокси не похож на настоящий. Пример: 192.168.1.10:8080"));
            return;
        }
        self.apply_proxy();
        self.s.set_hotkey(&self.hotkey);
        self.s.language = i18n::codes()[self.lang].to_string();
        self.s.save();
        #[cfg(windows)]
        if self.send_to != self.send_to_was {
            if let Err(e) = crate::win_extra::set_send_to(self.send_to) {
                self.message = Some(format!("{} {e}", t("Не удалось изменить меню «Отправить»:")));
                return;
            }
        }
        if self.autostart != self.autostart_was {
            if let Err(e) = system::set_autostart(self.autostart) {
                self.message = Some(format!("{} {e}", t("Не удалось настроить автозапуск:")));
                return;
            }
        }
        ctx.send_viewport_cmd(egui::ViewportCommand::Close);
    }

    fn general(&mut self, ui: &mut egui::Ui) {
        group(ui, &t("Общее"), |ui| {
            ui.horizontal(|ui| {
                ui.label(t("Язык:"));
                egui::ComboBox::from_id_salt("lang").selected_text(i18n::NAMES[self.lang]).show_ui(ui, |ui| {
                    for (i, n) in i18n::NAMES.iter().enumerate() {
                        ui.selectable_value(&mut self.lang, i, *n);
                    }
                });
            });
            ui.horizontal(|ui| {
                ui.label(t("Тема:"));
                let names = [("system", t("Как в системе")), ("light", t("Светлая")), ("dark", t("Тёмная"))];
                let mut cur = self.s.theme();
                let shown = names.iter().find(|(m, _)| *m == cur).map(|(_, n)| n.clone()).unwrap_or_default();
                egui::ComboBox::from_id_salt("theme").selected_text(shown).show_ui(ui, |ui| {
                    for (m, n) in &names {
                        ui.selectable_value(&mut cur, m.to_string(), n.clone());
                    }
                });
                if cur != self.s.theme() {
                    self.s.extra.insert("Theme".into(), Value::String(cur.clone()));
                    apply_theme(ui.ctx(), &cur);
                }
            });
            ui.horizontal(|ui| {
                ui.checkbox(&mut self.s.hook_print_screen, t("Снимок по сочетанию клавиш:"));
                key_field(ui, self.s.hook_print_screen, &mut self.capturing, &mut self.hotkey);
            });
            hint(ui, &t("Щёлкни в поле и нажми нужное сочетание, например Shift+PageUp. Пока открыто это окно, сочетание не срабатывает."));
            // Wayland outside GNOME: the shortcut is set by hand in the system settings
            #[cfg(target_os = "linux")]
            if crate::capture_linux::wayland() && !crate::linux_keys::gnome() {
                hint(ui, &t("wayland.hotkey"));
                let mut cmd = crate::linux_keys::command("--capture");
                ui.add(egui::TextEdit::singleline(&mut cmd).font(egui::TextStyle::Monospace).desired_width(f32::INFINITY));
            }
            let auto = if cfg!(windows) { t("Запускать Кадр вместе с Windows") } else { t("Запускать Кадр вместе с системой") };
            ui.checkbox(&mut self.autostart, auto);
            if cfg!(windows) {
                ui.checkbox(&mut self.send_to, t("Пункт «Кадр (загрузить)» в меню «Отправить» для картинок"));
                let mut pass = self.s.pass_keys_to_remote();
                if ui.checkbox(&mut pass, t("Отдавать клавиши удалённому рабочему столу, когда его окно впереди")).changed() {
                    self.s.extra.insert("PassKeysToRemote".into(), Value::Bool(pass));
                }
                hint(ui, &t("RDP, AnyDesk, TeamViewer, RustDesk, виртуальные машины: снимок сделает программа на том компьютере."));
            }
            ui.checkbox(&mut self.s.show_notifications, t("Показывать уведомления (об ошибках — всегда)"));
            let mut auto = self.s.auto_update();
            if ui.checkbox(&mut auto, t("Обновляться автоматически")).changed() {
                self.s.extra.insert("AutoUpdate".into(), Value::Bool(auto));
            }
        });
    }

    /// The proxy fields into the settings (the password into the keychain / encrypted).
    fn apply_proxy(&mut self) {
        self.s.extra.insert("ProxyMode".into(), Value::String(self.proxy_mode.clone()));
        self.s.extra.insert("ProxyAddress".into(), Value::String(self.proxy_addr.trim().to_string()));
        let user_changed = self.s.extra.get("ProxyUser").and_then(|v| v.as_str()).unwrap_or("") != self.proxy_user.trim();
        self.s.extra.insert("ProxyUser".into(), Value::String(self.proxy_user.trim().to_string()));
        if !self.proxy_pass.is_empty() || (user_changed && self.proxy_user.trim().is_empty()) {
            crate::secret::set_proxy_password(&mut self.s, &self.proxy_pass.clone());
        }
    }

    fn proxy(&mut self, ui: &mut egui::Ui) {
        if let Some(rx) = &self.proxy_test {
            if let Ok(r) = rx.try_recv() {
                self.proxy_result = Some(match r {
                    Ok(()) => (true, t("Работает!")),
                    Err(e) => (false, format!("{} {e}", t("Не получилось:"))),
                });
                self.proxy_test = None;
            } else {
                ui.ctx().request_repaint_after(Duration::from_millis(200));
            }
        }
        group(ui, &t("Прокси для загрузки"), |ui| {
            ui.horizontal(|ui| {
                ui.label(t("Прокси:"));
                let system = if cfg!(windows) { t("Как в Windows") } else { t("Как в системе") };
                let names = [("system", system), ("none", t("Без прокси")), ("custom", t("Свой прокси"))];
                let cur = names.iter().find(|(m, _)| *m == self.proxy_mode).map(|(_, n)| n.clone()).unwrap_or_default();
                egui::ComboBox::from_id_salt("proxy").selected_text(cur).show_ui(ui, |ui| {
                    for (m, n) in &names {
                        ui.selectable_value(&mut self.proxy_mode, m.to_string(), n.clone());
                    }
                });
                let testing = self.proxy_test.is_some();
                if ui.add_enabled(!testing, egui::Button::new(if testing { t("Проверяю…") } else { t("Проверить") })).clicked() {
                    let mut s = self.s.clone();
                    let (mode, addr, user, pass) = (self.proxy_mode.clone(), self.proxy_addr.clone(), self.proxy_user.clone(), self.proxy_pass.clone());
                    s.extra.insert("ProxyMode".into(), Value::String(mode));
                    s.extra.insert("ProxyAddress".into(), Value::String(addr));
                    s.extra.insert("ProxyUser".into(), Value::String(user));
                    if !pass.is_empty() {
                        s.extra.insert("ProxyPasswordFallback".into(), Value::String(pass));
                        s.extra.remove("ProxyPassword");
                    }
                    let (tx, rx) = channel();
                    self.proxy_test = Some(rx);
                    self.proxy_result = None;
                    let ctx = ui.ctx().clone();
                    std::thread::spawn(move || {
                        let _ = tx.send(crate::upload::proxy_check(&s));
                        ctx.request_repaint();
                    });
                }
            });
            let custom = self.proxy_mode == "custom";
            egui::Grid::new("proxy-grid").num_columns(2).spacing([8.0, 6.0]).show(ui, |ui| {
                ui.label(t("Адрес:"));
                ui.add_enabled(custom, egui::TextEdit::singleline(&mut self.proxy_addr).hint_text("192.168.1.10:8080").desired_width(240.0));
                ui.end_row();
                ui.label(t("Логин:"));
                ui.add_enabled(custom, egui::TextEdit::singleline(&mut self.proxy_user).desired_width(240.0));
                ui.end_row();
                ui.label(t("Пароль:"));
                ui.add_enabled(custom, egui::TextEdit::singleline(&mut self.proxy_pass).password(true).hint_text("••••••").desired_width(240.0));
                ui.end_row();
            });
            if let Some((ok, text)) = &self.proxy_result {
                let c = if *ok { Color32::from_rgb(46, 160, 67) } else { Color32::from_rgb(220, 60, 50) };
                ui.add(egui::Label::new(RichText::new(text).color(c)).wrap());
            }
            hint(ui, &t("Например 192.168.1.10:8080. Логин и пароль — если прокси их просит; пароль хранится зашифрованным."));
            if !cfg!(windows) {
                hint(ui, &t("Пароль хранится в связке ключей системы."));
            }
        });
    }

    /// Windows only for now: the Rust version records videos there.
    fn video(&mut self, ui: &mut egui::Ui) {
        group(ui, &t("Запись видео"), |ui| {
            ui.horizontal(|ui| {
                ui.checkbox(&mut self.video_on, t("Начать и остановить:"));
                key_field(ui, self.video_on, &mut self.capturing_video, &mut self.video_key);
            });
            ui.horizontal(|ui| {
                ui.label(t("Звук:"));
                ui.checkbox(&mut self.video_sys, t("Звук компьютера"));
                ui.checkbox(&mut self.video_mic, t("Микрофон"));
            });
            ui.horizontal(|ui| {
                ui.label(t("Кадров в секунду:"));
                egui::ComboBox::from_id_salt("fps").selected_text(self.video_fps.to_string()).show_ui(ui, |ui| {
                    for n in [15u32, 30, 60] {
                        ui.selectable_value(&mut self.video_fps, n, n.to_string());
                    }
                });
            });
            ui.horizontal(|ui| {
                ui.label(t("Папка:"));
                let browse = t("Обзор…");
                let bw = ui.fonts_mut(|fo| fo.layout_no_wrap(browse.clone(), egui::TextStyle::Button.resolve(ui.style()), Color32::WHITE).size().x) + 32.0;
                ui.add(egui::TextEdit::singleline(&mut self.video_folder).desired_width(ui.available_width() - bw));
                if ui.button(browse).clicked() {
                    if let Some(d) = rfd::FileDialog::new().set_title(t("Куда сохранять видео")).set_directory(&self.video_folder).pick_folder() {
                        self.video_folder = d.to_string_lossy().to_string();
                    }
                }
            });
            hint(ui, &t("Видео сохраняется в MP4. Звук и микрофон можно включить и перед записью, на панели выбора области."));
        });
    }

    fn saving(&mut self, ui: &mut egui::Ui) {
        group(ui, &t("Сохранение"), |ui| {
            ui.horizontal(|ui| {
                ui.label(t("Папка:"));
                let browse = t("Обзор…");
                let bw = ui.fonts_mut(|fo| fo.layout_no_wrap(browse.clone(), egui::TextStyle::Button.resolve(ui.style()), Color32::WHITE).size().x) + 32.0;
                ui.add(egui::TextEdit::singleline(&mut self.s.save_folder).desired_width(ui.available_width() - bw));
                if ui.button(browse).clicked() {
                    if let Some(d) = rfd::FileDialog::new().set_title(t("Куда сохранять снимки")).set_directory(&self.s.save_folder).pick_folder() {
                        self.s.save_folder = d.to_string_lossy().to_string();
                    }
                }
            });
            ui.horizontal(|ui| {
                ui.label(t("Формат:"));
                egui::ComboBox::from_id_salt("fmt").selected_text(if self.s.jpeg() { "JPG" } else { "PNG" }).show_ui(ui, |ui| {
                    ui.selectable_value(&mut self.s.image_format, "png".to_string(), "PNG");
                    ui.selectable_value(&mut self.s.image_format, "jpg".to_string(), "JPG");
                });
                if self.s.jpeg() {
                    ui.label(t("Качество JPG:"));
                    ui.add(egui::Slider::new(&mut self.s.jpeg_quality, 50..=100));
                }
            });
            let mut ask = self.s.ask_file_name();
            if ui.checkbox(&mut ask, t("Спрашивать имя файла при сохранении (Ctrl+S)")).changed() {
                self.s.extra.insert("AskFileName".into(), Value::Bool(ask));
            }
            hint(ui, &t("Для сохранения и загрузки снимков. PNG — без потерь, JPG — файл меньше."));
        });
    }

    fn uploading(&mut self, ui: &mut egui::Ui) {
        group(ui, &t("Загрузка"), |ui| {
            ui.horizontal(|ui| {
                ui.label(t("Куда загружать по умолчанию:"));
                let dests = self.s.destinations();
                let cur = self.s.default_dest();
                egui::ComboBox::from_id_salt("dest").selected_text(cur).show_ui(ui, |ui| {
                    for d in dests {
                        ui.selectable_value(&mut self.s.default_destination, d.clone(), d);
                    }
                });
            });
            ui.checkbox(&mut self.s.copy_link, t("Копировать ссылку после загрузки"));
            ui.checkbox(&mut self.s.open_in_browser, t("Открывать ссылку в браузере"));
            let ready: Vec<String> = self.s.destinations().into_iter().filter(|d| [CATBOX, IMGUR, IMGBB].contains(&d.as_str())).collect();
            hint(ui, &f("Работают сразу, без регистрации: {0}.", &[&ready.join(", ")]));
        });
        group(ui, &t("Свои сервисы для загрузки"), |ui| {
            ui.horizontal(|ui| {
                egui::Frame::new().stroke(ui.visuals().widgets.noninteractive.bg_stroke).inner_margin(egui::Margin::same(4)).show(ui, |ui| {
                    ui.set_width(ui.available_width() - 130.0);
                    ui.set_min_height(110.0);
                    egui::ScrollArea::vertical().max_height(110.0).show(ui, |ui| {
                        let mut open = None;
                        for (i, u) in self.s.uploaders.iter().enumerate() {
                            let host = ureq::http::Uri::try_from(u.request_url.as_str()).ok().and_then(|x| x.host().map(str::to_string)).unwrap_or_else(|| t("адрес не указан"));
                            let r = ui.selectable_label(self.selected == Some(i), format!("{}  —  {}", u.name, host));
                            if r.clicked() {
                                self.selected = Some(i);
                            }
                            if r.double_clicked() {
                                open = Some(i);
                            }
                        }
                        if let Some(i) = open {
                            self.edit = Some(Edit::new(Some(i), self.s.uploaders[i].clone()));
                        }
                    });
                });
                ui.vertical(|ui| {
                    let w = egui::vec2(118.0, 0.0);
                    if ui.add(egui::Button::new(t("Добавить…")).min_size(w)).clicked() {
                        let u = Uploader { name: self.unique_name(&t("Мой сервис"), None), request_method: "POST".into(), body: "MultipartFormData".into(), file_form_name: "file".into(), ..Default::default() };
                        self.edit = Some(Edit::new(None, u));
                    }
                    let has = self.selected.filter(|i| *i < self.s.uploaders.len());
                    if ui.add_enabled(has.is_some(), egui::Button::new(t("Изменить…")).min_size(w)).clicked() {
                        let i = has.unwrap();
                        self.edit = Some(Edit::new(Some(i), self.s.uploaders[i].clone()));
                    }
                    if ui.add_enabled(has.is_some(), egui::Button::new(t("Удалить")).min_size(w)).clicked() {
                        self.confirm_delete = has;
                    }
                    if ui.add(egui::Button::new(t("Импорт .sxcu…")).min_size(w)).clicked() {
                        self.import();
                    }
                });
            });
            hint(ui, &t("Любой сайт, который принимает картинку по HTTP: свой сервер, Catbox, ImgBB, Zipline и т. п. Готовые настройки ShareX (.sxcu) можно импортировать."));
        });
    }

    fn edit_window(&mut self, ctx: &egui::Context) {
        let Some(e) = self.edit.as_mut() else { return };
        let mut close = false;
        let mut save = false;
        if let Some(rx) = &e.test {
            if let Ok(r) = rx.try_recv() {
                e.result = Some(match r {
                    Ok(url) => (true, format!("{} {url}", t("Работает! Ссылка:"))),
                    Err(msg) => (false, format!("{} {msg}", t("Не получилось:"))),
                });
                e.test = None;
            } else {
                ctx.request_repaint_after(Duration::from_millis(200));
            }
        }
        egui::Modal::new(egui::Id::unique("uploader")).show(ctx, |ui| {
            ui.set_width(560.0);
            ui.heading(t("Свой сервис для загрузки"));
            ui.add_space(6.0);
            egui::Grid::new("up").num_columns(2).spacing([10.0, 6.0]).show(ui, |ui| {
                let wide = 400.0;
                ui.label(t("Название:"));
                ui.add(egui::TextEdit::singleline(&mut e.u.name).desired_width(wide));
                ui.end_row();
                ui.label(t("Адрес загрузки:"));
                ui.add(egui::TextEdit::singleline(&mut e.u.request_url).desired_width(wide).hint_text("https://example.com/upload"));
                ui.end_row();
                ui.label(t("Метод:"));
                egui::ComboBox::from_id_salt("method").selected_text(if e.u.request_method.is_empty() { "POST".to_string() } else { e.u.request_method.clone() }).show_ui(ui, |ui| {
                    for m in ["POST", "PUT", "PATCH"] {
                        ui.selectable_value(&mut e.u.request_method, m.to_string(), m);
                    }
                });
                ui.end_row();
                ui.label(t("Как отправлять:"));
                ui.horizontal(|ui| {
                    ui.radio_value(&mut e.binary, false, t("Форма (MultipartFormData)"));
                    ui.radio_value(&mut e.binary, true, t("Файл целиком (Binary)"));
                });
                ui.end_row();
                ui.label(t("Имя поля с файлом:"));
                ui.add_enabled(!e.binary, egui::TextEdit::singleline(&mut e.u.file_form_name).desired_width(wide));
                ui.end_row();
                ui.label(t("Заголовки:"));
                ui.vertical(|ui| {
                    ui.add(egui::TextEdit::multiline(&mut e.headers).desired_rows(2).desired_width(wide).font(egui::TextStyle::Monospace));
                    hint(ui, &t("По строке: Имя: значение. Например  Authorization: Bearer ключ"));
                });
                ui.end_row();
                ui.label(t("Доп. поля формы:"));
                ui.vertical(|ui| {
                    ui.add_enabled(!e.binary, egui::TextEdit::multiline(&mut e.args).desired_rows(2).desired_width(wide).font(egui::TextStyle::Monospace));
                    hint(ui, &t("По строке: имя=значение. Например  reqtype=fileupload"));
                });
                ui.end_row();
                ui.label(t("Ссылка в ответе:"));
                ui.vertical(|ui| {
                    ui.add(egui::TextEdit::singleline(&mut e.u.url).desired_width(wide));
                    hint(ui, &t("Пусто — сервер отвечает просто ссылкой. Если отвечает JSON: {json:data.url} или {json:files[0].url}. Ещё можно {regex:https?://\\S+}."));
                });
                ui.end_row();
                ui.label(t("Ссылка удаления:"));
                ui.vertical(|ui| {
                    ui.add(egui::TextEdit::singleline(&mut e.u.deletion_url).desired_width(wide));
                    hint(ui, &t("Необязательно. Так же, например {json:data.delete_url}."));
                });
                ui.end_row();
            });
            if let Some((ok, text)) = &e.result {
                ui.add_space(4.0);
                let c = if *ok { Color32::from_rgb(46, 160, 67) } else { Color32::from_rgb(220, 60, 50) };
                ui.add(egui::Label::new(RichText::new(text).color(c)).wrap());
            }
            ui.add_space(8.0);
            ui.horizontal(|ui| {
                let testing = e.test.is_some();
                if ui.add_enabled(!testing, egui::Button::new(if testing { t("Проверяю…") } else { t("Проверить") })).clicked() {
                    let u = e.built();
                    if u.request_url.trim().is_empty() {
                        e.result = Some((false, t("Сначала укажи адрес загрузки.")));
                    } else {
                        let (tx, rx) = channel();
                        e.test = Some(rx);
                        e.result = None;
                        let ctx2 = ctx.clone();
                        std::thread::spawn(move || {
                            let mut s = Settings::load();
                            let name = format!("{} test", u.name);
                            let mut u = u;
                            u.name = name.clone();
                            s.uploaders.push(u);
                            let _ = tx.send(crate::upload::upload(&s, &name, &test_png(), "kadr-test.png").map(|d| d.url));
                            ctx2.request_repaint();
                        });
                    }
                }
                ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                    if ui.button(t("Отмена")).clicked() {
                        close = true;
                    }
                    if ui.button(t("Сохранить")).clicked() {
                        save = true;
                    }
                });
            });
        });
        if save {
            let mut u = e.built();
            let idx = e.index;
            u.name = self.unique_name(&u.name, idx);
            match idx {
                Some(i) if i < self.s.uploaders.len() => {
                    // keep the default destination pointing at it after a rename
                    if self.s.default_destination == self.s.uploaders[i].name {
                        self.s.default_destination = u.name.clone();
                    }
                    self.s.uploaders[i] = u;
                }
                _ => {
                    self.s.uploaders.push(u);
                    self.selected = Some(self.s.uploaders.len() - 1);
                }
            }
            close = true;
        }
        if close {
            self.edit = None;
        }
    }
}

impl eframe::App for SettingsApp {
    fn ui(&mut self, ui: &mut egui::Ui, _frame: &mut eframe::Frame) {
        let ctx = ui.ctx().clone();
        egui::Panel::bottom("buttons").resizable(false).show(ui, |ui| {
            ui.add_space(6.0);
            ui.horizontal(|ui| {
                ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                    if ui.button(t("Отмена")).clicked() {
                        ctx.send_viewport_cmd(egui::ViewportCommand::Close);
                    }
                    if ui.add(egui::Button::new(RichText::new(t("Сохранить")).strong())).clicked() {
                        self.save(&ctx);
                    }
                });
            });
            ui.add_space(4.0);
        });
        egui::CentralPanel::default().show(ui, |ui| {
            egui::ScrollArea::vertical().show(ui, |ui| {
                ui.columns(2, |cols| {
                    self.uploading(&mut cols[0]);
                    self.proxy(&mut cols[0]);
                    self.saving(&mut cols[1]);
                    self.general(&mut cols[1]);
                    self.video(&mut cols[1]);
                });
            });
        });
        self.edit_window(&ctx);
        if let Some(i) = self.confirm_delete {
            let name = self.s.uploaders.get(i).map(|u| u.name.clone()).unwrap_or_default();
            let mut answer = None;
            egui::Modal::new(egui::Id::unique("del")).show(&ctx, |ui| {
                ui.label(f("Удалить сервис «{0}»?", &[&name]));
                ui.add_space(8.0);
                ui.horizontal(|ui| {
                    if ui.button(t("Удалить")).clicked() {
                        answer = Some(true);
                    }
                    if ui.button(t("Отмена")).clicked() {
                        answer = Some(false);
                    }
                });
            });
            if let Some(yes) = answer {
                if yes && i < self.s.uploaders.len() {
                    self.s.uploaders.remove(i);
                    self.selected = None;
                }
                self.confirm_delete = None;
            }
        }
        if let Some(msg) = self.message.clone() {
            egui::Modal::new(egui::Id::unique("msg")).show(&ctx, |ui| {
                ui.set_max_width(480.0);
                ui.add(egui::Label::new(msg).wrap());
                ui.add_space(8.0);
                if ui.button("OK").clicked() {
                    self.message = None;
                }
            });
        }
    }
}

fn send_to_now() -> bool {
    #[cfg(windows)]
    {
        crate::win_extra::send_to()
    }
    #[cfg(not(windows))]
    {
        false
    }
}

/// A button that shows a hotkey; click it, then press the new keys (Esc keeps the old ones).
fn key_field(ui: &mut egui::Ui, enabled: bool, capturing: &mut bool, text: &mut String) {
    let label = if *capturing { format!("{}…", t("Нажми")) } else { text.clone() };
    let b = ui.add_enabled(enabled, egui::Button::new(RichText::new(label).monospace()).selected(*capturing).min_size(egui::vec2(140.0, 0.0)));
    if b.clicked() {
        *capturing = !*capturing;
    }
    if !*capturing {
        return;
    }
    ui.input(|i| {
        for ev in &i.events {
            if let egui::Event::Key { key, pressed: true, modifiers, .. } = ev {
                if *key == egui::Key::Escape {
                    *capturing = false;
                } else if let Some(name) = key_name(*key) {
                    let mut p: Vec<&str> = Vec::new();
                    // "Ctrl" is ⌘ on a Mac, like in the Qt version
                    if if cfg!(target_os = "macos") { modifiers.mac_cmd } else { modifiers.ctrl } {
                        p.push("Ctrl");
                    }
                    if modifiers.alt {
                        p.push("Alt");
                    }
                    if modifiers.shift {
                        p.push("Shift");
                    }
                    if cfg!(target_os = "macos") && modifiers.ctrl {
                        p.push("Meta");
                    }
                    p.push(&name);
                    *text = p.join("+");
                    *capturing = false;
                }
            }
        }
    });
}

/// "Shift+PgUp" → (ctrl, alt, shift, meta, "PgUp").
fn parts(text: &str) -> (bool, bool, bool, bool, String) {
    let mut p: Vec<&str> = text.split('+').map(|x| x.trim()).collect();
    let key = p.pop().unwrap_or("").to_string();
    let has = |n: &str| p.iter().any(|x| x.eq_ignore_ascii_case(n));
    (has("Ctrl"), has("Alt"), has("Shift"), has("Meta"), key)
}

/// The names settings.json uses for keys.
fn key_name(k: egui::Key) -> Option<String> {
    use egui::Key::*;
    Some(match k {
        PageUp => "PgUp".into(),
        PageDown => "PgDown".into(),
        Home => "Home".into(),
        End => "End".into(),
        Insert => "Ins".into(),
        F1 | F2 | F3 | F4 | F5 | F6 | F7 | F8 | F9 | F10 | F11 | F12 => k.name().to_string(),
        Num0 | Num1 | Num2 | Num3 | Num4 | Num5 | Num6 | Num7 | Num8 | Num9 => k.name().chars().last()?.to_string(),
        A | B | C | D | E | F | G | H | I | J | K | L | M | N | O | P | Q | R | S | T | U | V | W | X | Y | Z => k.name().to_uppercase(),
        _ => return None,
    })
}

/// A small picture for "Проверить".
fn test_png() -> Vec<u8> {
    let img = image::RgbaImage::from_fn(240, 80, |x, y| {
        let k = (x + y) as f32 / 320.0;
        image::Rgba([(30.0 + 60.0 * k) as u8, (136.0 - 40.0 * k) as u8, 229, 255])
    });
    let mut out = std::io::Cursor::new(Vec::new());
    let _ = image::DynamicImage::ImageRgba8(img).write_to(&mut out, image::ImageFormat::Png);
    out.into_inner()
}

// ---------------- history ----------------

struct HistoryApp {
    items: Vec<Item>,
    thumbs: std::collections::HashMap<String, Option<TextureHandle>>,
    confirm_clear: bool,
    copied: Option<usize>,
    /// Asking "delete from Imgur?" for this entry.
    confirm_delete: Option<usize>,
    message: Option<String>,
}

impl HistoryApp {
    fn new() -> HistoryApp {
        HistoryApp { items: history::load(), thumbs: Default::default(), confirm_clear: false, copied: None, confirm_delete: None, message: None }
    }

    fn thumb(&mut self, ctx: &egui::Context, name: &str) -> Option<TextureHandle> {
        if !self.thumbs.contains_key(name) {
            let tex = image::open(history::thumb_dir().join(name)).ok().map(|i| {
                let i = i.to_rgba8();
                ctx.load_texture(name, egui::ColorImage::from_rgba_unmultiplied([i.width() as usize, i.height() as usize], i.as_raw()), egui::TextureOptions::LINEAR)
            });
            self.thumbs.insert(name.to_string(), tex);
        }
        self.thumbs.get(name).cloned().flatten()
    }
}

impl eframe::App for HistoryApp {
    fn ui(&mut self, ui: &mut egui::Ui, _frame: &mut eframe::Frame) {
        let ctx = ui.ctx().clone();
        egui::Panel::bottom("buttons").resizable(false).show(ui, |ui| {
            ui.add_space(6.0);
            ui.horizontal(|ui| {
                hint(ui, &t("Двойной щелчок — открыть, правая кнопка — копировать или удалить."));
                ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                    if ui.button(t("Закрыть")).clicked() {
                        ctx.send_viewport_cmd(egui::ViewportCommand::Close);
                    }
                    if ui.add_enabled(!self.items.is_empty(), egui::Button::new(t("Очистить историю"))).clicked() {
                        self.confirm_clear = true;
                    }
                });
            });
            ui.add_space(4.0);
        });
        let mut remove = None;
        let mut delete = None;
        egui::CentralPanel::default().show(ui, |ui| {
            if self.items.is_empty() {
                ui.centered_and_justified(|ui| ui.label(RichText::new(t("Загрузок пока нет")).color(ui.visuals().weak_text_color())));
                return;
            }
            let row_h = 62.0;
            let n = self.items.len();
            egui::ScrollArea::vertical().auto_shrink(false).show_rows(ui, row_h, n, |ui, range| {
                for i in range {
                    let it = self.items[i].clone();
                    let tex = it.thumb.as_deref().and_then(|name| self.thumb(&ctx, name));
                    let row = ui.horizontal(|ui| {
                        ui.set_height(row_h - 6.0);
                        let box_size = Vec2::new(88.0, 54.0);
                        match tex {
                            Some(tex) => {
                                let s = tex.size_vec2();
                                let k = (box_size.x / s.x).min(box_size.y / s.y).min(1.0);
                                ui.allocate_ui(box_size, |ui| {
                                    ui.centered_and_justified(|ui| ui.add(egui::Image::new((tex.id(), s * k))));
                                });
                            }
                            None => {
                                ui.allocate_space(box_size);
                            }
                        }
                        ui.vertical(|ui| {
                            ui.add_space(4.0);
                            ui.horizontal(|ui| {
                                ui.label(RichText::new(it.when()).strong());
                                ui.label(RichText::new(&it.destination).color(ui.visuals().weak_text_color()));
                            });
                            ui.hyperlink_to(&it.url, &it.url);
                        });
                        ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                            if ui.button("×").on_hover_text(t("Убрать из истории")).clicked() {
                                remove = Some(i);
                            }
                            let copy = if self.copied == Some(i) { "✓".to_string() } else { t("Копировать ссылку") };
                            if ui.button(copy).clicked() {
                                if let Ok(mut c) = arboard::Clipboard::new() {
                                    let _ = c.set_text(it.url.clone());
                                    self.copied = Some(i);
                                }
                            }
                            if ui.button(t("Открыть")).clicked() {
                                let _ = opener::open(&it.url);
                            }
                        });
                    });
                    let r = ui.interact(row.response.rect, egui::Id::unique(("row", i)), egui::Sense::click());
                    if r.double_clicked() {
                        let _ = opener::open(&it.url);
                    }
                    r.context_menu(|ui| {
                        if ui.button(t("Открыть")).clicked() {
                            let _ = opener::open(&it.url);
                            ui.close();
                        }
                        if ui.button(t("Копировать ссылку")).clicked() {
                            if let Ok(mut c) = arboard::Clipboard::new() {
                                let _ = c.set_text(it.url.clone());
                            }
                            ui.close();
                        }
                        if it.imgur_delete_hash.as_deref().map(|h| !h.is_empty()).unwrap_or(false) && ui.button(t("Удалить с сервера…")).clicked() {
                            delete = Some(i);
                            ui.close();
                        }
                        if let Some(d) = it.delete_url.as_deref().filter(|d| !d.is_empty()) {
                            if ui.button(t("Открыть ссылку удаления в браузере?").trim_end_matches('?')).clicked() {
                                let _ = opener::open(d);
                                ui.close();
                            }
                        }
                        if ui.button(t("Убрать из истории")).clicked() {
                            remove = Some(i);
                            ui.close();
                        }
                    });
                    ui.separator();
                }
            });
        });
        if let Some(i) = remove {
            // read the file again: the tray app may have added uploads while this window was open
            let it = self.items.remove(i);
            let mut all = history::load();
            all.retain(|x| !(x.url == it.url && x.time == it.time));
            history::delete_thumb(&it);
            history::save(&all);
            self.items = all;
            self.copied = None;
        }
        if delete.is_some() {
            self.confirm_delete = delete;
        }
        if let Some(i) = self.confirm_delete {
            let mut answer = None;
            let url = self.items.get(i).map(|x| x.url.clone()).unwrap_or_default();
            egui::Modal::new(egui::Id::unique("imgur-delete")).show(&ctx, |ui| {
                ui.set_max_width(440.0);
                ui.add(egui::Label::new(format!("{}\n\n{url}", t("Удалить картинку с Imgur? Ссылка перестанет открываться."))).wrap());
                ui.add_space(8.0);
                ui.horizontal(|ui| {
                    if ui.button(t("Удалить")).clicked() {
                        answer = Some(true);
                    }
                    if ui.button(t("Отмена")).clicked() {
                        answer = Some(false);
                    }
                });
            });
            if let Some(yes) = answer {
                self.confirm_delete = None;
                if let (true, Some(it)) = (yes, self.items.get(i).cloned()) {
                    let s = crate::settings::Settings::load();
                    match crate::upload::imgur_delete(&s, it.imgur_delete_hash.as_deref().unwrap_or("")) {
                        Ok(()) => {
                            let mut all = history::load();
                            all.retain(|x| !(x.url == it.url && x.time == it.time));
                            history::delete_thumb(&it);
                            history::save(&all);
                            self.items = all;
                            self.message = Some(t("Удалено с Imgur."));
                        }
                        Err(e) => self.message = Some(format!("{} {e}", t("Не удалось удалить:"))),
                    }
                }
            }
        }
        if let Some(msg) = self.message.clone() {
            egui::Modal::new(egui::Id::unique("history-msg")).show(&ctx, |ui| {
                ui.set_max_width(440.0);
                ui.add(egui::Label::new(msg).wrap());
                ui.add_space(8.0);
                if ui.button("OK").clicked() {
                    self.message = None;
                }
            });
        }
        if self.confirm_clear {
            let mut answer = None;
            egui::Modal::new(egui::Id::unique("clear")).show(&ctx, |ui| {
                ui.set_max_width(420.0);
                ui.add(egui::Label::new(t("Очистить историю? Сами картинки на серверах останутся.")).wrap());
                ui.add_space(8.0);
                ui.horizontal(|ui| {
                    if ui.button(t("Очистить историю")).clicked() {
                        answer = Some(true);
                    }
                    if ui.button(t("Отмена")).clicked() {
                        answer = Some(false);
                    }
                });
            });
            if let Some(yes) = answer {
                if yes {
                    for it in history::load() {
                        history::delete_thumb(&it);
                    }
                    history::save(&[]);
                    self.items.clear();
                    self.thumbs.clear();
                }
                self.confirm_clear = false;
            }
        }
    }
}
