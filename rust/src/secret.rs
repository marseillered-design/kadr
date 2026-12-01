//! The upload proxy's password, kept where the other Kadr versions keep it:
//! Windows — encrypted for this user (DPAPI, base64 in settings.json "ProxyPassword", as the C# version);
//! macOS — the keychain, Linux — the Secret Service (service "Kadr", account "proxy:<login>", as the Qt version);
//! when there is no keychain, "ProxyPasswordFallback" in settings.json.

use crate::settings::Settings;
use serde_json::Value;

#[cfg(not(windows))]
const SERVICE: &str = "Kadr";

pub fn proxy_password(s: &Settings) -> String {
    let user = s.extra.get("ProxyUser").and_then(|v| v.as_str()).unwrap_or("").to_string();
    #[cfg(windows)]
    {
        if let Some(p) = s.extra.get("ProxyPassword").and_then(|v| v.as_str()).and_then(win::unprotect) {
            return p;
        }
    }
    #[cfg(not(windows))]
    {
        if let Some(p) = keychain_get(&format!("proxy:{user}")) {
            return p;
        }
    }
    let _ = user;
    s.extra.get("ProxyPasswordFallback").and_then(|v| v.as_str()).unwrap_or("").to_string()
}

pub fn set_proxy_password(s: &mut Settings, password: &str) {
    let user = s.extra.get("ProxyUser").and_then(|v| v.as_str()).unwrap_or("").to_string();
    #[cfg(windows)]
    {
        if let Some(enc) = win::protect(password) {
            s.extra.insert("ProxyPassword".into(), Value::String(enc));
            s.extra.remove("ProxyPasswordFallback");
            return;
        }
    }
    #[cfg(not(windows))]
    {
        if keychain_set(&format!("proxy:{user}"), password) {
            s.extra.insert("ProxyPasswordFallback".into(), Value::String(String::new()));
            return;
        }
    }
    let _ = user;
    s.extra.insert("ProxyPasswordFallback".into(), Value::String(password.to_string()));
}

#[cfg(target_os = "macos")]
fn keychain_get(account: &str) -> Option<String> {
    let out = std::process::Command::new("security").args(["find-generic-password", "-s", SERVICE, "-a", account, "-w"]).output().ok()?;
    out.status.success().then(|| String::from_utf8_lossy(&out.stdout).trim_end_matches('\n').to_string())
}

#[cfg(target_os = "macos")]
fn keychain_set(account: &str, password: &str) -> bool {
    std::process::Command::new("security").args(["add-generic-password", "-U", "-s", SERVICE, "-a", account, "-w", password]).status().map(|s| s.success()).unwrap_or(false)
}

#[cfg(all(unix, not(target_os = "macos")))]
fn keychain_get(account: &str) -> Option<String> {
    let out = std::process::Command::new("secret-tool").args(["lookup", "service", SERVICE, "username", account]).output().ok()?;
    let v = String::from_utf8_lossy(&out.stdout).trim_end_matches('\n').to_string();
    (out.status.success() && !v.is_empty()).then_some(v)
}

#[cfg(all(unix, not(target_os = "macos")))]
fn keychain_set(account: &str, password: &str) -> bool {
    use std::io::Write;
    let child = std::process::Command::new("secret-tool")
        .args(["store", "--label=Kadr proxy", "service", SERVICE, "username", account])
        .stdin(std::process::Stdio::piped())
        .spawn();
    let Ok(mut child) = child else { return false };
    if let Some(mut stdin) = child.stdin.take() {
        let _ = stdin.write_all(password.as_bytes());
    }
    child.wait().map(|s| s.success()).unwrap_or(false)
}

#[cfg(windows)]
mod win {
    use windows::Win32::Foundation::{LocalFree, HLOCAL};
    use windows::Win32::Security::Cryptography::{CryptProtectData, CryptUnprotectData, CRYPT_INTEGER_BLOB};

    pub fn protect(plain: &str) -> Option<String> {
        if plain.is_empty() {
            return Some(String::new());
        }
        unsafe {
            let input = CRYPT_INTEGER_BLOB { cbData: plain.len() as u32, pbData: plain.as_ptr() as *mut u8 };
            let mut out = CRYPT_INTEGER_BLOB::default();
            CryptProtectData(&input, None, None, None, None, 0, &mut out).ok()?;
            let bytes = std::slice::from_raw_parts(out.pbData, out.cbData as usize).to_vec();
            let _ = LocalFree(Some(HLOCAL(out.pbData as *mut _)));
            Some(super::b64_encode(&bytes))
        }
    }

    pub fn unprotect(stored: &str) -> Option<String> {
        if stored.is_empty() {
            return None;
        }
        let mut data = super::b64_decode(stored)?;
        unsafe {
            let input = CRYPT_INTEGER_BLOB { cbData: data.len() as u32, pbData: data.as_mut_ptr() };
            let mut out = CRYPT_INTEGER_BLOB::default();
            CryptUnprotectData(&input, None, None, None, None, 0, &mut out).ok()?;
            let text = String::from_utf8_lossy(std::slice::from_raw_parts(out.pbData, out.cbData as usize)).to_string();
            let _ = LocalFree(Some(HLOCAL(out.pbData as *mut _)));
            Some(text)
        }
    }
}

const B64: &[u8; 64] = b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789+/";

#[allow(dead_code)]
fn b64_encode(data: &[u8]) -> String {
    let mut out = String::new();
    for c in data.chunks(3) {
        let n = (c[0] as u32) << 16 | (*c.get(1).unwrap_or(&0) as u32) << 8 | *c.get(2).unwrap_or(&0) as u32;
        for i in 0..4 {
            if i <= c.len() {
                out.push(B64[(n >> (18 - 6 * i) & 63) as usize] as char);
            } else {
                out.push('=');
            }
        }
    }
    out
}

#[allow(dead_code)]
fn b64_decode(s: &str) -> Option<Vec<u8>> {
    let mut out = Vec::new();
    let mut buf = 0u32;
    let mut bits = 0;
    for ch in s.bytes().filter(|b| !b.is_ascii_whitespace() && *b != b'=') {
        let v = B64.iter().position(|&b| b == ch)? as u32;
        buf = buf << 6 | v;
        bits += 6;
        if bits >= 8 {
            bits -= 8;
            out.push((buf >> bits) as u8);
            buf &= (1 << bits) - 1;
        }
    }
    Some(out)
}
