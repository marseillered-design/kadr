//! Linux on Wayland: programs may not catch keys themselves. GNOME (Ubuntu, Fedora) runs a command for a custom
//! shortcut kept in its settings, so Kadr writes "kadr --capture" there (the same entry the Qt version uses);
//! a second Kadr started that way tells the running one to take a screenshot. Other desktops get the command to
//! add by hand (shown in Settings).

use std::process::Command;

const LIST_SCHEMA: &str = "org.gnome.settings-daemon.plugins.media-keys";
const ITEM_SCHEMA: &str = "org.gnome.settings-daemon.plugins.media-keys.custom-keybinding";

fn path(id: &str) -> String {
    format!("/org/gnome/settings-daemon/plugins/media-keys/custom-keybindings/{id}/")
}

fn gsettings(args: &[&str]) -> Result<String, String> {
    let out = Command::new("gsettings").args(args).output().map_err(|e| e.to_string())?;
    if out.status.success() {
        Ok(String::from_utf8_lossy(&out.stdout).trim().to_string())
    } else {
        Err(String::from_utf8_lossy(&out.stderr).trim().to_string())
    }
}

/// GNOME with gsettings: shortcuts can be set for the user.
pub fn gnome() -> bool {
    std::env::var("XDG_CURRENT_DESKTOP").map(|d| d.to_uppercase().contains("GNOME")).unwrap_or(false)
        && Command::new("gsettings").arg("--version").output().map(|o| o.status.success()).unwrap_or(false)
}

/// How to start this Kadr (the AppImage itself when it runs as one).
pub fn command(arg: &str) -> String {
    let exe = std::env::var("APPIMAGE").ok().unwrap_or_else(|| std::env::current_exe().map(|p| p.to_string_lossy().to_string()).unwrap_or_else(|_| "kadr".into()));
    format!("'{}' {arg}", exe.replace('\'', "'\\''"))
}

/// "Shift+PgUp" parts → GNOME's "<Shift>Page_Up".
pub fn accel(parts: &(bool, bool, bool, bool, String)) -> Option<String> {
    let (ctrl, alt, shift, meta, key) = parts;
    let name = match key.to_lowercase().as_str() {
        "pgup" | "pageup" => "Page_Up".to_string(),
        "pgdown" | "pagedown" => "Page_Down".into(),
        "print" | "prtscn" => "Print".into(),
        "home" => "Home".into(),
        "end" => "End".into(),
        "ins" | "insert" => "Insert".into(),
        "pause" => "Pause".into(),
        "scrolllock" => "Scroll_Lock".into(),
        k if k.len() > 1 && k.starts_with('f') && k[1..].parse::<u8>().is_ok() => k.to_uppercase(),
        k if k.len() == 1 && k.chars().all(|c| c.is_ascii_alphanumeric()) => k.to_string(),
        _ => return None,
    };
    let mut a = String::new();
    if *ctrl {
        a += "<Control>";
    }
    if *shift {
        a += "<Shift>";
    }
    if *alt {
        a += "<Alt>";
    }
    if *meta {
        a += "<Super>";
    }
    Some(a + &name)
}

fn listed() -> Result<Vec<String>, String> {
    let cur = gsettings(&["get", LIST_SCHEMA, "custom-keybindings"])?;
    Ok(if cur.starts_with("@as") { vec![] } else { cur.trim_matches(['[', ']']).split(',').map(|p| p.trim().trim_matches('\'').to_string()).filter(|p| !p.is_empty()).collect() })
}

fn write_list(paths: &[String]) -> Result<(), String> {
    let v = if paths.is_empty() { "@as []".to_string() } else { format!("[{}]", paths.iter().map(|p| format!("'{p}'")).collect::<Vec<_>>().join(", ")) };
    gsettings(&["set", LIST_SCHEMA, "custom-keybindings", &v]).map(|_| ())
}

/// Sets (binding = Some) or removes (None) Kadr's GNOME shortcut `id` ("kadr" for screenshots).
pub fn set(id: &str, label: &str, arg: &str, binding: Option<String>) -> Result<(), String> {
    let p = path(id);
    let item = format!("{ITEM_SCHEMA}:{p}");
    let mut paths = listed()?;
    match binding {
        Some(b) => {
            if !paths.contains(&p) {
                paths.push(p.clone());
                write_list(&paths)?;
            }
            gsettings(&["set", &item, "name", label])?;
            gsettings(&["set", &item, "command", &command(arg)])?;
            gsettings(&["set", &item, "binding", &b])?;
        }
        None => {
            if paths.contains(&p) {
                paths.retain(|x| *x != p);
                write_list(&paths)?;
            }
            let _ = gsettings(&["reset", &item, "binding"]);
        }
    }
    Ok(())
}
