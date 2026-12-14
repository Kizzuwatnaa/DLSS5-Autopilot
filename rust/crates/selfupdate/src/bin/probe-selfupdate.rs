//! probe-selfupdate: core/selfupdate.py's questions, answered by the port.
#![allow(clippy::result_large_err)]

use std::path::{Path, PathBuf};
use std::time::{Duration, SystemTime};

use dlss5_core::probe::serve;
use dlss5_core::py::err::PyErr;
use dlss5_core::testkit::set_attrs;
use dlss5_net::testkit::{answer, fake_net, setup};
use dlss5_selfupdate as su;
use regex::Regex;
use serde_json::{json, Value};

fn s(p: &Path) -> String {
    p.to_string_lossy().into_owned()
}

/// A folder's mtime set back by `age` seconds (FILE_FLAG_BACKUP_SEMANTICS).
#[cfg(windows)]
fn age_dir(p: &Path, age: f64) {
    use std::os::windows::fs::OpenOptionsExt;
    if let Ok(f) = std::fs::OpenOptions::new().write(true).custom_flags(0x0200_0000).open(p) {
        let _ = f.set_modified(SystemTime::now() - Duration::from_secs_f64(age.max(0.0)));
    }
}

#[cfg(not(windows))]
fn age_dir(_p: &Path, _age: f64) {}

fn sorted(mut v: Vec<(String, String)>) -> Value {
    v.sort();
    json!(v)
}

const BUILTIN: [&str; 6] = ["TypeError", "AttributeError", "KeyError", "ValueError", "IndexError", "OverflowError"];

fn main() {
    let random = Regex::new(r"dlss5-autopilot-update-[a-z0-9_]{8}").unwrap();
    serve(|op, req| {
        let dir = setup(req);
        if let Some(items) = req["setup"].as_array() {
            for it in items {
                let p = dir.join(it["path"].as_str().unwrap_or(""));
                if it["ro"].as_bool() == Some(true) {
                    set_attrs(&p, true, false);
                }
            }
            for it in items {
                if let Some(a) = it["dage"].as_f64() {
                    age_dir(&dir.join(it["path"].as_str().unwrap_or("")), a);
                }
            }
        }
        let (net, fake) = fake_net(req, &dir);
        dlss5_prefs::set_file(dir.join("settings.json"));
        dlss5_prefs::reset_good();
        dlss5_core::py::tempfile::set_tempdir(req["tmp"].as_str().map(String::from));
        su::set_running_exe(Some(req["exe"].as_str().map(PathBuf::from)));
        let a = |k: &str| req[k].as_str().unwrap_or("").to_string();
        let r: Result<Value, PyErr> = match op {
            "is_win64_pe" => Ok(json!(su::is_win64_pe(&dir.join(a("path"))))),
            "expected_hash" => Ok(json!(su::expected_hash(&a("sums"), &a("name")))),
            "swap_script" => su::swap_script(&a("current"), &a("new_exe")).map(|v| json!(v)),
            "old_build" => su::old_build(&a("current")).map(|v| json!(v)),
            "clean_env" | "environ" => {
                if let Some(c) = req["chdir"].as_str() {
                    // what os.chdir (and cmd.exe, for a parent) leaves in the
                    // process block: a hidden "=D:" entry for that drive
                    #[cfg(windows)]
                    {
                        let k: Vec<u16> = format!("={}", &c[..2]).encode_utf16().chain(Some(0)).collect();
                        let v: Vec<u16> = c.encode_utf16().chain(Some(0)).collect();
                        unsafe { windows_sys::Win32::System::Environment::SetEnvironmentVariableW(k.as_ptr(), v.as_ptr()) };
                    }
                }
                if let Some(m) = req["setenv"].as_object() {
                    for (k, v) in m {
                        std::env::set_var(k, v.as_str().unwrap_or(""));
                    }
                }
                let v = if op == "environ" { dlss5_core::py::subprocess::environ() } else { su::clean_env() };
                if let Some(m) = req["setenv"].as_object() {
                    for k in m.keys() {
                        std::env::remove_var(k);
                    }
                }
                Ok(sorted(v))
            }
            "gettempdir_default" => Ok(json!(dlss5_core::py::tempfile::default_tempdir())),
            "mkdtemp" => dlss5_core::py::tempfile::mkdtemp(&a("prefix")).map(|p| json!(s(&p))),
            "rmtree" => dlss5_core::py::fs::rmtree(&dir.join(a("path")), req["ignore"].as_bool().unwrap_or(false)).map(|_| Value::Null),
            "prune" => {
                su::prune_old_staging(req["max_age"].as_f64().unwrap_or(86400.0));
                Ok(Value::Null)
            }
            "fetch" => su::fetch(&net, None).map(|p| json!(s(&p))),
            "fetch_rs" => su::fetch_rs(&net, None).map(|p| json!(s(&p))),
            "settle" => su::settle(&a("version")).map(|v| json!(v)),
            "prepare_restart" => su::prepare_restart(&a("new_exe")).map(|r| {
                json!({"args": r.args, "creationflags": r.creationflags, "cwd": r.cwd,
                       "close_fds": true, "env": sorted(r.env)})
            }),
            _ => return None,
        };
        let mut v = answer(&net, &fake, &dir, r);
        if let Some(c) = v["err"].as_str() {
            if BUILTIN.contains(&c) {
                v["msg"] = Value::Null;
            }
        }
        let text = random.replace_all(&v.to_string(), "dlss5-autopilot-update-RANDOM").into_owned();
        Some(serde_json::from_str(&text).unwrap())
    });
}
