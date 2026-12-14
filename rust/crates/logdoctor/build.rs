//! The newest version of every component the stored reports name: the
//! versions the diagnosis has been checked against (_tools/verdict_check.py
//! replays all of them). A log from something newer gets a line saying the
//! doctor has not seen that version yet.
//!
//! DLSS5_REPORTS points at the corpus when the crate is built from a copy
//! of the workspace (build-wasm.sh); otherwise it is ../../../_tools/reports.

#[path = "src/versions.rs"]
#[allow(dead_code)]
mod versions;

use std::collections::BTreeMap;
use std::path::PathBuf;

fn main() {
    let dir = std::env::var("DLSS5_REPORTS").map(PathBuf::from).unwrap_or_else(|_| {
        PathBuf::from(std::env::var("CARGO_MANIFEST_DIR").unwrap()).join("../../../_tools/reports")
    });
    println!("cargo:rerun-if-env-changed=DLSS5_REPORTS");
    println!("cargo:rerun-if-changed={}", dir.display());
    println!("cargo:rerun-if-changed=src/versions.rs");
    let mut best: BTreeMap<String, String> = BTreeMap::new();
    let mut n = 0usize;
    if let Ok(rd) = std::fs::read_dir(&dir) {
        let mut paths: Vec<PathBuf> = rd.filter_map(|e| e.ok().map(|e| e.path())).collect();
        paths.sort();
        for p in paths {
            if p.extension().and_then(|e| e.to_str()) != Some("txt") {
                continue;
            }
            let Ok(bytes) = std::fs::read(&p) else { continue };
            n += 1;
            let text = String::from_utf8_lossy(&bytes);
            for (c, v) in versions::extract(&text) {
                match best.get(&c) {
                    Some(old) if !versions::newer(&v, old) => {}
                    _ => {
                        best.insert(c, v);
                    }
                }
            }
        }
    }
    let mut out = String::from("/// (component, newest version the stored reports carry)\npub const KNOWN: &[(&str, &str)] = &[\n");
    for (c, v) in &best {
        out.push_str(&format!("    ({c:?}, {v:?}),\n"));
    }
    out.push_str(&format!("];\n/// how many stored reports KNOWN was read from\npub const REPORTS_READ: usize = {n};\n"));
    let dest = PathBuf::from(std::env::var("OUT_DIR").unwrap()).join("known.rs");
    std::fs::write(dest, out).unwrap();
}
