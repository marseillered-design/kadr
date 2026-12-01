//! The 7 interface languages, from the same table as the other versions (qt/kadr/lang.json, exported from
//! src/Lang.cs). Keys are the Russian texts.

use std::collections::HashMap;
use std::sync::{OnceLock, RwLock};

const CODES: [&str; 7] = ["ru", "uk", "en", "de", "fr", "es", "it"];

fn table() -> &'static HashMap<String, Vec<String>> {
    static T: OnceLock<HashMap<String, Vec<String>>> = OnceLock::new();
    T.get_or_init(|| {
        let mut m: HashMap<String, Vec<String>> = serde_json::from_str(include_str!("../../qt/kadr/lang.json")).unwrap_or_default();
        // texts only the Qt and Rust versions have
        let extra: HashMap<String, Vec<String>> = serde_json::from_str(include_str!("../lang-extra.json")).unwrap_or_default();
        m.extend(extra);
        m
    })
}

static INDEX: RwLock<usize> = RwLock::new(2);

/// "" = the system language when Kadr speaks it, otherwise English.
pub fn set_language(code: &str) {
    let code = if code.is_empty() {
        sys_locale::get_locale().unwrap_or_default().split(['-', '_']).next().unwrap_or("en").to_lowercase()
    } else {
        code.to_lowercase()
    };
    let i = CODES.iter().position(|c| *c == code).unwrap_or(2);
    *INDEX.write().unwrap() = i;
}

pub fn t(key: &str) -> String {
    let i = *INDEX.read().unwrap();
    table().get(key).and_then(|v| v.get(i)).cloned().unwrap_or_else(|| key.to_string())
}

/// The text in every language (e.g. to find a file named in another language).
pub fn all(key: &str) -> Vec<String> {
    table().get(key).cloned().unwrap_or_else(|| vec![key.to_string()])
}

/// t() with {0}, {1}… filled in.
pub fn f(key: &str, args: &[&str]) -> String {
    let mut s = t(key);
    for (n, a) in args.iter().enumerate() {
        s = s.replace(&format!("{{{n}}}"), a);
    }
    s
}

pub const NAMES: [&str; 7] = ["Русский", "Українська", "English", "Deutsch", "Français", "Español", "Italiano"];

pub fn codes() -> &'static [&'static str] {
    &CODES
}

/// The language in use now (an index into NAMES).
pub fn index() -> usize {
    *INDEX.read().unwrap()
}
