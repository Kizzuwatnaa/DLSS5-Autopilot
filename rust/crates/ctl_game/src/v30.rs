//! 3.0 on the game page (core/ui/ctl_game.py's "3.0: probe, benchmark,
//! card, code" section and its helpers): the in-game probe's state, the
//! 60 s benchmark, the share card, the settings code, the community line,
//! repair / rollback / crash protection, launch arguments, the per-group
//! reset and the one-line notes under a dropdown.

use serde_json::{json, Map};

use dlss5_core::py;
use dlss5_core::py::json as pyjson;
use dlss5_dlss as dlss;

use crate::control::{jv, sup_options};
use crate::*;

/// installer.NR_OFF_ROUTES: the routes whose component has an off switch
pub const NR_OFF_ROUTES: [&str; 8] = [dlss::NATIVE, dlss::BRIDGE, dlss::FEEDER, dlss::RENODX, dlss::UPLIFT, dlss::OPTI, dlss::AMD, dlss::FOVEATED];
/// OptiScaler's [Framerate] FramerateLimit, offered in fps (0 = off)
pub const FPS_CAPS: [i64; 13] = [0, 30, 40, 45, 50, 60, 72, 90, 100, 120, 144, 165, 240];
pub const BENCH_TICK_MS: u64 = 2000;

/// LOOK_DIALS: (low, high, where unset sits on the slider)
pub fn look_dial(key: &str) -> Option<(i64, i64, i64)> {
    match key {
        "hp_strength" => Some((0, 100, 50)),
        "hp_threshold" => Some((50, 98, 80)),
        "look_tone" | "look_skin" => Some((0, 100, 100)),
        // the foveated route's NrWorkingScale, in percent (0.10-1.00)
        "fov_scale" => Some((10, 100, 100)),
        _ => None,
    }
}

/// RESET_GROUPS: the groups 'reset' sets back, by the settings panel's own groups
pub fn reset_keys(group: &str) -> &'static [&'static str] {
    match group {
        "setup" => &["opti_proxy", "reshade_proxy", "provider", "renodx", "dlssnr", "dlss", "dlssd", "own_dlssnr", "own_optiscaler", "own_reshade", "own_feeder"],
        "picture" => &["workres", "preset", "nr_preset", "nr_style", "nr_passes", "hdr", "feeder", "opti_build", "hud_untouched", "fps_cap"],
        "look" => &["highlight_protect", "hp_strength", "hp_threshold", "look_tone", "look_skin", "look_mask"],
        "extras" => &["keep_dlss", "fg", "mfg", "own_fg", "dxvk", "feed_helper", "vr", "vr_headset", "remix_swap", "gpu_pref", "probe", "nr_off"],
        "foveated" => &FOV_ROWS,
        _ => &[],
    }
}

pub const RESET_GROUP_NAMES: [&str; 5] = ["setup", "picture", "look", "extras", "foveated"];
pub const FOV_ROWS: [&str; 4] = ["fov_scale", "fov_preset", "fov_passes", "fov_foveated"];
/// 3.0 "use your own file" (#806): one row per installer.OWN_KINDS entry.
pub const OWN_ROWS: [&str; 4] = ["own_dlssnr", "own_optiscaler", "own_reshade", "own_feeder"];

/// _fov_of: Options.fov from the foveated rows, a row on auto left out.
pub fn fov_of(s: &Map<String, V>) -> V {
    let mut out = Map::new();
    let sc = int_or(s.get("fov_scale"), -1);
    if (10..=100).contains(&sc) {
        out.insert("NrWorkingScale".into(), json!(sc as f64 / 100.0));
    }
    let p = int_or(s.get("fov_preset"), -1);
    if (0..=7).contains(&p) {
        out.insert("NrPreset".into(), json!(p));
    }
    let n = int_or(s.get("fov_passes"), -1);
    if (1..=3).contains(&n) {
        out.insert("NrPasses".into(), json!(n));
    }
    out.insert("NrFoveated".into(), json!(s.get("fov_foveated").map(truthy).unwrap_or(true)));
    V::Object(out)
}

/// _fov_settings: the foveated rows from an install's Options.fov.
pub fn fov_settings(fov: &Map<String, V>) -> Vec<(&'static str, V)> {
    let sc = match fov.get("NrWorkingScale") {
        Some(V::Number(x)) => x.as_f64().filter(|v| (0.1..=1.0).contains(v)).map(|v| (v * 100.0).round() as i64).unwrap_or(-1),
        _ => -1,
    };
    let whole = |k: &str, lo: i64, hi: i64| match fov.get(k) {
        Some(V::Number(x)) if x.is_i64() || x.is_u64() => x.as_i64().filter(|v| (lo..=hi).contains(v)).unwrap_or(-1),
        _ => -1,
    };
    let f = match fov.get("NrFoveated") {
        Some(V::Bool(b)) => *b,
        Some(V::Number(x)) if x.is_i64() || x.is_u64() => x.as_i64() != Some(0),
        _ => true,
    };
    vec![("fov_scale", json!(sc)), ("fov_preset", json!(whole("NrPreset", 0, 7))),
         ("fov_passes", json!(whole("NrPasses", 1, 3))), ("fov_foveated", json!(f))]
}

/// _int_or: a whole number setting (not a bool), or `default`.
pub fn int_or(v: Option<&V>, default: i64) -> i64 {
    match v {
        Some(V::Number(n)) if n.is_i64() || n.is_u64() => n.as_i64().unwrap_or(default),
        _ => default,
    }
}

/// _dial: a look dial as Options carries it, 0-100 or -1.
pub fn dial(v: Option<&V>) -> i64 {
    let x = int_or(v, -1);
    if (0..=100).contains(&x) {
        x
    } else {
        -1
    }
}

/// _code_error: setcode's sentence in the window's language.
pub fn code_error(text: &str) -> String {
    let key = match text {
        x if x == dlss5_setcode::NOT_A_CODE => "code.not_a_code",
        x if x == dlss5_setcode::NEWER => "code.newer",
        x if x == dlss5_setcode::TYPO => "code.typo",
        x if x == dlss5_setcode::NO_ROUTE => "code.no_route",
        x if x == dlss5_setcode::OUT_OF_RANGE => "code.out_of_range",
        _ => return text.to_string(),
    };
    dlss5_i18n::t(key, &[])
}

/// One accented Latin letter to its base, as NFKD + ascii("ignore") gives.
fn fold(c: char) -> Option<&'static str> {
    const T: [(&str, &str); 14] = [
        ("\u{e0}\u{e1}\u{e2}\u{e3}\u{e4}\u{e5}\u{101}\u{103}\u{105}", "a"),
        ("\u{e7}\u{107}\u{109}\u{10b}\u{10d}", "c"),
        ("\u{10f}", "d"),
        ("\u{e8}\u{e9}\u{ea}\u{eb}\u{113}\u{115}\u{117}\u{119}\u{11b}", "e"),
        ("\u{11d}\u{11f}\u{121}\u{123}", "g"),
        ("\u{ec}\u{ed}\u{ee}\u{ef}\u{129}\u{12b}\u{12d}\u{12f}", "i"),
        ("\u{f1}\u{144}\u{146}\u{148}", "n"),
        ("\u{f2}\u{f3}\u{f4}\u{f5}\u{f6}\u{14d}\u{14f}\u{151}", "o"),
        ("\u{155}\u{157}\u{159}", "r"),
        ("\u{15b}\u{15d}\u{15f}\u{161}", "s"),
        ("\u{163}\u{165}", "t"),
        ("\u{f9}\u{fa}\u{fb}\u{fc}\u{169}\u{16b}\u{16d}\u{16f}\u{171}\u{173}", "u"),
        ("\u{fd}\u{ff}", "y"),
        ("\u{17a}\u{17c}\u{17e}", "z"),
    ];
    let l = c.to_lowercase().next().unwrap_or(c);
    T.iter().find(|(set, _)| set.contains(l)).map(|x| x.1)
}

/// slugify: the compatibility site's address for a name (compat_page.slugify).
pub fn slugify(text: &str) -> String {
    let mut t = String::new();
    for c in text.chars() {
        if c.is_ascii() {
            t.push(c.to_ascii_lowercase());
        } else if let Some(f) = fold(c) {
            t.push_str(f);
        }
    }
    let parts: Vec<&str> = t.split(|c: char| !(c.is_ascii_lowercase() || c.is_ascii_digit())).filter(|p| !p.is_empty()).collect();
    let j = parts.join("-");
    let cut: String = j.chars().take(60).collect();
    cut.trim_matches('-').to_string()
}

/// _entry_reads_30: worker thread only, once per entry. Each read alone.
pub(crate) fn entry_reads_30(core: &dyn Core, g: &Game, sup: &V) -> Map<String, V> {
    let mut out = Map::new();
    let d = g.install_dir();
    let ev: Vec<String> = items(at(sup, "evidence")).iter().map(pstr).collect();
    out.insert("builtin_nr".into(), json!(dlss::built_in_nr(&d, &g.folder, Some(&ev)).unwrap_or_default()));
    out.insert(
        "cheeky".into(),
        json!(match core.call("pe.cheeky_warning", vec![json!(d)]) {
            Ok(v) if truthy(&v) => pstr(&v),
            _ => String::new(),
        }),
    );
    out.insert(
        "updated".into(),
        match core.call("installer.game_updated", vec![gj(g)]) {
            Ok(up) if up.is_object() && truthy(at(&up, "offer")) => up,
            _ => V::Null,
        },
    );
    // the in-game "works" answer becomes a record here too, not only when
    // the tool was open as the game closed (ctl_watch)
    let _ = core.call("autopilot.probe_verdict", vec![gj(g)]);
    out.insert("worked".into(), json!(core.call("installer.worked_versions", vec![json!(d)]).map(|v| truthy(&v)).unwrap_or(false)));
    out.insert(
        "crash".into(),
        match core.call("installer.crash_offer", vec![gj(g)]) {
            Ok(co) if co.is_object() && truthy(at(&co, "text")) => co,
            _ => V::Null,
        },
    );
    let since = core.call("diagnose._installed_at", vec![json!(d)]).unwrap_or(V::Null);
    out.insert("probe".into(), core.call("probe.read", vec![json!(d), json!({"since": since})]).unwrap_or(V::Null));
    // this install's run only: an earlier install's would be printed on the
    // card as this one's
    out.insert(
        "bench".into(),
        match core.call("benchmark.state", vec![json!(d), bench_exe(g), since]) {
            Ok(V::Array(a)) if a.len() == 3 => {
                if a[0].as_str() != Some("none") {
                    let asked = if a[0].as_str() == Some("pending") { bench_request_since(&d) } else { V::Null };
                    json!({"since": asked, "state": a[0], "result": a[1], "why": a[2]})
                } else {
                    V::Null
                }
            }
            _ => V::Null,
        },
    );
    out.insert(
        "launch_args".into(),
        json!(match core.call("prefs.launch_args", vec![json!(d)]) {
            Ok(v) if truthy(&v) => pstr(&v),
            _ => String::new(),
        }),
    );
    out.insert(
        "alt_proxy".into(),
        match core.call("installer.alternate_proxy", vec![gj(g)]) {
            Ok(V::Array(a)) if a.len() == 2 && truthy(&a[0]) => json!([pstr(&a[0]), pstr(&a[1])]),
            _ => V::Null,
        },
    );
    let cards = match core.call("gpu.list_adapters", vec![]) {
        // a list's dicts; any other answer is no cards (Python's isinstance)
        Ok(V::Array(a)) => Some(a.into_iter().filter(|x| x.is_object()).collect::<Vec<V>>()),
        Ok(_) => Some(vec![]),
        Err(_) => None,
    };
    match cards {
        Some(c) => {
            let sec = core.call("gpu.second_gpu_nr", vec![V::Array(c.clone())]);
            match sec {
                Ok(s) => {
                    out.insert("adapters".into(), V::Array(c));
                    out.insert("second_gpu".into(), s);
                }
                Err(_) => {
                    out.insert("adapters".into(), json!([]));
                    out.insert("second_gpu".into(), V::Null);
                }
            }
        }
        None => {
            out.insert("adapters".into(), json!([]));
            out.insert("second_gpu".into(), V::Null);
        }
    }
    out
}

/// What Python says when `st, res, why = x` cannot take x apart.
fn unpack3_error(x: &V) -> String {
    let n = match x {
        V::Array(a) => a.len(),
        V::String(s) => s.chars().count(),
        V::Object(m) => m.len(),
        o => return format!("cannot unpack non-iterable {} object", py::val::type_name(o)),
    };
    if n < 3 {
        format!("not enough values to unpack (expected 3, got {n})")
    } else {
        "too many values to unpack (expected 3)".to_string()
    }
}

/// _site_slugs: {exe name, lower case: its address} out of the site's own
/// /games/index.json - fetched and kept in the cache, the cached copy when
/// the site cannot be reached, {} without either.
pub(crate) fn site_slugs(core: &dyn Core) -> Map<String, V> {
    let dir = core.call("net.cache_dir", vec![]).map(|d| pstr(&d)).unwrap_or_default();
    let at_ = py::path::pjoin(&dir, "games-index.json");
    let url = format!("{}games/index.json", dlss::community::PAGE_URL);
    let raw = match core.call("net.fetch_text", vec![json!(url)]) {
        Ok(V::String(t)) => {
            let _ = std::fs::write(&at_, t.as_bytes());
            t
        }
        _ => std::fs::read(&at_).ok().and_then(|b| String::from_utf8(b).ok()).unwrap_or_default(),
    };
    let data: V = if raw.is_empty() { json!({}) } else { serde_json::from_str(&raw).unwrap_or(json!({})) };
    let mut out = Map::new();
    if let Some(V::Array(gs)) = data.get("games") {
        for x in gs {
            if let (Some(V::String(e)), Some(V::String(s))) = (x.get("x"), x.get("s")) {
                if !s.is_empty() && !out.contains_key(&e.to_lowercase()) {
                    out.insert(e.to_lowercase(), json!(s));
                }
            }
        }
    }
    out
}

/// _bench_exe: the executable the benchmark and the probe are read beside -
/// the install folder's, under the game's exe name.
pub(crate) fn bench_exe(g: &Game) -> V {
    match &g.exe {
        Some(e) => json!(py::path::pjoin(&g.install_dir(), &py::path::name(e))),
        None => V::Null,
    }
}

/// _bench_request_since: the time of the request waiting in the folder.
fn bench_request_since(d: &str) -> V {
    let p = py::path::pjoin(d, dlss5_benchmark::REQUEST);
    let Ok(mut f) = std::fs::File::open(&p) else { return V::Null };
    let mut raw = Vec::new();
    use std::io::Read;
    if (&mut f).take(4096).read_to_end(&mut raw).is_err() {
        return V::Null;
    }
    match dlss5_benchmark::parse_request(&String::from_utf8_lossy(&raw)) {
        Some((_, utc)) => json!(utc),
        None => V::Null,
    }
}

fn read_probe(core: &dyn Core, d: &str) -> V {
    let r = (|| -> PyResult<V> {
        let since = core.call("diagnose._installed_at", vec![json!(d)])?;
        core.call("probe.read", vec![json!(d), json!({"since": since})])
    })();
    r.unwrap_or(V::Null)
}

impl GameControl {
    pub(crate) fn x30(&self, k: &str) -> V {
        self.entry.as_ref().and_then(|e| e.x30.get(k).cloned()).unwrap_or(V::Null)
    }

    pub(crate) fn x30_set(&mut self, k: &str, v: V) {
        if let Some(e) = self.entry.as_mut() {
            e.x30.insert(k.into(), v);
        }
    }

    /// The amd route's two shapes (amdnr.sub_route), for the game shown.
    pub(crate) fn amd_sub(&self) -> String {
        let Some(g) = &self.game else { return String::new() };
        let sup = self.support.clone().unwrap_or(V::Null);
        let gapi = match jv(&g.api) {
            V::String(a) => Some(a),
            _ => None,
        };
        let bits = match jv(&g.bitness) {
            V::Number(n) => n.as_i64(),
            _ => None,
        };
        dlss5_amdnr::sub_route(gapi.as_deref(), bits, truthy(at(&sup, "native_dlss")), &txt(at(&sup, "upscaler"))).unwrap_or("").to_string()
    }

    /// _look_of: the renodx look dials as Options.look carries them.
    pub(crate) fn look_of(&self) -> V {
        let s = &self.settings;
        let mut out = Map::new();
        for (key, name) in [("look_tone", "LocalToneStrength"), ("look_skin", "SkinStructureStrength")] {
            let v = dial(s.get(key));
            if v >= 0 {
                out.insert(name.into(), json!(v));
            }
        }
        let m = int_or(s.get("look_mask"), -1);
        if m == 0 || m == 1 {
            out.insert("AutoMask".into(), json!(m));
        }
        V::Object(out)
    }

    /// _builtin_asked: a game that ships DLSS 5 itself is asked about once
    /// per entry, before the first write.
    pub(crate) fn builtin_asked(&mut self, v: &mut dyn View) -> bool {
        let found: Vec<String> = items(&self.x30("builtin_nr")).iter().map(pstr).collect();
        let Some(g) = self.game.clone() else { return true };
        if found.is_empty() || self.builtin_ok || g.installed().unwrap_or(false) {
            return true;
        }
        let files = found.iter().take(2).cloned().collect::<Vec<_>>().join(", ");
        if !v.ask(
            &dlss5_i18n::t!("ask.builtin_nr.title"),
            &dlss5_i18n::t!("ask.builtin_nr.body", files = files),
            &dlss5_i18n::t!("btn.install_anyway"),
            &dlss5_i18n::t!("btn.cancel"),
            false,
        ) {
            return false;
        }
        self.builtin_ok = true;
        true
    }

    /// probe.user_answer of the last launch's heartbeat
    pub(crate) fn probe_answer(&self) -> Option<(bool, String)> {
        match self.x30("probe") {
            V::Object(m) => dlss5_probe::user_answer(Some(&m)),
            _ => None,
        }
    }

    /// The benchmark a shared result carries (benchmark.share_fields).
    pub(crate) fn bench_share(&self) -> V {
        let Some(b) = self.bench.as_ref().filter(|b| b.is_object()) else { return V::Null };
        if at(b, "state").as_str() != Some("ok") {
            return V::Null;
        }
        let r = pyjson::from_serde(at(b, "result"));
        let f = jv(&dlss5_benchmark::share_fields(Some(&r)));
        if truthy(&f) {
            f
        } else {
            V::Null
        }
    }

    // ---------------------------------------------------------- probe
    /// probe_view: {"state", "vram", "tight"} of the last launch, or None.
    pub fn probe_view(&self) -> Option<V> {
        let d = self.x30("probe");
        let V::Object(m) = d else { return None };
        self.game.as_ref()?;
        let now = self.c("time.time", vec![]).ok().and_then(|x| x.as_f64());
        let st = dlss5_probe::state(&m, &self.installed_route(), now, dlss5_probe::STALE_S);
        let vram = dlss5_probe::vram_line(&m);
        let tight = dlss5_probe::vram_tight(&m);
        if st == "unknown" && vram.is_empty() {
            return None;
        }
        Some(json!({"state": st, "vram": vram, "tight": tight}))
    }

    /// After a session: the probe's heartbeat and crash protection's offer
    /// again, off the UI thread.
    pub fn reread_session(&mut self, v: &mut dyn View) {
        let Some(g) = self.game.clone() else { return };
        let core = self.core.clone();
        v.spawn(Box::new(move |post: &dyn Post| {
            let core = &*core;
            let d = g.install_dir();
            let mut out = Map::new();
            out.insert("probe".into(), read_probe(core, &d));
            out.insert(
                "crash".into(),
                match core.call("installer.crash_offer", vec![gj(&g)]) {
                    Ok(co) if co.is_object() && truthy(at(&co, "text")) => co,
                    _ => V::Null,
                },
            );
            out.insert("worked".into(), json!(core.call("installer.worked_versions", vec![json!(d)]).map(|x| truthy(&x)).unwrap_or(false)));
            post.post(Msg::Session30 { at: d, out });
        }));
    }

    pub(crate) fn on_session30(&mut self, v: &mut dyn View, at_: String, out: Map<String, V>) {
        let Some(g) = &self.game else { return };
        if g.install_dir() != at_ || self.entry.is_none() {
            return;
        }
        for (k, x) in out {
            self.x30_set(&k, x);
        }
        v.refresh("game", true);
    }

    // ---------------------------------------------------------- benchmark
    /// 'benchmark 60 s': an installed game whose install carries the probe.
    /// _installed_route: the route the folder was installed with (its
    /// record); the dropdown's only before there is one.
    pub(crate) fn installed_route(&self) -> String {
        match self.entry.as_ref().and_then(|e| e.manifest.as_ref()).map(|m| at(m, "path")) {
            Some(V::String(r)) if !r.is_empty() => r.clone(),
            _ => self.route.clone(),
        }
    }

    /// _installed_probe: the probe's add-on in the record's files.
    pub(crate) fn installed_probe(&self) -> bool {
        let Some(V::Array(files)) = self.entry.as_ref().and_then(|e| e.manifest.as_ref()).map(|m| at(m, "files")) else { return false };
        files.iter().any(|f| match f {
            V::String(f) => {
                let n = f.replace('\\', "/");
                let n = n.rsplit('/').next().unwrap_or("").to_lowercase();
                dlss5_probe::ADDONS.iter().any(|a| a.to_lowercase() == n)
            }
            _ => false,
        })
    }

    pub fn bench_offer(&self) -> PyResult<bool> {
        let Some(g) = &self.game else { return Ok(false) };
        Ok(g.installed().unwrap_or(false) && !self.busy && self.installed_probe() && dlss5_benchmark::available(&self.installed_route()))
    }

    /// The timer of a run being polled, stopped (_forget_last_session).
    pub(crate) fn drop_bench_timer(&mut self, v: &mut dyn View) {
        if let Some(id) = self.bench_job.take() {
            v.after_cancel(id);
        }
    }

    /// _bench_on_entry: a run asked for earlier is polled again, and a
    /// finished run the in-game tab started goes into the aim-for history
    /// when it is newer than it.
    pub(crate) fn bench_on_entry(&mut self, v: &mut dyn View) {
        let Some(g) = self.game.clone() else { return };
        let Some(b) = self.bench.clone().filter(|b| b.is_object()) else { return };
        if at(&b, "state").as_str() == Some("pending") {
            if !at(&b, "since").is_null() && self.bench_job.is_none() {
                self.bench_job = Some(v.after(BENCH_TICK_MS, Timer::BenchTick));
            }
            return;
        }
        let res = at(&b, "result").clone();
        if at(&b, "state").as_str() != Some("ok") || !res.is_object() {
            return;
        }
        let utc = at(&res, "utc").clone();
        let rows = match self.c("autotune.history", vec![json!(g.install_dir())]) {
            Ok(r) => r,
            Err(_) => {
                let _ = self.c("log.exception", vec![json!("keeping the benchmark as a work-area sample")]);
                return;
            }
        };
        if utc.is_number() && !matches!(utc, V::Bool(_)) {
            // Python iterates `rows or []`: a true number is a TypeError
            if matches!(&rows, V::Number(n) if n.as_f64() != Some(0.0)) || rows == V::Bool(true) {
                let _ = self.c("log.exception", vec![json!("keeping the benchmark as a work-area sample")]);
                return;
            }
            let u = utc.as_f64().unwrap_or(0.0);
            if items(&rows).iter().any(|x| x.is_object() && at(x, "at").is_number() && at(x, "at").as_f64().unwrap_or(0.0) >= u) {
                return;
            }
        }
        if self.c("benchmark.remember", vec![json!(g.install_dir()), res, json!(self.installed_route())]).is_err() {
            let _ = self.c("log.exception", vec![json!("keeping the benchmark as a work-area sample")]);
        }
    }

    fn bench_pending(&self) -> bool {
        self.bench.as_ref().map(|b| at(b, "state").as_str() == Some("pending")).unwrap_or(false)
    }

    pub fn run_benchmark(&mut self, v: &mut dyn View) -> PyResult<()> {
        let Some(g) = self.game.clone() else { return Ok(()) };
        if !self.bench_offer()? || self.bench_pending() {
            return Ok(());
        }
        let secs = dlss5_benchmark::DEFAULT_SECONDS;
        let half = secs / 2;
        let since = match self.c("benchmark.request", vec![json!(g.install_dir()), bench_exe(&g), json!(secs)]) {
            Ok(s) => s,
            Err(e) if e.isa("ValueError") || e.isa("BenchError") => {
                v.error(&dlss5_i18n::t!("bench.title"), &e.msg);
                return Ok(());
            }
            Err(e) => return Err(e),
        };
        self.bench = Some(json!({"since": since, "state": "pending", "result": V::Null, "why": dlss5_benchmark::PENDING}));
        v.write("", "");
        v.write(
            &format!("> benchmark asked of {}: {half} s with ReShade's effects on, then {half} s off. Start the game (or bring it to the front) and stand somewhere - the probe runs it.", g.name),
            "head",
        );
        self.bench_job = Some(v.after(BENCH_TICK_MS, Timer::BenchTick));
        v.refresh("game", true);
        Ok(())
    }

    pub fn cancel_benchmark(&mut self, v: &mut dyn View) {
        let Some(g) = self.game.clone() else { return };
        if !self.bench_pending() {
            return;
        }
        let _ = self.c("benchmark.cancel", vec![json!(g.install_dir()), bench_exe(&g)]);
        if let Some(id) = self.bench_job.take() {
            v.after_cancel(id);
        }
        self.bench = None;
        v.write("> benchmark cancelled", "");
        v.refresh("game", true);
    }

    pub(crate) fn bench_tick(&mut self, v: &mut dyn View) {
        self.bench_job = None;
        let Some(g) = self.game.clone() else { return };
        if !self.bench_pending() {
            return;
        }
        let since = at(self.bench.as_ref().unwrap(), "since").clone();
        let core = self.core.clone();
        v.spawn(Box::new(move |post: &dyn Post| {
            let d = g.install_dir();
            let (st, res, why) = match core.call("benchmark.state", vec![json!(d), bench_exe(&g), since.clone()]) {
                Ok(V::Array(a)) if a.len() == 3 => (pstr(&a[0]), a[1].clone(), pstr(&a[2])),
                Ok(o) => ("bad".to_string(), V::Null, unpack3_error(&o)),
                Err(e) => ("bad".to_string(), V::Null, dlss5_installer::cause_of(&e.msg, &e.cls)),
            };
            // a failed run writes no result file; the probe's heartbeat says so
            let (st, res, why) = if st == "pending" {
                let heart = core.call("probe.read", vec![json!(d)]).unwrap_or(V::Null);
                match dlss5_benchmark::probe_failed(&heart, &since) {
                    Some(msg) => ("failed".to_string(), V::Null, msg),
                    None => (st, res, why),
                }
            } else {
                (st, res, why)
            };
            post.post(Msg::Bench { at: d, since, st, res, why });
        }));
    }

    pub(crate) fn on_bench(&mut self, v: &mut dyn View, at_: String, since: V, st: String, res: V, why: String) {
        let Some(g) = self.game.clone() else { return };
        let same_since = self.bench.as_ref().filter(|b| b.is_object()).map(|b| py::val::eq(at(b, "since"), &since)).unwrap_or(false);
        if g.install_dir() != at_ || !same_since || !self.bench_pending() {
            return;
        }
        if st == "pending" {
            // one chain: a timer already set (by entering the page) is it
            if self.bench_job.is_none() {
                self.bench_job = Some(v.after(BENCH_TICK_MS, Timer::BenchTick));
            }
            return;
        }
        self.bench = Some(json!({"since": since, "state": st, "result": res, "why": why}));
        if st == "ok" {
            let rj = pyjson::from_serde(&res);
            let lines = dlss5_benchmark::summary(Some(&rj)).map(|s| s.lines).unwrap_or_default();
            v.write("", "");
            v.write("=== benchmark ===", "head");
            for ln in lines {
                v.write(&format!("> {ln}"), "ok");
            }
            if let Ok(k) = self.c("benchmark.remember", vec![json!(g.install_dir()), res.clone(), json!(self.installed_route())]) {
                if truthy(&k) {
                    v.write("  kept as a work-area sample for this game", "");
                }
            }
        } else {
            v.write(&format!("!! benchmark: {why}"), "warn");
        }
        v.refresh("game", true);
    }

    /// bench_view: {"state", "on", "off", "why"} with frame rates, or None.
    pub fn bench_view(&self) -> Option<V> {
        let b = self.bench.as_ref().filter(|b| b.is_object())?;
        let st = txt(at(b, "state"));
        let mut out = json!({"state": st, "on": V::Null, "off": V::Null, "why": txt(at(b, "why"))});
        if st == "ok" {
            let rj = pyjson::from_serde(at(b, "result"));
            let sm = dlss5_benchmark::summary(Some(&rj))?;
            out["on"] = json!(sm.on_fps);
            out["off"] = json!(sm.off_fps);
        }
        Some(out)
    }

    // ---------------------------------------------------------- share card
    pub fn make_card(&mut self, v: &mut dyn View) {
        let Some(g) = self.game.clone() else { return };
        if self.busy || !g.installed().unwrap_or(false) {
            return;
        }
        let name = match self.c("gpu.detect", vec![]) {
            Ok(V::Array(a)) if a.len() == 2 => {
                if truthy(&a[0]) {
                    pstr(&a[0])
                } else {
                    String::new()
                }
            }
            _ => String::new(),
        };
        let drv = self.c("gpu.driver_version", vec![]).map(|d| if truthy(&d) { pstr(&d) } else { String::new() }).unwrap_or_default();
        let bench = match &self.bench {
            Some(b) if b.is_object() && at(b, "state").as_str() == Some("ok") => at(b, "result").clone(),
            _ => V::Null,
        };
        let route = self.route.clone();
        v.status(&dlss5_i18n::t!("card.making"));
        let core = self.core.clone();
        v.spawn(Box::new(move |post: &dyn Post| {
            let kw = json!({"route": route, "gpu_name": name, "driver": drv, "bench": bench, "version": dlss5_update::VERSION});
            let gname = g.name.to_string();
            match core.call("sharecard.make", vec![json!(gname), json!(g.exe), kw]) {
                Ok(p) => post.post(Msg::Card { name: gname, path: pstr(&p), said: String::new() }),
                Err(e) if e.isa("CardError") => post.post(Msg::Card { name: gname, path: String::new(), said: e.msg }),
                Err(e) => {
                    let _ = core.call("log.exception", vec![json!("share card")]);
                    post.post(Msg::Card { name: gname, path: String::new(), said: dlss5_installer::cause_of(&e.msg, &e.cls) });
                }
            }
        }));
    }

    pub(crate) fn on_card(&mut self, v: &mut dyn View, name: String, path: String, said: String) {
        if !said.is_empty() {
            v.error(&dlss5_i18n::t!("card.failed"), &said);
            return;
        }
        v.write(&format!("> share card: {path}"), "ok");
        v.status(&dlss5_i18n::t!("card.saved", game = name));
        let folder = py::path::parent(&path);
        if let Err(e) = v.open_url(&folder) {
            v.write(&format!("[fail] could not open the folder ({e})"), "err");
        }
    }

    // ---------------------------------------------------------- settings code
    pub fn settings_code(&mut self) -> String {
        let route = self.route.clone();
        if self.game.is_none() || route.is_empty() {
            return String::new();
        }
        let Ok(o) = self.opts(None) else { return String::new() };
        let oj = o.to_json();
        let dn = at(&oj, "dlssnr").clone();
        let man = json!({
            "path": route,
            "components": if truthy(&dn) { json!({"dlssnr": dn}) } else { json!({}) },
            "nr": if at(&oj, "nr").is_object() { at(&oj, "nr").clone() } else { json!({}) },
            "opti_build": at(&oj, "opti_build"),
            "fg": truthy(at(&oj, "fg")),
            "feed_cfg": if at(&oj, "feed").is_object() { at(&oj, "feed").clone() } else { json!({}) },
            "provider": at(&oj, "provider"),
            "mfg": truthy(at(&oj, "mfg")),
        });
        let Ok(sets) = self.c("community.settings_of", vec![man, json!(route)]) else { return String::new() };
        let sj = if sets.is_null() { None } else { Some(pyjson::from_serde(&sets)) };
        dlss5_setcode::encode(&route, sj.as_ref()).unwrap_or_default()
    }

    // ---------------------------------------------------------- launch the game elsewhere
    /// 'add to Steam': the launch arguments into Steam's shortcut list, for
    /// every account on this PC; while Steam runs, the steps by hand.
    pub fn steam_shortcut(&mut self, v: &mut dyn View) {
        let Some(g) = self.game.clone() else { return };
        if self.busy {
            return;
        }
        let title = dlss5_i18n::t!("launch.steam_title");
        let got = (|| -> PyResult<(bool, Vec<V>)> {
            let running = truthy(&self.c("autopilot.steam_running", vec![])?);
            let files = items(&self.c("autopilot.shortcut_files", vec![])?);
            Ok((running, files))
        })();
        let (running, files) = match got {
            Ok(x) => x,
            Err(e) => {
                v.error(&title, &dlss5_installer::cause_of(&e.msg, &e.cls));
                return;
            }
        };
        if files.is_empty() {
            v.error(&title, &dlss5_i18n::t!("launch.no_steam"));
            return;
        }
        let mut said: Vec<String> = vec![];
        let take = if running { 1 } else { files.len() };
        for f in files.iter().take(take) {
            let text = match self.c("autopilot.steam_shortcut", vec![f.clone(), gj(&g), json!(running)]) {
                Ok(V::Array(a)) if a.len() == 2 => pstr(&a[1]),
                Ok(_) => String::new(),
                Err(e) => dlss5_installer::cause_of(&e.msg, &e.cls),
            };
            if !text.is_empty() && !said.contains(&text) {
                said.push(text);
            }
        }
        if said.is_empty() {
            return;
        }
        let flat: Vec<String> = said.iter().map(|s| s.split_whitespace().collect::<Vec<_>>().join(" ")).collect();
        v.write(&format!("> add to Steam: {}", flat.join(" / ")), "");
        v.info(&title, &said.join("\n\n"));
    }

    /// 'copy command line' / 'copy Playnite action'.
    pub fn copy_launch(&mut self, v: &mut dyn View, what: &str) {
        let Some(g) = self.game.clone() else { return };
        let title = dlss5_i18n::t!("launch.copy_title");
        let r = if what == "playnite" {
            self.c("autopilot.playnite_action", vec![gj(&g)]).map(|d| match d {
                V::Object(m) => m.iter().map(|(k, x)| format!("{k}: {}", pstr(x))).collect::<Vec<_>>().join("\n"),
                _ => String::new(),
            })
        } else {
            self.c("autopilot.launch_line", vec![gj(&g)]).map(|x| if truthy(&x) { pstr(&x) } else { String::new() })
        };
        let text = match r {
            Ok(t) => t,
            Err(e) => {
                v.error(&title, &dlss5_installer::cause_of(&e.msg, &e.cls));
                return;
            }
        };
        if text.is_empty() {
            v.error(&title, &dlss5_i18n::t!("launch.no_exe"));
            return;
        }
        if v.clipboard(&text) {
            v.status(&dlss5_i18n::t!("launch.copied"));
        } else {
            v.info(&title, &text);
        }
    }

    pub fn copy_code(&mut self, v: &mut dyn View) {
        let code = self.settings_code();
        if code.is_empty() {
            v.error(&dlss5_i18n::t!("code.title"), &dlss5_i18n::t!("code.none"));
            return;
        }
        if v.clipboard(&code) {
            v.status(&dlss5_i18n::t!("code.copied", code = code));
            v.write(&format!("> settings code: {code}"), "");
        } else {
            v.info(&dlss5_i18n::t!("code.title"), &code);
        }
    }

    /// 'paste code': a code from the site or a friend, onto this page.
    pub fn paste_code(&mut self, v: &mut dyn View, text: Option<String>) -> PyResult<()> {
        if self.game.is_none() || self.busy || self.support.is_none() {
            return Ok(());
        }
        let text = match text {
            Some(t) => Some(t),
            None => v.ask_text(&dlss5_i18n::t!("code.paste_title"), &dlss5_i18n::t!("code.paste_prompt")),
        };
        let Some(text) = text.filter(|t| !t.trim().is_empty()) else { return Ok(()) };
        let (route, sets) = match dlss5_setcode::decode(Some(&text)) {
            Ok(x) => x,
            Err(e) => {
                v.error(&dlss5_i18n::t!("code.title"), &code_error(e));
                return Ok(());
            }
        };
        if !sup_options(self.support.as_ref()).contains(&route) {
            v.error(&dlss5_i18n::t!("code.title"), &dlss5_i18n::t!("code.not_here", route = dlss::community::route_name(&route)));
            return Ok(());
        }
        if route != self.route {
            self.set_setting(v, "route", json!(route))?;
        }
        let page = self.c("community.page_settings", vec![jv(&sets), json!(route)])?;
        let page = match page {
            V::Object(m) => m,
            _ => Map::new(),
        };
        let mut keys: Vec<String> = page.keys().cloned().collect();
        keys.sort_by_key(|k| k != "opti_build");
        let mut done: Vec<String> = vec![];
        let mut skipped: Vec<String> = vec![];
        for k in keys {
            let val = page[&k].clone();
            let said = match &val {
                V::Bool(b) => if *b { "on" } else { "off" }.to_string(),
                other if k == "workres" => format!("{}%", pstr(other)),
                other => pstr(other),
            };
            if k != "opti_build" && !self.worked_fits(&k, &val)? {
                // a value this game's page does not offer: said, never dropped quietly
                skipped.push(format!("{} {said}", crate::diag::worked_name(&k)));
                continue;
            }
            self.set_setting(v, &k, val.clone())?;
            done.push(format!("{} {said}", crate::diag::worked_name(&k)));
        }
        let extra = if done.is_empty() { String::new() } else { format!(", {}", done.join(", ")) };
        v.write(&format!("> settings code {}: {route}{extra} - press install to put it in", dlss5_setcode::normal(Some(&text))), "ok");
        if !skipped.is_empty() {
            v.write(&format!("  not used here (this game's page does not offer it): {}", skipped.join(", ")), "warn");
        }
        v.status(&dlss5_i18n::t!("code.applied"));
        v.refresh("game", true);
        Ok(())
    }

    // ---------------------------------------------------------- community line, site
    /// {"ok", "n", "route", "url"} for the top of the page, or None.
    pub fn community_line(&self) -> Option<V> {
        let g = self.game.as_ref()?;
        if self.others_for != g.install_dir() {
            return None;
        }
        let rows = self.others.as_ref()?;
        let (route, ok, n) = rows.first()?;
        Some(json!({"ok": ok, "n": n, "route": route, "url": self.site_url()}))
    }

    /// This game's page on the compatibility site (/games/<slug>/).
    pub fn site_url(&self) -> String {
        let base = dlss::community::PAGE_URL;
        let Some(g) = &self.game else { return base.into() };
        let data = self.community.clone().filter(truthy).unwrap_or_else(|| json!({}));
        let entry = self.c("community.for_game", vec![data, gj(g)]).unwrap_or(V::Null);
        let name = match entry.get("name") {
            Some(V::String(s)) if entry.is_object() => s.clone(),
            _ => String::new(),
        };
        let exe = g.exe.as_deref().map(|e| py::path::stem_of(&py::path::name(e))).unwrap_or_default();
        let exe_file = g.exe.as_deref().map(py::path::name).unwrap_or_default();
        let gname = g.name.to_string();
        // the site's own address when its index is here; else its rule
        // (compat_page.slugs): the name, the exe's name when the name is the
        // exe or has no letters, "game" without either
        let known = self.slugs.as_ref().and_then(|m| m.get(&exe_file.to_lowercase())).filter(|_| g.exe.is_some()).map(pstr);
        let mut stem = slugify(&exe);
        if stem.is_empty() {
            stem = "game".into();
        }
        let shown = if name.is_empty() { gname.clone() } else { name.clone() };
        let slug = match known {
            Some(k) if !k.is_empty() => k,
            _ => {
                let s = if shown != exe_file { slugify(&shown) } else { stem.clone() };
                if s.is_empty() { stem } else { s }
            }
        };
        if truthy(&entry) {
            format!("{base}games/{slug}/")
        } else {
            base.into()
        }
    }

    pub fn open_site(&mut self, v: &mut dyn View) {
        let url = self.site_url();
        if let Err(e) = v.open_url(&url) {
            v.write(&format!("[fail] could not open the browser ({e})"), "err");
        }
    }

    // ---------------------------------------------------------- repair, rollback, crash
    pub fn repair_offer(&self) -> String {
        let up = self.x30("updated");
        if self.game.is_none() || self.busy || !up.is_object() || !truthy(at(&up, "offer")) {
            return String::new();
        }
        txt(at(&up, "text"))
    }

    pub fn repair(&mut self, v: &mut dyn View) {
        if !self.repair_offer().is_empty() {
            self.job(v, "repair");
        }
    }

    pub fn rollback_offer(&self) -> bool {
        let Some(g) = &self.game else { return false };
        let Some(r) = self.result.as_ref().filter(|r| r.is_object()) else { return false };
        if self.busy || !g.installed().unwrap_or(false) {
            return false;
        }
        if at(r, "kind").as_str() != Some("diagnosis") || truthy(at(r, "ok")) {
            return false;
        }
        truthy(&self.x30("worked"))
    }

    pub fn rollback(&mut self, v: &mut dyn View) {
        let Some(g) = self.game.clone() else { return };
        if !self.rollback_offer() {
            return;
        }
        let chk = match self.c("installer.rollback_check", vec![gj(&g)]) {
            Ok(c) => c,
            Err(e) => {
                v.error(&dlss5_i18n::t!("rollback.title"), &dlss5_installer::cause_of(&e.msg, &e.cls));
                return;
            }
        };
        if !chk.is_object() || !truthy(at(&chk, "ok")) {
            let said = if chk.is_object() { txt(at(&chk, "text")) } else { String::new() };
            v.error(&dlss5_i18n::t!("rollback.title"), &said);
            return;
        }
        if !v.ask(&dlss5_i18n::t!("rollback.title"), &txt(at(&chk, "text")), &dlss5_i18n::t!("btn.rollback"), &dlss5_i18n::t!("btn.cancel"), false) {
            return;
        }
        self.job(v, "rollback");
    }

    pub fn crash_offer_text(&self) -> String {
        let co = self.x30("crash");
        let Some(g) = &self.game else { return String::new() };
        if self.busy || !g.installed().unwrap_or(false) || !co.is_object() {
            return String::new();
        }
        if truthy(at(&co, "offer")) {
            txt(at(&co, "text"))
        } else {
            String::new()
        }
    }

    // ---------------------------------------------------------- own files, proxy name, cards
    fn own_types(kind: &str) -> Vec<(&'static str, &'static str)> {
        let mut t = match kind {
            "dlssnr" => vec![("nvngx_dlssnr.dll", "nvngx_dlssnr.dll"), ("dll", "*.dll")],
            "optiscaler" => vec![("OptiScaler package", "*.zip *.7z")],
            "reshade" => vec![("ReShade DLL", "ReShade64.dll ReShade32.dll *.dll")],
            _ => vec![("DLSS5-Feeder add-on", "*.addon64 *.addon32")],
        };
        t.push(("all files", "*.*"));
        t
    }

    /// own_value: the file name a 'your own file' row shows, "" for the download.
    pub fn own_value(&self, key: &str) -> String {
        match self.settings.get(key) {
            // Path(p).name: either separator
            Some(V::String(p)) if !p.is_empty() => p.rsplit(['/', '\\']).next().unwrap_or("").to_string(),
            _ => String::new(),
        }
    }

    /// pick_own: the file, checked the way a download is before it is kept.
    pub fn pick_own(&mut self, v: &mut dyn View, key: &str) -> PyResult<()> {
        let Some(g) = self.game.clone() else { return Ok(()) };
        if self.busy || !OWN_ROWS.contains(&key) || !self.shown_setting(key)? {
            return Ok(());
        }
        let kind = &key[4..];
        let name = dlss5_installer::own_name(kind);
        let Some(p) = v.pick_file(&format!("your own {name}"), &Self::own_types(kind)) else { return Ok(()) };
        if p.is_empty() {
            return Ok(());
        }
        let p = py::path::pathlib_str(&p);
        let oj = self.opts(None)?.to_json();
        let why = match self.c("installer.own_file_problem", vec![json!(kind), json!(p), gj(&g), oj]) {
            Ok(w) => pstr(&w),
            Err(e) => dlss5_installer::cause_of(&e.msg, &e.cls),
        };
        if truthy(&json!(why)) {
            v.error(&dlss5_i18n::t!("set.own_file"), &why);
            return Ok(());
        }
        self.settings.insert(key.into(), json!(p));
        v.write(&format!("> {name}: your own file {} - press install to use it", py::path::name(&p)), "ok");
        v.refresh("game", true);
        Ok(())
    }

    pub fn clear_own(&mut self, v: &mut dyn View, key: &str) {
        if !OWN_ROWS.contains(&key) || self.busy || !self.settings.get(key).map(truthy).unwrap_or(false) {
            return;
        }
        self.settings.insert(key.into(), json!(""));
        v.refresh("game", true);
    }

    /// alt_proxy_offer: the game ran and never loaded the proxy, and another
    /// name this route loads under is free; "".
    pub fn alt_proxy_offer(&self) -> String {
        let Some(g) = &self.game else { return String::new() };
        let alt = self.x30("alt_proxy");
        let V::Array(a) = &alt else { return String::new() };
        if self.busy || !g.installed().unwrap_or(false) || a.len() != 2 {
            return String::new();
        }
        let inst = self.installed_route();
        let key = if inst == dlss::OPTI { "opti_proxy" } else { "reshade_proxy" };
        if self.route != inst || !self.shown_setting(key).unwrap_or(false) {
            return String::new();
        }
        pstr(&a[1])
    }

    pub fn alt_proxy_name(&self) -> String {
        match self.x30("alt_proxy") {
            V::Array(a) if a.len() == 2 => pstr(&a[0]),
            _ => String::new(),
        }
    }

    pub fn use_alt_proxy(&mut self, v: &mut dyn View) -> PyResult<()> {
        if self.alt_proxy_offer().is_empty() {
            return Ok(());
        }
        let key = if self.route == dlss::OPTI { "opti_proxy" } else { "reshade_proxy" };
        let name = self.alt_proxy_name();
        self.set_setting(v, key, json!(name))?;
        self.install(v)
    }

    /// adapters_view: the PC's graphics cards [(name, memory, arch)] and,
    /// with two or more, why NR cannot run on the second one.
    pub fn adapters_view(&self) -> Option<(Vec<(String, String, String)>, String)> {
        let V::Array(cards) = self.x30("adapters") else { return None };
        if cards.is_empty() {
            return None;
        }
        let mut rows = vec![];
        for a in &cards {
            let mb = match at(a, "vram_mb") {
                V::Number(n) if n.is_i64() || n.is_u64() => n.as_i64(),
                _ => None,
            };
            let mem = match mb {
                Some(m) if m >= 1024 => format!("{:.0} GB", m as f64 / 1024.0),
                Some(m) if m > 0 => format!("{m} MB"),
                _ => String::new(),
            };
            let name = match at(a, "name") {
                n if truthy(n) => pstr(n),
                _ => match at(a, "vendor") {
                    x if truthy(x) => pstr(x),
                    _ => "?".to_string(),
                },
            };
            let arch = match at(a, "arch") {
                x if truthy(x) => pstr(x),
                _ => String::new(),
            };
            rows.push((name, mem, arch));
        }
        let sec = self.x30("second_gpu");
        let why = if sec.is_object() && rows.len() > 1 {
            match at(&sec, "why") {
                x if truthy(x) => pstr(x),
                _ => String::new(),
            }
        } else {
            String::new()
        };
        Some((rows, why))
    }

    /// untried_line: the offered routes nobody has a result for here, best
    /// first, when every route reported for the game failed; "".
    pub fn untried_line(&self) -> String {
        let Some(g) = &self.game else { return String::new() };
        match &self.untried {
            Some((w, names)) if *w == g.install_dir() && !names.is_empty() => dlss5_i18n::t!(
                "page.untried",
                routes = names.iter().map(|r| dlss::community::route_name(r)).collect::<Vec<_>>().join(", ")
            ),
            _ => String::new(),
        }
    }

    pub fn install_nr_off(&mut self, v: &mut dyn View) -> PyResult<()> {
        if self.crash_offer_text().is_empty() {
            return Ok(());
        }
        self.crash_guard = true;
        self.set_setting(v, "nr_off", json!(true))?;
        self.install(v)
    }

    /// repair / rollback: an install with the folder's own record.
    fn job(&mut self, v: &mut dyn View, kind: &str) {
        let Some(g) = self.game.clone() else { return };
        if self.busy {
            return;
        }
        self.busy = true;
        self.action = "installing".into();
        self.progress = Some((json!(0), json!("starting")));
        self.job_game = Some(g.clone());
        self.result = None;
        let route = self.route.clone();
        v.write("", "");
        v.write(&format!("=== {}: {kind} ===", g.name), "head");
        v.refresh("game", true);
        let core = self.core.clone();
        let name = format!("installer.{kind}");
        let kind = kind.to_string();
        v.spawn(Box::new(move |post: &dyn Post| {
            let r = core.call_with(&name, vec![gj(&g)], &mut |ev, a| {
                let a0 = a.first().cloned().unwrap_or(V::Null);
                match ev {
                    "step" => post.post(Msg::Step(a0, a.get(1).cloned().unwrap_or(V::Null), a.get(2).cloned().unwrap_or(V::Null))),
                    "prog" => post.post(Msg::Prog(a0, a.get(1).cloned().unwrap_or(V::Null))),
                    _ => post.post(Msg::Log(pstr(&a0), String::new())),
                }
                Ok(V::Null)
            });
            match r {
                Ok(rep) => post.post(Msg::Installed { g, rep, route }),
                Err(e) if e.isa("InstallError") => post.post(Msg::Fail { g: Some(g), text: e.msg }),
                Err(e) => {
                    let _ = core.call("log.exception", vec![json!(kind)]);
                    post.post(Msg::Fail { g: Some(g), text: tb(&e) });
                }
            }
        }));
    }

    // ---------------------------------------------------------- launch arguments, groups, notes
    pub fn launch_args(&self) -> String {
        let a = self.x30("launch_args");
        if truthy(&a) {
            pstr(&a)
        } else {
            String::new()
        }
    }

    pub fn edit_launch_args(&mut self, v: &mut dyn View) {
        let Some(g) = self.game.clone() else { return };
        if self.busy {
            return;
        }
        let cur = self.launch_args();
        let Some(text) = v.ask_text_initial(&dlss5_i18n::t!("set.launch_args"), &dlss5_i18n::t!("set.launch_args.prompt"), &cur) else { return };
        let kept = match self.c("prefs.set_launch_args", vec![json!(g.install_dir()), json!(text)]) {
            Ok(k) => k,
            Err(e) => {
                v.error(&dlss5_i18n::t!("set.launch_args"), &dlss5_installer::cause_of(&e.msg, &e.cls));
                return;
            }
        };
        let kept = if truthy(&kept) { pstr(&kept) } else { String::new() };
        self.x30_set("launch_args", json!(kept));
        v.write(&if kept.is_empty() { "> launch arguments cleared".to_string() } else { format!("> launch arguments: {kept}") }, "");
        v.refresh("game", true);
    }

    pub fn group_changed(&mut self, group: &str) -> PyResult<bool> {
        for k in reset_keys(group) {
            if self.shown_setting(k)? && self.changed(k)? {
                return Ok(true);
            }
        }
        Ok(false)
    }

    /// One group of the settings panel back to auto, the rest kept.
    pub fn reset_group(&mut self, v: &mut dyn View, group: &str) -> PyResult<()> {
        let keys = reset_keys(group);
        if keys.is_empty() || self.game.is_none() || self.busy {
            return Ok(());
        }
        let d = self.defaults();
        for k in keys {
            if *k == "dxvk" {
                let e = self.entry_or_empty().dxvk.unwrap_or(false);
                self.settings.insert("dxvk".into(), json!(e));
            } else if *k == "workres" {
                let w = if self.route == dlss::OPTI { dlss5_optiscaler::NR_SCALE_DEFAULT } else { 100 };
                self.settings.insert("workres".into(), json!(w));
            } else if let Some(x) = d.get(*k) {
                self.settings.insert(k.to_string(), x.clone());
            }
        }
        self.refresh_notes()?;
        v.write(&format!("> {group} settings are back on auto"), "");
        v.refresh("game", true);
        Ok(())
    }

    /// One line about the value chosen in a dropdown, where its name alone
    /// does not say it; "" elsewhere.
    pub fn option_note(&self, key: &str) -> String {
        let v = self.settings.get(key).cloned().unwrap_or(V::Null);
        let as_int = |x: &V| match x {
            V::Number(n) if n.is_i64() => n.as_i64(),
            _ => None,
        };
        match key {
            "opti_build" => {
                let b = if truthy(&v) { pstr(&v) } else { String::new() };
                let full = dlss5_optiscaler::BUILDS.iter().find(|x| x.0 == b).map(|x| x.1.to_string()).unwrap_or_default();
                let rest = full.split_once("  -  ").map(|x| x.1.to_string()).unwrap_or_default();
                let k = format!("opt.opti_build.{}", if b.is_empty() { "default" } else { b.as_str() });
                dlss5_i18n::t_or(&k, &rest, &[])
            }
            "nr_preset" => match as_int(&v) {
                Some(p) if p != 0 => {
                    let name = dlss5_optiscaler::NR_PRESETS.iter().find(|x| x.0 == p).map(|x| x.1.to_lowercase()).unwrap_or_default();
                    let fam = if name.contains("int8") {
                        "int8"
                    } else if name.contains("fp8") {
                        "fp8"
                    } else if name.contains("nvfp4") {
                        "nvfp4"
                    } else {
                        ""
                    };
                    if fam.is_empty() {
                        String::new()
                    } else {
                        dlss5_i18n::t(&format!("opt.nr_preset.{fam}"), &[])
                    }
                }
                _ => String::new(),
            },
            "preset" => match as_int(&v) {
                Some(p) => {
                    let label = dlss5_feedcfg::PRESETS.iter().find(|x| x.0 == p).map(|x| x.1.to_string()).unwrap_or_default();
                    if label.contains("legacy CNN") {
                        dlss5_i18n::t!("opt.preset.cnn")
                    } else if label.contains("transformer") {
                        dlss5_i18n::t!("opt.preset.transformer")
                    } else {
                        String::new()
                    }
                }
                None => String::new(),
            },
            "nr_passes" => match as_int(&v) {
                Some(n @ (2 | 3)) => dlss5_i18n::t!("opt.nr_passes.n", n = n),
                _ => String::new(),
            },
            "fps_cap" => match as_int(&v) {
                Some(c) if c != 0 => dlss5_i18n::t!("opt.fps_cap.on"),
                _ => String::new(),
            },
            _ => String::new(),
        }
    }
}

