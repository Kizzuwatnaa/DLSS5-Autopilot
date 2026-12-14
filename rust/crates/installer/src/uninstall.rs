//! uninstall() and what it needs (installer.py 3052-3078, 4612-5099):
//! _restore_sidelined, machine_leftover_text, _forget_walk, _delete.

use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::Mutex;

use super::*;

// ------------------------------------------------------------------ seams

static NO_SLEEP: AtomicBool = AtomicBool::new(false);
static GPUPREF: Mutex<Option<dlss5_gpupref::Memory>> = Mutex::new(None);

/// The diff's time.sleep: off, so a locked file does not wait 2.4 s.
pub fn set_no_sleep(v: bool) {
    NO_SLEEP.store(v, Ordering::SeqCst);
}

pub(crate) fn sleep(s: f64) {
    if !NO_SLEEP.load(Ordering::SeqCst) {
        std::thread::sleep(std::time::Duration::from_secs_f64(s));
    }
}

/// gpupref.backend: Some(Memory) for the diff, None the real HKCU key.
pub fn set_gpupref(m: Option<dlss5_gpupref::Memory>) {
    *GPUPREF.lock().unwrap() = m;
}

pub fn gpupref_now() -> Option<Vec<(String, String)>> {
    GPUPREF.lock().unwrap().as_ref().map(|m| m.values.clone())
}

pub(crate) fn with_gpupref<T>(f: impl FnOnce(&mut dyn dlss5_gpupref::Backend) -> T) -> T {
    let mut g = GPUPREF.lock().unwrap();
    match g.as_mut() {
        Some(m) => f(m),
        None => f(&mut dlss5_gpupref::WinReg::default()),
    }
}

// ---------------------------------------------------------------- helpers

/// Undo _sideline: the game's file goes back under its own name. `names`
/// is the record's "sidelined" (list(names or [])).
pub fn restore_sidelined(root: &str, names: Option<&J>, log: &mut dyn FnMut(&str)) -> PyResult<Vec<String>> {
    let mut back = Vec::new();
    let mut cands: Vec<J> = match names {
        Some(n) if n.truthy() => pyjson::iter_j(n)?,
        _ => vec![],
    };
    if let Ok(items) = pyfs::iterdir(root) {
        for f in items {
            let n = pp::name(&f);
            if pyfs::is_file(&f).unwrap_or(false) && py::lower(&n).ends_with(SIDELINE_SUFFIX) {
                let base = n[..n.len() - SIDELINE_SUFFIX.len()].to_string();
                if !cands.iter().any(|c| is(c, &base)) {
                    cands.push(J::Str(base));
                }
            }
        }
    }
    for name in cands {
        let J::Str(name) = name else {
            return Err(PyErr::new("TypeError", format!("unsupported operand type(s) for +: '{}' and 'str'", name.type_name())));
        };
        let moved = pp::pjoin(root, &format!("{name}{SIDELINE_SUFFIX}"));
        let orig = pp::pjoin(root, &name);
        if !pyfs::is_file(&moved)? {
            continue;
        }
        let r = (|| -> PyResult<()> {
            if pyfs::exists(&orig)? {
                pyfs::unlink(&orig)?;
            }
            dlss5_ownfg::rename(&moved, &orig)
        })();
        match r {
            Ok(()) => {
                back.push(name.clone());
                log(&format!("restored: {name} (the game's own file, moved aside)"));
            }
            Err(e) if e.isa("OSError") => log(&format!("could not restore: {name} ({})", e.msg)),
            Err(e) => return Err(e),
        }
    }
    Ok(back)
}

/// What is still registered for all users, and the one thing that takes it off.
pub fn machine_leftover_text(left: &[String]) -> String {
    format!(
        "still registered for all users: ReShade's Vulkan layer ({} in {}). It loads into every Vulkan program on \
this PC, and removing it needs administrator rights: start this tool once as administrator and it takes it off.",
        left.join(", "),
        vulkan().machine_dir()
    )
}

/// Drop the remembered folder walk - at the END as well as the start.
pub fn forget_walk_end(g: &Game, root: &str) {
    dlss5_dlss::forget_walk(Some(&g.folder));
    dlss5_dlss::forget_walk(Some(root));
}

/// Delete a file, retrying briefly when something still holds it; then
/// the read-only attribute cleared and one more try.
pub fn delete(p: &str, attempts: usize) -> bool {
    for i in 0..attempts {
        match pyfs::unlink(p) {
            Ok(()) => return true,
            Err(e) if e.cls == "FileNotFoundError" => return true,
            Err(e) if e.cls == "PermissionError" => {
                if i == attempts - 1 {
                    break;
                }
                sleep(0.4 * (i as f64 + 1.0));
            }
            Err(_) => break,
        }
    }
    let Ok(md) = std::fs::metadata(p) else { return false };
    // FIXED (delete-readonly, MEDIUM): CPython 3.13's chmod writes
    // FILE_BASIC_INFO, where attributes 0 mean "unchanged", so core/ left a
    // file whose ONLY attribute is read-only read-only: uninstall said
    // "could not remove ... locked" and every later uninstall repeated it.
    // The bit is cleared here, NORMAL when nothing else is left.
    let _ = md;
    if !dlss5_core::fixes::clear_readonly(Path::new(p)) {
        return false;
    }
    pyfs::unlink(p).is_ok()
}

/// Path.rglob("*" + suffix), Python 3.13's order: a stack of folders, each
/// listed in scandir order, the last folder found walked next; names
/// matched without case (Windows). Folders that match are yielded too.
fn rglob_suffix(root: &str, suffix: &str) -> Vec<String> {
    let low = py::lower(suffix);
    let mut out = Vec::new();
    let mut stack = vec![root.to_string()];
    while let Some(d) = stack.pop() {
        let Ok(rd) = std::fs::read_dir(&d) else { continue };
        for e in rd.flatten() {
            let name = e.file_name().to_string_lossy().into_owned();
            let p = pp::join(&d, &name);
            let is_dir = e.file_type().map(|t| t.is_dir()).unwrap_or(false);
            if py::lower(&name).ends_with(&low) {
                out.push(p.clone());
            }
            if is_dir {
                stack.push(p);
            }
        }
    }
    out
}

fn has_parent(p: &str, root: &str) -> bool {
    let mut cur = pp::pathlib_str(p);
    loop {
        let up = pp::parent(&cur);
        if up == cur {
            return false;
        }
        if pp::eq(&up, root) {
            return true;
        }
        cur = up;
    }
}

fn pe<T>(r: Result<T, &'static str>) -> PyResult<T> {
    r.map_err(|c| PyErr::new(c, ""))
}


fn not_str(v: &J, attr: &str) -> PyErr {
    PyErr::new("AttributeError", format!("'{}' object has no attribute '{attr}'", v.type_name()))
}

// --------------------------------------------------------------- uninstall

/// A record dict with every field uninstall reads in the shape this tool
/// writes it: file lists as lists of strings, "remix" a dict whose conf/key
/// are strings, "sidelined" a list of strings, "exe" a string. Anything else
/// is dropped (said once per field), so one hand-edited field no longer
/// stops the uninstall of everything else (record-shape).
pub fn sane_record(v: J, log: &mut dyn FnMut(&str)) -> J {
    let J::Dict(mut d) = v else { return J::Dict(Dict::new()) };
    let mut said = |k: &str| log(&format!("ignored the install record's \"{k}\": not in the shape this tool writes"));
    let strs = |v: &J| match v {
        J::List(items) => Some(J::List(items.iter().filter(|x| matches!(x, J::Str(_))).cloned().collect())),
        _ => None,
    };
    for (k, val) in d.0.iter_mut() {
        let J::Str(key) = k else { continue };
        let fixed = match key.as_str() {
            "files" | "dosyalar" | "sidelined" => match strs(val) {
                Some(l) if matches!((&l, &*val), (J::List(a), J::List(b)) if a.len() == b.len()) => None,
                Some(l) => Some(l),
                None if !val.truthy() => None,
                None => Some(J::List(vec![])),
            },
            "remix" => match val {
                J::Dict(rx) => {
                    let bad = |f: &str| matches!(rx.0.iter().find(|(k, _)| matches!(k, J::Str(s) if s == f)), Some((_, v)) if !matches!(v, J::Str(_) | J::Null));
                    if bad("conf") || bad("key") { Some(J::Dict(Dict::new())) } else { None }
                }
                _ if !val.truthy() => None,
                _ => Some(J::Dict(Dict::new())),
            },
            "exe" => match val {
                J::Str(_) | J::Null => None,
                _ if !val.truthy() => None,
                _ => Some(J::Null),
            },
            _ => None,
        };
        if let Some(f) = fixed {
            said(key);
            *val = f;
        }
    }
    J::Dict(d)
}

/// Remove only what this tool wrote; never touch the game's own files.
pub fn uninstall(g: &Game, log: &mut dyn FnMut(&str)) -> PyResult<Vec<String>> {
    dlss5_dlss::forget_walk(Some(&g.folder));
    dlss5_dlss::forget_walk(Some(&g.install_dir()));
    let root = pp::pathlib_str(&g.install_dir());
    let man = pp::pjoin(&root, MANIFEST);
    let mut removed: Vec<String> = Vec::new();

    // Read ours, or an older release's, whichever is there.
    let mut found_man = None;
    for n in std::iter::once(MANIFEST).chain(LEGACY_MANIFESTS.iter().copied()) {
        let m = pp::pjoin(&root, n);
        if pyfs::is_file(&m)? {
            found_man = Some(m);
            break;
        }
    }
    let mut data = J::Dict(Dict::new());
    let files_j: J;
    if let Some(fm) = &found_man {
        // FIXED (record-shape, #69's class): a record that cannot be read
        // (not UTF-8, nested past the parser's limit) or is not a dict is
        // read as an unreadable one, and every field below is kept only in
        // the shape this tool writes it (sane_record). core/ let each of
        // them escape uninstall, so nothing at all was removed. core/ does
        // the same since 3.0 (_sane_record), so the rows are no proof now.
        let read = match dlss5_core::py::os::read_text_py(Path::new(fm)) {
            Ok(t) => pyjson::loads_py(&t).ok().filter(|v| matches!(v, J::Dict(_))),
            Err(_) => None,
        };
        match read {
            Some(v) => {
                data = sane_record(v, log);
                // v1.0/v1.1 used Turkish keys
                let empty = J::List(vec![]);
                let f = or(get(&data, "files")?, &empty);
                files_j = if f.truthy() { f.clone() } else { or(get(&data, "dosyalar")?, &empty).clone() };
                if !pp::eq(fm, &man) {
                    log(&format!("found an install recorded by an older version ({})", pp::name(fm)));
                }
            }
            None => files_j = J::List(vec![]),
        }
    } else {
        files_j = J::List(no_record_files(&root, log)?.into_iter().map(J::Str).collect());
    }

    // The manifest can name a path outside the INSTALL folder (_backup and
    // _copy write an absolute one; a Remix .trex sits at the game root), but
    // never outside the GAME (#79).
    let mut roots = vec![root.clone()];
    if !pp::eq(&g.folder, &root) {
        roots.push(pp::pathlib_str(&g.folder));
    }
    let permitted = |entry: &str| -> PyResult<bool> {
        for r in &roots {
            match dlss5_net::net::inside(r, entry, true) {
                Ok(_) => return Ok(true),
                Err(e) if e.cls == "OutsideError" => continue,
                Err(e) => return Err(e),
            }
        }
        Ok(false)
    };
    let mut files: Vec<String> = Vec::new();
    for rel in pyjson::iter_j(&files_j)? {
        let J::Str(rel) = rel else { return Err(not_str(&rel, "replace")) };
        if !permitted(&rel)? {
            log(&format!("ignored an install record entry that points outside the game folder: {rel}"));
            continue;
        }
        files.push(rel);
    }

    // The foveated route: an ini its F8 menu saved since the install holds
    // the person's settings, and stays; the logs CheekyFoveatedDLSS wrote
    // while the game ran go with it.
    if let J::Dict(dd) = &data {
        if matches!(dd.get_str("path"), Some(J::Str(p)) if p == FOVEATED) {
            let want = match dd.get_str("foveated") {
                Some(J::Dict(fv)) => match fv.get_str("ini") {
                    Some(v) if v.truthy() => pyjson::py_str(v).to_lowercase(),
                    _ => String::new(),
                },
                _ => String::new(),
            };
            let ini = pp::pathlib_str(&pp::pjoin(&root, FOVEATED_INI));
            let kept = match pyfs::is_file(&ini) {
                Ok(true) => match dlss5_net::net::sha256(Path::new(&ini)) {
                    Ok(s) => s.to_lowercase() != want,
                    Err(e) if e.isa("OSError") => true,
                    Err(e) => return Err(e),
                },
                Ok(false) => false,
                Err(e) if e.isa("OSError") => true,
                Err(e) => return Err(e),
            };
            if kept {
                let k = dlss5_core::pe::CHEEKY_INI.replace('\\', "/").to_lowercase();
                files.retain(|f| f.replace('\\', "/").to_lowercase() != k);
                log(&format!("kept: {} (saved by CheekyFoveatedDLSS's menu)", dlss5_core::pe::CHEEKY_INI));
            }
            let fdir = pp::pjoin(&root, FOVEATED_DIR);
            let mut logs = vec![pp::pjoin(&root, "CheekyFoveatedDLSS-Loader.log")];
            if pyfs::is_dir(&fdir).unwrap_or(false) {
                logs.extend(pyfs::glob(&fdir, "*.log"));
            }
            for lg in logs {
                if let Ok(true) = pyfs::is_file(&lg) {
                    if pyfs::unlink(&lg).is_ok() {
                        let rel = relative_to(&lg, &root).unwrap_or_else(|| lg.clone());
                        log(&format!("removed: {rel} (log)"));
                        removed.push(rel);
                    }
                }
            }
        }
    }

    // A safety net beyond the manifest: every backup in the folder.
    for bak in rglob_suffix(&root, BACKUP_SUFFIX) {
        let rel = relative_to(&bak, &root).unwrap_or_default();
        if !files.contains(&rel) {
            files.push(rel);
        }
    }
    // A runtime swapped where the game keeps it (#225) can sit above the
    // executable's folder; a backup that belongs to a DIFFERENT install of
    // ours in the same game is left alone (gate 1.9.1).
    let gf = if g.folder.is_empty() { root.clone() } else { pp::pathlib_str(&g.folder) };
    if !pp::eq(&gf, &root) {
        let mine: Vec<String> = files.iter().map(|f| py::lower(&f.replace('\\', "/"))).collect();
        let name = format!("{DLSS}{BACKUP_SUFFIX}");
        for h in dlss5_dlss::find_dlss_files(&gf, None, &[name.as_str()], &[]) {
            let p = pp::pjoin(&gf, &h);
            if has_parent(&p, &root) || files.contains(&p) {
                continue;
            }
            let twin = py::lower(&p[..p.len() - BACKUP_SUFFIX.len()].replace('\\', "/"));
            let rel_twin = relative_to(&twin, &gf).map(|r| py::lower(&r.replace('\\', "/"))).unwrap_or_default();
            let claimed = mine.contains(&twin) || (!rel_twin.is_empty() && mine.contains(&rel_twin));
            // With no file list at all the record is gone, and the net is the
            // only thing that would put the game's file back.
            if claimed || files.is_empty() {
                files.push(p);
            }
        }
    }

    let all_suffixes = backup_suffixes();
    let files_now = files.clone();
    for rel in &files_now {
        let Some(suffix) = all_suffixes.iter().find(|s| rel.ends_with(*s)) else { continue };
        let bak = pp::pjoin(&root, rel);
        let bname = pp::name(&bak);
        let oname = &bname[..bname.len().saturating_sub(suffix.len())];
        // FIXED (backup-bare-name): a file named exactly like the suffix
        // (or a shorter, odd entry) is no backup of anything; core/ raised
        // ValueError there and uninstall stopped before restoring anything.
        if oname.is_empty() || bname.len() < suffix.len() {
            continue;
        }
        let orig = writes::with_name(&bak, oname);
        let r = (|| -> PyResult<bool> {
            if pyfs::is_file(&bak)? {
                pyfs::copy2(&bak, &orig)?;
                pyfs::unlink(&bak)?;
                return Ok(true);
            }
            Ok(false)
        })();
        match r {
            Ok(true) => {
                removed.push(rel.clone());
                log(&format!("restored: {oname} (the game's own file)"));
            }
            Ok(false) => {}
            Err(e) if e.isa("OSError") => log(&format!("could not restore: {oname} ({})", e.msg)),
            Err(e) => return Err(e),
        }
    }

    // The Remix route's one edit outside its own files: a single line in
    // rtx.conf, removed by name (never in `files`).
    let empty_d = J::Dict(Dict::new());
    let rx = or(get(&data, "remix")?, &empty_d).clone();
    let conf = get(&rx, "conf")?.cloned();
    let key = get(&rx, "key")?.cloned();
    if let (Some(conf), Some(key)) = (conf.filter(|c| c.truthy()), key.filter(|k| k.truthy())) {
        let conf_s = jstr(&conf);
        let key_s = jstr(&key);
        let mut conf_p = None;
        for r in &roots {
            match dlss5_net::net::inside(r, &conf_s, true) {
                Ok(p) => {
                    conf_p = Some(p);
                    break;
                }
                Err(e) if e.cls == "OutsideError" => continue,
                Err(e) => return Err(e),
            }
        }
        if conf_p.is_none() {
            log(&format!("ignored a Remix configuration path outside the game folder: {conf_s}"));
        }
        if let Some(cp) = conf_p {
            let fin = get(&rx, "conf_final_newline")?.map(|v| v.truthy()).unwrap_or(true);
            let J::Str(k) = &key else {
                return Err(PyErr::new("TypeError", format!("can only concatenate str (not \"{}\") to str", key.type_name())));
            };
            // FIXED (remix-prior): the person's own lines of the key go
            // back where ours is; without them (an older record, or one
            // that does not hold lines of this key) it is taken out as before
            let prior = get(&rx, crate::routes::REMIX_PRIOR).ok().flatten().and_then(|v| crate::routes::prior_of(v, k));
            let done = match &prior {
                Some(lines) => dlss5_remix::restore_option(&cp, k, lines),
                None => dlss5_remix::remove_option(&cp, k, fin),
            };
            match done {
                Ok(true) if prior.is_some() => {
                    removed.push(format!("{conf_s} ({key_s})"));
                    log(&format!("restored: {key_s} in {conf_s} to the line it had before the install (nothing else in the file was touched)"));
                }
                Ok(true) => {
                    removed.push(format!("{conf_s} ({key_s})"));
                    log(&format!("removed: {key_s} from {conf_s} (nothing else in the file was touched)"));
                }
                Ok(false) => {}
                // remix's error carries the class only (divergence: the
                // log line has no OSError text).
                Err(e) if dlss5_core::py::err::subclass(e.0, "OSError") => log(&format!("could not edit {conf_s}: {}", e.0)),
                Err(e) => return Err(PyErr::new(e.0, "")),
            }
        }
    }

    if let (Some(emu), Some(exe)) = (g.emu, &g.exe) {
        match dlss5_games::emulators::restore_backend(emu, exe) {
            Ok(lines) => lines.iter().for_each(|l| log(l)),
            Err(e) => log(&format!("could not restore the emulator's render backend: {}", e.msg)),
        }
    }
    for name in restore_sidelined(&root, get(&data, "sidelined")?, log)? {
        removed.push(format!("{name}{SIDELINE_SUFFIX}"));
    }

    // Compared with one slash and one case (gate 1.9.1).
    let key_of = |r: &str| py::lower(&r.replace('\\', "/"));
    let mut restored: Vec<String> = Vec::new();
    for rel in &files {
        if let Some(s) = all_suffixes.iter().find(|s| rel.ends_with(*s)) {
            restored.push(key_of(&rel[..rel.len() - s.len()]));
        }
    }
    let mut stuck: Vec<String> = Vec::new();
    for rel in &files {
        if all_suffixes.iter().any(|s| rel.ends_with(s)) || restored.contains(&key_of(rel)) {
            continue;
        }
        let p = pp::pjoin(&root, rel);
        if !pyfs::is_file(&p)? {
            continue;
        }
        if delete(&p, 4) {
            removed.push(rel.clone());
            log(&format!("removed: {rel}"));
        } else {
            stuck.push(rel.clone());
            log(&format!("could not remove: {rel} (locked - is the game or its launcher still running?)"));
        }
    }

    // DLSSNR-AMD's runtime folder: what it built while the game ran goes
    // with it - only when the record says amd and nothing was left locked.
    let amd_dir = pp::pjoin(&root, dlss5_amdnr::DIR);
    if matches!(get(&data, "path")?, Some(J::Str(ref s)) if s == AMD)
        && stuck.is_empty()
        && pyfs::is_dir(&amd_dir)?
        && !std::fs::symlink_metadata(&amd_dir).map(|m| m.file_type().is_symlink()).unwrap_or(false)
    {
        let _ = pyfs::rmtree(Path::new(&amd_dir), true);
        if !Path::new(&amd_dir).exists() {
            removed.push(format!("{}/", dlss5_amdnr::DIR));
            log(&format!("removed: {}/", dlss5_amdnr::DIR));
        }
    }

    let hostdir = pp::pjoin(&root, HOST_DIR);
    if pyfs::is_dir(&hostdir)? {
        let _ = pyfs::rmtree(Path::new(&hostdir), true);
        removed.push(format!("{HOST_DIR}/"));
        log(&format!("removed: {HOST_DIR}/"));
    }

    // Logs the components write while the game runs: never in the record.
    for name in RUNTIME_ARTIFACTS {
        let p = pp::pjoin(&root, name);
        if pyfs::is_file(&p).unwrap_or(false) && pyfs::unlink(&p).is_ok() {
            removed.push(name.to_string());
            log(&format!("removed: {name} (log)"));
        }
    }
    // DXVK names its logs after the executable; only when the DXVK was ours.
    if get(&data, "dxvk")?.is_some_and(|v| v.truthy()) {
        let rec = get(&data, "exe")?.filter(|v| v.truthy()).cloned();
        let exe_rec = match rec {
            Some(J::Str(s)) => s,
            Some(other) => {
                return Err(PyErr::new(
                    "TypeError",
                    format!("argument should be a str or an os.PathLike object, not '{}'", other.type_name()),
                ))
            }
            None => g.exe.as_ref().map(|e| pp::name(e)).unwrap_or_default(),
        };
        if !exe_rec.is_empty() {
            for name in dlss5_dxvk::logs_for(Some(Path::new(&exe_rec))) {
                let p = pp::pjoin(&root, &name);
                if pyfs::is_file(&p).unwrap_or(false) && pyfs::unlink(&p).is_ok() {
                    removed.push(name.clone());
                    log(&format!("removed: {name} (log)"));
                }
            }
        }
    }
    // OptiScaler's own log folder: its files, and the folder if left empty.
    let logs = pp::pjoin(&root, OPTI_LOG_DIR);
    let _ = (|| -> PyResult<()> {
        if pyfs::is_dir(&logs)? {
            for f in pyfs::iterdir(&logs)? {
                let n = pp::name(&f);
                if pyfs::is_file(&f)? && (py::lower(&n).starts_with("optiscaler") || py::lower(&pp::suffix(&n)) == ".log") {
                    pyfs::unlink(&f)?;
                    removed.push(format!("{OPTI_LOG_DIR}/{n}"));
                }
            }
            if pyfs::iterdir(&logs)?.is_empty() {
                pyfs::rmdir_io(Path::new(&logs)).map_err(|e| PyErr::io(&e, Some(Path::new(&logs))))?;
                removed.push(format!("{OPTI_LOG_DIR}/"));
                log(&format!("removed: {OPTI_LOG_DIR}/"));
            }
        }
        Ok(())
    })();

    let prov = match get(&data, "provider")? {
        None | Some(J::Null) => None,
        Some(v) => match v {
            J::Str(s) => PyInt::parse_str(s).ok().and_then(|i| i.to_i64()),
            J::Float(f) if f.is_finite() => Some(f.trunc() as i64),
            J::Int(_) | J::Bool(_) => v.to_int().ok().and_then(|i| i.to_i64()),
            _ => None,
        },
    };
    dlss5_reshade_ini::remove_our_techniques(Path::new(&root), prov).map_err(|c| PyErr::new(c, ""))?;
    let _ = dlss5_prefs::drop_install(&root);
    // The frame-rate measurements were about this install.
    let _ = dlss5_autotune::forget(&root);

    // Windows' graphics preference: per program, so it goes with this install.
    let gp = match get(&data, "gpu_pref")? {
        Some(J::List(l)) => l.iter().map(pyjson::to_serde).collect::<Vec<_>>(),
        _ => vec![],
    };
    if let Ok(done) = with_gpupref(|b| dlss5_gpupref::restore(b, &gp)) {
        for exe in done {
            let n = pp::name(&exe);
            removed.push(format!("Windows graphics setting for {n}"));
            log(&format!("removed: Windows graphics setting for {n}"));
        }
    }

    // The Vulkan / OpenXR layers are registered once for the whole user:
    // removed only when the LAST game that needs one goes.
    let _ = (|| -> PyResult<()> {
        if pe(dlss5_prefs::openxr_games())?.iter().any(|x| is(x, &root)) {
            let still = pe(dlss5_prefs::drop_openxr_game(&root))?;
            if !still.is_empty() {
                log(&format!("kept the OpenXR layer: {} other VR install(s) still use it", still.len()));
            } else if openxr().unregister() {
                removed.push("OpenXR layer registration".into());
                log("removed: our ReShade OpenXR layer registration (no VR games left)");
            }
        }
        Ok(())
    })();
    let _ = (|| -> PyResult<()> {
        if pe(dlss5_prefs::vulkan_games())?.iter().any(|x| is(x, &root)) {
            let still = pe(dlss5_prefs::drop_vulkan_game(&root))?;
            if !still.is_empty() {
                log(&format!("kept the Vulkan layer: {} other Vulkan install(s) still use it", still.len()));
            } else if vulkan().unregister() {
                removed.push("Vulkan layer registration".into());
                log("removed: our ReShade Vulkan layer registration (no Vulkan games left)");
            }
        }
        Ok(())
    })();
    // The machine's list: only an administrator can take it off.
    let _ = (|| -> PyResult<()> {
        let had = vulkan().machine_leftover();
        if !had.is_empty() && pe(dlss5_prefs::vulkan_games_or_none())?.is_some_and(|v| v.is_empty()) {
            vulkan().unregister_machine();
            let left = vulkan().machine_leftover();
            if left.len() < had.len() {
                log("removed: our ReShade Vulkan layer from the machine's list");
            }
            if !left.is_empty() {
                log(&machine_leftover_text(&left));
            }
        }
        Ok(())
    })();

    // Every folder a removed file lived in, deepest first, if empty now.
    let mut dirs: Vec<String> =
        [INCLUDE, VORT_INCLUDE, SHADERS, TEXTURES, "reshade-shaders"].iter().map(|d| pp::pjoin(&root, d)).collect();
    for rel in files.iter().chain(removed.iter()) {
        let mut cur = pp::pjoin(&root, rel);
        loop {
            let parent = pp::parent(&cur);
            if parent == cur || pp::eq(&parent, &root) || !has_parent(&parent, &root) {
                break;
            }
            if !dirs.iter().any(|d| pp::eq(d, &parent)) {
                dirs.push(parent.clone());
            }
            cur = parent;
        }
    }
    dirs.sort_by_key(|d| std::cmp::Reverse(pp::parts(d).len()));
    for d in dirs {
        if !pp::eq(&d, &root) && pyfs::isdir_quiet(&d) && pyfs::iterdir(&d).map(|v| v.is_empty()).unwrap_or(false) {
            let _ = pyfs::rmdir_io(Path::new(&d));
        }
    }

    if !stuck.is_empty() {
        // A locked proxy DLL: keep the record so the next uninstall can
        // finish the job, and say so plainly.
        let mut d = match pyfs::is_file(&man) {
            Ok(true) => match dlss5_core::py::os::read_text_py(Path::new(&man)) {
                Ok(t) => match pyjson::loads_py(&t) {
                    Ok(v) => v,
                    Err(e) if e.cls == "JSONDecodeError" => J::Dict(Dict::new()),
                    Err(e) => return Err(e),
                },
                Err(e) if e.isa("OSError") => J::Dict(Dict::new()),
                Err(e) => return Err(e),
            },
            Ok(false) => J::Dict(Dict::new()),
            Err(e) => return Err(e),
        };
        let J::Dict(dd) = &mut d else {
            return Err(PyErr::new("TypeError", format!("'{}' object does not support item assignment", d.type_name())));
        };
        dd.set(J::Str("files".into()), J::List(stuck.iter().map(|s| J::Str(s.clone())).collect()));
        dd.set(J::Str("complete".into()), J::Bool(false));
        dd.set(
            J::Str("notes".into()),
            J::List(vec![J::Str(format!("uninstall left {} locked file(s); run it again with the game closed", stuck.len()))]),
        );
        if let Ok(text) = pyjson::dumps(&d, Some(2), false) {
            let _ = dlss5_core::py::os::write_text_py(Path::new(&man), &text);
        }
        log(&format!(
            "Removed {} items; {} could not be removed. Close the game and its launcher, then uninstall again.",
            removed.len(),
            stuck.len()
        ));
        forget_walk_end(g, &root);
        return Ok(removed);
    }
    // FIXED (manifest-readonly, MEDIUM): the record goes the way every
    // other file did (read-only bit cleared); one that still cannot go is
    // said, not raised. core/ raised PermissionError on a read-only record
    // after every file was already gone.
    for n in std::iter::once(MANIFEST).chain(LEGACY_MANIFESTS.iter().copied()) {
        let p = pp::pjoin(&root, n);
        if !delete(&p, 1) {
            log(&format!("could not remove the install record {n} - delete it by hand"));
        }
    }
    log(&format!("Removed {} items.", removed.len()));
    forget_walk_end(g, &root);
    Ok(removed)
}

/// No record: clean up by the names every release has used.
fn no_record_files(root: &str, log: &mut dyn FnMut(&str)) -> PyResult<Vec<String>> {
    let sh = |n: &str| format!("{SHADERS}\\{n}");
    let mut files: Vec<String> = [
        FEEDER_ADDON64, FEEDER_ADDON32, FEEDER_HELPER64, RENODX, RENODX_SF, UPSTREAM_ADDON, STANDALONE_ADDON,
        DLSSNR, DLSS, DLSSG, BRIDGE_ADDON, BRIDGE_CFG, dlss5_feedcfg::NAME,
        // dgVoodoo2 was the DX9 translation until 1.6.0.
        "dgVoodoo.conf", "dgVoodooCpl.exe", "ReShade.ini", "ReShadePreset.ini",
    ]
    .iter()
    .map(|s| s.to_string())
    .collect();
    files.push(sh(FEEDER_FX));
    files.push(sh(STANDALONE_FX));
    files.push(sh(VORT_FX));
    files.push(format!("{TEXTURES}\\{VORT_TEXTURE}"));
    files.extend(dlss5_mfg::FILES.iter().map(|s| s.to_string()));
    files.extend(dlss5_mfg::PLUGIN_FILES.iter().map(|n| format!("{}/{n}", dlss5_mfg::PLUGINS_DIR)));
    // A d3d9.dll here is ours UNLESS the folder is a Remix game.
    if !dlss5_remix::is_remix_game(Path::new(root)) {
        files.push("D3D9.dll".into());
        // A Source game's DXVK sits where the engine loads it (#224).
        for sub in ["bin/d3d9.dll", "bin/win64/d3d9.dll"] {
            let p = pp::pjoin(root, sub);
            if pyfs::is_file(&p).unwrap_or(false) && dlss5_dxvk::is_dxvk(Path::new(&p)) {
                files.push(sub.into());
            }
        }
    } else {
        log("RTX Remix is installed here: d3d9.dll is its runtime, left alone.");
    }
    // A DirectX 8 game's DXVK front end (#403), only when it IS DXVK.
    if dlss5_dxvk::is_dxvk(Path::new(&pp::pjoin(root, "d3d8.dll"))) {
        files.push("d3d8.dll".into());
    }
    // A plain nvngx.dll is the standalone bridge only beside the add-on.
    if pyfs::is_file(&pp::pjoin(root, STANDALONE_ADDON))? {
        files.push(STANDALONE_BRIDGE.into());
    }
    for f in pyfs::glob(&pp::pjoin(root, VORT_INCLUDE), "vort_*.fxh") {
        files.push(format!("{VORT_INCLUDE}\\{}", pp::name(&f)));
    }
    files.extend(sources::RESHADE_HEADERS.iter().map(|h| sh(h)));
    // LumeniteFX shaders/includes/texture we may have dropped in
    for d_ in [SHADERS, INCLUDE, TEXTURES] {
        for f in pyfs::glob(&pp::pjoin(root, d_), "lumenite_*") {
            files.push(format!("{d_}\\{}", pp::name(&f)));
        }
    }
    // ReShade under any of the other names, only when it really is ReShade.
    for n in RESHADE_PROXIES {
        if !files.iter().any(|f| f == n) && is_reshade(&pp::pjoin(root, n)) {
            files.push(n.into());
        }
    }
    // REFramework's dinput8.dll: only when confirmed ours by content.
    let d8 = dlss5_refw::DINPUT8;
    if !files.iter().any(|f| f == d8) && dlss5_refw::is_reframework(Path::new(&pp::pjoin(root, d8))) {
        files.push(d8.into());
    }
    // A runtime the dlss page updated is the game's runtime, not ours.
    let mut keep = Vec::new();
    for f in files {
        if !pyfs::is_file(&pp::pjoin(root, &format!("{f}.dlss5-dlss-original")))? {
            keep.push(f);
        }
    }
    log("No install record found; cleaning up by known filenames.");
    Ok(keep)
}
