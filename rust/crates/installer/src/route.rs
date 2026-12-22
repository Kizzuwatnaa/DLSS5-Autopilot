//! install() from the previous route's uninstall on (installer.py 3319-4610)
//! and the helpers it writes through: _sideline, _purge_foreign_addons,
//! _write_manifest, _write_atomic, _roll_back, _finish_record,
//! _set_gpu_pref, _overlay_key_pref, _ask_for_the_pass, _extract, _copy,
//! _place_entry, _place_family, _swap_nested_dlss.
//!
//! Every route: remix and OptiScaler finish inside the try block (routes.rs),
//! standalone and GITC-Uplift add their parts to the ReShade middle.

use serde_json::Value;

use super::*;
use dlss5_net::net as dnet;
use dlss5_reshade_ini::py_err as ini_e;
use dlss5_net::sources::Entry;


fn rel_or_abs(p: &str, root: &str) -> String {
    relative_to(p, root).unwrap_or_else(|| pp::pathlib_str(p))
}

fn is_oserr(e: &PyErr) -> bool {
    e.isa("OSError")
}

fn sv(v: &Value) -> String {
    match v {
        Value::String(s) => s.clone(),
        Value::Null => "None".into(),
        other => other.to_string(),
    }
}

fn pe_s<T>(r: Result<T, &'static str>) -> PyResult<T> {
    r.map_err(|c| PyErr::new(c, ""))
}

fn comp_set(rep: &mut Report, k: &str, v: J) {
    if let J::Dict(d) = &mut rep.components {
        d.set(J::s(k), v);
    }
}

fn comp_get(rep: &Report, k: &str) -> Option<J> {
    match &rep.components {
        J::Dict(d) => d.get_str(k).cloned(),
        _ => None,
    }
}

fn discard(v: &mut Vec<String>, x: &str) {
    v.retain(|y| y != x);
}

// ------------------------------------------------------------------ helpers

/// Move a game-shipped file that breaks the neural pass out of the way
/// (installer.py 3017). Recorded under "sidelined", never in "files".
pub fn sideline(root: &str, rep: &mut Report, log: &mut dyn FnMut(&str)) -> PyResult<()> {
    let Ok(items) = pyfs::iterdir(root) else { return Ok(()) };
    let mut present: Vec<(String, String)> = Vec::new();
    for f in items {
        match pyfs::is_file(&f) {
            Ok(true) => {
                let k = py::lower(&pp::name(&f));
                if let Some(slot) = present.iter_mut().find(|(a, _)| *a == k) {
                    slot.1 = f;
                } else {
                    present.push((k, f));
                }
            }
            Ok(false) => {}
            Err(e) if is_oserr(&e) => return Ok(()),
            Err(e) => return Err(e),
        }
    }
    for name in SIDELINE {
        let Some((_, f)) = present.iter().find(|(a, _)| a == name) else { continue };
        let fname = pp::name(f);
        let moved = with_name(f, &format!("{fname}{SIDELINE_SUFFIX}"));
        let r = (|| -> PyResult<()> {
            if pyfs::exists(&moved)? {
                pyfs::unlink(f)
            } else {
                dlss5_ownfg::rename(f, &moved)
            }
        })();
        match r {
            Ok(()) => {}
            Err(e) if is_oserr(&e) => {
                rep.warnings.push(format!(
                    "{fname} could not be moved aside ({}); if it is too old for the neural pass, nothing will \
visibly happen in game",
                    e.msg
                ));
                continue;
            }
            Err(e) => return Err(e),
        }
        let mname = pp::name(&moved);
        rep.sidelined.push(fname.clone());
        rep.notes.push(format!(
            "{fname} renamed to {mname}: the game's copy is older than Windows' and the neural pass will not compile \
against it; uninstall puts it back"
        ));
        log(&format!(
            "      {fname} moved aside ({mname}) - the game's copy is too old for the neural pass; Windows' own is \
used instead"
        ));
    }
    Ok(())
}

/// Remove add-ons belonging to a route we are not installing (2647):
/// MGS V had dlss5-bridge recorded and dlss5-feed orphaned beside it.
pub fn purge_foreign_addons(root: &str, keep: &str, rep: &mut Report, log: &mut dyn FnMut(&str)) -> PyResult<()> {
    for (route, name) in foreign_addons(keep) {
        let p = pp::pjoin(root, name);
        if !pyfs::is_file(&p)? {
            continue;
        }
        let ours = rep.preinstalled.iter().any(|x| x == name);
        let r = (|| -> PyResult<()> {
            if ours {
                let aside = with_name(&p, &format!("{name}{ORPHAN_SUFFIX}"));
                if pyfs::exists(&aside)? {
                    pyfs::unlink(&p)?;
                } else {
                    dlss5_ownfg::rename(&p, &aside)?;
                    rep.written.push(pp::name(&aside));
                }
            } else {
                backup(&p, rep, root)?;
                pyfs::unlink(&p)?;
            }
            Ok(())
        })();
        match r {
            Ok(()) => {
                rep.notes.push(format!("moved aside an orphaned {route} add-on: {name}"));
                log(&format!(
                    "      moved {name} out of the way - it is a {route} add-on and ReShade would load it alongside \
this one"
                ));
            }
            Err(e) if is_oserr(&e) => log(&format!(
                "      WARNING: {name} belongs to the {route} route and could not be moved; the two will conflict"
            )),
            Err(e) => return Err(e),
        }
    }
    Ok(())
}

/// Write beside, then replace: a failed write leaves the old file whole (2789).
pub fn write_atomic(path: &str, text: &str) -> PyResult<()> {
    let tmp = with_name(path, &format!("{}.tmp", pp::name(path)));
    let r = (|| -> PyResult<()> {
        dlss5_core::py::os::write_text_py(Path::new(&tmp), text)?;
        for attempt in 0..3 {
            match pyfs::replace(&tmp, path) {
                Ok(()) => break,
                Err(e) if e.isa("PermissionError") => {
                    if attempt == 2 {
                        return Err(e);
                    }
                    sleep(0.1);
                }
                Err(e) => return Err(e),
            }
        }
        Ok(())
    })();
    if pyfs::exists(&tmp).unwrap_or(false) {
        let _ = pyfs::unlink(&tmp);
    }
    r
}

fn strs_j(v: &[String]) -> J {
    J::List(v.iter().map(|s| J::s(s)).collect())
}

/// Record what was written; false when the record could not be saved (2690).
#[allow(clippy::too_many_arguments)]
pub fn write_manifest(
    root: &str,
    g: &Game,
    opt: &Options,
    rep: &mut Report,
    proxy: &str,
    level: &str,
    complete: bool,
) -> PyResult<bool> {
    dlss5_dlss::forget_walk(Some(&g.folder));
    dlss5_dlss::forget_walk(Some(root));
    // Carry forward what an earlier install left that this one did not touch.
    let mut have: Vec<String> = rep.written.iter().map(|w| w.replace('\\', "/")).collect();
    let mut pre = rep.preinstalled.clone();
    pre.sort();
    for rel in pre {
        if have.contains(&rel.replace('\\', "/")) {
            continue;
        }
        if pyfs::exists(&pp::pjoin(root, &rel))? {
            rep.written.push(rel);
        }
    }
    // And the game's original beside any file on the record.
    have = rep.written.iter().map(|w| w.replace('\\', "/")).collect();
    for w in rep.written.clone() {
        if w.ends_with(BACKUP_SUFFIX) || LEGACY_BACKUP_SUFFIXES.iter().any(|s| w.ends_with(s)) {
            continue;
        }
        let b = format!("{w}{BACKUP_SUFFIX}");
        let bn = b.replace('\\', "/");
        if !have.contains(&bn) && pyfs::is_file(&pp::pjoin(root, &b))? {
            rep.written.push(b);
            have.push(bn);
        }
    }
    let prev = previous_manifest(root)?.unwrap_or(J::Dict(Dict::new()));
    let gpu_records = match &rep.gpu_pref {
        Some(v) => v.clone(),
        None => {
            let gp = match pyjson::jget(&prev, "gpu_pref")? {
                Some(v) if v.truthy() => v.clone(),
                _ => J::List(vec![]),
            };
            J::List(pyjson::iter_j(&gp)?)
        }
    };
    // The names this route has gone in under here before, for
    // alternate_proxy(): a route switch starts the list again.
    let prev_path = match pyjson::jget(&prev, "path")? {
        Some(v) if v.truthy() => pyjson::py_str(v),
        _ => String::new(),
    };
    let tried: Vec<String> = if prev_path == opt.path {
        tried_proxies(&prev)?.into_iter().filter(|p| p.to_lowercase() != proxy.to_lowercase()).collect()
    } else {
        Vec::new()
    };
    let own_fg = match comp_get(rep, "own_fg") {
        Some(r) if r.truthy() => {
            let mut d = Dict::new();
            d.set(J::s("recipe"), r.clone());
            d.set(J::s("files"), strs_j(&dlss5_ownfg::dests(&jstr(&r))));
            J::Dict(d)
        }
        _ => J::Dict(Dict::new()),
    };
    let mut d = Dict::new();
    let mut put = |k: &str, v: J| d.set(J::s(k), v);
    put("version", J::Int(PyInt::from_i64(1)));
    put("tool", J::s(dlss5_update::VERSION));
    put("complete", J::Bool(complete));
    put("exe", g.exe.as_ref().map(|e| J::s(&pp::name(e))).unwrap_or(J::Null));
    // Dalga F: what the exe was, so game_updated() can tell an update
    put("exe_stamp", exe_stamp(g.exe.as_deref()));
    put("bitness", g.bitness.clone());
    put("api", g.api.clone());
    put("proxy", J::s(proxy));
    put("opti_build", J::s(if opt.path == OPTI { &opt.opti_build } else { "" }));
    put("provider", J::Int(opt.provider.clone()));
    put("path", J::s(&opt.path));
    put("reliability", J::s(level));
    put("files", strs_j(&rep.written));
    put("skipped", strs_j(&rep.skipped));
    put("notes", strs_j(&rep.notes));
    put("warnings", strs_j(&rep.warnings));
    put("feed_cfg", opt.feed.clone());
    put("nr", opt.nr.clone());
    put("fg", J::Bool(opt.fg));
    put("mfg", J::Bool(opt.mfg));
    put("vr", J::Bool(opt.vr && opt.path != OPTI && opt.path != ROUTE_REMIX));
    put("native_dlss", J::Bool(opt.native_dlss));
    put("upscaler", J::s(&opt.upscaler));
    put("keep_game_dlss", J::Bool(opt.keep_game_dlss));
    put("feeder_prerelease", J::Bool(opt.feeder_prerelease));
    put("feeder_tag", J::s(&opt.feeder_tag));
    put("feed_helper", J::Bool(opt.feed_helper));
    put("dxvk", comp_get(rep, "dxvk").unwrap_or(J::Null));
    put("components", rep.components.clone());
    put("kind", g.kind.clone());
    put("sidelined", strs_j(&rep.sidelined));
    put("remix", rep.remix.clone());
    put("own_fg", own_fg);
    put("gpu_pref_on", J::Bool(opt.gpu_pref));
    put("gpu_pref", gpu_records);
    // 3.0: the person's own files (paths, so an update uses them again),
    // the HUD and look choices, test without DLSS, crash protection, and
    // the proxy names tried before this one.
    let mut ownd = Dict::new();
    if let J::Dict(od) = &opt.own_files {
        for k in OWN_KINDS {
            if let Some(v) = od.get_str(k) {
                if own(opt, k).is_some() {
                    ownd.set(J::s(k), J::s(&pyjson::py_str(v)));
                }
            }
        }
    }
    put("own_files", J::Dict(ownd));
    put("hud_untouched", J::Bool(opt.hud_untouched));
    put("look", match &opt.look {
        J::Dict(d) if look_applies(opt) => J::Dict(d.clone()),
        _ => J::Dict(Dict::new()),
    });
    put("nr_off", J::Bool(opt.nr_off && NR_OFF_ROUTES.contains(&opt.path.as_str())));
    put("crash_guard", J::Bool(opt.crash_guard));
    put("proxies_tried", strs_j(&tried));
    put("probe", J::Bool(opt.probe));
    // only where headset mode was applied (not amd, 32-bit, Vulkan)
    put("vr_headset", J::Bool(headset_only(g, opt)));
    put("fps_cap", J::Int(PyInt::from_i64(if opt.path == OPTI {
        fps_cap_value(Some(&J::Int(PyInt::from_i64(opt.fps_cap))))
    } else {
        0
    })));
    put("confirm_builtin_nr", J::Bool(opt.confirm_builtin_nr));
    put("highlight_protect", J::Bool(opt.highlight_protect && HP_ROUTES.contains(&opt.path.as_str())));
    put("highlight_strength", J::Int(PyInt::from_i64(hp_dial(Some(&J::Int(PyInt::from_i64(opt.highlight_strength)))))));
    put("highlight_threshold", J::Int(PyInt::from_i64(hp_dial(Some(&J::Int(PyInt::from_i64(opt.highlight_threshold)))))));
    // the foveated route only: its settings (an update writes them again
    // only into an ini its menu never saved) and the record of what went in
    if opt.path == FOVEATED {
        put("fov", match &opt.fov {
            J::Dict(f) => J::Dict(f.clone()),
            _ => J::Dict(Dict::new()),
        });
        put("foveated", match &rep.foveated {
            J::Dict(f) => J::Dict(f.clone()),
            _ => J::Dict(Dict::new()),
        });
    }
    let text = pyjson::dumps(&J::Dict(d), Some(2), false).map_err(|c| PyErr::new(c, ""))?;
    match write_atomic(&pp::pjoin(root, MANIFEST), &text) {
        Ok(()) => Ok(true),
        Err(e) if is_oserr(&e) => Ok(false),
        Err(e) => Err(e),
    }
}

/// A successful install whose record could not be saved must not end in a
/// plain 'Done' (gate 2.0.7).
pub fn finish_record(recorded: bool, rep: &mut Report, log: &mut dyn FnMut(&str)) {
    if recorded {
        return;
    }
    let mut head = NO_RECORD_HEAD.to_string();
    let first = head.remove(0).to_lowercase().to_string();
    let text = format!("The install finished and its files are in place, but {first}{head}{}", no_record_text(rep));
    log(&format!("      !! {text}"));
    rep.warnings.push(text);
}

/// Puts back a record holding only the reason (_roll_back's rewrite).
pub type Rewrite<'a> = &'a mut dyn FnMut(&mut Report) -> PyResult<bool>;

/// Take a failed FRESH install back out; the sentence that says so (1025).
#[allow(clippy::too_many_arguments)]
pub fn roll_back(
    g: &Game,
    root: &str,
    rep: &mut Report,
    fresh: bool,
    log: &mut dyn FnMut(&str),
    keep_note: &str,
    rewrite: Option<Rewrite>,
    replaced: &str,
    recorded: bool,
) -> PyResult<String> {
    let wrote = !rep.written.is_empty() || !rep.sidelined.is_empty() || rep.remix.truthy() || g.emu.is_some();
    let kept = "What was written so far is recorded, so 'uninstall' can take it back out.";
    let gone = if replaced.is_empty() {
        String::new()
    } else {
        format!(
            " The previous {replaced} install was taken out before this one began and is not put back - install it \
again to return to it."
        )
    };
    if !wrote {
        return Ok(format!("Nothing was written into the game folder.{gone}"));
    }
    let man = pp::pjoin(root, MANIFEST);
    if !recorded || !pyfs::is_file(&man)? {
        return Ok(format!("{NO_RECORD_HEAD}{}{gone}", no_record_text(rep)));
    }
    if !fresh {
        return Ok(format!("{kept}{gone}"));
    }
    if let Err(e) = uninstall(g, &mut |_| {}) {
        log(&format!("      could not take the partial install back out ({})", e.msg));
        return Ok(format!("{kept}{gone}"));
    }
    if pyfs::is_file(&man)? {
        return Ok(format!(
            "Part of what it wrote could not be removed - a file is in use. Close the game and press 'uninstall'.{gone}"
        ));
    }
    log(&format!(
        "      what this install had written was taken back out{}",
        if replaced.is_empty() {
            " - the folder is as it was before".to_string()
        } else {
            format!(" (the previous {replaced} install stays removed)")
        }
    ));
    // FIXED (rollback-record, HIGH): the record holding only the reason is
    // put back after EVERY rollback, not only when there is a note. core/
    // deleted it after a locked file, a timeout or a 403; the next
    // uninstall then found no record and cleaned by known names - and that
    // list holds nvngx_dlss.dll and ReShade.ini, so the game's own copies
    // went. `keep_note` stays the caller's: the note is in rep.notes.
    let _ = keep_note;
    if let Some(rw) = rewrite {
        rep.written.clear();
        rep.sidelined.clear();
        rep.remix = J::Dict(Dict::new());
        rep.preinstalled.clear();
        rep.components = J::Dict(Dict::new());
        if !rep.notes.iter().any(|n| n == dnet::ROLLED_BACK_NOTE) {
            rep.notes.push(dnet::ROLLED_BACK_NOTE.into());
        }
        let _ = rw(rep);
    }
    if !replaced.is_empty() {
        return Ok(format!(
            "Nothing of the new install was left in the game folder: what it had written was taken back out.{gone}"
        ));
    }
    Ok("Nothing of it was left in the game folder: what it had written was taken back out, so the game runs as it \
did before."
        .into())
}

/// The overlay key from the settings, or 0. Never raises on a hand-typed
/// value (#88).
pub fn overlay_key_pref() -> PyResult<PyInt> {
    let v = pe_s(dlss5_prefs::get("overlay_key", J::Null))?;
    let v = if v.truthy() { v } else { J::Int(PyInt::zero()) };
    Ok(match &v {
        J::Str(s) => PyInt::parse_str(s).unwrap_or_else(|_| PyInt::zero()),
        other => other.to_int().unwrap_or_else(|_| PyInt::zero()),
    })
}

/// Set the DLSS 5 add-on's own switch, after ReShade.ini is ours (1180).
pub fn ask_for_the_pass(root: &str, opt: &Options, log: &mut dyn FnMut(&str)) -> PyResult<()> {
    if opt.path == ROUTE_RENODX {
        return Ok(());
    }
    match ini_e(dlss5_reshade_ini::enable_dlss5_addon(Path::new(root)), &pp::pjoin(root, "ReShade.ini")) {
        Ok(true) => log(&format!(
            "      [{}] {}=1 (the add-on's own switch)",
            dlss5_reshade_ini::ADDON_SECTION,
            dlss5_reshade_ini::ADDON_SWITCH
        )),
        Ok(false) => {}
        Err(e) if is_oserr(&e) => {}
        Err(e) => return Err(e),
    }
    Ok(())
}

/// Extract one member, preserving anything already at the destination.
pub fn extract(zpath: &str, member: &str, dst: &str, rep: &mut Report, root: &str) -> PyResult<()> {
    pyfs::mkdirs(&pp::parent(dst))?;
    backup(dst, rep, root)?;
    dnet::extract_one(Path::new(zpath), member, Path::new(dst))
}

pub fn copy(src: &str, dst: &str, rep: &mut Report, root: &str) -> PyResult<()> {
    pyfs::mkdirs(&pp::parent(dst))?;
    backup(dst, rep, root)?;
    dlss5_ownfg::copyfile(src, dst)?;
    rep.written.push(rel_or_abs(dst, root));
    Ok(())
}

fn rel_rec(p: &str, root: &str) -> String {
    match relative_to(p, root) {
        Some(r) => r,
        None => pp::pathlib_str(p),
    }
}

/// What install() keeps while its steps run: the step counter and the
/// callbacks (begin / dl / log).
pub struct Ctx<'a> {
    pub n: usize,
    pub i: usize,
    pub step: &'a mut dyn FnMut(usize, usize, &str) -> PyResult<()>,
    pub prog: &'a mut dyn FnMut(i64, &str),
    pub log: &'a mut dyn FnMut(&str),
    /// 3.0: the person's own files (dl() hands them back), and nr_was_off.
    pub own: OwnPrep,
}

impl Ctx<'_> {
    /// step() may raise (the window's Stop): Err is that exception.
    pub fn begin(&mut self, name: &str) -> PyResult<()> {
        (self.step)(self.i, self.n, name)?;
        (self.log)(&format!("[{}/{}] {}", self.i + 1, self.n, name));
        self.i += 1;
        Ok(())
    }

    pub fn log(&mut self, s: &str) {
        (self.log)(s)
    }

    pub fn dl(&mut self, url: &str, fname: &str) -> PyResult<String> {
        dl_own(&self.own.urls, &mut *self.prog, url, fname)
    }
}

/// install()'s dl(): net.download with the window's progress line.
pub fn dl_with(prog: &mut dyn FnMut(i64, &str), url: &str, fname: &str) -> PyResult<String> {
    let mut p = |done: i64, total: i64| {
        let pct = if total != 0 { done * 100 / total } else { 0 };
        let mut t = format!("{fname} - {}", dnet::human(done as f64));
        if total != 0 {
            t.push_str(&format!(" / {}", dnet::human(total as f64)));
        }
        prog(pct, &t);
    };
    let n = net();
    n.download(url, fname, Some(&mut p), false, 4).map(|p| p.to_string_lossy().into_owned())
}

/// Put one catalog entry on disk, archive or plain file (1283).
pub fn place_entry(e: &Entry, dest: &str, rep: &mut Report, root: &str, c: &mut Ctx, member: &str, cache_name: &str) -> PyResult<()> {
    let got = c.dl(e.url.as_str().unwrap_or(""), cache_name)?;
    let raw = e.raw.as_deref().is_some_and(|r| !r.is_empty());
    if raw {
        let (ok, why) = is_win64_dll(&got, 200_000);
        if !ok {
            let _ = pyfs::unlink(&got);
            return Err(install_error(format!(
                "{member} was not installed: {why}.\n\nThat file was not written and the download was thrown away. \
Try again - it is fetched fresh - or pick another build."
            )));
        }
    }
    backup(dest, rep, root)?;
    if raw {
        pyfs::mkdirs(&pp::parent(dest))?;
        let part = with_name(dest, &format!("{}.part", pp::name(dest)));
        let r = dlss5_ownfg::copyfile(&got, &part).and_then(|()| pyfs::replace(&part, dest));
        let _ = pyfs::unlink_missing_ok(Path::new(&part));
        r?;
    } else {
        extract(&got, member, dest, rep, root)?;
    }
    rep.written.push(rel_rec(dest, root));
    Ok(())
}

/// Install the chosen build, falling back to the next source (1231).
#[allow(clippy::too_many_arguments)]
pub fn place_family(
    entries: &[Entry],
    want: Option<&str>,
    dest: &str,
    rep: &mut Report,
    root: &str,
    c: &mut Ctx,
    member: &str,
    prefix: &str,
) -> PyResult<Entry> {
    let e = sources::pick(entries, want)?;
    let mut tries: Vec<&Entry> = vec![e];
    tries.extend(entries.iter().filter(|x| !std::ptr::eq(*x, e)).take(1));
    let mut last: Option<PyErr> = None;
    let mut first_err: Option<PyErr> = None;
    let nt = tries.len();
    for (i, entry) in tries.iter().enumerate() {
        let raw = entry.raw.as_deref().is_some_and(|r| !r.is_empty());
        let name = format!("{prefix}-{}{}", entry.label, if raw { ".dll" } else { ".zip" });
        match place_entry(entry, dest, rep, root, c, member, &name) {
            Ok(()) => {
                if i > 0 {
                    let l = last.as_ref().map(|x| x.msg.clone()).unwrap_or_default();
                    c.log(&format!("      {member}: {} could not be downloaded ({l}) - used {} instead", tries[0].label, entry.label));
                }
                return Ok((*entry).clone());
            }
            Err(ex) => {
                if first_err.is_none() {
                    first_err = Some(ex.clone());
                }
                if i == nt - 1 {
                    if i > 0 {
                        let f = first_err.as_ref().map(|x| x.msg.clone()).unwrap_or_default();
                        c.log(&format!("      the first source said: {f}"));
                    }
                    return Err(ex);
                }
                last = Some(ex);
            }
        }
    }
    Err(last.unwrap_or_else(|| PyErr::new("RuntimeError", format!("{member}: nothing to install"))))
}

fn reraised(e: &PyErr) -> bool {
    e.isa("PermissionError") || e.isa("RateLimited") || e.isa("Unavailable")
}

/// Replace the game's nested nvngx_dlss.dll, the way the RR swap does (905).
pub fn swap_nested_dlss(have: &str, fam: &[Entry], opt: &Options, rep: &mut Report, root: &str, c: &mut Ctx) -> PyResult<()> {
    let was = pe::file_version(Path::new(have));
    let e = match place_family(fam, opt.dlss.as_deref(), have, rep, root, c, DLSS, "dlss") {
        Ok(e) => e,
        Err(ex) if reraised(&ex) => return Err(ex),
        Err(ex) => {
            c.log(&format!("      nvngx_dlss could not be fetched ({}) - the game keeps the one it shipped", ex.msg));
            rep.warnings.push(
                "nvngx_dlss.dll was not swapped: the download did not arrive. The game keeps the runtime it shipped, \
and everything else installed normally."
                    .into(),
            );
            rep.skipped.push(DLSS.into());
            return Ok(());
        }
    };
    let wher = rel_rec(have, root);
    c.log(&format!("      nvngx_dlss {}  ({wher})", swapped(&was, &e.label)));
    let orig = with_name(have, &format!("{}.dlss5-dlss-original", pp::name(have)));
    if pyfs::is_file(&orig)? {
        rep.notes.push(format!(
            "dlss version: {} (the build the dlss page put in at {wher} is backed up and comes back on uninstall; the \
game's own stays beside it for that page's restore)",
            e.label
        ));
    } else {
        rep.notes.push(format!(
            "dlss version: {} (the game's own at {wher} is backed up and comes back on uninstall)",
            e.label
        ));
    }
    comp_set(rep, "dlss", J::s(&e.label));
    Ok(())
}

/// Apply - or take back, when the box is off - the graphics preference (2919).
pub fn set_gpu_pref(root: &str, g: &Game, opt: &Options, rep: &mut Report, log: &mut dyn FnMut(&str)) -> PyResult<()> {
    let prev = previous_manifest(root)?.unwrap_or(J::Dict(Dict::new()));
    let gp = match pyjson::jget(&prev, "gpu_pref")? {
        Some(v) if v.truthy() => v.clone(),
        _ => J::List(vec![]),
    };
    let before: Vec<J> = pyjson::iter_j(&gp)?.into_iter().filter(|r| matches!(r, J::Dict(_))).collect();
    let before_v: Vec<Value> = before.iter().map(pyjson::to_serde).collect();
    let r = (|| -> PyResult<()> {
        if !opt.gpu_pref || other_gpu().is_empty() {
            if !with_gpupref(|b| dlss5_gpupref::restore(b, &before_v)).map_err(|c| PyErr::new(c, ""))?.is_empty() {
                log("      Windows graphics setting taken back out");
            }
            rep.gpu_pref = Some(J::List(vec![]));
            return Ok(());
        }
        let exes = gpu_exes(root, g, opt);
        let (mut records, theirs) = with_gpupref(|b| dlss5_gpupref::apply(b, &exes, &before_v));
        let ex = |r: &Value| r.get("exe").and_then(|x| x.as_str()).unwrap_or("").to_string();
        for r in &before_v {
            let keep = !records.iter().any(|x| dlss5_gpupref::same(&ex(r), &ex(x)))
                && with_gpupref(|b| dlss5_gpupref::chosen(b, &ex(r))).as_deref() == Some(dlss5_gpupref::HIGH);
            if keep {
                records.push(r.clone());
            }
        }
        rep.gpu_pref = Some(J::List(records.iter().map(pyjson::from_serde).collect()));
        for exe in &exes {
            let n = pp::name(exe);
            if theirs.iter().any(|t| dlss5_gpupref::same(exe, t)) {
                log(&format!("      {n}: your own Windows graphics setting is kept"));
                rep.notes.push(format!(
                    "{n} already had a Windows graphics setting (Settings > System > Display > Graphics); it was left \
as it is"
                ));
            } else if records.iter().any(|r| dlss5_gpupref::same(exe, &ex(r))) {
                log(&format!("      {n}: Windows graphics setting -> High performance"));
            }
        }
        if records.iter().any(|r| r.get("exe").is_some_and(|x| pyjson::from_serde(x).truthy())) {
            let mut names = Vec::new();
            for r in &records {
                let Some(x) = r.get("exe") else { return Err(PyErr::new("KeyError", "'exe'")) };
                names.push(pp::name(&sv(x)));
            }
            rep.notes.push(format!(
                "Windows graphics setting 'High performance' is set for {} - the NVIDIA card, not the {} one. \
'uninstall' takes it back out",
                names.join(", "),
                other_gpu()
            ));
        }
        Ok(())
    })();
    if let Err(e) = r {
        log(&format!("      Windows graphics setting not changed ({})", e.msg));
        rep.warnings.push(format!(
            "could not set the Windows graphics setting to High performance ({}); set it by hand in Settings > System \
> Display > Graphics if the game runs on the other GPU",
            e.msg
        ));
        if rep.gpu_pref.is_none() {
            rep.gpu_pref = Some(J::List(before));
        }
    }
    Ok(())
}

fn family(cat: &sources::Catalog, fam: &str) -> Option<Vec<Entry>> {
    cat.iter().find(|(k, _)| k == fam).map(|(_, v)| v.clone())
}

fn family_key(cat: &sources::Catalog, fam: &str) -> PyResult<Vec<Entry>> {
    family(cat, fam).ok_or_else(|| PyErr::new("KeyError", format!("'{fam}'")))
}

// ------------------------------------------------------------------ install

/// install() whole: the refusals, install_pre, then 3319 on. `caller_opt`
/// is the caller's Options object (Python mutates it in two places).
pub fn install(
    g0: &Game,
    caller_opt: &mut Options,
    step: &mut dyn FnMut(usize, usize, &str) -> PyResult<()>,
    prog: &mut dyn FnMut(i64, &str),
    log: &mut dyn FnMut(&str),
    rep_out: &mut Option<Report>,
) -> PyResult<()> {
    refuse_first(g0, &*caller_opt)?;
    let rep = rep_out.insert(Report::default());
    let pre = install_pre(g0, caller_opt, rep, &mut *step, &mut *prog, log)?;
    install_rest(pre, caller_opt, rep, step, prog, log)
}

fn install_rest(
    pre: Pre,
    caller_opt: &mut Options,
    rep: &mut Report,
    step: &mut dyn FnMut(usize, usize, &str) -> PyResult<()>,
    prog: &mut dyn FnMut(i64, &str),
    log: &mut dyn FnMut(&str),
) -> PyResult<()> {
    let Pre { g, mut opt, root, mut proxy, level, copied, .. } = pre;
    let amd = pre.amd;
    let fov = pre.fov;
    let previous = previous_route(&root)?;
    let prev_s = previous.as_ref().filter(|p| p.truthy()).map(pyjson::py_str);
    let switched = match &prev_s {
        Some(p) if *p != opt.path => p.clone(),
        _ => String::new(),
    };
    if let Some(p) = &prev_s {
        if *p != opt.path || mode_switch(&root, &g, &opt)? {
            log(&format!("[0] removing the previous {p} install first"));
            uninstall(&g, &mut |_| {})?;
            log(&format!("    the {p} route was removed; installing {}", opt.path));
            rep.notes.push(format!("replaced a previous {p} install"));
        }
    }
    purge_foreign_addons(&root, &opt.path, rep, log)?;
    if opt.path != OPTI && opt.path != ROUTE_REMIX && opt.path != FOVEATED {
        sideline(&root, rep, log)?;
    }
    if let Some(f) = &fov {
        // Chosen before the previous route came out: dxgi.dll was ours then
        // and is free now. The record's proxy is the loader.
        proxy = f.loader.clone();
    }
    if let (Some(emu), Some(exe)) = (g.emu, &g.exe) {
        match dlss5_games::emulators::set_backend(emu, exe) {
            Ok(lines) => {
                for line in lines {
                    log(&format!("      {line}"));
                    rep.notes.push(line);
                }
            }
            Err(e) => rep.warnings.push(format!(
                "could not set the emulator's render backend ({}); {}",
                e.msg, emu.renderer_hint
            )),
        }
    }

    let mut oproxy = String::new();
    let fresh = previously_ours(&root)?.is_empty();
    // the amd route's first step ran before the first write
    let mut c = Ctx {
        n: pre.steps.len(),
        i: usize::from(amd.is_some() || fov.is_some()),
        step,
        prog,
        log,
        own: pre.own.clone(),
    };
    let early = Early { level: &level, trex: pre.trex.as_deref(), flavour: pre.flavour, swap: pre.swap };
    let body = try_body(
        &g, &mut opt, caller_opt, copied, &root, pre.x64, &pre.dxvk_from, &proxy, &pre.host, rep, &mut c, &early,
        &mut oproxy, amd.as_ref(), fov.as_ref(),
    );
    let log = c.log;
    if let Ok(true) = body {
        return Ok(()); // the remix / OptiScaler routes finish inside the try
    }
    if let Err(e) = body {
        note_failure(&root, &e);
        let pname = if oproxy.is_empty() { proxy.clone() } else { oproxy.clone() };
        if e.isa("PermissionError") {
            let recorded = write_manifest(&root, &g, &opt, rep, &pname, &level, false)?;
            // FIXED (rollback-record, HIGH): see roll_back
            let mut rw = |r: &mut Report| write_manifest(&root, &g, &opt, r, &pname, &level, false);
            let left = roll_back(&g, &root, rep, fresh, log, "", Some(&mut rw), &switched, recorded)?;
            log("");
            log(&format!("Windows refused to write a file: {}", e.msg));
            let tail = if left.starts_with(NO_RECORD_HEAD) {
                "Close the game first, then delete and rename the files listed above, and install again."
            } else {
                "Close it and run the install again."
            };
            return Err(install_error(format!(
                "{left}\n\nWindows refused to write a file:\n{}\n\nAlmost always this means the game (or its \
launcher) is running and holding the file open. {tail}",
                e.msg
            ))
            .from(e));
        }
        if e.isa("RateLimited") || e.isa("Unavailable") {
            let recorded = write_manifest(&root, &g, &opt, rep, &pname, &level, false)?;
            // FIXED (rollback-record, HIGH): see roll_back
            let mut rw = |r: &mut Report| write_manifest(&root, &g, &opt, r, &pname, &level, false);
            let left = roll_back(&g, &root, rep, fresh, log, "", Some(&mut rw), &switched, recorded)?;
            log("");
            log(&e.msg);
            return Err(install_error(format!("{left}\n\n{}", e.msg)).from(e));
        }
        let mut note = String::new();
        let full = dnet::is_disk_full(Some(&e));
        if full {
            note = dnet::DISK_FULL_NOTE.into();
        } else if e.cls == "InstallError" {
            let said: Vec<&str> = e.msg.lines().map(|l| l.trim()).filter(|l| !l.is_empty()).collect();
            let said = said.join(" ");
            if !said.is_empty() {
                note = format!("{}{}", dnet::STOP_NOTE, said.chars().take(400).collect::<String>());
            }
        }
        if !note.is_empty() {
            rep.notes.push(note.clone());
        }
        let recorded = write_manifest(&root, &g, &opt, rep, &pname, &level, false)?;
        let mut rw = |r: &mut Report| write_manifest(&root, &g, &opt, r, &pname, &level, false);
        let left = roll_back(&g, &root, rep, fresh, log, &note, Some(&mut rw), &switched, recorded)?;
        if full {
            let cache = net().cache.to_string_lossy().into_owned();
            return Err(install_error(format!("{left}\n\n{}", dnet::disk_full_message(&e, Some(&root), Some(&cache)))).from(e));
        }
        let kind = if e.cls == "Unreachable" {
            "unreachable"
        } else if e.cls == "InstallError" {
            ""
        } else {
            dnet::net_kind(dnet::Failure::Err(&e))
        };
        if !kind.is_empty() {
            let said = if e.cls == "Unreachable" {
                e.msg.clone()
            } else {
                let (what, todo) = dnet::net_explain(kind, "");
                format!("The download failed: {what} ({}). {todo}", e.msg)
            };
            log("");
            log(&left);
            log(&said);
            return Err(install_error(format!("{left}\n\n{said}")).from(e));
        }
        log("");
        log(&format!("Install did not finish. {left}"));
        return Err(e);
    }

    // --- did everything survive? (antivirus quarantine)
    let mut missing = Vec::new();
    for rel in &rep.written {
        if rel.ends_with(BACKUP_SUFFIX) {
            continue;
        }
        if !pyfs::exists(&pp::pjoin(&root, rel))? {
            missing.push(rel.clone());
        }
    }
    if !missing.is_empty() {
        let names = missing.iter().take(4).cloned().collect::<Vec<_>>().join(", ") + if missing.len() > 4 { "..." } else { "" };
        rep.warnings.push(format!(
            "{} file(s) were written and are no longer there: {names}. Almost always this is antivirus quarantining \
them. These components are unsigned and uncommon, so heuristic scanners flag them; the detections are false \
positives on software this tool downloads from its publishers, not on the tool. Restore them from your antivirus \
quarantine and add this game folder to its exclusions, then install again.",
            missing.len()
        ));
        log("");
        log(&format!("      !! {} files vanished after being written - check your antivirus quarantine", missing.len()));
        for m in missing.iter().take(8) {
            log(&format!("         {m}"));
        }
    }
    clear_failure(&root);
    set_gpu_pref(&root, &g, &opt, rep, log)?;
    let rec = write_manifest(&root, &g, &opt, rep, &proxy, &level, true)?;
    finish_record(rec, rep, log);
    let warns: Vec<J> = rep.warnings.iter().map(|w| J::s(w)).collect();
    if !record_lost(&warns) {
        pe_s(dlss5_prefs::add_install(&root))?;
    }
    (c.prog)(100, "Done");
    Ok(())
}

/// What the two routes that finish inside the try block need.
struct Early<'a> {
    level: &'a str,
    trex: Option<&'a str>,
    flavour: &'a str,
    swap: bool,
}

/// The try block, 3378-4491. Ok(true): a route that finished inside it.
#[allow(clippy::too_many_arguments)]
fn try_body(
    g: &Game,
    opt: &mut Options,
    caller_opt: &mut Options,
    copied: bool,
    root: &str,
    x64: bool,
    dxvk_from: &str,
    proxy: &str,
    host: &str,
    rep: &mut Report,
    c: &mut Ctx,
    early: &Early,
    oproxy: &mut String,
    amd: Option<&dlss5_amdnr::Ready>,
    fov: Option<&crate::routes::FovReady>,
) -> PyResult<bool> {
    let n = net();
    let rootp = Path::new(root);
    // --- 0) REFramework first, on an RE Engine game
    if opt.path != ROUTE_REMIX && dlss5_reengine::detected(rootp) {
        c.begin("REFramework (RE Engine - so ReShade survives)")?;
        let files = dlss5_refw::install(&n, rootp, &mut *c.log)?;
        rep.written.extend(files);
        rep.notes.push(
            "REFramework installed: it loads before the game's own tamper checks and patches around them, so \
ReShade (below) does not get killed the way it would on its own."
                .into(),
        );
    }
    // --- 0b) DXVK
    if !dxvk_from.is_empty() {
        c.begin(&format!("DXVK ({dxvk_from} -> Vulkan)"))?;
        let (ver, files) = dlss5_dxvk::install(&n, rootp, x64, &mut *c.log, dxvk_from)?;
        rep.written.extend(files);
        let vs = sv(&ver);
        comp_set(rep, "dxvk", pyjson::from_serde(&ver));
        rep.notes.push(format!(
            "DXVK {vs} installed ({dxvk_from} -> Vulkan): the game renders on Vulkan and ReShade loads as a Vulkan \
layer, so nothing hooks the game itself. Use a borderless window, not exclusive fullscreen."
        ));
    }

    if opt.path == ROUTE_REMIX {
        let (lv, tx, fl, sw) = (early.level, early.trex, early.flavour, early.swap);
        routes::remix_body(g, opt, root, proxy, lv, tx, fl, sw, rep, c)?;
        return Ok(true);
    }
    if let (true, Some(fv)) = (opt.path == FOVEATED, fov) {
        routes::install_foveated(root, g, opt, fv, rep, c)?;
        clear_failure(root);
        set_gpu_pref(root, g, opt, rep, &mut *c.log)?;
        let rec = write_manifest(root, g, opt, rep, proxy, early.level, true)?;
        finish_record(rec, rep, &mut *c.log);
        let warns: Vec<J> = rep.warnings.iter().map(|w| J::s(w)).collect();
        if !record_lost(&warns) {
            pe_s(dlss5_prefs::add_install(root))?;
        }
        (c.prog)(100, "Done");
        return Ok(true);
    }
    if let (true, Some(amd)) = (opt.path == AMD, amd) {
        let hud_ok = hud_applies(g, opt);
        routes::install_amd(root, amd, rep, c, opt.hud_untouched && hud_ok, opt.nr_off)?;
        // The package's ReShade loads add-ons; its OptiScaler side has none.
        if amd.sub == dlss5_amdnr::SUB_RESHADE {
            place_probe(root, x64, opt, rep, c)?;
        }
        if opt.hud_untouched && !hud_ok {
            rep.warnings.push(
                "'HUD untouched' was not set: DLSSNR-AMD's ReShade side always runs on the finished picture".into(),
            );
        }
        clear_failure(root);
        set_gpu_pref(root, g, opt, rep, &mut *c.log)?;
        let rec = write_manifest(root, g, opt, rep, proxy, early.level, true)?;
        finish_record(rec, rep, &mut *c.log);
        let warns: Vec<J> = rep.warnings.iter().map(|w| J::s(w)).collect();
        if !record_lost(&warns) {
            pe_s(dlss5_prefs::add_install(root))?;
        }
        (c.prog)(100, "Done");
        return Ok(true);
    }
    if opt.path == OPTI {
        routes::opti_body(g, opt, root, early.level, oproxy, rep, c)?;
        return Ok(true);
    }

    // --- 1) ReShade
    c.begin("ReShade")?;
    let own_rs = own(opt, "reshade");
    let (ver, setup) = if let Some(rs) = &own_rs {
        // The person's own DLL: refused above wherever ReShade's setup is
        // needed (a Vulkan/OpenXR layer, the 64-bit helper).
        let ver = format!("{OWN_PREFIX}{}", &own_hash(rs)?[..12]);
        c.log(&format!("      ReShade: your own {}", pp::name(rs)));
        rep.notes.push(format!("ReShade: your own file ({})", pp::name(rs)));
        (ver, String::new())
    } else {
        let (ver, url) = reshade_release(opt)?;
        let setup = c.dl(&url, &format!("ReShade_Setup_{ver}_Addon.exe"))?;
        c.log(&format!("      ReShade {ver}"));
        (ver, setup)
    };
    comp_set(rep, "reshade", J::s(&ver));
    if opt.vr && !x64 {
        c.log("      VR: the OpenXR layer is 64-bit only - skipped for this 32-bit game");
    } else if opt.vr {
        let (xr_manifest, xr_fresh) = {
            let l = &mut c.log;
            let mut lg = |s: String| l(&s);
            openxr().install_layer(Path::new(&setup), &mut lg)?
        };
        pe_s(dlss5_prefs::add_openxr_game(root))?;
        if xr_fresh {
            rep.notes.push(
                "registered ReShade as an OpenXR layer for this user, so ReShade loads into the headset's image; it \
loads into EVERY OpenXR application until 'uninstall' removes it"
                    .into(),
            );
        } else {
            rep.notes.push(format!("reused the existing ReShade OpenXR layer ({xr_manifest})"));
        }
        rep.warnings.push(
            "VR: ReShade loads into the headset image, the DLSS 5 pass does not run there with ReShade's \
OpenXR layer; OpenXR games only (not OpenVR/SteamVR)"
                .into(),
        );
    }
    if is(&g.api, "Vulkan") {
        let mut vk = vulkan();
        let (manifest, layer_new) = {
            let l = &mut c.log;
            let mut lg = |s: String| l(&s);
            vk.install_layer(Path::new(&setup), &mut lg, !x64)?
        };
        pe_s(dlss5_prefs::add_vulkan_game(root))?;
        if layer_new {
            rep.notes.push(
                "registered ReShade as a Vulkan layer for this user - it now loads into EVERY Vulkan application, \
not just this game"
                    .into(),
            );
            let mreg = vk.machine_registered(x64);
            rep.warnings.push(if mreg {
                "the Vulkan layer is global, and also registered for all users; 'uninstall' removes that part only \
while the tool runs as administrator"
                    .into()
            } else {
                "the Vulkan layer is global; 'uninstall' removes it again".to_string()
            });
            if vk.machine_registered(x64) {
                rep.notes.push(format!(
                    "a copy of the layer is in {} and on the machine's list (all users), the one a game started as \
administrator reads; taking it off again needs this tool run as administrator",
                    vk.machine_dir()
                ));
            }
        } else {
            rep.notes.push(format!("reused the existing ReShade Vulkan layer ({manifest})"));
        }
    } else if headset_only(g, opt) {
        c.log("      VR headset mode: no proxy DLL - ReShade loads through its OpenXR layer only");
        rep.warnings.push(VR_HEADSET_NOTE.into());
    } else if let Some(rs) = &own_rs {
        copy(rs, &pp::pjoin(root, proxy), rep, root)?;
        c.log(&format!("      {proxy} <- {} (your own file)", pp::name(rs)));
    } else {
        let dst = pp::pjoin(root, proxy);
        backup(&dst, rep, root)?;
        dnet::extract_one(Path::new(&setup), if x64 { "ReShade64.dll" } else { "ReShade32.dll" }, Path::new(&dst))?;
        rep.written.push(proxy.to_string());
        c.log(&format!("      {proxy} <- ReShade{}.dll", if x64 { "64" } else { "32" }));
    }
    place_probe(root, x64, opt, rep, c)?;
    let spl = split(g, opt);
    if spl {
        dnet::extract_one(Path::new(&setup), "ReShade64.dll", Path::new(&pp::pjoin(host, "dxgi.dll")))?;
        rep.written.push(format!("{HOST_DIR}/dxgi.dll"));
        c.log(&format!("      {HOST_DIR}/dxgi.dll <- ReShade64.dll (for the helper process)"));
    }

    // --- 2) the path-specific middle
    let legacy = pp::pjoin(root, LEGACY_BRIDGE_ADDON);
    if opt.path == BRIDGE {
        c.begin("dlss5-bridge")?;
        let (btag, burl) = n.resolve_bridge()?;
        let btag = sv(&btag);
        let bf = c.dl(burl.as_str().unwrap_or(""), &format!("dlss5-bridge-{btag}.addon64"))?;
        copy(&bf, &pp::pjoin(root, BRIDGE_ADDON), rep, root)?;
        c.log(&format!("      dlss5-bridge {btag}"));
        rep.notes.push(format!("bridge version: {btag}"));
        comp_set(rep, "bridge", J::s(&btag));
        if pyfs::is_file(&legacy)? {
            match pyfs::unlink(&legacy) {
                Ok(()) => {
                    c.log("      removed the older dlss5-dx11-bridge.addon64 (both loading at once conflict)");
                    rep.notes.push("removed a legacy dlss5-dx11-bridge.addon64".into());
                }
                Err(e) if is_oserr(&e) => rep.warnings.push(
                    "could not remove the older dlss5-dx11-bridge.addon64 - delete it by hand, it conflicts".into(),
                ),
                Err(e) => return Err(e),
            }
        }
    } else if pyfs::is_file(&legacy)? {
        // #439: an older bridge left from another route hooks the same device.
        backup(&legacy, rep, root)?;
        let kept_copy = pyfs::is_file(&pp::pjoin(root, &format!("{LEGACY_BRIDGE_ADDON}{BACKUP_SUFFIX}")))?
            || rep.preinstalled.iter().any(|x| x == LEGACY_BRIDGE_ADDON);
        let r = if kept_copy { pyfs::unlink(&legacy) } else { Err(PyErr::new("OSError", "no backup copy")) };
        match r {
            Ok(()) => {
                c.log(&format!(
                    "      moved the older {LEGACY_BRIDGE_ADDON} aside (it would load beside this route's add-on)"
                ));
                rep.notes.push(format!("moved an older {LEGACY_BRIDGE_ADDON} aside"));
            }
            Err(e) if is_oserr(&e) => rep.warnings.push(format!(
                "could not move the older {LEGACY_BRIDGE_ADDON} aside - delete it by hand, it conflicts"
            )),
            Err(e) => return Err(e),
        }
    }

    if opt.path == FEEDER {
        install_feeder_parts(g, opt, root, host, rep, c)?;
    }

    // --- 5/6/7) DLSS parts
    let mut dlss_dir = if spl { host.to_string() } else { root.to_string() };
    let catalog = n.rhi_catalog(false)?;
    if let Some(fb) = n.last_fallback() {
        c.log(&format!("      {fb}"));
        if !rep.warnings.contains(&fb) {
            rep.warnings.push(fb);
        }
    }
    if opt.path == UPSTREAM {
        c.begin("neural-upstream")?;
        let (utag, uurl) = n.resolve_upstream()?;
        let utag = sv(&utag);
        let uf = c.dl(uurl.as_str().unwrap_or(""), &format!("neural-upstream-{utag}.addon64"))?;
        copy(&uf, &pp::pjoin(&dlss_dir, UPSTREAM_ADDON), rep, root)?;
        c.log(&format!("      neural-upstream {utag} -> {UPSTREAM_ADDON}"));
        if utag == "latest" {
            c.log("      (GitHub's API was out of reach; took the newest release by its download redirect)");
        }
        rep.notes.push(format!("upstream version: {utag}"));
        comp_set(rep, "upstream", J::s(&utag));
        rep.notes.push(
            "neural-upstream runs the network itself, before the game's DLSS: no renodx-dlss5 add-on on this route, \
and the game's nvngx_dlss.dll is left alone"
                .into(),
        );
    } else if opt.path == STANDALONE {
        routes::standalone_parts(root, rep, c)?;
    } else if opt.path == UPLIFT {
        routes::install_uplift(root, rep, c)?;
    } else {
        renodx_addon(g, opt, caller_opt, copied, root, &dlss_dir, &catalog, rep, c)?;
    }
    if opt.path == UPLIFT {
        dlss_dir = pp::pjoin(root, UPLIFT_DIR);
    }

    c.begin("nvngx_dlssnr.dll")?;
    let (card, sm) = gpu_detect();
    let card = card.filter(|x| !x.is_empty());
    match &card {
        Some(cd) => c.log(&format!("      graphics card: {cd} ({})", dlss5_gpu::label(sm))),
        None => c.log("      no NVIDIA card detected"),
    }
    let candidates: Vec<Value> = if let Some(e) = &c.own.nr {
        vec![e.clone()]
    } else {
        let nr_fam = family_key(&catalog, "dlssnr")?;
        match opt.dlssnr.as_deref().filter(|w| !w.is_empty()) {
            Some(w) => vec![sources::pick(&nr_fam, Some(w))?.to_json()],
            None => pe_s(dlss5_gpu::order_dlssnr(&nr_fam.iter().map(|e| e.to_json()).collect::<Vec<_>>(), sm))?,
        }
    };
    let your = card.clone().unwrap_or_else(|| "your card".into());
    let mut tried: Vec<String> = Vec::new();
    let mut chosen = None;
    let nr_path = pp::pjoin(&dlss_dir, DLSSNR);
    for e in candidates {
        let label = sv(&e["label"]);
        let f = c.dl(e["url"].as_str().unwrap_or(""), &format!("dlssnr-{label}.zip"))?;
        extract(&f, DLSSNR, &nr_path, rep, root)?;
        let (compat, why_gpu) = dlss5_gpu::check(Path::new(&nr_path), sm);
        if compat == Some(false) && !opt.ignore_gpu_mismatch {
            if opt.dlssnr.as_deref().is_some_and(|w| !w.is_empty()) {
                return Err(install_error(format!(
                    "Build {label} will not run on {your}.\n\n{why_gpu}{}\n\nLeave the version on Auto and the tool \
picks the newest build that supports your card.",
                    dlss5_gpu::other_build(&label)
                )));
            }
            c.log(&format!("      skipped {label} - {why_gpu}"));
            tried.push(label);
            continue;
        }
        chosen = Some((label, compat, why_gpu));
        break;
    }
    let Some((label, compat, why_gpu)) = chosen else {
        return Err(install_error(format!(
            "No suitable nvngx_dlssnr build found for {your}.\n\nTried: {}\n\nDLSS 5 currently runs on NVIDIA RTX \
20 series and newer.",
            tried.join(", ")
        )));
    };
    rep.written.push(relative_to(&nr_path, root).ok_or_else(|| PyErr::new("ValueError", ""))?);
    c.log(&format!("      nvngx_dlssnr {label}"));
    rep.notes.push(format!("dlssnr version: {label}"));
    comp_set(rep, "dlssnr", J::s(&label));
    if !tried.is_empty() {
        rep.notes.push(format!("skipped as incompatible: {}", tried.join(", ")));
    }
    if let Some(tier) = dlss5_gpu::tier_note(sm) {
        c.log(&format!("      {tier}"));
        rep.notes.push(tier.into());
    }
    match compat {
        Some(true) => c.log(&format!("      GPU check: {why_gpu}")),
        Some(false) => {
            c.log(&format!("      GPU check: {why_gpu}"));
            rep.warnings.push(format!("dlssnr {label} does not match your card - installed anyway"));
        }
        None => rep.warnings.push(format!("could not verify GPU compatibility ({why_gpu})")),
    }

    if opt.path == UPSTREAM || opt.path == UPLIFT {
        rep.skipped.push(DLSS.into());
    } else {
        c.begin("nvngx_dlss.dll")?;
        let game_has = pyfs::is_file(&pp::pjoin(root, DLSS))? && !rep.written.iter().any(|w| w == DLSS);
        if x64 && !spl && game_has && opt.keep_game_dlss {
            c.log("      the game ships its own nvngx_dlss.dll, left untouched");
            rep.skipped.push(DLSS.into());
        } else {
            let nested = nested_game_dlss(root, g, opt, x64, &rep.preinstalled)?;
            let dst = pp::pjoin(&dlss_dir, DLSS);
            let was = pe::file_version(Path::new(&dst));
            let dfam = family_key(&catalog, "dlss")?;
            let e = place_family(&dfam, opt.dlss.as_deref(), &dst, rep, root, c, DLSS, "dlss")?;
            c.log(&format!("      nvngx_dlss {}", swapped(&was, &e.label)));
            rep.notes.push(format!("dlss version: {}", e.label));
            comp_set(rep, "dlss", J::s(&e.label));
            if let Some(nst) = nested {
                if !same_path(&nst, &dst) {
                    swap_nested_dlss(&nst, &dfam, opt, rep, root, c)?;
                }
            }
        }
    }

    // Ray reconstruction: a swap, never an addition.
    if !opt.dlssd.is_empty() {
        c.begin(DLSSD)?;
        let mut rr: Option<(Entry, String)> = None;
        let have = find_runtime(root, DLSSD, Some(&g.folder))?;
        let fam = family(&catalog, "dlssd").unwrap_or_default();
        match &have {
            None => {
                c.log(
                    "      this game does not ship nvngx_dlssd.dll - ray reconstruction is not something it asks for, \
so nothing was written",
                );
                rep.skipped.push(DLSSD.into());
            }
            Some(_) if fam.is_empty() => {
                c.log("      no nvngx_dlssd build could be listed");
                rep.skipped.push(DLSSD.into());
            }
            Some(h) => {
                let rr_was = pe::file_version(Path::new(h));
                match place_family(&fam, Some(&opt.dlssd), h, rep, root, c, DLSSD, "dlssd") {
                    Ok(e) => rr = Some((e, rr_was)),
                    Err(ex) if reraised(&ex) => return Err(ex),
                    Err(ex) => {
                        c.log(&format!(
                            "      nvngx_dlssd could not be fetched ({}) - the game keeps the one it shipped",
                            ex.msg
                        ));
                        rep.warnings.push(
                            "ray reconstruction was not swapped: the download did not arrive. The game keeps the \
runtime it shipped, and everything else installed normally."
                                .into(),
                        );
                        rep.skipped.push(DLSSD.into());
                    }
                }
            }
        }
        if let (Some((e, rr_was)), Some(h)) = (rr, &have) {
            let wher = rel_rec(h, root);
            c.log(&format!("      nvngx_dlssd {}  ({wher})", swapped(&rr_was, &e.label)));
            rep.notes.push(format!(
                "ray reconstruction: {} (the game's own is backed up and comes back on uninstall)",
                e.label
            ));
            rep.notes.push(
                "a launcher that verifies its files will put its own nvngx_dlssd.dll back, and an online game's \
anti-cheat can treat a changed file as tampering - this is a single-player swap"
                    .into(),
            );
            comp_set(rep, "dlssd", J::s(&e.label));
        }
    }
    if opt.path == STANDALONE {
        routes::dlssg_step(opt, root, &catalog, sm, rep, c)?;
    }

    // --- 8) host64
    if spl {
        c.begin("host64 helper process")?;
        ini_e(dlss5_reshade_ini::write_addon_only_ini(Path::new(host)), &pp::pjoin(host, "ReShade.ini"))?;
        rep.written.push(format!("{HOST_DIR}/ReShade.ini"));
        c.log(&format!("      {HOST_DIR}/ ready (ReShade + DLSS parts inside)"));
    }

    // --- 8b) RTX 40 multi-frame generation (opt-in)
    if opt.mfg {
        let api = jstr(&g.api);
        let (ok_mfg, why_mfg) = dlss5_mfg::applies(gpu_detect().1, &api, root, Some(&g.folder))?;
        let (mtag, mfiles) = if ok_mfg {
            c.begin("RTX 40 multi-frame generation")?;
            let taken: Vec<String> =
                if dlss5_reengine::detected(rootp) { vec![dlss5_refw::DINPUT8.to_string()] } else { vec![] };
            match dlss5_mfg::install(&n, root, g.exe.as_deref(), &mut *c.log, &taken, &rep.preinstalled) {
                Ok((t, f)) => (sv(&t), f),
                // FIXED (mfg-partial, HIGH): an opt-in extra - whatever stops
                // it is a warning, not the end of an install that is
                // otherwise done (mfg::install takes its own files back out
                // first). core/ caught five classes only, so a locked
                // dinput8.dll, a read-only dinput8.ini, a 404 or odd loader
                // JSON ended the whole install.
                Err(e) => {
                    c.log(&format!("      multi-frame generation skipped: {}", e.msg));
                    rep.warnings.push(format!("multi-frame generation not enabled: {}", e.msg));
                    (String::new(), vec![])
                }
            }
        } else {
            (String::new(), vec![])
        };
        if !mfiles.is_empty() {
            rep.written.extend(mfiles);
            comp_set(rep, "mfg", J::s(&mtag));
            rep.notes.push(format!(
                "RTX40MFG-Unlock {mtag}: multi-frame generation on this RTX 40 - pick the multiplier in ReShade's \
DLSS MFG tab (Follow game / fixed / Dynamic). The game's own DLSS Frame Generation must be ON; the unlock raises its \
multiplier, it does not add frame generation"
            ));
            rep.warnings.push(
                "multi-frame generation on RTX 40 is research software: artifacts, a frozen picture or a crash are \
possible at the higher multipliers, and on Vulkan"
                    .into(),
            );
        } else if !ok_mfg {
            c.log(&format!("      multi-frame generation skipped: {why_mfg}"));
            rep.warnings.push(format!("multi-frame generation not enabled: {why_mfg}"));
        }
    } else {
        let pre = rep.preinstalled.clone();
        for gone in dlss5_mfg::remove_leftovers(root, &pre, &mut *c.log)? {
            discard(&mut rep.preinstalled, &gone);
            discard(&mut rep.preinstalled, &gone.replace('\\', "/"));
        }
    }

    // --- 9) ReShade configuration
    c.begin("ReShade configuration")?;
    if opt.path == FEEDER {
        feeder_config(opt, root, rep, c)?;
    } else {
        addon_config(g, opt, root, rep, c)?;
    }
    if HP_ROUTES.contains(&opt.path.as_str()) {
        crate::probeaddon::place_highlight_protect(root, opt, rep, c)?;
    }
    nr_switch_and_look(g, opt, root, rep, c)?;
    overlay_key_step(root, rep, c)?;

    // --- 10) dlss5-feed.cfg / dlss5-bridge.cfg
    if opt.path == FEEDER {
        c.begin("dlss5-feed.cfg")?;
        let fcfg = pp::pjoin(root, dlss5_feedcfg::NAME);
        backup(&fcfg, rep, root)?;
        let feed = pyjson::to_serde(&opt.feed);
        let hw = if spl { Some(Value::Bool(true)) } else { None };
        dlss5_feedcfg::write(rootp, Some(&feed), hw.as_ref()).map_err(fc)?;
        rep.written.push(dlss5_feedcfg::NAME.into());
        let summary = if opt.feed.truthy() { dlss5_feedcfg::describe(&feed).map_err(fc)? } else { vec![] };
        if summary.is_empty() {
            c.log("      defaults (work_resolution=100, preset=0)");
        } else {
            for s in &summary {
                c.log(&format!("      {s}"));
            }
            rep.notes.extend(summary);
        }
    }
    bridge_cfg(opt, root, rep, c)?;
    Ok(false)
}

/// install() 4337-4360: the feeder's ReShade.ini, preset and carried keys.
fn feeder_config(opt: &Options, root: &str, rep: &mut Report, c: &mut Ctx) -> PyResult<()> {
    let rootp = Path::new(root);
    let ini = pp::pjoin(root, "ReShade.ini");
    let preset = pp::pjoin(root, "ReShadePreset.ini");
    backup(&ini, rep, root)?;
    backup(&preset, rep, root)?;
    let prov = opt.provider.to_i64().unwrap_or(i64::MAX);
    ini_e(dlss5_reshade_ini::write_reshade_ini(rootp, prov), &ini)?;
    ask_for_the_pass(root, opt, &mut *c.log)?;
    ini_e(dlss5_reshade_ini::write_preset(rootp, prov), &preset)?;
    let installs = pe_s(dlss5_prefs::installs())?;
    if let Some(src) = ini_e(dlss5_reshade_ini::carry_over(rootp, &installs), &ini)? {
        let pn = pp::name(&pp::parent(&src));
        c.log(&format!("      your ReShade keys and overlay settings carried over from {pn}"));
        rep.notes.push(format!("ReShade key bindings and overlay settings carried over from {pn}"));
    }
    rep.written.push("ReShade.ini".into());
    rep.written.push("ReShadePreset.ini".into());
    let Some((_, label, tech, _)) = dlss5_reshade_ini::provider(prov).filter(|_| opt.provider.to_i64().is_some())
    else {
        return Err(PyErr::new("KeyError", int_text(&opt.provider)));
    };
    c.log(&format!("      DLSS5_MV_PROVIDER={} ({label})", int_text(&opt.provider)));
    if let Some(t) = tech {
        c.log(&format!("      technique order: {t} -> {}", dlss5_reshade_ini::FEED_TECHNIQUE));
    } else if prov == dlss5_reshade_ini::BUILTIN {
        rep.notes.push("Motion vectors: DLSS5_Feed.fx's own, built in - nothing else to install or enable.".into());
    } else {
        rep.notes.push(
            "You must install your chosen provider's shader yourself, and place its technique ABOVE DLSS 5 Feed in \
ReShade."
                .into(),
        );
    }
    Ok(())
}

fn int_text(i: &PyInt) -> String {
    pyjson::py_str(&J::Int(i.clone()))
}

/// install() 4361-4440 for the add-on routes: ReShade only loads add-ons.
fn addon_config(g: &Game, opt: &Options, root: &str, rep: &mut Report, c: &mut Ctx) -> PyResult<()> {
    let rootp = Path::new(root);
    let ini = pp::pjoin(root, "ReShade.ini");
    backup(&ini, rep, root)?;
    ini_e(dlss5_reshade_ini::write_addon_only_ini(rootp), &ini)?;
    ask_for_the_pass(root, opt, &mut *c.log)?;
    if opt.path == ROUTE_RENODX {
        let exe_name = g.exe.as_ref().map(|e| pp::name(e)).unwrap_or_default();
        let held = ini_e(dlss5_reshade_ini::enable_renodx_dlss_nr(rootp, &exe_name), &ini)?;
        if !held.is_empty() && g.exe.is_none() {
            return Err(PyErr::new("AttributeError", "'NoneType' object has no attribute 'name'"));
        }
        if held == "kept" {
            rep.notes.push(format!(
                "DirectNeuralRenderingHookStage is already set in ReShade.ini and was left as it is - set it to 0 if \
{exe_name} closes itself at start."
            ));
        } else if !held.is_empty() {
            c.log("      [RENODX-DLSS] DirectNeuralRenderingHookStage=0");
            rep.notes.push(format!(
                "{exe_name} closes itself when neural rendering is hooked at start, so it starts with the hook off \
(DirectNeuralRenderingHookStage=0 in ReShade.ini). Start the game, open the ReShade overlay (Home) and switch neural \
rendering on there."
            ));
        }
    }
    if opt.path == UPSTREAM {
        rep.notes.push(
            "neural-upstream is configured from its 'NR Pre-Upscale' tab in the ReShade overlay. With DLSS Frame \
Generation on, set its cadence to Quality (every frame) or expect stutter."
                .into(),
        );
        rep.notes.push(
            "If the picture only gets darker, the add-on is not reading the game's exposure buffer (it normalises \
the frame against it, and some games do not expose one). There is no setting for that: switch the route to native, \
which runs after the game's own tone mapping."
                .into(),
        );
    }
    rep.written.push("ReShade.ini".into());
    if routes::shader_route_config(&opt.path, root, rep, c, opt.nr_off)? {
        return Ok(());
    }
    c.log("      add-on loading enabled (no shaders needed on this path)");
    rep.notes.push(
        "ReShade's overlay will report 'no .fx files found' on this route - normal, no shaders are used; the add-on \
tab is what matters"
            .into(),
    );
    Ok(())
}

/// 3.0: "test without DLSS" - the add-on's own switch, off; and on the
/// install after one, back on (the off value stays in ReShade.ini). Then
/// renodx-dlss SF's look dials.
fn nr_switch_and_look(g: &Game, opt: &Options, root: &str, rep: &mut Report, c: &mut Ctx) -> PyResult<()> {
    let rootp = Path::new(root);
    let ini = pp::pjoin(root, "ReShade.ini");
    if let Some(sw) = nr_switch_of(&opt.path) {
        if opt.nr_off || c.own.nr_was_off {
            let exe_name = g.exe.as_ref().map(|e| pp::name(e)).unwrap_or_default();
            match ini_e(dlss5_reshade_ini::set_nr_switch(rootp, sw, !opt.nr_off, &exe_name), &ini) {
                Ok(line) => {
                    let tail = if opt.nr_off { " - test without DLSS 5" } else { " - on again after a test without DLSS 5" };
                    c.log(&format!("      {line}{tail}"));
                    if opt.nr_off {
                        rep.notes.push(NR_OFF_NOTE.into());
                    }
                }
                Err(e) if e.isa("OSError") => {
                    rep.warnings.push(format!("could not set the add-on's own switch in ReShade.ini ({})", e.msg))
                }
                Err(e) => return Err(e),
            }
        }
    }
    if opt.look.truthy() && look_applies(opt) {
        match ini_e(dlss5_reshade_ini::write_look(rootp, &opt.look), &ini) {
            Ok(lines) => {
                for l in lines {
                    c.log(&format!("      [{}] {l}", dlss5_reshade_ini::SF_SECTION));
                }
            }
            Err(e) if e.isa("OSError") => rep.warnings.push(format!("could not write the look settings ({})", e.msg)),
            Err(e) => return Err(e),
        }
    } else if opt.look.truthy() {
        rep.warnings.push(
            "the look settings were not written: they are renodx-dlss SF's, and this route installs another add-on"
                .into(),
        );
    }
    Ok(())
}

/// The overlay key, last: carry_over copies [INPUT] from another game (#88).
fn overlay_key_step(root: &str, rep: &mut Report, c: &mut Ctx) -> PyResult<()> {
    let rootp = Path::new(root);
    let ini = pp::pjoin(root, "ReShade.ini");
    let key = overlay_key_pref()?;
    if !key.is_zero() && pyfs::is_file(&ini)? {
        let mut written = true;
        if let Err(e) = ini_e(dlss5_reshade_ini::set_overlay_key(rootp, key.to_i64().unwrap_or(i64::MAX)), &ini) {
            if !is_oserr(&e) {
                return Err(e);
            }
            c.log(&format!("      could not write the overlay key ({}) - ReShade keeps its own", e.msg));
            written = false;
        }
        let name = dlss5_reshade_ini::OVERLAY_KEYS
            .iter()
            .find(|(_, v)| key.to_i64() == Some(*v))
            .map(|(k, _)| k.to_string())
            .unwrap_or_else(|| format!("0x{}", key.fmt_02x()));
        if written {
            c.log(&format!("      ReShade overlay opens on {name}"));
            rep.notes.push(format!("ReShade's overlay opens on {name}{}", if name == "Home" { "" } else { ", not Home" }));
        }
    }
    Ok(())
}

/// install() 4477-4491: dlss5-bridge.cfg, merged into an existing one.
fn bridge_cfg(opt: &Options, root: &str, rep: &mut Report, c: &mut Ctx) -> PyResult<()> {
    let rootp = Path::new(root);
    if opt.path == BRIDGE {
        c.begin("dlss5-bridge.cfg")?;
        let mut cfg = dlss5_feedcfg::bridge_defaults(opt.native_dlss);
        match (&mut cfg, pyjson::to_serde(&opt.feed)) {
            (Value::Object(m), Value::Object(f)) => {
                for (k, v) in f {
                    m.insert(k, v);
                }
            }
            _ => return Err(PyErr::new("TypeError", "")),
        }
        let bcfg = pp::pjoin(root, dlss5_feedcfg::BRIDGE_NAME);
        if pyfs::is_file(&bcfg)? {
            c.log("      merging into the existing dlss5-bridge.cfg");
        }
        backup(&bcfg, rep, root)?;
        dlss5_feedcfg::write_bridge(rootp, Some(&cfg)).map_err(fc)?;
        rep.written.push(dlss5_feedcfg::BRIDGE_NAME.into());
        for line in dlss5_feedcfg::describe_bridge(&cfg).map_err(fc)? {
            c.log(&format!("      {line}"));
            rep.notes.push(line);
        }
        if !opt.native_dlss {
            c.log("      the bridge will build a synthetic contract from the driver's optical flow engine");
        }
    }
    Ok(())
}

fn fc<E: Into<FcErr>>(e: E) -> PyErr {
    e.into().0
}

pub struct FcErr(PyErr);
impl From<&'static str> for FcErr {
    fn from(c: &'static str) -> FcErr {
        FcErr(PyErr::new(c, ""))
    }
}
impl From<PyErr> for FcErr {
    fn from(e: PyErr) -> FcErr {
        FcErr(e)
    }
}

/// The renodx add-on step (4015-4108) for every route but upstream.
#[allow(clippy::too_many_arguments)]
fn renodx_addon(
    g: &Game,
    opt: &mut Options,
    caller_opt: &mut Options,
    copied: bool,
    root: &str,
    dlss_dir: &str,
    catalog: &sources::Catalog,
    rep: &mut Report,
    c: &mut Ctx,
) -> PyResult<()> {
    let sf = opt.path == ROUTE_RENODX;
    let addon_name = if sf { RENODX_SF } else { RENODX };
    c.begin(if sf { "DLSS 5 add-on (renodx-dlss SF)" } else { "DLSS 5 add-on (renodx)" })?;
    let empty = |o: &Option<String>| o.as_deref().is_none_or(|x| x.is_empty());
    if empty(&opt.renodx_local) && empty(&opt.renodx) {
        let (found, _) = pe_s(dlss5_prefs::find_renodx(sf))?;
        if let Some(f) = found {
            let fs_ = f.to_string_lossy().into_owned();
            opt.renodx_local = Some(fs_.clone());
            if !copied {
                caller_opt.renodx_local = Some(fs_.clone());
            }
            c.log(&format!("      the renodx build you picked: {}", pp::name(&fs_)));
        }
    }
    if let Some(src) = opt.renodx_local.clone().filter(|x| !x.is_empty()) {
        let src = pp::pathlib_str(&src);
        if !pyfs::is_file(&src)? {
            return Err(install_error(format!("Selected renodx file not found: {src}")));
        }
        match pe::exe_bitness(Path::new(&src)) {
            Ok(64) => {}
            Ok(_) => return Err(install_error("The selected renodx file is not 64-bit.")),
            Err(pe::PeError::Pe(m)) => {
                return Err(install_error(format!("The selected renodx file is not valid: {m}")));
            }
            Err(_) => return Err(PyErr::new("TypeError", "")),
        }
        copy(&src, &pp::pjoin(dlss_dir, addon_name), rep, root)?;
        let sn = pp::name(&src);
        c.log(&format!("      {sn} (your local file) -> {addon_name}"));
        rep.notes.push(format!("renodx: local file used ({sn})"));
    } else if sf {
        let fam = family(catalog, "renodx_sf").unwrap_or_default();
        if fam.is_empty() {
            return Err(install_error(
                "The mirror lists no renodx-dlss (SF) build. Pick 'use my file' with the add-on from the RenoDX \
Discord, or choose another route.",
            ));
        }
        let e = sources::pick(&fam, opt.renodx.as_deref())?.clone();
        let f = c.dl(e.url.as_str().unwrap_or(""), &format!("renodx-sf-{}.zip", e.label))?;
        let dst = pp::pjoin(dlss_dir, RENODX_SF);
        extract(&f, ".addon64", &dst, rep, root)?;
        rep.written.push(relative_to(&dst, root).ok_or_else(|| PyErr::new("ValueError", ""))?);
        c.log(&format!("      renodx-dlss SF {}", e.label));
        rep.notes.push(format!("renodx-dlss SF version: {}", e.label));
        comp_set(rep, "renodx_sf", J::s(&e.label));
    } else {
        let mut want: Option<String> = opt.renodx.clone().filter(|x| !x.is_empty());
        if want.is_none() && dlss5_gpu::driver_at_least(sources::DRIVER_FAULT_MIN, None) == Some(true) {
            let w = sources::DRIVER_FAULT_RENODX_PIN;
            c.log(&format!(
                "      driver {}: renodx-dlss5 pinned to {w} - 4.6/4.7 fault inside the NGX runtime on 616.64 and \
newer (every evaluate, no neural frame)",
                dlss5_gpu::driver_version().unwrap_or_else(|| "None".into())
            ));
            rep.notes.push(format!(
                "renodx-dlss5 pinned to {w}: on driver 616.64+ the 4.6/4.7 builds fault in the driver's NGX runtime \
on every evaluate"
            ));
            want = Some(w.into());
        }
        if want.is_none() && is(&g.api, "OpenGL") {
            let w = sources::OPENGL_RENODX_PIN;
            c.log(&format!("      OpenGL game: renodx-dlss5 pinned to {w} (4.70 stalls on GL after a few frames)"));
            rep.notes.push(format!("renodx-dlss5 pinned to {w}: newer builds stall on OpenGL"));
            want = Some(w.into());
        }
        if want.is_none() && opt.path == FEEDER {
            // Feeder builds below 0.8.0-beta.3 accept only 4.55.
            let ft = comp_get(rep, "feeder").unwrap_or(J::s(""));
            if let Some(w) = sources::renodx_for_feeder(ft.as_str()) {
                let fts = pyjson::py_str(&comp_get(rep, "feeder").unwrap_or(J::Null));
                c.log(&format!(
                    "      DLSS5-Feeder {fts} accepts renodx-dlss5 up to {w} - pinning to it (newer builds conflict; \
pick 'newest pre-release' under 'feeder build' to use them)"
                ));
                rep.notes.push(format!("renodx-dlss5 pinned to {w} for this feeder release - newer builds conflict with it"));
                want = Some(w.into());
            }
        }
        let rfam = family_key(catalog, "renodx")?;
        let e = sources::pick(&rfam, want.as_deref())?.clone();
        if let Some(w) = want.as_deref() {
            if e.label != w {
                let miss = format!(
                    "renodx-dlss5 {w} is not on the build list - installing {} instead, which is the kind of build \
that pin exists to avoid. If the neural pass faults, pick {w} under 'dlss5 add-on' in the game's settings.",
                    e.label
                );
                c.log(&format!("      {miss}"));
                rep.warnings.push(miss);
            }
        }
        let f = c.dl(e.url.as_str().unwrap_or(""), &format!("renodx-{}.zip", e.label))?;
        let dst = pp::pjoin(dlss_dir, RENODX);
        extract(&f, ".addon64", &dst, rep, root)?;
        rep.written.push(relative_to(&dst, root).ok_or_else(|| PyErr::new("ValueError", ""))?);
        c.log(&format!("      renodx-dlss5 {}", e.label));
        rep.notes.push(format!("renodx version: {}", e.label));
        comp_set(rep, "renodx", J::s(&e.label));
    }
    Ok(())
}

/// Shader headers, the feeder add-on and the motion-vector provider (2354).
fn install_feeder_parts(g: &Game, opt: &Options, root: &str, host: &str, rep: &mut Report, c: &mut Ctx) -> PyResult<()> {
    let n = net();
    routes::shader_headers(root, rep, c)?;

    c.begin("DLSS5-Feeder")?;
    let (tag, assets) = n.resolve_feeder(opt.feeder_prerelease, &opt.feeder_tag)?;
    let ts = sv(&tag);
    let how = if !opt.feeder_tag.is_empty() {
        "  (this exact build, as requested)"
    } else if opt.feeder_prerelease {
        "  (pre-release, as requested)"
    } else {
        ""
    };
    c.log(&format!("      DLSS5-Feeder {ts}{how}"));
    comp_set(rep, "feeder", pyjson::from_serde(&tag));
    if is(&g.api, "DX10") && sources::feeder_key(tag.as_str()) < sources::feeder_key(Some(sources::FEEDER_DX10_MIN)) {
        let m = sources::FEEDER_DX10_MIN;
        return Err(install_error(format!(
            "DLSS5-Feeder {ts} refuses Direct3D 10 games. Pick {m} or newer in 'feeder build' - that is the first build \
with the D3D10 relay - and install again."
        )));
    }
    let addon = feeder_addon(g, opt);
    let spl = split(g, opt);
    let mut needed: Vec<&str> = if spl { vec![FEEDER_HOST] } else { vec![] };
    needed.extend([addon, FEEDER_FX]);
    let asset = |name: &str| assets.0.iter().find(|(k, _)| k.as_str() == Some(name)).map(|(_, v)| sv(v));
    let zurl = assets.0.iter().find_map(|(k, u)| {
        let l = k.as_str().unwrap_or("").to_lowercase();
        (l.ends_with(".zip") && l.contains("feeder")).then(|| sv(u))
    });
    let mut zpath = None;
    if let Some(z) = &zurl {
        if needed.iter().any(|x| asset(x).is_none()) {
            let tail = z.rsplit('/').next().unwrap_or("");
            zpath = Some(c.dl(z, &format!("{ts}-{tail}"))?);
        }
    }
    for name in needed {
        let dest = if name.ends_with(".fx") {
            pp::pjoin(&pp::pjoin(root, SHADERS), name)
        } else if name == FEEDER_HOST {
            pp::pjoin(host, name)
        } else {
            pp::pjoin(root, name)
        };
        let own_f = if name == addon { own(opt, "feeder") } else { None };
        if let Some(of) = own_f {
            // The person's own add-on; the shader and the host stay the
            // release's (they are not theirs to replace here).
            copy(&of, &dest, rep, root)?;
            comp_set(rep, "feeder_addon", J::s(&format!("{OWN_PREFIX}{}", &own_hash(&of)?[..12])));
            rep.notes.push(format!("DLSS5-Feeder add-on: your own file ({})", pp::name(&of)));
        } else if let Some(u) = asset(name) {
            let f = c.dl(&u, &format!("{ts}-{name}"))?;
            copy(&f, &dest, rep, root)?;
        } else if let Some(z) = &zpath {
            extract(z, name, &dest, rep, root)?;
            rep.written.push(relative_to(&dest, root).ok_or_else(|| PyErr::new("ValueError", ""))?);
        } else {
            return Err(install_error(format!("The DLSS5-Feeder release has no {name}.")));
        }
        c.log(&format!("      {}", relative_to(&dest, root).unwrap_or_default()));
    }

    let prov = opt.provider.to_i64();
    if prov == Some(3) || prov == Some(4) {
        c.begin("LumeniteFX (motion vectors)")?;
        if let Some(theirs) = foreign_lumenite(root, &rep.preinstalled, LUMENITE_MARKER) {
            let rel_t = relative_to(&theirs, root).unwrap_or_default();
            let par = pp::parent(&rel_t);
            rep.notes.push(format!("LumeniteFX is already installed at {par} - your copy is used, nothing duplicated"));
            rep.skipped.push("LumeniteFX (already installed)".into());
            c.log(&format!("      already installed at {par} - using your copy, no duplicate"));
            return Ok(());
        }
        let z = c.dl(sources::LUMENITE_ZIP, sources::LUMENITE_ZIP_NAME)?;
        let want_fx =
            LUMENITE_PROVIDER_FX.iter().find(|(k, _)| Some(*k) == prov).map(|(_, v)| *v).unwrap_or("lumenite_Kernel.fx");
        check_lumenite(&z, want_fx)?;
        let zp = Path::new(&z);
        let ext = |e: &str| vec![e.to_string()];
        let mut w = dnet::extract_tree(zp, "Shaders", SHADERS, root, Some(&ext(".fx")), Some(&[want_fx.to_string()]))?;
        w.extend(dnet::extract_tree(zp, "Shaders/include", INCLUDE, root, Some(&ext(".fxh")), None)?);
        w.extend(dnet::extract_tree(zp, "Textures", TEXTURES, root, Some(&ext(".png")), None)?);
        let mut olds = pyfs::glob(&pp::pjoin(root, SHADERS), "lumenite_*.fx");
        olds.sort_by_key(|p| p.to_lowercase());
        let pre: Vec<String> = rep.preinstalled.iter().map(|p| p.replace('\\', "/")).collect();
        for old in olds {
            let rel_old = relative_to(&old, root).unwrap_or_default();
            let on = pp::name(&old);
            if on.to_lowercase() != want_fx.to_lowercase()
                && pre.contains(&rel_old.replace('\\', "/"))
                && pyfs::unlink(&old).is_ok()
            {
                rep.notes.push(format!("removed {on} - an effect the feed does not use, left by an earlier install"));
            }
        }
        for p_ in &w {
            rep.written.push(relative_to(p_, root).ok_or_else(|| PyErr::new("ValueError", ""))?);
        }
        c.log(&format!(
            "      {want_fx} + includes + texture ({} files) - only the provider the feed reads, not the whole pack",
            w.len()
        ));
    } else if prov == Some(2) {
        install_vort(root, rep, c)?;
    }
    Ok(())
}

/// VORT Motion beside the game: the .fx, its includes and its texture (2453).
/// Is this archive path (top folder dropped) one the LumeniteFX step
/// extracts? The three extract_tree calls, as one test.
fn lumenite_takes(rel: &str, want_fx: &str) -> bool {
    let rl = rel.to_lowercase();
    for (wh, ext) in [("shaders/include/", ".fxh"), ("textures/", ".png")] {
        if rl.starts_with(wh) && rl.ends_with(ext) && !rl[wh.len()..].contains('/') {
            return true;
        }
    }
    rl == format!("shaders/{}", want_fx.to_lowercase())
}

/// Refuse the LumeniteFX pack before the first write: the effect the feed
/// reads must be in it, and every file the step takes must match
/// sources::LUMENITE_SHA256. A mismatch deletes the cached zip, or every
/// retry reads the same one.
fn check_lumenite(z: &str, want_fx: &str) -> PyResult<()> {
    let short = &sources::LUMENITE_COMMIT[..8];
    let want = format!("shaders/{}", want_fx.to_lowercase());
    let res = (|| -> PyResult<String> {
        let mut zf = dlss5_core::py::zip::ZipFile::open(Path::new(z))?;
        let rels: Vec<(String, String)> = zf
            .namelist()
            .into_iter()
            .filter(|n| !n.ends_with('/'))
            .map(|n| {
                let r = if n.contains('/') { n.split('/').skip(1).collect::<Vec<_>>().join("/") } else { n.clone() };
                (n, r)
            })
            .collect();
        if !rels.iter().any(|(_, r)| r.to_lowercase() == want) {
            return Err(install_error(format!(
                "LumeniteFX {short} has no {want_fx}, so this motion-vector choice cannot be installed from it. \
Choose LumeniteFX Kernel 2.0 under 'motion vectors'."
            )));
        }
        for (n, r) in &rels {
            if !lumenite_takes(r, want_fx) {
                continue;
            }
            let got = dnet::sha256_bytes(&zf.read(n)?);
            let pin = sources::LUMENITE_SHA256.iter().find(|(k, _)| *k == r.to_lowercase()).map(|(_, v)| *v);
            if pin != Some(got.as_str()) {
                return Ok(r.clone());
            }
        }
        Ok(String::new())
    })();
    let bad = match res {
        Ok(b) => b,
        Err(e) if e.isa("OSError") || e.isa("BadZipFile") => {
            if e.msg.is_empty() { e.cls.clone() } else { e.msg.clone() }
        }
        Err(e) => return Err(e),
    };
    if !bad.is_empty() {
        let _ = pyfs::unlink(z);
        return Err(install_error(format!(
            "The LumeniteFX download does not match commit {short}, the one this tool installs ({bad}) - \
it is damaged or not that commit. Install again."
        )));
    }
    Ok(())
}

pub(crate) fn install_vort(root: &str, rep: &mut Report, c: &mut Ctx) -> PyResult<()> {
    c.begin("VORT Motion (motion vectors)")?;
    if let Some(theirs) = foreign_lumenite(root, &rep.preinstalled, VORT_FX) {
        let par = pp::parent(&relative_to(&theirs, root).unwrap_or_default());
        rep.notes.push(format!("VORT is already installed at {par} - your copy is used, nothing duplicated"));
        rep.skipped.push("VORT (already installed)".into());
        c.log(&format!("      already installed at {par} - using your copy, no duplicate"));
        return Ok(());
    }
    let z = c.dl(sources::VORT_ZIP, sources::VORT_ZIP_NAME)?;
    let fx_rel = format!("{SHADERS}\\{VORT_FX}");
    extract(&z, &format!("Shaders/{VORT_FX}"), &pp::pjoin(root, &fx_rel), rep, root)?;
    rep.written.push(fx_rel);
    let w = dnet::extract_tree(Path::new(&z), "Shaders/Includes", VORT_INCLUDE, root, Some(&[".fxh".to_string()]), None)?;
    for p_ in &w {
        rep.written.push(relative_to(p_, root).ok_or_else(|| PyErr::new("ValueError", ""))?);
    }
    let tx_rel = format!("{TEXTURES}\\{VORT_TEXTURE}");
    extract(&z, &format!("Textures/{VORT_TEXTURE}"), &pp::pjoin(root, &tx_rel), rep, root)?;
    rep.written.push(tx_rel);
    c.log(&format!("      {VORT_FX} + {} includes + {VORT_TEXTURE} (Vortigern, MIT)", w.len()));
    Ok(())
}
