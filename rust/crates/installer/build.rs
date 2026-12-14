//! Embeds the in-game probe add-ons (src/probe/out, built by src/probe/build.bat
//! and by the release workflow's probe job) so the exe carries them and a
//! self-update brings the matching probe. A checkout where src/probe was
//! never built embeds nothing, and the installer then skips the probe.
use std::path::PathBuf;

fn main() {
    let here = PathBuf::from(std::env::var("CARGO_MANIFEST_DIR").unwrap());
    let built = here.join("..").join("..").join("..").join("probe").join("out");
    let out_dir = PathBuf::from(std::env::var("OUT_DIR").unwrap());
    for name in ["dlss5-probe.addon64", "dlss5-probe.addon32"] {
        let src = built.join(name);
        let data = std::fs::read(&src).unwrap_or_default();
        std::fs::write(out_dir.join(name), data).unwrap();
        println!("cargo:rerun-if-changed={}", src.display());
    }
}
