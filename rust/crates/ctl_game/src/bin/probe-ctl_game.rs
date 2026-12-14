#![recursion_limit = "512"]
#![allow(clippy::result_large_err)]
//! probe-ctl_game: one request = one script played against GameControl
//! with a scripted Core (every core call recorded and answered from the
//! script) and a recording View (every write, redraw, dialog and timer
//! recorded; jobs run in place, or are held until "release"). The answer is
//! the whole record plus a snapshot of what the page reads after each step.

use std::collections::{HashMap, VecDeque};
use std::sync::{Arc, Mutex};

use dlss5_core::probe;
use dlss5_ctl_game::{self as cg, at, pstr, Core, GameControl, Job, Msg, Post, PyErr, PyResult, Timer, View, V};
use dlss5_games::{testkit::game_of, Game};
use serde_json::{json, Map};

type Rec = Arc<Mutex<Vec<V>>>;

fn push(rec: &Rec, v: V) {
    rec.lock().unwrap().push(v);
}

fn err_j(e: &PyErr) -> V {
    json!({"err": e.cls})
}

// ------------------------------------------------------------ the scripted core

struct Scripted {
    answers: Mutex<HashMap<String, (Vec<V>, usize)>>,
    rec: Rec,
}

impl Scripted {
    fn next(&self, name: &str) -> V {
        let mut a = self.answers.lock().unwrap();
        match a.get_mut(name) {
            Some((list, i)) if !list.is_empty() => {
                let x = list[(*i).min(list.len() - 1)].clone();
                *i += 1;
                x
            }
            _ => json!({"ret": null}),
        }
    }
}

impl Core for Scripted {
    fn call(&self, name: &str, args: Vec<V>) -> PyResult<V> {
        self.call_with(name, args, &mut |_, _| Ok(V::Null))
    }

    fn call_with(&self, name: &str, args: Vec<V>, cb: &mut dyn FnMut(&str, Vec<V>) -> PyResult<V>) -> PyResult<V> {
        push(&self.rec, json!(["call", name, args]));
        let ans = self.next(name);
        for ev in at(&ans, "events").as_array().cloned().unwrap_or_default() {
            let ev = ev.as_array().cloned().unwrap_or_default();
            let kind = ev.first().and_then(|x| x.as_str()).unwrap_or("").to_string();
            let a: Vec<V> = ev.iter().skip(1).cloned().collect();
            if kind == "install" {
                let o = cb("options", a.clone());
                push(&self.rec, json!(["cb", name, "options", a, o.clone().unwrap_or_else(|e| err_j(&e))]));
                let o = o?;
                let args2 = vec![a.first().cloned().unwrap_or(V::Null), o];
                let r = cb("install", args2.clone());
                push(&self.rec, json!(["cb", name, "install", args2, r.clone().unwrap_or_else(|e| err_j(&e))]));
                r?;
            } else {
                let r = cb(&kind, a.clone());
                push(&self.rec, json!(["cb", name, kind, a, r.clone().unwrap_or_else(|e| err_j(&e))]));
                r?;
            }
        }
        if let Some(r) = ans.get("raise") {
            let cls = r[0].as_str().unwrap_or("Exception");
            return Err(PyErr::new(cls, r[1].as_str().unwrap_or("")));
        }
        Ok(at(&ans, "ret").clone())
    }
}

// ------------------------------------------------------------ the recording view

#[derive(Default)]
struct Answers {
    ask: VecDeque<bool>,
    ask_text: VecDeque<V>,
    pick_file: VecDeque<V>,
    pick_files: VecDeque<V>,
    watch_on: bool,
    running: bool,
    paint_progress: bool,
    open_compare: V,
    open_url: V,
}

struct Fake {
    rec: Rec,
    ans: Answers,
    queue: Arc<Mutex<VecDeque<Msg>>>,
    held: Vec<Job>,
    hold: bool,
    timers: Vec<(u64, Timer)>,
    next_id: u64,
}

struct Q(Arc<Mutex<VecDeque<Msg>>>);
impl Post for Q {
    fn post(&self, m: Msg) {
        self.0.lock().unwrap().push_back(m);
    }
}

fn timer_name(t: Timer) -> &'static str {
    match t {
        Timer::RememberLibrary => "remember_library",
        Timer::PaintProgress => "_paint_progress",
        Timer::Launched => "again",
        Timer::BenchTick => "_bench_tick",
    }
}

fn gname(g: Option<&Game>) -> V {
    g.map(|g| json!(g.name.to_string())).unwrap_or(V::Null)
}

impl Fake {
    fn r(&self, v: V) {
        push(&self.rec, v);
    }
}

impl View for Fake {
    fn write(&mut self, text: &str, tag: &str) {
        self.r(json!(["write", text, tag]));
    }
    fn refresh(&mut self, page: &str, soft: bool) {
        self.r(json!(["refresh", page, soft]));
    }
    fn paint_progress(&mut self) -> bool {
        self.r(json!(["paint_progress"]));
        self.ans.paint_progress
    }
    fn open_settings(&mut self) {
        self.r(json!(["open_settings"]));
    }
    fn status(&mut self, text: &str) {
        self.r(json!(["status", text]));
    }
    fn busy(&mut self, text: &str) {
        self.r(json!(["busy", text]));
    }
    fn toggle_log(&mut self, open: bool) {
        self.r(json!(["toggle_log", open]));
    }
    fn ask(&mut self, title: &str, text: &str, ok: &str, cancel: &str, danger: bool) -> bool {
        let a = self.ans.ask.pop_front().unwrap_or(true);
        self.r(json!(["ask", title, text, ok, cancel, danger, a]));
        a
    }
    fn ask_text(&mut self, title: &str, prompt: &str) -> Option<String> {
        let a = self.ans.ask_text.pop_front().unwrap_or(V::Null);
        self.r(json!(["ask_text", title, prompt, a]));
        a.as_str().map(String::from)
    }
    fn error(&mut self, title: &str, text: &str) {
        self.r(json!(["error", title, text]));
    }
    fn info(&mut self, title: &str, text: &str) {
        self.r(json!(["info", title, text]));
    }
    fn pick_file(&mut self, title: &str, filetypes: &[(&str, &str)]) -> Option<String> {
        let a = self.ans.pick_file.pop_front().unwrap_or(json!(""));
        self.r(json!(["pick_file", title, filetypes, a]));
        a.as_str().map(String::from)
    }
    fn pick_files(&mut self, title: &str, filetypes: &[(&str, &str)]) -> Vec<String> {
        let a = self.ans.pick_files.pop_front().unwrap_or(json!([]));
        self.r(json!(["pick_files", title, filetypes, a]));
        a.as_array().map(|x| x.iter().map(pstr).collect()).unwrap_or_default()
    }
    fn open_url(&mut self, url: &str) -> Result<(), String> {
        self.r(json!(["open_url", url]));
        match &self.ans.open_url {
            V::String(s) => Err(s.clone()),
            _ => Ok(()),
        }
    }
    fn open_compare(&mut self, dir: &str, name: &str) -> Result<(), String> {
        self.r(json!(["open_compare", dir, name]));
        match &self.ans.open_compare {
            V::String(s) => Err(s.clone()),
            _ => Ok(()),
        }
    }
    fn after(&mut self, ms: u64, t: Timer) -> u64 {
        self.next_id += 1;
        let id = self.next_id;
        self.timers.push((id, t));
        self.r(json!(["after", ms, timer_name(t), id]));
        id
    }
    fn after_cancel(&mut self, id: u64) {
        self.timers.retain(|x| x.0 != id);
        self.r(json!(["after_cancel", id]));
    }
    fn spawn(&mut self, job: Job) {
        self.r(json!(["spawn", self.hold]));
        if self.hold {
            self.held.push(job);
        } else {
            job(&Q(self.queue.clone()));
        }
    }
    fn forget_row(&mut self, g: Option<&Game>) {
        self.r(json!(["forget_row", gname(g)]));
    }
    fn dlss_reread(&mut self, g: Option<&Game>) {
        self.r(json!(["dlss_reread", gname(g)]));
    }
    fn remember_library(&mut self) {
        self.r(json!(["remember_library"]));
    }
    fn watch_refresh(&mut self) {
        self.r(json!(["watch_refresh"]));
    }
    fn check_stale(&mut self) {
        self.r(json!(["check_stale"]));
    }
    fn watch_on(&mut self) -> bool {
        self.r(json!(["watch_on", self.ans.watch_on]));
        self.ans.watch_on
    }
    fn is_running(&mut self, _g: &Game) -> bool {
        self.ans.running
    }
    fn offer_crash_report(&mut self) {
        self.r(json!(["offer_crash_report"]));
    }
    fn remember_plan(&mut self, g: &Game, plan: &[String], tried: &[String]) {
        self.r(json!(["remember_plan", g.name.to_string(), plan, tried]));
    }
}

// ------------------------------------------------------------ the snapshot

const KEYS: [&str; 51] = [
    "bits", "exe", "route", "api", "opti_proxy", "provider", "reshade_proxy", "renodx", "dlssnr", "dlss", "keep_dlss",
    "dlssd", "workres", "preset", "hdr", "nr_preset", "nr_style", "nr_passes", "fg", "feeder", "feed_helper",
    "opti_build", "own_fg", "own_fg_forget", "dxvk", "mfg", "overlay_key", "vr", "remix_swap", "gpu_pref", "target_fps",
    "probe", "nr_off", "hud_untouched", "vr_headset", "fps_cap", "highlight_protect", "hp_strength",
    "hp_threshold", "look_tone", "look_skin", "look_mask", "launch_args",
    "fov_scale", "fov_preset", "fov_passes", "fov_foveated", "own_dlssnr", "own_optiscaler", "own_reshade", "own_feeder",
];

fn res<T: Into<V>>(r: PyResult<T>) -> V {
    match r {
        Ok(x) => x.into(),
        Err(e) => err_j(&e),
    }
}

fn game_j(g: &Game) -> V {
    let j = |x: &dlss5_core::py::json::J| dlss5_core::py::json::to_serde(x);
    json!({"name": g.name.to_string(), "dir": g.install_dir(), "exe": g.exe, "api": j(&g.api), "api_why": j(&g.api_why),
           "bitness": j(&g.bitness), "cands": g.candidates, "warn": j(&g.exe_warning)})
}

fn pairs(p: &[(String, String)]) -> V {
    V::Array(p.iter().map(|(a, b)| json!([a, b])).collect())
}

fn entry_j(e: &cg::Entry) -> V {
    let mut m = Map::new();
    let mut put = |k: &str, v: Option<V>| {
        if let Some(v) = v {
            m.insert(k.into(), v);
        }
    };
    put("ac", e.ac.clone());
    put("reengine", e.reengine.clone());
    put("shared", e.shared.clone());
    put("dxvk", e.dxvk.map(V::from));
    put("ok", e.ok.clone());
    put("seen", e.seen.clone().map(|s| json!(s)));
    put("mfg", e.mfg.map(V::from));
    put("renodx_local", e.renodx_local.as_ref().map(|r| {
        let mut o = Map::new();
        for (k, p) in r {
            o.insert(if *k { "True".into() } else { "False".into() }, json!(p));
        }
        V::Object(o)
    }));
    put("own_fg", e.own_fg.clone());
    put("stopped", e.stopped.clone().map(V::from));
    put("dlss_beside", e.dlss_beside.map(V::from));
    put("manifest", e.manifest.clone());
    put("installed_opt", e.installed_opt.as_ref().map(|o| o.as_ref().map(dlss5_installbase::Options::to_json).unwrap_or(V::Null)));
    for (k, v) in &e.x30 {
        m.insert(k.clone(), v.clone());
    }
    V::Object(m)
}

fn snapshot(c: &mut GameControl, running: bool) -> V {
    let mut q = Map::new();
    for k in KEYS {
        let shown = res(c.shown_setting(k));
        let changed = res(c.changed(k));
        let choices = res(c.choices(k).map(|l| V::Array(l.into_iter().map(|(v, s)| json!([v, s])).collect())));
        let auto = json!(c.auto_says(k));
        q.insert(k.into(), json!([shown, changed, choices, auto]));
    }
    let mut labels = Map::new();
    for o in c.support.as_ref().map(|s| cg::items(at(s, "options"))).unwrap_or_default() {
        let o = pstr(&o);
        labels.insert(o.clone(), res(c.route_label(&o)));
    }
    let route = c.route.clone();
    let mut fit = Map::new();
    for (o, (u, n)) in &c.route_fit {
        fit.insert(o.clone(), json!([u, n]));
    }
    let mut noted: Vec<String> = c.noted_routes.iter().cloned().collect();
    noted.sort();
    // in the Python dict's order: several of these ask the core
    let mut head = Map::new();
    head.insert("q".into(), V::Object(q));
    head.insert("labels".into(), V::Object(labels));
    head.insert("level".into(), json!(c.level(None)));
    head.insert("has_rr".into(), json!(c.has_rr()));
    head.insert("work_applies".into(), json!(c.work_applies(None)));
    head.insert("overlay_key".into(), res(c.overlay_key()));
    head.insert("target".into(), json!(c.target()));
    head.insert("profile_names".into(), json!(c.profile_names()));
    head.insert("game_class".into(), json!(c.game_class()));
    head.insert("opts".into(), res(c.opts(None).map(|o| o.to_json())));
    head.insert("measured_for".into(), c.measured_for(&route));
    head.insert("waiting".into(), json!(cg::waiting_verdict(c.last_diag.as_ref())));
    head.insert("rest_routes".into(), json!(c.rest_routes()));
    head.insert("rest_offer".into(), res(c.rest_offer()));
    head.insert("work_area_offer".into(), res(c.work_area_offer()));
    head.insert("compare_in_result".into(), res(c.compare_in_result()));
    head.insert("worked_offer".into(), res(c.worked_offer().map(|o| o.map(|(t, n, of)| json!([t, n, of])).unwrap_or(V::Null))));
    head.insert("clip_offer".into(), json!(c.clip_offer(running)));
    let mut worked = Map::new();
    for (r, (p, n, of)) in &c.worked {
        worked.insert(r.clone(), json!([p, n, of]));
    }
    head.insert("worked".into(), V::Object(worked));
    head.insert("clipping".into(), json!(c.clipping));
    let mut out = json!({
        "game": c.game.as_ref().map(game_j), "route": route, "settings": V::Object(c.settings.clone()),
        "notes": pairs(&c.notes), "result": c.result, "steps": pairs(&c.steps),
        "progress": c.progress.as_ref().map(|(a, b)| json!([a, b])), "action": c.action, "busy": c.busy,
        "entering": c.entering, "launching": c.launching, "profile": c.profile,
        "profile_extra": c.profile_extra.as_ref().map(dlss5_installbase::Options::to_json), "feeder_tags": c.feeder_tags.iter().map(|(t, p)| json!([t, p])).collect::<Vec<_>>(),
        "catalog": c.catalog, "seen_exe": c.seen_exe, "target_fps": c.target_fps, "verdicts": V::Object(c.verdicts.clone()),
        "plans": c.plans, "sm": c.sm, "why_full": c.why_full, "tier_full": c.tier_full,
        "job_game": c.job_game.as_ref().map(|g| g.name.to_string()), "pass_plan": c.pass_plan.as_ref().map(|(a, b)| json!([a, b])),
        "stop": c.stop_flag(), "community": c.community, "others": c.others.as_ref().map(|r| r.iter().map(|(a, b, n)| json!([a, b, n])).collect::<Vec<_>>()),
        "others_for": c.others_for, "tune": c.tune, "measured": c.measured, "measured_rows": c.measured_rows,
        "card_measured": c.card_measured, "last_diag": c.last_diag, "last_crash": c.last_crash, "noted": noted,
        "f10_said": c.f10_said.as_ref().map(|(a, b)| json!([a, b])), "support": c.support, "route_fit": fit,
        "entry": c.entry.as_ref().map(entry_j), "watcher": c.watcher,
    });
    // 3.0
    out["bench"] = c.bench.clone().unwrap_or(V::Null);
    out["builtin_ok"] = json!(c.builtin_ok);
    out["crash_guard"] = json!(c.crash_guard);
    out["probe_view"] = c.probe_view().unwrap_or(V::Null);
    out["bench_view"] = c.bench_view().unwrap_or(V::Null);
    out["bench_offer"] = res(c.bench_offer());
    out["community_line"] = c.community_line().unwrap_or(V::Null);
    out["site_url"] = json!(c.site_url());
    out["repair_offer"] = json!(c.repair_offer());
    out["rollback_offer"] = json!(c.rollback_offer());
    out["crash_offer_text"] = json!(c.crash_offer_text());
    out["share_offer"] = json!(c.share_offer());
    out["alt_proxy_offer"] = json!(c.alt_proxy_offer());
    out["alt_proxy_name"] = json!(c.alt_proxy_name());
    out["adapters_view"] = match c.adapters_view() {
        Some((rows, why)) => json!({"cards": rows.iter().map(|r| json!([r.0, r.1, r.2])).collect::<Vec<_>>(), "why": why}),
        None => V::Null,
    };
    out["untried_line"] = json!(c.untried_line());
    let mut ov = Map::new();
    for k in cg::v30::OWN_ROWS {
        ov.insert(k.into(), json!(c.own_value(k)));
    }
    out["own_value"] = V::Object(ov);
    out["launch_args"] = json!(c.launch_args());
    out["settings_code"] = json!(c.settings_code());
    let mut gc = Map::new();
    for k in cg::v30::RESET_GROUP_NAMES {
        gc.insert(k.into(), res(c.group_changed(k)));
    }
    out["group_changed"] = V::Object(gc);
    let mut on = Map::new();
    for k in ["opti_build", "nr_preset", "preset", "nr_passes", "fps_cap"] {
        on.insert(k.into(), json!(c.option_note(k)));
    }
    out["option_note"] = V::Object(on);
    for (k, x) in head {
        out[k] = x;
    }
    out
}

// ------------------------------------------------------------ the script

/// At most this many timers fire per drain: a timer that keeps itself
/// going (a benchmark never answered) would never let a step end.
const TIMERS_PER_DRAIN: usize = 25;

fn drain(c: &mut GameControl, v: &mut Fake) {
    let mut fired = 0;
    loop {
        let m = v.queue.lock().unwrap().pop_front();
        if let Some(m) = m {
            let kind = m.kind();
            v.r(json!(["msg", kind]));
            if let Err(e) = cg::pump(c, v, m, "LOG") {
                v.r(json!(["handler_error", kind, e.cls]));
            }
            continue;
        }
        if v.timers.is_empty() || fired >= TIMERS_PER_DRAIN {
            break;
        }
        fired += 1;
        let (id, t) = v.timers.remove(0);
        v.r(json!(["timer", id, timer_name(t)]));
        c.timer(v, t);
    }
}

fn s(a: &[V], i: usize) -> String {
    a.get(i).map(pstr).unwrap_or_default()
}

fn run(req: &V) -> V {
    // the standalone add-on's own log lives under LOCALAPPDATA: a question
    // may move it into its scratch folder
    let saved = std::env::var_os("LOCALAPPDATA");
    if let Some(l) = req["lad"].as_str() {
        std::env::set_var("LOCALAPPDATA", l);
    }
    let out = run_script(req);
    match saved {
        Some(s) => std::env::set_var("LOCALAPPDATA", s),
        None => std::env::remove_var("LOCALAPPDATA"),
    }
    out
}

fn run_script(req: &V) -> V {
    let rec: Rec = Arc::new(Mutex::new(vec![]));
    let mut answers = HashMap::new();
    if let Some(o) = req["core"].as_object() {
        for (k, v) in o {
            answers.insert(k.clone(), (v.as_array().cloned().unwrap_or_default(), 0usize));
        }
    }
    let core = Arc::new(Scripted { answers: Mutex::new(answers), rec: rec.clone() });
    let va = &req["view"];
    let dq = |k: &str| -> VecDeque<V> { va[k].as_array().cloned().unwrap_or_default().into() };
    let mut v = Fake {
        rec: rec.clone(),
        ans: Answers {
            ask: dq("ask").into_iter().map(|x| x.as_bool().unwrap_or(true)).collect(),
            ask_text: dq("ask_text"),
            pick_file: dq("pick_file"),
            pick_files: dq("pick_files"),
            watch_on: va["watch_on"].as_bool().unwrap_or(false),
            running: cg::truthy(&va["running"]),
            paint_progress: va["paint_progress"].as_bool().unwrap_or(false),
            open_compare: va["open_compare"].clone(),
            open_url: va["open_url"].clone(),
        },
        queue: Arc::new(Mutex::new(VecDeque::new())),
        held: vec![],
        hold: false,
        timers: vec![],
        next_id: 0,
    };
    let mut games: Vec<Game> = req["games"].as_array().cloned().unwrap_or_default().iter().map(game_of).collect();
    let mut snaps = vec![];
    let mut c = match GameControl::new(core) {
        Ok(c) => c,
        Err(e) => return json!({"init": err_j(&e), "rec": *rec.lock().unwrap()}),
    };
    let init = &req["init"];
    c.sm = init["sm"].as_i64();
    c.busy = init["busy"].as_bool().unwrap_or(false);
    if let Some(o) = init["verdicts"].as_object() {
        c.verdicts = o.clone();
    }
    if !init["plans"].is_null() {
        c.plans = init["plans"].clone();
    }
    for step in req["steps"].as_array().cloned().unwrap_or_default() {
        let a = step.as_array().cloned().unwrap_or_default();
        v.r(json!(["step", step]));
        let op = s(&a, 0);
        let gi = |i: usize| a.get(i).and_then(|x| x.as_u64()).unwrap_or(0) as usize;
        let r: PyResult<()> = match op.as_str() {
            "enter" => {
                let g = games[gi(1)].clone();
                c.enter_game(&mut v, g)
            }
            "set" => c.set_setting(&mut v, &s(&a, 1), a.get(2).cloned().unwrap_or(V::Null)),
            "route" => c.apply_route(&mut v, &s(&a, 1)),
            "api" => c.set_api(&mut v, &s(&a, 1)),
            "bits" => c.set_bitness(&mut v, a.get(1).cloned().unwrap_or(V::Null)),
            "exe" => c.set_exe(&mut v, &s(&a, 1)),
            "reset" => c.reset_settings(&mut v),
            "install" => c.install(&mut v),
            "autopilot" => {
                let routes = a.get(1).and_then(|x| x.as_array()).map(|l| l.iter().map(pstr).collect());
                c.autopilot(&mut v, routes, a.get(2).and_then(|x| x.as_bool()).unwrap_or(true))
            }
            "stop" => {
                c.stop_autopilot(&mut v);
                Ok(())
            }
            "uninstall" => c.uninstall(&mut v),
            "start" => c.start_game(&mut v),
            "preview" => c.preview(&mut v),
            "versions" => c.check_versions(&mut v),
            "compare" => {
                c.compare(&mut v);
                Ok(())
            }
            "folder" => c.open_folder(&mut v),
            "pick_renodx" => c.pick_renodx(&mut v),
            "pick_own_fg" => c.pick_own_fg(&mut v),
            "forget_own_fg" => c.forget_own_fg(&mut v),
            "load_profile" => c.load_profile(&mut v, &s(&a, 1)),
            "save_profile" => c.save_profile(&mut v),
            "delete_profile" => c.delete_profile(&mut v),
            "diagnose" => {
                c.diagnose(&mut v);
                Ok(())
            }
            "apply_tune" => c.apply_tune(&mut v),
            "rest" => c.autopilot_rest(&mut v),
            "work_area" => c.try_work_area(&mut v),
            "share" => c.share_result(&mut v),
            "worked" => c.apply_worked(&mut v),
            "clip" => {
                c.record_clip(&mut v);
                Ok(())
            }
            "use_seen" => c.use_seen_exe(&mut v),
            "bench" => c.run_benchmark(&mut v),
            "bench_cancel" => {
                c.cancel_benchmark(&mut v);
                Ok(())
            }
            "card" => {
                c.make_card(&mut v);
                Ok(())
            }
            "copy_code" => {
                c.copy_code(&mut v);
                Ok(())
            }
            "steam" => {
                c.steam_shortcut(&mut v);
                Ok(())
            }
            "copy_launch" => {
                c.copy_launch(&mut v, a.get(1).and_then(|x| x.as_str()).unwrap_or(""));
                Ok(())
            }
            "paste_code" => c.paste_code(&mut v, a.get(1).and_then(|x| x.as_str()).map(String::from)),
            "site" => {
                c.open_site(&mut v);
                Ok(())
            }
            "pick_own" => c.pick_own(&mut v, a.get(1).and_then(|x| x.as_str()).unwrap_or("")),
            "clear_own" => {
                c.clear_own(&mut v, a.get(1).and_then(|x| x.as_str()).unwrap_or(""));
                Ok(())
            }
            "alt_proxy" => c.use_alt_proxy(&mut v),
            "repair" => {
                c.repair(&mut v);
                Ok(())
            }
            "rollback" => {
                c.rollback(&mut v);
                Ok(())
            }
            "nr_off_install" => c.install_nr_off(&mut v),
            "launch_args" => {
                c.edit_launch_args(&mut v);
                Ok(())
            }
            "reset_group" => c.reset_group(&mut v, &s(&a, 1)),
            "result" => {
                c.result = a.get(1).cloned().filter(|x| !x.is_null());
                Ok(())
            }
            "busy" => {
                c.busy = a.get(1).and_then(|x| x.as_bool()).unwrap_or(false);
                Ok(())
            }
            "post_prog" => {
                v.queue.lock().unwrap().push_back(Msg::Prog(a.get(1).cloned().unwrap_or(V::Null), a.get(2).cloned().unwrap_or(V::Null)));
                Ok(())
            }
            "hold" => {
                v.hold = a.get(1).and_then(|x| x.as_bool()).unwrap_or(false);
                Ok(())
            }
            "release" => {
                let jobs: Vec<Job> = std::mem::take(&mut v.held);
                for j in jobs {
                    j(&Q(v.queue.clone()));
                }
                Ok(())
            }
            "fns" => {
                // the module functions ctl_watch also reads
                let g = games[gi(1)].clone();
                let crash = a.get(2).cloned().unwrap_or(V::Null);
                let d = g.install_dir();
                let co: &dyn Core = &*c.core;
                let mut rep = a.get(3).cloned().filter(|x| !x.is_null());
                let said = cg::note_closing_fault(rep.as_mut(), &crash);
                v.r(json!(["fns", {
                    "epoch": cg::event_epoch(&cg::txt(at(&crash, "when"))),
                    "last": cg::last_log_write(co, &d), "start": cg::session_start(&d),
                    "this": cg::crash_is_this_session(co, &crash, &d), "folder": cg::fault_in_this_folder(&crash, &d),
                    "closing": res(cg::fault_while_closing(co, &d, &crash)), "counts": res(cg::crash_counts(co, &crash, &d)),
                    "waiting": cg::waiting_verdict(rep.as_ref()), "crashed": cg::crashed_waiting(&cg::txt(at(&crash, "module"))),
                    "note": said, "rep": rep, "stopped": cg::stopped_reason(co, Some(&g)),
                    "seen": dlss5_ctl_game_seen(co, &g),
                }]));
                Ok(())
            }
            other => Err(PyErr::new("UnknownStep", other)),
        };
        if let Err(e) = r {
            v.r(json!(["raised", e.cls]));
        }
        drain(&mut c, &mut v);
        // the app's library holds the same game the controller mutated
        if let Some(g) = &c.game {
            for x in games.iter_mut() {
                if x.id == g.id {
                    *x = g.clone();
                }
            }
        }
        let running = v.ans.running;
        snaps.push(snapshot(&mut c, running));
    }
    let r = rec.lock().unwrap().clone();
    json!({"rec": r, "snaps": snaps})
}

fn dlss5_ctl_game_seen(co: &dyn Core, g: &Game) -> V {
    json!(cg::seen_other_exe_for(co, Some(g)))
}

fn main() {
    probe::serve(|op, req| match op {
        "script" => Some(probe::ok(run(req))),
        "fns" => Some(probe::ok(json!({
            "first_sentence": cg::first_sentence(req["text"].as_str().unwrap_or(""), req["limit"].as_u64().unwrap_or(130) as usize),
            "epoch": cg::event_epoch(req["text"].as_str().unwrap_or("")),
            "api_label": cg::api_label(req["text"].as_str().unwrap_or("")),
            "rows": cg::route_rows(&req["entry"]).map(|r| r.into_iter().map(|(a, b, n)| json!([a, b, n])).collect::<Vec<_>>()),
            "session_start": cg::session_start(req["dir"].as_str().unwrap_or("")),
        }))),
        _ => None,
    });
}
