//! Puts the icon and version on halyard.exe. Other systems need nothing here.
use std::{env, fs, path::PathBuf, process::Command};

fn main() {
    println!("cargo:rerun-if-changed=assets/icon.ico");
    println!("cargo:rerun-if-changed=build.rs");
    if env::var("CARGO_CFG_TARGET_OS").as_deref() != Ok("windows") { return; }
    let out = PathBuf::from(env::var("OUT_DIR").unwrap());
    let icon = PathBuf::from(env::var("CARGO_MANIFEST_DIR").unwrap()).join("assets/icon.ico");
    let v = env::var("CARGO_PKG_VERSION").unwrap();
    let four = format!("{},0", v.split(['-', '+']).next().unwrap().replace('.', ","));
    let rc = format!(r#"1 ICON "{}"
1 VERSIONINFO
FILEVERSION {four}
PRODUCTVERSION {four}
BEGIN
  BLOCK "StringFileInfo"
  BEGIN
    BLOCK "040904B0"
    BEGIN
      VALUE "FileDescription", "Halyard"
      VALUE "ProductName", "Halyard"
      VALUE "FileVersion", "{v}"
      VALUE "ProductVersion", "{v}"
      VALUE "OriginalFilename", "halyard.exe"
    END
  END
  BLOCK "VarFileInfo"
  BEGIN
    VALUE "Translation", 0x409, 1200
  END
END
"#, icon.display().to_string().replace('\\', "/"));
    fs::write(out.join("halyard.rc"), rc).unwrap();
    let object = out.join("halyard.res.o");
    let tool = if cfg!(windows) { "windres" } else { "x86_64-w64-mingw32-windres" };
    match Command::new(tool).arg(out.join("halyard.rc")).arg("-O").arg("coff").arg("-o").arg(&object).status() {
        Ok(s) if s.success() => println!("cargo:rustc-link-arg-bins={}", object.display()),
        r => println!("cargo:warning=halyard.exe will have no icon: {tool} gave {r:?}"),
    }
}
