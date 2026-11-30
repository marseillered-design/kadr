//! Self-update from the GitHub Releases of the repository that built this copy, with the same file names and
//! install methods as the C# and Qt versions — so copies installed by those versions update into this one:
//! - Windows: Kadr-Setup-Windows.exe runs silently (installed copies) or Kadr.exe swaps itself (portable);
//! - macOS: the new Kadr.app from the .dmg replaces the running one;
//! - Linux: the AppImage replaces itself; .deb / .rpm install with the system's password prompt (only on a click).
//! Every download is checked against the SHA-256 GitHub publishes for it.

use std::path::{Path, PathBuf};

use sha2::{Digest, Sha256};

/// Stamped by the release build from the tag ("1.5.0"); "0.0.0-dev" for every other build.
pub fn version() -> &'static str {
    option_env!("KADR_VERSION").map(|v| v.trim_start_matches('v')).filter(|v| !v.is_empty()).unwrap_or("0.0.0-dev")
}

/// The repository that built this copy (forks update from themselves).
pub fn repo() -> &'static str {
    option_env!("KADR_REPO").filter(|r| r.contains('/')).unwrap_or("marseillered-design/kadr")
}

/// Tests point the updater at a local stand-in for GitHub (KADR_UPDATE_TEST=http://127.0.0.1:port).
fn test_server() -> Option<String> {
    std::env::var("KADR_UPDATE_TEST").ok().filter(|s| s.starts_with("http://127.0.0.1:"))
}

/// Builds not made for a release never update themselves.
pub fn is_dev() -> bool {
    version().starts_with("0.0.0") && test_server().is_none()
}

pub fn compare(a: &str, b: &str) -> std::cmp::Ordering {
    let parse = |v: &str| -> [u32; 3] {
        let mut out = [0; 3];
        for (i, p) in v.trim_start_matches('v').split('-').next().unwrap_or("").split('.').take(3).enumerate() {
            out[i] = p.parse().unwrap_or(0);
        }
        out
    };
    parse(a).cmp(&parse(b))
}

#[derive(Clone, Copy, PartialEq, Debug)]
pub enum Kind {
    Setup,
    Portable,
    Mac,
    AppImage,
    Deb,
    Rpm,
}

impl Kind {
    /// .deb / .rpm need the system password, so they install only when the user clicks.
    pub fn needs_password(self) -> bool {
        matches!(self, Kind::Deb | Kind::Rpm)
    }

    fn asset(self) -> &'static str {
        match self {
            Kind::Setup => "Kadr-Setup-Windows.exe",
            Kind::Portable => "Kadr.exe",
            Kind::Mac => {
                if cfg!(target_arch = "aarch64") {
                    "Kadr-macOS-AppleSilicon.dmg"
                } else {
                    "Kadr-macOS-Intel.dmg"
                }
            }
            Kind::AppImage => "Kadr-Linux-x86_64.AppImage",
            Kind::Deb => "Kadr-Linux-amd64.deb",
            Kind::Rpm => "Kadr-Linux-x86_64.rpm",
        }
    }
}

fn exe() -> PathBuf {
    let p = std::env::current_exe().unwrap_or_default();
    // links resolved on macOS / Linux; on Windows canonicalize would add a \\?\ prefix
    if cfg!(windows) { p } else { p.canonicalize().unwrap_or(p) }
}

fn app_bundle() -> Option<PathBuf> {
    exe().ancestors().find(|p| p.extension().map(|e| e == "app").unwrap_or(false)).map(Path::to_path_buf)
}

/// How this copy was installed; None = unknown (it is not touched then).
pub fn kind() -> Option<Kind> {
    if cfg!(windows) {
        let dir = exe().parent()?.to_path_buf();
        return Some(if dir.join("unins000.exe").exists() { Kind::Setup } else { Kind::Portable });
    }
    if cfg!(target_os = "macos") {
        return app_bundle().map(|_| Kind::Mac);
    }
    if std::env::var_os("APPIMAGE").is_some() {
        return Some(Kind::AppImage);
    }
    if exe().starts_with("/opt/kadr") {
        if Path::new("/var/lib/dpkg/info/kadr.list").exists() {
            return Some(Kind::Deb);
        }
        if std::process::Command::new("rpm").args(["-q", "kadr"]).output().map(|o| o.status.success()).unwrap_or(false) {
            return Some(Kind::Rpm);
        }
    }
    None
}

#[derive(Clone, Debug)]
pub struct Release {
    pub version: String,
    pub kind: Kind,
    url: String,
    size: u64,
    sha256: Option<String>,
}

fn agent() -> ureq::Agent {
    ureq::Agent::config_builder()
        .tls_config(ureq::tls::TlsConfig::builder().provider(ureq::tls::TlsProvider::NativeTls).root_certs(ureq::tls::RootCerts::PlatformVerifier).build())
        .timeout_global(Some(std::time::Duration::from_secs(600)))
        .user_agent("Kadr-Updater")
        .build()
        .into()
}

fn api_base() -> String {
    test_server().unwrap_or_else(|| "https://api.github.com".into())
}

fn download_prefix() -> String {
    match test_server() {
        Some(t) => format!("{t}/"),
        None => format!("https://github.com/{}/releases/download/", repo()),
    }
}

/// The newest release and this system's file in it.
pub fn latest(kind: Kind) -> Result<Release, String> {
    let url = format!("{}/repos/{}/releases/latest", api_base(), repo());
    let mut resp = agent().get(&url).header("Accept", "application/vnd.github+json").call().map_err(|e| e.to_string())?;
    let text = resp.body_mut().read_to_string().map_err(|e| e.to_string())?;
    let d: serde_json::Value = serde_json::from_str(&text).map_err(|e| e.to_string())?;
    let version = d["tag_name"].as_str().ok_or("no release information")?.trim_start_matches('v').to_string();
    let mut r = Release { version, kind, url: String::new(), size: 0, sha256: None };
    for a in d["assets"].as_array().into_iter().flatten() {
        if a["name"].as_str() == Some(kind.asset()) {
            r.url = a["browser_download_url"].as_str().unwrap_or("").to_string();
            r.size = a["size"].as_u64().unwrap_or(0);
            r.sha256 = a["digest"].as_str().and_then(|d| d.strip_prefix("sha256:")).map(str::to_lowercase);
        }
    }
    Ok(r)
}

fn temp_dir() -> PathBuf {
    std::env::temp_dir().join("KadrUpdate")
}

/// Downloads the file and checks its size and SHA-256.
pub fn download(r: &Release) -> Result<PathBuf, String> {
    if r.url.is_empty() || !r.url.starts_with(&download_prefix()) {
        return Err("no download for this system in the release".into());
    }
    let resp = agent().get(&r.url).call().map_err(|e| e.to_string())?;
    let data = resp.into_body().into_with_config().limit(1 << 30).read_to_vec().map_err(|e| e.to_string())?;
    if r.size > 0 && data.len() as u64 != r.size {
        return Err("the download is incomplete".into());
    }
    if let Some(want) = &r.sha256 {
        let got: String = Sha256::digest(&data).iter().map(|b| format!("{b:02x}")).collect();
        if &got != want {
            return Err("the download does not match the release (SHA-256)".into());
        }
    }
    let dir = temp_dir();
    std::fs::create_dir_all(&dir).map_err(|e| e.to_string())?;
    let path = dir.join(format!("{}-{}", r.version, r.kind.asset()));
    std::fs::write(&path, &data).map_err(|e| e.to_string())?;
    Ok(path)
}

/// Starts Kadr again a little later, once this copy is gone (the new one also waits for it: --updated).
#[cfg(not(windows))]
fn relaunch_later(command: &str) {
    let _ = std::process::Command::new("/bin/sh").args(["-c", &format!("sleep 2; {command}")]).spawn();
}

#[cfg(not(windows))]
fn quote(p: &Path) -> String {
    format!("'{}'", p.to_string_lossy().replace('\'', "'\\''"))
}

/// Puts the new version in place and starts it; the caller quits right after.
pub fn install(r: &Release, file: &Path) -> Result<(), String> {
    match r.kind {
        #[cfg(windows)]
        Kind::Setup => {
            // the setup closes Kadr, replaces it and starts it again (its [Run] entry for silent installs)
            std::process::Command::new(file).args(["/VERYSILENT", "/SUPPRESSMSGBOXES", "/NORESTART", "/SP-", "/CLOSEAPPLICATIONS"]).spawn().map_err(|e| e.to_string())?;
            Ok(())
        }
        #[cfg(windows)]
        Kind::Portable => {
            // a running .exe can be renamed but not overwritten
            let exe = exe();
            let old = exe.with_extension("old.exe");
            let _ = std::fs::remove_file(&old);
            std::fs::rename(&exe, &old).map_err(|e| e.to_string())?;
            if let Err(e) = std::fs::copy(file, &exe) {
                let _ = std::fs::rename(&old, &exe);
                return Err(e.to_string());
            }
            std::process::Command::new(&exe).args(["--tray", "--updated"]).spawn().map_err(|e| e.to_string())?;
            Ok(())
        }
        #[cfg(target_os = "macos")]
        Kind::Mac => {
            let bundle = app_bundle().ok_or("not inside Kadr.app")?;
            let mnt = std::env::temp_dir().join(format!("kadr-dmg-{}", std::process::id()));
            let _ = std::fs::create_dir_all(&mnt);
            let run = |args: &[&str]| std::process::Command::new(args[0]).args(&args[1..]).output().map_err(|e| e.to_string()).and_then(|o| if o.status.success() { Ok(()) } else { Err(String::from_utf8_lossy(&o.stderr).trim().to_string()) });
            run(&["hdiutil", "attach", "-nobrowse", "-noautoopen", "-mountpoint", &mnt.to_string_lossy(), &file.to_string_lossy()])?;
            let name = bundle.file_name().map(|n| n.to_string_lossy().to_string()).unwrap_or_else(|| "Kadr.app".into());
            let new = bundle.with_file_name(format!("{name}.new"));
            let old = bundle.with_file_name(format!("{name}.old"));
            let _ = std::fs::remove_dir_all(&new);
            let _ = std::fs::remove_dir_all(&old);
            let copied = run(&["ditto", &mnt.join("Kadr.app").to_string_lossy(), &new.to_string_lossy()]);
            let _ = run(&["hdiutil", "detach", &mnt.to_string_lossy(), "-quiet"]);
            copied?;
            std::fs::rename(&bundle, &old).map_err(|e| e.to_string())?;
            if let Err(e) = std::fs::rename(&new, &bundle) {
                let _ = std::fs::rename(&old, &bundle);
                return Err(e.to_string());
            }
            let _ = std::fs::remove_dir_all(&old);
            relaunch_later(&format!("open -n {} --args --tray --updated", quote(&bundle)));
            Ok(())
        }
        #[cfg(target_os = "linux")]
        Kind::AppImage => {
            let target = PathBuf::from(std::env::var_os("APPIMAGE").ok_or("no APPIMAGE")?);
            let tmp = target.with_extension("new");
            std::fs::copy(file, &tmp).map_err(|e| e.to_string())?;
            use std::os::unix::fs::PermissionsExt;
            std::fs::set_permissions(&tmp, std::fs::Permissions::from_mode(0o755)).map_err(|e| e.to_string())?;
            std::fs::rename(&tmp, &target).map_err(|e| e.to_string())?;
            relaunch_later(&format!("exec {} --tray --updated", quote(&target)));
            Ok(())
        }
        #[cfg(target_os = "linux")]
        Kind::Deb | Kind::Rpm => {
            let f = file.to_string_lossy().to_string();
            let cmd: Vec<&str> = if r.kind == Kind::Deb {
                vec!["pkexec", "apt-get", "install", "-y", "--allow-downgrades", &f]
            } else if std::process::Command::new("which").arg("dnf").output().map(|o| o.status.success()).unwrap_or(false) {
                vec!["pkexec", "dnf", "install", "-y", &f]
            } else {
                vec!["pkexec", "rpm", "-U", "--force", &f]
            };
            let out = std::process::Command::new(cmd[0]).args(&cmd[1..]).output().map_err(|e| e.to_string())?;
            if !out.status.success() {
                let msg = String::from_utf8_lossy(if out.stderr.is_empty() { &out.stdout } else { &out.stderr }).trim().to_string();
                let tail: String = msg.chars().rev().take(300).collect::<Vec<_>>().into_iter().rev().collect();
                return Err(if tail.is_empty() { "install cancelled".into() } else { tail });
            }
            relaunch_later("exec /opt/kadr/kadr --tray --updated");
            Ok(())
        }
        #[allow(unreachable_patterns)]
        _ => Err("this copy of Kadr can’t update itself".into()),
    }
}

/// After an update: the previous .exe (portable Windows) and the downloads go.
pub fn cleanup() {
    #[cfg(windows)]
    {
        let _ = std::fs::remove_file(exe().with_extension("old.exe"));
    }
    let _ = std::fs::remove_dir_all(temp_dir());
}
