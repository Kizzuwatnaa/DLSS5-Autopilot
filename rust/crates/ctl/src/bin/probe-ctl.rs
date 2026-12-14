//! probe-ctl: the four window controllers driven by a script, with a
//! recording fake window (FakeView) and recorded stubs for every core call
//! (StubCore) - the twin of _tools/rustdiff/ctl.py. Jobs and timers run
//! when the script says so.

#![allow(clippy::result_large_err)]

use std::collections::VecDeque;
use std::sync::{Arc, Mutex};

use dlss5_core::probe::{err, ok, serve};
use dlss5_core::py::json::{self as pj, from_serde};
use dlss5_core::py::{self as py, repr::float_repr};
use dlss5_ctl::library::{Loaded, BannerAct, Card, CoverEntry, LibraryCore, LibraryView};
use dlss5_ctl::dlss::{DlssCore, DlssView};
use dlss5_ctl::video::{Prog, VideoCore, VideoView};
use dlss5_ctl::watch::{MenuAct, MenuItem, Toast, ToastAct, WatchCore, WatchView};
use dlss5_ctl::*;
use serde_json::{json, Value};

// ------------------------------------------------------------------ formatting

fn fj(v: &J) -> Value {
    match v {
        J::Null => Value::Null,
        J::Bool(b) => json!(b),
        J::Int(i) => i.to_i64().map(|x| json!(x)).unwrap_or_else(|| json!(i.to_string())),
        J::Float(f) => json!(f),
        J::Str(s) => json!(s),
        J::List(l) => Value::Array(l.iter().map(fj).collect()),
        J::Dict(d) => json!({"__d": d.0.iter().map(|(k, x)| json!([fj(k), fj(x)])).collect::<Vec<_>>()}),
    }
}

fn d(pairs: Vec<(&str, Value)>) -> Value {
    json!({"__d": pairs.into_iter().map(|(k, v)| json!([k, v])).collect::<Vec<_>>()})
}

fn fg(g: &G) -> Value {
    json!(format!("G:{}", g.name()))
}

fn fgs(gs: &[G]) -> Value {
    Value::Array(gs.iter().map(fg).collect())
}

fn fstr(s: &str) -> Value {
    json!(s)
}

fn frows(rows: &Rows) -> Value {
    json!({"__d": rows.iter().map(|((a, b), r)| json!([[a, b], fj(r)])).collect::<Vec<_>>()})
}

fn frep(r: &Report) -> Value {
    d(vec![
        ("ran", json!(r.ran)),
        ("verdict", json!(r.verdict)),
        ("route", json!(r.route)),
        ("findings", Value::Array(r.findings.iter().map(|f| json!([f.level, f.title, f.detail])).collect())),
        ("never_ran", json!(r.never_ran)),
    ])
}

fn fcard(c: &Card) -> Value {
    let mut p = vec![
        ("status", fj(&c.status)),
        ("colour", json!(c.colour)),
        ("dot", json!(c.dot)),
        ("dim", json!(c.dim)),
        ("kind", json!(c.kind)),
        ("route", fj(&c.route)),
        ("level", fj(&c.level)),
    ];
    if let Some(a) = c.anticheat {
        p.push(("anticheat", json!(a)));
    }
    d(p)
}

fn fcover(e: &CoverEntry) -> Value {
    let mut p = vec![("accent", fj(&e.accent)), ("kind", json!(e.kind)), ("levels", json!(e.levels))];
    if let Some(x) = &e.dim {
        p.push(("dim", json!(x)));
    }
    d(p)
}

fn ftoast(t: &Toast) -> Value {
    d(vec![
        ("title", json!(t.title)),
        ("text", json!(t.text)),
        ("actions", Value::Array(t.actions.iter().map(|(l, _, p)| json!([l, "fn", p])).collect())),
        ("accent", json!(t.accent)),
        ("glyph", json!(t.glyph)),
        ("timeout", json!(t.timeout)),
    ])
}

fn bstr(b: &[u8]) -> String {
    String::from_utf8_lossy(b).into_owned()
}

// ------------------------------------------------------------------ the shared state

struct State {
    ev: Vec<Value>,
    answers: serde_json::Map<String, Value>,
    prefs: Dict,
    clock: f64,
    mono: f64,
    jobs: VecDeque<Job>,
    timers: Vec<Timer>,
    q: VecDeque<Msg>,
    games: Vec<G>,
    banner: Vec<BannerAct>,
    toast: Vec<ToastAct>,
    menu: Vec<Option<MenuAct>>,
}

type S = Arc<Mutex<State>>;

fn lock(s: &S) -> std::sync::MutexGuard<'_, State> {
    s.lock().unwrap_or_else(|e| e.into_inner())
}

fn rec(s: &S, v: Vec<Value>) {
    lock(s).ev.push(Value::Array(v));
}

fn mk_game(v: &Value) -> G {
    let s = |k: &str| v[k].as_str().unwrap_or("").to_string();
    let folder = py::norm(&s("folder")).to_string_lossy().into_owned();
    let mut g = Game::new(Name::s(&s("name")), &folder, "Manual");
    if v["exe"].as_str().map(|x| !x.is_empty()).unwrap_or(false) {
        g.exe = Some(py::norm(&s("exe")).to_string_lossy().into_owned());
    }
    for k in ["bitness", "api", "api_why", "source", "kind", "exe_warning", "error"] {
        if let Some(x) = v.get(k) {
            set_field(&mut g, k, from_serde(x));
        }
    }
    if v["install_root"].as_str().map(|x| !x.is_empty()).unwrap_or(false) {
        g.install_root = Some(py::norm(&s("install_root")).to_string_lossy().into_owned());
    }
    G::new(g)
}

fn set_field(g: &mut Game, k: &str, x: J) {
    match k {
        "bitness" => g.bitness = x,
        "api" => g.api = x,
        "api_why" => g.api_why = x,
        "source" => g.source = x,
        "kind" => g.kind = x,
        "exe_warning" => g.exe_warning = x,
        "error" => g.error = x,
        "exe" => g.exe = if x.truthy() { Some(py::norm(&pstr(&x)).to_string_lossy().into_owned()) } else { None },
        "install_root" => {
            g.install_root = if x.truthy() { Some(py::norm(&pstr(&x)).to_string_lossy().into_owned()) } else { None }
        }
        _ => {}
    }
}

fn gref(s: &S, a: &Value) -> PyResult<Option<G>> {
    if a.is_null() {
        return Ok(None);
    }
    if let Some(i) = a.get("g").and_then(|x| x.as_u64()) {
        return Ok(Some(lock(s).games[i as usize].clone()));
    }
    if let Some(n) = a.get("new") {
        return Ok(Some(mk_game(n)));
    }
    Err(PyErr::new("TypeError", "bad game ref"))
}

fn grefs(s: &S, a: &Value) -> PyResult<Vec<G>> {
    let mut out = vec![];
    if let Some(l) = a.as_array() {
        for x in l {
            out.extend(gref(s, x)?);
        }
    }
    Ok(out)
}

/// The script's answer for one call: front first, the last one sticky.
fn answer(s: &S, key: &str) -> PyResult<Value> {
    let a = {
        let mut st = lock(s);
        match st.answers.get_mut(key).and_then(|q| q.as_array_mut()) {
            Some(q) if !q.is_empty() => Some(if q.len() > 1 { q.remove(0) } else { q[0].clone() }),
            _ => None,
        }
    };
    let Some(a) = a else {
        rec(s, vec![json!("no_answer"), json!(key)]);
        return Ok(Value::Null);
    };
    if let Some(cls) = a.get("raise").and_then(|x| x.as_str()) {
        return Err(PyErr::new(cls, a["msg"].as_str().unwrap_or("")));
    }
    Ok(a)
}

fn has_answer(s: &S, key: &str) -> bool {
    lock(s).answers.contains_key(key)
}

// ------------------------------------------------------------------ the stub core

struct Stub {
    s: S,
}

impl Stub {
    fn call(&self, name: &str, args: Vec<Value>) -> PyResult<Value> {
        let mut v = vec![json!("core"), json!(name)];
        v.extend(args);
        rec(&self.s, v);
        answer(&self.s, name)
    }
    fn callj(&self, name: &str, args: Vec<Value>) -> PyResult<J> {
        Ok(from_serde(&self.call(name, args)?))
    }
    fn tuple(&self, name: &str, args: Vec<Value>) -> PyResult<J> {
        let a = self.callj(name, args)?;
        match a {
            J::List(_) | J::Str(_) | J::Dict(_) => Ok(J::List(iter_j(&a)?)),
            o => Err(PyErr::new("TypeError", format!("'{}' object is not iterable", o.type_name()))),
        }
    }
    fn prog(&self, a: &Value, on: &mut dyn FnMut(Prog)) {
        if let Some(l) = a.get("prog").and_then(|x| x.as_array()) {
            for p in l {
                on(Prog::P(from_serde(&p[0]), from_serde(&p[1])));
            }
        }
        if let Some(l) = a.get("log").and_then(|x| x.as_array()) {
            for t in l {
                on(Prog::Log(t.as_str().unwrap_or("").into()));
            }
        }
    }
}

impl Core for Stub {
    fn log_exception(&self, msg: &str) {
        rec(&self.s, vec![json!("core"), json!("log.exception"), json!(msg)]);
    }
    fn log_write(&self, text: &str) {
        rec(&self.s, vec![json!("core"), json!("log.write"), json!(text)]);
    }
    fn time(&self) -> f64 {
        lock(&self.s).clock
    }
    fn monotonic(&self) -> f64 {
        lock(&self.s).mono
    }
    fn format_exc(&self, e: &PyErr) -> String {
        format!("Traceback (most recent call last):\n  File \"x\"\n{}: {}\n", e.cls, e.msg)
    }
    fn prefs_get(&self, key: &str) -> Option<J> {
        lock(&self.s).prefs.get_str(key).cloned()
    }
    fn prefs_set(&self, key: &str, v: &J) -> PyResult<()> {
        rec(&self.s, vec![json!("core"), json!("prefs.set_"), json!(key), fj(v)]);
        if has_answer(&self.s, "prefs.set_") {
            answer(&self.s, "prefs.set_")?;
        }
        lock(&self.s).prefs.set(js(key), v.clone());
        Ok(())
    }
    fn gpu_detect(&self) -> PyResult<J> {
        self.tuple("gpu.detect", vec![])
    }
    fn driver_version(&self) -> PyResult<J> {
        self.callj("gpu.driver_version", vec![])
    }
    fn community_cached(&self) -> PyResult<J> {
        self.callj("community.cached", vec![])
    }
    fn dlss_detect(&self, install_dir: &str, folder: &str, api: &J, bits: &J, sm: &J, driver: &J, _shared: &J,
                   exe: &str) -> PyResult<J> {
        self.callj(
            "dlss.detect",
            vec![fstr(install_dir), fstr(folder), fj(api), fj(bits), fj(sm), fj(driver), fstr(exe)],
        )
    }
    fn manifest(&self, install_dir: &str) -> PyResult<J> {
        self.callj("diagnose._manifest", vec![fstr(install_dir)])
    }
}

impl LibraryCore for Stub {
    fn check_supported(&self, g: &G) -> PyResult<J> {
        self.tuple("installer.check_supported", vec![fg(g)])
    }
    fn reliability(&self, g: &G, route: &J) -> PyResult<J> {
        self.tuple("installer.reliability", vec![fg(g), fj(route)])
    }
    fn anticheat_detect(&self, install_dir: &str, folder: &str) -> PyResult<J> {
        self.callj("anticheat.detect", vec![fstr(install_dir), fstr(folder)])
    }
    fn community_fetch(&self) -> PyResult<J> {
        self.callj("community.fetch", vec![])
    }
    fn art_find(&self, g: &G) -> PyResult<J> {
        self.callj("art.find", vec![fg(g)])
    }
    fn art_peek(&self, g: &G) -> PyResult<J> {
        self.callj("art.peek", vec![fg(g)])
    }
    fn art_choose(&self, g: &G, kind: &str, path: &str) -> PyResult<J> {
        self.callj("art.choose", vec![fg(g), fstr(kind), fstr(path)])
    }
    fn art_reset(&self, g: &G) -> PyResult<()> {
        self.call("art.reset", vec![fg(g)]).map(|_| ())
    }
    fn art_retry(&self) -> PyResult<()> {
        self.call("art.retry", vec![]).map(|_| ())
    }
    fn art_forget(&self) -> PyResult<()> {
        self.call("art.forget", vec![]).map(|_| ())
    }
    fn covers_undecided(&self) -> PyResult<J> {
        self.callj("covers.undecided", vec![])
    }
    fn picture(&self, path: &str, w: i64, h: i64) -> PyResult<Option<Vec<u8>>> {
        let a = self.call("imaging.picture", vec![fstr(path), json!(w), json!(h)])?;
        Ok(a.as_str().map(|s| s.as_bytes().to_vec()))
    }
    fn exe_icon(&self, exe: &str, size: i64) -> PyResult<Option<Vec<u8>>> {
        let a = self.call("imaging.exe_icon", vec![fstr(exe), json!(size)])?;
        Ok(a.as_str().map(|s| s.as_bytes().to_vec()))
    }
    fn brightness(&self, buf: &[u8], k: f64) -> Vec<u8> {
        format!("{}*{}", bstr(buf), float_repr(k)).into_bytes()
    }
    fn library_save(&self, games: &[G], rows: &Rows, sm: &J) -> PyResult<()> {
        let rl: Vec<Value> = rows.iter().map(|((a, b), r)| json!([[a, b], fj(r)])).collect();
        self.call("library.save", vec![fgs(games), Value::Array(rl), fj(sm)]).map(|_| ())
    }
    fn library_load(&self, sm: &J) -> PyResult<Option<Loaded>> {
        let a = self.call("library.load", vec![fj(sm)])?;
        if a.is_null() {
            return Ok(None);
        }
        let gs = grefs(&self.s, &a["games"])?;
        let mut rows = Rows::new();
        for r in a["rows"].as_array().cloned().unwrap_or_default() {
            let k = (r[0][0].as_str().unwrap_or("").to_string(), r[0][1].as_str().unwrap_or("").to_string());
            let v = from_serde(&r[1]);
            let v = if matches!(v, J::Bool(false)) { v } else { J::List(iter_j(&v)?) };
            row_set(&mut rows, k, v);
        }
        Ok(Some((gs, rows, grefs(&self.s, &a["changed"])?)))
    }
    fn library_file_exists(&self) -> PyResult<bool> {
        self.callj("library.FILE.is_file", vec![]).map(|x| x.truthy())
    }
    fn video_known(&self) -> PyResult<Option<G>> {
        let a = self.call("video.known", vec![])?;
        gref(&self.s, &a)
    }
    fn games_enrich(&self, g: &G) -> PyResult<()> {
        let a = self.call("games.enrich", vec![fg(g)])?;
        if let Some(o) = a.get("set").and_then(|x| x.as_object()) {
            for (k, x) in o {
                set_field(&mut g.w(), k, from_serde(x));
            }
        }
        Ok(())
    }
    fn quick_scan(&self, known: &[G], progress: &mut dyn FnMut(&str)) -> PyResult<(Vec<G>, Vec<G>)> {
        let a = self.call("games.quick_scan", vec![fgs(known)])?;
        for m in a.get("progress").and_then(|x| x.as_array()).cloned().unwrap_or_default() {
            progress(m.as_str().unwrap_or(""));
        }
        if !a.is_object() {
            return Err(PyErr::new("AttributeError", "get"));
        }
        Ok((grefs(&self.s, &a["gs"])?, grefs(&self.s, &a["fresh"])?))
    }
    fn scan_all(&self, progress: &mut dyn FnMut(&str)) -> PyResult<Vec<G>> {
        let a = self.call("games.scan_all", vec![])?;
        for m in a.get("progress").and_then(|x| x.as_array()).cloned().unwrap_or_default() {
            progress(m.as_str().unwrap_or(""));
        }
        grefs(&self.s, &a["gs"])
    }
    fn games_manual(&self, path: &str) -> PyResult<G> {
        let a = self.call("games.manual", vec![fstr(path)])?;
        gref(&self.s, &a)?.ok_or_else(|| PyErr::new("AttributeError", "exe"))
    }
    fn same_exe_once(&self, gs: Vec<G>) -> PyResult<Vec<G>> {
        let a = self.call("games.same_exe_once", vec![fgs(&gs)])?;
        match a.as_array() {
            None => Ok(gs),
            Some(ix) => Ok(ix.iter().map(|i| gs[i.as_u64().unwrap_or(0) as usize].clone()).collect()),
        }
    }
    fn stale_counts(&self, roots: &[String]) -> PyResult<J> {
        self.callj("components.stale_counts", vec![json!(roots)])
    }
    /// The worker's loop over the stubbed installer calls; the real body
    /// (dlss5_installer::updateall) is diffed in installer's own questions.
    fn update_all(&self, targets: &[G], post: &mut dyn FnMut(Msg)) -> (Vec<G>, String) {
        let (mut done, mut stopped) = (vec![], String::new());
        for g in targets {
            let name = g.name();
            post(Msg::Scan(format!("updating {name}...")));
            let r = (|| -> PyResult<bool> {
                let opt = self.call("installer.options_from_manifest", vec![fstr(&g.install_dir())])?;
                if opt.is_null() {
                    return Ok(false);
                }
                let ac = self.callj("anticheat.detect", vec![fstr(&g.install_dir()), fstr(&g.folder())])?;
                if attr(&ac, "present")?.truthy() {
                    post(Msg::Log(format!("{name}: anti-cheat found - not updated"), "warn".into()));
                    return Ok(false);
                }
                let rep = self.callj("installer.install", vec![fg(g), opt])?;
                done.push(g.clone());
                let warns = match dget(&rep, "warnings") {
                    Some(w) => iter_j(w)?,
                    None => vec![],
                };
                if dlss5_installer::record_lost(&warns) {
                    let last = pstr(warns.last().unwrap());
                    post(Msg::Log(
                        format!(
                            "{name}: {} - update all stopped here, the games after it were not updated",
                            dlss5_installer::cause_of(&last, "str")
                        ),
                        "warn".into(),
                    ));
                    return Ok(true);
                }
                Ok(false)
            })();
            match r {
                Ok(true) => {
                    stopped = name;
                    break;
                }
                Ok(false) => {}
                Err(e) => {
                    self.log_exception(&format!("updating {name}"));
                    post(Msg::Log(format!("{name}: {}", first_line(&e)), "err".into()));
                }
            }
        }
        (done, stopped)
    }
}

fn ureport(a: &Value) -> UReport {
    let a = if a.is_null() { json!({}) } else { a.clone() };
    let l = |k: &str| -> Vec<String> {
        a.get(k).and_then(|x| x.as_array()).map(|x| x.iter().map(|s| s.as_str().unwrap_or("").to_string()).collect()).unwrap_or_default()
    };
    UReport {
        done: l("done"),
        skipped: l("skipped"),
        notes: l("notes"),
        error: a.get("error").and_then(|x| x.as_str()).unwrap_or("").into(),
        refused: a.get("refused").and_then(|x| x.as_str()).unwrap_or("").into(),
    }
}

impl DlssCore for Stub {
    fn du_load_cache(&self) -> PyResult<J> {
        self.callj("du.load_cache", vec![])
    }
    fn du_save_cache(&self, data: &J) -> PyResult<()> {
        self.call("du.save_cache", vec![fj(data)]).map(|_| ())
    }
    fn du_scan(&self, g: &G, fresh: bool) -> PyResult<Vec<Entry>> {
        let a = self.call("du.scan", vec![fg(g), json!(fresh)])?;
        let mut out = vec![];
        for x in a.as_array().cloned().unwrap_or_default() {
            let s = |k: &str| x.get(k).and_then(|v| v.as_str()).unwrap_or("").to_string();
            out.push(Entry {
                path: dlss5_core::py::path::pjoin(&g.folder(), &s("rel")),
                rel: s("rel"),
                family: s("family"),
                version: s("version"),
                state: s("state"),
                original: s("original"),
                label: s("label"),
                backup: if x.get("backup").and_then(|v| v.as_bool()).unwrap_or(false) { Some("b".into()) } else { None },
            });
        }
        Ok(out)
    }
    fn du_anticheat_info(&self, g: &G) -> PyResult<J> {
        self.tuple("du.anticheat_info", vec![fg(g)])
    }
    fn du_running(&self, g: &G, procs: &J) -> PyResult<J> {
        self.callj("du.running", vec![fg(g), fj(procs)])
    }
    fn du_held(&self, g: &G) -> PyResult<J> {
        self.callj("du.held", vec![fg(g)])
    }
    fn du_set_held(&self, g: &G, on: bool) -> PyResult<()> {
        self.call("du.set_held", vec![fg(g), json!(on)]).map(|_| ())
    }
    fn du_newest(&self, refresh: bool) -> PyResult<J> {
        self.callj("du.newest", vec![json!(refresh)])
    }
    fn du_update(&self, g: &G, families: &J, allow: bool, progress: &mut dyn FnMut(i64, i64)) -> PyResult<UReport> {
        let a = self.call("du.update", vec![fg(g), fj(families), json!(allow)])?;
        for p in a.get("prog").and_then(|x| x.as_array()).cloned().unwrap_or_default() {
            progress(p[0].as_i64().unwrap_or(0), p[1].as_i64().unwrap_or(0));
        }
        Ok(ureport(a.get("rep").unwrap_or(&Value::Null)))
    }
    fn du_restore(&self, g: &G) -> PyResult<UReport> {
        Ok(ureport(&self.call("du.restore", vec![fg(g)])?))
    }
    fn watch_procs(&self) -> PyResult<J> {
        self.callj("watch.procs", vec![])
    }
}

impl VideoCore for Stub {
    fn video_default_dir(&self) -> PyResult<String> {
        let a = self.call("video.default_dir", vec![])?;
        Ok(py::norm(a.as_str().unwrap_or("")).to_string_lossy().into_owned())
    }
    fn video_prepare(&self, folder: &str, on: &mut dyn FnMut(Prog)) -> PyResult<G> {
        let a = self.call("video.prepare", vec![fstr(folder)])?;
        self.prog(&a, on);
        gref(&self.s, a.get("g").unwrap_or(&Value::Null))?.ok_or_else(|| PyErr::new("AttributeError", "install_dir"))
    }
    fn video_launch(&self, dir: &str, file: Option<&str>) -> PyResult<()> {
        self.call("video.launch", vec![fstr(dir), json!(file)]).map(|_| ())
    }
    fn video_clipboard_url(&self) -> PyResult<J> {
        self.callj("video.clipboard_url", vec![])
    }
    fn video_play_url(&self, dir: &str, url: &str) -> PyResult<()> {
        self.call("video.play_url", vec![fstr(dir), fstr(url)]).map(|_| ())
    }
    fn video_has_ffmpeg(&self, dir: &str) -> PyResult<J> {
        self.callj("video.has_ffmpeg", vec![fstr(dir)])
    }
    fn video_ensure_ffmpeg(&self, dir: &str, on: &mut dyn FnMut(Prog)) -> PyResult<()> {
        let a = self.call("video.ensure_ffmpeg", vec![fstr(dir)])?;
        self.prog(&a, on);
        Ok(())
    }
    fn video_download(&self, dir: &str, url: &str, full: bool, on: &mut dyn FnMut(Prog)) -> PyResult<J> {
        let a = self.call("video.download", vec![fstr(dir), fstr(url), json!(full)])?;
        self.prog(&a, on);
        Ok(from_serde(a.get("ret").unwrap_or(&Value::Null)))
    }
    fn video_process(&self, dir: &str, file: &str, scale: &J, style: &J, on: &mut dyn FnMut(Prog)) -> PyResult<J> {
        let a = self.call("video.process", vec![fstr(dir), fstr(file), fj(scale), fj(style)])?;
        self.prog(&a, on);
        Ok(from_serde(a.get("ret").unwrap_or(&Value::Null)))
    }
    fn video_toggle_nr(&self) -> PyResult<J> {
        self.callj("video.toggle_nr", vec![])
    }
    fn video_list_cameras(&self, dir: &str) -> PyResult<J> {
        self.callj("video.list_cameras", vec![fstr(dir)])
    }
    fn video_list_screens(&self) -> PyResult<J> {
        self.callj("video.list_screens", vec![])
    }
    fn video_start_capture(&self, kind: &str, dir: &str, target: &str) -> PyResult<()> {
        let n = if kind == "webcam" { "video.start_webcam" } else { "video.start_screen" };
        self.call(n, vec![fstr(dir), fstr(target)]).map(|_| ())
    }
    fn video_feed_frames_since(&self, dir: &str, t0: f64) -> PyResult<J> {
        self.tuple("video.feed_frames_since", vec![fstr(dir), json!(t0)])
    }
    fn video_capture_frames_sent(&self) -> PyResult<J> {
        self.callj("video.capture_frames_sent", vec![])
    }
    fn video_stop_webcam(&self) -> PyResult<()> {
        self.call("video.stop_webcam", vec![]).map(|_| ())
    }
    // DLSS 5 on any window
    fn mirror_default_dir(&self) -> PyResult<String> {
        match self.call("mirror.default_dir", vec![])? {
            Value::String(a) => Ok(py::norm(&a).to_string_lossy().into_owned()),
            _ => Err(PyErr::new("TypeError", "bad folder")),
        }
    }
    fn mirror_running_game(&self) -> PyResult<String> {
        Ok(self.call("mirror.running_game", vec![])?.as_str().unwrap_or("").to_string())
    }
    fn mirror_ready(&self, dir: &str) -> PyResult<bool> {
        Ok(self.callj("mirror.ready", vec![fstr(dir)])?.truthy())
    }
    fn mirror_targets(&self) -> PyResult<Vec<String>> {
        Ok(match self.call("mirror.targets", vec![])? {
            Value::Array(l) => l.iter().map(|x| x.as_str().unwrap_or("").to_string()).collect(),
            _ => vec![],
        })
    }
    fn mirror_prepare(&self, dir: &str, on: &mut dyn FnMut(Prog)) -> PyResult<G> {
        let a = self.call("mirror.prepare", vec![fstr(dir)])?;
        self.prog(&a, on);
        gref(&self.s, a.get("g").unwrap_or(&Value::Null))?.ok_or_else(|| PyErr::new("AttributeError", "install_dir"))
    }
    fn mirror_install(&self, g: &G, on: &mut dyn FnMut(Prog)) -> PyResult<()> {
        let a = self.call("mirror.install", vec![fg(g)])?;
        self.prog(&a, on);
        Ok(())
    }
    fn mirror_start(&self, dir: &str, target: &str) -> PyResult<u32> {
        let a = self.call("mirror.start", vec![fstr(dir), fstr(target)])?;
        Ok(a.get("pid").and_then(|x| x.as_u64()).unwrap_or(0) as u32)
    }
    fn mirror_alive(&self, pid: u32) -> bool {
        self.callj("mirror.alive", vec![json!(pid)]).map(|j| j.truthy()).unwrap_or(false)
    }
    fn mirror_stop(&self, pid: u32) -> PyResult<()> {
        self.call("mirror.stop", vec![json!(pid)]).map(|_| ())
    }
}

fn dreport(a: &Value) -> Report {
    let mut r = Report {
        ran: a.get("ran").map(|x| from_serde(x).truthy()).unwrap_or(false),
        verdict: a.get("verdict").and_then(|x| x.as_str()).unwrap_or("").into(),
        route: a.get("route").and_then(|x| x.as_str()).unwrap_or("").into(),
        never_ran: a.get("never_ran").map(|x| from_serde(x).truthy()).unwrap_or(false),
        ..Default::default()
    };
    for f in a.get("findings").and_then(|x| x.as_array()).cloned().unwrap_or_default() {
        r.add(f[0].as_str().unwrap_or(""), f[1].as_str().unwrap_or(""), f[2].as_str().unwrap_or(""));
    }
    r
}

impl WatchCore for Stub {
    fn lookout_set_games(&self, gs: &[G]) -> PyResult<J> {
        self.callj("lookout.set_games", vec![fgs(gs)])
    }
    fn lookout_start(&self) -> PyResult<()> {
        self.call("lookout.start", vec![]).map(|_| ())
    }
    fn lookout_stop(&self) -> PyResult<()> {
        self.call("lookout.stop", vec![]).map(|_| ())
    }
    fn lookout_count(&self) -> PyResult<J> {
        self.callj("lookout.count", vec![])
    }
    fn last_failure(&self, folder: &str) -> PyResult<J> {
        self.callj("installer.last_failure", vec![fstr(folder)])
    }
    fn diagnose_analyse(&self, folder: &str, lf: &J) -> PyResult<Report> {
        let a = self.call("diagnose.analyse", vec![fstr(folder), fj(lf)])?;
        if a.is_null() {
            return Err(PyErr::new("AttributeError", "verdict"));
        }
        Ok(dreport(&a))
    }
    fn windows_crash(&self, folder: &str, exe: &str) -> PyResult<(Option<J>, J)> {
        let a = self.call("diagnose.windows_crash", vec![fstr(folder), fstr(exe)])?;
        let c = from_serde(&a[0]);
        Ok((if matches!(c, J::Null) { None } else { Some(c) }, from_serde(&a[1])))
    }
    fn autopilot_plan(&self, rec: &J, options: &[J], _shared: &J, g: &G, klass: &str, driver: &str) -> PyResult<J> {
        self.callj("autopilot.plan", vec![fj(rec), Value::Array(options.iter().map(fj).collect()), fg(g), fstr(klass), fstr(driver)])
    }
    fn crash_is_this_session(&self, _crash: &J, d: &str) -> PyResult<J> {
        self.callj("ctl_game.crash_is_this_session", vec![fstr(d)])
    }
    fn fault_while_closing(&self, d: &str, _crash: &J) -> PyResult<J> {
        self.callj("ctl_game.fault_while_closing", vec![fstr(d)])
    }
    fn fault_in_this_folder(&self, _crash: &J, d: &str) -> PyResult<J> {
        self.callj("ctl_game.fault_in_this_folder", vec![fstr(d)])
    }
    fn note_closing_fault(&self, _rep: &Report, _crash: &J) -> PyResult<J> {
        self.callj("ctl_game.note_closing_fault", vec![])
    }
    fn waiting_verdict(&self, _rep: &Report) -> PyResult<J> {
        self.callj("ctl_game.waiting_verdict", vec![])
    }
    fn crashed_waiting(&self, module: &str) -> PyResult<J> {
        self.callj("ctl_game.crashed_waiting", vec![fstr(module)])
    }
    fn measure_session(&self, folder: &str, route: &str, n: i64) -> PyResult<J> {
        self.callj("ctl_game.measure_session", vec![fstr(folder), fstr(route), json!(n)])
    }
    fn probe_verdict(&self, g: &G) -> PyResult<J> {
        self.callj("autopilot.probe_verdict", vec![fg(g)])
    }
    fn clip_poll(&self, target: &str, on_log: &mut dyn FnMut(&str)) -> PyResult<J> {
        let a = self.call("clip.poll", vec![fstr(target)])?;
        for t in a.get("log").and_then(|x| x.as_array()).cloned().unwrap_or_default() {
            on_log(&dlss5_core::py::val::str_of(&t));
        }
        Ok(from_serde(a.get("ret").unwrap_or(&Value::Null)))
    }
}

// ------------------------------------------------------------------ the fake window

const PAGES: [&str; 4] = ["dlss", "video", "library", "game"];

struct Fake {
    s: S,
    busy: bool,
    action: String,
    game: Option<G>,
    support: bool,
    community: J,
    page: String,
    menu: Option<u64>,
    menus: u64,
    backdrops: Vec<String>,
    result: Option<Value>,
}

impl Fake {
    fn r(&self, v: Vec<Value>) {
        let mut x = vec![json!("view")];
        x.extend(v);
        rec(&self.s, x);
    }
}

impl View for Fake {
    fn status(&mut self, t: &str) {
        self.r(vec![json!("status"), json!(t)]);
    }
    fn busy(&mut self, t: &str) {
        self.r(vec![json!("busy"), json!(t)]);
    }
    fn error(&mut self, title: &str, text: &str) {
        self.r(vec![json!("error"), json!(title), json!(text)]);
    }
    fn info(&mut self, title: &str, text: &str) {
        self.r(vec![json!("info"), json!(title), json!(text)]);
    }
    fn ask(&mut self, title: &str, text: &str, yes: &str, no: &str, danger: bool) -> bool {
        self.r(vec![json!("ask"), json!(title), json!(text), json!(yes), json!(no), json!(danger)]);
        answer(&self.s, "ask").map(|a| from_serde(&a).truthy()).unwrap_or(false)
    }
    fn show(&mut self, page: &str) {
        self.r(vec![json!("show"), json!(page)]);
        self.page = if PAGES.contains(&page) { page.into() } else { String::new() };
    }
    fn write(&mut self, text: &str, tag: &str) {
        self.r(vec![json!("write"), json!(text), json!(tag)]);
    }
    fn refresh(&mut self, page: &str, soft: bool) {
        self.r(vec![json!("refresh"), json!(page), json!(soft)]);
    }
    fn page(&self) -> String {
        self.page.clone()
    }
    fn spawn(&mut self, job: Job) {
        rec(&self.s, vec![json!("spawn")]);
        lock(&self.s).jobs.push_back(job);
    }
    fn after(&mut self, ms: u64, t: Timer) {
        self.r(vec![json!("after"), json!(ms)]);
        lock(&self.s).timers.push(t);
    }
    fn job_busy(&self) -> bool {
        self.busy
    }
    fn set_job_busy(&mut self, on: bool) {
        self.busy = on;
    }
    fn job_action(&self) -> String {
        self.action.clone()
    }
    fn set_job_action(&mut self, a: &str) {
        self.action = a.into();
    }
    fn shown_game(&self) -> Option<G> {
        self.game.clone()
    }
    fn open_game(&mut self, g: &G) {
        self.r(vec![json!("open_game"), fg(g)]);
        self.game = Some(g.clone());
    }
    fn offer_crash_report(&mut self) {
        self.r(vec![json!("offer_crash_report")]);
    }
    fn forget_diagnosis(&mut self) {
        self.r(vec![json!("forget_diagnosis")]);
    }
}

impl LibraryView for Fake {
    fn banner(&mut self, key: &str, text: &str, actions: &[(String, BannerAct, bool)]) {
        self.r(vec![json!("banner"), json!(key), json!(text), json!(actions.iter().map(|(l, _, p)| json!([l, p])).collect::<Vec<_>>())]);
        lock(&self.s).banner = actions.iter().map(|a| a.1).collect();
    }
    fn unbanner(&mut self, key: &str) {
        self.r(vec![json!("unbanner"), json!(key)]);
    }
    fn ask_open_file(&mut self, title: &str, filetypes: &[(&str, &str)]) -> String {
        self.r(vec![json!("askopenfilename"), json!(title), json!(filetypes.iter().map(|(a, b)| json!([a, b])).collect::<Vec<_>>())]);
        answer(&self.s, "dialog").ok().and_then(|a| a.as_str().map(String::from)).unwrap_or_default()
    }
    fn ask_directory(&mut self, title: &str) -> String {
        self.r(vec![json!("askdirectory"), json!(title)]);
        answer(&self.s, "dialog").ok().and_then(|a| a.as_str().map(String::from)).unwrap_or_default()
    }
    fn photo(&mut self, buf: &[u8], w: i64, h: i64) -> PyResult<String> {
        Ok(format!("img({},{w}x{h})", bstr(buf)))
    }
    fn drop_backdrops(&mut self, prefix: &str) {
        self.backdrops.retain(|k| !k.starts_with(prefix));
    }
    fn clear_backdrops(&mut self) {
        self.backdrops.clear();
    }
    fn game_community_unset(&self) -> bool {
        matches!(self.community, J::Null)
    }
    fn set_game_community(&mut self, data: &J) {
        self.community = data.clone();
    }
}

impl DlssView for Fake {
    fn dlss_progress(&mut self) {
        self.r(vec![json!("page_progress"), json!("dlss")]);
    }
    fn dlss_job_progress(&mut self) {
        self.r(vec![json!("page_job_progress"), json!("dlss")]);
    }
}

impl VideoView for Fake {
    fn open_folder(&mut self, path: &str) {
        self.r(vec![json!("open_folder"), json!(path)]);
    }
    fn paint_progress(&mut self) -> PyResult<bool> {
        self.r(vec![json!("page_paint_progress"), json!("video")]);
        Ok(from_serde(&answer(&self.s, "page.paint_progress")?).truthy())
    }
}

impl WatchView for Fake {
    fn set_watching(&mut self, on: bool, text: &str) {
        self.r(vec![json!("watching"), json!(on), json!(text)]);
    }
    fn draw_rail(&mut self) {
        self.r(vec![json!("draw_rail")]);
    }
    fn menu_top(&self) -> Option<u64> {
        self.menu
    }
    fn menu_pop(&mut self) {
        self.r(vec![json!("menu_pop")]);
        self.menu = None;
    }
    fn rail_menu(&mut self, items: &[Option<MenuItem>], anchor: &str, width: i64, max_rows: i64) -> u64 {
        let it: Vec<Value> = items.iter().map(|i| match i {
            None => Value::Null,
            Some(m) => json!([m.label, m.enabled]),
        }).collect();
        self.r(vec![json!("rail_menu"), Value::Array(it), json!(anchor), json!(width), json!(max_rows)]);
        lock(&self.s).menu = items.iter().map(|i| i.as_ref().map(|m| m.act.clone())).collect();
        self.menus += 1;
        self.menu = Some(self.menus);
        self.menus
    }
    fn toast(&mut self, t: &Toast) {
        self.r(vec![
            json!("toast"),
            json!(t.title),
            json!(t.text),
            json!(t.actions.iter().map(|(l, _, p)| json!([l, p])).collect::<Vec<_>>()),
            json!(t.accent),
            json!(t.glyph),
            json!(t.timeout),
        ]);
        lock(&self.s).toast = t.actions.iter().map(|a| a.1.clone()).collect();
    }
    fn tray_new(&mut self, title: &str) {
        self.r(vec![json!("tray_new"), json!(title)]);
    }
    fn tray_show(&mut self) -> PyResult<bool> {
        self.r(vec![json!("tray_show")]);
        answer(&self.s, "tray.show").map(|a| from_serde(&a).truthy())
    }
    fn tray_notify(&mut self, title: &str, text: &str, warn: bool) {
        self.r(vec![json!("tray_notify"), json!(title), json!(text), json!(warn)]);
    }
    fn tray_hide(&mut self) {
        self.r(vec![json!("tray_hide")]);
    }
    fn withdraw(&mut self) {
        self.r(vec![json!("withdraw")]);
    }
    fn deiconify(&mut self) {
        self.r(vec![json!("deiconify")]);
    }
    fn lift(&mut self) {
        self.r(vec![json!("lift")]);
    }
    fn focus_force(&mut self) -> PyResult<()> {
        self.r(vec![json!("focus_force")]);
        Ok(())
    }
    fn destroy(&mut self) {
        self.r(vec![json!("destroy")]);
    }
    fn remember_window(&mut self) -> PyResult<()> {
        self.r(vec![json!("remember_window")]);
        if has_answer(&self.s, "shell.remember_window") {
            answer(&self.s, "shell.remember_window")?;
        }
        Ok(())
    }
    fn autopilot(&mut self, routes: &[J], ask: bool) {
        self.r(vec![json!("autopilot"), Value::Array(routes.iter().map(fj).collect()), json!(ask)]);
    }
    fn diagnose(&mut self) {
        self.r(vec![json!("diagnose")]);
    }
    fn support_ready(&self) -> bool {
        self.support
    }
    fn set_game_result(&mut self, rep: &Report, crash: &Option<J>, measured: &J, result: &J) {
        self.result = Some(d(vec![
            ("_last_diag", frep(rep)),
            ("_last_crash", crash.as_ref().map(fj).unwrap_or(Value::Null)),
            ("_card_measured", fj(measured)),
            ("result", fj(result)),
        ]));
    }
}

// ------------------------------------------------------------------ snapshots

fn safe<T>(r: PyResult<T>, f: impl FnOnce(T) -> Value) -> Value {
    match r {
        Ok(x) => f(x),
        Err(e) => json!({"raised": e.cls}),
    }
}

fn fopt_s(s: &Option<String>) -> Value {
    json!(s)
}

fn snap(ctl: &mut Ctl, v: &mut Fake, c: &Stub, which: &[String]) -> Value {
    let mut out = serde_json::Map::new();
    if which.iter().any(|w| w == "library") {
        let hidden = ctl.hidden(c);
        let mut backs = v.backdrops.clone();
        backs.sort();
        let sm = ctl.lib.sm.lock().unwrap().clone();
        let lib = &ctl.lib;
        let mut m = json!({
            "scan_note": lib.scan_note, "scan_failed": lib.scan_failed, "scanning": lib.scanning, "busy": v.busy,
            "query": lib.query, "filter": lib.filter, "arch": lib.arch, "sort": lib.sort, "sort_desc": lib.sort_desc,
            "show_hidden": lib.show_hidden, "stale": fj(&lib.stale), "verdicts": fj(&lib.verdicts),
            "recheck": lib.recheck.iter().collect::<Vec<_>>(), "recheck_id": lib.recheck_id, "rows": frows(&lib.rows),
            "games": lib.all_games.iter().map(|g| json!([g.name(), g.folder()])).collect::<Vec<_>>(),
            "hidden": hidden.iter().collect::<Vec<_>>(), "have": ctl.have_library(),
            "covers": json!({"__d": lib.covers.iter().map(|(k, e)| json!([k, fcover(e)])).collect::<Vec<_>>()}),
            "cover_busy": lib.cover_busy.iter().collect::<Vec<_>>(), "shared": fj(&lib.shared),
            "community": fj(&v.community), "lib_job": lib.lib_job, "sm": fj(&sm),
            "asked_art": lib.asked_online_art,
            "backdrops": backs,
        });
        let (cards, visible, counts) = ctl.card_pass(|ctl| {
            let games: Vec<G> = ctl.lib.all_games.iter().filter(|g| g.has_exe()).cloned().collect();
            let cards: Vec<Value> =
                games.iter().map(|g| json!([g.name(), safe(ctl.card(v, c, g), |x| fcard(&x))])).collect();
            let visible = safe(ctl.visible(v, c), |x| fgs(&x));
            let counts = safe(ctl.counts(v, c), |x| json!({"__d": x.iter().map(|(k, n)| json!([k, n])).collect::<Vec<_>>()}));
            (cards, visible, counts)
        });
        m["cards"] = json!(cards);
        m["visible"] = visible;
        m["counts"] = counts;
        m["targets"] = safe(ctl.update_targets(), |(a, b)| json!([fgs(&a), fgs(&b)]));
        m["shared_lines"] = json!(ctl.lib.all_games.clone().iter().map(|g| json!(ctl.shared_line(g))).collect::<Vec<_>>());
        out.insert("lib".into(), m);
    }
    if which.iter().any(|w| w == "dlss") {
        let dl = &ctl.dlss;
        let rq = dl.reread.lock().unwrap();
        let mut m = json!({
            "data": dl.data.as_ref().map(fj).unwrap_or(Value::Null), "scanning": dl.scanning, "seen": fj(&dl.seen),
            "job": fopt_s(&dl.job), "pct": dl.pct, "queue": dl.queue,
            "results": json!({"__d": dl.results.iter().map(|(f, (o, t))| json!([f, [o, t]])).collect::<Vec<_>>()}),
            "pending": fopt_s(&dl.pending),
            "batch": dl.batch.as_ref().map(|b| d(vec![("done", json!(b.done)), ("failed", json!(b.failed))])).unwrap_or(Value::Null),
            "reread_q": fgs(&rq.q), "rereading": rq.rereading, "late": fj(&J::Dict(dl.late.clone())),
            "waiting": dl.waiting, "wait_fresh": dl.wait_fresh, "busy": v.busy, "action": v.action,
        });
        drop(rq);
        m["rows"] = safe(ctl.dlss_rows(c), |rows| {
            json!(rows.iter().map(|r| json!([fg(&r.g), r.behind.iter().map(|e| e.family.clone()).collect::<Vec<_>>(),
                r.anticheat, fj(&r.held), r.running, r.restorable, r.entries.len()])).collect::<Vec<_>>())
        });
        m["todo"] = safe(ctl.dlss_todo(c), |rows| json!(rows.iter().map(|r| fg(&r.g)).collect::<Vec<_>>()));
        let games = ctl.lib.all_games.clone();
        m["lines"] = json!(games.iter().map(|g| json!([g.name(), safe(ctl.dlss_line(c, g), |s| json!(s))])).collect::<Vec<_>>());
        m["due"] = safe(ctl.dlss_due(c), |b| json!(b));
        out.insert("dlss".into(), m);
    }
    if which.iter().any(|w| w == "video") {
        let vd = &ctl.video;
        let fl = |x: &Option<Vec<J>>| x.as_ref().map(|l| Value::Array(l.iter().map(fj).collect())).unwrap_or(Value::Null);
        out.insert("video".into(), json!({
            "video_busy": vd.busy, "video_progress": fj(&vd.progress), "cameras": fl(&vd.cameras),
            "screens": fl(&vd.screens), "camera": fj(&vd.camera), "screen": fj(&vd.screen), "video_url": vd.url,
            "capturing": vd.capturing, "vprog_job": vd.vprog_job,
            "mirror": {"busy": vd.mirror_busy,
                       "progress": vd.mirror_progress.as_ref().map(|(p, m)| json!([p, m])).unwrap_or(Value::Null),
                       "seen": vd.mirror_seen.as_ref().map(|(g, r)| json!([g, r])).unwrap_or(Value::Null),
                       "targets": vd.mirror_targets.clone().map(|l| json!(l)).unwrap_or(Value::Null),
                       "target": vd.mirror_target, "pid": vd.mirror_pid, "on": vd.mirror_on, "error": vd.mirror_error,
                       "mprog_job": vd.mprog_job, "mlook_job": vd.mlook_job, "state": ctl.mirror_state(),
                       "job": [v.busy, v.action]},
            "games": ctl.lib.all_games.iter().map(|g| g.name()).collect::<Vec<_>>(),
        }));
    }
    if which.iter().any(|w| w == "watch") {
        let w = &ctl.watch;
        let mut since = w.running_since.clone();
        since.sort_by(|a, b| a.0.cmp(&b.0));
        out.insert("watch".into(), json!({
            "running": w.running.iter().collect::<Vec<_>>(),
            "since": json!({"__d": since.iter().map(|(k, t)| json!([k, t])).collect::<Vec<_>>()}),
            "plans": fj(&J::Dict(w.plans.clone())), "verdicts": fj(&ctl.lib.verdicts), "to_tray": w.hidden_to_tray,
            "tray": w.tray, "pending": w.pending_open.as_ref().map(|(g, t)| json!([fg(g), ftoast(t)])).unwrap_or(Value::Null),
            "try_token": w.try_token.is_some(), "game_side": v.result.clone().unwrap_or(json!({"__d": []})),
            "is_running": ctl.lib.all_games.iter().map(|g| json!(ctl.is_running(Some(g)))).collect::<Vec<_>>(),
        }));
    }
    Value::Object(out)
}

// ------------------------------------------------------------------ the runner

fn post_to(s: &S) -> impl FnMut(Msg) + '_ {
    move |m| {
        rec(s, vec![json!("q"), json!(m.kind())]);
        lock(s).q.push_back(m);
    }
}

fn run_jobs(s: &S, c: &Stub) {
    loop {
        let j = lock(s).jobs.pop_front();
        let Some(j) = j else { break };
        j(c, &mut post_to(s));
    }
}

fn pump(s: &S, ctl: &mut Ctl, v: &mut Fake, c: &Stub) {
    loop {
        let m = lock(s).q.pop_front();
        let Some(m) = m else { break };
        let kind = m.kind();
        if let Err(e) = ctl.handle(m, v, c) {
            rec(s, vec![json!("handler_raised"), json!(kind), json!(e.cls)]);
        }
    }
}

fn g1(s: &S, a: &[Value], i: usize) -> PyResult<G> {
    gref(s, a.get(i).unwrap_or(&Value::Null))?.ok_or_else(|| PyErr::new("AttributeError", "folder"))
}

fn ret(s: &S, v: Value) {
    rec(s, vec![json!("ret"), v]);
}

fn call(s: &S, ctl: &mut Ctl, v: &mut Fake, c: &Stub, name: &str, a: &[Value]) -> PyResult<()> {
    let st = |i: usize| a.get(i).and_then(|x| x.as_str()).unwrap_or("").to_string();
    let bo = |i: usize| a.get(i).map(|x| from_serde(x).truthy()).unwrap_or(false);
    match name {
        "scan" => ctl.scan(v, bo(0)),
        "load_cached" => {
            let r = ctl.load_cached(v, c)?;
            ret(s, json!(r));
        }
        "remember_library" => ctl.remember_library(c)?,
        "set_hidden" => {
            let g = g1(s, a, 0)?;
            ctl.set_hidden(v, c, &g, bo(1))?
        }
        "rename_game" => {
            let g = g1(s, a, 0)?;
            ctl.rename_game(v, c, &g, &st(1))?
        }
        "remove_game" => {
            let g = g1(s, a, 0)?;
            ctl.remove_game(v, c, &g)?
        }
        "shown_name" => {
            let g = g1(s, a, 0)?;
            ret(s, json!(ctl.shown_name(c, &g)));
        }
        "renamed" => {
            let g = g1(s, a, 0)?;
            ret(s, json!(ctl.renamed(c, &g)));
        }
        "set_sort" => ctl.set_sort(v, c, &st(0))?,
        "set_arch" => ctl.set_arch(v, c, &st(0))?,
        "set_filter" => ctl.set_filter(v, &st(0)),
        "set_query" => ctl.set_query(v, &st(0)),
        "visible" => {
            let r = ctl.visible(v, c)?;
            ret(s, fgs(&r));
        }
        "counts" => {
            let r = ctl.counts(v, c)?;
            ret(s, json!({"__d": r.iter().map(|(k, n)| json!([k, n])).collect::<Vec<_>>()}));
        }
        "card" => {
            let g = g1(s, a, 0)?;
            let r = ctl.card(v, c, &g)?;
            ret(s, fcard(&r));
        }
        "cover" => {
            let g = g1(s, a, 0)?;
            if let Some(e) = ctl.cover(v, c, &g, a[1].as_i64().unwrap_or(0), a[2].as_i64().unwrap_or(0)) {
                ret(s, fcover(&e));
            }
        }
        "picture_items" => {
            let g = g1(s, a, 0)?;
            let r = ctl.picture_items(c, &g)?;
            ret(s, json!(r.iter().map(|(l, _)| json!([l, "fn"])).collect::<Vec<_>>()));
        }
        "choose_picture" => {
            let g = g1(s, a, 0)?;
            ctl.choose_picture(v, &g, &st(1))?
        }
        "reset_pictures" => {
            let g = g1(s, a, 0)?;
            ctl.reset_pictures(v, &g)
        }
        "ask_online_art" => ctl.ask_online_art(v, c)?,
        "set_online_art" => ctl.set_online_art(v, c, bo(0))?,
        "check_stale" => ctl.check_stale(v),
        "update_all" => ctl.update_all(v)?,
        "pick_folder" => ctl.pick_folder(v, c)?,
        "load_shared" => ctl.load_shared(v),
        "forget_row" => {
            let g = gref(s, a.first().unwrap_or(&Value::Null))?;
            ctl.forget_row(g.as_ref())
        }
        "row_of" => {
            let g = g1(s, a, 0)?;
            if let Some(r) = ctl.row_of(v, c, &g) {
                ret(s, fj(&r));
            }
        }
        "update_targets" => {
            let (x, y) = ctl.update_targets()?;
            ret(s, json!([fgs(&x), fgs(&y)]));
        }
        "have_library" => ret(s, json!(ctl.have_library())),
        "shared_line" => {
            let g = g1(s, a, 0)?;
            ret(s, json!(ctl.shared_line(&g)));
        }
        "library_soon" => ctl.library_soon(v),
        "_read_rows" => {
            let gs = grefs(s, a.first().unwrap_or(&Value::Null))?;
            ctl.read_rows(v, c, &gs)
        }
        "hidden" => {
            let h = ctl.hidden(c);
            ret(s, json!(h.iter().collect::<Vec<_>>()));
        }
        "verdict_of" => {
            let g = g1(s, a, 0)?;
            if let Some(x) = ctl.verdict_of(&g) {
                ret(s, fj(&x));
            }
        }
        // dlss
        "dlss_scan" => ctl.dlss_scan(v, c, bo(0))?,
        "dlss_background" => ctl.dlss_background(v, c),
        "dlss_recheck_running" => ctl.dlss_recheck_running(v, c)?,
        "dlss_due" => {
            let r = ctl.dlss_due(c)?;
            ret(s, json!(r));
        }
        "dlss_reread" => {
            let g = gref(s, a.first().unwrap_or(&Value::Null))?;
            ctl.dlss_reread(v, c, g.as_ref())?
        }
        "dlss_update" => {
            let g = g1(s, a, 0)?;
            let fam = a.get(1).map(from_serde).unwrap_or(J::Null);
            ctl.dlss_update(v, c, &g, &fam)?
        }
        "dlss_restore" => {
            let g = g1(s, a, 0)?;
            ctl.dlss_restore(v, &g)
        }
        "dlss_update_from_game" => {
            let g = g1(s, a, 0)?;
            ctl.dlss_update_from_game(v, c, &g)?
        }
        "dlss_update_all" => ctl.dlss_update_all(v, c)?,
        "dlss_toggle_hold" => {
            let g = g1(s, a, 0)?;
            ctl.dlss_toggle_hold(v, c, &g)?
        }
        "dlss_line" => {
            let g = g1(s, a, 0)?;
            let r = ctl.dlss_line(c, &g)?;
            ret(s, json!(r));
        }
        "dlss_line_quiet" => {
            let g = g1(s, a, 0)?;
            let r = ctl.dlss_line_quiet(c, &g)?;
            ret(s, json!(r));
        }
        // video
        "video_setup" => ctl.video_setup(v, c)?,
        "video_open_player" => ctl.video_open_player(v, c)?,
        "video_play_url" => ctl.video_play_url(v, c, &st(0))?,
        "video_open_file" => ctl.video_open_file(v, c)?,
        "video_download" => ctl.video_download(v, c, &st(0))?,
        "video_render" => ctl.video_render(v, c)?,
        "video_folder" => ctl.video_folder(v, c, &st(0))?,
        "video_toggle" => ctl.video_toggle(v, c)?,
        "list_sources" => ctl.list_sources(v, c)?,
        "capture_start" => ctl.capture_start(v, c, &st(0))?,
        "capture_stop" => ctl.capture_stop(v, c)?,
        "mirror_look" => ctl.mirror_look(v, c)?,
        "mirror_go" => ctl.mirror_go(v, c)?,
        "mirror_stop" => ctl.mirror_stop(v, c)?,
        "mirror_state" => ret(s, json!(ctl.mirror_state())),
        "player" => {
            if let Some(g) = ctl.player(c)? {
                ret(s, fg(&g));
            }
        }
        // watch
        "watch_refresh" => ctl.watch_refresh(v, c)?,
        "toggle_watch" => ctl.toggle_watch(v, c)?,
        "try_next" => {
            let g = g1(s, a, 0)?;
            ctl.try_next(v, c, &g, &st(1))
        }
        "check_game" => {
            let g = g1(s, a, 0)?;
            ctl.check_game(v, c, &g)
        }
        "on_close" => ctl.on_close(v, c)?,
        "is_running" => {
            let g = gref(s, a.first().unwrap_or(&Value::Null))?;
            ret(s, json!(ctl.is_running(g.as_ref())));
        }
        "_job_on" => {
            let r = ctl.job_on(v, &st(0));
            ret(s, json!(r));
        }
        "watch_on" => ret(s, json!(ctl.watch_on(c))),
        _ => return Err(PyErr::new("AttributeError", name)),
    }
    Ok(())
}

fn step(s: &S, ctl: &mut Ctl, v: &mut Fake, c: &Stub, st: &[Value]) -> Result<(), String> {
    let op = st[0].as_str().unwrap_or("");
    match op {
        "call" => {
            let name = st[1].as_str().unwrap_or("");
            if let Err(e) = call(s, ctl, v, c, name, &st[2..]) {
                rec(s, vec![json!("raise"), json!(e.cls)]);
            }
        }
        "jobs" => run_jobs(s, c),
        "pump" => pump(s, ctl, v, c),
        "settle" => {
            for _ in 0..50 {
                let idle = { let x = lock(s); x.jobs.is_empty() && x.q.is_empty() };
                if idle {
                    break;
                }
                run_jobs(s, c);
                pump(s, ctl, v, c);
            }
        }
        "timers" => {
            let ts = std::mem::take(&mut lock(s).timers);
            for t in ts {
                if let Err(e) = ctl.timer(t, v, c) {
                    rec(s, vec![json!("timer_raised"), json!(e.cls)]);
                }
            }
        }
        "set" => {
            let k = st[1].as_str().unwrap_or("");
            let x = &st[2];
            let j = from_serde(x);
            match k {
                "busy" => v.busy = j.truthy(),
                "action" => v.action = x.as_str().unwrap_or("").into(),
                "game" => v.game = gref(s, x).map_err(|e| e.msg)?,
                "support" => v.support = !x.is_null(),
                "scanning" => ctl.lib.scanning = j.truthy(),
                "show_hidden" => ctl.lib.show_hidden = j.truthy(),
                "dlss_scanning" => ctl.dlss.scanning = j.truthy(),
                "dlss_job" => ctl.dlss.job = x.as_str().map(String::from),
                "hidden_to_tray" => ctl.watch.hidden_to_tray = j.truthy(),
                "video_busy" => ctl.video.busy = x.as_str().unwrap_or("").into(),
                "capturing" => ctl.video.capturing = x.as_str().unwrap_or("").into(),
                "camera" => ctl.video.camera = j,
                "screen" => ctl.video.screen = j,
                "video_full" => ctl.video.full = j.truthy(),
                "video_scale" => ctl.video.scale = j,
                "video_style" => ctl.video.style = j,
                "mirror_target" => ctl.video.mirror_target = x.as_str().unwrap_or("").into(),
                "dlss_pending" => ctl.dlss.pending = x.as_str().map(String::from),
                "dlss_data" => ctl.dlss.data = if x.is_null() { None } else { Some(j) },
                "query" => ctl.lib.query = x.as_str().unwrap_or("").into(),
                "filter" => ctl.lib.filter = x.as_str().unwrap_or("").into(),
                "stale" => ctl.lib.stale = j,
                "verdicts" => ctl.lib.verdicts = j,
                "shared" => ctl.lib.shared = j,
                "plans" => {
                    if let J::Dict(dd) = j {
                        ctl.watch.plans = dd
                    }
                }
                "_community" => v.community = j,
                _ => return Err(format!("set {k}")),
            }
        }
        "clock" => {
            let mut x = lock(s);
            x.clock = st[1].as_f64().unwrap_or(0.0);
            x.mono = st[2].as_f64().unwrap_or(0.0);
        }
        "page" => {
            let p = st[1].as_str().unwrap_or("");
            v.page = if PAGES.contains(&p) { p.into() } else { String::new() };
        }
        "pick" => {
            let which = st[1].as_str().unwrap_or("");
            let i = st[2].as_u64().unwrap_or(0) as usize;
            rec(s, vec![json!("picked"), json!(which), json!(i)]);
            let r = match which {
                "banner" => {
                    let a = lock(s).banner.get(i).copied();
                    a.map(|a| ctl.banner_pick(v, c, a)).unwrap_or(Ok(()))
                }
                "toast" => {
                    let a = lock(s).toast.get(i).cloned();
                    if let Some(a) = a {
                        ctl.toast_pick(v, c, &a);
                    }
                    Ok(())
                }
                _ => {
                    let a = lock(s).menu.get(i).cloned().flatten();
                    a.map(|a| ctl.menu_pick(v, c, &a)).unwrap_or(Ok(()))
                }
            };
            if let Err(e) = r {
                rec(s, vec![json!("raise"), json!(e.cls)]);
            }
        }
        "look" => post_to(s)(Msg::Look(st[1].as_str().unwrap_or("").into(), st[2].as_str().unwrap_or("").into())),
        "tray" => post_to(s)(Msg::Tray(st[1].as_str().unwrap_or("").into())),
        "art" => post_to(s)(Msg::Art(st[1].as_str().unwrap_or("").into())),
        "games" => ctl.lib.all_games = grefs(s, &st[1]).map_err(|e| e.msg)?,
        "snap" => {
            let which: Vec<String> = st[1].as_array().map(|l| l.iter().filter_map(|x| x.as_str().map(String::from)).collect()).unwrap_or_default();
            let sn = snap(ctl, v, c, &which);
            lock(s).ev.push(json!(["snap", sn]));
        }
        o => return Err(format!("step {o}")),
    }
    Ok(())
}

fn run(req: &Value) -> Result<Value, String> {
    let games: Vec<G> = req["games"].as_array().cloned().unwrap_or_default().iter().map(mk_game).collect();
    let prefs = match from_serde(req.get("prefs").unwrap_or(&json!({}))) {
        J::Dict(d) => d,
        _ => Dict::new(),
    };
    let s: S = Arc::new(Mutex::new(State {
        ev: vec![],
        answers: req["answers"].as_object().cloned().unwrap_or_default(),
        prefs,
        clock: req.get("clock").and_then(|x| x.as_f64()).unwrap_or(1000000.0),
        mono: req.get("mono").and_then(|x| x.as_f64()).unwrap_or(500.0),
        jobs: VecDeque::new(),
        timers: vec![],
        q: VecDeque::new(),
        games,
        banner: vec![],
        toast: vec![],
        menu: vec![],
    }));
    let c = Stub { s: s.clone() };
    let mut ctl = Ctl::new(&c).map_err(|e| e.msg)?;
    let page = req["page"].as_str().unwrap_or("");
    let mut v = Fake {
        s: s.clone(),
        busy: false,
        action: String::new(),
        game: None,
        support: false,
        community: J::Null,
        page: if PAGES.contains(&page) { page.into() } else { String::new() },
        menu: None,
        menus: 0,
        backdrops: req["backdrops"].as_array().map(|l| l.iter().filter_map(|x| x.as_str().map(String::from)).collect()).unwrap_or_default(),
        result: None,
    };
    ctl.lib.all_games = grefs(&s, &req["all"]).map_err(|e| e.msg)?;
    if let Some(i) = req.get("game").filter(|x| !x.is_null()) {
        v.game = gref(&s, &json!({"g": i})).map_err(|e| e.msg)?;
    }
    for st in req["steps"].as_array().cloned().unwrap_or_default() {
        step(&s, &mut ctl, &mut v, &c, st.as_array().map(|x| x.as_slice()).unwrap_or(&[]))?;
    }
    let ev = std::mem::take(&mut lock(&s).ev);
    Ok(Value::Array(ev))
}

fn main() {
    serve(|op, req| {
        Some(match op {
            "run" => match run(req) {
                Ok(v) => ok(v),
                Err(e) => err(&format!("harness: {e}")),
            },
            "libfn" => {
                let f = req["fn"].as_str().unwrap_or("");
                let a0 = req["args"].get(0).and_then(|x| x.as_str()).unwrap_or("").to_string();
                match f {
                    "card_words" => ok(json!(dlss5_ctl::library::card_words(&a0))),
                    "name_key" => ok(json!(dlss5_ctl::library::name_key(&a0))),
                    _ => err(&format!("harness: no library fn {f}")),
                }
            }
            "media" => {
                let f = req["fn"].as_str().unwrap_or("");
                let args = req["args"].as_array().cloned().unwrap_or_default();
                match dlss5_ctl::media::answer(f, &args) {
                    Some(v) => ok(v),
                    None => err(&format!("harness: no media fn {f}")),
                }
            }
            _ => return None,
        })
    });
}

#[allow(dead_code)]
fn _unused(_: &pj::Dict) {}
