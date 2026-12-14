//! Questions that write: each runs in its own copy of the fixture folders
//! (<dir>\rs here, <dir>\py for the Python), and the answer carries the
//! whole tree left behind, every path spelled "{side}".
#![allow(clippy::result_large_err)]

use std::path::Path;

use dlss5_core::py::hashlib::sha1_hexdigest;
use dlss5_core::testkit::copy_tree;
use dlss5_games::testkit::game_of;
use dlss5_installer as ins;
use dlss5_core::py::json::J;
use serde_json::{json, Value};

use super::{int_json, s, set_world, strs, j_value};

fn tree_into(root: &Path, d: &Path, out: &mut Vec<(String, i64, String)>) {
    let Ok(rd) = std::fs::read_dir(d) else { return };
    for e in rd.flatten() {
        let p = e.path();
        let rel = p.strip_prefix(root).unwrap_or(&p).to_string_lossy().replace('\\', "/");
        if p.is_dir() {
            out.push((format!("{rel}/"), -1, String::new()));
            tree_into(root, &p, out);
        } else {
            match std::fs::read(&p) {
                Ok(b) => out.push((rel, b.len() as i64, sha1_hexdigest(&b)[..16].to_string())),
                // held open by the "lock" step
                Err(_) => out.push((rel, std::fs::metadata(&p).map(|m| m.len() as i64).unwrap_or(0), "locked".into())),
            }
        }
    }
}

/// Every folder and file under root: [rel, size (-1 a folder), sha1[:16]].
pub fn tree(root: &Path) -> Value {
    let mut out = Vec::new();
    tree_into(root, root, &mut out);
    out.sort();
    json!(out.into_iter().map(|(a, b, c)| json!([a, b, c])).collect::<Vec<_>>())
}

/// Lay the side out: "src" is [[folder, rel], ...] copied in; "{side}" in
/// the request becomes the side folder.
pub fn enter(req: &Value) -> (Value, String) {
    let dir = req["dir"].as_str().unwrap_or(".");
    let root = dlss5_core::py::path::pjoin(dir, "rs");
    dlss5_core::testkit::wipe(Path::new(&root));
    let _ = std::fs::create_dir_all(&root);
    for sr in req["src"].as_array().into_iter().flatten() {
        let src = sr[0].as_str().unwrap_or("");
        if Path::new(src).is_dir() {
            copy_tree(Path::new(src), &Path::new(&root).join(sr[1].as_str().unwrap_or("")));
        }
    }
    let esc = root.replace('\\', "\\\\");
    let r: Value = serde_json::from_str(&req.to_string().replace("{side}", &esc)).unwrap_or(Value::Null);
    for w in r["write"].as_array().into_iter().flatten() {
        let p = Path::new(&root).join(w[0].as_str().unwrap_or(""));
        if let Some(d) = p.parent() {
            let _ = std::fs::create_dir_all(d);
        }
        let text = match &w[1] {
            Value::String(t) => t.clone(),
            other => other.to_string(), // a JSON value, written compact
        };
        let _ = std::fs::write(&p, text.as_bytes());
    }
    for a in r["attrs"].as_array().into_iter().flatten() {
        let p = Path::new(&root).join(a[0].as_str().unwrap_or(""));
        dlss5_core::testkit::set_attrs(&p, a[1].as_bool().unwrap_or(false), a[2].as_bool().unwrap_or(false));
    }
    (r, root)
}

/// The answer with every spelling of the side folder as "{side}", the side gone.
pub fn leave(a: Value, root: &str) -> Value {
    dlss5_core::testkit::wipe(Path::new(root));
    let esc = root.replace('\\', "\\\\");
    let esc2 = esc.replace('\\', "\\\\");
    let text = a.to_string().replace(&esc2, "{side}").replace(&esc, "{side}");
    serde_json::from_str(&text).unwrap_or(Value::Null)
}

pub fn rep_json(r: &ins::Report) -> Value {
    json!({
        "written": strs(&r.written), "skipped": strs(&r.skipped), "notes": strs(&r.notes),
        "warnings": strs(&r.warnings), "components": j_value(&r.components), "preinstalled": strs(&r.preinstalled),
        "sidelined": strs(&r.sidelined), "remix": j_value(&r.remix),
        "gpu_pref": r.gpu_pref.as_ref().map(j_value).unwrap_or(Value::Null),
    })
}

/// install() up to the previous route's uninstall (installer.py 3080-3317).
pub fn pre(req: &Value) -> Value {
    let (r, root) = enter(req);
    set_world(&r);
    let g = game_of(&r["game"]);
    let mut o = ins::Options::from_json(&r["opt"]);
    let mut lines: Vec<String> = Vec::new();
    let mut rep = None;
    let res = ins::refuse_first(&g, &o).and_then(|()| {
        let mut log = |x: &str| lines.push(x.to_string());
        let rp = rep.insert(ins::Report::default());
        ins::install_pre(&g, &mut o, rp, &mut |_, _, _| Ok(()), &mut |_, _| {}, &mut log)
    });
    let out = match res {
        Ok(_) => json!("reached"),
        Err(e) => json!({"err": e.cls, "msg": s(&e.msg)}),
    };
    let rep = rep.as_ref().map(rep_json).unwrap_or(Value::Null);
    let tree = tree(Path::new(&root));
    let a = json!({"r": out, "log": strs(&lines), "provider": int_json(&o.provider), "rep": rep, "files": tree});
    leave(a, &root)
}

/// uninstall() in the side folder: answer, log, tree, settings, registry,
/// graphics preferences.
pub fn uninstall(req: &Value) -> Value {
    let (r, root) = enter(req);
    set_world(&r);
    ins::set_no_sleep(true);
    let mut mem = dlss5_gpupref::Memory::default();
    for kv in r["gpupref"].as_array().into_iter().flatten() {
        mem.values.push((kv[0].as_str().unwrap_or("").to_string(), kv[1].as_str().unwrap_or("").to_string()));
    }
    ins::set_gpupref(Some(mem));
    let g = game_of(&r["game"]);
    let mut lines: Vec<String> = Vec::new();
    let out = {
        let mut log = |x: &str| lines.push(x.to_string());
        match ins::uninstall(&g, &mut log) {
            Ok(v) => strs(&v),
            Err(e) => json!({"err": e.cls}),
        }
    };
    let reg = ins::registry_now().map(|m| dlss5_core::testkit::dump(&m)).unwrap_or(Value::Null);
    let mut gp = ins::gpupref_now().unwrap_or_default();
    gp.sort();
    ins::set_gpupref(None);
    let pf = r["prefs"].as_str().unwrap_or("");
    let prefs = std::fs::read(pf).ok().map(|b| Value::String(String::from_utf8_lossy(&b).into_owned())).unwrap_or(Value::Null);
    let mut tree = tree(Path::new(&root));
    // the settings file holds the side's own path: compared as text above
    for f in tree.as_array_mut().into_iter().flatten() {
        if f[0].as_str().is_some_and(|n| n.starts_with("settings.json")) {
            f[2] = json!("");
        }
    }
    let a = json!({"r": out, "log": strs(&lines), "reg": reg, "gpupref": gp.iter().map(|(k, v)| json!([s(k), s(v)])).collect::<Vec<_>>(),
                   "prefs": prefs, "files": tree});
    leave(a, &root)
}

fn tree_blanked(root: &Path) -> Value {
    let mut t = tree(root);
    // the settings file, the record and the caches hold the side's own path
    // or a clock: compared as text (or not at all) instead
    for f in t.as_array_mut().into_iter().flatten() {
        let n = f[0].as_str().unwrap_or("").to_string();
        if n.starts_with("settings.json") || n.ends_with(ins::MANIFEST) || n.starts_with("c/") || n.starts_with("lad/") {
            f[2] = json!("");
        }
        if n.ends_with("worked-versions.json") {
            f[1] = json!(0); // holds the clock it was written at
        }
    }
    t
}

/// components.remix_runtime_stamp is [size, mtime_ns]: the time is the
/// side's own copy time, so only the size is compared.
fn blank_stamp(mut d: Value) -> Value {
    if let Some(st) = d.get_mut("components").and_then(|c| c.get_mut("remix_runtime_stamp")) {
        if let Some(l) = st.as_array_mut() {
            if l.len() > 1 {
                l[1] = json!("t");
            }
        }
    }
    // the exe's [size, mtime]: the mtime is the side's own copy time
    if let Some(l) = d.get_mut("exe_stamp").and_then(|x| x.as_array_mut()) {
        if l.len() > 1 {
            l[1] = json!("t");
        }
    }
    d
}

/// remember_working()'s record carries the clock it was written at.
fn blank_at(mut d: Value) -> Value {
    if let Some(o) = d.as_object_mut() {
        if o.contains_key("at") {
            o.insert("at".into(), json!("t"));
        }
        if let Some(r) = o.get_mut("record") {
            if r.is_object() {
                let b = blank_stamp(r.take());
                *r = b;
            }
        }
    }
    d
}

fn read_value(p: &Path) -> Value {
    match std::fs::read(p) {
        Ok(b) => {
            let t = String::from_utf8_lossy(&b).into_owned();
            serde_json::from_str(&t).unwrap_or(Value::String(t))
        }
        Err(_) => Value::Null,
    }
}

/// A sequence of installs and uninstalls in one side folder ("seq": [{"do":
/// "install", "opt": {...}} | {"do": "uninstall"} | {"do": "attrs", "attrs":
/// [...]} | {"do": "lock", "rel": ...} | {"do": "unlock"} | {"do": "write",
/// "write": [[rel, text]]}]), each answered
/// with its result, log, steps, report, the tree and the record after it.
pub fn install(req: &Value) -> Value {
    let (r, root) = enter(req);
    set_world(&r);
    ins::set_no_sleep(true);
    let lad = dlss5_core::py::path::pjoin(&root, "lad");
    let old_lad = std::env::var_os("LOCALAPPDATA");
    std::env::set_var("LOCALAPPDATA", &lad);
    let mut mem = dlss5_gpupref::Memory::default();
    for kv in r["gpupref"].as_array().into_iter().flatten() {
        mem.values.push((kv[0].as_str().unwrap_or("").to_string(), kv[1].as_str().unwrap_or("").to_string()));
    }
    ins::set_gpupref(Some(mem));
    ins::set_worked_file(Some(Path::new(&lad).join("dlss5-autopilot").join("worked-versions.json")));
    let g = game_of(&r["game"]);
    let mut out = Vec::new();
    let mut locks: Vec<std::fs::File> = Vec::new();
    for st in r["seq"].as_array().into_iter().flatten() {
        let mut lines: Vec<String> = Vec::new();
        let mut steps: Vec<Value> = Vec::new();
        let mut a = json!({});
        match st["do"].as_str().unwrap_or("") {
            "install" => {
                let mut o = ins::Options::from_json(&st["opt"]);
                let mut rep = None;
                let res = {
                    let mut log = |x: &str| lines.push(x.to_string());
                    let stop_at = st["stop_at"].as_u64().map(|x| x as usize);
                    let mut step = |i: usize, n: usize, name: &str| {
                        steps.push(json!([i, n, s(name)]));
                        if stop_at == Some(i) {
                            return Err(dlss5_core::py::err::PyErr::new("Stopped", "stopped by the person"));
                        }
                        Ok(())
                    };
                    let mut prog = |_: i64, _: &str| {};
                    ins::install(&g, &mut o, &mut step, &mut prog, &mut log, &mut rep)
                };
                a["r"] = match res {
                    Ok(()) => json!("ok"),
                    Err(e) => json!({"err": e.cls, "msg": s(&e.msg)}),
                };
                a["rep"] = blank_stamp(rep.as_ref().map(rep_json).unwrap_or(Value::Null));
                a["provider"] = int_json(&o.provider);
                a["renodx_local"] = json!(o.renodx_local);
            }
            "uninstall" => {
                let mut log = |x: &str| lines.push(x.to_string());
                a["r"] = match ins::uninstall(&g, &mut log) {
                    Ok(v) => strs(&v),
                    Err(e) => json!({"err": e.cls}),
                };
            }
            "attrs" => {
                for at in st["attrs"].as_array().into_iter().flatten() {
                    let p = Path::new(&root).join(at[0].as_str().unwrap_or(""));
                    dlss5_core::testkit::set_attrs(&p, at[1].as_bool().unwrap_or(false), at[2].as_bool().unwrap_or(false));
                }
            }
            "lock" => {
                let p = Path::new(&root).join(st["rel"].as_str().unwrap_or(""));
                if let Some(f) = lock_file(&p) {
                    locks.push(f);
                }
            }
            "unlock" => locks.clear(),
            "crash" => {
                // the window's record of a crash on launch, then what the
                // next install would be offered
                let r_ = ins::remember_launch_crash(&g.install_dir(), st["when"].as_f64().unwrap_or(0.0), "m.dll", "0xc0000005");
                a["r"] = match r_.and_then(|()| ins::crash_offer(&g)) {
                    Ok((offer, text)) => json!({"offer": offer, "text": s(&text)}),
                    Err(e) => json!({"err": e.cls}),
                };
                a["launch"] = j_value(&ins::launch_crash(&g.install_dir()));
            }
            "write" => {
                for w in st["write"].as_array().into_iter().flatten() {
                    let p = Path::new(&root).join(w[0].as_str().unwrap_or(""));
                    if let Some(d) = p.parent() {
                        let _ = std::fs::create_dir_all(d);
                    }
                    let _ = std::fs::write(&p, w[1].as_str().unwrap_or("").as_bytes());
                }
            }
            "mtime" => {
                let p = Path::new(&root).join(st["rel"].as_str().unwrap_or(""));
                let t = std::time::UNIX_EPOCH + std::time::Duration::from_secs_f64(st["t"].as_f64().unwrap_or(0.0));
                if let Ok(f) = std::fs::OpenOptions::new().write(true).open(&p) {
                    let _ = f.set_modified(t);
                }
            }
            "rm" => {
                let _ = std::fs::remove_file(Path::new(&root).join(st["rel"].as_str().unwrap_or("")));
            }
            "pin" => {
                // the worked record's versions replaced (a build that is gone)
                let wf = ins::worked_file();
                if let Ok(text) = std::fs::read_to_string(&wf) {
                    if let Ok(Value::Object(mut all)) = serde_json::from_str::<Value>(&text) {
                        for v in all.values_mut() {
                            v["versions"] = st["versions"].clone();
                            if let Some(Value::Object(r)) = st.get("record") {
                                for (rk, rv) in r {
                                    v["record"][rk.as_str()] = rv.clone();
                                }
                            }
                        }
                        let _ = std::fs::write(&wf, Value::Object(all).to_string());
                    }
                }
            }
            "updated" => {
                let u = ins::game_updated(&g);
                a["r"] = json!([u.updated, strs(&u.gone), u.offer, s(&u.text)]);
            }
            "remember" => {
                let src = st["source"].as_str().unwrap_or("");
                a["r"] = blank_at(j_value(&ins::remember_working(&g.install_dir(), src)));
            }
            "worked" => a["r"] = blank_at(j_value(&ins::worked_versions(&g.install_dir()))),
            "check" => {
                a["r"] = match ins::rollback_check(&g) {
                    Ok((ok, v, m, t)) => json!([ok, j_value(&J::Dict(v)), strs(&m), s(&t)]),
                    Err(e) => json!({"err": e.cls}),
                };
            }
            "pv" => {
                let o = ins::Options::from_json(&st["opt"]);
                a["r"] = match ins::preview(&g, &o) {
                    Ok(pv) => json!(pv.blockers.iter().map(|b| s(b)).collect::<Vec<_>>()),
                    Err(e) => json!({"err": e.cls}),
                };
            }
            "hpdir" => {
                *ins::HP_DIR.lock().unwrap() =
                    st["rel"].as_str().map(|r| dlss5_core::py::path::pjoin(&root, r));
            }
            "mm" => {
                let p = dlss5_core::py::path::pjoin(&root, st["rel"].as_str().unwrap_or(""));
                let names: Vec<String> = st["names"]
                    .as_array()
                    .map(|a| a.iter().filter_map(|x| x.as_str().map(String::from)).collect())
                    .unwrap_or_default();
                a["r"] = json!([s(&ins::mod_manager_refusal(&p)), s(&ins::mod_manager_warning(&p, &names))]);
            }
            "mmini" => {
                let gp = match st["rel"].as_str() {
                    Some(r) => dlss5_core::py::path::pjoin(&root, r),
                    None => st["raw"].as_str().unwrap_or("").to_string(),
                };
                let dir = dlss5_core::py::path::pjoin(
                    &dlss5_core::py::path::pjoin(&dlss5_core::py::path::pjoin(&root, "lad"), "ModOrganizer"),
                    st["inst"].as_str().unwrap_or(""),
                );
                let _ = std::fs::create_dir_all(&dir);
                let _ = std::fs::write(
                    dlss5_core::py::path::pjoin(&dir, ins::MO2_INI),
                    format!("[General]\r\ngamePath=@ByteArray({})\r\n", gp.replace('\\', "\\\\")),
                );
            }
            "hookw" => a["r"] = json!(s(&ins::hook_warning(&g.install_dir(), st["path"].as_str().unwrap_or("")))),
            "ropts" => {
                let root_ = g.install_dir();
                a["r"] = match ins::rollback_options(&root_, &ins::worked_versions(&root_)) {
                    Ok(Some(o)) => j_value(&o.asdict()),
                    Ok(None) => Value::Null,
                    Err(e) => json!({"err": e.cls}),
                };
            }
            d @ ("repair" | "rollback") => {
                let mut rep = None;
                let res = {
                    let mut log = |x: &str| lines.push(x.to_string());
                    let mut step = |i: usize, n: usize, name: &str| {
                        steps.push(json!([i, n, s(name)]));
                        Ok(())
                    };
                    let mut prog = |_: i64, _: &str| {};
                    if d == "repair" {
                        ins::repair(&g, &mut step, &mut prog, &mut log, &mut rep)
                    } else {
                        ins::rollback(&g, &mut step, &mut prog, &mut log, &mut rep)
                    }
                };
                a["r"] = match res {
                    Ok(()) => json!("ok"),
                    Err(e) => json!({"err": e.cls, "msg": s(&e.msg)}),
                };
                a["rep"] = blank_stamp(rep.as_ref().map(rep_json).unwrap_or(Value::Null));
            }
            _ => {}
        }
        a["log"] = strs(&lines);
        a["steps"] = json!(steps);
        a["files"] = tree_blanked(Path::new(&root));
        let man = Path::new(&root).join(r["man"].as_str().unwrap_or("")).join(ins::MANIFEST);
        a["man"] = blank_stamp(read_value(&man));
        out.push(a);
    }
    locks.clear();
    ins::set_worked_file(None);
    *ins::HP_DIR.lock().unwrap() = None;
    let reg = ins::registry_now().map(|m| dlss5_core::testkit::dump(&m)).unwrap_or(Value::Null);
    let mut gp = ins::gpupref_now().unwrap_or_default();
    gp.sort();
    ins::set_gpupref(None);
    let pf = r["prefs"].as_str().unwrap_or("");
    let prefs = std::fs::read(pf).ok().map(|b| Value::String(String::from_utf8_lossy(&b).into_owned())).unwrap_or(Value::Null);
    match old_lad {
        Some(v) => std::env::set_var("LOCALAPPDATA", v),
        None => std::env::remove_var("LOCALAPPDATA"),
    }
    let a = json!({"seq": out, "reg": reg, "gpupref": gp.iter().map(|(k, v)| json!([s(k), s(v)])).collect::<Vec<_>>(),
                   "prefs": prefs});
    leave(a, &root)
}

/// The file opened with share mode 0: every other open of it fails with a
/// sharing violation until the handle is dropped (a running game's lock).
#[cfg(windows)]
fn lock_file(p: &Path) -> Option<std::fs::File> {
    use std::os::windows::fs::OpenOptionsExt;
    std::fs::OpenOptions::new().read(true).share_mode(0).open(p).ok()
}

#[cfg(not(windows))]
fn lock_file(p: &Path) -> Option<std::fs::File> {
    std::fs::File::open(p).ok()
}

/// "update all" over several side games: "prep" [[game index, opt]] are
/// installed first, "attrs" applied, then the worker loop runs; the answer
/// is the window's queue messages in order, the log, and the tree.
pub fn update_all(req: &Value) -> Value {
    let (r, root) = enter(req);
    set_world(&r);
    ins::set_no_sleep(true);
    let lad = dlss5_core::py::path::pjoin(&root, "lad");
    let old_lad = std::env::var_os("LOCALAPPDATA");
    std::env::set_var("LOCALAPPDATA", &lad);
    ins::set_gpupref(Some(dlss5_gpupref::Memory::default()));
    let gs: Vec<_> = r["games"].as_array().into_iter().flatten().map(game_of).collect();
    let mut prep = Vec::new();
    for p in r["prep"].as_array().into_iter().flatten() {
        let gi = p[0].as_u64().unwrap_or(0) as usize;
        let mut o = ins::Options::from_json(&p[1]);
        let mut rep = None;
        let res = ins::install(&gs[gi], &mut o, &mut |_, _, _| Ok(()), &mut |_, _| {}, &mut |_| {}, &mut rep);
        prep.push(match res {
            Ok(()) => json!("ok"),
            Err(e) => json!(e.cls),
        });
    }
    for at in r["attrs"].as_array().into_iter().flatten() {
        let p = Path::new(&root).join(at[0].as_str().unwrap_or(""));
        dlss5_core::testkit::set_attrs(&p, at[1].as_bool().unwrap_or(false), at[2].as_bool().unwrap_or(false));
    }
    let mut lines: Vec<String> = Vec::new();
    let res = {
        let mut log = |x: &str| lines.push(x.to_string());
        ins::update_all(&gs, &mut log)
    };
    let mut msgs: Vec<Value> = res
        .msgs
        .iter()
        .map(|(t, lv)| if lv == "scan" { json!(["scan", s(t)]) } else { json!(["log", [s(t), s(lv)]]) })
        .collect();
    msgs.push(json!(["updated_all", [res.done.len(), strs(&res.done), 0, s(&res.stopped)]]));
    let files = tree_blanked(Path::new(&root));
    ins::set_gpupref(None);
    match old_lad {
        Some(v) => std::env::set_var("LOCALAPPDATA", v),
        None => std::env::remove_var("LOCALAPPDATA"),
    }
    leave(json!({"prep": prep, "msgs": msgs, "log": strs(&lines), "files": files}), &root)
}
