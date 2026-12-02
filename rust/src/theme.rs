//! Light or dark for Kadr's own parts — the bars of the capture window, its tips and lists, the notices, the tray
//! menu and the settings windows. Settings "Theme": "system" (the default: follows Windows / macOS / GNOME),
//! "light" or "dark".

use std::sync::atomic::{AtomicBool, Ordering};

use tiny_skia::Color;

use crate::gfx::rgba;

static DARK: AtomicBool = AtomicBool::new(false);

pub fn dark() -> bool {
    DARK.load(Ordering::Relaxed)
}

/// Reads the choice again (the system's theme may have changed since).
pub fn refresh(setting: &str) {
    let d = match setting {
        "dark" => true,
        "light" => false,
        _ => system_dark(),
    };
    DARK.store(d, Ordering::Relaxed);
    #[cfg(windows)]
    win::menus(d);
}

/// Does the system use a dark theme for apps?
pub fn system_dark() -> bool {
    #[cfg(windows)]
    {
        win::apps_dark()
    }
    #[cfg(target_os = "macos")]
    {
        std::process::Command::new("defaults")
            .args(["read", "-g", "AppleInterfaceStyle"])
            .output()
            .map(|o| String::from_utf8_lossy(&o.stdout).to_lowercase().contains("dark"))
            .unwrap_or(false)
    }
    #[cfg(all(unix, not(target_os = "macos")))]
    {
        let gnome = std::process::Command::new("gsettings")
            .args(["get", "org.gnome.desktop.interface", "color-scheme"])
            .output()
            .map(|o| String::from_utf8_lossy(&o.stdout).contains("dark"))
            .unwrap_or(false);
        gnome || std::env::var("GTK_THEME").map(|t| t.to_lowercase().contains("dark")).unwrap_or(false)
    }
}

/// The colours of Kadr's own panels in the current theme.
pub struct Palette {
    pub bar: Color,
    pub shadow: Color,
    pub hover: Color,
    pub ink: Color,
    pub ink_off: Color,
    pub hint: Color,
    pub tip_bg: Color,
    pub tip_fg: Color,
    pub notice_bg: Color,
    pub notice_fg: Color,
    pub notice_border: Color,
    pub notice_link: Color,
    pub notice_busy: Color,
    pub notice_close: Color,
}

pub fn palette() -> Palette {
    if dark() {
        Palette {
            bar: rgba(43, 43, 46, 255),
            shadow: rgba(0, 0, 0, 110),
            hover: rgba(66, 66, 72, 255),
            ink: rgba(232, 232, 236, 255),
            ink_off: rgba(130, 130, 138, 255),
            hint: rgba(150, 150, 158, 255),
            tip_bg: rgba(245, 245, 247, 240),
            tip_fg: rgba(28, 28, 30, 255),
            notice_bg: rgba(40, 40, 43, 255),
            notice_fg: rgba(240, 240, 242, 255),
            notice_border: rgba(70, 70, 76, 255),
            notice_link: rgba(110, 170, 255, 255),
            notice_busy: rgba(160, 160, 168, 255),
            notice_close: rgba(160, 160, 168, 255),
        }
    } else {
        Palette {
            bar: rgba(250, 251, 252, 255),
            shadow: rgba(0, 0, 0, 60),
            hover: rgba(232, 236, 242, 255),
            ink: rgba(45, 45, 48, 255),
            ink_off: rgba(150, 150, 155, 255),
            hint: rgba(130, 130, 136, 255),
            tip_bg: rgba(32, 32, 34, 235),
            tip_fg: rgba(255, 255, 255, 255),
            notice_bg: rgba(255, 255, 255, 255),
            notice_fg: rgba(28, 28, 30, 255),
            notice_border: rgba(215, 215, 220, 255),
            notice_link: rgba(25, 103, 210, 255),
            notice_busy: rgba(110, 110, 110, 255),
            notice_close: rgba(120, 120, 120, 255),
        }
    }
}

#[cfg(windows)]
mod win {
    use windows_sys::Win32::System::LibraryLoader::{GetProcAddress, LoadLibraryW};
    use windows_sys::Win32::System::Registry::{RegGetValueW, HKEY_CURRENT_USER, RRF_RT_REG_DWORD};

    fn w(s: &str) -> Vec<u16> {
        s.encode_utf16().chain(std::iter::once(0)).collect()
    }

    /// Settings → Personalisation → Colours → "Choose your default app mode".
    pub fn apps_dark() -> bool {
        let mut v = 1u32;
        let mut size = 4u32;
        let ok = unsafe {
            RegGetValueW(
                HKEY_CURRENT_USER,
                w("Software\\Microsoft\\Windows\\CurrentVersion\\Themes\\Personalize").as_ptr(),
                w("AppsUseLightTheme").as_ptr(),
                RRF_RT_REG_DWORD,
                std::ptr::null_mut(),
                &mut v as *mut _ as *mut _,
                &mut size,
            ) == 0
        };
        ok && v == 0
    }

    /// The tray menu in the same theme: uxtheme's SetPreferredAppMode (ordinal 135) and FlushMenuThemes (136),
    /// the calls Windows' own apps use (Windows 10 1903+; older Windows just keeps light menus).
    pub fn menus(dark: bool) {
        unsafe {
            let lib = LoadLibraryW(w("uxtheme.dll").as_ptr());
            if lib.is_null() {
                return;
            }
            if let Some(set) = GetProcAddress(lib, 135usize as *const u8) {
                let set: unsafe extern "system" fn(i32) -> i32 = std::mem::transmute(set);
                set(if dark { 2 } else { 3 }); // ForceDark / ForceLight
            }
            if let Some(flush) = GetProcAddress(lib, 136usize as *const u8) {
                let flush: unsafe extern "system" fn() = std::mem::transmute(flush);
                flush();
            }
        }
    }
}
