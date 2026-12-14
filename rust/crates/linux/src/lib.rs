//! dlss5-autopilot-linux: scan, install, uninstall and status for Proton /
//! Wine games on Linux, plus the Steam Deck checks. See README.md.

#![allow(clippy::result_large_err)]

pub mod deck;
pub mod deck_fg;
pub mod deck_install;
pub mod detect;
pub mod download;
pub mod hw;
pub mod install;
pub mod launch;
pub mod record;
pub mod scan;
pub mod vdf;

use std::path::Path;
use std::sync::Mutex;

static CWD: Mutex<()> = Mutex::new(());

/// Run `f` with the working directory set to `dir`, then put it back.
///
/// reshade_ini and the sources caches build their paths with dlss5-core's
/// py::path, which is ntpath: an absolute Linux path comes out with
/// backslashes and would name a file in the current folder. Handed a bare
/// relative name inside `dir` instead, the same code writes the right file
/// on both systems.
pub fn in_dir<T>(dir: &Path, f: impl FnOnce() -> T) -> Result<T, String> {
    let _g = CWD.lock().unwrap_or_else(|e| e.into_inner());
    let back = std::env::current_dir().map_err(|e| format!("current folder: {e}"))?;
    std::env::set_current_dir(dir).map_err(|e| format!("{}: {e}", dir.display()))?;
    let r = f();
    let _ = std::env::set_current_dir(back);
    Ok(r)
}

#[cfg(test)]
pub(crate) mod testdir {
    use std::path::{Path, PathBuf};

    /// A scratch folder under the system temp dir, removed on drop.
    pub struct TestDir(PathBuf);

    impl TestDir {
        pub fn new(tag: &str) -> TestDir {
            let p = std::env::temp_dir().join(format!("dlss5-linux-test-{tag}-{}", std::process::id()));
            let _ = std::fs::remove_dir_all(&p);
            std::fs::create_dir_all(&p).unwrap();
            TestDir(p)
        }
        pub fn path(&self, rel: &str) -> PathBuf {
            self.0.join(rel)
        }
        pub fn write(&self, p: &Path, s: &str) {
            std::fs::create_dir_all(p.parent().unwrap()).unwrap();
            std::fs::write(p, s).unwrap();
        }
        pub fn mkdir(&self, p: &Path) {
            std::fs::create_dir_all(p).unwrap();
        }
    }

    impl Drop for TestDir {
        fn drop(&mut self) {
            let _ = std::fs::remove_dir_all(&self.0);
        }
    }
}
