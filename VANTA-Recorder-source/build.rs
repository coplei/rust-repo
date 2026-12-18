//! Incrusta en el .exe los iconos de VANTA (assets/*.ico, generados con assets/make_icons.ps1)
//! y la información de versión. Necesita `windres` (MinGW) en el PATH; si no está,
//! el programa se compila igual, solo que sin icono.

use std::path::PathBuf;
use std::process::Command;

fn main() {
    println!("cargo:rerun-if-changed=build.rs");
    println!("cargo:rerun-if-changed=assets/vanta.ico");
    println!("cargo:rerun-if-changed=assets/vanta_rec.ico");
    let out = PathBuf::from(std::env::var("OUT_DIR").unwrap());
    let assets = PathBuf::from(std::env::var("CARGO_MANIFEST_DIR").unwrap()).join("assets");
    std::fs::copy(assets.join("vanta.ico"), out.join("vanta.ico")).expect("assets/vanta.ico");
    std::fs::copy(assets.join("vanta_rec.ico"), out.join("vanta_rec.ico")).expect("assets/vanta_rec.ico");

    let ver = env!("CARGO_PKG_VERSION");
    let nums: Vec<&str> = ver.split('.').collect();
    let comma = format!("{},{},{},0", nums[0], nums[1], nums[2]);
    let rc = format!(
        r#"#pragma code_page(65001)
1 ICON "vanta.ico"
2 ICON "vanta_rec.ico"
1 VERSIONINFO
FILEVERSION {comma}
PRODUCTVERSION {comma}
FILEOS 0x40004
FILETYPE 0x1
BEGIN
  BLOCK "StringFileInfo"
  BEGIN
    BLOCK "0C0A04B0"
    BEGIN
      VALUE "CompanyName", "BySpear"
      VALUE "FileDescription", "VANTA by BySpear - grabador de pantalla y capturas"
      VALUE "ProductName", "VANTA"
      VALUE "FileVersion", "{ver}"
      VALUE "ProductVersion", "{ver}"
      VALUE "OriginalFilename", "VANTA.exe"
      VALUE "InternalName", "VANTA"
      VALUE "LegalCopyright", "BySpear"
    END
  END
  BLOCK "VarFileInfo"
  BEGIN
    VALUE "Translation", 0x0C0A, 1200
  END
END
"#
    );
    std::fs::write(out.join("app.rc"), rc).unwrap();
    let obj = out.join("app_res.o");
    let ok = Command::new("windres")
        .current_dir(&out)
        .args(["--input-format=rc", "--output-format=coff", "-i", "app.rc", "-o"])
        .arg(&obj)
        .status()
        .map(|s| s.success())
        .unwrap_or(false);
    if ok {
        println!("cargo:rustc-link-arg-bins={}", obj.display());
    } else {
        println!("cargo:warning=windres no disponible: el .exe se compila sin icono");
    }
}
