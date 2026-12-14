//! probe-app: dlss5_autopilot.py's command line run by argv. Every machine
//! call is recorded; "stub" answers them from the request, "real" sends the
//! read-only ones to the ported crates (LOCALAPPDATA in the request's
//! scratch folder) and still stubs every writer. The twin of
//! _tools/rustdiff/app.py.

#![allow(clippy::result_large_err)]

use std::cell::RefCell;

use dlss5_app::{AppCore, Installed, Out, Real, Support};
use dlss5_core::probe::{ok, serve};
use dlss5_core::py::err::{PyErr, PyResult};
use dlss5_core::py::json::{from_serde, py_str, J};
use dlss5_core::py::{self as py};
use dlss5_games::{Game, Name};
use dlss5_installbase::Options;
use serde_json::{json, Value};

struct Rec {
    real: bool,
    answers: RefCell<serde_json::Map<String, Value>>,
    calls: RefCell<Vec<Value>>,
}

fn fg(g: &Game) -> Value {
    json!(format!("G:{}", g.name.py_str()))
}

fn fopt(o: &Options) -> Value {
    json!([o.path, o.native_dlss, o.dxvk, o.vr, o.opti_build, o.upscaler, o.remix_swap, o.gpu_pref, o.own_fg, o.feed_helper,
           o.vr_headset, o.fps_cap, o.highlight_protect, o.highlight_strength, o.highlight_threshold, fj(&o.own_files)])
}

fn fj(v: &J) -> Value {
    dlss5_core::py::json::to_serde(v)
}

fn mk_game(v: &Value) -> Game {
    let s = |k: &str| v[k].as_str().unwrap_or("").to_string();
    let folder = py::norm(&s("folder")).to_string_lossy().into_owned();
    let mut g = Game::new(Name::s(&s("name")), &folder, "Manual");
    if !s("exe").is_empty() {
        g.exe = Some(py::norm(&s("exe")).to_string_lossy().into_owned());
    }
    for k in ["bitness", "api", "api_why"] {
        if let Some(x) = v.get(k) {
            let j = from_serde(x);
            match k {
                "bitness" => g.bitness = j,
                "api" => g.api = j,
                _ => g.api_why = j,
            }
        }
    }
    g
}

fn strs(v: &Value) -> Vec<String> {
    v.as_array().map(|l| l.iter().map(|x| x.as_str().unwrap_or("").to_string()).collect()).unwrap_or_default()
}

fn ostr(v: &Value) -> Option<String> {
    v.as_str().map(String::from)
}

impl Rec {
    fn rec(&self, name: &str, args: Vec<Value>) {
        let mut v = vec![json!("call"), json!(name)];
        v.extend(args);
        self.calls.borrow_mut().push(Value::Array(v));
    }
    /// front first, the last one sticky; {"raise": cls} raises
    fn ans(&self, key: &str) -> PyResult<Value> {
        let a = {
            let mut m = self.answers.borrow_mut();
            match m.get_mut(key).and_then(|q| q.as_array_mut()) {
                Some(q) if !q.is_empty() => Some(if q.len() > 1 { q.remove(0) } else { q[0].clone() }),
                _ => None,
            }
        };
        let Some(a) = a else {
            self.calls.borrow_mut().push(json!(["no_answer", key]));
            return Ok(Value::Null);
        };
        if let Some(c) = a.get("raise").and_then(|x| x.as_str()) {
            return Err(PyErr::new(c, a["msg"].as_str().unwrap_or("")));
        }
        Ok(a)
    }
    /// record; then the real crate (read-only calls in real mode) or the script
    fn go<T>(&self, name: &str, args: Vec<Value>, real: impl FnOnce() -> PyResult<T>,
             stub: impl FnOnce(Value) -> PyResult<T>) -> PyResult<T> {
        self.rec(name, args);
        if self.real {
            real()
        } else {
            stub(self.ans(name)?)
        }
    }
    /// a writer: always the script
    fn stub<T>(&self, name: &str, args: Vec<Value>, f: impl FnOnce(Value) -> PyResult<T>) -> PyResult<T> {
        self.rec(name, args);
        f(self.ans(name)?)
    }
}

fn pair(a: &Value) -> PyResult<(Value, Value)> {
    match a.as_array() {
        Some(l) if l.len() == 2 => Ok((l[0].clone(), l[1].clone())),
        _ => Err(PyErr::new(if a.is_array() { "ValueError" } else { "TypeError" }, "unpack")),
    }
}

impl AppCore for Rec {
    fn games_manual(&self, target: &str) -> PyResult<Game> {
        self.go("games.manual", vec![json!(target)], || Real.games_manual(target), |a| Ok(mk_game(&a)))
    }
    fn wants_dxvk(&self, g: &Game) -> PyResult<Option<String>> {
        self.go("installer.wants_dxvk", vec![fg(g)], || Real.wants_dxvk(g), |a| Ok(ostr(&a)))
    }
    fn gpu_detect(&self) -> PyResult<(Option<String>, Option<i64>)> {
        self.go("gpu.detect", vec![], || Real.gpu_detect(), |a| {
            let (c, s) = pair(&a)?;
            Ok((ostr(&c), s.as_i64()))
        })
    }
    fn driver_version(&self) -> PyResult<Option<String>> {
        self.go("gpu.driver_version", vec![], || Real.driver_version(), |a| Ok(ostr(&a)))
    }
    fn community_cached(&self) -> PyResult<J> {
        self.go("community.cached", vec![], || Real.community_cached(), |a| Ok(from_serde(&a)))
    }
    fn dlss_detect(&self, g: &Game, sm: Option<i64>, driver: Option<&str>, shared: &J) -> PyResult<Support> {
        let bits = if g.bitness.truthy() { fj(&g.bitness) } else { json!(0) };
        let args = vec![json!(g.install_dir()), json!(g.folder), fj(&g.api), bits, json!(sm), json!(driver),
                        json!(g.exe.clone().unwrap_or_else(|| "None".into()))];
        self.go("dlss.detect", args, || Real.dlss_detect(g, sm, driver, shared), |a| {
            Ok(Support {
                recommended: a["recommended"].as_str().unwrap_or("").into(),
                options: strs(&a["options"]),
                native_dlss: a["native_dlss"].as_bool().unwrap_or(false),
                upscaler: a["upscaler"].as_str().unwrap_or("").into(),
                reason: a["reason"].as_str().unwrap_or("").into(),
                evidence: strs(&a["evidence"]),
                upscaler_evidence: strs(&a["upscaler_evidence"]),
            })
        })
    }
    fn reliability(&self, g: &Game, route: &str) -> PyResult<(String, String)> {
        self.go("installer.reliability", vec![fg(g), json!(route)], || Real.reliability(g, route), |a| {
            let (l, w) = pair(&a)?;
            Ok((l.as_str().unwrap_or("").into(), w.as_str().unwrap_or("").into()))
        })
    }
    fn other_vendor(&self) -> PyResult<Option<String>> {
        self.go("gpu.other_vendor", vec![], || Real.other_vendor(), |a| Ok(ostr(&a)))
    }
    fn check_supported(&self, g: &Game) -> PyResult<(bool, String)> {
        self.go("installer.check_supported", vec![fg(g)], || Real.check_supported(g), |a| {
            let (o, w) = pair(&a)?;
            Ok((from_serde(&o).truthy(), py_str(&from_serde(&w))))
        })
    }
    fn no_dlss_here(&self) -> PyResult<Option<String>> {
        self.go("gpu.no_dlss_here", vec![], || Real.no_dlss_here(), |a| Ok(ostr(&a)))
    }
    fn own_fg_refusal(&self, root: &str, opt: &Options) -> PyResult<String> {
        self.go("installer._own_fg_refusal", vec![json!(root), json!(opt.path), json!(opt.own_fg)],
                || Real.own_fg_refusal(root, opt), |a| Ok(a.as_str().unwrap_or("").into()))
    }
    fn launcher_warning(&self, g: &Game) -> PyResult<String> {
        self.go("installer.launcher_warning", vec![fg(g)], || Real.launcher_warning(g),
                |a| Ok(a.as_str().unwrap_or("").into()))
    }
    fn find_renodx(&self) -> PyResult<Option<String>> {
        self.go("prefs.find_renodx", vec![], || Real.find_renodx(), |a| Ok(ostr(&a)))
    }
    fn plan(&self, g: &Game, opt: &Options) -> PyResult<Vec<String>> {
        self.go("installer.plan", vec![fg(g), fopt(opt)], || Real.plan(g, opt), |a| Ok(strs(&a)))
    }
    fn mfg_warnings(&self, g: &Game, opt: &Options, root: &str) -> PyResult<Vec<String>> {
        self.go("installer._mfg_warnings", vec![fg(g), fopt(opt), json!(root)], || Real.mfg_warnings(g, opt, root),
                |a| Ok(strs(&a)))
    }
    fn gpu_pref_line(&self, root: &str, g: &Game, opt: &Options) -> PyResult<String> {
        self.go("installer._gpu_pref_line", vec![json!(root), fg(g), fopt(opt)], || Real.gpu_pref_line(root, g, opt),
                |a| Ok(a.as_str().unwrap_or("").into()))
    }
    fn overlay_key_name(&self, default: &str) -> PyResult<String> {
        self.go("reshade_ini.overlay_key_name", vec![json!(default)], || Real.overlay_key_name(default),
                |a| Ok(a.as_str().unwrap_or("").into()))
    }
    fn ownfg_stored(&self, key: &str) -> PyResult<bool> {
        self.go("ownfg.stored", vec![json!(key)], || Real.ownfg_stored(key), |a| Ok(from_serde(&a).truthy()))
    }
    fn ownfg_identify(&self, path: &str) -> PyResult<(String, Vec<(String, String)>)> {
        self.go("ownfg.identify", vec![json!(path)], || Real.ownfg_identify(path), |a| {
            let (k, f) = pair(&a)?;
            let files = f.as_array().cloned().unwrap_or_default().iter()
                .map(|x| (x[0].as_str().unwrap_or("").to_string(), x[1].as_str().unwrap_or("").to_string()))
                .collect();
            Ok((k.as_str().unwrap_or("").into(), files))
        })
    }
    fn ownfg_store(&self, key: &str, files: &[(String, String)]) -> PyResult<()> {
        let fl: Vec<Value> = files.iter().map(|(a, b)| json!([a, b])).collect();
        self.stub("ownfg.store", vec![json!(key), Value::Array(fl)], |_| Ok(()))
    }
    fn vulkan_games_or_none(&self) -> PyResult<J> {
        self.go("prefs.vulkan_games_or_none", vec![], || Real.vulkan_games_or_none(), |a| Ok(from_serde(&a)))
    }
    fn vulkan_cleanup_machine(&self, vulkan_games: &J) -> PyResult<bool> {
        self.stub("vulkan.cleanup_machine", vec![fj(vulkan_games)], |a| Ok(from_serde(&a).truthy()))
    }
    fn uninstall(&self, g: &Game, log: &mut dyn FnMut(&str)) -> PyResult<()> {
        self.stub("installer.uninstall", vec![fg(g)], |a| {
            for t in strs(&a["log"]) {
                log(&t);
            }
            Ok(())
        })
    }
    fn install(&self, g: &Game, opt: &mut Options, log: &mut dyn FnMut(&str), prog: &mut dyn FnMut(i64, &str))
               -> PyResult<Installed> {
        self.stub("installer.install", vec![fg(g), fopt(opt)], |a| {
            for p in a["prog"].as_array().cloned().unwrap_or_default() {
                prog(p[0].as_i64().unwrap_or(0), p[1].as_str().unwrap_or(""));
            }
            for t in strs(&a["log"]) {
                log(&t);
            }
            Ok(Installed {
                written: a["written"].as_u64().unwrap_or(0) as usize,
                warnings: strs(&a["warnings"]),
                notes: strs(&a["notes"]),
            })
        })
    }
    fn video_default_dir(&self) -> PyResult<String> {
        self.stub("video.default_dir", vec![], |a| Ok(py::norm(a.as_str().unwrap_or("")).to_string_lossy().into_owned()))
    }
    fn video_prepare(&self, folder: &str, log: &mut dyn FnMut(&str), prog: &mut dyn FnMut(i64, &str))
                     -> PyResult<Game> {
        self.stub("video.prepare", vec![json!(folder)], |a| {
            for p in a["prog"].as_array().cloned().unwrap_or_default() {
                prog(p[0].as_i64().unwrap_or(0), p[1].as_str().unwrap_or(""));
            }
            for t in strs(&a["log"]) {
                log(&t);
            }
            Ok(mk_game(&a["g"]))
        })
    }
    fn mirror_default_dir(&self) -> PyResult<String> {
        self.stub("mirror.default_dir", vec![], |a| Ok(py::norm(a.as_str().unwrap_or("")).to_string_lossy().into_owned()))
    }
    fn mirror_targets(&self) -> PyResult<Vec<String>> {
        self.stub("mirror.targets", vec![], |a| Ok(strs(&a)))
    }
    fn mirror_prepare(&self, folder: &str, log: &mut dyn FnMut(&str)) -> PyResult<Game> {
        self.stub("mirror.prepare", vec![json!(folder)], |a| {
            for t in strs(&a["log"]) {
                log(&t);
            }
            Ok(mk_game(&a["g"]))
        })
    }
    fn mirror_ready(&self, folder: &str) -> PyResult<bool> {
        self.stub("mirror.ready", vec![json!(folder)], |a| Ok(a.as_bool().unwrap_or(false)))
    }
    fn mirror_start(&self, folder: &str, target: &str) -> PyResult<()> {
        self.stub("mirror.start", vec![json!(folder), json!(target)], |_| Ok(()))
    }
    fn options_from_manifest(&self, root: &str) -> PyResult<Option<Options>> {
        self.go("installer.options_from_manifest", vec![json!(root)], || Real.options_from_manifest(root), |a| {
            if a.is_null() {
                return Ok(None);
            }
            let d = Options::default();
            Ok(Some(Options {
                vr_headset: a["vr_headset"].as_bool().unwrap_or(d.vr_headset),
                fps_cap: a["fps_cap"].as_i64().unwrap_or(d.fps_cap),
                highlight_protect: a["highlight_protect"].as_bool().unwrap_or(d.highlight_protect),
                highlight_strength: a["highlight_strength"].as_i64().unwrap_or(d.highlight_strength),
                highlight_threshold: a["highlight_threshold"].as_i64().unwrap_or(d.highlight_threshold),
                ..d
            }))
        })
    }
    fn preview_blockers(&self, g: &Game, opt: &Options) -> PyResult<Vec<String>> {
        self.go("installer.preview", vec![fg(g), fopt(opt)], || Real.preview_blockers(g, opt), |a| Ok(strs(&a)))
    }
    fn clip_record(&self, target: &str, seconds: f64, log: &mut dyn FnMut(&str)) -> PyResult<String> {
        let s = dlss5_core::py::repr::float_repr(seconds);
        self.stub("clip.record", vec![json!(target), json!(s)], |a| {
            for t in strs(&a["log"]) {
                log(&t);
            }
            Ok(a["out"].as_str().unwrap_or("").to_string())
        })
    }
    fn own_file_problem(&self, kind: &str, path: &str, g: &Game, opt: &Options) -> PyResult<String> {
        self.go("installer.own_file_problem", vec![json!(kind), json!(path), fg(g), fopt(opt)],
                || Real.own_file_problem(kind, path, g, opt), |a| Ok(a.as_str().unwrap_or("").into()))
    }
    fn self_check_rows(&self) -> PyResult<Vec<(String, String, bool)>> {
        self.stub("app.self_check_rows", vec![], |a| {
            Ok(a.as_array().cloned().unwrap_or_default().iter()
                .map(|r| (r[0].as_str().unwrap_or("").to_string(), r[1].as_str().unwrap_or("").to_string(),
                          r[2].as_bool().unwrap_or(false)))
                .collect())
        })
    }
}

struct Cap<'a> {
    out: String,
    err: String,
    calls: &'a RefCell<Vec<Value>>,
}

impl Out for Cap<'_> {
    fn console(&mut self) {
        self.calls.borrow_mut().push(json!(["console"]));
    }
    fn out(&mut self, s: &str) {
        self.out.push_str(s);
    }
    fn err(&mut self, s: &str) {
        self.err.push_str(s);
    }
}

fn run(req: &Value) -> Value {
    if let Some(lad) = req["lad"].as_str() {
        std::env::set_var("LOCALAPPDATA", lad);
    }
    let rec = Rec {
        real: req["mode"].as_str() == Some("real"),
        answers: RefCell::new(req["answers"].as_object().cloned().unwrap_or_default()),
        calls: RefCell::new(vec![]),
    };
    let argv = strs(&req["argv"]);
    let mut cap = Cap { out: String::new(), err: String::new(), calls: &rec.calls };
    let mut start = || {
        rec.rec("app.run", vec![]);
        let a = rec.ans("app.run")?;
        Ok(if from_serde(&a).truthy() { a.as_i64().unwrap_or(0) as i32 } else { 0 })
    };
    let r = dlss5_app::main(&argv, &rec, &mut cap, &mut start);
    let (code, raised) = match r {
        Ok(c) => (json!(c), Value::Null),
        Err(e) => (Value::Null, json!(e.cls)),
    };
    let (out, err) = (cap.out, cap.err);
    json!({"out": out, "err": err, "code": code, "raised": raised, "calls": rec.calls.into_inner()})
}

fn main() {
    serve(|op, req| {
        Some(match op {
            "run" => ok(run(req)),
            _ => return None,
        })
    });
}
