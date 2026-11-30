//! Windows: the app icon and version details inside Kadr.exe (Explorer, the taskbar, installer shortcuts).

fn main() {
    println!("cargo:rerun-if-env-changed=KADR_VERSION");
    println!("cargo:rerun-if-changed=../icons/kadr.ico");
    if std::env::var("CARGO_CFG_TARGET_OS").as_deref() != Ok("windows") {
        return;
    }
    let ver = std::env::var("KADR_VERSION").ok().map(|v| v.trim_start_matches('v').to_string()).filter(|v| !v.is_empty()).unwrap_or_else(|| "0.0.0-dev".into());
    let nums: Vec<u64> = ver.split('-').next().unwrap_or("0").split('.').map(|p| p.parse().unwrap_or(0)).chain([0, 0, 0, 0]).take(4).collect();
    let packed = nums[0] << 48 | nums[1] << 32 | nums[2] << 16 | nums[3];
    let mut res = winresource::WindowsResource::new();
    res.set_icon("../icons/kadr.ico")
        .set("FileDescription", "Kadr")
        .set("ProductName", "Kadr")
        .set("CompanyName", "Kadr")
        .set("LegalCopyright", "MIT License")
        .set("OriginalFilename", "Kadr.exe")
        .set("FileVersion", &ver)
        .set("ProductVersion", &ver)
        .set_version_info(winresource::VersionInfo::FILEVERSION, packed)
        .set_version_info(winresource::VersionInfo::PRODUCTVERSION, packed);
    if let Err(e) = res.compile() {
        // a missing resource compiler only costs the icon, not the build
        println!("cargo:warning=no icon in the exe: {e}");
    }
}
