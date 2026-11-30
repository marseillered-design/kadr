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
