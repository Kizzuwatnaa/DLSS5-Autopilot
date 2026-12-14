//! Helpers the probe binaries of this port share: hex, file attributes,
//! the listing of everything a question left in its folder, a question's
//! scratch folder built from its file list and read back, its environment,
//! its registry (a Memory list seeded from "reg", or the real HKCU under
//! the scratch key Software\dlss5-rustdiff-test), the side folders of a
//! question that writes, and the marker a lone surrogate is printed as.

use std::fs;
use std::path::Path;

use serde_json::{json, Value};

use crate::py::json::{self as pyjson, is_surrogate_char, J, SURR_BASE};
use crate::winreg::store::{Hive, Memory, WOW64_32, WOW64_64};
use crate::winreg::RegVal;

pub fn hex(b: &[u8]) -> String {
    b.iter().map(|x| format!("{x:02x}")).collect()
}

pub fn unhex(s: &str) -> Vec<u8> {
    (0..s.len() / 2).filter_map(|i| u8::from_str_radix(&s[2 * i..2 * i + 2], 16).ok()).collect()
}

/// SetFileAttributesW with the raw bits.
#[cfg(windows)]
pub fn set_attr_bits(p: &Path, attrs: u32) {
    use std::os::windows::ffi::OsStrExt;
    let w: Vec<u16> = p.as_os_str().encode_wide().chain(Some(0)).collect();
    unsafe { windows_sys::Win32::Storage::FileSystem::SetFileAttributesW(w.as_ptr(), attrs) };
}

#[cfg(not(windows))]
pub fn set_attr_bits(_p: &Path, _attrs: u32) {}

/// Read-only and/or hidden, or FILE_ATTRIBUTE_NORMAL.
pub fn set_attrs(p: &Path, ro: bool, hidden: bool) {
    let mut a = 0;
    if ro {
        a |= 0x1;
    }
    if hidden {
        a |= 0x2;
    }
    if a == 0 {
        a = 0x80;
    }
    set_attr_bits(p, a);
}

fn walk_into(root: &Path, p: &Path, out: &mut Vec<(String, String)>) {
    let Ok(rd) = fs::read_dir(p) else { return };
    for e in rd.flatten() {
        let q = e.path();
        let rel = q.strip_prefix(root).unwrap().to_string_lossy().replace('\\', "/");
        let rel = rel.replace(&format!(".{}.tmp", std::process::id()), ".PID.tmp");
        if q.is_dir() {
            out.push((rel + "/", String::new()));
            walk_into(root, &q, out);
        } else {
            out.push((rel, fs::read(&q).map(|b| hex(&b)).unwrap_or_else(|_| "?".into())));
            set_attrs(&q, false, false);
        }
    }
}

/// Every file and folder under root as (relpath, hex), sorted; the
/// attributes are cleared on the way so the folder can be removed.
pub fn walk(root: &Path) -> Vec<(String, String)> {
    let mut out = Vec::new();
    walk_into(root, root, &mut out);
    out.sort();
    out
}

/// Copy a fixture tree (shutil.copytree with copy2), errors ignored.
pub fn copy_tree(src: &Path, dst: &Path) {
    let _ = fs::create_dir_all(dst);
    let Ok(rd) = fs::read_dir(src) else { return };
    for e in rd.flatten() {
        let p = e.path();
        let d = dst.join(e.file_name());
        if p.is_dir() {
            copy_tree(&p, &d);
        } else {
            let _ = crate::py::fs::copy2(&p.to_string_lossy(), &d.to_string_lossy());
        }
    }
}

pub const SCRATCH: &str = r"Software\dlss5-rustdiff-test";

/// Remove a folder the way the diff's _wipe does: attributes cleared first.
pub fn wipe(d: &Path) {
    if d.exists() {
        let _ = walk(d);
        let _ = fs::remove_dir_all(d);
    }
}

/// Build the question's folder: "files" is [[rel, hex | null (a folder),
/// attrs], ...].
pub fn build(req: &Value) {
    let Some(d) = req["dir"].as_str() else { return };
    let d = Path::new(d);
    wipe(d);
    let _ = fs::create_dir_all(d);
    for f in req["files"].as_array().into_iter().flatten() {
        let rel = f[0].as_str().unwrap_or("");
        let p = d.join(rel);
        match f[1].as_str() {
            Some(h) => {
                if let Some(parent) = p.parent() {
                    let _ = fs::create_dir_all(parent);
                }
                let _ = fs::write(&p, unhex(h));
            }
            None => {
                let _ = fs::create_dir_all(&p);
            }
        }
        if let Some(a) = f[2].as_u64() {
            if a != 0 {
                set_attr_bits(&p, a as u32);
            }
        }
    }
}

/// The folder after the question, then gone.
pub fn after(req: &Value) -> Value {
    let Some(d) = req["dir"].as_str() else { return Value::Null };
    let d = Path::new(d);
    let w = walk(d);
    wipe(d);
    json!(w)
}

/// Set "env" for the question; the returned list puts it back.
pub fn set_env(req: &Value) -> Vec<(String, Option<std::ffi::OsString>)> {
    let mut old = Vec::new();
    if let Some(o) = req["env"].as_object() {
        for (k, v) in o {
            old.push((k.clone(), std::env::var_os(k)));
            match v.as_str() {
                Some(s) => std::env::set_var(k, s),
                None => std::env::remove_var(k),
            }
        }
    }
    old
}

pub fn restore_env(old: Vec<(String, Option<std::ffi::OsString>)>) {
    for (k, v) in old.into_iter().rev() {
        match v {
            Some(s) => std::env::set_var(&k, s),
            None => std::env::remove_var(&k),
        }
    }
}

pub fn store_of(s: &str) -> (Hive, u32) {
    match s {
        "m64" => (Hive::Machine, WOW64_64),
        "m32" => (Hive::Machine, WOW64_32),
        _ => (Hive::User, 0),
    }
}

/// A recorded value: int | str | [str] | {"bytes": [..]} | null; empty
/// bytes are None, as winreg hands them back.
pub fn regval(v: &Value) -> RegVal {
    match RegVal::from_json(v) {
        RegVal::Bytes(b) if b.is_empty() => RegVal::Null,
        x => x,
    }
}

pub fn regval_json(v: &RegVal) -> Value {
    match v {
        RegVal::Sz(s) => json!(s),
        RegVal::Int(n) => json!(n),
        RegVal::Multi(m) => json!(m),
        RegVal::Bytes(b) => json!({ "bytes": b }),
        RegVal::Null => Value::Null,
    }
}

/// The Memory registry "reg" describes: {"entries": [[store, key, name,
/// value]], "keys": [[store, key]], "deny": ["u"|"m"], "fail": [name]}.
pub fn memory(r: &Value) -> Memory {
    let mut m = Memory::default();
    for k in r["keys"].as_array().into_iter().flatten() {
        let (h, v) = store_of(k[0].as_str().unwrap_or(""));
        m.put_key(h, k[1].as_str().unwrap_or(""), v);
    }
    for e in r["entries"].as_array().into_iter().flatten() {
        let (h, v) = store_of(e[0].as_str().unwrap_or(""));
        m.put(h, e[1].as_str().unwrap_or(""), v, e[2].as_str().unwrap_or(""), regval(&e[3]));
    }
    for d in r["deny"].as_array().into_iter().flatten() {
        m.deny.push(if d.as_str() == Some("m") { Hive::Machine } else { Hive::User });
    }
    m.fail = r["fail"].as_array().into_iter().flatten().filter_map(|x| x.as_str().map(String::from)).collect();
    m
}

pub fn dump(m: &Memory) -> Value {
    json!(m
        .keys
        .iter()
        .map(|(s, k, vals)| json!([s, k, vals.iter().map(|(n, v)| json!([n, regval_json(v)])).collect::<Vec<_>>()]))
        .collect::<Vec<_>>())
}

/// The real HKCU scratch key: reset, seeded with "entries" ([name, int]),
/// read back and deleted.
#[cfg(windows)]
pub mod real {
    use super::*;
    use crate::winreg as reg;
    use windows_sys::Win32::System::Registry::{RegDeleteTreeW, RegSetValueExW, KEY_ALL_ACCESS, KEY_READ, REG_DWORD, REG_SZ};

    pub fn drop_key() {
        let w = reg::wide(SCRATCH);
        // with a subkey named, RegDeleteTreeW removes that key as well
        unsafe { RegDeleteTreeW(reg::HKEY_CURRENT_USER, w.as_ptr()) };
    }

    pub fn seed(key: &str, entries: &Value) {
        drop_key();
        let Some(list) = entries.as_array() else { return };
        let Ok(k) = reg::create(reg::HKEY_CURRENT_USER, key, KEY_ALL_ACCESS) else { return };
        for e in list {
            let name = reg::wide(e[0].as_str().unwrap_or(""));
            match &e[1] {
                Value::String(s) => {
                    let v = reg::wide(s);
                    unsafe { RegSetValueExW(k.0, name.as_ptr(), 0, REG_SZ, v.as_ptr().cast(), (v.len() * 2) as u32) };
                }
                x => {
                    let d = (x.as_u64().unwrap_or(0) as u32).to_le_bytes();
                    unsafe { RegSetValueExW(k.0, name.as_ptr(), 0, REG_DWORD, d.as_ptr(), 4) };
                }
            }
        }
    }

    pub fn read_and_drop(key: &str) -> Value {
        let out = match reg::open(reg::HKEY_CURRENT_USER, key, KEY_READ) {
            Ok(k) => reg::enum_values(&k).iter().map(|(n, v)| json!([n, regval_json(v)])).collect::<Vec<_>>(),
            Err(_) => Vec::new(),
        };
        drop_key();
        json!(out)
    }
}

/// A lone surrogate has no place in a Rust string or in serde's JSON; both
/// sides print it as <U+DCxx>.
pub fn mark(s: &str) -> String {
    if !s.chars().any(is_surrogate_char) {
        return s.to_string();
    }
    s.chars()
        .map(|c| if is_surrogate_char(c) { format!("<U+{:04X}>", c as u32 - SURR_BASE + 0xD800) } else { c.to_string() })
        .collect()
}

/// A Python value as the answer's JSON.
pub fn j_value(v: &J) -> Value {
    match v {
        J::Str(s) => Value::String(mark(s)),
        J::List(l) => Value::Array(l.iter().map(j_value).collect()),
        J::Dict(d) => {
            let mut m = serde_json::Map::new();
            for (k, x) in &d.0 {
                m.insert(mark(&pyjson::py_str(k)), j_value(x));
            }
            Value::Object(m)
        }
        other => pyjson::to_serde(other),
    }
}

fn esc(root: &str) -> String {
    root.replace('\\', "\\\\")
}

/// A question that writes runs in its own side of the scratch folder:
/// <dir>\rs here (<dir>\py for the Python). "{side}" in the request is that
/// folder; "files" ([rel, hex]; a rel ending in / is a folder) and "attrs"
/// ([rel, ro, hidden]) are laid out there first. Returns the request with
/// "{side}" filled in, and the side folder.
pub fn side_setup(req: &Value) -> Option<(Value, String)> {
    let dir = req["dir"].as_str()?;
    let root = crate::py::path::pjoin(dir, "rs");
    let _ = std::fs::remove_dir_all(&root);
    let _ = std::fs::create_dir_all(&root);
    let text = req.to_string().replace("{side}", &esc(&root));
    let req: Value = serde_json::from_str(&text).ok()?;
    for f in req["files"].as_array().into_iter().flatten() {
        let rel = f[0].as_str().unwrap_or("");
        let p = crate::py::path::pjoin(&root, rel);
        if rel.ends_with('/') {
            let _ = std::fs::create_dir_all(&p);
            continue;
        }
        let _ = std::fs::create_dir_all(crate::py::path::parent(&p));
        let data = f[1].as_str().unwrap_or("");
        let bytes = match data.strip_prefix("TEXT:") {
            Some(t) => t.as_bytes().to_vec(),
            None => unhex(data),
        };
        let _ = std::fs::write(&p, bytes);
    }
    for a in req["attrs"].as_array().into_iter().flatten() {
        let p = crate::py::path::pjoin(&root, a[0].as_str().unwrap_or(""));
        set_attrs(std::path::Path::new(&p), a[1].as_bool().unwrap_or(false), a[2].as_bool().unwrap_or(false));
    }
    Some((req, root))
}

/// The answer with the side folder spelled "{side}", plus every file left.
pub fn side_out(ans: Value, root: &str) -> Value {
    let listing: Vec<Value> = walk(std::path::Path::new(root))
        .into_iter()
        .map(|(a, b)| json!([a, b]))
        .collect();
    let v = json!({ "a": ans, "files": listing });
    let hex = |x: &str| hex(x.as_bytes());
    let text = v.to_string().replace(&hex(root), &hex("{side}"));
    // a path inside an error's text is repr()'d: its backslashes doubled
    let text = text.replace(&esc(&esc(root)), "{side}").replace(&esc(root), "{side}");
    let _ = std::fs::remove_dir_all(root);
    serde_json::from_str(&text).unwrap_or(Value::Null)
}
