//! Embeds the mirror's helper (src/mirror/out/dlss5-mirror.exe, built by
//! src/mirror/build.bat) so the exe carries it. A checkout where src/mirror
//! was never built embeds nothing, and prepare() then says so.
use std::path::PathBuf;

fn main() {
    let here = PathBuf::from(std::env::var("CARGO_MANIFEST_DIR").unwrap());
    let src = here.join("..").join("..").join("..").join("mirror").join("out").join("dlss5-mirror.exe");
    let out_dir = PathBuf::from(std::env::var("OUT_DIR").unwrap());
    let data = std::fs::read(&src).unwrap_or_default();
    std::fs::write(out_dir.join("dlss5-mirror.exe"), data).unwrap();
    println!("cargo:rerun-if-changed={}", src.display());
}
