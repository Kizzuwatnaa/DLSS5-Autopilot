//! probe-video: core/video.py's questions, answered by the port.
//!
//! A question is a list of "steps" run on one Video (the module's globals
//! shared between them) in its own side folder (<dir>\rs) on a fake
//! network ("net"), fake programs ("procs" for every start, "runs" for
//! every child.run), a fake clock and fake threads ("alive"), and a fake
//! desktop ("desk"). Nothing is started, nothing is fetched. The answer is
//! every step's result, what was said and shown as progress, the log, every
//! program start / sleep / thread / window call in order, the URLs asked
//! for, and every byte left in the folder.
#![allow(clippy::result_large_err)] // PyErr is a whole Python exception: class, text, chain

use std::collections::HashMap;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::{Arc, Mutex};

use dlss5_child::{CompletedText, Opts};
use dlss5_core::probe::serve;
use dlss5_core::py::err::{PyErr, PyResult};
use dlss5_core::py::json::{self as pyjson, J};
use dlss5_core::testkit::{mark, side_out, side_setup, unhex};
use dlss5_net::testkit as nt;
use dlss5_video::{self as v, Desktop, Handle, Proc, Rect, Sys, Video};
use serde_json::{json, Value};

type Events = Arc<Mutex<Vec<Value>>>;

fn push(ev: &Events, v: Value) {
    ev.lock().unwrap().push(v);
}

// ------------------------------------------------------------ fake Sys

struct FakeProc {
    pid: u32,
    spec: Value,
    polls: usize,
    out: Vec<u8>,
    pos: usize,
    writes: u64,
    ev: Events,
}

fn exc(cls: &str) -> PyErr {
    PyErr::new(cls, "")
}

impl Proc for FakeProc {
    fn pid(&self) -> u32 {
        self.pid
    }
    fn poll(&mut self) -> Option<i64> {
        let p = self.spec["poll"].as_array()?;
        if p.is_empty() {
            return None;
        }
        let x = &p[self.polls.min(p.len() - 1)];
        self.polls += 1;
        x.as_i64()
    }
    fn wait(&mut self, timeout: Option<f64>) -> PyResult<i64> {
        if timeout.is_some() {
            push(&self.ev, json!({"wait": self.pid}));
            if let Some(c) = self.spec["wait_err"].as_str() {
                return Err(exc(c));
            }
        }
        Ok(self.spec["rc"].as_i64().unwrap_or(0))
    }
    fn kill(&mut self) -> PyResult<()> {
        push(&self.ev, json!({"kill": self.pid}));
        match self.spec["kill_err"].as_str() {
            Some(c) => Err(exc(c)),
            None => Ok(()),
        }
    }
    fn write_stdin(&mut self, _b: &[u8]) -> PyResult<()> {
        if let Some(c) = self.spec["write_err"].as_str() {
            if self.writes >= self.spec["writes_ok"].as_u64().unwrap_or(0) {
                return Err(exc(c));
            }
        }
        self.writes += 1;
        Ok(())
    }
    fn close_stdin(&mut self) -> PyResult<()> {
        push(&self.ev, json!({"close": self.pid}));
        Ok(())
    }
    fn read_line(&mut self) -> PyResult<Option<Vec<u8>>> {
        if self.pos >= self.out.len() {
            return Ok(None);
        }
        let rest = &self.out[self.pos..];
        let n = rest.iter().position(|b| *b == b'\n').map(|i| i + 1).unwrap_or(rest.len());
        self.pos += n;
        Ok(Some(rest[..n].to_vec()))
    }
}

struct FakeHandle(bool);

impl Handle for FakeHandle {
    fn alive(&self) -> bool {
        self.0
    }
}

struct FakeSys {
    procs: Vec<Value>,
    next: AtomicUsize,
    runs: Vec<Value>,
    next_run: AtomicUsize,
    clock: Mutex<f64>,
    alive: bool,
    ev: Events,
    root: String,
}

/// "{side}" inside a program's output bytes is the side folder.
fn replace_side(b: &[u8], root: &str) -> Vec<u8> {
    let pat = b"{side}";
    let mut out = Vec::new();
    let mut i = 0;
    while i < b.len() {
        if b[i..].starts_with(pat) {
            out.extend_from_slice(root.as_bytes());
            i += pat.len();
        } else {
            out.push(b[i]);
            i += 1;
        }
    }
    out
}

impl FakeSys {
    fn spec(&self) -> (usize, Value) {
        let i = self.next.fetch_add(1, Ordering::SeqCst);
        (i, self.procs.get(i).cloned().unwrap_or(json!({})))
    }
    fn start(&self, args: &[String], cwd: Option<&str>) -> PyResult<FakeProc> {
        let (i, spec) = self.spec();
        push(&self.ev, json!({"popen": args.iter().map(|a| mark(a)).collect::<Vec<_>>(), "cwd": cwd.map(mark)}));
        if let Some(c) = spec["popen_err"].as_str() {
            return Err(exc(c));
        }
        Ok(FakeProc {
            pid: spec["pid"].as_u64().unwrap_or(100 + i as u64) as u32,
            out: replace_side(&unhex(spec["out"].as_str().unwrap_or("")), &self.root),
            spec,
            polls: 0,
            pos: 0,
            writes: 0,
            ev: self.ev.clone(),
        })
    }
}

impl Sys for FakeSys {
    fn popen(&self, args: &[String], opts: &Opts) -> PyResult<Box<dyn Proc>> {
        Ok(Box::new(self.start(args, opts.cwd.as_deref())?))
    }
    fn run_text(&self, args: &[String], _opts: &Opts, timeout: Option<f64>, _enc: Option<&str>, _replace: bool)
        -> PyResult<CompletedText> {
        push(&self.ev, json!({"run": args.iter().map(|a| mark(a)).collect::<Vec<_>>(), "timeout": timeout}));
        let i = self.next_run.fetch_add(1, Ordering::SeqCst);
        let spec = self.runs.get(i).cloned().unwrap_or(json!({}));
        if let Some(c) = spec["exc"].as_str() {
            return Err(exc(c));
        }
        let s = |k: &str| spec[k].as_str().map(String::from);
        Ok(CompletedText { args: args.to_vec(), returncode: spec["rc"].as_i64().unwrap_or(0), stdout: s("stdout"), stderr: s("stderr") })
    }
    fn pipeline(
        &self,
        dec: &[String],
        tool: &[String],
        tool_cwd: &str,
        enc: &[String],
        _flags: u32,
        on_line: &mut dyn FnMut(&[u8]) -> bool,
    ) -> PyResult<(i64, Option<i64>, Vec<u8>)> {
        let _p1 = self.start(dec, None)?;
        let p2 = self.start(tool, Some(tool_cwd))?;
        let p3 = self.start(enc, None)?;
        let err = unhex(p2.spec["err"].as_str().unwrap_or(""));
        let mut i = 0;
        while i < err.len() {
            let n = err[i..].iter().position(|b| *b == b'\n').map(|x| x + 1).unwrap_or(err.len() - i);
            if !on_line(&err[i..i + n]) {
                break;
            }
            i += n;
        }
        Ok((p3.spec["rc"].as_i64().unwrap_or(0), Some(p2.spec["rc"].as_i64().unwrap_or(0)), unhex(p3.spec["err"].as_str().unwrap_or(""))))
    }
    fn sleep(&self, secs: f64) {
        push(&self.ev, json!({"sleep": secs}));
        *self.clock.lock().unwrap() += secs;
    }
    fn monotonic(&self) -> f64 {
        *self.clock.lock().unwrap()
    }
    fn spawn(&self, name: &str, _f: Box<dyn FnOnce() + Send>) -> Arc<dyn Handle> {
        push(&self.ev, json!({"spawn": name}));
        Arc::new(FakeHandle(self.alive))
    }
}

// ------------------------------------------------------------ fake Desktop

struct Win {
    title: String,
    visible: bool,
    rect: Rect,
    pid: u32,
}

struct FakeDesk {
    monitors: Option<Vec<Rect>>,
    order: Option<Vec<isize>>,
    wins: HashMap<isize, Win>,
    finds: Vec<i64>,
    nfind: AtomicUsize,
    alive_n: u64,
    nalive: AtomicUsize,
    iconic: Vec<isize>,
    frames: Vec<Value>,
    nframe: AtomicUsize,
    ev: Events,
}

fn rect_of(v: &Value) -> Rect {
    let g = |i: usize| v[i].as_i64().unwrap_or(0) as i32;
    (g(0), g(1), g(2), g(3))
}

impl FakeDesk {
    fn new(d: &Value, ev: Events) -> FakeDesk {
        let mut wins = HashMap::new();
        let order = d["windows"].as_array().map(|ws| {
            ws.iter()
                .map(|w| {
                    let h = w["h"].as_i64().unwrap_or(0) as isize;
                    wins.insert(
                        h,
                        Win {
                            title: w["title"].as_str().unwrap_or("").to_string(),
                            visible: w["visible"].as_bool().unwrap_or(true),
                            rect: rect_of(&w["rect"]),
                            pid: w["pid"].as_u64().unwrap_or(0) as u32,
                        },
                    );
                    h
                })
                .collect()
        });
        let monitors = match &d["monitors"] {
            Value::Array(a) => Some(a.iter().map(rect_of).collect()),
            Value::Null if d.get("monitors").is_some() => None,
            _ => Some(vec![(0, 0, 2560, 1440)]),
        };
        FakeDesk {
            monitors,
            order: if d.get("windows").is_some() { order } else { Some(Vec::new()) },
            wins,
            finds: d["find"].as_array().map(|a| a.iter().map(|x| x.as_i64().unwrap_or(0)).collect()).unwrap_or_default(),
            nfind: AtomicUsize::new(0),
            alive_n: d["is_window"].as_u64().unwrap_or(1000),
            nalive: AtomicUsize::new(0),
            iconic: d["iconic"].as_array().map(|a| a.iter().map(|x| x.as_i64().unwrap_or(0) as isize).collect()).unwrap_or_default(),
            frames: d["frames"].as_array().cloned().unwrap_or_default(),
            nframe: AtomicUsize::new(0),
            ev,
        }
    }
}

impl Desktop for FakeDesk {
    fn set_dpi_aware(&self) {}
    fn monitors(&self) -> PyResult<Vec<Rect>> {
        self.monitors.clone().ok_or_else(|| exc("OSError"))
    }
    fn windows(&self) -> PyResult<Vec<isize>> {
        self.order.clone().ok_or_else(|| exc("OSError"))
    }
    fn is_visible(&self, h: isize) -> bool {
        self.wins.get(&h).is_some_and(|w| w.visible)
    }
    fn text_length(&self, h: isize) -> i32 {
        self.wins.get(&h).map(|w| w.title.encode_utf16().count() as i32).unwrap_or(0)
    }
    fn text(&self, h: isize, cap: i32) -> String {
        let t = self.wins.get(&h).map(|w| w.title.clone()).unwrap_or_default();
        t.chars().take((cap - 1).max(0) as usize).collect()
    }
    fn rect(&self, h: isize) -> Rect {
        self.wins.get(&h).map(|w| w.rect).unwrap_or((0, 0, 0, 0))
    }
    fn is_window(&self, _h: isize) -> bool {
        (self.nalive.fetch_add(1, Ordering::SeqCst) as u64) < self.alive_n
    }
    fn is_iconic(&self, h: isize) -> bool {
        self.iconic.contains(&h)
    }
    fn show_window(&self, h: isize, cmd: i32) {
        push(&self.ev, json!({"show": [h, cmd]}));
    }
    fn set_window_pos(&self, h: isize, after: isize, x: i32, y: i32, cx: i32, cy: i32, flags: u32) {
        push(&self.ev, json!({"pos": [h, after, x, y, cx, cy, flags]}));
    }
    fn find_window(&self, _class: &str) -> isize {
        if self.finds.is_empty() {
            return 0;
        }
        let i = self.nfind.fetch_add(1, Ordering::SeqCst);
        self.finds[i.min(self.finds.len() - 1)] as isize
    }
    fn window_pid(&self, h: isize) -> u32 {
        self.wins.get(&h).map(|w| w.pid).unwrap_or(0)
    }
    fn set_foreground(&self, h: isize) {
        push(&self.ev, json!({"fg": h}));
    }
    fn key(&self, vk: u8, scan: u8, flags: u32) {
        push(&self.ev, json!({"key": [vk, scan, flags]}));
    }
    fn kernel_sleep(&self, ms: u32) {
        push(&self.ev, json!({"ksleep": ms}));
    }
    fn grab(&self, _h: isize) -> (i32, i32, Vec<u8>) {
        if self.frames.is_empty() {
            return (0, 0, Vec::new());
        }
        let i = self.nframe.fetch_add(1, Ordering::SeqCst);
        let f = &self.frames[i.min(self.frames.len() - 1)];
        (f[0].as_i64().unwrap_or(0) as i32, f[1].as_i64().unwrap_or(0) as i32, unhex(f[2].as_str().unwrap_or("")))
    }
}

// ------------------------------------------------------------ answers

fn e(x: PyErr) -> Value {
    json!({"err": x.cls, "msg": mark(&x.msg)})
}

fn res(x: PyResult<Value>) -> Value {
    match x {
        Ok(v) => json!({"ok": v}),
        Err(x) => e(x),
    }
}

fn st(v: &Value) -> String {
    v.as_str().unwrap_or("").to_string()
}

fn fl(x: f64) -> Value {
    if x.is_finite() {
        json!(x)
    } else {
        json!(pyjson::float_repr(x))
    }
}

fn rv(r: Rect) -> Value {
    json!([r.0, r.1, r.2, r.3])
}

fn opt_rect(v: &Value) -> Option<Rect> {
    if v.is_null() {
        None
    } else {
        Some(rect_of(v))
    }
}

struct Ctx<'a> {
    video: &'a Arc<Video>,
    net: &'a dlss5_net::Net,
    say: &'a Mutex<Vec<Value>>,
    prog: &'a Mutex<Vec<Value>>,
}

fn step(s: &Value, c: &Ctx) -> Value {
    let say = |t: &str| c.say.lock().unwrap().push(json!(mark(t)));
    let prog = |p: i64, t: &str| c.prog.lock().unwrap().push(json!([p, mark(t)]));
    let vd = c.video;
    let f = st(&s["folder"]);
    let game = |g: PyResult<dlss5_games::Game>| res(g.map(|g| dlss5_games::testkit::game_json(&g)));
    match s["fn"].as_str().unwrap_or("") {
        "consts" => json!({"ok": {
            "PLAYER": v::PLAYER, "PLAYER_EXE": v::PLAYER_EXE, "INI": v::INI, "YTDLP": v::YTDLP, "TOOLS": v::TOOLS,
            "PREF_KEY": v::PREF_KEY, "MPC_API": v::MPC_API, "YTDLP_API": v::YTDLP_API,
            "SETTINGS": v::SETTINGS.iter().map(|(a, b)| json!([a, b])).collect::<Vec<_>>(),
            "TOGGLE_KEY": v::TOGGLE_KEY, "UNBIND": v::UNBIND_COMMANDS.iter().map(|(a, b)| json!([a, b])).collect::<Vec<_>>(),
            "FFMPEG_API": v::FFMPEG_API, "FFMPEG_ASSET": v::FFMPEG_ASSET, "FFMPEG_DIRECT": v::FFMPEG_DIRECT,
            "FFMPEG": v::FFMPEG, "FFPROBE": v::FFPROBE, "DOWNLOADS": v::DOWNLOADS, "PROCESSOR_API": v::PROCESSOR_API,
            "PROCESSOR_ASSET": v::PROCESSOR_ASSET, "PROCESSOR_LATEST": v::PROCESSOR_LATEST, "PROCESSOR_DIR": v::PROCESSOR_DIR,
            "PROCESSOR_EXE": v::PROCESSOR_EXE, "PROCESSED": v::PROCESSED,
            "STYLES": v::STYLES.iter().map(|(a, b)| json!([a, b])).collect::<Vec<_>>(),
            "SCALES": v::SCALES.iter().map(|(a, b)| json!([a, b])).collect::<Vec<_>>(),
            "DENO_API": v::DENO_API, "DENO_ASSET": v::DENO_ASSET, "DENO": v::DENO, "YTDLP_CONF": v::YTDLP_CONF,
            "WEBCAM_PORT": v::WEBCAM_PORT, "WEBCAM_URL": v::WEBCAM_URL, "SCREEN_PREFIX": v::SCREEN_PREFIX,
            "WINDOW_PREFIX": v::WINDOW_PREFIX, "SPLIT": v::SPLIT, "PW_RENDERFULLCONTENT": v::PW_RENDERFULLCONTENT,
            "WINDOW_CLASS": v::WINDOW_CLASS, "CHECKLIST": v::CHECKLIST,
        }}),
        "default_dir" => json!({"ok": mark(&v::default_dir())}),
        "is_player" => res(v::is_player(&f).map(Value::from)),
        "tools_dir" => json!({"ok": mark(&v::tools_dir(&f))}),
        "has_processor" => res(v::has_processor(&f).map(Value::from)),
        "has_ffmpeg" => res(v::has_ffmpeg(&f).map(Value::from)),
        "looks_like_url" => json!({"ok": v::looks_like_url(s["text"].as_str())}),
        "clipboard_url" => {
            let t = s["text"].as_str().map(String::from);
            json!({"ok": mark(&v::clipboard_url(|| t))})
        }
        "write_ini" => res(v::write_ini(&f).map(|_| Value::Null)),
        "resolve_player" => res(v::resolve_player(c.net).map(|(a, b)| json!([a, b]))),
        "resolve_ytdlp" => res(v::resolve_ytdlp(c.net).map(|(a, b)| json!([a, b]))),
        "prepare" => game(v::prepare(c.net, &f, Some(&prog), Some(&say))),
        "ensure_deno" => res(v::ensure_deno(c.net, &f, Some(&prog), Some(&say)).map(|x| json!(x.map(|p| mark(&p))))),
        "ensure_ffmpeg" => res(v::ensure_ffmpeg(c.net, &f, Some(&prog), Some(&say)).map(|p| json!(mark(&p)))),
        "ensure_processor" => res(v::ensure_processor(c.net, &f, Some(&prog), Some(&say)).map(|p| json!(mark(&p)))),
        "as_game" => game(v::as_game(&f)),
        "known" => res(v::known().map(|g| g.map(|g| dlss5_games::testkit::game_json(&g)).unwrap_or(Value::Null))),
        "launch" => res(vd.launch(&f, &st(&s["target"])).map(|_| Value::Null)),
        "play_url" => res(vd.play_url(&f, &st(&s["url"])).map(|_| Value::Null)),
        "probe" => res(vd.probe(&f, &st(&s["src"])).map(|(w, h, fps, n)| json!([w.to_string(), h.to_string(), fl(fps), n.to_string()]))),
        "process" => {
            let style = if s.get("style").is_some() { pyjson::from_serde(&s["style"]) } else { J::Int(dlss5_core::py::int::PyInt::zero()) };
            let inten = if s.get("intensity").is_some() { pyjson::from_serde(&s["intensity"]) } else { J::Float(1.0) };
            res(vd
                .process(c.net, &f, &st(&s["src"]), &st(&s["scale"]), &style, &inten, Some(&prog), Some(&say))
                .map(|p| json!(mark(&p))))
        }
        "download" => res(vd
            .download(&f, &st(&s["url"]), Some(&prog), Some(&say), s["full"].as_bool().unwrap_or(false))
            .map(|p| json!(mark(&p)))),
        "list_cameras" => json!({"ok": vd.list_cameras(&f).iter().map(|x| mark(x)).collect::<Vec<_>>()}),
        "start_webcam" => res(vd
            .start_webcam(&f, &st(&s["camera"]), &st(&s["size"]), s["fps"].as_i64().unwrap_or(30))
            .map(Value::from)),
        "stop_webcam" => {
            vd.stop_webcam();
            json!({"ok": null})
        }
        "start_screen" => res(vd.start_screen(&f, &st(&s["target"]), s["fps"].as_i64().unwrap_or(30)).map(|x| json!(x))),
        "capture_frames_sent" => json!({"ok": vd.capture_frames_sent()}),
        "state" => {
            let (pid, feed) = vd.state();
            json!({"ok": [pid, feed]})
        }
        "feed_frames_since" => res(v::feed_frames_since(&f, s["t0"].as_f64().unwrap_or(0.0)).map(|(n, mv)| json!([n.to_string(), mv]))),
        "monitors" => json!({"ok": vd.monitors().into_iter().map(rv).collect::<Vec<_>>()}),
        "list_screens" => json!({"ok": vd.list_screens().iter().map(|x| mark(x)).collect::<Vec<_>>()}),
        "split_layout" => {
            let (a, b) = v::split_layout(rect_of(&s["mon"]));
            json!({"ok": [rv(a), rv(b)]})
        }
        "plan_capture" => {
            let (r, i, p, o) = vd.plan_capture(&st(&s["target"]));
            json!({"ok": [r.map(rv), i, p.map(rv), o]})
        }
        "capture_command" => res(vd
            .capture_command(&st(&s["ff"]), &st(&s["target"]), s["fps"].as_i64().unwrap_or(30), s["gpu"].as_bool().unwrap_or(true),
                opt_rect(&s["region"]), s["idx"].as_i64().unwrap_or(0))
            .map(|v| json!(v.iter().map(|x| mark(x)).collect::<Vec<_>>()))),
        "window_pipe_command" => json!({"ok": v::window_pipe_command(&st(&s["ff"]), s["w"].as_i64().unwrap_or(0),
            s["h"].as_i64().unwrap_or(0), s["fps"].as_i64().unwrap_or(30), s["gpu"].as_bool().unwrap_or(true))
            .iter().map(|x| mark(x)).collect::<Vec<_>>()}),
        "monitor_of" => json!({"ok": rv(vd.monitor_of(rect_of(&s["rect"])))}),
        "rect" => json!({"ok": rv(vd.rect(s["h"].as_i64().unwrap_or(0) as isize))}),
        "move" => {
            vd.move_window(s["h"].as_i64().unwrap_or(0) as isize, rect_of(&s["rect"]), s["topmost"].as_bool().unwrap_or(false));
            json!({"ok": null})
        }
        "player_hwnd" => json!({"ok": vd.player_hwnd(s["pid"].as_u64().unwrap_or(0) as u32, s["timeout"].as_f64().unwrap_or(8.0))}),
        "toggle_nr" => json!({"ok": vd.toggle_nr()}),
        "unpark" => {
            vd.unpark_player();
            json!({"ok": null})
        }
        "feed_run" => {
            let lines: Arc<Mutex<Vec<String>>> = Arc::new(Mutex::new(Vec::new()));
            let l2 = lines.clone();
            let feed = v::WindowFeed::new(
                &st(&s["ff"]),
                s["hwnd"].as_i64().unwrap_or(0) as isize,
                s["fps"].as_i64().unwrap_or(30),
                Some(Box::new(move |t: &str| l2.lock().unwrap().push(t.to_string()))),
            );
            let r = feed.run(vd);
            let n = feed.frames.load(Ordering::SeqCst);
            if r.is_ok() {
                feed.stop();
            }
            let lines = lines.lock().unwrap().iter().map(|x| mark(x)).collect::<Vec<_>>();
            match r {
                Ok(()) => json!({"ok": {"frames": n, "fps": feed.fps, "log": lines}}),
                Err(x) => e(x),
            }
        }
        x => json!({"err": format!("unknown step {x}")}),
    }
}

/// A file listed longer than this is answered by the sha256 of its hex.
const LONG: usize = 4096;

fn shorten(v: &mut Value) {
    use sha2::Digest;
    let Some(files) = v["files"].as_array_mut() else { return };
    for f in files {
        if let Some(h) = f[1].as_str() {
            if h.len() > LONG {
                let d: String = sha2::Sha256::digest(h.as_bytes()).iter().take(8).map(|b| format!("{b:02x}")).collect();
                f[1] = json!(format!("sha:{d}:{}", h.len() / 2));
            }
        }
    }
}

fn main() {
    serve(|op, req| {
        if op != "steps" {
            return None;
        }
        let (req, root) = side_setup(req)?;
        let saved = dlss5_games::testkit::enter(&req);
        let _ = dlss5_core::log::capture(true);
        let ev: Events = Arc::new(Mutex::new(Vec::new()));
        let sys = FakeSys {
            procs: req["procs"].as_array().cloned().unwrap_or_default(),
            next: AtomicUsize::new(0),
            runs: req["runs"].as_array().cloned().unwrap_or_default(),
            next_run: AtomicUsize::new(0),
            clock: Mutex::new(1000.0),
            alive: req["alive"].as_bool().unwrap_or(true),
            ev: ev.clone(),
            root: root.clone(),
        };
        let desk = FakeDesk::new(&req["desk"], ev.clone());
        let video = Video::new(Arc::new(sys), Arc::new(desk));
        let (net, fake) = nt::fake_net(&req, std::path::Path::new(&root));
        let say = Mutex::new(Vec::new());
        let prog = Mutex::new(Vec::new());
        let c = Ctx { video: &video, net: &net, say: &say, prog: &prog };
        let out: Vec<Value> = req["steps"].as_array().into_iter().flatten().map(|s| step(s, &c)).collect();
        let lines = dlss5_core::log::capture(false);
        dlss5_games::testkit::leave(saved);
        let calls: Vec<Value> = fake.calls.lock().unwrap().iter().map(|c| c["url"].clone()).collect();
        let events = ev.lock().unwrap().clone();
        let ans = json!({
            "steps": out, "say": say.into_inner().unwrap(), "prog": prog.into_inner().unwrap(),
            "log": dlss5_games::testkit::log_json(&lines), "events": events, "net": calls,
            "net_sleeps": fake.sleeps.lock().unwrap().clone(),
        });
        // the deno line in yt-dlp.conf spells the folder with forward slashes
        let fwd: String = root.replace('\\', "/");
        let mut out = side_out(ans, &root);
        let hx = dlss5_core::testkit::hex;
        // settings.json holds it JSON-escaped
        let dbl: String = root.replace('\\', "\\\\");
        let text = out.to_string().replace(&hx(fwd.as_bytes()), &hx(b"{side}")).replace(&hx(dbl.as_bytes()), &hx(b"{side}"));
        out = serde_json::from_str(&text).unwrap_or(Value::Null);
        shorten(&mut out);
        Some(out)
    });
}
