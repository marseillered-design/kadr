//! Windows only: handing the screenshot key to a remote desktop that is in front, and the
//! "Kadr (upload)" entry in Explorer's "Send to" menu (the same shortcut name as the C# version).

use windows::core::{Interface, HSTRING, PWSTR};
use windows::Win32::Foundation::{CloseHandle, HWND};
use windows::Win32::System::Com::{CoCreateInstance, CoInitializeEx, IPersistFile, CLSCTX_INPROC_SERVER, COINIT_APARTMENTTHREADED};
use windows::Win32::System::Threading::{OpenProcess, QueryFullProcessImageNameW, PROCESS_NAME_WIN32, PROCESS_QUERY_LIMITED_INFORMATION};
use windows::Win32::UI::Input::KeyboardAndMouse::{SendInput, INPUT, INPUT_0, INPUT_KEYBOARD, KEYBDINPUT, KEYBD_EVENT_FLAGS, KEYEVENTF_EXTENDEDKEY, KEYEVENTF_KEYUP, VIRTUAL_KEY};
use windows::Win32::UI::Shell::{IShellLinkW, ShellLink};
use windows::Win32::UI::WindowsAndMessaging::{GetForegroundWindow, GetWindowThreadProcessId};

/// Remote desktop and virtual machine programs (process names), as in the C# version.
const REMOTE: &[&str] = &[
    "mstsc", "msrdc", "msrdcw", "windows365", "rdcman", "mremoteng", "royalts", "remotedesktopmanager", "remotedesktopmanagerfree",
    "anydesk", "teamviewer", "teamviewer_desktop", "rustdesk", "parsecd", "splashtop business", "srserver", "strwinclt",
    "vncviewer", "tvnviewer", "winvnc", "realvnc", "rdpclient", "awesun", "todesk", "ammyy_admin", "aa_v3", "litemanager",
    "vmconnect", "vmware", "vmware-vmx", "vmplayer", "virtualboxvm", "virtualbox", "prl_client_app", "citrix workspace",
    "cdviewer", "wfica32", "hprdpclient", "nomachine", "nxplayer.bin", "nxplayer", "dwrcc", "remotepc", "screenconnect.windowsclient",
];

/// Is the window in front a remote desktop or a virtual machine?
pub fn remote_in_front() -> bool {
    unsafe {
        let fg: HWND = GetForegroundWindow();
        if fg.is_invalid() {
            return false;
        }
        let mut pid = 0u32;
        GetWindowThreadProcessId(fg, Some(&mut pid));
        let Ok(h) = OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION, false, pid) else { return false };
        let mut buf = [0u16; 512];
        let mut len = buf.len() as u32;
        let ok = QueryFullProcessImageNameW(h, PROCESS_NAME_WIN32, PWSTR(buf.as_mut_ptr()), &mut len).is_ok();
        let _ = CloseHandle(h);
        if !ok {
            return false;
        }
        let path = String::from_utf16_lossy(&buf[..len as usize]);
        let name = std::path::Path::new(&path).file_stem().map(|s| s.to_string_lossy().to_lowercase()).unwrap_or_default();
        REMOTE.contains(&name.as_str())
    }
}

/// The virtual-key code of a key name from settings ("PgUp", "Print", "F5", "A"…).
pub fn vk_of(key: &str) -> Option<u16> {
    Some(match key.to_lowercase().as_str() {
        "pgup" | "pageup" => 0x21,
        "pgdown" | "pagedown" => 0x22,
        "end" => 0x23,
        "home" => 0x24,
        "print" | "prtscn" => 0x2C,
        "ins" | "insert" => 0x2D,
        "pause" => 0x13,
        "scrolllock" => 0x91,
        k if k.len() > 1 && k.starts_with('f') => 0x6F + k[1..].parse::<u16>().ok()?,
        k if k.len() == 1 => k.to_ascii_uppercase().chars().next()? as u16,
        _ => return None,
    })
}

/// Presses and releases the key (the modifiers the user holds stay held), so the program in front gets it.
pub fn send_key(vk: u16) {
    let ext = matches!(vk, 0x21..=0x28 | 0x2C | 0x2D | 0x2E);
    let key = |up: bool| {
        let mut flags = KEYBD_EVENT_FLAGS(0);
        if ext {
            flags |= KEYEVENTF_EXTENDEDKEY;
        }
        if up {
            flags |= KEYEVENTF_KEYUP;
        }
        INPUT { r#type: INPUT_KEYBOARD, Anonymous: INPUT_0 { ki: KEYBDINPUT { wVk: VIRTUAL_KEY(vk), wScan: 0, dwFlags: flags, time: 0, dwExtraInfo: 0 } } }
    };
    unsafe {
        SendInput(&[key(false), key(true)], std::mem::size_of::<INPUT>() as i32);
    }
}

fn send_to_dir() -> Option<std::path::PathBuf> {
    dirs::config_dir().map(|d| d.join("Microsoft").join("Windows").join("SendTo"))
}

/// Every language's name of the shortcut (one may be left from another language).
fn send_to_links() -> Vec<std::path::PathBuf> {
    let Some(dir) = send_to_dir() else { return vec![] };
    crate::i18n::all("Кадр (загрузить)").into_iter().map(|n| dir.join(format!("{n}.lnk"))).collect()
}

pub fn send_to() -> bool {
    send_to_links().iter().any(|p| p.exists())
}

pub fn set_send_to(on: bool) -> Result<(), String> {
    for p in send_to_links() {
        let _ = std::fs::remove_file(p);
    }
    if !on {
        return Ok(());
    }
    let dir = send_to_dir().ok_or("no Send To folder")?;
    let link = dir.join(format!("{}.lnk", crate::i18n::t("Кадр (загрузить)")));
    let exe = std::env::current_exe().map_err(|e| e.to_string())?;
    unsafe {
        let _ = CoInitializeEx(None, COINIT_APARTMENTTHREADED);
        let sl: IShellLinkW = CoCreateInstance(&ShellLink, None, CLSCTX_INPROC_SERVER).map_err(|e| e.message().to_string())?;
        sl.SetPath(&HSTRING::from(exe.as_os_str())).map_err(|e| e.message().to_string())?;
        sl.SetIconLocation(&HSTRING::from(exe.as_os_str()), 0).map_err(|e| e.message().to_string())?;
        sl.SetDescription(&HSTRING::from(crate::i18n::t("Загрузить картинку через Кадр"))).map_err(|e| e.message().to_string())?;
        let pf: IPersistFile = sl.cast().map_err(|e| e.message().to_string())?;
        pf.Save(&HSTRING::from(link.as_os_str()), true).map_err(|e| e.message().to_string())?;
    }
    Ok(())
}
