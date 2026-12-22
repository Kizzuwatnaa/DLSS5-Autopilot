//! GameControl's state, entering a game, routes, settings, choices and the
//! install contract (opts).

use std::collections::HashSet;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::Arc;

use dlss5_core::py;
use dlss5_core::py::json as pyjson;
use dlss5_dlss as dlss;
use dlss5_installbase::Options;
use serde_json::{json, Map};

use crate::*;

/// What the page read once when the game was entered (the Python's
/// `self.entry` dict). None in a field = the key is absent.
#[derive(Clone, Debug, Default)]
pub struct Entry {
    pub ac: Option<V>,
    pub reengine: Option<V>,
    pub shared: Option<V>,
    pub dxvk: Option<bool>,
    pub ok: Option<V>,
    pub seen: Option<Option<String>>,
    pub mfg: Option<bool>,
    /// {False: path, True: path} in insertion order
    pub renodx_local: Option<Vec<(bool, Option<String>)>>,
    pub own_fg: Option<V>,
    pub stopped: Option<String>,
    pub dlss_beside: Option<bool>,
    pub manifest: Option<V>,
    pub installed_opt: Option<Option<Options>>,
    /// 3.0's reads (ctl_game._entry_reads_30): builtin_nr, cheeky, updated,
    /// worked, crash, probe, bench, launch_args - keys as the dict holds them
    pub x30: Map<String, V>,
}

pub struct GameControl {
    pub core: CoreRef,
    pub game: Option<Game>,
    pub support: Option<V>,
    pub route: String,
    pub route_fit: Vec<(String, (bool, String))>,
    pub notes: Vec<(String, String)>,
    pub catalog: V,
    pub feeder_tags: Vec<(String, bool)>,
    pub entering: bool,
    pub action: String,
    pub progress: Option<(V, V)>,
    pub result: Option<V>,
    pub steps: Vec<(String, String)>,
    pub seen_exe: Option<String>,
    pub profile: String,
    pub profile_extra: Option<Options>,
    pub auto_stop: Arc<AtomicBool>,
    pub community: Option<V>,
    pub watcher: bool,
    pub noted_routes: HashSet<String>,
    pub f10_said: Option<(String, String)>,
    pub why_full: String,
    pub tier_full: String,
    pub settings: Map<String, V>,
    pub target_fps: V,
    pub job_game: Option<Game>,
    pub prog_job: Option<u64>,
    pub seed_from_record: bool,
    pub route_notes: Vec<(String, String)>,
    pub defaults_for: Option<(Option<u64>, Map<String, V>)>,
    pub last_diag: Option<V>,
    pub last_crash: Option<V>,
    pub tune: Option<V>,
    pub measured: Option<V>,
    pub measured_rows: Option<V>,
    pub card_measured: Option<V>,
    /// None until the first enter_game (the attribute did not exist)
    pub entry: Option<Entry>,
    pub pass_plan: Option<(Vec<String>, Vec<String>)>,
    pub launching: bool,
    pub others: Option<Vec<(String, i64, i64)>>,
    /// (install dir, routes): community.untried_routes of the last fetch
    pub untried: Option<(String, Vec<String>)>,
    /// {exe, lower case: address} from the site's index, once per window
    pub slugs: Option<Map<String, V>>,
    pub others_for: String,
    /// route -> (page settings, agreeing, of): "apply what worked (n of m)"
    pub worked: Vec<(String, (V, V, V))>,
    /// a 'record before/after' clip is being made
    pub clipping: bool,
    // ---- shared with the other controllers (the App's own fields)
    pub busy: bool,
    /// LibraryControl.verdicts: install_dir -> {"ok", "said", "fps"}
    pub verdicts: Map<String, V>,
    /// LibraryControl.plans: install_dir -> {"routes", ...}
    pub plans: V,
    /// LibraryControl.sm (the card's sm, read once)
    pub sm: Option<i64>,
    /// 3.0: the benchmark asked of this game ({"since", "state", "result", "why"})
    pub bench: Option<V>,
    pub bench_job: Option<u64>,
    /// the built-in DLSS 5 question answered; crash protection's reinstall
    pub builtin_ok: bool,
    pub crash_guard: bool,
}

// ---- small readers over a Game

pub(crate) fn jv(j: &pyjson::J) -> V {
    pyjson::to_serde(j)
}

pub(crate) fn api_of(g: &Game) -> String {
    match jv(&g.api) {
        V::String(s) => s,
        other => pstr(&other),
    }
}

pub(crate) fn bits_eq(g: &Game, n: i64) -> bool {
    py::val::eq(&jv(&g.bitness), &json!(n))
}

pub(crate) fn exe_name(g: &Game) -> String {
    g.exe.as_deref().map(py::path::name).unwrap_or_default()
}

pub(crate) fn same(a: Option<&Game>, b: Option<&Game>) -> bool {
    match (a, b) {
        (Some(x), Some(y)) => x.id == y.id,
        _ => false,
    }
}

pub(crate) fn sl(v: &V) -> Vec<String> {
    items(v).iter().map(pstr).collect()
}

/// v in container (list equality, dict keys, substring of a str)
pub(crate) fn contains(container: &V, x: &str) -> bool {
    match container {
        V::String(s) => s.contains(x),
        V::Array(a) => a.iter().any(|e| e.as_str() == Some(x)),
        V::Object(o) => o.contains_key(x),
        _ => false,
    }
}

pub(crate) fn veq(a: Option<&V>, b: &V) -> bool {
    match a {
        Some(x) => py::val::eq(x, b),
        None => b.is_null(),
    }
}


pub(crate) fn sup_options(sup: Option<&V>) -> Vec<String> {
    sup.map(|s| sl(at(s, "options"))).unwrap_or_default()
}

impl GameControl {
    pub fn new(core: CoreRef) -> PyResult<GameControl> {
        let mut c = GameControl {
            core,
            game: None,
            support: None,
            route: String::new(),
            route_fit: vec![],
            notes: vec![],
            catalog: json!({}),
            feeder_tags: vec![],
            entering: false,
            action: String::new(),
            progress: None,
            result: None,
            steps: vec![],
            seen_exe: None,
            profile: "(none)".into(),
            profile_extra: None,
            auto_stop: Arc::new(AtomicBool::new(false)),
            community: None,
            watcher: false,
            noted_routes: HashSet::new(),
            f10_said: None,
            why_full: String::new(),
            tier_full: String::new(),
            settings: Map::new(),
            target_fps: V::Null,
            job_game: None,
            prog_job: None,
            seed_from_record: false,
            route_notes: vec![],
            defaults_for: None,
            last_diag: None,
            last_crash: None,
            tune: None,
            measured: None,
            measured_rows: None,
            card_measured: None,
            entry: None,
            pass_plan: None,
            launching: false,
            others: None,
            untried: None,
            slugs: None,
            others_for: String::new(),
            worked: vec![],
            clipping: false,
            busy: false,
            verdicts: Map::new(),
            plans: json!({}),
            sm: None,
            bench: None,
            bench_job: None,
            builtin_ok: false,
            crash_guard: false,
        };
        let t = c.c("prefs.get", vec![json!("target_fps")])?;
        c.target_fps = if truthy(&t) { t } else { json!("") };
        c.forget_last_session();
        Ok(c)
    }

    pub(crate) fn c(&self, name: &str, args: Vec<V>) -> PyResult<V> {
        self.core.call(name, args)
    }

    pub(crate) fn entry_or_empty(&self) -> Entry {
        self.entry.clone().unwrap_or_default()
    }

    /// str(x or ""), for the opti_build setting.
    fn opti_build_setting(&self, x: Option<&V>) -> String {
        match x {
            Some(b) if truthy(b) => pstr(b),
            _ => String::new(),
        }
    }

    /// sm_() where only a shared borrow is at hand: the cached value, else
    /// gpu.detect asked again (it caches on its side).
    fn sm_ro(&self) -> Option<i64> {
        if self.sm.is_some() {
            return self.sm;
        }
        match self.c("gpu.detect", vec![]) {
            Ok(V::Array(a)) if a.len() == 2 => a[1].as_i64(),
            _ => None,
        }
    }

    /// LibraryControl._sm: the card's sm, read once it is known.
    pub fn sm_(&mut self) -> Option<i64> {
        if self.sm.is_none() {
            self.sm = match self.c("gpu.detect", vec![]) {
                Ok(V::Array(a)) if a.len() == 2 => a[1].as_i64(),
                _ => None,
            };
        }
        self.sm
    }

    // ================================================================ state
    /// The last answer and the fault it read, once the folder changed.
    pub fn forget_diagnosis(&mut self) {
        self.last_diag = None;
        self.last_crash = None;
    }

    pub(crate) fn forget_last_session(&mut self) {
        self.last_diag = None;
        self.last_crash = None;
        self.tune = None;
        self.measured = None;
        self.measured_rows = None;
        self.card_measured = None;
        self.noted_routes.clear();
        self.worked.clear();
        self.result = None;
        self.seen_exe = None;
        self.bench = None;
        self.bench_job = None;
        self.builtin_ok = false;
        self.crash_guard = false;
    }

    pub fn default_settings(&self, g: &Game) -> Map<String, V> {
        let swapped = (|| -> PyResult<bool> {
            let prev = or_dict(self.c("installer._previous_manifest", vec![json!(g.install_dir())])?);
            Ok(truthy(&dget(&or_dict(dget(&prev, "components")?), "remix_runtime")?))
        })()
        .unwrap_or(false);
        let mut m = Map::new();
        for (k, v) in [
            ("provider", json!(3)),
            ("renodx", json!(AUTO)),
            ("dlssnr", json!(AUTO)),
            ("dlss", json!(AUTO)),
            ("dlssd", json!(DLSSD_KEEP)),
            ("keep_dlss", json!(true)),
            ("workres", json!(100)),
            ("preset", json!(0)),
            ("hdr", json!(-1)),
            ("nr_preset", json!(0)),
            ("nr_style", json!(0)),
            ("nr_passes", json!(0)),
            ("fg", json!(false)),
            ("feeder", json!("stable")),
            ("opti_build", json!("")),
            ("dxvk", json!(false)),
            ("mfg", json!(false)),
            ("vr", json!(false)),
            ("remix_swap", json!(swapped)),
            ("gpu_pref", json!(true)),
            ("feed_helper", json!(false)),
            ("opti_proxy", json!("")),
            ("reshade_proxy", json!("")),
            ("own_fg", json!("")),
            // 3.0: the in-game probe (on by default), the switches and the
            // look dials (-1: the component's own value)
            ("probe", json!(true)),
            ("nr_off", json!(false)),
            ("hud_untouched", json!(false)),
            ("vr_headset", json!(false)),
            ("fps_cap", json!(0)),
            ("fov_scale", json!(-1)),
            ("fov_preset", json!(-1)),
            ("fov_passes", json!(-1)),
            ("fov_foveated", json!(true)),
            ("highlight_protect", json!(false)),
            ("hp_strength", json!(-1)),
            ("hp_threshold", json!(-1)),
            ("look_tone", json!(-1)),
            ("look_skin", json!(-1)),
            ("look_mask", json!(-1)),
            ("own_dlssnr", json!("")),
            ("own_optiscaler", json!("")),
            ("own_reshade", json!("")),
            ("own_feeder", json!("")),
        ] {
            m.insert(k.into(), v);
        }
        m
    }

    /// default_settings for the game on the page, read once per entry.
    pub(crate) fn defaults(&mut self) -> Map<String, V> {
        let id = self.game.as_ref().map(|g| g.id);
        if let Some((gid, d)) = &self.defaults_for {
            if *gid == id {
                return d.clone();
            }
        }
        let d = match self.game.clone() {
            Some(g) => self.default_settings(&g),
            None => Map::new(),
        };
        self.defaults_for = Some((id, d.clone()));
        d
    }

    // ================================================================ entering a game
    pub fn enter_game(&mut self, v: &mut dyn View, g: Game) -> PyResult<()> {
        if !same(self.game.as_ref(), Some(&g)) {
            self.drop_bench_timer(v);
            self.forget_last_session();
            self.settings = self.default_settings(&g);
            self.profile = "(none)".into();
            self.profile_extra = None;
            // A game that is installed opens on what it was installed with,
            // once per entry.
            self.seed_from_record = true;
        }
        self.game = Some(g.clone());
        self.defaults_for = None;
        self.support = None;
        self.entry = Some(Entry::default());
        self.entering = true;
        self.watch_this_game(Some(&g));
        let sm = self.sm_();
        let core = self.core.clone();
        v.spawn(Box::new(move |post: &dyn Post| {
            let core = &*core;
            let r = (|| -> PyResult<Msg> {
                let drv = core.call("gpu.driver_version", vec![])?;
                let shared = core.call("community.cached", vec![])?;
                let sup = core.call(
                    "dlss.detect",
                    vec![
                        json!(g.install_dir()),
                        json!(g.folder),
                        jv(&g.api),
                        if g.bitness.truthy() { jv(&g.bitness) } else { json!(0) },
                        json!(sm),
                        json!({"driver": drv, "shared": shared, "exe": g.exe}),
                    ],
                )?;
                let mut fit: Vec<(String, (bool, String))> = vec![];
                let api = api_of(&g);
                for o in sl(at(&sup, "options")) {
                    let f = dlss::fit(&o, Some(&api), truthy(at(&sup, "native_dlss")), sm, &txt(at(&sup, "upscaler")));
                    if let Some(x) = fit.iter_mut().find(|x| x.0 == o) {
                        x.1 = f;
                    } else {
                        fit.push((o, f));
                    }
                }
                let ac = core.call("anticheat.detect", vec![json!(g.install_dir()), json!(g.folder)])?;
                let reengine = if txt(at(&sup, "recommended")) != dlss::REMIX {
                    core.call("reengine.detected", vec![json!(g.install_dir())])?
                } else {
                    json!(false)
                };
                let shared = core.call("games._recorded_exe", vec![json!(g.install_dir())])?;
                let dxvk = truthy(&core.call("installer.wants_dxvk", vec![gj(&g)])?);
                let ok = core.call("installer.check_supported", vec![gj(&g)])?;
                let seen = seen_other_exe_for(core, Some(&g));
                let mut extra = entry_reads(core, &g, sm);
                extra.x30 = crate::v30::entry_reads_30(core, &g, &sup);
                extra.ac = Some(ac);
                extra.reengine = Some(reengine);
                extra.shared = Some(shared);
                extra.dxvk = Some(dxvk);
                extra.ok = Some(ok);
                extra.seen = Some(seen);
                Ok(Msg::Entered { g: g.clone(), sup, fit, extra })
            })();
            match r {
                Ok(m) => post.post(m),
                Err(e) => {
                    let _ = core.call("log.exception", vec![json!(format!("reading {}", g.name))]);
                    post.post(Msg::EnterFail { g: g.clone(), text: tb(&e) });
                }
            }
        }));
        if !truthy(&self.catalog) {
            self.load_catalog(v);
        }
        Ok(())
    }

    pub(crate) fn on_entered(&mut self, v: &mut dyn View, g: Game, sup: V, fit: Vec<(String, (bool, String))>, extra: Entry) -> PyResult<()> {
        if !same(Some(&g), self.game.as_ref()) {
            return Ok(());
        }
        let g = self.game.clone().unwrap();
        self.entering = false;
        self.support = Some(sup.clone());
        self.route_fit = fit;
        self.entry = Some(extra.clone());
        self.defaults_for = None;
        // the last benchmark this game ran, unless one asked for now waits
        if !self.bench.as_ref().map(|b| truthy(at(b, "since"))).unwrap_or(false) {
            let b = extra.x30.get("bench").cloned().unwrap_or(V::Null);
            self.bench = if b.is_null() { None } else { Some(b) };
        }
        self.bench_on_entry(v);
        self.builtin_ok = false;
        self.settings.insert("dxvk".into(), json!(extra.dxvk.unwrap_or(false)));
        self.seen_exe = extra.seen.clone().flatten();
        self.why_full = txt(at(&sup, "reason"));
        let tier = match self.c("gpu.no_dlss_here", vec![]) {
            // A GTX 16 is sm 75 and must not read "RTX 20/30 ... works"
            Ok(n) => {
                if truthy(&n) {
                    None
                } else {
                    dlss5_gpu::tier_note(self.sm_(), "")
                }
            }
            Err(_) => dlss5_gpu::tier_note(self.sm_(), ""),
        };
        self.tier_full = tier.unwrap_or("").to_string();
        v.write("", "");
        v.write(&format!("=== {} ===", g.name), "head");
        if extra.dxvk.unwrap_or(false) {
            let n = if g.exe.is_some() { exe_name(&g) } else { g.name.to_string() };
            v.write(&format!("> {n} closes itself when ReShade loads inside it - it runs through DXVK (Vulkan) instead, with ReShade as a Vulkan layer."), "ok");
        }
        let api = api_of(&g);
        if truthy(at(&sup, "native_dlss")) {
            let ev: Vec<String> = sl(at(&sup, "evidence")).into_iter().take(3).collect();
            v.write(&format!("> this game ships its own dlss ({})", ev.join(", ")), "ok");
        } else if truthy(at(&sup, "upscaler")) {
            let ev: Vec<String> = sl(at(&sup, "upscaler_evidence")).into_iter().take(2).collect();
            v.write(
                &format!(
                    "> no dlss, but the game ships {} ({}) - optiscaler can redirect those calls into dlss, then neural rendering",
                    pstr(at(&sup, "upscaler")).to_uppercase(),
                    ev.join(", ")
                ),
                "ok",
            );
        } else if ["DX11", "DX12", "Unknown"].contains(&api.as_str()) && bits_eq(&g, 64) {
            v.write(&format!("> no dlss files found under {} - the native and optiscaler routes need the game's own dlss. if this game does have dlss, use 'report a bug' under help and say where the nvngx_dlss.dll is.", g.folder), "warn");
        }
        if !self.why_full.is_empty() {
            // Moved by shared results: the whole reason (gate 2.0.6).
            let w = if truthy(at(&sup, "shared_from")) { self.why_full.clone() } else { first_sentence(&self.why_full, 130) };
            v.write(&format!("> {w}"), "");
        }
        if let Some(t) = tier {
            v.write(&format!("> {}", first_sentence(t, 130)), "");
        }
        self.gpu_note(v)?;
        let cands: Vec<String> = if !g.candidates.is_empty() { g.candidates.clone() } else { g.exe.clone().into_iter().collect() };
        if cands.len() > 1 {
            v.write(&format!("!! this folder has {} executables; selected {} - if the game launches a different one, change 'target exe' in settings", cands.len(), exe_name(&g)), "warn");
        }
        let ok0 = extra.ok.as_ref().map(|o| truthy(o.get(0).unwrap_or(&V::Null))).unwrap_or(true);
        if !ok0 && g.exe_warning.truthy() {
            v.open_settings();
        }
        let mut route = txt(at(&sup, "recommended"));
        let options = sup_options(Some(&sup));
        // The route and settings it was installed with, not the tool's pick
        // for a new install.
        let mut seed = if self.seed_from_record { extra.installed_opt.clone().flatten() } else { None };
        self.seed_from_record = false;
        if let Some(s) = &seed {
            if !options.contains(&s.path) {
                v.write(&format!("> installed on the {} route, which this game is not offered now - showing {route}", s.path), "warn");
                seed = None;
            }
        }
        if let Some(s) = &seed {
            route = s.path.clone();
        } else if let Some(p) = &self.profile_extra {
            if options.contains(&p.path) {
                route = p.path.clone();
            }
        }
        self.apply_route(v, &route)?;
        if let Some(s) = seed {
            let man = extra.manifest.clone().map(or_dict).unwrap_or_else(|| json!({}));
            self.settings_from(&s, Some(&man), false)?;
        }
        v.refresh("game", false);
        Ok(())
    }

    pub(crate) fn on_enterfail(&mut self, v: &mut dyn View, g: Game, text: String) {
        if !same(Some(&g), self.game.as_ref()) {
            return;
        }
        self.entering = false;
        v.write(&last_line(&text), "err");
        v.refresh("game", false);
    }

    pub(crate) fn gpu_note(&mut self, v: &mut dyn View) -> PyResult<()> {
        let card = match self.c("gpu.detect", vec![]) {
            Ok(V::Array(a)) if a.len() == 2 => a[0].clone(),
            _ => V::Null,
        };
        if truthy(&card) {
            // A card that is NVIDIA's and still cannot run DLSS (#770).
            let no = self.c("gpu.no_dlss_here", vec![])?;
            if truthy(&no) {
                v.write(&format!("!! {}", pstr(&no)), "warn");
            }
            return Ok(());
        }
        let vendor = self.c("gpu.other_vendor", vec![]).unwrap_or(V::Null);
        if vendor.as_str() == Some("AMD") {
            // A Radeon has its own route (amd, TheAutomatic's DLSSNR-AMD).
            let why = match self.c("gpu.amd_card", vec![]) {
                Ok(V::Array(a)) if a.len() == 2 => self.c("gpu.amd_refusal", vec![a[0].clone(), a[1].clone()]).unwrap_or(V::Null),
                _ => V::Null,
            };
            if truthy(&why) {
                v.write(&format!("!! {}", pstr(&why)), "warn");
            } else {
                v.write("> Radeon card: the amd route (TheAutomatic's DLSSNR-AMD) is the route here - pick it and press install", "head");
            }
            return Ok(());
        }
        v.write("!! no NVIDIA or Radeon card detected - none of the routes can run DLSS 5 on this graphics card", "warn");
        Ok(())
    }

    pub fn watch_this_game(&mut self, g: Option<&Game>) {
        let Some(g) = g else { return };
        let _ = (|| -> PyResult<()> {
            let man = or_dict(self.c("installer._previous_manifest", vec![json!(g.install_dir())])?);
            if !truthy(&man) {
                return Ok(());
            }
            if !self.watcher {
                self.c("watch.Recorder", vec![])?;
                self.watcher = true;
            }
            let files = py_list(&dget(&man, "files")?)?;
            let exe = txt(&dget(&man, "exe")?);
            self.c("watch.Recorder.add", vec![json!(g.install_dir()), V::Array(files), json!({"exe": exe})])?;
            Ok(())
        })();
    }

    // ================================================================ routes
    pub fn route_label(&self, o: &str) -> PyResult<String> {
        let (usable, _) = self.fit_of(o);
        let label = dlss::label(o).ok_or_else(|| PyErr::new("KeyError", py::repr::repr_str(o)))?;
        let label = label.split(" - ").next().unwrap_or("").to_string();
        if !usable {
            return Ok(format!("{label}  (not for this pc)"));
        }
        if let Some(s) = &self.support {
            if at(s, "recommended").as_str() == Some(o) {
                return Ok(format!("{label}  (recommended)"));
            }
        }
        Ok(label)
    }

    pub(crate) fn fit_of(&self, o: &str) -> (bool, String) {
        self.route_fit.iter().find(|x| x.0 == o).map(|x| x.1.clone()).unwrap_or((true, String::new()))
    }

    pub fn level(&self, route: Option<&str>) -> String {
        let Some(g) = &self.game else { return String::new() };
        let r = route.filter(|r| !r.is_empty()).unwrap_or(&self.route);
        match self.c("installer.reliability", vec![gj(g), json!(r)]) {
            Ok(V::Array(a)) if !a.is_empty() => pstr(&a[0]),
            _ => String::new(),
        }
    }

    /// Choose a route: its notes, and the settings it cannot use set back.
    pub fn apply_route(&mut self, v: &mut dyn View, path: &str) -> PyResult<()> {
        let g = self.game.clone();
        self.route = path.to_string();
        let (usable, note) = self.fit_of(path);
        let mut parts: Vec<(String, String)> = vec![];
        if let Some(g) = &g {
            if g.exe_warning.truthy() {
                parts.push(("warn".into(), dlss5_games::games::XBOX_EXE_CHOSEN.into()));
            }
        }
        if !usable {
            parts.push(("bad".into(), format!("not for this pc - {note}.")));
        }
        let foreign = match &g {
            Some(g) => match self.c("installer.other_ngx_hooks", vec![json!(g.install_dir()), json!(path)]) {
                Ok(x) => sl(&x),
                Err(_) => vec![],
            },
            None => vec![],
        };
        if let Some((_, lines)) = dlss::CONFLICTS.iter().find(|c| c.0 == path) {
            for (kind, line) in lines.iter() {
                if *kind == "folder" && !foreign.is_empty() {
                    let f: Vec<String> = foreign.iter().take(3).cloned().collect();
                    parts.push(("warn".into(), format!("{} in this folder - {line}", f.join(", "))));
                }
            }
        }
        let exe = match g.as_ref().and_then(|g| g.exe.as_deref()) {
            Some(e) => dlss::Exe::Path(e),
            None => dlss::Exe::None,
        };
        let api = g.as_ref().map(api_of).unwrap_or_default();
        for line in dlss::quirks(exe, Some(&api)) {
            parts.push(("warn".into(), line));
        }
        let warn = (|| -> PyResult<Option<String>> {
            let drv = self.c("gpu.driver_version", vec![])?;
            let offered = self.support.as_ref().map(|s| sl(at(s, "options")));
            Ok(dlss::driver_warning(path, drv.as_str(), offered.as_deref()))
        })()
        .unwrap_or(None);
        if let Some(w) = warn {
            if !w.is_empty() {
                parts.push(("driver".into(), first_sentence(&w, 150)));
            }
        }
        let entry = self.entry_or_empty();
        if let Some(ac) = &entry.ac {
            if !ac.is_null() && truthy(at(ac, "present")) {
                parts.push(("bad".into(), format!("{} is installed here ({}) - an online game's anti-cheat can refuse to start, remove the files or ban the account", pstr(at(ac, "summary")), pstr(at(ac, "found")))));
            }
        }
        if entry.reengine.as_ref().map(truthy).unwrap_or(false) {
            parts.push(("note".into(), "RE Engine (Capcom) game - REFramework goes in first so ReShade survives".into()));
        }
        if let (Some(shared), Some(g)) = (&entry.shared, &g) {
            if truthy(shared) && g.exe.is_some() && pstr(shared).to_lowercase() != exe_name(g).to_lowercase() {
                parts.push(("note".into(), format!("this folder is already set up for {}; both executables use the same files", pstr(shared))));
            }
        }
        if let Some(e) = g.as_ref().and_then(|g| g.emu) {
            parts.push(("note".into(), e.renderer_hint.to_string()));
        }
        self.route_notes = parts;
        // what this route cannot use goes back to its default
        for (k, d) in [("fg", json!(false)), ("dxvk", json!(false)), ("mfg", json!(false)), ("vr", json!(false)), ("feed_helper", json!(false)), ("remix_swap", json!(false)), ("own_fg", json!("")), ("dlssd", json!(DLSSD_KEEP))] {
            if !self.shown_setting(k)? {
                self.settings.insert(k.into(), d);
            }
        }
        for k in ["nr_off", "hud_untouched", "vr_headset", "highlight_protect"] {
            if !self.shown_setting(k)? {
                self.settings.insert(k.into(), json!(false));
            }
        }
        if !self.shown_setting("fps_cap")? {
            self.settings.insert("fps_cap".into(), json!(0));
        }
        if self.work_applies(None) {
            let wr = self.settings.get("workres").cloned().ok_or_else(|| PyErr::new("KeyError", "'workres'"))?;
            if path == dlss::OPTI {
                if veq(Some(&wr), &json!(100)) || py::val::lt(&wr, &json!(50))? {
                    self.settings.insert("workres".into(), json!(dlss5_optiscaler::NR_SCALE_DEFAULT));
                }
            } else if py::val::lt(&wr, &json!(50))? {
                self.settings.insert("workres".into(), json!(100));
            }
        } else {
            self.settings.insert("workres".into(), json!(100));
        }
        if let Some(g) = &g {
            if path == dlss::STANDALONE && self.c("reshade_ini.overlay_key_name", vec![])?.as_str() == Some("F10") {
                let k = (g.install_dir(), path.to_string());
                if self.f10_said.as_ref() != Some(&k) {
                    self.f10_said = Some(k);
                    v.write(F10_CLASH, "warn");
                }
            }
        }
        self.refresh_notes()?;
        if let Some(g) = &g {
            let rel = self.c("installer.reliability", vec![gj(g), json!(path)])?;
            let (level, why) = match &rel {
                V::Array(a) if a.len() == 2 => (pstr(&a[0]), pstr(&a[1])),
                _ => return Err(PyErr::new("ValueError", "not enough values to unpack")),
            };
            let label = dlss::label(path).ok_or_else(|| PyErr::new("KeyError", py::repr::repr_str(path)))?;
            v.write(&format!("> route: {label}  [{level}]"), "head");
            v.write(&format!("  {}", first_sentence(&why, 130)), "");
            if !usable {
                v.write(&format!("  !! not for this pc: {note}"), "warn");
            }
            let plan = (|| -> PyResult<String> {
                let o = self.opts(None)?;
                let p = self.c("installer.plan", vec![gj(g), o.to_json()])?;
                Ok(sl(&p).join(" -> "))
            })();
            if let Ok(p) = plan {
                v.write(&format!("  plan: {p}"), "");
            }
            if !self.noted_routes.contains(path) {
                self.noted_routes.insert(path.to_string());
                self.community_note(v);
                self.hdr_note(v, "");
            }
        }
        Ok(())
    }

    /// The notes on the page: what the route says, and before those what
    /// the current settings put at risk (#225, #214).
    pub(crate) fn refresh_notes(&mut self) -> PyResult<()> {
        let mut mine: Vec<(String, String)> = vec![];
        if self.game.is_some() && !self.settings.is_empty() {
            let entry = self.entry_or_empty();
            let keep = self.settings.get("keep_dlss").map(truthy).unwrap_or(true);
            if self.shown_setting("keep_dlss")? && !keep
                && (self.support.as_ref().map(|s| truthy(at(s, "native_dlss"))).unwrap_or(false) || entry.dlss_beside.unwrap_or(false))
            {
                mine.push(("bad".into(), swap_note("nvngx_dlss.dll")));
            }
            if self.shown_setting("dlssd")? && !veq(self.settings.get("dlssd").or(Some(&json!(DLSSD_KEEP))), &json!(DLSSD_KEEP)) {
                mine.push(("bad".into(), swap_note("nvngx_dlssd.dll")));
            }
            if self.route == dlss::STANDALONE && self.c("reshade_ini.overlay_key_name", vec![])?.as_str() == Some("F10") {
                mine.push(("warn".into(), F10_CLASH.trim_start_matches("!! ").to_string()));
            }
        }
        if self.game.is_some() {
            // the game ships DLSS 5 itself: turning it on in the game beats a mod
            if truthy(&self.x30("builtin_nr")) {
                mine.push(("warn".into(), dlss::built_in_nr_note(self.sm)));
            }
            let ch = self.x30("cheeky");
            if truthy(&ch) {
                mine.push(("bad".into(), pstr(&ch)));
            }
            if self.route == dlss::FOVEATED {
                mine.push(("info".into(), dlss5_i18n::t!("note.fov_f8")));
                mine.push(("info".into(), dlss5_i18n::t!("note.fov_vr")));
            }
        }
        mine.extend(self.route_notes.iter().cloned());
        self.notes = mine;
        Ok(())
    }

    pub fn has_rr(&self) -> bool {
        let Some(sup) = &self.support else { return false };
        if self.game.is_none() {
            return false;
        }
        sl(at(sup, "evidence")).iter().any(|e| e.to_lowercase().ends_with("nvngx_dlssd.dll"))
    }

    /// OptiScaler always; the feeder on the 64-bit D3D11 path only - and not
    /// through DXVK, where the add-on runs on Vulkan and ignores the value.
    pub fn work_applies(&self, route: Option<&str>) -> bool {
        let route = route.filter(|r| !r.is_empty()).map(String::from).unwrap_or_else(|| {
            if self.route.is_empty() {
                dlss::FEEDER.to_string()
            } else {
                self.route.clone()
            }
        });
        if route == dlss::OPTI {
            return true;
        }
        if route != dlss::FEEDER {
            return false;
        }
        // the helper mode runs at 100% (DLSS5-Feeder's own notes)
        if self.settings.get("feed_helper").map(truthy).unwrap_or(false) {
            return false;
        }
        match &self.game {
            Some(g) => bits_eq(g, 64) && api_of(g) == "DX11" && !self.settings.get("dxvk").map(truthy).unwrap_or(false),
            None => false,
        }
    }

    /// Is this setting on the page for the route? The one rule the page,
    /// Options and the reset in apply_route all read. Taken from what the
    /// installer reads per route.
    pub fn shown_setting(&self, key: &str) -> PyResult<bool> {
        let g = self.game.as_ref();
        let r = self.route.as_str();
        let (opti, feeder, remix) = (r == dlss::OPTI, r == dlss::FEEDER, r == dlss::REMIX);
        let api = g.map(api_of).unwrap_or_default();
        let reshade_routes = [dlss::NATIVE, dlss::BRIDGE, dlss::FEEDER, dlss::RENODX, dlss::UPSTREAM, dlss::STANDALONE, dlss::UPLIFT].contains(&r);
        let s = &self.settings;
        let sb = |k: &str, d: bool| s.get(k).map(truthy).unwrap_or(d);
        let entry = self.entry_or_empty();
        Ok(match key {
            // a protected Xbox executable cannot be read: its architecture is asked (#157)
            "bits" => g.map(|g| g.exe_warning.truthy()).unwrap_or(false),
            "exe" => g.map(|g| g.candidates.len() > 1).unwrap_or(false),
            "route" => true,
            "api" => g.map(|g| jv(&g.kind).as_str() != Some("video")).unwrap_or(false),
            "opti_proxy" => opti,
            "provider" => feeder,
            "reshade_proxy" => reshade_routes && api != "Vulkan" && !(api == "DX9" || api == "DX8" || sb("dxvk", false)),
            "renodx" => [dlss::NATIVE, dlss::BRIDGE, dlss::FEEDER, dlss::RENODX].contains(&r),
            "dlssnr" => true,
            // With 'keep the game's own' on and the game's file beside the
            // executable, the install leaves that file alone.
            "dlss" => {
                ![dlss::UPSTREAM, dlss::REMIX, dlss::UPLIFT, dlss::AMD, dlss::FOVEATED].contains(&r)
                    && !(sb("keep_dlss", true) && self.shown_setting("keep_dlss")? && entry.dlss_beside.unwrap_or(false))
            }
            "keep_dlss" => ![dlss::UPSTREAM, dlss::REMIX, dlss::UPLIFT, dlss::AMD, dlss::FOVEATED].contains(&r) && g.map(|g| !bits_eq(g, 32)).unwrap_or(true),
            "dlssd" => self.has_rr() && reshade_routes,
            "workres" => self.work_applies(None),
            "preset" | "hdr" | "feeder" => feeder,
            "nr_preset" | "nr_style" | "opti_build" => opti,
            // only the pre-SR forks read [DlssNr] Passes (#957)
            "nr_passes" => opti && dlss5_optiscaler::is_presr(&txt(s.get("opti_build").unwrap_or(&V::Null))),
            "fg" => opti && api == "DX12",
            // feeder 1.18.0+: NGX in host64's helper process (#1035)
            "feed_helper" => feeder && g.map(|g| bits_eq(g, 64)).unwrap_or(false),
            "own_fg" => g.is_some() && opti && api == "DX12",
            "own_fg_forget" => {
                self.shown_setting("own_fg")? && ownfg_known(&txt(s.get("own_fg").unwrap_or(&V::Null)))
            }
            // api == DX11, or a game known to close itself on a ReShade DLL
            "dxvk" => match g {
                Some(g) => {
                    [dlss::NATIVE, dlss::BRIDGE, dlss::FEEDER].contains(&r)
                        && (api == "DX11" || truthy(&self.c("installer.wants_dxvk", vec![gj(g)])?))
                }
                None => false,
            },
            "mfg" => g.is_some() && reshade_routes && entry.mfg.unwrap_or(false),
            "overlay_key" => g.is_some() && !remix,
            "vr" => match g {
                Some(g) => reshade_routes && {
                    let b = jv(&g.bitness);
                    let b = if truthy(&b) { b } else { json!(64) };
                    py::val::eq(&b, &json!(64))
                },
                None => false,
            },
            "remix_swap" => g.is_some() && remix,
            // only where Windows has two GPUs to choose between (#427)
            "gpu_pref" => g.is_some() && truthy(&self.c("gpupref.hybrid", vec![])?),
            // 3.0. The in-game probe is an add-on: wherever ReShade loads
            // add-ons, the amd route's ReShade side too
            "probe" => g.is_some() && (reshade_routes || (r == dlss::AMD && self.amd_sub() == dlss5_amdnr::SUB_RESHADE)),
            "nr_off" => g.is_some() && crate::v30::NR_OFF_ROUTES.contains(&r),
            // installer.hud_applies
            "hud_untouched" => {
                g.is_some()
                    && ((opti && dlss5_optiscaler::is_presr(&txt(s.get("opti_build").unwrap_or(&V::Null))))
                        || (r == dlss::AMD && self.amd_sub() == dlss5_amdnr::SUB_OPTI))
            }
            "vr_headset" => self.shown_setting("vr")? && sb("vr", false),
            "fps_cap" => g.is_some() && opti,
            // CheekyFoveatedDLSS.ini, the foveated route only (installer.FOVEATED_KEYS)
            "fov_scale" | "fov_preset" | "fov_passes" | "fov_foveated" => g.is_some() && r == dlss::FOVEATED,
            // installer.HP_ROUTES; the dials only while it is on
            "highlight_protect" => g.is_some() && (r == dlss::FEEDER || r == dlss::BRIDGE),
            "hp_strength" => self.shown_setting("highlight_protect")? && sb("highlight_protect", false),
            "hp_threshold" => self.shown_setting("hp_strength")?,
            // installer.look_applies
            "look_tone" | "look_skin" | "look_mask" => g.is_some() && r == dlss::RENODX,
            "launch_args" => g.map(|g| jv(&g.kind).as_str() != Some("video")).unwrap_or(false),
            // installer.OWN_ROUTES: the routes that install that component;
            // ReShade's own DLL not where ReShade goes in as a layer or
            // through DXVK (installer.own_file_problem refuses it there)
            "own_dlssnr" => g.is_some() && dlss5_installer::own_routes("dlssnr").contains(&r),
            "own_optiscaler" => g.is_some() && dlss5_installer::own_routes("optiscaler").contains(&r),
            "own_reshade" => {
                g.is_some() && dlss5_installer::own_routes("reshade").contains(&r) && !["Vulkan", "DX9", "DX8"].contains(&api.as_str())
                    && !sb("dxvk", false) && !sb("vr", false)
            }
            "own_feeder" => g.is_some() && dlss5_installer::own_routes("feeder").contains(&r),
            _ => false,
        })
    }

    /// The renodx build of your own for this family, as read on entry.
    pub(crate) fn renodx_local(&self, sf: bool) -> Option<String> {
        self.entry.as_ref()?.renodx_local.as_ref()?.iter().find(|x| x.0 == sf).and_then(|x| x.1.clone())
    }

    // ================================================================ settings
    pub fn set_setting(&mut self, v: &mut dyn View, key: &str, value: V) -> PyResult<()> {
        let old = self.settings.get(key).cloned();
        self.settings.insert(key.into(), value.clone());
        let g = self.game.clone();
        let vs = txt(&value);
        match key {
            "route" => self.apply_route(v, &pstr(&value))?,
            "keep_dlss" if !truthy(&value) && g.is_some() && {
                let g = g.as_ref().unwrap();
                is_file(&pj(&g.install_dir(), "nvngx_dlss.dll"))
                    || self.support.as_ref().map(|s| truthy(at(s, "native_dlss"))).unwrap_or(false)
            } =>
            {
                self.warn_swap(v, "nvngx_dlss.dll")
            }
            "keep_dlss" => {}
            "dlssd" if !veq(Some(&value), &json!(DLSSD_KEEP)) => self.warn_swap(v, "nvngx_dlssd.dll"),
            "opti_proxy" if truthy(&value) && g.is_some() => {
                let p = pj(&g.as_ref().unwrap().install_dir(), &pstr(&value));
                if is_file(&p) && !truthy(&self.c("optiscaler.is_optiscaler", vec![json!(p)])?) {
                    v.write(&format!("  note: this game already has its own {}. It is backed up and restored on uninstall, but another name is safer.", pstr(&value)), "");
                }
            }
            "opti_build" if {
                let build = self.opti_build_setting(Some(&value));
                let sm = self.sm_();
                let cur = self.settings.get("nr_preset").cloned();
                !dlss5_optiscaler::nr_presets(&build, sm).iter().any(|(k, _)| veq(cur.as_ref(), &json!(k)))
            } =>
            {
                self.settings.insert("nr_preset".into(), json!(0));
            }
            "feeder" if !(vs == "stable" && value.is_string() || vs == "pre" && value.is_string()) => {
                v.write(&format!("> feeder pinned to {} - the matching DLSS 5 add-on build is chosen for it", pstr(&value)), "");
                self.hdr_note(v, &pstr(&value));
            }
            "overlay_key" => {
                let name = pstr(&value);
                let vk = dlss5_reshade_ini::OVERLAY_KEYS.iter().find(|k| k.0 == name).map(|k| k.1).unwrap_or(0);
                let has_default = name.contains("default");
                self.c("prefs.set_", vec![json!("overlay_key"), json!(if has_default { 0 } else { vk })])?;
                self.settings.shift_remove("overlay_key");
                if !has_default {
                    v.write(&format!("> the overlay will open on {name} - press install to write it into this game"), "");
                }
                if name == "F10" && self.route == dlss::STANDALONE {
                    v.write(F10_CLASH, "warn");
                }
            }
            "target_fps" => {
                self.settings.shift_remove("target_fps");
                let mut n = if truthy(&value) { py::ops::int_float(&value).unwrap_or(0) } else { 0 };
                if n != 0 && !(20..=480).contains(&n) {
                    n = 0;
                }
                self.target_fps = if n != 0 { json!(n) } else { json!("") };
                self.c("prefs.set_", vec![json!("target_fps"), self.target_fps.clone()])?;
            }
            _ => {}
        }
        if ["keep_dlss", "dlssd", "overlay_key", "dxvk"].contains(&key) {
            self.refresh_notes()?;
        }
        if !veq(old.as_ref(), &value) {
            v.refresh("game", true);
        }
        Ok(())
    }

    pub(crate) fn warn_swap(&mut self, v: &mut dyn View, name: &str) {
        v.write("", "");
        for line in py::splitlines(&dlss5_anticheat::swap_message(name)) {
            if py::strip(line).is_empty() {
                v.write("", "warn");
            } else {
                v.write(&format!("!! {line}"), "warn");
            }
        }
    }

    pub fn overlay_key(&self) -> PyResult<String> {
        let raw = self.c("prefs.get", vec![json!("overlay_key")])?;
        let vk = if truthy(&raw) {
            match &raw {
                V::Bool(b) => *b as i64,
                V::Number(n) => match n.as_i64() {
                    Some(i) => i,
                    None => {
                        let f = n.as_f64().unwrap_or(0.0);
                        if !f.is_finite() {
                            return Err(PyErr::new("OverflowError", "cannot convert float infinity to integer"));
                        }
                        f.trunc() as i64
                    }
                },
                V::String(s) => py::int::PyInt::parse_str(py::strip(s)).ok().and_then(|i| i.to_i64()).unwrap_or(0),
                _ => 0,
            }
        } else {
            0
        };
        for (name, code) in dlss5_reshade_ini::OVERLAY_KEYS {
            if *code == vk && (vk != 0 || name.contains("default")) {
                return Ok(name.to_string());
            }
        }
        Ok("route default".into())
    }

    pub fn set_api(&mut self, v: &mut dyn View, chosen: &str) -> PyResult<()> {
        let Some(mut g) = self.game.clone() else { return Ok(()) };
        self.c("games.set_api_override", vec![json!(g.folder), if chosen.is_empty() { V::Null } else { json!(chosen) }])?;
        let detected = if g.api_detected.truthy() { g.api_detected.clone() } else { g.api.clone() };
        if !chosen.is_empty() {
            g.api = pyjson::J::s(chosen);
            g.api_why = pyjson::J::Str(format!("set by hand (detected {})", pstr(&jv(&detected))));
        } else {
            let r = (|| -> PyResult<(pyjson::J, pyjson::J)> {
                let d = self.c("pe.detect_api", vec![json!(g.exe)])?;
                match d {
                    V::Array(a) if a.len() == 2 => Ok(dlss5_games::games::emu_api(Some(&g), &pyjson::from_serde(&a[0]), &pyjson::from_serde(&a[1]))),
                    _ => Err(PyErr::new("TypeError", "unpack")),
                }
            })();
            let (a, w) = match r {
                Ok(x) => x,
                Err(_) => dlss5_games::games::emu_api(Some(&g), &detected, &pyjson::J::s("detected from the executable")),
            };
            g.api = a;
            g.api_why = w;
        }
        self.game = Some(g.clone());
        v.write(&format!("> graphics api: {}{}", pstr(&jv(&g.api)), if chosen.is_empty() { " (auto)" } else { "" }), "");
        v.forget_row(Some(&g));
        v.after(1, Timer::RememberLibrary);
        self.enter_game(v, g)?;
        v.refresh("game", false);
        Ok(())
    }

    pub fn set_bitness(&mut self, v: &mut dyn View, bits: V) -> PyResult<()> {
        let Some(mut g) = self.game.clone() else { return Ok(()) };
        if !g.exe_warning.truthy() {
            return Ok(());
        }
        self.c("games.set_bitness_override", vec![json!(g.folder), bits.clone()])?;
        g.bitness = pyjson::from_serde(&bits);
        self.game = Some(g.clone());
        v.forget_row(Some(&g));
        v.remember_library();
        self.enter_game(v, g)?;
        v.refresh("game", false);
        Ok(())
    }

    pub fn set_exe(&mut self, v: &mut dyn View, exe: &str) -> PyResult<()> {
        let Some(mut g) = self.game.clone() else { return Ok(()) };
        let exe = py::path::pathlib_str(exe);
        if g.exe.as_deref().map(|e| py::path::eq(e, &exe)).unwrap_or(false) {
            return Ok(());
        }
        self.drop_bench_timer(v);
        self.forget_last_session();
        if !g.candidates.iter().any(|c| py::path::eq(c, &exe)) {
            g.candidates.push(exe.clone());
        }
        g.exe = Some(exe);
        g.emu = None;
        let upd = self.c("games.enrich", vec![gj(&g), json!({"chosen": true})])?;
        apply_enrich(&mut g, &upd);
        self.game = Some(g.clone());
        v.write(&format!("> target exe -> {}  ({} {}); installing into {}", exe_name(&g), g.bit_label(), pstr(&jv(&g.api)), g.install_dir()), "head");
        let ok = self.c("installer.check_supported", vec![gj(&g)])?;
        let (okb, why) = match &ok {
            V::Array(a) if a.len() == 2 => (truthy(&a[0]), pstr(&a[1])),
            _ => return Err(PyErr::new("ValueError", "unpack")),
        };
        if !okb {
            v.write(&format!("  not supported: {why}"), "err");
        }
        v.forget_row(Some(&g));
        v.remember_library();
        self.enter_game(v, g)?;
        v.refresh("game", false);
        Ok(())
    }

    pub fn reset_settings(&mut self, v: &mut dyn View) -> PyResult<()> {
        if self.game.is_none() {
            return Ok(());
        }
        self.settings = self.defaults();
        let dx = self.entry_or_empty().dxvk.unwrap_or(false);
        self.settings.insert("dxvk".into(), json!(dx));
        self.profile = "(none)".into();
        self.profile_extra = None;
        if let Some(s) = self.support.clone() {
            self.apply_route(v, &txt(at(&s, "recommended")))?;
        }
        v.write("> every setting is back on auto", "");
        v.refresh("game", true);
        Ok(())
    }

    /// Did the person change this one? Only then is it drawn as changed.
    pub fn changed(&mut self, key: &str) -> PyResult<bool> {
        match key {
            "route" => return Ok(self.support.as_ref().map(|s| at(s, "recommended").as_str() != Some(self.route.as_str())).unwrap_or(false)),
            "overlay_key" => return Ok(!self.overlay_key()?.contains("default")),
            "api" => {
                return Ok(match &self.game {
                    Some(g) => truthy(&self.c("games.api_override", vec![json!(g.folder)])?),
                    None => false,
                })
            }
            "exe" | "bits" => return Ok(false),
            _ => {}
        }
        let d = if self.game.is_some() { self.defaults() } else { Map::new() };
        if key == "dxvk" {
            let e = self.entry_or_empty().dxvk.unwrap_or(false);
            return Ok(!veq(self.settings.get("dxvk"), &json!(e)));
        }
        if key == "workres" {
            let base = if self.route == dlss::OPTI { dlss5_optiscaler::NR_SCALE_DEFAULT } else { 100 };
            return Ok(!veq(self.settings.get("workres"), &json!(base)));
        }
        Ok(d.contains_key(key) && !veq(self.settings.get(key), &d[key]))
    }

    // ================================================================ catalog
    pub fn load_catalog(&mut self, v: &mut dyn View) {
        let core = self.core.clone();
        v.spawn(Box::new(move |post: &dyn Post| {
            match core.call("sources.rhi_catalog", vec![]) {
                Ok(c) => post.post(Msg::Catalog(c)),
                Err(e) => post.post(Msg::Log(format!("!! could not fetch the version list: {}", e.msg), "warn".into())),
            }
            match core.call("sources.feeder_releases", vec![]) {
                Ok(r) => {
                    let tags = items(&r)
                        .iter()
                        .map(|x| match x {
                            V::Array(a) if a.len() == 2 => (pstr(&a[0]), truthy(&a[1])),
                            other => (pstr(other), false),
                        })
                        .collect();
                    post.post(Msg::Feeders(tags))
                }
                Err(e) => {
                    let _ = core.call("log.write", vec![json!(format!("feeder release list: {}", e.msg)), json!("warn")]);
                }
            }
        }));
    }

    pub(crate) fn on_catalog(&mut self, v: &mut dyn View, cat: V) -> PyResult<()> {
        self.catalog = or_dict(cat);
        // a module attribute, read twice: once to test, once to print
        if truthy(&self.c("sources.last_fallback", vec![])?) {
            let fb = self.c("sources.last_fallback", vec![])?;
            v.write(&format!("!! {}", pstr(&fb)), "warn");
        }
        let n = |k: &str| -> usize {
            match self.catalog.get(k) {
                Some(V::Array(a)) => a.len(),
                Some(V::Object(o)) => o.len(),
                Some(V::String(s)) => s.chars().count(),
                _ => 0,
            }
        };
        let (r, nr, d, dd) = (n("renodx"), n("dlssnr"), n("dlss"), n("dlssd"));
        v.write(&format!("> versions: renodx {r}, dlssnr {nr}, dlss {d}{}", if dd != 0 { format!(", ray reconstruction {dd}") } else { String::new() }), "");
        v.refresh("game", true);
        Ok(())
    }

    /// (value, label) for a dropdown setting.
    pub fn choices(&self, key: &str) -> PyResult<Vec<(V, String)>> {
        let g = self.game.as_ref();
        let no_g = || PyErr::new("AttributeError", "'NoneType' object has no attribute");
        let cat = |fam: &str| -> PyResult<Vec<(V, String)>> {
            let mut out = vec![];
            for e in items(self.catalog.get(fam).unwrap_or(&json!([]))) {
                let l = py::val::index(&e, "label")?.clone();
                out.push((l.clone(), pstr(&l)));
            }
            Ok(out)
        };
        let s = |x: &str| json!(x);
        Ok(match key {
            "route" => {
                let mut out = vec![];
                for o in sup_options(self.support.as_ref()) {
                    let l = self.route_label(&o)?;
                    out.push((json!(o), l));
                }
                out
            }
            "bits" => vec![(s(""), "not set".into()), (json!(64), "64-bit".into()), (json!(32), "32-bit".into())],
            "exe" => {
                let g = g.ok_or_else(no_g)?;
                g.candidates
                    .iter()
                    .map(|c| (json!(c), py::path::relative_to(c, &g.folder).unwrap_or_else(|_| c.clone())))
                    .collect()
            }
            "api" => {
                let g = g.ok_or_else(no_g)?;
                let _ = g;
                let mut out = vec![(s(""), "auto".to_string())];
                out.extend(dlss5_games::games::APIS.iter().map(|a| (s(a), api_label(a))));
                out
            }
            "renodx" => {
                let fam = if self.route == dlss::RENODX { "renodx_sf" } else { "renodx" };
                let mut out = vec![(s(AUTO), "auto".to_string())];
                out.extend(cat(fam)?);
                // read on entry: find_renodx gives only the file the person picked (or None)
                if let Some(found) = self.renodx_local(self.route == dlss::RENODX) {
                    out.insert(1, (s("local"), format!("your file: {}", py::path::name(&found))));
                }
                out
            }
            "dlssnr" | "dlss" => {
                let mut out = vec![(s(AUTO), "auto".to_string())];
                let nr = key == "dlssnr";
                let takes: &[&str] = if self.route == dlss::AMD { &dlss5_amdnr::DLSSNR_PICKS } else { &[] };
                out.extend(cat(key)?.into_iter().map(|(v, t)| (v, if nr { dlss5_gpu::build_label(&t, takes) } else { t })));
                out
            }
            "dlssd" => {
                let mut out = vec![(s(DLSSD_KEEP), "keep the game's own".to_string())];
                out.extend(cat("dlssd")?);
                out
            }
            "opti_proxy" => std::iter::once((s(""), "auto".to_string())).chain(dlss5_optiscaler::PROXY_NAMES.iter().map(|n| (s(n), n.to_string()))).collect(),
            "reshade_proxy" => std::iter::once((s(""), "auto".to_string())).chain(dlss5_installer::RESHADE_PROXIES.iter().map(|n| (s(n), n.to_string()))).collect(),
            "provider" => {
                // On OpenGL the installer swaps LumeniteFX for VORT; feeder
                // 2.0.0's built-in vectors are not verified on D3D10/Vulkan.
                let api = g.map(api_of).unwrap_or_default();
                let gl = g.is_some() && api == "OpenGL";
                let unproven = g.is_some() && (api == "DX10" || api == "Vulkan");
                dlss5_reshade_ini::PROVIDERS
                    .iter()
                    .filter(|p| !(gl && (p.0 == 3 || p.0 == 4)) && !(unproven && p.0 == dlss5_reshade_ini::BUILTIN))
                    .map(|p| (json!(p.0), p.1.to_string()))
                    .collect()
            }
            "preset" => dlss5_feedcfg::PRESETS.iter().map(|(k, v)| (json!(k), if *k == 0 { "auto".into() } else { v.to_string() })).collect(),
            "hdr" => dlss5_feedcfg::HDR.iter().map(|(k, v)| (json!(k), if *k == -1 { "auto".into() } else { v.to_lowercase() })).collect(),
            // wilsjo2's INT8/FP8/NVFP4 presets, on the cards they run on
            "nr_preset" => {
                let build = self.opti_build_setting(self.settings.get("opti_build"));
                let sm = self.sm_ro();
                dlss5_optiscaler::nr_presets(&build, sm)
                    .iter()
                    .map(|(k, v)| (json!(k), if *k == 0 { "auto".into() } else { v.to_lowercase() }))
                    .collect()
            }
            "nr_style" => dlss5_optiscaler::NR_STYLES.iter().map(|(k, v)| (json!(k), v.to_lowercase())).collect(),
            "nr_passes" => dlss5_optiscaler::NR_PASSES.iter().map(|(k, v)| (json!(k), v.to_string())).collect(),
            "feeder" => {
                let mut out = vec![(s("stable"), "newest release".to_string()), (s("pre"), "newest pre-release".to_string())];
                for (t, pre) in &self.feeder_tags {
                    let mark = if *pre || t.to_lowercase().contains("beta") { "  (pre-release)" } else { "" };
                    out.push((s(t), format!("{t}{mark}")));
                }
                out
            }
            "opti_build" => dlss5_optiscaler::BUILDS.iter().map(|(k, v)| (s(k), v.split("  -  ").next().unwrap_or("").to_string())).collect(),
            "own_fg" => {
                // read on entry and after 'add your own...': the stored sets
                let mut have = self.entry.as_ref().and_then(|e| e.own_fg.clone()).map(|x| items(&or_list_v(x))).unwrap_or_default();
                let cur = txt(self.settings.get("own_fg").unwrap_or(&V::Null));
                if !cur.is_empty() && !have.iter().any(|h| h.as_str() == Some(cur.as_str())) {
                    have.push(json!(cur)); // on the install record, kept in place
                }
                let mut out = vec![(s(""), "none".to_string())];
                for k in have {
                    let ks = pstr(&k);
                    if k.is_string() && ownfg_known(&ks) {
                        out.push((k, format!("{}  -  your files", dlss5_ownfg::label(&ks))));
                    }
                }
                out
            }
            "overlay_key" => dlss5_reshade_ini::OVERLAY_KEYS.iter().map(|(k, _)| (s(k), k.to_string())).collect(),
            "look_mask" => vec![(json!(-1), "auto".to_string()), (json!(1), "on".to_string()), (json!(0), "off".to_string())],
            "fps_cap" => crate::v30::FPS_CAPS.iter().map(|v| (json!(v), if *v == 0 { "off".to_string() } else { format!("{v} fps") })).collect(),
            "fov_preset" => std::iter::once((json!(-1), "auto".to_string())).chain((0..8).map(|v| (json!(v), v.to_string()))).collect(),
            "fov_passes" => std::iter::once((json!(-1), "auto".to_string())).chain((1..4).map(|v| (json!(v), v.to_string()))).collect(),
            _ => vec![],
        })
    }

    /// What 'auto' resolves to, shown dim beside it.
    pub fn auto_says(&self, key: &str) -> String {
        let g = self.game.as_ref();
        match key {
            "api" => {
                let detected = match g {
                    Some(g) if g.api_detected.truthy() => g.api_detected.clone(),
                    Some(g) => g.api.clone(),
                    None => pyjson::J::s(""),
                };
                let (a, _) = dlss5_games::games::emu_api(g, &detected, &pyjson::J::s(""));
                api_label(&pstr(&jv(&a)))
            }
            "reshade_proxy" => g.map(|g| dlss5_installer::proxy_name(&g.api, "")).unwrap_or_default(),
            "renodx" => "newest that works here".into(),
            "dlssnr" => "matches your card".into(),
            "dlss" => "newest".into(),
            "opti_proxy" => "a free name".into(),
            "overlay_key" => if self.route == dlss::OPTI { "Insert" } else { "Home" }.into(),
            _ => String::new(),
        }
    }

    // ================================================================ the install contract
    /// The settings, for the route shown or for another one (autopilot).
    ///
    /// A dial belongs to the route it is shown for: another route gets the
    /// tool's own defaults for it, never this route's values - and a setting
    /// whose row the route does not show is never sent at all.
    pub fn opts(&mut self, route: Option<&str>) -> PyResult<Options> {
        let shown = self.route.clone();
        let route = route.filter(|r| !r.is_empty()).map(String::from).unwrap_or_else(|| if shown.is_empty() { dlss::FEEDER.into() } else { shown.clone() });
        let other = !route.is_empty() && !shown.is_empty() && route != shown;
        let saved = std::mem::replace(&mut self.route, route.clone()); // visibility is asked about the route being built
        let r = self.opts_inner(&route, other);
        self.route = saved;
        r
    }

    // field by field: the order is the Python keyword arguments', and
    // several of them ask the core
    #[allow(clippy::field_reassign_with_default)]
    fn opts_inner(&self, route: &str, other: bool) -> PyResult<Options> {
        let s = &self.settings;
        let get = |k: &str| -> PyResult<V> { s.get(k).cloned().ok_or_else(|| PyErr::new("KeyError", py::repr::repr_str(k))) };
        let mut local = None;
        let mut renodx = None;
        let rx = s.get("renodx").cloned().unwrap_or(V::Null);
        if rx.as_str() == Some("local") {
            local = self.renodx_local(route == dlss::RENODX);
        } else if !(rx.is_null() || rx.as_str() == Some(AUTO)) {
            renodx = Some(pstr(&rx));
        }
        let mut feed = Map::new();
        if self.work_applies(Some(route)) && !other {
            let w = get("workres")?;
            if !veq(Some(&w), &json!(100)) && route == dlss::FEEDER {
                feed.insert("work_resolution".into(), w);
            }
        }
        if self.shown_setting("preset")? && !other {
            let p = get("preset")?;
            if truthy(&p) {
                feed.insert("preset".into(), p);
            }
        }
        if self.shown_setting("hdr")? && !other {
            let h = get("hdr")?;
            if !veq(Some(&h), &json!(-1)) {
                feed.insert("hdr".into(), h);
            }
        }
        let mut nr = Map::new();
        if route == dlss::OPTI && other {
            nr.insert("WorkingScale".into(), json!(py::ops::round_digits(dlss5_optiscaler::NR_SCALE_DEFAULT as f64 / 100.0, 2)));
        } else if route == dlss::OPTI {
            let w = div_num(&get("workres")?)?;
            nr.insert("WorkingScale".into(), json!(py::ops::round_digits(w / 100.0, 2)));
            // a preset another build or card was offered is not this one's
            let p = get("nr_preset")?;
            if truthy(&p) && {
                let build = self.opti_build_setting(self.settings.get("opti_build"));
                let sm = self.sm_ro();
                dlss5_optiscaler::nr_presets(&build, sm).iter().any(|(k, _)| veq(Some(&p), &json!(k)))
            } {
                nr.insert("Preset".into(), p);
            }
            let st = get("nr_style")?;
            if truthy(&st) {
                nr.insert("Style".into(), st);
            }
            // auto is written as 1 on these builds: OptiScaler.ini is kept
            // across installs (gate 2.1.0)
            if self.shown_setting("nr_passes")? {
                let ps = s.get("nr_passes").cloned().unwrap_or(V::Null);
                nr.insert("Passes".into(), if truthy(&ps) { ps } else { json!(1) });
            }
        }
        // A profile's own feed and model dials go to the route that reads
        // them, and to the route shown only.
        if let (Some(extra), false) = (&self.profile_extra, other) {
            if route == dlss::FEEDER {
                let mut ef = jv(&extra.feed);
                if !self.work_applies(Some(route)) {
                    if let V::Object(m) = &mut ef {
                        m.remove("work_resolution");
                    }
                }
                feed = merge(&ef, feed)?;
            }
            if route == dlss::OPTI {
                nr = merge(&jv(&extra.nr), nr)?;
            }
        }
        let feeder = s.get("feeder").cloned().unwrap_or(json!("stable"));
        let fs = feeder.as_str().unwrap_or("");
        let vis = |k: &str| self.shown_setting(k);
        let b = |k: &str| -> PyResult<bool> { Ok(truthy(&get(k)?)) };
        let mut o = Options::default();
        o.provider = match get("provider")? {
            V::Number(n) if n.is_i64() => py::int::PyInt::from_i64(n.as_i64().unwrap()),
            V::Bool(x) => py::int::PyInt::from_i64(x as i64),
            _ => py::int::PyInt::from_i64(3),
        };
        o.renodx = if vis("renodx")? { renodx } else { None };
        o.renodx_local = if vis("renodx")? { local } else { None };
        let dn = get("dlssnr")?;
        o.dlssnr = if dn.as_str() == Some(AUTO) { None } else { Some(pstr(&dn)) };
        let dl = get("dlss")?;
        o.dlss = if dl.as_str() == Some(AUTO) || !vis("dlss")? { None } else { Some(pstr(&dl)) };
        let dd = get("dlssd")?;
        o.dlssd = if dd.as_str() == Some(DLSSD_KEEP) || !vis("dlssd")? { String::new() } else { pstr(&dd) };
        o.keep_game_dlss = b("keep_dlss")?;
        o.feed = pyjson::from_serde(&V::Object(feed));
        o.nr = pyjson::from_serde(&V::Object(nr));
        o.feeder_prerelease = route == dlss::FEEDER && feeder.as_str() == Some("pre");
        o.feeder_tag = if route == dlss::FEEDER && !(fs == "stable" || fs == "pre") { pstr(&feeder) } else { String::new() };
        o.dxvk = b("dxvk")? && vis("dxvk")? && !other;
        o.fg = b("fg")? && route == dlss::OPTI && vis("fg")? && !other;
        o.mfg = b("mfg")? && vis("mfg")? && !other;
        o.vr = b("vr")? && vis("vr")? && !other;
        o.feed_helper = s.get("feed_helper").map(truthy).unwrap_or(false) && vis("feed_helper")? && !other;
        o.remix_swap = b("remix_swap")? && route == dlss::REMIX;
        o.gpu_pref = s.get("gpu_pref").map(truthy).unwrap_or(true);
        o.path = route.to_string();
        o.native_dlss = self.support.as_ref().map(|x| truthy(at(x, "native_dlss"))).unwrap_or(false);
        o.upscaler = self.support.as_ref().map(|x| txt(at(x, "upscaler"))).unwrap_or_default();
        o.opti_proxy = if route == dlss::OPTI { pstr(&get("opti_proxy")?) } else { String::new() };
        o.opti_build = if route == dlss::OPTI { pstr(&get("opti_build")?) } else { String::new() };
        o.own_fg = if route == dlss::OPTI && vis("own_fg")? && !other { txt(s.get("own_fg").unwrap_or(&V::Null)) } else { String::new() };
        o.reshade_proxy = if vis("reshade_proxy")? { pstr(&get("reshade_proxy")?) } else { String::new() };
        // 3.0: every switch to the route it is shown for, never to another
        // one autopilot builds
        let sbool = |k: &str| s.get(k).map(truthy).unwrap_or(false);
        o.probe = s.get("probe").map(truthy).unwrap_or(true);
        o.nr_off = sbool("nr_off") && vis("nr_off")? && !other;
        o.hud_untouched = sbool("hud_untouched") && vis("hud_untouched")? && !other;
        o.look = pyjson::from_serde(&if vis("look_tone")? && !other { self.look_of() } else { json!({}) });
        o.crash_guard = self.crash_guard && !other;
        o.vr_headset = sbool("vr_headset") && vis("vr_headset")? && !other;
        o.fps_cap = if vis("fps_cap")? && !other { crate::v30::int_or(s.get("fps_cap"), 0) } else { 0 };
        o.fov = pyjson::from_serde(&if vis("fov_scale")? && !other { crate::v30::fov_of(&s) } else { json!({}) });
        o.confirm_builtin_nr = self.builtin_ok;
        o.highlight_protect = sbool("highlight_protect") && vis("highlight_protect")? && !other;
        o.highlight_strength = if vis("hp_strength")? && !other { crate::v30::dial(s.get("hp_strength")) } else { -1 };
        o.highlight_threshold = if vis("hp_threshold")? && !other { crate::v30::dial(s.get("hp_threshold")) } else { -1 };
        let mut own = Map::new();
        for k in crate::v30::OWN_ROWS {
            if let Some(V::String(p)) = s.get(k) {
                if !p.is_empty() && vis(k)? && !other {
                    own.insert(k[4..].to_string(), json!(p));
                }
            }
        }
        o.own_files = pyjson::from_serde(&V::Object(own));
        Ok(o)
    }

    // ================================================================ the queue
    /// One answer from a job, on the UI thread (Tk's _pump -> _on_<kind>).
    pub fn handle(&mut self, v: &mut dyn View, m: Msg) -> PyResult<()> {
        match m {
            Msg::Entered { g, sup, fit, extra } => self.on_entered(v, g, sup, fit, extra),
            Msg::EnterFail { g, text } => {
                self.on_enterfail(v, g, text);
                Ok(())
            }
            Msg::Catalog(c) => self.on_catalog(v, c),
            Msg::Feeders(r) => {
                self.feeder_tags = r;
                v.refresh("game", true);
                Ok(())
            }
            Msg::Log(t, tag) => {
                v.write(&t, &tag);
                Ok(())
            }
            Msg::Step(i, n, name) => self.on_step(v, i, n, name),
            Msg::Prog(p, m) => {
                self.on_prog(v, p, m);
                Ok(())
            }
            Msg::Installed { g, rep, route } => self.on_installed(v, g, rep, route),
            Msg::Fail { g, text } => self.on_fail(v, g, text),
            Msg::Autopilot { g, out, plan, offered } => self.on_autopilot(v, Some(g), out, plan, offered),
            Msg::Autofail { g, text, plan, offered } => self.on_autofail(v, g, text, plan, offered),
            Msg::Removed { g, items } => self.on_removed(v, g, items),
            Msg::Launched { g, ok, said } => self.on_launched(v, g, ok, said),
            Msg::Preview(pv) => self.on_preview(v, pv),
            Msg::Components(c) => self.on_components(v, c),
            Msg::Community { at, data, lines, rows, worked, untried } => {
                if let Some(u) = untried {
                    self.untried = Some((at.clone(), u));
                }
                self.on_community(v, at, data, lines, rows, worked);
                Ok(())
            }
            Msg::Clipped { g, out, err } => {
                self.on_clipped(v, g, out, err);
                Ok(())
            }
            Msg::Diagnosed { at, rep, measured } => self.on_diagnosed(v, at, rep, measured),
            Msg::Diagfail(t) => {
                self.idle(v);
                v.write(&t, "err");
                v.refresh("game", true);
                Ok(())
            }
            Msg::Wincrash { at, crash, said } => self.on_wincrash(v, at, crash, said),
            Msg::Session30 { at, out } => {
                self.on_session30(v, at, out);
                Ok(())
            }
            Msg::Bench { at, since, st, res, why } => {
                self.on_bench(v, at, since, st, res, why);
                Ok(())
            }
            Msg::Slugs(m) => {
                // no redraw: site_url() is asked when the link is pressed
                self.slugs = Some(m);
                Ok(())
            }
            Msg::Card { name, path, said } => {
                self.on_card(v, name, path, said);
                Ok(())
            }
        }
    }

    /// A timer asked for with View::after has fired.
    pub fn timer(&mut self, v: &mut dyn View, t: Timer) {
        match t {
            Timer::RememberLibrary => v.remember_library(),
            Timer::PaintProgress => {
                self.prog_job = None;
                if !v.paint_progress() {
                    v.refresh("game", true);
                }
            }
            Timer::Launched => {
                self.launching = false;
                v.refresh("game", true);
            }
            Timer::BenchTick => self.bench_tick(v),
        }
    }

    pub fn stop_flag(&self) -> bool {
        self.auto_stop.load(Ordering::SeqCst)
    }
}

/// a/100 for a number (TypeError for anything else)
fn div_num(v: &V) -> PyResult<f64> {
    match v {
        V::Bool(b) => Ok(*b as i64 as f64),
        V::Number(n) => Ok(n.as_f64().unwrap_or(0.0)),
        _ => Err(PyErr::new("TypeError", "unsupported operand type(s) for /")),
    }
}

fn or_list_v(v: V) -> V {
    if truthy(&v) {
        v
    } else {
        json!([])
    }
}

pub(crate) fn ownfg_known(k: &str) -> bool {
    dlss5_ownfg::recipes().iter().any(|r| r.key == k)
}

/// {**base, **top}; base must be a mapping (TypeError otherwise)
fn merge(base: &V, top: Map<String, V>) -> PyResult<Map<String, V>> {
    let base = or_dict(base.clone());
    let V::Object(mut m) = base else { return Err(PyErr::new("TypeError", "'list' object is not a mapping")) };
    for (k, x) in top {
        m.insert(k, x);
    }
    Ok(m)
}

pub(crate) fn swap_note(name: &str) -> String {
    format!("{name} is swapped: the game's own file is replaced - an online game's anti-cheat can treat that as tampering, and a launcher that verifies its files puts its own back. Keep the game's own for anything played online.")
}

pub(crate) fn is_file(p: &str) -> bool {
    py::fs::is_file(p).unwrap_or(false)
}

pub(crate) fn pj(a: &str, b: &str) -> String {
    py::path::pjoin(a, b)
}

/// games.enrich(g, chosen=True) as the Core answers it: the fields it set.
pub(crate) fn apply_enrich(g: &mut Game, upd: &V) {
    let V::Object(o) = upd else { return };
    for (k, x) in o {
        let j = pyjson::from_serde(x);
        match k.as_str() {
            "api" => g.api = j,
            "api_why" => g.api_why = j,
            "api_detected" => g.api_detected = j,
            "bitness" => g.bitness = j,
            "exe_warning" => g.exe_warning = j,
            "kind" => g.kind = j,
            "error" => g.error = j,
            // enrich sets these too (games.py 854-890): the exe it fell back
            // to, the candidates, a stale install root, the emulator and its name
            "exe" => g.exe = x.as_str().map(py::path::pathlib_str),
            "install_root" => g.install_root = x.as_str().map(py::path::pathlib_str),
            "candidates" => {
                g.candidates = x.as_array().map(|a| a.iter().filter_map(|c| c.as_str().map(py::path::pathlib_str)).collect()).unwrap_or_default()
            }
            "emu" => g.emu = x.as_str().and_then(dlss5_games::emulators::by_key),
            "name" => {
                if let Some(n) = x.as_str() {
                    g.name = dlss5_games::Name::s(n);
                }
            }
            _ => {}
        }
    }
}

/// What the settings rows ask on every redraw and cannot ask the disk
/// there. Worker thread only - read once per entry.
pub(crate) fn entry_reads(core: &dyn Core, g: &Game, sm: Option<i64>) -> Entry {
    let mut out = Entry::default();
    let dir = g.install_dir();
    out.mfg = Some(match core.call("mfg.applies", vec![json!(sm), jv(&g.api), json!(dir), json!(g.folder)]) {
        Ok(V::Array(a)) if !a.is_empty() => truthy(&a[0]),
        _ => false,
    });
    out.renodx_local = Some(
        (|| -> PyResult<Vec<(bool, Option<String>)>> {
            let mut v = vec![];
            for sf in [false, true] {
                let r = core.call("prefs.find_renodx", vec![json!({"sf": sf})])?;
                let p = match r {
                    V::Array(a) if !a.is_empty() => a[0].clone(),
                    _ => return Err(PyErr::new("TypeError", "subscript")),
                };
                v.push((sf, p.as_str().map(String::from)));
            }
            Ok(v)
        })()
        .unwrap_or_default(),
    );
    out.own_fg = Some(core.call("ownfg.available", vec![]).unwrap_or_else(|_| json!([])));
    out.stopped = Some(stopped_reason(core, Some(g)));
    out.dlss_beside = Some(is_file(&pj(&dir, "nvngx_dlss.dll")));
    let r = (|| -> PyResult<(V, Option<Options>)> {
        let man = or_dict(core.call("installer._previous_manifest", vec![json!(dir)])?);
        let opt = if truthy(&man) {
            let o = core.call("installer.options_from_manifest", vec![json!(dir)])?;
            if o.is_null() {
                None
            } else {
                Some(dlss5_installbase::Options::from_json(&o))
            }
        } else {
            None
        };
        Ok((man, opt))
    })();
    match r {
        Ok((m, o)) => {
            out.manifest = Some(m);
            out.installed_opt = Some(o);
        }
        Err(_) => {
            out.manifest = Some(json!({}));
            out.installed_opt = Some(None);
        }
    }
    out
}

/// The executable the watcher saw run from this folder, when it is not the
/// one the install was made beside (gate 2.0.8: the whole path decides).
pub fn seen_other_exe_for(core: &dyn Core, g: Option<&Game>) -> Option<String> {
    let g = g?;
    let dir = g.install_dir();
    let r = (|| -> PyResult<(V, String, String)> {
        let at_ = core.call("diagnose._installed_at", vec![json!(dir)])?;
        let seen = core.call("watch.last_sighting", vec![json!(dir), at_])?;
        let other = py::path::pathlib_str(&txt(&dget(&seen, "exe")?));
        let man = or_dict(core.call("installer._previous_manifest", vec![json!(dir)])?);
        let recorded = txt(&dget(&man, "exe")?);
        Ok((seen, other, recorded))
    })();
    let Ok((seen, other, recorded)) = r else { return None };
    if !truthy(&seen) || py::path::name(&other).is_empty() || recorded.is_empty() {
        return None;
    }
    let mut rec_path = py::path::pathlib_str(&recorded);
    if !py::path::is_absolute(&rec_path) {
        rec_path = pj(&dir, &py::path::name(&rec_path));
    }
    match (py::path::resolve(&other), py::path::resolve(&rec_path)) {
        (Ok(a), Ok(b)) => {
            if py::path::eq(&a, &b) {
                return None;
            }
        }
        _ => {
            if py::path::normcase(&other) == py::path::normcase(&rec_path) {
                return None;
            }
        }
    }
    if !is_file(&other) || !py::path::parents_str(&other).iter().any(|p| py::path::eq(p, &g.folder)) {
        return None;
    }
    Some(other)
}

