use std::{env, fs, path::Path, process::Command};
fn main() {
    let out = env::var_os("OUT_DIR").unwrap();
    resources(Path::new(&out));
}
fn resources(out: &Path) {
    const ICO: &str = "../../assets/icons/tenttimer.ico";
    println!("cargo:rerun-if-changed={ICO}");
    println!("cargo:rerun-if-changed=app.manifest");
    println!("cargo:rerun-if-env-changed=WINDRES");
    fs::copy(ICO, out.join("tenttimer.ico")).unwrap();
    fs::write(
        out.join("app.manifest"),
        include_str!("app.manifest").replace("@VERSION@", env!("CARGO_PKG_VERSION")),
    )
    .unwrap();
    let version = env!("CARGO_PKG_VERSION");
    let numeric = version.replace('.', ",");
    let rc = format!(
        r#"
1 ICON "tenttimer.ico"
1 24 "app.manifest"
1 VERSIONINFO
FILEVERSION {numeric},0
PRODUCTVERSION {numeric},0
FILEFLAGSMASK 0x3f
FILEFLAGS 0
FILEOS 0x40004
FILETYPE 1
FILESUBTYPE 0
BEGIN
  BLOCK "StringFileInfo"
  BEGIN
    BLOCK "040904B0"
    BEGIN
      VALUE "CompanyName", "FordGantt\0"
      VALUE "FileDescription", "TentTimer\0"
      VALUE "FileVersion", "{version}.0\0"
      VALUE "InternalName", "TentTimer\0"
      VALUE "LegalCopyright", "Copyright (c) FordGantt\0"
      VALUE "OriginalFilename", "TentTimer.exe\0"
      VALUE "ProductName", "TentTimer\0"
      VALUE "ProductVersion", "{version}\0"
    END
  END
  BLOCK "VarFileInfo"
  BEGIN
    VALUE "Translation", 0x0409, 1200
  END
END
"#
    );
    fs::write(out.join("app.rc"), rc).unwrap();
    let msvc = env::var("CARGO_CFG_TARGET_ENV").unwrap() == "msvc";
    let (mut command, resource) = if msvc {
        println!("cargo:rustc-link-arg=/MANIFEST:NO");
        let mut rc = Command::new("rc.exe");
        rc.args(["/nologo", "/foapp.res", "app.rc"]);
        (rc, "app.res")
    } else {
        // MinGW may append its own manifest. Discard only that input,
        // preserving the rest of the linker script and our resources.
        // A -B search prefix can be split by GCC when OUT_DIR has spaces.
        let script = out.join("resources.ld");
        fs::write(
            &script,
            "SECTIONS { /DISCARD/ : { *default-manifest.o(.rsrc) } } INSERT BEFORE .rsrc;",
        )
        .unwrap();
        println!("cargo:rustc-link-arg=-Xlinker");
        println!("cargo:rustc-link-arg=--script={}", script.display());
        let mut windres = Command::new(env::var_os("WINDRES").unwrap_or_else(|| "windres".into()));
        windres.args(["-O", "coff", "-i", "app.rc", "-o", "app.o"]);
        (windres, "app.o")
    };
    assert!(
        command
            .current_dir(out)
            .status()
            .expect("Run Windows resource compiler")
            .success()
    );
    println!("cargo:rustc-link-arg={}", out.join(resource).display());
}
