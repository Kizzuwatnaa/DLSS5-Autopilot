//! Notes before the install, the diagnosis, Windows' fault record, tuning,
//! sharing, and what to press in the game.

use dlss5_core::py;
use dlss5_dlss as dlss;
use dlss5_net::sources;
use serde_json::{json, Map};

use crate::control::{api_of, bits_eq, pj, same, sl, sup_options};
use crate::*;

fn feeder_key(t: &str) -> Vec<i64> {
    sources::feeder_key(Some(t))
}

impl GameControl {
    /// The class of game the shared tables count this one under.
    pub fn game_class(&self) -> String {
        let (Some(g), Some(sup)) = (&self.game, &self.support) else { return String::new() };
        dlss::community::game_class(Some(&api_of(g)), truthy(at(sup, "native_dlss")), &txt(at(sup, "upscaler")))
    }

    pub(crate) fn community_note(&mut self, v: &mut dyn View) {
        let Some(g) = self.game.clone() else { return };
        let (route, applies) = (self.route.clone(), self.work_applies(None));
        let klass = self.game_class();
        let offer = sup_options(self.support.as_ref());
        let want_slugs = self.slugs.is_none();
        if want_slugs {
            self.slugs = Some(Map::new());
        }
        let core = self.core.clone();
        v.spawn(Box::new(move |post: &dyn Post| {
            if want_slugs {
                post.post(Msg::Slugs(crate::v30::site_slugs(&*core)));
            }
            type Found = (V, V, Vec<V>, Option<Vec<(String, i64, i64)>>, String);
            let r = (|| -> PyResult<Found> {
                let data = core.call("community.fetch", vec![])?;
                let entry = core.call("community.for_game", vec![data.clone(), gj(&g)])?;
                let drv = txt(&core.call("gpu.driver_version", vec![])?);
                let mut lines = py_list(&core.call("community.advice", vec![entry.clone(), json!(route), json!(drv)])?)?;
                if lines.is_empty() {
                    // Nobody (or too few) reported this game: what games
                    // like it did, as counts.
                    let x = core.call("community.class_line", vec![data.clone(), json!(klass), json!(route), json!(offer)])?;
                    lines = if truthy(&x) { vec![x] } else { vec![] };
                }
                let said = core.call("community.driver_note", vec![data.clone(), json!(drv), json!(route)])?;
                if truthy(&said) {
                    lines.push(said);
                }
                Ok((data, entry.clone(), lines, route_rows(&entry), drv))
            })();
            let Ok((data, entry, mut lines, rows, drv)) = r else { return };
            if applies {
                if let Ok(said) = core.call("community.measured_note", vec![entry, json!(route)]) {
                    if truthy(&said) {
                        lines.push(said);
                    }
                }
            }
            // a game where every shared result failed: the route on the page
            // is one nobody has reported here yet
            if let Ok(said) = core.call("community.untried_note", vec![data.clone(), gj(&g), json!(route)]) {
                if truthy(&said) {
                    lines.push(said);
                }
            }
            // "apply what worked (n of m)": the settings enough working
            // results on this route agree on, as the page's own names
            let worked = match core.call("community.worked_settings", vec![data.clone(), gj(&g), json!(route)]) {
                Ok(V::Array(a)) if a.len() == 3 && truthy(&a[0]) => core
                    .call("community.page_settings", vec![a[0].clone(), json!(route)])
                    .ok()
                    .map(|p| (route.clone(), p, a[1].clone(), a[2].clone())),
                _ => None,
            };
            // every route reported here failed: the offered ones nobody has
            // a result for, best-ranked first (the notes promise the list)
            let untried = match core.call("community.untried_routes", vec![data.clone(), gj(&g), json!(offer), json!(klass), json!(drv)]) {
                Ok(V::Array(names)) if !names.is_empty() => match core.call("community.untried_note", vec![data.clone(), gj(&g), names[0].clone()]) {
                    Ok(n) if truthy(&n) => names.iter().filter_map(|x| x.as_str().map(String::from)).collect(),
                    _ => vec![],
                },
                _ => vec![],
            };
            post.post(Msg::Community { at: g.install_dir(), data: Some(data), lines: lines.iter().map(pstr).collect(), rows, worked, untried: Some(untried) });
        }));
    }

    pub(crate) fn on_community(&mut self, v: &mut dyn View, at_: String, data: Option<V>, lines: Vec<String>, rows: Option<Vec<(String, i64, i64)>>, worked: Option<(String, V, V, V)>) {
        if let Some(d) = data {
            if !d.is_null() {
                self.community = Some(d);
            }
        }
        match &self.game {
            Some(g) if py::path::eq(&g.install_dir(), &at_) => {}
            _ => return,
        }
        if let Some((r, page, n, of)) = worked {
            match self.worked.iter_mut().find(|w| w.0 == r) {
                Some(w) => w.1 = (page, n, of),
                None => self.worked.push((r, (page, n, of))),
            }
        }
        if rows.is_some() {
            self.others = rows;
            self.others_for = at_;
        }
        if !lines.is_empty() {
            v.write("", "");
            v.write("=== what other people found ===", "head");
            for ln in lines {
                v.write(&format!("> {ln}"), "");
            }
        }
        v.refresh("game", true);
    }

    pub(crate) fn hdr_note(&mut self, v: &mut dyn View, tag: &str) {
        if !(self.route.is_empty() || self.route == dlss::FEEDER) {
            return;
        }
        match self.c("gpu.hdr_on", vec![]) {
            Ok(V::Bool(true)) => {}
            _ => return,
        }
        if !tag.is_empty() && feeder_key(tag) >= feeder_key(sources::FEEDER_HDR_MIN) {
            return;
        }
        let m = sources::FEEDER_HDR_MIN;
        if !tag.is_empty() {
            v.write(&format!("!! this display is in HDR, and feeder {tag} is older than {m} - its highlights come out blown or flat. Set 'feeder build' back to the newest release, or turn HDR off in Windows while you play."), "warn");
        } else {
            v.write(&format!("> this display is in HDR: feeder {m} or newer handles it, and the newest release will normally be that."), "");
        }
    }

    // ================================================================ diagnosis
    pub fn diagnose(&mut self, v: &mut dyn View) {
        let Some(g) = self.game.clone() else { return };
        if self.busy {
            return;
        }
        self.busy = true;
        self.action = "diagnosing".into();
        self.job_game = Some(g.clone());
        let route = self.route.clone();
        let fallback = self.settings.get("workres").cloned().unwrap_or(json!(100));
        let applies = self.work_applies(None);
        let core = self.core.clone();
        v.spawn(Box::new(move |post: &dyn Post| {
            let dir = g.install_dir();
            let r = (|| -> PyResult<Msg> {
                let lf = core.call("installer.last_failure", vec![json!(dir)])?;
                let rep = core.call("diagnose.analyse", vec![json!(dir), lf])?;
                let m = if applies && truthy(at(&rep, "ran")) { measure_session(&*core, &dir, &route, &fallback) } else { None };
                Ok(Msg::Diagnosed { at: dir.clone(), rep, measured: m })
            })();
            match r {
                Ok(m) => post.post(m),
                Err(e) => {
                    let _ = core.call("log.exception", vec![json!("reading the logs back")]);
                    post.post(Msg::Diagfail(tb(&e)));
                }
            }
        }));
        v.refresh("game", true);
    }

    pub(crate) fn on_diagnosed(&mut self, v: &mut dyn View, at_: String, rep: V, measured: Option<V>) -> PyResult<()> {
        self.idle(v);
        let Some(g) = self.game.clone() else { return Ok(()) };
        if !py::path::eq(&g.install_dir(), &at_) {
            return Ok(());
        }
        self.last_diag = Some(rep.clone());
        v.write("", "");
        let lt = at(&rep, "log_time");
        v.write(&format!("=== diagnosis{} ===", if truthy(lt) { format!(" :: log {}", pstr(lt)) } else { String::new() }), "head");
        let verdict = pstr(at(&rep, "verdict"));
        let working = verdict.starts_with("Working");
        v.write(&format!("> {verdict}"), if working { "ok" } else if truthy(at(&rep, "ran")) { "warn" } else { "err" });
        for f in items(at(&rep, "findings")) {
            let level = pstr(at(&f, "level"));
            let (mark, tag) = match level.as_str() {
                "ok" => ("[ok]  ", "ok"),
                "warn" => ("[!!]  ", "warn"),
                "bad" => ("[fail]", "err"),
                "info" => ("[--]  ", ""),
                _ => return Err(PyErr::new("KeyError", py::repr::repr_str(&level))),
            };
            v.write(&format!("{mark} {}", pstr(at(&f, "title"))), tag);
            if truthy(at(&f, "detail")) {
                v.write(&format!("        {}", pstr(at(&f, "detail"))), "");
            }
        }
        self.seen_exe = crate::control::seen_other_exe_for(&*self.core, Some(&g));
        let now = self.c("time.time", vec![])?;
        self.result = Some(json!({"kind": "diagnosis", "ok": working, "ran": truthy(at(&rep, "ran")), "title": verdict,
            "at": now, "findings": top_findings(&rep)}));
        self.card_measured = measured.clone();
        self.record_verdict(&rep, measured.as_ref())?;
        if !working {
            self.what_next(v, &rep);
            v.write("", "");
            v.write("> stuck? 'report a bug' is under help - the diagnosis above and the log tail go into the report, you post it.", "head");
        }
        self.autotune(v, &rep, measured.as_ref())?;
        self.windows_crash(v);
        if working && self.last_crash.is_none() {
            self.remember_working("did_it_work");
        }
        self.reread_session(v);
        v.refresh("game", false);
        Ok(())
    }

    /// What the card says afterwards: only the tool's own reading of a session.
    pub(crate) fn record_verdict(&mut self, rep: &V, measured: Option<&V>) -> PyResult<()> {
        let Some(g) = self.game.clone() else { return Ok(()) };
        if !g.installed()? {
            return Ok(());
        }
        let fps = measured.map(|m| at(m, "fps").clone()).unwrap_or(V::Null);
        let fps_v = match &fps {
            V::Bool(true) => json!(1),
            V::Number(n) if n.as_f64() != Some(0.0) => json!(py::ops::round_int(n.as_f64().unwrap_or(0.0))?.to_i64()),
            _ => V::Null,
        };
        let verdict = pstr(at(rep, "verdict"));
        self.verdicts.insert(
            g.install_dir(),
            json!({"ok": verdict.starts_with("Working") && self.last_crash.is_none(), "said": first_sentence(&verdict, 90), "fps": fps_v}),
        );
        self.c("prefs.set_", vec![json!("last_verdicts"), V::Object(self.verdicts.clone())])?;
        Ok(())
    }

    pub(crate) fn what_next(&mut self, v: &mut dyn View, rep: &V) {
        let Some(g) = self.game.clone() else { return };
        let r = txt(at(rep, "route"));
        let tried = if !r.is_empty() { r } else { self.route.clone() };
        let offer = sup_options(self.support.as_ref());
        let klass = self.game_class();
        let core = self.core.clone();
        v.spawn(Box::new(move |post: &dyn Post| {
            let r = (|| -> PyResult<(V, Vec<String>)> {
                let data = core.call("community.fetch", vec![])?;
                let a = core.call("community.next_route", vec![data.clone(), gj(&g), json!(tried), json!(offer), json!(klass)])?;
                let drv = txt(&core.call("gpu.driver_version", vec![])?);
                let b = core.call("community.driver_note", vec![data.clone(), json!(drv), json!(tried)])?;
                Ok((data, [a, b].iter().filter(|x| truthy(x)).map(pstr).collect()))
            })();
            let Ok((data, lines)) = r else { return };
            if !lines.is_empty() {
                post.post(Msg::Community { at: g.install_dir(), data: Some(data), lines, rows: None, worked: None, untried: None });
            }
        }));
    }

    pub(crate) fn windows_crash(&mut self, v: &mut dyn View) {
        let Some(g) = self.game.clone() else { return };
        self.last_crash = None;
        let exe = crate::control::exe_name(&g);
        if exe.is_empty() {
            return;
        }
        let at_ = g.install_dir();
        let r = (|| -> PyResult<(V, String, Vec<String>)> {
            let s = self.c("diagnose._installed_at", vec![json!(at_)])?;
            let since = if truthy(&s) { s } else { json!(0.0) };
            let man = or_dict(self.c("diagnose._manifest", vec![json!(at_)])?);
            let proxy = txt(&dget(&man, "proxy")?);
            let written = py_list(&dget(&man, "files")?)?.iter().filter_map(|f| f.as_str().map(String::from)).collect();
            Ok((since, proxy, written))
        })();
        let (since, proxy, written) = r.unwrap_or((json!(0.0), String::new(), vec![]));
        let core = self.core.clone();
        v.spawn(Box::new(move |post: &dyn Post| {
            let r = (|| -> PyResult<(V, V)> {
                let c = core.call("wincrash.last_crash", vec![json!(exe), json!({"since": since})])?;
                let said = core.call("wincrash.describe", vec![c.clone(), json!(proxy), json!(written)])?;
                Ok((c, said))
            })();
            let Ok((c, said)) = r else { return };
            if truthy(&said) {
                let s = items(&said);
                let p = (s.first().map(pstr).unwrap_or_default(), s.get(1).map(pstr).unwrap_or_default());
                post.post(Msg::Wincrash { at: at_, crash: c, said: p });
            }
        }));
    }

    pub(crate) fn on_wincrash(&mut self, v: &mut dyn View, at_: String, crash: V, said: (String, String)) -> PyResult<()> {
        let Some(g) = self.game.clone() else { return Ok(()) };
        if !py::path::eq(&g.install_dir(), &at_) {
            return Ok(());
        }
        let dir = g.install_dir();
        self.last_crash = if crash_counts(&*self.core, &crash, &dir)? { Some(crash.clone()) } else { None };
        v.write("", "");
        v.write("=== what Windows recorded ===", "head");
        if crash_is_this_session(&*self.core, &crash, &dir) && self.last_crash.is_none() {
            // #289: played, closed on purpose, and a fault as the process went
            let said0 = note_closing_fault(self.last_diag.as_mut(), &crash);
            v.write(&format!("[--]   {said0}"), "");
            v.write(CLOSING_FAULT_NOTE, "");
        } else {
            v.write(&format!("[fail] {}", said.0), "err");
            v.write(&format!("        {}", said.1), "");
        }
        self.crash_overrides(v, &crash)?;
        if let Some(d) = self.last_diag.clone() {
            let m = self.measured.clone();
            self.record_verdict(&d, m.as_ref())?;
        }
        v.refresh("game", true);
        Ok(())
    }

    /// A recorded fault outranks a log that stopped in a good place (#98, #171).
    pub fn crash_overrides(&mut self, v: &mut dyn View, crash: &V) -> PyResult<()> {
        let (Some(mut d), Some(g)) = (self.last_diag.clone(), self.game.clone()) else { return Ok(()) };
        let dir = g.install_dir();
        let working = pstr(at(&d, "verdict")).starts_with("Working");
        let never_ran = truthy(at(&d, "never_ran"));
        let pending = waiting_verdict(Some(&d));
        if !working && !never_ran && !pending {
            return Ok(());
        }
        if !crash_counts(&*self.core, crash, &dir)? {
            return Ok(());
        }
        let m = txt(at(crash, "module"));
        let exe = crash.get("exe").map(pstr).unwrap_or_else(|| "the game".into());
        let in_mod = if m.is_empty() { ".".to_string() } else { format!(" in {m}.") };
        if pending && !never_ran {
            // #748: "play once and check again" over a game that crashed 2 s
            // after ReShade's last line.
            d["verdict"] = json!(crashed_waiting(&m));
            let keep: Vec<V> = items(at(&d, "findings"))
                .into_iter()
                .filter(|f| !format!("{} {}", pstr(at(f, "title")), pstr(at(f, "detail"))).contains("play once and check again"))
                .collect();
            d["findings"] = V::Array(keep);
            rep_add(&mut d, "bad", &format!("Windows recorded {exe} faulting{in_mod}"), "ReShade had loaded, and the game crashed before the add-on wrote a line of its own.")?;
            self.last_diag = Some(d.clone());
            self.reprint_verdict(v, &d);
            return Ok(());
        }
        if never_ran {
            if !fault_in_this_folder(crash, &dir) {
                return Ok(());
            }
            d["verdict"] = json!(format!("It started, and nothing here recorded the session - Windows recorded the fault{in_mod}"));
            d["never_ran"] = json!(false);
            let keep: Vec<dlss5_diagnose_model::Finding> = items(at(&d, "findings"))
                .iter()
                .filter(|f| {
                    let t = pstr(at(f, "title"));
                    !t.starts_with("If you DID start it") && !t.starts_with("The likeliest reason:")
                })
                .map(|f| dlss5_diagnose_model::Finding { level: pstr(at(f, "level")), title: pstr(at(f, "title")), detail: pstr(at(f, "detail")) })
                .collect();
            let kept = dlss5_diagnose_model::drop_never_ran(&keep);
            d["findings"] = V::Array(kept.iter().map(|f| json!({"level": f.level, "title": f.title, "detail": f.detail})).collect());
            rep_add(&mut d, "bad", &format!("Windows recorded {exe} faulting{in_mod}"), "So it was started. Nothing here wrote a line that describes this session - a fault on record, and no session of our own in the logs.")?;
            self.last_diag = Some(d.clone());
            self.reprint_verdict(v, &d);
            let route = pstr(at(&d, "route"));
            let drop = if route == "optiscaler" {
                "'loads as'"
            } else if route == "remix" {
                ""
            } else {
                "'reshade loads as'"
            };
            let after = if !drop.is_empty() {
                format!("and if it faults the same way, try another name in the {drop} setting.")
            } else {
                "and if it faults the same way, say so in an issue with this report - a game that dies before anything loads is worth a look.".into()
            };
            v.write(&format!("> so it WAS started: nothing here recorded the session, and Windows recorded the game faulting - which is what a game that dies before the add-ons load looks like. Uninstall, check the game starts on its own, then install again - {after}"), "warn");
            return Ok(());
        }
        d["verdict"] = json!(format!("It ran, and then the game crashed - Windows recorded the fault{in_mod}"));
        self.last_diag = Some(d.clone());
        self.reprint_verdict(v, &d);
        v.write("", "");
        v.write("> the neural pass did run, so the install is right - but Windows recorded this game faulting afterwards, and a session that ends in a crash is not a working one.", "warn");
        if pstr(at(&d, "route")) == "optiscaler" {
            v.write("> the test that splits it in two: open OptiScaler.ini beside the game, set Enabled=false under [DlssNr], and start it again. Survives = the neural pass is what crashes it (Dragon's Dogma 2, #98) - set it back to true and try another 'optiscaler build', or switch the route to feeder. Still crashes = the fault is OptiScaler's or the game's own, and neural rendering was never the reason.", "warn");
        } else {
            v.write("> the test that splits it in two: uninstall (the game's own files go back) and play the same spot again. Still crashes = the game or another mod, and this was never it. Survives = it is what we installed - say so in an issue with this report, and the module Windows named above says whose it is.", "warn");
        }
        Ok(())
    }

    fn reprint_verdict(&mut self, v: &mut dyn View, rep: &V) {
        v.write("", "");
        let verdict = pstr(at(rep, "verdict"));
        v.write(&format!("> {verdict}"), if verdict.starts_with("Working") { "ok" } else { "err" });
        if let Some(f) = items(at(rep, "findings")).last() {
            let t = pstr(at(f, "title"));
            if pstr(at(f, "level")) == "bad" && t.contains("faulting") {
                v.write(&format!("[fail] {t}"), "err");
                if truthy(at(f, "detail")) {
                    v.write(&format!("        {}", pstr(at(f, "detail"))), "");
                }
            }
        }
        if let Some(r) = self.result.as_mut() {
            if at(r, "kind").as_str() == Some("diagnosis") {
                r["ok"] = json!(verdict.starts_with("Working"));
                r["title"] = json!(verdict);
                r["findings"] = top_findings(rep);
            }
        }
    }

    // ---------------------------------------------------------------- tuning and sharing
    pub fn target(&self) -> i64 {
        // a hand-edited settings file can hold anything: 1e999 overflows int()
        let t = &self.target_fps;
        let s = if truthy(t) { pstr(t) } else { "0".into() };
        let s = py::strip(&s);
        let v = if s.is_empty() { Some(0) } else { py::ops::int_float(&json!(s)) };
        match v {
            Some(v) if (20..=480).contains(&v) => v,
            _ => 0,
        }
    }

    fn autotune(&mut self, v: &mut dyn View, rep: &V, measured: Option<&V>) -> PyResult<()> {
        self.tune = None;
        self.measured = None;
        self.measured_rows = None;
        let target = self.target();
        let Some(g) = self.game.clone() else { return Ok(()) };
        let Some(m) = measured.cloned() else { return Ok(()) };
        if !truthy(at(rep, "ran")) {
            return Ok(());
        }
        let r = (|| -> PyResult<()> {
            let dir = g.install_dir();
            if m.get("from_config").map(truthy).unwrap_or(true) {
                self.c("autotune.remember", vec![json!(dir), m.clone()])?;
            }
            self.measured = Some(m.clone());
            let rows = self.c("autotune.history", vec![json!(dir)])?;
            self.measured_rows = Some(rows.clone());
            let cost = py_list(&self.c("autotune.cost_lines", vec![rows.clone(), m.clone()])?)?;
            if !cost.is_empty() {
                v.write("", "");
                v.write("=== what the work area costs here ===", "head");
                for ln in &cost {
                    v.write(&format!("> {}", pstr(ln)), "");
                }
            }
            if target == 0 {
                if !cost.is_empty() {
                    v.write("> set \"aim for\" in settings and the next session turns this into a setting, not just a number to read.", "head");
                }
                return Ok(());
            }
            // one session of the person's own: the shared results for this
            // game on this route are the second point
            let cached = self.c("community.cached", vec![])?;
            let entry = self.c("community.for_game", vec![cached, gj(&g)])?;
            let sug = self.c("autotune.suggest", vec![rows, json!(target), at(&m, "resolution").clone(), json!(self.route), m.clone(), entry])?;
            if sug.is_null() {
                return Ok(());
            }
            v.write("", "");
            v.write(&format!("=== aiming for {target} fps ==="), "head");
            for ln in py_list(at(&sug, "lines"))? {
                v.write(&format!("> {}", pstr(&ln)), "");
            }
            if !py::val::eq(at(&sug, "resolution"), at(&m, "resolution")) {
                self.tune = Some(sug);
            }
            Ok(())
        })();
        if r.is_err() {
            let _ = self.c("log.exception", vec![json!("working out what the session cost")]);
        }
        Ok(())
    }

    pub fn measured_for(&self, route: &str) -> V {
        let (Some(m), Some(g)) = (&self.measured, &self.game) else { return json!({}) };
        if txt(at(m, "route")) != route {
            return json!({});
        }
        let r = (|| -> PyResult<V> {
            let rows = match &self.measured_rows {
                Some(r) => r.clone(),
                None => self.c("autotune.history", vec![json!(g.install_dir())])?,
            };
            self.c("autotune.shared", vec![rows, m.clone()])
        })();
        r.unwrap_or_else(|_| json!({}))
    }

    /// A shared value lands only where this page would take it: a row on
    /// screen for the route, and a value its dropdown offers (a slider or a
    /// toggle: the same kind of value it holds).
    pub(crate) fn worked_fits(&self, key: &str, val: &V) -> PyResult<bool> {
        if !self.shown_setting(key)? {
            return Ok(false);
        }
        let Ok(vals) = self.choices(key) else { return Ok(false) };
        if !vals.is_empty() {
            return Ok(vals.iter().any(|(c, _)| py_kind(c) == py_kind(val) && py::val::eq(c, val)));
        }
        let cur = self.settings.get(key).cloned().unwrap_or(V::Null);
        Ok(matches!(py_kind(val), "bool" | "int") && py_kind(&cur) == py_kind(val))
    }

    /// (settings to change, agreeing, of) for 'apply what worked (n of m)',
    /// or None: nothing shared for this route, or the page has it all.
    pub fn worked_offer(&self) -> PyResult<Option<(Map<String, V>, V, V)>> {
        if self.game.is_none() || self.busy {
            return Ok(None);
        }
        let Some((_, (page, n, of))) = self.worked.iter().find(|w| w.0 == self.route) else { return Ok(None) };
        let V::Object(page) = page else { return Ok(None) };
        let mut todo = Map::new();
        for (k, val) in page {
            if !self.worked_fits(k, val)? {
                continue;
            }
            let cur = self.settings.get(k).cloned().unwrap_or(V::Null);
            if py_kind(&cur) == py_kind(val) && py::val::eq(&cur, val) {
                continue;
            }
            todo.insert(k.clone(), val.clone());
        }
        Ok(if todo.is_empty() { None } else { Some((todo, n.clone(), of.clone())) })
    }

    pub fn apply_worked(&mut self, v: &mut dyn View) -> PyResult<()> {
        let Some((todo, n, of)) = self.worked_offer()? else { return Ok(()) };
        // the build first: it decides which presets the next row offers
        let mut keys: Vec<String> = todo.keys().cloned().collect();
        keys.sort_by_key(|k| k != "opti_build");
        let mut done: Vec<String> = vec![];
        for k in keys {
            let val = todo[&k].clone();
            if k != "opti_build" && !self.worked_fits(&k, &val)? {
                continue;
            }
            self.set_setting(v, &k, val.clone())?;
            let said = match &val {
                V::Bool(b) => if *b { "on" } else { "off" }.to_string(),
                other if k == "workres" => format!("{}%", pstr(other)),
                other => pstr(other),
            };
            done.push(format!("{} {said}", worked_name(&k)));
        }
        v.write(&format!("> set what worked for {} of {} people here: {} - press install to put it in", pstr(&n), pstr(&of), done.join(", ")), "ok");
        v.refresh("game", true);
        Ok(())
    }

    pub fn apply_tune(&mut self, v: &mut dyn View) -> PyResult<()> {
        let (Some(sug), Some(_g)) = (self.tune.clone(), self.game.clone()) else { return Ok(()) };
        let res = at(&sug, "resolution").clone();
        self.settings.insert("workres".into(), res.clone());
        if !self.write_work(v, &res)? {
            return Ok(());
        }
        self.tune = None;
        v.refresh("game", true);
        Ok(())
    }

    /// The work area into the installed game now, the way install writes
    /// it: the value is read when the game starts.
    fn write_work(&mut self, v: &mut dyn View, res: &V) -> PyResult<bool> {
        let Some(g) = self.game.clone() else { return Ok(false) };
        let d = g.install_dir();
        let route = self.route.clone();
        let r = (|| -> PyResult<()> {
            if route == dlss::OPTI {
                let f = res.as_f64().ok_or_else(|| PyErr::new("TypeError", "unsupported operand type(s) for /"))?;
                self.core.call_with(
                    "optiscaler.enable_nr",
                    vec![json!(d), json!({"settings": {"WorkingScale": py::ops::round_digits(f / 100.0, 3)}})],
                    &mut |_, a| {
                        v.write(&a.first().map(pstr).unwrap_or_default(), "");
                        Ok(V::Null)
                    },
                )?;
            } else {
                let mut cfg = Map::new();
                cfg.insert("work_resolution".into(), res.clone());
                self.c("feedcfg.write", vec![json!(d), V::Object(cfg)])?;
                v.write(&format!("      dlss5-feed.cfg: work_resolution={}%", pstr(res)), "");
            }
            Ok(())
        })();
        if let Err(e) = r {
            v.write(&format!("[fail] could not write the setting ({}) - press install instead, it writes the same value.", e.msg), "err");
            return Ok(false);
        }
        v.write(&format!("> set to {}%. It is read when the game starts, so it applies to the next run - play again and press 'did it work?' to see where it landed.", pstr(res)), "ok");
        Ok(true)
    }

    /// A working answer carries 'before / after' in its own row: the link in
    /// the strip under the buttons then steps aside, one of each.
    pub fn compare_in_result(&self) -> PyResult<bool> {
        let Some(g) = self.game.as_ref() else { return Ok(false) };
        let Some(r @ V::Object(_)) = self.result.as_ref() else { return Ok(false) };
        if at(r, "kind").as_str() != Some("diagnosis") || !truthy(at(r, "ok")) {
            return Ok(false);
        }
        g.installed()
    }

    /// 'try work area 50%' under a verdict where the game crashed or closed
    /// itself: only where the work area is this route's setting, set above
    /// that. A lighter pass is the cheapest thing to try first.
    pub fn work_area_offer(&self) -> PyResult<bool> {
        let Some(g) = self.game.as_ref() else { return Ok(false) };
        if self.busy || !g.installed()? {
            return Ok(false);
        }
        let Some(r @ V::Object(_)) = self.result.as_ref() else { return Ok(false) };
        if at(r, "kind").as_str() != Some("diagnosis") || truthy(at(r, "ok")) {
            return Ok(false);
        }
        let low = r.get("title").map(py::val::str_of).unwrap_or_default().to_lowercase();
        let crashed = matches!(self.last_crash, Some(ref c) if !c.is_null());
        if !low.contains("crash") && !low.contains("closed itself") && !low.contains("fault") && !crashed {
            return Ok(false);
        }
        let n = match self.settings.get("workres") {
            None => 100.0,
            Some(V::Number(n)) => n.as_f64().unwrap_or(0.0),
            Some(_) => return Ok(false),
        };
        Ok(n > WORK_TRY as f64 && self.work_applies(None))
    }

    pub fn try_work_area(&mut self, v: &mut dyn View) -> PyResult<()> {
        if !self.work_area_offer()? {
            return Ok(());
        }
        self.set_setting(v, "workres", json!(WORK_TRY))?;
        self.write_work(v, &json!(WORK_TRY))?;
        Ok(())
    }

    /// The routes this game is offered that the failed result has not had:
    /// not the route it came from, none its autopilot pass already tried,
    /// none autopilot never picks by itself.
    pub fn rest_routes(&self) -> Vec<String> {
        if self.game.is_none() || self.support.is_none() {
            return vec![];
        }
        let g = self.game.as_ref().unwrap();
        let diag = matches!(self.result.as_ref(), Some(r @ V::Object(_)) if at(r, "kind").as_str() == Some("diagnosis"));
        let from = match self.last_diag.as_ref() {
            Some(rep) if diag && truthy(at(rep, "route")) => py::val::str_of(at(rep, "route")),
            _ => self.route.clone(),
        };
        let mut done = vec![from];
        if let Some(V::Object(p)) = self.plans.get(g.install_dir()) {
            if let Some(V::Array(t)) = p.get("tried") {
                done.extend(t.iter().filter_map(|x| x.as_str().map(String::from)));
            }
        }
        sup_options(self.support.as_ref())
            .into_iter()
            .filter(|o| !done.contains(o) && !dlss::NEVER_AUTO.contains(&o.as_str()))
            .collect()
    }

    /// 'let autopilot try the rest' under a failed result: an install that
    /// stopped on a game with nothing in, or a verdict another route could
    /// change (verdicts.route_failed) - and a route left to try.
    pub fn rest_offer(&self) -> PyResult<bool> {
        let Some(g) = self.game.as_ref() else { return Ok(false) };
        if self.busy {
            return Ok(false);
        }
        let Some(r @ V::Object(_)) = self.result.as_ref() else { return Ok(false) };
        if at(r, "kind").as_str() == Some("failed") {
            if g.installed()? {
                return Ok(false); // an uninstall or a reinstall stopped: not a route question
            }
        } else if at(r, "kind").as_str() != Some("diagnosis")
            || truthy(at(r, "ok"))
            || !truthy(at(r, "ran"))
            || !dlss5_verdicts::route_failed(&r.get("title").map(py::val::str_of).unwrap_or_default())
        {
            return Ok(false);
        }
        let ok = match self.entry.as_ref().and_then(|e| e.ok.as_ref()) {
            Some(V::Array(a)) if !a.is_empty() => truthy(&a[0]),
            _ => true,
        };
        Ok(ok && !self.rest_routes().is_empty())
    }

    pub fn autopilot_rest(&mut self, v: &mut dyn View) -> PyResult<()> {
        if !self.rest_offer()? {
            return Ok(());
        }
        let rest = self.rest_routes();
        let skip: Vec<String> = sup_options(self.support.as_ref()).into_iter().filter(|o| !rest.contains(o)).collect();
        self.autopilot_skip(v, None, true, &skip)
    }

    /// A session marked as working: the installer writes down the component
    /// versions it had, which 'roll back' can later put back.
    pub(crate) fn remember_working(&self, source: &str) {
        let Some(g) = &self.game else { return };
        if let Err(e) = self.c("installer.remember_working", vec![json!(g.install_dir()), json!(source)]) {
            let _ = (e, self.c("log.exception", vec![json!("remember_working")]));
        }
    }

    /// share_offer: never for an install with the neural pass off ("test
    /// without DLSS 5") - that session is not a result of the route.
    pub fn share_offer(&self) -> bool {
        let e = self.entry.as_ref();
        let man = e.and_then(|e| e.manifest.as_ref()).map(|m| truthy(at(m, "nr_off"))).unwrap_or(false);
        let opt = e.and_then(|e| e.installed_opt.clone().flatten()).map(|o| o.nr_off).unwrap_or(false);
        !(man || opt)
    }

    pub fn share_result(&mut self, v: &mut dyn View) -> PyResult<()> {
        let (Some(rep), Some(g)) = (self.last_diag.clone(), self.game.clone()) else { return Ok(()) };
        // the install's own choices (remember_working refuses the same)
        let off = match self.c("installer.options_from_manifest", vec![json!(g.install_dir())]) {
            Ok(o) if !o.is_null() => dlss5_installbase::Options::from_json(&o).nr_off,
            _ => false,
        };
        if off {
            v.write("!! not shared: this install has 'test without DLSS 5' on - the session says nothing about DLSS 5 on this route. Install again with it off, then share.", "warn");
            return Ok(());
        }
        let route = self.route.clone();
        let verdict = txt(at(&rep, "verdict"));
        let seen = dlss5_verdicts::outcome(&verdict);
        let mut said_by = "";
        let worked;
        if self.last_crash.is_some() {
            // Windows recorded the game faulting: an answer, on any route.
            worked = false;
            said_by = "crash";
        } else if seen.is_none() && self.probe_answer().is_some() {
            // the person answered in the game's own overlay: asked again
            // here it would be twice
            worked = self.probe_answer().map(|a| a.0).unwrap_or(false);
            said_by = "person";
        } else if seen.is_none() {
            // The logs cannot tell: the person watched the game, so they
            // answer (#414).
            worked = v.ask(
                &dlss5_i18n::t!("ask.share.title"),
                &dlss5_i18n::t!("ask.did_it_show"),
                &dlss5_i18n::t!("btn.it_showed"),
                &dlss5_i18n::t!("btn.it_did_not"),
                false,
            );
            said_by = "person";
        } else {
            worked = seen == Some("worked");
        }
        if worked {
            self.remember_working("share_result");
        }
        let (name, sm) = match self.c("gpu.detect", vec![]) {
            Ok(V::Array(a)) if a.len() == 2 => (a[0].clone(), a[1].clone()),
            _ => (json!("unknown"), V::Null),
        };
        let man = self.c("diagnose._manifest", vec![json!(g.install_dir())]).map(or_dict).unwrap_or_else(|_| json!({}));
        let route_arg = if route.is_empty() { txt(at(&man, "path")) } else { route.clone() };
        let gapi = txt(&crate::control::jv(&g.api));
        let api = if !gapi.is_empty() { gapi } else { txt(at(&man, "api")) };
        let drv = txt(&self.c("gpu.driver_version", vec![])?);
        let measured = self.measured_for(&route);
        let klass = self.game_class();
        let upscaler = klass.split_once('/').map(|x| x.1.to_string()).unwrap_or_default();
        let kw = json!({
            // The game's own API, not the record's (gate 2.0.6).
            "api": api, "build": txt(at(&man, "opti_build")), "gpu_sm": sm, "gpu_name": if truthy(&name) { name } else { json!("") },
            "driver": drv, "version": dlss5_update::VERSION, "measured": measured, "said_by": said_by, "upscaler": upscaler,
            "settings": self.c("community.settings_of", vec![man.clone(), json!(route_arg)])?,
            "bench": self.bench_share(),
        });
        let rec = self.c("community.record", vec![gj(&g), json!(route_arg), json!(if worked { "worked" } else { "failed" }), kw])?;
        if !rec.is_object() {
            return Err(PyErr::new("AttributeError", "'NoneType' object has no attribute 'get'"));
        }
        let get = |k: &str| at(&rec, k).clone();
        let mut carried = "your card and driver, this tool's version, whether it worked, and the one-line verdict".to_string();
        if truthy(&get("up")) {
            carried = format!("whether the game ships DLSS, FSR or XeSS, {carried}");
        }
        if truthy(&get("res")) {
            let ms = if truthy(&get("ms")) {
                let r = if truthy(&get("route")) { pstr(&get("route")) } else { route.clone() };
                if r == dlss::FEEDER {
                    format!(", {} ms a frame for the model and feed together", pstr(&get("ms")))
                } else {
                    format!(", {} ms of model a frame", pstr(&get("ms")))
                }
            } else {
                String::new()
            };
            let fps = if truthy(&get("fps")) { format!(", {} fps", pstr(&get("fps"))) } else { String::new() };
            carried = format!(
                "{}your card and driver, this tool's version, whether it worked, the one-line verdict, and what it cost ({}% work area{ms}{fps})",
                if truthy(&get("up")) { "whether the game ships DLSS, FSR or XeSS, " } else { "" },
                pstr(&get("res"))
            );
        }
        if let V::Object(chosen) = get("set") {
            if !chosen.is_empty() {
                let parts: Vec<String> = chosen
                    .iter()
                    .map(|(k, v)| {
                        let val = match v {
                            V::Bool(b) => if *b { "on" } else { "off" }.to_string(),
                            other => pstr(other),
                        };
                        format!("{} {val}", shared_set_name(k))
                    })
                    .collect();
                carried += &format!(", and the settings it was installed with ({})", parts.join(", "));
            }
        }
        let bj = get("bench");
        let ran = if bj.is_null() { dlss::community::bench_words(None) } else { dlss::community::bench_words(Some(&py::json::from_serde(&bj))) };
        if !ran.is_empty() {
            carried += &format!(", and the benchmark ({ran})");
        }
        if !said_by.is_empty() {
            let w = format!(
                "that it {}{}",
                if worked { "worked" } else { "did not work" },
                if said_by == "crash" { " (Windows recorded a crash)" } else { " (your answer)" }
            );
            carried = carried.replace("whether it worked", &w);
        }
        if !v.ask(
            &dlss5_i18n::t!("ask.share.title"),
            &format!("A browser window opens with the result in it - nothing is sent unless you post it. It carries the game's name and executable, the route and build, the graphics api, {carried}. No paths, no user name, nothing else."),
            &dlss5_i18n::t!("btn.open_it"),
            &dlss5_i18n::t!("btn.cancel"),
            false,
        ) {
            return Ok(());
        }
        let r = self.c("community.issue_url", vec![rec, json!(verdict)]).and_then(|u| v.open_url(&pstr(&u)).map_err(|e| PyErr::new("Exception", e)));
        if let Err(e) = r {
            v.write(&format!("[fail] could not open the browser ({})", e.msg), "err");
        }
        Ok(())
    }

    pub fn use_seen_exe(&mut self, v: &mut dyn View) -> PyResult<()> {
        let (Some(_), Some(other)) = (&self.game, self.seen_exe.clone()) else { return Ok(()) };
        self.set_exe(v, &other)?;
        v.write("  press install to set it up beside the executable that actually runs. the files beside the old one stay until you uninstall there.", "warn");
        Ok(())
    }

    // ================================================================ what to do in the game
    /// What to press in the game, for the route that was installed: (kind,
    /// text) with kind step / warn / note.
    pub fn route_steps(&mut self, route: &str, running: bool) -> PyResult<Vec<(String, String)>> {
        let _ = running;
        let g = self.game.clone();
        let s = self.settings.clone();
        let mut out: Vec<(String, String)> = vec![];
        let mut add = |k: &str, t: String| out.push((k.to_string(), t));
        if let Some((_, lines)) = dlss::CONFLICTS.iter().find(|c| c.0 == route) {
            for (kind, line) in lines.iter() {
                if *kind == "ingame" {
                    add("warn", line.to_string());
                }
            }
        }
        let key = pstr(&self.c("reshade_ini.overlay_key_name", vec![])?);
        let api = g.as_ref().map(api_of).unwrap_or_default();
        if route == dlss::OPTI {
            let ins = pstr(&self.c("reshade_ini.overlay_key_name", vec![json!("Insert")])?);
            add("step", format!("press {ins} to open the optiscaler overlay"));
            add("step", "neural rendering is switched on already; if the overlay says it refused, it tells you why right there".into());
            add("step", format!("model resolution is set to {}% - the slider in the overlay changes it live", pstr(s.get("workres").unwrap_or(&json!(100)))));
            if g.is_some() && api == "DX11" {
                add("step", "on d3d11 the upscaler is FSR on D3D12 - leave it, dlss cannot be the upscaler on this route".into());
            }
            add("note", "set the game's dlss quality mode as you like - it still applies".into());
        } else if route == dlss::RENODX {
            add("note", "reshade's overlay will say 'no .fx files found' - normal on this route".into());
            add("step", format!("press {key} to open reshade, then the RenoDX DLSS tab"));
            add("step", "neural rendering is enabled; the tab shows its status and lets you tune it".into());
            add("step", "turn OFF the game's own MSAA/SSAA".into());
        } else if route == dlss::REMIX {
            add("note", "there is no reshade here and Home does nothing - everything lives in the remix menu".into());
            add("step", "press Alt+X in game, then 'Developer Settings Menu'".into());
            add("step", "open the Post-Processing tab and tick 'Enable Neural Uplift (DLSS-NR)'".into());
            add("step", "style, intensity and the structure sliders are right under it".into());
            add("note", "leave the game's own dlss and ray reconstruction as they are".into());
        } else if route == dlss::STANDALONE {
            add("step", "in the game turn OFF its own DLSS, frame generation and anti-aliasing - this add-on brings all three".into());
            add("step", "it shows the result in its own window on top; set resolution and display mode BEFORE starting".into());
            add("step", format!("press {key} for reshade, then the 'Standalone DLSS-NR + SR' tab"));
            add("step", "F10 flips between the processed and the original picture".into());
            add("note", "a lower in-game resolution than your monitor = DLSS super resolution; same resolution = DLAA".into());
        } else if route == dlss::UPLIFT {
            add("step", format!("press {key} to open reshade, then the GITC Uplift tab"));
            add("step", "tick Enable - the card at the top of the tab says whether it is working".into());
            add("step", "NR stage: Present works in every game; After DLSS runs before the hud in 64-bit d3d11/d3d12/vulkan games that use dlss".into());
            add("note", "resolution and pass count in the same tab are the fps levers".into());
        } else if route == dlss::FOVEATED {
            add("note", "no reshade here - CheekyFoveatedDLSS has its own loader".into());
            add("step", "turn the game's own DLSS ON - it runs at full cost only in the centre".into());
            add("step", "press F8 for CheekyFoveatedDLSS's own menu".into());
        } else if route == dlss::UPSTREAM {
            add("note", "reshade's overlay will say 'no .fx files found' - normal on this route".into());
            add("step", "keep the game's own DLSS ON - the network runs before it".into());
            add("step", format!("press {key} to open reshade, then the 'NR Pre-Upscale' tab"));
            add("step", "using DLSS Frame Generation? set cadence to Quality (every frame)".into());
            add("step", "turn OFF the game's own MSAA/SSAA".into());
        } else if route == dlss::AMD {
            let sup = self.support.clone().unwrap_or(V::Null);
            let gapi = match g.as_ref().map(|g| crate::control::jv(&g.api)) {
                Some(V::String(a)) => a,
                _ => String::new(),
            };
            let bits = g.as_ref().and_then(|g| if crate::control::bits_eq(g, 64) { Some(64) } else if crate::control::bits_eq(g, 32) { Some(32) } else { None });
            let up = txt(at(&sup, "upscaler"));
            let sub = dlss5_amdnr::sub_route(Some(&gapi), bits, truthy(at(&sup, "native_dlss")), &up);
            let opti_sub = sub == Some(dlss5_amdnr::SUB_OPTI);
            if opti_sub {
                add("step", "turn DLSS, FSR or XeSS on in the game's own settings - DLSSNR-AMD runs as an OptiScaler plugin on that pass".into());
                add("step", "press End for NR Control: every NR setting is there".into());
                add("note", "Insert opens OptiScaler's own menu - upscaling and frame generation only".into());
            } else {
                add("step", format!("press {key} to open reshade, then its Add-ons page - DLSSNR-AMD's settings are there"));
                add("note", format!("the same settings are in {} in the game folder", dlss5_amdnr::INI));
            }
            add("note", format!("Radeon RX 7000 and 700M/800M graphics run NR only with ACO Mode on - {} has it", if opti_sub { "NR Control" } else { "the Add-ons page" }));
            add("note", format!("its log is {} in the game folder", dlss5_amdnr::LOG));
        } else if route == dlss::NATIVE || route == dlss::BRIDGE {
            add("note", "reshade's overlay will say 'no .fx files found' - normal on this route".into());
            add("step", format!("press {key} to open reshade, then the DLSS 5 tab"));
            add("step", "turn on neural rendering there (F5 toggles it in the 4.6+ builds)".into());
            add("step", "keep the game's dlss ON - the add-on hooks it".into());
            add("step", "turn OFF the game's own MSAA/SSAA".into());
        } else {
            add("step", format!("press {key} to open reshade"));
            let prov = s.get("provider").cloned().unwrap_or(json!(3));
            let p = dlss5_reshade_ini::PROVIDERS
                .iter()
                .find(|x| py::val::eq(&json!(x.0), &prov))
                .or_else(|| dlss5_reshade_ini::PROVIDERS.iter().find(|x| x.0 == 3))
                .unwrap();
            if veq_i(s.get("provider"), dlss5_reshade_ini::BUILTIN) {
                add("step", "switch on DLSS 5 Feed in reshade's list - its motion vectors are built in, nothing else to enable".into());
            } else if p.2.map(|t| !t.is_empty()).unwrap_or(false) {
                add("step", format!("tick '{}' and 'DLSS 5 Feed', provider ABOVE the feed", p.1));
            } else {
                add("step", "put your provider's technique ABOVE DLSS 5 Feed".into());
            }
            if g.as_ref().map(|g| bits_eq(g, 32)).unwrap_or(false) {
                add("step", "turn on neural rendering in the DLSS 5 page of this overlay - it drives the 64-bit helper for you".into());
                add("warn", "do NOT alt-tab to the helper's own window while playing - it minimizes the game and DLSS is rebuilt every time".into());
            } else {
                add("step", "turn on neural rendering in the DLSS 5 panel".into());
            }
            // feeder 2.0.0: its own menu, the same in every mode
            let ftag = s.get("feeder").map(txt).filter(|x| !x.is_empty()).unwrap_or_else(|| "stable".into());
            if ftag == "stable" || ftag == "pre" || (ftag.starts_with('v') && feeder_key(&ftag) >= feeder_key("v2.0.0")) {
                add("note", "alt+c in the game opens the feeder's own menu: the neural settings, its cost per frame and the motion vectors in use".into());
            }
            add("step", "turn OFF the game's own MSAA/SSAA".into());
            add("warn", "play BORDERLESS or true fullscreen at your display's own resolution - a bordered window presents a few pixels short and the result never lands (Bayonetta)".into());
            add("step", "NVIDIA Smooth Motion and this feeder do not mix - turn it off for this game".into());
        }
        if route != dlss::REMIX && self.overlay_key()?.contains("default") {
            out.push(("note".into(), "no such key on your keyboard? change 'overlay key' in settings".into()));
        }
        out.push(("warn".into(), "set your resolution BEFORE enabling neural rendering, and use borderless".into()));
        if self.settings.get("dxvk").map(truthy).unwrap_or(false) {
            out.push(("warn".into(), "dxvk: the game renders on vulkan now - set it to borderless/windowed first, then enable neural rendering".into()));
        }
        if let Some(sm) = self.sm {
            if sm < 89 {
                out.push(("warn".into(), "RTX 20/30: the pass is heavy on your card - lower the work area or turn v-sync off if the drop is too much".into()));
            }
        }
        let _ = pj;
        let _ = same;
        let _ = sl;
        Ok(out)
    }
}

fn veq_i(a: Option<&V>, n: i64) -> bool {
    a.map(|x| py::val::eq(x, &json!(n))).unwrap_or(false)
}

/// [(level, title)] of the bad and warn findings, the first three.
fn top_findings(rep: &V) -> V {
    V::Array(
        items(at(rep, "findings"))
            .iter()
            .filter(|f| matches!(at(f, "level").as_str(), Some("bad") | Some("warn")))
            .take(3)
            .map(|f| json!([at(f, "level"), at(f, "title")]))
            .collect(),
    )
}

/// What the session cost, read from the feed's and OptiScaler's logs.
pub(crate) fn measure_session(core: &dyn Core, at_: &str, route: &str, fallback: &V) -> Option<V> {
    let r = (|| -> PyResult<V> {
        let feed_log = pj(at_, dlss5_diagnose_model::FEED_LOG);
        let tail = core.call("diagnose._tail", vec![json!(feed_log), json!("TAIL_FEED")])?;
        let feed_txt = core.call("diagnose._last_feed_session", vec![tail])?;
        let opti_p = core.call("diagnose._opti_log", vec![json!(at_)])?;
        let opti_txt = if truthy(&opti_p) {
            let t = core.call("diagnose._tail", vec![opti_p.clone(), json!("TAIL_OPTI")])?;
            core.call("diagnose._last_run", vec![t])?
        } else {
            json!("")
        };
        let mut exact = core.call("autotune.ran_at_exact", vec![json!(at_), json!(route)])?;
        let log_path = if route == "optiscaler" { opti_p.clone() } else { json!(feed_log) };
        if !exact.is_null() && !log_path.is_null() && truthy(&core.call("autotune.written_after", vec![json!(at_), json!(route), log_path])?) {
            exact = V::Null;
        }
        let res = if exact.is_null() { fallback.clone() } else { exact.clone() };
        let mut m = core.call("autotune.measure", vec![feed_txt, opti_txt, json!(route), res])?;
        if !m.is_null() && exact.is_null() {
            if let V::Object(o) = &mut m {
                o.insert("from_config".into(), json!(false));
            } else {
                return Err(PyErr::new("AttributeError", "from_config"));
            }
        }
        Ok(m)
    })();
    match r {
        Ok(m) if !m.is_null() => Some(m),
        _ => None,
    }
}

/// A Python value's type, for `type(a) is type(b)`.
pub(crate) fn py_kind(v: &V) -> &'static str {
    match v {
        V::Null => "none",
        V::Bool(_) => "bool",
        V::Number(n) if n.is_i64() || n.is_u64() => "int",
        V::Number(_) => "float",
        V::String(_) => "str",
        V::Array(_) => "list",
        V::Object(_) => "dict",
    }
}

/// what "apply what worked" says it set, in the page's words (WORKED_NAMES)
pub(crate) fn worked_name(k: &str) -> &str {
    match k {
        "workres" => "work area",
        "preset" | "nr_preset" => "preset",
        "nr_style" => "style",
        "nr_passes" => "passes",
        "opti_build" => "build",
        "dlssnr" => "NR build",
        "provider" => "motion vectors",
        "fg" | "mfg" => "frame generation",
        other => other,
    }
}

/// A shared result's settings (community.SET_KEYS), named in the consent
/// question before anything opens (SHARED_SET_NAMES)
fn shared_set_name(k: &str) -> &str {
    match k {
        "fg" => "frame generation",
        "mv" => "motion vectors",
        "nr" => "NR build",
        "ob" => "OptiScaler build",
        "pa" => "passes",
        "pr" => "preset",
        "st" => "style",
        "wa" => "work area",
        other => other,
    }
}
