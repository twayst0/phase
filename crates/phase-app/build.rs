//! Embeds the icon, version info and manifest (PerMonitorV2 DPI, Common Controls v6, UTF-8) into
//! phase.exe. Works with MSVC (rc.exe) and MinGW / cross-compilation (windres).
use std::{env, fs, path::PathBuf};

fn main() {
    println!("cargo:rerun-if-changed=build.rs");
    println!("cargo:rerun-if-changed=resources/phase.exe.manifest");
    println!("cargo:rerun-if-changed=../../brand/icon.ico");
    println!("cargo:rerun-if-changed=../../ui/index.html");
    if env::var("CARGO_CFG_TARGET_OS").as_deref() != Ok("windows") {
        return;
    }
    let manifest_dir = PathBuf::from(env::var("CARGO_MANIFEST_DIR").unwrap());
    let out = PathBuf::from(env::var("OUT_DIR").unwrap());
    let esc = |p: PathBuf| p.to_string_lossy().replace('\\', "/");
    let icon = esc(manifest_dir.join("../../brand/icon.ico"));
    let manifest = esc(manifest_dir.join("resources").join("phase.exe.manifest"));
    let ver = env::var("CARGO_PKG_VERSION").unwrap();
    // what the file's properties show: "1" for 1.0.0
    let mut shown = ver.as_str();
    while let Some(s) = shown.strip_suffix(".0") {
        shown = s;
    }
    let mut parts: Vec<u32> = ver.split(['.', '-']).filter_map(|p| p.parse().ok()).collect();
    parts.resize(4, 0);
    let v = format!("{},{},{},{}", parts[0], parts[1], parts[2], parts[3]);
    let rc = format!(
        r#"#pragma code_page(65001)
1 ICON "{icon}"
1 24 "{manifest}"
1 VERSIONINFO
FILEVERSION {v}
PRODUCTVERSION {v}
FILEOS 0x40004
FILETYPE 0x1
BEGIN
  BLOCK "StringFileInfo"
  BEGIN
    BLOCK "040904B0"
    BEGIN
      VALUE "CompanyName", "phase"
      VALUE "FileDescription", "phase"
      VALUE "FileVersion", "{shown}"
      VALUE "InternalName", "phase"
      VALUE "LegalCopyright", "MIT License"
      VALUE "OriginalFilename", "phase.exe"
      VALUE "ProductName", "phase {shown}"
      VALUE "ProductVersion", "{shown}"
    END
  END
  BLOCK "VarFileInfo"
  BEGIN
    VALUE "Translation", 0x409, 1200
  END
END
"#
    );
    let rc_path = out.join("phase.rc");
    fs::write(&rc_path, rc).unwrap();
    embed_resource::compile(&rc_path, embed_resource::NONE)
        .manifest_required()
        .unwrap();
}
