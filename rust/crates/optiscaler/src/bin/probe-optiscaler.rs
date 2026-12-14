//! probe-optiscaler: core/optiscaler.py's questions, answered by the port.
//!
//! Every question runs in its own scratch folder ("dir", rebuilt from
//! "setup"), on the fake network of dlss5_net::testkit, with a fake machine
//! ("sys": the programs' answers, which(), free space, the 7zr.exe pin).
//! The answer carries what the module logged, the log callback's lines,
//! the programs it ran and every file left behind.
#![allow(clippy::result_large_err)]

use std::cell::RefCell;
use std::path::Path;

use dlss5_core::log;
use dlss5_core::probe::{arg, serve};
use dlss5_core::py::err::{PyErr, PyResult};
use dlss5_core::py::path as pp;
use dlss5_net::testkit::{answer, chain, fake_net, setup};
use dlss5_optiscaler::{self as os, Ctx, RunOut, Sys};
use serde_json::{json, Value};

struct FakeSys {
    spec: Value,
    runs: RefCell<Vec<Value>>,
    n: RefCell<usize>,
}

impl Sys for FakeSys {
    fn run(&self, args: &[String]) -> PyResult<RunOut> {
        self.runs.borrow_mut().push(json!(args));
        let i = *self.n.borrow();
        *self.n.borrow_mut() += 1;
        let list = self.spec["runs"].as_array().cloned().unwrap_or_default();
        let s = if list.is_empty() { json!({}) } else { list[i.min(list.len() - 1)].clone() };
        if let Some(e) = s.get("exc") {
            return Err(chain(&json!([e])).unwrap_or_else(|| PyErr::new("OSError", "")));
        }
        // files the program "unpacked": into -o<dest> or -C <dest>
        let mut dest = None;
        for (j, a) in args.iter().enumerate() {
            if let Some(d) = a.strip_prefix("-o") {
                dest = Some(d.to_string());
            }
            if a == "-C" {
                dest = args.get(j + 1).cloned();
            }
        }
        if let (Some(d), Some(fs_)) = (dest, s["files"].as_array()) {
            for f in fs_ {
                let p = Path::new(&d).join(f[0].as_str().unwrap_or(""));
                match f[1].as_str() {
                    Some(h) => {
                        if let Some(par) = p.parent() {
                            let _ = std::fs::create_dir_all(par);
                        }
                        let _ = std::fs::write(&p, dlss5_core::testkit::unhex(h));
                    }
                    None => {
                        let _ = std::fs::create_dir_all(&p);
                    }
                }
            }
        }
        Ok(RunOut {
            returncode: s["rc"].as_i64().unwrap_or(0),
            stdout: s["out"].as_str().unwrap_or("").into(),
            stderr: s["err"].as_str().unwrap_or("").into(),
        })
    }
    fn which(&self, cmd: &str) -> Option<String> {
        if self.spec["real_which"].as_bool() == Some(true) {
            return os::which(cmd);
        }
        self.spec["which"][cmd].as_str().map(String::from)
    }
    fn disk_free(&self, path: &str) -> PyResult<u64> {
        match &self.spec["free"] {
            Value::Null => Ok(1 << 40),
            Value::String(_) => Err(PyErr::os("FileNotFoundError", Some(2), None, "No such file or directory")
                .from(PyErr::new("OSError", path))),
            v => Ok(v.as_u64().unwrap_or(0)),
        }
    }
    fn seven_zr(&self) -> (Vec<String>, String) {
        match self.spec["seven_zr"].as_array() {
            Some(a) => (
                a[0].as_array().map(|u| u.iter().map(|x| x.as_str().unwrap_or("").to_string()).collect()).unwrap_or_default(),
                a[1].as_str().unwrap_or("").to_string(),
            ),
            None => {
                let (urls, want) = dlss5_net::sources::SEVEN_ZR;
                (urls.iter().map(|s| s.to_string()).collect(), want.to_string())
            }
        }
    }
}

fn strs(v: &Value) -> Vec<String> {
    v.as_array().map(|a| a.iter().map(|x| x.as_str().unwrap_or("").to_string()).collect()).unwrap_or_default()
}

fn kv(v: &Value) -> Vec<(String, String)> {
    v.as_array()
        .map(|a| a.iter().map(|p| (p[0].as_str().unwrap_or("").to_string(), p[1].as_str().unwrap_or("").to_string())).collect())
        .unwrap_or_default()
}

/// A path under the question's folder ("" is the folder itself).
fn at(dir: &Path, rel: &str) -> String {
    let d = pp::pathlib_str(&dir.to_string_lossy());
    if rel.is_empty() {
        d
    } else {
        pp::pjoin(&d, &pp::pathlib_str(rel))
    }
}

fn sorted_skip() -> Vec<&'static str> {
    let mut s = os::SKIP.to_vec();
    s.sort();
    s
}

fn consts() -> Value {
    json!({
        "builds": os::BUILDS,
        "forks": os::FORKS.iter().map(|(k, a, s)| json!([k, a, s])).collect::<Vec<_>>(),
        "want": os::WANT.iter().map(|(k, w)| json!([k, w])).collect::<Vec<_>>(),
        "proxy_names": os::PROXY_NAMES,
        "proxy_help": os::PROXY_HELP,
        "legacy": os::LEGACY_FILES,
        "skip": sorted_skip(),
        "skip_suffixes": os::SKIP_SUFFIXES,
        "presets": os::NR_PRESETS,
        "styles": os::NR_STYLES,
        "passes": os::NR_PASSES,
        "scale": [os::NR_SCALE_MIN, os::NR_SCALE_MAX, os::NR_SCALE_DEFAULT],
        "fg": [os::FG_SECTION, os::FG_VALUES, os::FG_HUD, os::FG_LIBS],
        "inputs": os::INPUT_KEYS.iter().map(|(k, v)| json!([k, v])).collect::<Vec<_>>(),
        "misc": [os::API, os::LIST_API, os::OVERLAY_KEY, os::MAIN_DLL, os::FORWARDER, os::INI, os::BACKUP_SUFFIX,
                 os::DEFAULT_PROXY, os::PACKAGE_WORD, os::NR_SECTION, os::LOG_SECTION, os::HOTFIX_SECTION,
                 os::MFG_SECTION, os::DX12_UPSCALER, os::DRIVER_MIN, os::MFG_SM, os::PRESR_BEFORE_SR.0, os::PRESR_BEFORE_SR.1],
        "log_values": os::LOG_VALUES, "hotfix": os::HOTFIX_VALUES, "mfg": os::MFG_VALUES,
    })
}

fn main() {
    serve(|op, req| {
        let dir = setup(req);
        let (n, fake) = fake_net(req, &dir);
        let old_env = dlss5_core::testkit::set_env(req);
        if let Some(s) = req["settings"].as_str() {
            let p = Path::new(&at(&dir, "settings.json")).to_path_buf();
            let _ = std::fs::write(&p, s);
            dlss5_prefs::set_file(p);
            dlss5_prefs::reset_good();
        }
        let sys = FakeSys { spec: req["sys"].clone(), runs: RefCell::new(Vec::new()), n: RefCell::new(0) };
        let ctx = Ctx { net: &n, sys: &sys };
        let lines: RefCell<Vec<String>> = RefCell::new(Vec::new());
        let backups: RefCell<Vec<String>> = RefCell::new(Vec::new());
        let mut cb = |s: &str| lines.borrow_mut().push(s.to_string());
        let d = at(&dir, arg(req, "game"));
        log::capture(true);
        let r: PyResult<Value> = match op {
            "consts" => Ok(consts()),
            "is_presr" => Ok(json!(os::is_presr(arg(req, "build")))),
            "card_refusal" => Ok(json!(os::card_refusal(arg(req, "build"), &req["sm"]))),
            "is_package_tag" => Ok(json!(os::is_package_tag(&req["tag"]))),
            "skipped" => Ok(json!(os::skipped(arg(req, "name")))),
            "nr_presets" => Ok(json!(os::nr_presets(arg(req, "build"), req["sm"].as_i64())
                .iter()
                .map(|(k, v)| json!([k, v]))
                .collect::<Vec<_>>())),
            "pick_archive" => {
                let skip = strs(&req["skip"]);
                let want = strs(&req["want"]);
                let s: Vec<&str> = skip.iter().map(|x| x.as_str()).collect();
                let w: Vec<&str> = want.iter().map(|x| x.as_str()).collect();
                os::pick_archive(&req["assets"], &s, &w).map(|v| json!(v))
            }
            "resolve" => os::resolve(&n, arg(req, "build")).map(|(t, u)| json!([t, u])),
            "archive_name" => os::archive_name(&n, arg(req, "build")).map(|v| json!(v)),
            "archive_cache_name" => os::archive_cache_name(&req["tag"], &req["url"]).map(|v| json!(v)),
            "is_optiscaler" => Ok(json!(os::is_optiscaler(&at(&dir, arg(req, "path"))))),
            "find_existing" => Ok(json!(os::find_existing(&d, arg(req, "ignore")))),
            "find_legacy" => os::find_legacy(&d).map(|v| json!(v)),
            "suggest_proxy" => {
                os::suggest_proxy(&d, req["avoid"].as_array().map(|a| a.as_slice()).unwrap_or(&[])).map(|v| json!(v))
            }
            "seven_zip" => os::seven_zip(&sys).map(|v| json!(v)),
            "seven_zip_real" => os::seven_zip(&os::RealSys).map(|v| json!(v)),
            "which_real" => Ok(json!(os::which(arg(req, "cmd")))),
            "tar_exe" => Ok(json!(os::tar_exe())),
            "extract_7z" => os::extract_7z(&ctx, &at(&dir, arg(req, "archive")), &at(&dir, arg(req, "dest"))).map(|_| Value::Null),
            "unpacked" => os::unpacked(&ctx, &at(&dir, arg(req, "archive"))).map(|v| json!(v)),
            "top" => os::top(&d).map(|v| json!(v)),
            "install" => {
                let release = req["release"].as_array().map(|a| (a[0].clone(), a[1].clone()));
                let mut bk = |p: &str| -> PyResult<()> {
                    if req["backup_raise"].as_bool() == Some(true) {
                        return Err(PyErr::new("RuntimeError", "backup refused"));
                    }
                    backups.borrow_mut().push(p.to_string());
                    Ok(())
                };
                let backup: Option<os::Backup> = if req["backup"].as_bool() == Some(true) { Some(&mut bk) } else { None };
                os::install(&ctx, &d, req["proxy"].as_str().unwrap_or(os::DEFAULT_PROXY), None, &mut cb, backup, release)
                    .map(|v| json!(v))
            }
            "ini_set" => Ok(json!(os::ini_set(arg(req, "text"), arg(req, "section"), &kv(&req["values"])))),
            "ini_get" => Ok(json!(os::ini_get(arg(req, "text"), arg(req, "section"), arg(req, "key")))),
            "log_values" => Ok(json!(os::log_values(arg(req, "text")))),
            "fmt" => os::fmt(&req["v"]).map(|v| json!(v)),
            "enable_nr" => os::enable_nr(&d, &mut cb, &req["settings_v"]).map(|_| Value::Null),
            "set_overlay_key" => os::set_overlay_key(&d, &req["vk"], &mut cb).map(|_| Value::Null),
            "set_fps_cap" => os::set_fps_cap(&d, req["cap"].as_i64().unwrap_or(0), &mut cb).map(|_| Value::Null),
            "enable_mfg_unlock" => os::enable_mfg_unlock(&d, &mut cb).map(|v| json!(v)),
            "enable_fg" => os::enable_fg(&d, &mut cb).map(|v| json!(v)),
            "set_dx11_bridged_upscaler" => os::set_dx11_bridged_upscaler(&d, &mut cb).map(|_| Value::Null),
            "enable_inputs" => os::enable_inputs(&d, arg(req, "upscaler"), arg(req, "api"), &mut cb).map(|_| Value::Null),
            "describe_nr" => os::describe_nr(&req["settings_v"]).map(|v| json!(v)),
            "requirements_note" => os::requirements_note_with(&req["sm"], req["driver"].as_str()).map(|v| json!(v)),
            _ => {
                log::capture(false);
                dlss5_core::testkit::restore_env(old_env);
                return None;
            }
        };
        let logged = log::capture(false);
        dlss5_core::testkit::restore_env(old_env);
        let mut v = answer(&n, &fake, &dir, r);
        v["log"] = json!(logged.iter().map(|(l, t)| json!([l, t])).collect::<Vec<_>>());
        v["cb"] = json!(*lines.borrow());
        v["runs"] = json!(*sys.runs.borrow());
        v["backups"] = json!(*backups.borrow());
        Some(v)
    });
}
