//! install(): the refusals made before the first write (installer.py
//! 2976-3015, 3091-3115). Phase 2 (the writes) continues here.

use super::*;
/// FIXED (preflight-denied, MEDIUM): tempfile's write test with the
/// retries bounded. CPython retries "access denied" while the target is a
/// folder (a name taken by a folder or a file being deleted answers the
/// same way) - 10000 names, measured still retrying after 120 s on a
/// write-denied folder (2026-11-28) - and then says "[Errno 17] No usable
/// temporary file name found", so the Xbox hint and "run as administrator"
/// never appeared. Eight names, then the refusal is the folder's.
pub fn write_probe(root: &str, prefix: &str) -> PyResult<()> {
    use std::io::Write;
    #[cfg(windows)]
    use std::os::windows::fs::OpenOptionsExt;
    let mut denied = 0;
    for _ in 0..10000 {
        let f = pp::join(root, &format!("{prefix}{}", dlss5_core::py::tempfile::rand_name()));
        let mut o = std::fs::OpenOptions::new();
        o.read(true).write(true).create_new(true);
        #[cfg(windows)]
        o.custom_flags(0x0400_0000); // FILE_FLAG_DELETE_ON_CLOSE (O_TEMPORARY)
        match o.open(&f) {
            Ok(mut h) => return h.write_all(b"x").map_err(|e| pyfs::crt_err(&e, &f)),
            Err(e) if e.kind() == std::io::ErrorKind::AlreadyExists => continue,
            Err(e) if e.kind() == std::io::ErrorKind::PermissionDenied && pyfs::isdir_quiet(root) => {
                denied += 1;
                if denied >= 8 {
                    return Err(pyfs::crt_err(&e, &f));
                }
            }
            Err(e) => return Err(pyfs::crt_err(&e, &f)),
        }
    }
    Err(PyErr::os("FileExistsError", Some(17), None, "No usable temporary file name found"))
}

#[cfg(all(test, windows))]
mod tests {
    #[test]
    fn denied_folder_is_refused_fast() {
        let d = std::env::temp_dir().join(format!("bf_denied_{}", std::process::id()));
        std::fs::create_dir_all(&d).unwrap();
        let user = std::env::var("USERNAME").unwrap();
        let ds = d.to_string_lossy().into_owned();
        let icacls = |args: &[&str]| std::process::Command::new("icacls").arg(&ds).args(args).output().unwrap();
        icacls(&["/deny", &format!("{user}:(W,AD)")]);
        let t = std::time::Instant::now();
        let r = super::write_probe(&ds, ".probe-");
        icacls(&["/remove:d", &user]);
        let _ = std::fs::remove_dir_all(&d);
        let e = r.unwrap_err();
        assert_eq!(e.cls, "PermissionError", "{e:?}");
        assert!(t.elapsed().as_secs() < 10);
    }
}

pub fn install_error(msg: impl Into<String>) -> PyErr {
    PyErr::new("InstallError", msg.into())
}

/// Fail early and clearly instead of part way through with a traceback:
/// the folder not being writable and the game holding its files open.
pub fn preflight(g: &Game) -> PyResult<()> {
    let root = g.install_dir();
    if !pyfs::isdir_quiet(&root) {
        return Err(install_error(format!("{root} does not exist.")));
    }
    if let Err(e) = write_probe(&root, ".dlss5-autopilot-write-test-") {
        if e.cls == "PermissionError" {
            if games::is_locked_store_path(&root) {
                // Xbox / Game Pass: owned by the system, elevation does not help.
                dlss5_core::log::write(&format!("preflight: cannot write into {root}: {}", e.msg), "warn");
                return Err(install_error(format!("No permission to write into:\n{root}\n\n{}", games::XBOX_HINT)));
            }
            return Err(install_error(format!(
                "No permission to write into:\n{root}\n\nClose the game if it is running, then try again. If that \
is not it, right-click dlss5-autopilot.exe and choose 'Run as administrator' - some games installed outside \
Steam or Epic sit in folders only an administrator can write to."
            )));
        }
        if e.isa("OSError") {
            if dlss5_net::net::is_disk_full(Some(&e)) {
                let cache = net().cache.to_string_lossy().into_owned();
                return Err(install_error(dlss5_net::net::disk_full_message(&e, Some(&root), Some(&cache))));
            }
            return Err(install_error(format!("Cannot write into {root}: {}", e.msg)));
        }
        return Err(e);
    }
    if let Some(exe) = &g.exe {
        let n = pp::name(exe);
        if running_processes().contains(&n.to_lowercase()) {
            return Err(install_error(format!(
                "{n} is running. Close the game first - Windows will not let anything replace files a running \
program has open, and a half-finished install is worse than none."
            )));
        }
    }
    Ok(())
}

/// The refusals at the very top of install(), in its order, before
/// anything is written: unsupported, a Remix game off the remix route,
/// a card no route can run DLSS on (#770), then preflight.
pub fn refuse_first(g: &Game, opt: &Options) -> PyResult<()> {
    // "the version list is 14h old" is a sentence about one install.
    net().state.lock().unwrap().last_fallback = None;
    // The detection walk is remembered per folder; writing into it makes
    // that memory wrong.
    dlss5_dlss::forget_walk(Some(&g.folder));
    dlss5_dlss::forget_walk(Some(&g.install_dir()));
    let (ok, why) = check_supported(g);
    if !ok {
        return Err(install_error(jstr(&why)));
    }
    // A ReShade proxy crashes a Remix game before it draws (GTA IV); on DX9
    // our d3d9.dll would land on the Remix runtime itself.
    if opt.path != ROUTE_REMIX && dlss5_remix::is_remix_game(Path::new(&g.install_dir())) {
        return Err(install_error(
            "This game has an RTX Remix mod installed (its .trex runtime is in the folder).\n\nOnly the remix route \
works here: it puts DLSS 5 inside the Remix runtime. Every other route installs ReShade, which crashes a Remix game \
before it draws a frame - and on DirectX 9 it would write over the Remix runtime itself.\n\nChoose the remix route, \
or uninstall the Remix mod first.",
        ));
    }
    if !opt.ignore_gpu_mismatch {
        if let Some(nd) = gpu_no_dlss().filter(|s| !s.is_empty()) {
            return Err(install_error(nd));
        }
    }
    // CheekyFoveatedDLSS's loader or its dxgi2.dll chain under a name this
    // install writes: named, nothing touched.
    let mut why_cheeky = dlss5_core::pe::cheeky_refusal(Path::new(&g.install_dir()), &crate::cheeky_names(g, opt)?);
    if why_cheeky.is_empty() {
        why_cheeky = crate::mod_manager_refusal(&g.install_dir());
    }
    if !why_cheeky.is_empty() {
        return Err(install_error(why_cheeky));
    }
    let why_nr = crate::builtin_nr_refusal(g, opt);
    if !why_nr.is_empty() {
        return Err(install_error(why_nr));
    }
    preflight(g)
}
