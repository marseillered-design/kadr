//! Starting with the system: the Run key on Windows (same value name as the C# version), a LaunchAgent on
//! macOS and an autostart .desktop file on Linux (same files as the Qt version).

fn exe() -> String {
    std::env::current_exe().map(|p| p.to_string_lossy().to_string()).unwrap_or_default()
}

#[cfg(windows)]
mod imp {
    use windows_sys::Win32::Foundation::ERROR_SUCCESS;
    use windows_sys::Win32::System::Registry::*;

    const KEY: &str = "Software\\Microsoft\\Windows\\CurrentVersion\\Run";
    const NAME: &str = "Kadr";

    fn w(s: &str) -> Vec<u16> {
        s.encode_utf16().chain(std::iter::once(0)).collect()
    }

    pub fn enabled() -> bool {
        let mut size = 0u32;
        unsafe {
            RegGetValueW(HKEY_CURRENT_USER, w(KEY).as_ptr(), w(NAME).as_ptr(), RRF_RT_REG_SZ, std::ptr::null_mut(), std::ptr::null_mut(), &mut size)
                == ERROR_SUCCESS
        }
    }

    pub fn set(on: bool) -> Result<(), String> {
        unsafe {
            let r = if on {
                let value: Vec<u16> = w(&format!("\"{}\" --tray", super::exe()));
                RegSetKeyValueW(HKEY_CURRENT_USER, w(KEY).as_ptr(), w(NAME).as_ptr(), REG_SZ, value.as_ptr() as *const _, (value.len() * 2) as u32)
            } else {
                let r = RegDeleteKeyValueW(HKEY_CURRENT_USER, w(KEY).as_ptr(), w(NAME).as_ptr());
                if r == 2 { ERROR_SUCCESS } else { r } // not there: fine
            };
            if r == ERROR_SUCCESS { Ok(()) } else { Err(format!("error {r}")) }
        }
    }
}

#[cfg(not(windows))]
mod imp {
    use std::path::PathBuf;

    fn file() -> PathBuf {
        if cfg!(target_os = "macos") {
            dirs::home_dir().unwrap_or_default().join("Library/LaunchAgents/app.kadr.plist")
        } else {
            dirs::config_dir().unwrap_or_default().join("autostart/kadr.desktop")
        }
    }

    pub fn enabled() -> bool {
        file().exists()
    }

    pub fn set(on: bool) -> Result<(), String> {
        let f = file();
        if !on {
            let _ = std::fs::remove_file(&f);
            return Ok(());
        }
        if let Some(d) = f.parent() {
            std::fs::create_dir_all(d).map_err(|e| e.to_string())?;
        }
        let exe = super::exe();
        let text = if cfg!(target_os = "macos") {
            // inside Kadr.app: start the bundle, so macOS shows the right name and icon
            let bundle = std::path::Path::new(&exe).ancestors().nth(3).filter(|p| p.extension().map(|e| e == "app").unwrap_or(false)).map(|p| p.to_string_lossy().to_string());
            let args = match bundle {
                Some(b) => format!("<string>/usr/bin/open</string><string>-a</string><string>{b}</string><string>--args</string><string>--tray</string>"),
                None => format!("<string>{exe}</string><string>--tray</string>"),
            };
            format!("<?xml version=\"1.0\" encoding=\"UTF-8\"?>\n<!DOCTYPE plist PUBLIC \"-//Apple//DTD PLIST 1.0//EN\" \"http://www.apple.com/DTDs/PropertyList-1.0.dtd\">\n<plist version=\"1.0\"><dict>\n<key>Label</key><string>app.kadr</string>\n<key>ProgramArguments</key><array>{args}</array>\n<key>RunAtLoad</key><true/>\n</dict></plist>\n")
        } else {
            format!("[Desktop Entry]\nType=Application\nName=Kadr\nExec=\"{exe}\" --tray\nIcon=kadr\nX-GNOME-Autostart-enabled=true\n")
        };
        std::fs::write(&f, text).map_err(|e| e.to_string())
    }
}

pub use imp::{enabled as autostart, set as set_autostart};
