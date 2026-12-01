//! history.json and thumbs/ — the same files as the other Kadr versions: newest first, at most 500 entries.

use serde::{Deserialize, Serialize};
use serde_json::Value;
use std::path::PathBuf;

use crate::settings;

#[derive(Serialize, Deserialize, Clone, Debug, Default)]
#[serde(rename_all = "PascalCase", default)]
pub struct Item {
    /// "2026-11-30T18:40:12" (Qt and this version) or "\/Date(1764520812000)\/" (the C# version).
    pub time: Value,
    pub destination: String,
    pub url: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub delete_url: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub imgur_delete_hash: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub thumb: Option<String>,
}

impl Item {
    /// The time as "30.11.2026 18:40".
    pub fn when(&self) -> String {
        let Some(s) = self.time.as_str() else { return String::new() };
        if let Some(ms) = s.strip_prefix("/Date(").and_then(|r| r.split(|c| c == ')' || c == '+' || c == '-').next()).and_then(|n| n.parse::<i64>().ok()) {
            if let Some(t) = chrono::DateTime::from_timestamp_millis(ms) {
                return t.with_timezone(&chrono::Local).format("%d.%m.%Y %H:%M").to_string();
            }
        }
        if let Ok(t) = chrono::NaiveDateTime::parse_from_str(&s[..s.len().min(19)], "%Y-%m-%dT%H:%M:%S") {
            return t.format("%d.%m.%Y %H:%M").to_string();
        }
        s.to_string()
    }
}

fn file() -> PathBuf {
    settings::dir().join("history.json")
}

pub fn thumb_dir() -> PathBuf {
    let d = settings::dir().join("thumbs");
    let _ = std::fs::create_dir_all(&d);
    d
}

pub fn load() -> Vec<Item> {
    std::fs::read_to_string(file())
        .ok()
        .and_then(|t| serde_json::from_str::<Vec<Item>>(t.trim_start_matches('\u{feff}')).ok())
        .unwrap_or_default()
}

pub fn save(items: &[Item]) {
    if let Ok(t) = serde_json::to_string_pretty(items) {
        let _ = std::fs::write(file(), t);
    }
}

pub fn delete_thumb(it: &Item) {
    if let Some(t) = it.thumb.as_deref().filter(|t| !t.is_empty() && !t.contains(['/', '\\'])) {
        let _ = std::fs::remove_file(thumb_dir().join(t));
    }
}

/// Adds a finished upload, with a small picture (160×100 at most).
pub fn add(dest: &str, url: &str, delete_url: Option<String>, imgur_hash: Option<String>, img: Option<&image::RgbaImage>) {
    let mut item = Item {
        time: Value::String(chrono::Local::now().format("%Y-%m-%dT%H:%M:%S").to_string()),
        destination: dest.to_string(),
        url: url.to_string(),
        delete_url,
        imgur_delete_hash: imgur_hash,
        ..Default::default()
    };
    if let Some(img) = img {
        let k = (160.0 / img.width() as f32).min(100.0 / img.height() as f32).min(1.0);
        let (w, h) = (((img.width() as f32 * k).round() as u32).max(1), ((img.height() as f32 * k).round() as u32).max(1));
        let small = image::imageops::resize(img, w, h, image::imageops::FilterType::Triangle);
        let name = format!("{:x}{:x}.png", chrono::Local::now().timestamp_millis(), std::process::id());
        if small.save(thumb_dir().join(&name)).is_ok() {
            item.thumb = Some(name);
        }
    }
    let mut items = load();
    items.insert(0, item);
    while items.len() > 500 {
        if let Some(last) = items.pop() {
            delete_thumb(&last);
        }
    }
    save(&items);
}
