//! Build a Windows GUI executable. Packaging takes explicit inputs only, never a
//! directory snapshot. Ordinary workspace builds cannot install a dummy app.
use miniz_oxide::deflate::compress_to_vec_zlib;
use sha2::{Digest, Sha256};
use std::fmt::Write;
use std::{env, fs, path::Path, process::Command};

fn main() {
    let output = env::var_os("OUT_DIR").unwrap();
    let out = Path::new(&output);
    let app = input("TT_SETUP_APP", 256 << 20);
    let notice = input("TT_SETUP_NOTICE", 16 << 20);
    assert_eq!(
        app.is_some(),
        notice.is_some(),
        "Set both TT_SETUP_APP and TT_SETUP_NOTICE"
    );
    if let Some(app) = &app {
        let pe = u32::from_le_bytes(app[60..64].try_into().unwrap()) as usize;
        assert!(
            app.starts_with(b"MZ")
                && app.get(pe..pe + 6) == Some(b"PE\0\0\x64\x86")
                && app.get(pe + 24..pe + 26) == Some(&[0x0b, 0x02]),
            "Expected a Windows x64 TentTimer.exe"
        );
    }
    if let Some(bytes) = &notice {
        assert!(
            !std::str::from_utf8(bytes)
                .expect("Notice must be UTF-8")
                .trim()
                .is_empty()
        );
    }

    println!("cargo:rerun-if-changed=../../LICENSE");
    let license = fs::read("../../LICENSE").expect("Read LICENSE");
    // The runtime compiles the exact lengths and hashes. The compressed
    // payload stays outside the PE image so it need not be installed twice.
    let mut source = format!("pub const PACKAGED: bool = {};\n", app.is_some());
    let mut payload = Vec::new();
    for (name, bytes) in [
        ("APP", app.as_deref().unwrap_or_default()),
        ("LICENSE", license.as_slice()),
        ("NOTICE", notice.as_deref().unwrap_or_default()),
    ] {
        let compressed = compress_to_vec_zlib(bytes, 8);
        writeln!(
            source,
            r#"const {name}: Entry = Entry {{ packed: {}, size: {}, hash: "{:x}" }};"#,
            compressed.len(),
            bytes.len(),
            Sha256::digest(bytes)
        )
        .unwrap();
        payload.extend(compressed);
    }
    // Future Authenticode signatures append an eight-byte-aligned certificate.
    payload.resize(payload.len().next_multiple_of(8), 0);
    writeln!(source, "const PAYLOAD_SIZE: usize = {};", payload.len()).unwrap();
    writeln!(
        source,
        r#"const PAYLOAD_HASH: &str = "{:x}";"#,
        Sha256::digest(&payload)
    )
    .unwrap();
    fs::write(out.join("payload.bin"), payload).unwrap();
    fs::write(out.join("payload.rs"), source).unwrap();
    if env::var("CARGO_CFG_TARGET_OS").unwrap() == "windows" {
        resources(out);
    }
}

fn input(name: &str, limit: u64) -> Option<Vec<u8>> {
    println!("cargo:rerun-if-env-changed={name}");
    let input = env::var_os(name)?;
    let path = Path::new(&input);
    assert!(path.is_absolute(), "{name} must be an absolute path");
    println!("cargo:rerun-if-changed={}", path.display());
    let meta = fs::symlink_metadata(path).unwrap();
    assert!(
        meta.is_file() && (1..=limit).contains(&meta.len()),
        "Invalid {name}"
    );
    Some(fs::read(path).unwrap())
}

fn resources(out: &Path) {
    const ICO: &str = "../../assets/icons/tenttimer.ico";
    println!("cargo:rerun-if-changed={ICO}");
    println!("cargo:rerun-if-changed=setup.manifest");
    println!("cargo:rerun-if-env-changed=WINDRES");
    fs::copy(ICO, out.join("tenttimer.ico")).unwrap();
    let version = env!("CARGO_PKG_VERSION");
    fs::write(
        out.join("setup.manifest"),
        include_str!("setup.manifest").replace("@VERSION@", version),
    )
    .unwrap();
    let numeric = version.replace('.', ",");
    let rc = format!(
        r#"
1 ICON "tenttimer.ico"
1 24 "setup.manifest"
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
      VALUE "FileDescription", "TentTimer Setup\0"
      VALUE "FileVersion", "{version}.0\0"
      VALUE "InternalName", "TentTimer.Setup\0"
      VALUE "LegalCopyright", "Copyright (c) FordGantt\0"
      VALUE "OriginalFilename", "TentTimer-v{version}-Setup-x64.exe\0"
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
    fs::write(out.join("setup.rc"), rc).unwrap();
    let msvc = env::var("CARGO_CFG_TARGET_ENV").unwrap() == "msvc";
    let (mut command, resource) = if msvc {
        println!("cargo:rustc-link-arg=/MANIFEST:NO");
        let mut rc = Command::new("rc.exe");
        rc.args(["/nologo", "/fosetup.res", "setup.rc"]);
        (rc, "setup.res")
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
        windres.args(["-O", "coff", "-i", "setup.rc", "-o", "setup.o"]);
        (windres, "setup.o")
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
