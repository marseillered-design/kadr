//! Uploads: Catbox, ImgBB, Imgur and any HTTP service described like a ShareX .sxcu file
//! (templates {json:data.url}, {response}, {regex:...}). Runs on a worker thread.

use crate::i18n::{f, t};
use crate::settings::{Settings, Uploader, CATBOX, IMGBB, IMGUR};
use serde_json::Value;
use std::time::Duration;

pub struct Done {
    pub url: String,
    pub delete_url: Option<String>,
    /// Imgur: lets Kadr delete the picture later (history → delete from the server).
    pub imgur_hash: Option<String>,
}

/// The proxy for this upload ("http://user:password@host:port"); None = straight to the internet.
static PROXY: std::sync::Mutex<Option<String>> = std::sync::Mutex::new(None);

/// "10.0.0.1:8080" → "http://10.0.0.1:8080"; None when it is not an address.
pub fn proxy_url(address: &str) -> Option<String> {
    let a = address.trim();
    if a.is_empty() {
        return None;
    }
    let a = if a.contains("://") { a.to_string() } else { format!("http://{a}") };
    let rest = a.split_once("://")?.1;
    let host = rest.rsplit('@').next()?.split(['/', ':']).next()?;
    if !(a.starts_with("http://") || a.starts_with("https://")) || host.is_empty() || host.contains(' ') {
        return None;
    }
    Some(a)
}

/// The proxy the settings ask for: none, the user's own (with login), or the system's.
fn proxy_for(s: &Settings) -> Option<String> {
    let mode = s.extra.get("ProxyMode").and_then(|v| v.as_str()).unwrap_or("system");
    match mode {
        "none" => None,
        "custom" => {
            let p = proxy_url(s.extra.get("ProxyAddress").and_then(|v| v.as_str()).unwrap_or(""))?;
            let user = s.extra.get("ProxyUser").and_then(|v| v.as_str()).unwrap_or("").trim().to_string();
            if user.is_empty() {
                return Some(p);
            }
            let (scheme, rest) = p.split_once("://")?;
            Some(format!("{scheme}://{}:{}@{rest}", enc(&user), enc(&crate::secret::proxy_password(s))))
        }
        _ => system_proxy(),
    }
}

/// Windows: the proxy set in Windows (Internet Options); elsewhere HTTPS_PROXY / HTTP_PROXY.
fn system_proxy() -> Option<String> {
    #[cfg(windows)]
    {
        use windows_sys::Win32::System::Registry::{RegGetValueW, HKEY_CURRENT_USER, RRF_RT_REG_DWORD, RRF_RT_REG_SZ};
        let w = |s: &str| s.encode_utf16().chain(std::iter::once(0)).collect::<Vec<u16>>();
        let key = w("Software\\Microsoft\\Windows\\CurrentVersion\\Internet Settings");
        unsafe {
            let mut on = 0u32;
            let mut size = 4u32;
            if RegGetValueW(HKEY_CURRENT_USER, key.as_ptr(), w("ProxyEnable").as_ptr(), RRF_RT_REG_DWORD, std::ptr::null_mut(), &mut on as *mut _ as *mut _, &mut size) == 0 && on == 1 {
                let mut buf = [0u16; 1024];
                let mut size = (buf.len() * 2) as u32;
                if RegGetValueW(HKEY_CURRENT_USER, key.as_ptr(), w("ProxyServer").as_ptr(), RRF_RT_REG_SZ, std::ptr::null_mut(), buf.as_mut_ptr() as *mut _, &mut size) == 0 {
                    let text = String::from_utf16_lossy(&buf[..(size as usize / 2).saturating_sub(1)]);
                    // "host:port" or "http=host:port;https=host:port"
                    let pick = text.split(';').find(|p| p.starts_with("https=")).or_else(|| text.split(';').find(|p| !p.contains('='))).or_else(|| text.split(';').find(|p| p.starts_with("http=")));
                    if let Some(p) = pick {
                        return proxy_url(p.split_once('=').map(|(_, v)| v).unwrap_or(p));
                    }
                }
            }
        }
    }
    ["HTTPS_PROXY", "https_proxy", "HTTP_PROXY", "http_proxy", "ALL_PROXY", "all_proxy"].iter().find_map(|v| std::env::var(v).ok()).and_then(|v| proxy_url(&v))
}

fn agent() -> ureq::Agent {
    let proxy = PROXY.lock().unwrap().clone().and_then(|p| ureq::Proxy::new(&p).ok());
    ureq::Agent::config_builder()
        .proxy(proxy)
        .tls_config(ureq::tls::TlsConfig::builder().provider(ureq::tls::TlsProvider::NativeTls).root_certs(ureq::tls::RootCerts::PlatformVerifier).build())
        .http_status_as_error(false)
        .timeout_global(Some(Duration::from_secs(300)))
        .user_agent("Kadr/2 (Rust)")
        .build()
        .into()
}

/// multipart/form-data by hand: text fields, then the file.
fn multipart(fields: &[(String, String)], file_field: &str, file_name: &str, content_type: &str, data: &[u8]) -> (String, Vec<u8>) {
    let boundary = format!("----kadr{:x}", std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map(|d| d.as_nanos()).unwrap_or(0));
    let mut body = Vec::with_capacity(data.len() + 1024);
    for (k, v) in fields {
        body.extend_from_slice(format!("--{boundary}\r\nContent-Disposition: form-data; name=\"{k}\"\r\n\r\n{v}\r\n").as_bytes());
    }
    body.extend_from_slice(
        format!("--{boundary}\r\nContent-Disposition: form-data; name=\"{file_field}\"; filename=\"{}\"\r\nContent-Type: {content_type}\r\n\r\n", safe_name(file_name)).as_bytes(),
    );
    body.extend_from_slice(data);
    body.extend_from_slice(format!("\r\n--{boundary}--\r\n").as_bytes());
    (format!("multipart/form-data; boundary={boundary}"), body)
}

/// "Снимок 2026-11-22 14-30-05.png" → "snimok-2026-11-22-14-30-05.png" (some servers choke on other names).
pub fn safe_name(name: &str) -> String {
    const RU: &str = "абвгдеёжзийклмнопрстуфхцчшщъыьэюяієїґ";
    const LAT: [&str; 37] = ["a", "b", "v", "g", "d", "e", "e", "zh", "z", "i", "y", "k", "l", "m", "n", "o", "p", "r", "s", "t", "u", "f",
                             "h", "ts", "ch", "sh", "sch", "", "y", "", "e", "yu", "ya", "i", "ie", "i", "g"];
    let mut out = String::new();
    for ch in name.to_lowercase().chars() {
        if let Some(i) = RU.chars().position(|c| c == ch) {
            out.push_str(LAT[i]);
        } else if ch.is_ascii_alphanumeric() || ".-_".contains(ch) {
            out.push(ch);
        } else {
            out.push('-');
        }
    }
    let mut r = String::new();
    for ch in out.chars() {
        if !(ch == '-' && r.ends_with('-')) {
            r.push(ch);
        }
    }
    let r = r.trim_matches('-').to_string();
    if r.is_empty() || r.starts_with('.') { format!("image{r}") } else { r }
}

pub fn content_type(name: &str) -> &'static str {
    let n = name.to_lowercase();
    if n.ends_with(".jpg") || n.ends_with(".jpeg") { "image/jpeg" }
    else if n.ends_with(".gif") { "image/gif" }
    else if n.ends_with(".webp") { "image/webp" }
    else if n.ends_with(".mp4") { "video/mp4" }
    else { "image/png" }
}

fn short(text: &str, code: u16) -> String {
    let re = regex_lite::Regex::new(r"<[^>]+>").unwrap();
    let mut s = re.replace_all(text, " ").split_whitespace().collect::<Vec<_>>().join(" ");
    if s.chars().count() > 220 {
        s = s.chars().take(220).collect::<String>() + "…";
    }
    let s = if code > 0 { f("ошибка {0}", &[&code.to_string()]) + if s.is_empty() { "" } else { " — " } + &s } else { s };
    if s.is_empty() { t("пустой ответ сервера") } else { s }
}

pub fn upload(s: &Settings, dest: &str, data: &[u8], file_name: &str) -> Result<Done, String> {
    // scripted tests on a real desktop: nothing may leave the computer
    if std::env::var_os("KADR_NO_UPLOAD").is_some() {
        return Err("uploads are switched off (KADR_NO_UPLOAD)".into());
    }
    *PROXY.lock().unwrap() = proxy_for(s);
    let ct = content_type(file_name);
    match dest {
        CATBOX => {
            let u = Uploader {
                name: CATBOX.into(),
                request_url: "https://catbox.moe/user/api.php".into(),
                file_form_name: "fileToUpload".into(),
                arguments: [("reqtype".to_string(), Value::String("fileupload".into()))].into_iter().collect(),
                ..Default::default()
            };
            custom(&u, data, file_name, ct)
        }
        IMGBB => imgbb(&s.imgbb_key(), data, file_name, ct),
        IMGUR => imgur(&s.imgur_id(), data, file_name, ct),
        other => match s.uploaders.iter().find(|u| u.name == other) {
            Some(u) => custom(u, data, file_name, ct),
            None => Err(f("Сервис «{0}» не найден в настройках.", &[other])),
        },
    }
}

fn imgbb(key: &str, data: &[u8], name: &str, ct: &str) -> Result<Done, String> {
    if key.is_empty() {
        return Err(t("Для ImgBB нужен API-ключ (Настройки → «Где его взять?»). Без ключа работает Catbox: стрелка ▾ рядом с кнопкой загрузки."));
    }
    let base = safe_name(name);
    let stem = base.rsplit_once('.').map(|(a, _)| a.to_string()).unwrap_or(base.clone());
    let (ctype, body) = multipart(&[("name".into(), stem)], "image", name, ct, data);
    let url = format!("https://api.imgbb.com/1/upload?key={}", key);
    let (code, text) = post(&url, &[], &ctype, body)?;
    let j: Value = serde_json::from_str(&text).unwrap_or(Value::Null);
    if let Some(link) = json_path(&j, "data.url") {
        return Ok(Done { url: link, delete_url: json_path(&j, "data.delete_url"), imgur_hash: None });
    }
    let err = json_path(&j, "error.message").unwrap_or_else(|| short(&text, code));
    Err(format!("ImgBB: {err}"))
}

fn imgur(id: &str, data: &[u8], name: &str, ct: &str) -> Result<Done, String> {
    if id.is_empty() {
        return Err(t("Для Imgur нужен Client ID (Настройки в меню значка Кадра). Без регистрации работает Catbox: стрелка ▾ рядом с кнопкой загрузки."));
    }
    let field = if ct.starts_with("video/") { "video" } else { "image" };
    let (ctype, body) = multipart(&[("type".into(), "file".into())], field, name, ct, data);
    let (code, text) = post("https://api.imgur.com/3/image", &[("Authorization".into(), format!("Client-ID {id}"))], &ctype, body)?;
    let j: Value = serde_json::from_str(&text).unwrap_or(Value::Null);
    if let Some(link) = json_path(&j, "data.link") {
        return Ok(Done { url: link, delete_url: None, imgur_hash: json_path(&j, "data.deletehash") });
    }
    let err = json_path(&j, "data.error.message").or_else(|| json_path(&j, "data.error")).unwrap_or_else(|| short(&text, code));
    Err(format!("Imgur: {err}"))
}

fn fill(s: &str, file_name: &str) -> String {
    s.replace("{filename}", file_name).replace("$filename$", file_name)
}

fn value_str(v: &Value) -> String {
    match v {
        Value::String(s) => s.clone(),
        other => other.to_string(),
    }
}

fn custom(u: &Uploader, data: &[u8], name: &str, ct: &str) -> Result<Done, String> {
    let mut url = fill(&u.request_url, name);
    if url.trim().is_empty() {
        return Err(f("У сервиса «{0}» не указан адрес.", &[&u.name]));
    }
    if !u.parameters.is_empty() {
        let q: Vec<String> = u.parameters.iter().map(|(k, v)| format!("{}={}", enc(k), enc(&fill(&value_str(v), name)))).collect();
        url.push(if url.contains('?') { '&' } else { '?' });
        url.push_str(&q.join("&"));
    }
    let headers: Vec<(String, String)> = u.headers.iter().map(|(k, v)| (k.clone(), fill(&value_str(v), name))).collect();
    let (ctype, body) = if u.body.eq_ignore_ascii_case("binary") {
        (ct.to_string(), data.to_vec())
    } else {
        let fields: Vec<(String, String)> = u.arguments.iter().map(|(k, v)| (k.clone(), fill(&value_str(v), name))).collect();
        let field = if u.file_form_name.is_empty() { "file" } else { &u.file_form_name };
        multipart(&fields, field, name, ct, data)
    };
    let (code, text) = post(&url, &headers, &ctype, body)?;
    if !(200..300).contains(&code) {
        return Err(format!("{}: {}", u.name, short(&text, code)));
    }
    let link = if u.url.trim().is_empty() { text.trim().to_string() } else { template(&u.url, &text) };
    if !(link.starts_with("http://") || link.starts_with("https://")) {
        return Err(format!("{}: {}", u.name, f("в ответе не нашлась ссылка. Ответ сервера: {0}", &[&short(&text, 0)])));
    }
    let del = if u.deletion_url.trim().is_empty() { None } else { Some(template(&u.deletion_url, &text)).filter(|d| !d.trim().is_empty()) };
    Ok(Done { url: link.trim().to_string(), delete_url: del, imgur_hash: None })
}

fn post(url: &str, headers: &[(String, String)], content_type: &str, body: Vec<u8>) -> Result<(u16, String), String> {
    let a = agent();
    let mut req = a.post(url).header("Content-Type", content_type);
    for (k, v) in headers {
        req = req.header(k.as_str(), v.as_str());
    }
    let mut resp = req.send(&body[..]).map_err(|e| f("Нет связи с сервером ({0})", &[&e.to_string()]))?;
    let code = resp.status().as_u16();
    let text = resp.body_mut().with_config().limit(16 * 1024 * 1024).read_to_string().unwrap_or_default();
    Ok((code, text))
}

fn enc(s: &str) -> String {
    s.bytes().map(|b| if b.is_ascii_alphanumeric() || b"-_.~".contains(&b) { (b as char).to_string() } else { format!("%{b:02X}") }).collect()
}

/// "{json:data.url}", "$json:files[0].url$", "{response}", "{regex:https?://\S+}" filled from the reply.
pub fn template(tpl: &str, response: &str) -> String {
    let re = regex_lite::Regex::new(r"\{(json|regex|response)(?::((?:[^{}]|\{\d*,?\d*\})*))?\}|\$(json|regex|response)(?::([^$]*))?\$").unwrap();
    let j: Value = serde_json::from_str(response).unwrap_or(Value::Null);
    re.replace_all(tpl, |c: &regex_lite::Captures| {
        let kind = c.get(1).or(c.get(3)).map(|m| m.as_str()).unwrap_or("");
        let arg = c.get(2).or(c.get(4)).map(|m| m.as_str()).unwrap_or("");
        match kind {
            "response" => response.trim().to_string(),
            "json" => json_path(&j, arg).unwrap_or_default(),
            "regex" => {
                let (pat, group) = match arg.rsplit_once('|') {
                    Some((p, g)) if g.chars().all(|ch| ch.is_ascii_digit()) && !g.is_empty() => (p, g.parse::<usize>().ok()),
                    _ => (arg, None),
                };
                regex_lite::Regex::new(pat).ok().and_then(|r| r.captures(response)).map(|m| {
                    let g = group.unwrap_or(if m.len() > 1 { 1 } else { 0 });
                    m.get(g).map(|x| x.as_str().to_string()).unwrap_or_default()
                }).unwrap_or_default()
            }
            _ => c.get(0).unwrap().as_str().to_string(),
        }
    })
    .to_string()
}

pub fn json_path(root: &Value, path: &str) -> Option<String> {
    let mut cur = root;
    for part in path.split('.').map(str::trim).filter(|p| !p.is_empty()) {
        let name = part.split('[').next().unwrap_or("");
        if !name.is_empty() {
            cur = cur.get(name)?;
        }
        for idx in part.split('[').skip(1) {
            let i: usize = idx.trim_end_matches(']').parse().ok()?;
            cur = cur.get(i)?;
        }
    }
    match cur {
        Value::Null => None,
        Value::String(s) => Some(s.clone()),
        other => Some(other.to_string()),
    }
}

/// Deletes a picture from Imgur with the hash it gave at upload time.
pub fn imgur_delete(s: &Settings, hash: &str) -> Result<(), String> {
    *PROXY.lock().unwrap() = proxy_for(s);
    let id = s.imgur_id();
    let mut resp = agent()
        .delete(&format!("https://api.imgur.com/3/image/{}", enc(hash)))
        .header("Authorization", &format!("Client-ID {id}"))
        .call()
        .map_err(|e| f("Нет связи с сервером ({0})", &[&e.to_string()]))?;
    let code = resp.status().as_u16();
    let text = resp.body_mut().read_to_string().unwrap_or_default();
    if (200..300).contains(&code) {
        Ok(())
    } else {
        Err(format!("Imgur: {}", short(&text, code)))
    }
}

/// A test of the proxy settings: a small request to GitHub through them.
pub fn proxy_check(s: &Settings) -> Result<(), String> {
    *PROXY.lock().unwrap() = proxy_for(s);
    agent().get("https://api.github.com/").call().map(|_| ()).map_err(|e| e.to_string())
}
