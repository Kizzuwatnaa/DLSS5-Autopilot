//! A fake backend for running the window without the real one: every
//! Backend method (dlss5-ctl) and every Core call (dlss5-ctl-game) answers
//! from a JSON script of answers by call name - probe-ctl's Stub, kept
//! sticky (the last answer repeats). Captures and checks drive the window
//! with it until dlss5-backend lands; see HANDOFF.md.

#![allow(clippy::result_large_err, dead_code, unused_imports)]

use std::collections::VecDeque;
use std::sync::{Arc, Mutex};

use dlss5_core::py::json::{self as pj, from_serde};
use dlss5_core::py::{self as py, repr::float_repr};
use dlss5_ctl::library::{Loaded, BannerAct, Card, CoverEntry, LibraryCore, LibraryView};
use dlss5_ctl::dlss::{DlssCore, DlssView};
use dlss5_ctl::video::{Prog, VideoCore, VideoView};
use dlss5_ctl::watch::{MenuAct, MenuItem, Toast, ToastAct, WatchCore, WatchView};
use dlss5_ctl::*;
use serde_json::{json, Value};

fn real_pictures() -> bool {
    std::env::var("DLSS5_FAKE_PICTURES").is_ok_and(|v| v == "1")
}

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

pub struct State {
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
    pub consume: bool,
}

type S = Arc<Mutex<State>>;

fn lock(s: &S) -> std::sync::MutexGuard<'_, State> {
    s.lock().unwrap_or_else(|e| e.into_inner())
}

fn rec(s: &S, v: Vec<Value>) {
    let mut st = lock(s);
    // per-frame reads (the shared results under "what worked for others") fill
    // 5000 in a minute and every later "called" check read false
    if st.ev.len() < 200_000 {
        st.ev.push(Value::Array(v));
    }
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
        let consume = st.consume;
        match st.answers.get_mut(key).and_then(|q| q.as_array_mut()) {
            Some(q) if !q.is_empty() => Some(if q.len() > 1 && consume { q.remove(0) } else { q[0].clone() }),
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

pub struct Stub {
    pub s: S,
}

impl Stub {
    fn call(&self, name: &str, args: Vec<Value>) -> PyResult<Value> {
        // a per-game answer first: "<name>@<first argument>" ("art.find@G:Cyberpunk 2077")
        let per = args.first().and_then(|a| a.as_str()).map(|a| format!("{name}@{a}"));
        let mut v = vec![json!("core"), json!(name)];
        v.extend(args);
        rec(&self.s, v);
        if let Some(k) = per {
            if has_answer(&self.s, &k) {
                return answer(&self.s, &k);
            }
        }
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
        // DLSS5_FAKE_PICTURES=1 (README captures): real covers from the files the fixture names
        if real_pictures() {
            return Ok(crate::imaging::picture(std::path::Path::new(path), w as i32, h as i32, crate::theme::BG, true, 0.5, 0));
        }
        let a = self.call("imaging.picture", vec![fstr(path), json!(w), json!(h)])?;
        Ok(a.as_str().map(|s| s.as_bytes().to_vec()))
    }
    fn exe_icon(&self, exe: &str, size: i64) -> PyResult<Option<Vec<u8>>> {
        let a = self.call("imaging.exe_icon", vec![fstr(exe), json!(size)])?;
        Ok(a.as_str().map(|s| s.as_bytes().to_vec()))
    }
    fn brightness(&self, buf: &[u8], k: f64) -> Vec<u8> {
        if real_pictures() {
            return crate::imaging::brightness(buf, k);
        }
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
    // DLSS 5 on any window: answered from the check's script, never the
    // real process list, folder or helper
    fn mirror_default_dir(&self) -> PyResult<String> {
        let a = self.call("mirror.default_dir", vec![])?;
        Ok(py::norm(a.as_str().unwrap_or("C:/mirror")).to_string_lossy().into_owned())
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
        Ok(gref(&self.s, a.get("g").unwrap_or(&Value::Null))?
            .unwrap_or_else(|| G::new(Game::new(Name::s("mirror"), &py::norm(dir).to_string_lossy(), "Manual"))))
    }
    fn mirror_install(&self, g: &G, on: &mut dyn FnMut(Prog)) -> PyResult<()> {
        let a = self.call("mirror.install", vec![fg(g)])?;
        self.prog(&a, on);
        Ok(())
    }
    fn mirror_start(&self, dir: &str, target: &str) -> PyResult<u32> {
        let a = self.call("mirror.start", vec![fstr(dir), fstr(target)])?;
        Ok(a.get("pid").and_then(|x| x.as_u64()).unwrap_or(1) as u32)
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
}


// ------------------------------------------------------------------ the window's use of it

impl Stub {
    /// A fake from a script: {"answers": {name: [answer, ...]}, "prefs": {...},
    /// "games": [{name, folder, exe, api, bitness, ...}], "clock": t}.
    /// An answer {"raise": cls, "msg": m} raises; {"g": i} is games[i].
    pub fn from_json(v: &Value) -> Stub {
        let answers = v.get("answers").and_then(|a| a.as_object()).cloned().unwrap_or_default();
        let prefs = match from_serde(v.get("prefs").unwrap_or(&Value::Null)) {
            J::Dict(d) => d,
            _ => Dict::new(),
        };
        let games = v.get("games").and_then(|g| g.as_array()).map(|l| l.iter().map(mk_game).collect()).unwrap_or_default();
        let clock = v.get("clock").and_then(|c| c.as_f64()).unwrap_or(1_700_000_000.0);
        Stub {
            s: Arc::new(Mutex::new(State {
                ev: vec![],
                answers,
                prefs,
                clock,
                mono: 1000.0,
                jobs: VecDeque::new(),
                timers: vec![],
                q: VecDeque::new(),
                games,
                banner: vec![],
                toast: vec![],
                menu: vec![],
                consume: v.get("consume").and_then(|c| c.as_bool()).unwrap_or(false),
            })),
        }
    }

    /// The games of the script, as the library's shared objects.
    pub fn games(&self) -> Vec<G> {
        lock(&self.s).games.clone()
    }

    /// Every call made so far (name and arguments), newest last.
    pub fn calls(&self) -> Vec<Value> {
        lock(&self.s).ev.clone()
    }

    /// Change one answer while running (a check moves the fake on).
    pub fn set_answer(&self, name: &str, answers: Value) {
        lock(&self.s).answers.insert(name.to_string(), answers);
    }
}

/// GameControl's core: the same answers by the Python name. "prefs.get"
/// reads the script's prefs (args: key, default).
impl dlss5_ctl_game::Core for Stub {
    fn call(&self, name: &str, args: Vec<Value>) -> PyResult<Value> {
        if name == "prefs.get" && !has_answer(&self.s, name) {
            let key = args.first().and_then(|k| k.as_str()).unwrap_or("").to_string();
            let got = lock(&self.s).prefs.get_str(&key).cloned();
            return Ok(match got {
                Some(v) => pj::to_serde(&v),
                None => args.get(1).cloned().unwrap_or(Value::Null),
            });
        }
        if (name == "prefs.set_" || name == "prefs.set") && !has_answer(&self.s, name) {
            if let (Some(k), Some(v)) = (args.first().and_then(|k| k.as_str()), args.get(1)) {
                lock(&self.s).prefs.set(js(k), from_serde(v));
            }
            return Ok(Value::Null);
        }
        if name == "time.time" && !has_answer(&self.s, name) {
            return Ok(json!(lock(&self.s).clock));
        }
        Stub::call(self, name, args)
    }

    /// The answer's "cb" list is replayed through the callback first:
    /// [["step", [i, n, name]], ["prog", [p, m]], ["log", [text]]].
    fn call_with(&self, name: &str, args: Vec<Value>, cb: &mut dyn FnMut(&str, Vec<Value>) -> PyResult<Value>) -> PyResult<Value> {
        let a = Stub::call(self, name, args)?;
        if let Some(l) = a.get("cb").and_then(|x| x.as_array()) {
            for c in l {
                let kind = c[0].as_str().unwrap_or("");
                let args = c[1].as_array().cloned().unwrap_or_default();
                if let Some(ms) = c.get(2).and_then(|x| x.as_u64()) {
                    std::thread::sleep(std::time::Duration::from_millis(ms));
                }
                cb(kind, args)?;
            }
            return Ok(a.get("ret").cloned().unwrap_or(Value::Null));
        }
        Ok(a)
    }
}
