//! kadr.log next to settings.json: when Kadr started (and how), trouble with the tray icon, crashes. A few lines a
//! day, kept under 200 KB, so a "Kadr did not start" can be looked into afterwards.

use std::io::Write;

fn path() -> std::path::PathBuf {
    crate::settings::dir().join("kadr.log")
}

pub fn line(msg: &str) {
    let p = path();
    if std::fs::metadata(&p).map(|m| m.len() > 200 * 1024).unwrap_or(false) {
        let _ = std::fs::rename(&p, p.with_extension("old.log"));
    }
    if let Ok(mut f) = std::fs::OpenOptions::new().create(true).append(true).open(&p) {
        let _ = writeln!(f, "{} {msg}", chrono::Local::now().format("%Y-%m-%d %H:%M:%S"));
    }
}

/// A crash leaves its reason in the log (the program stops right after).
pub fn on_panic() {
    std::panic::set_hook(Box::new(|info| {
        line(&format!("CRASH {info}"));
    }));
}
