//! What the probes share with _tools/rustdiff/net.py and sources.py: the
//! per-request scratch folder (wiped and rebuilt from the request, so the
//! Python run and the Rust run start from the same disk), the listing of
//! what an operation left behind, and the answer shape.

use std::fs;
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::time::{Duration, SystemTime};

use serde_json::{json, Value};

use crate::fetch::{Fake, Fetcher, Request, Response};
use dlss5_core::py::err::{PyErr, PyResult};
use crate::Net;

impl Fetcher for Arc<Fake> {
    fn urlopen(&self, req: &Request) -> PyResult<Box<dyn Response>> {
        (**self).urlopen(req)
    }
    fn sleep(&self, secs: f64) {
        (**self).sleep(secs)
    }
}

/// Rebuild req["dir"] from req["setup"]: [{"path", "text" | "hex", "age",
/// "dir": true}]. Returns the folder ("" when the request has none).
pub fn setup(req: &Value) -> PathBuf {
    let Some(d) = req["dir"].as_str() else { return PathBuf::new() };
    let dir = PathBuf::from(d);
    let _ = fs::remove_dir_all(&dir);
    let _ = fs::create_dir_all(&dir);
    if let Some(items) = req["setup"].as_array() {
        for it in items {
            let p = dir.join(it["path"].as_str().unwrap_or(""));
            if it["dir"].as_bool() == Some(true) {
                let _ = fs::create_dir_all(&p);
                continue;
            }
            if let Some(parent) = p.parent() {
                let _ = fs::create_dir_all(parent);
            }
            let data = match it["hex"].as_str() {
                Some(h) => dlss5_core::testkit::unhex(h),
                None => it["text"].as_str().unwrap_or("").as_bytes().to_vec(),
            };
            let _ = fs::write(&p, data);
            if let Some(age) = it["age"].as_f64() {
                let t = SystemTime::now() - Duration::from_secs_f64(age.max(0.0));
                if let Ok(f) = fs::OpenOptions::new().write(true).open(&p) {
                    let _ = f.set_modified(t);
                }
            }
            if let Some(a) = it["attrs"].as_u64().filter(|a| *a != 0) {
                dlss5_core::testkit::set_attr_bits(&p, a as u32);
            }
        }
    }
    dir
}

/// Every file under `dir`: [relative path, size, first 16 hex of sha256].
pub fn listing(dir: &Path) -> Value {
    fn walk(root: &Path, d: &Path, out: &mut Vec<(String, u64, String)>) {
        let Ok(rd) = fs::read_dir(d) else { return };
        for e in rd.flatten() {
            let p = e.path();
            let Ok(ft) = e.file_type() else { continue };
            if ft.is_dir() {
                walk(root, &p, out);
            } else if let Ok(b) = fs::read(&p) {
                use sha2::Digest;
                let h: String = sha2::Sha256::digest(&b).iter().take(8).map(|x| format!("{x:02x}")).collect();
                let rel = p.strip_prefix(root).unwrap_or(&p).to_string_lossy().replace('\\', "/");
                out.push((rel, b.len() as u64, h));
            }
        }
    }
    let mut out = Vec::new();
    if dir.as_os_str().is_empty() {
        return json!([]);
    }
    walk(dir, dir, &mut out);
    out.sort();
    json!(out)
}

/// {"err": class, "msg": str(e)} - the text left out for a file-system
/// error (it carries the OS's own words) and cut at ':' for zlib's.
pub fn err_json(e: &PyErr) -> Value {
    let msg = if e.filename.is_some() {
        Value::Null
    } else if e.cls == "error" {
        json!(e.msg.split(':').next().unwrap_or(""))
    } else {
        json!(e.msg)
    };
    json!({"err": e.cls, "msg": msg})
}

/// The answer: the result or the error, plus what the fake network saw,
/// the last fallback line and the files left in the scratch folder.
pub fn answer(net: &Net, fake: &Fake, dir: &Path, r: PyResult<Value>) -> Value {
    let mut v = match r {
        Ok(x) => json!({ "ok": x }),
        Err(e) => err_json(&e),
    };
    v["calls"] = json!(*fake.calls.lock().unwrap());
    v["sleeps"] = json!(*fake.sleeps.lock().unwrap());
    v["fallback"] = json!(net.last_fallback());
    v["files"] = listing(dir);
    v
}

/// A Net on the fake network described by req["net"], its caches in
/// req["dir"]/cache and req["dir"]/api.
pub fn fake_net(req: &Value, dir: &Path) -> (Net, Arc<Fake>) {
    let default = if req["default"].is_null() {
        json!({"exc": {"cls": "URLError", "reason": "no such host in the fixture"}})
    } else {
        req["default"].clone()
    };
    let fake = Arc::new(Fake::new(req["net"].clone(), default));
    let cache = dir.join("cache");
    let api = dir.join("api");
    let net = Net::new(Box::new(fake.clone()), cache, api);
    (net, fake)
}

/// The exception chain a request describes: [top, its cause, ...].
pub fn chain(spec: &Value) -> Option<PyErr> {
    let items = spec.as_array()?;
    let mut cur: Option<PyErr> = None;
    for it in items.iter().rev() {
        let mut e = crate::fetch::exc_from_spec(it);
        if let Some(f) = it["filename"].as_str() {
            e.filename = Some(f.to_string());
        }
        if let Some(c) = cur.take() {
            e.cause = Some(Box::new(c));
        }
        cur = Some(e);
    }
    cur
}
