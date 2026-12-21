//! Puts the icon in rustypdf.exe, and pdfium.dll next to the built exe and test exes.

use std::path::{Path, PathBuf};

fn main() {
    println!("cargo:rerun-if-changed=assets/rustypdf.rc");
    println!("cargo:rerun-if-changed=assets/rustypdf.ico");
    println!("cargo:rerun-if-changed=assets/rustypdf-file.ico");
    println!("cargo:rerun-if-changed=vendor/pdfium/bin/pdfium.dll");
    if std::env::var("CARGO_CFG_TARGET_OS").as_deref() == Ok("windows") {
        embed_resource::compile("assets/rustypdf.rc", embed_resource::NONE).manifest_optional().unwrap();
    }
    copy_pdfium();
}

/// `cargo run` and `cargo test` need pdfium.dll beside the exe, as the installed app does.
fn copy_pdfium() {
    let dll = Path::new("vendor/pdfium/bin/pdfium.dll");
    if !dll.exists() {
        println!("cargo:warning=vendor/pdfium/bin/pdfium.dll is missing: run scripts/fetch_pdfium.sh");
        return;
    }
    // OUT_DIR is inside target/<triple>/<profile>/build/
    let out = PathBuf::from(std::env::var("OUT_DIR").unwrap());
    let Some(profile) = out.ancestors().find(|d| d.file_name().is_some_and(|n| n == "build")).and_then(Path::parent) else {
        return;
    };
    for dir in [profile.to_path_buf(), profile.join("deps")] {
        let _ = std::fs::create_dir_all(&dir);
        let _ = std::fs::copy(dll, dir.join("pdfium.dll"));
    }
}
