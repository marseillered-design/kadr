//! settings.json — the same file and field names as the other Kadr versions, so moving to this one keeps
//! everything. Fields this version does not know yet are kept as they are when it saves.

use serde::{Deserialize, Serialize};
use serde_json::{Map, Value};
use std::path::PathBuf;

pub const CATBOX: &str = "Catbox";
pub const IMGUR: &str = "Imgur";
pub const IMGBB: &str = "ImgBB";

#[derive(Serialize, Deserialize, Clone, Debug, Default)]
#[serde(rename_all = "PascalCase", default)]
pub struct Uploader {
    pub name: String,
    pub request_method: String,
    #[serde(rename = "RequestURL")]
    pub request_url: String,
    pub parameters: Map<String, Value>,
    pub headers: Map<String, Value>,
    pub body: String,
    pub arguments: Map<String, Value>,
    pub file_form_name: String,
    #[serde(rename = "URL")]
    pub url: String,
    #[serde(rename = "DeletionURL")]
    pub deletion_url: String,
}

#[derive(Serialize, Deserialize, Clone, Debug)]
#[serde(rename_all = "PascalCase", default)]
pub struct Settings {
    pub default_destination: String,
    pub imgur_client_id: String,
    pub imgbb_key: String,
    pub copy_link: bool,
    pub open_in_browser: bool,
    pub save_folder: String,
    pub hook_print_screen: bool,
    /// Windows' C# version stores a Keys number here, the Qt version text like "Shift+PgUp": both are read.
    pub hotkey: Value,
    pub image_format: String,
    pub jpeg_quality: u8,
    pub show_notifications: bool,
    pub language: String,
    pub uploaders: Vec<Uploader>,
    /// Everything else in the file (other versions' fields), written back untouched.
    #[serde(flatten)]
    pub extra: Map<String, Value>,
}

impl Default for Settings {
    fn default() -> Self {
        Settings {
            default_destination: CATBOX.into(),
            imgur_client_id: String::new(),
            imgbb_key: String::new(),
            copy_link: true,
            open_in_browser: false,
            save_folder: dirs::picture_dir().unwrap_or_else(|| PathBuf::from(".")).join("Kadr").to_string_lossy().into(),
            hook_print_screen: true,
            hotkey: Value::String(if cfg!(target_os = "macos") { "Ctrl+Shift+2".into() } else { "Shift+PgUp".into() }),
            image_format: "png".into(),
            jpeg_quality: 90,
            show_notifications: true,
            language: String::new(),
            uploaders: Vec::new(),
            extra: Map::new(),
        }
    }
}

pub fn dir() -> PathBuf {
    let base = dirs::config_dir().unwrap_or_else(|| PathBuf::from("."));
    let d = if cfg!(target_os = "linux") { base.join("kadr") } else { base.join("Kadr") };
    let _ = std::fs::create_dir_all(&d);
    d
}

impl Settings {
    pub fn path() -> PathBuf {
        dir().join("settings.json")
    }

    pub fn load() -> Settings {
        std::fs::read_to_string(Self::path())
            .ok()
            .and_then(|t| serde_json::from_str::<Settings>(t.trim_start_matches('\u{feff}')).ok())
            .map(|mut s| {
                if s.save_folder.is_empty() {
                    s.save_folder = Settings::default().save_folder;
                }
                if s.image_format != "jpg" {
                    s.image_format = "png".into();
                }
                s.jpeg_quality = s.jpeg_quality.clamp(50, 100);
                s
            })
            .unwrap_or_default()
    }

    pub fn save(&self) {
        if let Ok(t) = serde_json::to_string_pretty(self) {
            let _ = std::fs::write(Self::path(), t);
        }
    }

    pub fn jpeg(&self) -> bool {
        self.image_format == "jpg"
    }

    pub fn imgbb_key(&self) -> String {
        let own = self.imgbb_key.trim();
        if !own.is_empty() { own.to_string() } else { option_env!("KADR_IMGBB_KEY").unwrap_or("").trim().to_string() }
    }

    pub fn imgur_id(&self) -> String {
        let own = self.imgur_client_id.trim();
        if !own.is_empty() { own.to_string() } else { option_env!("KADR_IMGUR_CLIENT_ID").unwrap_or("").trim().to_string() }
    }

    /// Where uploads can go: Catbox always, Imgur and ImgBB when they have a key, then the user's own services.
    pub fn destinations(&self) -> Vec<String> {
        let mut v = vec![CATBOX.to_string()];
        if !self.imgur_id().is_empty() {
            v.push(IMGUR.into());
        }
        if !self.imgbb_key().is_empty() {
            v.push(IMGBB.into());
        }
        for u in &self.uploaders {
            if !v.contains(&u.name) {
                v.push(u.name.clone());
            }
        }
        v
    }

    pub fn default_dest(&self) -> String {
        let d = self.destinations();
        if d.contains(&self.default_destination) { self.default_destination.clone() } else { CATBOX.into() }
    }

    /// Install new versions by themselves (on unless switched off).
    pub fn auto_update(&self) -> bool {
        self.extra.get("AutoUpdate").and_then(|v| v.as_bool()).unwrap_or(true)
    }

    /// The drawing colour: the C# version stores an ARGB number, the Qt version "#rrggbb".
    pub fn pen_color(&self) -> (u8, u8, u8) {
        self.extra.get("PenColor").and_then(color_of).unwrap_or((229, 57, 53))
    }

    pub fn pen_size(&self) -> u32 {
        self.extra.get("PenSize").and_then(|v| v.as_u64()).map(|n| n as u32).filter(|n| (1..=20).contains(n)).unwrap_or(4)
    }

    /// Colours offered in the palette (settings "Palette", up to 12), else the built-in eight.
    pub fn palette(&self) -> Vec<(u8, u8, u8)> {
        let own: Vec<(u8, u8, u8)> = self.extra.get("Palette").and_then(|v| v.as_array()).map(|a| a.iter().filter_map(color_of).take(12).collect()).unwrap_or_default();
        if !own.is_empty() {
            return own;
        }
        ["#e53935", "#fb8c00", "#fdd835", "#43a047", "#1e88e5", "#8e24aa", "#212121", "#ffffff"].iter().filter_map(|c| color_of(&Value::String(c.to_string()))).collect()
    }

    /// Remembers the last colour and size, in the form this file already uses.
    pub fn set_pen(&mut self, c: (u8, u8, u8), size: u32) {
        let number = matches!(self.extra.get("PenColor"), Some(Value::Number(_))) || (cfg!(windows) && !self.extra.contains_key("PenColor"));
        let v = if number {
            Value::from((0xFF00_0000u32 | (c.0 as u32) << 16 | (c.1 as u32) << 8 | c.2 as u32) as i32)
        } else {
            Value::String(format!("#{:02x}{:02x}{:02x}", c.0, c.1, c.2))
        };
        self.extra.insert("PenColor".into(), v);
        self.extra.insert("PenSize".into(), Value::from(size));
    }

    /// Stores a hotkey like "Ctrl+Shift+A" in the form this file already uses (the C# version reads only its
    /// Keys number, so on Windows it stays a number).
    pub fn set_hotkey(&mut self, text: &str) {
        if !matches!(self.hotkey, Value::Number(_)) {
            self.hotkey = Value::String(text.to_string());
            return;
        }
        let mut parts: Vec<&str> = text.split('+').map(|p| p.trim()).collect();
        let key = parts.pop().unwrap_or("PgUp");
        let has = |n: &str| parts.iter().any(|p| p.eq_ignore_ascii_case(n));
        let code: i64 = match key.to_lowercase().as_str() {
            "pgup" => 0x21,
            "pgdown" => 0x22,
            "end" => 0x23,
            "home" => 0x24,
            "print" => 0x2C,
            "ins" => 0x2D,
            "pause" => 0x13,
            "scrolllock" => 0x91,
            k if k.len() > 1 && k.starts_with('f') => 0x6F + k[1..].parse::<i64>().unwrap_or(1),
            k if k.len() == 1 => k.to_ascii_uppercase().chars().next().unwrap_or('A') as i64,
            _ => 0x21,
        };
        let mut v = code;
        if has("Shift") {
            v |= 0x10000;
        }
        if has("Ctrl") {
            v |= 0x20000;
        }
        if has("Alt") {
            v |= 0x40000;
        }
        self.hotkey = Value::from(v);
    }

    /// The hotkey as text, e.g. "Shift+PgUp".
    pub fn hotkey_text(&self) -> String {
        let (ctrl, alt, shift, meta, key) = self.hotkey_parts();
        let mut parts: Vec<String> = Vec::new();
        for (on, n) in [(ctrl, "Ctrl"), (alt, "Alt"), (shift, "Shift"), (meta, "Meta")] {
            if on {
                parts.push(n.into());
            }
        }
        parts.push(key);
        parts.join("+")
    }

    /// (modifiers, key) of the screenshot hotkey, from either stored form.
    pub fn hotkey_parts(&self) -> (bool, bool, bool, bool, String) {
        match &self.hotkey {
            Value::Number(n) => {
                // System.Windows.Forms.Keys: key code in the low 16 bits, Shift 0x10000, Control 0x20000, Alt 0x40000
                let v = n.as_i64().unwrap_or(0);
                let code = (v & 0xFFFF) as u32;
                let key = match code {
                    0x21 => "PgUp".to_string(),
                    0x22 => "PgDown".into(),
                    0x2C => "Print".into(),
                    0x23 => "End".into(),
                    0x24 => "Home".into(),
                    0x2D => "Ins".into(),
                    0x13 => "Pause".into(),
                    0x91 => "ScrollLock".into(),
                    0x70..=0x87 => format!("F{}", code - 0x6F),
                    0x30..=0x39 | 0x41..=0x5A => char::from_u32(code).map(|c| c.to_string()).unwrap_or_default(),
                    _ => "PgUp".into(),
                };
                (v & 0x20000 != 0, v & 0x40000 != 0, v & 0x10000 != 0, false, key)
            }
            Value::String(s) => {
                let mut parts: Vec<&str> = s.split('+').map(|p| p.trim()).collect();
                let key = parts.pop().unwrap_or("PgUp").to_string();
                let has = |n: &str| parts.iter().any(|p| p.eq_ignore_ascii_case(n));
                (has("Ctrl"), has("Alt"), has("Shift"), has("Meta"), key)
            }
            _ => (false, false, true, false, "PgUp".into()),
        }
    }
}

fn color_of(v: &Value) -> Option<(u8, u8, u8)> {
    match v {
        Value::Number(n) => {
            let x = n.as_i64()? as u32;
            Some(((x >> 16) as u8, (x >> 8) as u8, x as u8))
        }
        Value::String(s) => {
            let h = s.trim().trim_start_matches('#');
            let h = if h.len() == 8 { &h[2..] } else { h };
            if h.len() != 6 {
                return None;
            }
            let n = u32::from_str_radix(h, 16).ok()?;
            Some(((n >> 16) as u8, (n >> 8) as u8, n as u8))
        }
        _ => None,
    }
}
