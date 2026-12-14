//! What the buttons do: install, autopilot, uninstall, start, preview,
//! versions, compare, own files, profiles.

use std::sync::atomic::Ordering;

use dlss5_core::py;
use dlss5_dlss as dlss;
use dlss5_installbase::Options;
use serde_json::json;

use crate::control::{exe_name, ownfg_known, same, sl, sup_options};
use crate::*;

/// autopilot.Outcome as dataclasses.asdict gives it, every field present.
pub fn outcome_full(v: &V) -> V {
    let s = |k: &str| at(v, k).clone();
    let attempts: Vec<V> = items(at(v, "attempts"))
        .iter()
        .map(|a| {
            let d = |k: &str, def: V| a.get(k).cloned().unwrap_or(def);
            json!({
                "route": d("route", json!("")), "installed": d("installed", json!(false)),
                "started": d("started", json!(false)), "ours": d("ours", json!([])),
                "missing": d("missing", json!([])), "elsewhere": d("elsewhere", json!([])),
                "note": d("note", json!("")), "why": d("why", json!("")), "no_record": d("no_record", json!(false)),
                "drawing": d("drawing", json!("")),
            })
        })
        .collect();
    let d = |k: &str, def: V| if v.get(k).is_some() { s(k) } else { def };
    json!({
        "attempts": attempts, "route": d("route", json!("")), "ok": d("ok", json!(false)),
        "stopped": d("stopped", json!("")), "installed": d("installed", json!("")), "left": d("left", json!("")),
    })
}

/// Attempt.loaded: ours in the process, nothing elsewhere, and not a launch
/// the probe saw draw nothing through it (autopilot.NOT_DRAWING).
fn loaded(a: &V) -> bool {
    truthy(at(a, "ours")) && !truthy(at(a, "elsewhere"))
        && !["no-frames", "frames-no-feed"].contains(&pstr(at(a, "drawing")).as_str())
}

/// Attempt.drawing as the result card's list says it (ctl_game.DRAWING_WORDS).
fn drawing_words(d: &str) -> &'static str {
    match d {
        "drawing" => "the probe saw frames drawn",
        "no-frames" => "the probe saw no frames",
        "frames-no-feed" => "the probe saw frames but no DLSS 5 feed",
        _ => "",
    }
}

fn tried(out: &V) -> Vec<String> {
    items(at(out, "attempts")).iter().map(|a| pstr(at(a, "route"))).collect()
}

fn pair(v: &V) -> PyResult<(V, V)> {
    match v {
        V::Array(a) if a.len() == 2 => Ok((a[0].clone(), a[1].clone())),
        _ => Err(PyErr::new("ValueError", "not enough values to unpack (expected 2)")),
    }
}

impl GameControl {
    fn supported(&self, g: &Game) -> PyResult<bool> {
        let ok = self.c("installer.check_supported", vec![gj(g)])?;
        match &ok {
            V::Array(a) if !a.is_empty() => Ok(truthy(&a[0])),
            _ => Err(PyErr::new("TypeError", "subscript")),
        }
    }

    fn anticheat_ok(&mut self, v: &mut dyn View, verb: &str) -> bool {
        let g = self.game.clone().unwrap();
        let Ok(ac) = self.c("anticheat.detect", vec![json!(g.install_dir()), json!(g.folder)]) else { return true };
        if !truthy(at(&ac, "present")) {
            return true;
        }
        v.ask(
            &dlss5_i18n::t!("ask.anticheat.title", anticheat = pstr(at(&ac, "summary"))),
            &format!("{}.\n\n{}", pstr(at(&ac, "found")), dlss5_i18n::t!("ask.anticheat.body")),
            &dlss5_i18n::t(if verb == "install anyway" { "btn.install_anyway" } else { "btn.go_on_anyway" }, &[]),
            &dlss5_i18n::t!("btn.cancel"),
            true,
        )
    }

    pub fn install(&mut self, v: &mut dyn View) -> PyResult<()> {
        let Some(g) = self.game.clone() else { return Ok(()) };
        if self.busy || self.support.is_none() || !self.supported(&g)? {
            return Ok(());
        }
        if !self.anticheat_ok(v, "install anyway") {
            return Ok(());
        }
        if !self.builtin_asked(v) {
            return Ok(());
        }
        self.busy = true;
        self.action = "installing".into();
        self.progress = Some((json!(0), json!("starting")));
        self.job_game = Some(g.clone());
        self.result = None;
        let opt = self.opts(None)?;
        let route = self.route.clone();
        v.write("", "");
        v.write(&format!("=== {}: install ({}) ===", g.name, self.route), "head");
        v.refresh("game", true);
        let core = self.core.clone();
        let oj = opt.to_json();
        v.spawn(Box::new(move |post: &dyn Post| {
            // every answer carries its game: the page may show another by then
            let r = core.call_with("installer.install", vec![gj(&g), oj], &mut |ev, a| {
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
                    let _ = core.call("log.exception", vec![json!("installing")]);
                    let ej = json!([e.cls, e.msg]);
                    // FIXED (ctl-disk-full): a disk check or message that raises
                    // still ends the job, with the install's own traceback; in
                    // core/ the worker died and the page stayed "installing".
                    let full = core.call("net.is_disk_full", vec![ej.clone()]).map(|f| truthy(&f)).unwrap_or(false);
                    let msg = if full {
                        core.call("net.disk_full_message", vec![ej, json!(g.install_dir()), json!("<cache>")]).ok()
                    } else {
                        None
                    };
                    if let Some(m) = msg {
                        post.post(Msg::Fail { g: Some(g), text: pstr(&m) });
                    } else {
                        post.post(Msg::Fail { g: Some(g), text: tb(&e) });
                    }
                }
            }
        }));
        Ok(())
    }

    pub(crate) fn on_step(&mut self, v: &mut dyn View, i: V, n: V, name: V) -> PyResult<()> {
        let fi = i.as_f64().ok_or_else(|| PyErr::new("TypeError", "step"))?;
        let fnn = n.as_f64().ok_or_else(|| PyErr::new("TypeError", "step"))?;
        let pct = (fi * 100.0 / fnn.max(1.0)).trunc() as i64;
        self.progress = Some((json!(pct), name.clone()));
        let i1 = match i.as_i64() {
            Some(x) => json!(x + 1),
            None => json!(fi + 1.0),
        };
        v.busy(&format!("[{}/{}] {}", pstr(&i1), pstr(&n), pstr(&name)));
        v.refresh("game", true);
        Ok(())
    }

    /// A download sends one of these per 256 KB chunk; the button is
    /// repainted at most every 100 ms, in place.
    pub(crate) fn on_prog(&mut self, v: &mut dyn View, p: V, m: V) {
        self.progress = Some((p, m));
        if self.prog_job.is_some() {
            return;
        }
        self.prog_job = Some(v.after(100, Timer::PaintProgress));
    }

    pub(crate) fn idle(&mut self, v: &mut dyn View) {
        self.busy = false;
        self.action.clear();
        self.progress = None;
        self.job_game = None;
        if let Some(id) = self.prog_job.take() {
            v.after_cancel(id);
        }
        v.busy("");
    }

    fn pop_verdict(&mut self, g: &Game) -> PyResult<()> {
        self.verdicts.shift_remove(&g.install_dir());
        self.c("prefs.set_", vec![json!("last_verdicts"), V::Object(self.verdicts.clone())])?;
        Ok(())
    }

    pub(crate) fn on_installed(&mut self, v: &mut dyn View, g: Game, rep: V, route: String) -> PyResult<()> {
        let here = same(Some(&g), self.game.as_ref());
        self.set_stopped(Some(&g), "");
        let route = if route.is_empty() { self.route.clone() } else { route };
        self.idle(v);
        v.forget_row(Some(&g));
        v.dlss_reread(Some(&g));
        v.remember_library();
        v.write("", "");
        let n = items(at(&rep, "written")).len();
        v.write(&format!("> done{} - {n} files written", if here { String::new() } else { format!(" ({})", g.name) }), "ok");
        self.watch_this_game(Some(&g));
        for x in items(at(&rep, "notes")) {
            v.write(&format!("    {}", pstr(&x)), "");
        }
        let warnings = items(at(&rep, "warnings"));
        for w in &warnings {
            v.write(&format!("!!  {}", pstr(w)), "warn");
        }
        let skipped = sl(at(&rep, "skipped"));
        if !skipped.is_empty() {
            v.write(&format!("    left untouched: {}", skipped.join(", ")), "");
        }
        self.pop_verdict(&g)?;
        if here {
            // the diagnosis described the install this one replaced (#761's class)
            self.forget_diagnosis();
            // what the folder said before this install is history now
            for k in ["probe", "updated", "crash"] {
                self.x30_set(k, V::Null);
            }
            self.crash_guard = false;
        }
        v.watch_refresh();
        v.check_stale();
        if !here {
            // the page shows another game: its steps, result and route are its own
            v.status(&dlss5_i18n::t!("status.game_install_complete", game = g.name));
            v.refresh("library", true);
            return Ok(());
        }
        let g = self.game.clone().unwrap();
        self.defaults_for = None;
        if crate::control::jv(&g.kind).as_str() == Some("video") {
            let re = regex::Regex::new(r"^(\d+\.|!)\s*").unwrap();
            self.steps = dlss5_video::CHECKLIST
                .iter()
                .map(|line| (if line.starts_with('!') { "warn" } else { "step" }.to_string(), re.replace(line, "").to_string()))
                .collect();
            self.steps.push(("warn".into(), "neural rendering re-draws everything in the window, menus and subtitles included - use the player fullscreen".into()));
        } else {
            self.steps = self.route_steps(&route, false)?;
        }
        let steps = self.steps.clone();
        self.write_steps(v, &steps);
        let wj: Vec<py::json::J> = warnings.iter().map(py::json::from_serde).collect();
        let lost = dlss5_installer::record_lost(&wj);
        let mut title = if lost { "installed - not recorded" } else { "installed" }.to_string();
        if route == dlss::AMD && !lost {
            // the amd route's one component: which DLSSNR-AMD build is in
            if let V::Object(c) = at(&rep, "components") {
                if let Some(V::String(tag)) = c.get("dlssnr-amd") {
                    if !tag.is_empty() {
                        title = format!("installed - DLSSNR-AMD {tag}");
                    }
                }
            }
        }
        self.result = Some(json!({"kind": "installed", "warnings": warnings, "title": title}));
        v.status(&dlss5_i18n::t!("status.install_complete"));
        v.refresh("game", false);
        Ok(())
    }

    pub(crate) fn write_steps(&mut self, v: &mut dyn View, steps: &[(String, String)]) {
        v.write("> now launch the game and:", "head");
        let mut n = 0;
        for (kind, text) in steps {
            if kind == "step" {
                n += 1;
                v.write(&format!("   {n}. {text}"), "");
            } else {
                v.write(&format!("   !  {text}"), if kind == "warn" { "warn" } else { "" });
            }
        }
        v.write("", "");
        if v.watch_on() {
            v.write("> play, then close the game - the answer comes up here by itself.", "head");
        } else {
            v.write("> played it? come back and press 'did it work?' - it reads the logs and tells you what happened.", "head");
        }
    }

    pub(crate) fn on_fail(&mut self, v: &mut dyn View, g: Option<Game>, text: String) -> PyResult<()> {
        let here = g.is_none() || same(g.as_ref(), self.game.as_ref());
        if let Some(g) = &g {
            let why = stopped_reason(&*self.core, Some(g));
            self.set_stopped(Some(g), &why);
        }
        self.idle(v);
        v.write(&text, "err");
        v.status(&match (&g, here) {
            (Some(g), false) => dlss5_i18n::t!("status.game_failed", game = g.name),
            _ => dlss5_i18n::t!("status.failed"),
        });
        // A traceback's last line is the error; a refusal is the whole text.
        let last = if text.contains("Traceback") {
            py::splitlines(py::strip(&text)).last().map(|s| s.to_string()).ok_or_else(|| PyErr::new("IndexError", "list index out of range"))?
        } else {
            let t = text.split(py::isspace).filter(|x| !x.is_empty()).collect::<Vec<_>>().join(" ");
            if t.is_empty() {
                "it stopped".into()
            } else {
                t
            }
        };
        if here {
            self.result = Some(json!({"kind": "failed", "title": "it stopped", "detail": last}));
        }
        if text.contains("Traceback") {
            v.offer_crash_report();
        }
        v.refresh("game", false);
        Ok(())
    }

    /// Install and test. `routes` and ask=false continue a pass the person
    /// already agreed to.
    pub fn autopilot(&mut self, v: &mut dyn View, routes: Option<Vec<String>>, ask: bool) -> PyResult<()> {
        self.autopilot_skip(v, routes, ask, &[])
    }

    /// autopilot(routes, ask, skip): `skip` are the routes a failed result
    /// already had ('let autopilot try the rest').
    pub fn autopilot_skip(&mut self, v: &mut dyn View, routes: Option<Vec<String>>, ask: bool, skip: &[String]) -> PyResult<()> {
        let Some(g) = self.game.clone() else { return Ok(()) };
        if self.busy || self.support.is_none() || !self.supported(&g)? {
            return Ok(());
        }
        if !self.anticheat_ok(v, "go on anyway") {
            return Ok(());
        }
        if !self.builtin_asked(v) {
            return Ok(());
        }
        let opt = self.opts(None)?;
        let mut offer = sup_options(self.support.as_ref());
        if offer.is_empty() {
            offer = vec![self.route.clone()];
        }
        let first = if self.route.is_empty() { opt.path.clone() } else { self.route.clone() };
        let klass = self.game_class();
        let drv = self.c("gpu.driver_version", vec![])?;
        let drv = if truthy(&drv) { pstr(&drv) } else { String::new() };
        let planned = sl(&self.c(
            "autopilot.plan",
            vec![json!(first), json!(offer), self.community.clone().unwrap_or(V::Null), gj(&g), json!({"klass": klass, "driver": drv})],
        )?);
        let routes = match routes {
            Some(r) if !r.is_empty() => {
                let kept: Vec<String> = r.into_iter().filter(|x| offer.contains(x)).collect();
                if kept.is_empty() {
                    planned.clone()
                } else {
                    kept
                }
            }
            _ if !skip.is_empty() => {
                // the plan is capped, and it starts with the route that failed
                let left: Vec<String> = planned.iter().filter(|r| !skip.contains(r)).cloned().collect();
                if left.is_empty() {
                    offer.iter().filter(|r| !skip.contains(r) && !dlss::NEVER_AUTO.contains(&r.as_str())).cloned().collect()
                } else {
                    left
                }
            }
            _ => planned.clone(),
        };
        if routes.is_empty() {
            return Ok(());
        }
        // a hand-edited settings file can hold anything under a game's key
        let kept = match self.plans.get(g.install_dir()) {
            Some(V::Object(o)) => match o.get("routes") {
                Some(V::Array(a)) => a.iter().filter_map(|x| x.as_str().map(String::from)).collect(),
                _ => vec![],
            },
            _ => vec![],
        };
        let full: Vec<String> = if !ask {
            let mut out: Vec<String> = vec![];
            for r in kept.into_iter().chain(planned.iter().cloned()) {
                if !out.contains(&r) {
                    out.push(r);
                }
            }
            out
        } else {
            planned.clone()
        };
        let rest = full.iter().filter(|r| !routes.contains(r)).cloned().collect();
        self.pass_plan = Some((full, rest));
        if !ask {
            return self.autopilot_run(v, g, opt, routes);
        }
        let (may, why) = pair(&self.c("autopilot.may_start", vec![gj(&g)])?)?;
        let start = if truthy(&may) {
            format!("start {}", if g.exe.is_some() { exe_name(&g) } else { "the game".into() })
        } else {
            format!("ask you to start the game - {}", pstr(&why))
        };
        let body = format!(
            "This is experimental. It will:\n\n1. install the {} route\n2. {start}\n3. read which DLLs the running game loaded (it reads the process, it writes nothing into it)\n4. if ours are not in it, wait for you to close the game, install the next route and go round again\n\nRoutes it may try, in order: {}. It installs the next one without asking again, and stops after those or when you press stop.",
            routes[0],
            routes.join(", ")
        );
        if !v.ask("autopilot", &body, "go ahead", "cancel", false) {
            return Ok(());
        }
        self.autopilot_run(v, g, opt, routes)
    }

    fn autopilot_run(&mut self, v: &mut dyn View, g: Game, opt: Options, routes: Vec<String>) -> PyResult<()> {
        self.busy = true;
        self.action = "autopilot".into();
        self.auto_stop.store(false, Ordering::SeqCst);
        self.job_game = Some(g.clone());
        self.result = None;
        v.write("", "");
        v.write(&format!("=== {}: autopilot ({}) ===", g.name, routes.join(", ")), "head");
        // why that order, when other people's results put it there
        let reasons = (|| {
            let klass = self.game_class();
            let drv = self.c("gpu.driver_version", vec![])?;
            let drv = if truthy(&drv) { pstr(&drv) } else { String::new() };
            self.c(
                "autopilot.plan_reasons",
                vec![json!(routes), self.community.clone().unwrap_or(V::Null), gj(&g), json!({"klass": klass, "driver": drv})],
            )
        })();
        if let Ok(rs) = reasons {
            for x in items(&rs) {
                if let V::Array(a) = &x {
                    if a.len() == 2 && truthy(&a[1]) {
                        v.write(&format!("> {}: {}", pstr(&a[0]), pstr(&a[1])), "");
                    }
                }
            }
        }
        let mut per_route: Vec<(String, V)> = vec![];
        for r in &routes {
            let o = self.opts(Some(r))?;
            per_route.push((r.clone(), o.to_json()));
        }
        let pass_plan = self.pass_plan.clone();
        let offered = sup_options(self.support.as_ref());
        let core = self.core.clone();
        let stop = self.auto_stop.clone();
        let base = opt.to_json();
        v.spawn(Box::new(move |post: &dyn Post| {
            let r = core.call_with("autopilot.run", vec![gj(&g), base.clone(), json!(routes)], &mut |ev, a| match ev {
                "options" => {
                    let r = a.first().map(pstr).unwrap_or_default();
                    Ok(per_route.iter().find(|x| x.0 == r).map(|x| x.1.clone()).unwrap_or_else(|| base.clone()))
                }
                "log" => {
                    post.post(Msg::Log(a.first().map(pstr).unwrap_or_default(), a.get(1).map(pstr).unwrap_or_default()));
                    Ok(V::Null)
                }
                "stop" => Ok(json!(stop.load(Ordering::SeqCst))),
                // the install hook passes on_log only: steps and progress are not shown
                _ => core.call_with("installer.install", vec![gj(&g), a.get(1).cloned().unwrap_or(V::Null)], &mut |ev, la| {
                    if ev == "log" {
                        post.post(Msg::Log(la.first().map(pstr).unwrap_or_default(), String::new()));
                    }
                    Ok(V::Null)
                }),
            });
            match r {
                Ok(out) => post.post(Msg::Autopilot { g, out: outcome_full(&out), plan: pass_plan, offered: Some(offered) }),
                Err(e) if e.isa("InstallError") => post.post(Msg::Autofail { g, text: e.msg, plan: pass_plan, offered: Some(offered) }),
                Err(e) => {
                    let _ = core.call("log.exception", vec![json!("the autopilot pass")]);
                    post.post(Msg::Autofail { g, text: tb(&e), plan: pass_plan, offered: Some(offered) });
                }
            }
        }));
        v.refresh("game", true);
        Ok(())
    }

    pub fn stop_autopilot(&mut self, v: &mut dyn View) {
        self.auto_stop.store(true, Ordering::SeqCst);
        v.write("> stopping when this install finishes", "warn");
        self.action = "stopping".into();
        v.refresh("game", true);
    }

    pub(crate) fn on_autofail(&mut self, v: &mut dyn View, g: Game, text: String, plan: Option<(Vec<String>, Vec<String>)>, offered: Option<Vec<String>>) -> PyResult<()> {
        self.on_autopilot(v, Some(g), outcome_full(&json!({"stopped": text})), plan, offered)?;
        v.write(&text, "err");
        Ok(())
    }

    pub(crate) fn on_autopilot(&mut self, v: &mut dyn View, g: Option<Game>, out: V, pass_plan: Option<(Vec<String>, Vec<String>)>, offered: Option<Vec<String>>) -> PyResult<()> {
        // The pass waits for the person to close the game, so another game's
        // page is often open by the time it ends.
        let here = g.is_some() && same(g.as_ref(), self.game.as_ref());
        self.auto_stop.store(false, Ordering::SeqCst);
        self.idle(v);
        v.write("", "");
        let summary = pstr(&self.c("autopilot.summary", vec![out.clone()])?);
        let who = match (&g, here) {
            (Some(g), false) => format!("{}: ", g.name),
            _ => String::new(),
        };
        v.write(&format!("> {who}{summary}"), if truthy(at(&out, "ok")) { "ok" } else { "warn" });
        let mut left = if truthy(at(&out, "installed")) { pstr(at(&out, "installed")) } else { pstr(at(&out, "left")) };
        let options = offered.unwrap_or_else(|| sup_options(self.support.as_ref()));
        if !left.is_empty() && !options.is_empty() && !options.contains(&left) {
            v.write(&format!("> the folder's record says a {left} install is in it - 'uninstall' takes that out."), "warn");
            left.clear();
        }
        let tries: Vec<V> = items(at(&out, "attempts"))
            .iter()
            .map(|a| {
                let l = loaded(a);
                let mut note = if truthy(at(a, "note")) { pstr(at(a, "note")) } else { (if l { "loaded" } else { "" }).to_string() };
                let seen = drawing_words(&pstr(at(a, "drawing")));
                if !seen.is_empty() {
                    note = if note.is_empty() { seen.to_string() } else { format!("{note} - {seen}") };
                }
                json!({"route": at(a, "route"), "ok": l, "note": note})
            })
            .collect();
        // The pass is remembered: the watcher offers the next route.
        let t = tried(&out);
        let (plan, before) = pass_plan.or_else(|| self.pass_plan.clone()).unwrap_or_else(|| (t.clone(), vec![]));
        if let Some(g) = &g {
            let mut all = before.clone();
            all.extend(t.iter().cloned());
            v.remember_plan(g, &plan, &all);
            // what the card and page said came from the install before this pass
            self.pop_verdict(g)?;
            v.dlss_reread(Some(g));
        }
        v.watch_refresh();
        if !left.is_empty() {
            if let Some(g) = &g {
                v.forget_row(Some(g));
                self.watch_this_game(Some(g));
                v.remember_library();
            }
        }
        if here {
            let summary2 = pstr(&self.c("autopilot.summary", vec![out.clone()])?);
            self.result = Some(json!({"kind": "autopilot", "ok": truthy(at(&out, "ok")), "title": summary2, "tries": tries}));
            if !left.is_empty() && options.contains(&left) {
                self.apply_route(v, &left)?;
            }
            let g = self.game.clone().unwrap();
            if truthy(at(&out, "ok")) && crate::control::jv(&g.kind).as_str() != Some("video") && !left.is_empty() {
                self.steps = self.route_steps(&left, true)?;
                let steps = self.steps.clone();
                self.write_steps(v, &steps);
            }
        }
        v.check_stale();
        v.refresh("game", false);
        v.refresh("library", true);
        Ok(())
    }

    pub fn uninstall(&mut self, v: &mut dyn View) -> PyResult<()> {
        let Some(g) = self.game.clone() else { return Ok(()) };
        if self.busy {
            return Ok(());
        }
        if !v.ask(
            &dlss5_i18n::t!("ask.uninstall.title"),
            &dlss5_i18n::t!("ask.uninstall.body", game = g.name),
            &dlss5_i18n::t!("btn.uninstall"),
            &dlss5_i18n::t!("btn.keep"),
            true,
        ) {
            return Ok(());
        }
        self.busy = true;
        self.action = "uninstalling".into();
        self.job_game = Some(g.clone());
        v.write("", "");
        v.write("=== uninstalling ===", "head");
        let core = self.core.clone();
        v.spawn(Box::new(move |post: &dyn Post| {
            let r = core.call_with("installer.uninstall", vec![gj(&g)], &mut |_, a| {
                post.post(Msg::Log(a.first().map(pstr).unwrap_or_default(), String::new()));
                Ok(V::Null)
            });
            match r {
                Ok(items) => post.post(Msg::Removed { g, items }),
                Err(e) if e.isa("RateLimited") || e.isa("Unavailable") => post.post(Msg::Fail { g: Some(g), text: e.msg }),
                Err(e) => {
                    let _ = core.call("log.exception", vec![json!("uninstalling")]);
                    post.post(Msg::Fail { g: Some(g), text: tb(&e) });
                }
            }
        }));
        v.refresh("game", true);
        Ok(())
    }

    pub(crate) fn on_removed(&mut self, v: &mut dyn View, g: Game, removed: V) -> PyResult<()> {
        let here = same(Some(&g), self.game.as_ref());
        self.set_stopped(Some(&g), "");
        self.idle(v);
        v.forget_row(Some(&g));
        v.dlss_reread(Some(&g));
        v.remember_library();
        self.pop_verdict(&g)?;
        if let V::Object(p) = &mut self.plans {
            p.shift_remove(&g.install_dir());
        }
        self.c("prefs.set_", vec![json!("autopilot_plans"), self.plans.clone()])?;
        let n = items(&removed).len();
        v.write(&format!("> uninstalled{} ({n} items)", if here { String::new() } else { format!(" {}", g.name) }), "ok");
        v.watch_refresh();
        if here {
            // The last diagnosis described files that are gone now (#761).
            self.drop_bench_timer(v);
            self.forget_last_session();
            self.defaults_for = None;
            self.result = Some(json!({"kind": "removed", "title": "uninstalled - the game's own files are back"}));
            self.steps.clear();
        }
        // The one thing an uninstall can leave behind, said where it is seen (gate 2.0.9).
        let left = (|| -> PyResult<V> {
            let vg = self.c("prefs.vulkan_games_or_none", vec![])?;
            if vg == json!([]) {
                self.c("vulkan.machine_leftover", vec![])
            } else {
                Ok(json!([]))
            }
        })()
        .unwrap_or_else(|_| json!([]));
        if truthy(&left) {
            let text = self.c("installer.machine_leftover_text", vec![left])?;
            if here {
                self.result = Some(json!({"kind": "removed", "title": "uninstalled - the game's own files are back", "warnings": [pstr(&text)]}));
            } else {
                // One line, so the instruction is not what gets cut off.
                v.status("ReShade's Vulkan layer is still registered for all users - start this tool once as administrator to remove it");
            }
        }
        v.check_stale();
        v.refresh("game", false);
        v.refresh("library", true);
        Ok(())
    }

    pub fn start_game(&mut self, v: &mut dyn View) -> PyResult<()> {
        let Some(g) = self.game.clone() else { return Ok(()) };
        if self.busy {
            return Ok(());
        }
        if !g.installed()? {
            v.write("> nothing of ours is installed in this folder yet - the game starts as it always does", "warn");
        }
        self.launching = true;
        self.watch_this_game(Some(&g));
        let core = self.core.clone();
        v.spawn(Box::new(move |post: &dyn Post| {
            let (ok, said) = match core.call("autopilot.start", vec![gj(&g)]).and_then(|r| pair(&r)) {
                Ok((a, b)) => (truthy(&a), txt(&b)),
                Err(e) => {
                    let _ = core.call("log.exception", vec![json!("starting the game")]);
                    (false, format!("it could not be started from here ({})", e.msg))
                }
            };
            post.post(Msg::Launched { g, ok, said });
        }));
        v.refresh("game", true);
        Ok(())
    }

    pub(crate) fn on_launched(&mut self, v: &mut dyn View, g: Game, ok: bool, said: String) -> PyResult<()> {
        let name = if g.exe.is_some() { exe_name(&g) } else { g.name.to_string() };
        v.after(if ok { 10000 } else { 0 }, Timer::Launched);
        if ok {
            v.write(&format!("> started {name}"), "ok");
            if !said.is_empty() {
                v.write(&format!("   {said}"), "");
            }
            if g.installed()? {
                let t = if v.watch_on() {
                    "   play, then close the game - the answer comes up here by itself"
                } else {
                    "   the tool is watching for it - play, close the game, then press 'did it work?'"
                };
                v.write(t, "");
            }
            v.status(&dlss5_i18n::t!("status.started", game = name));
        } else {
            let s = if said.is_empty() { "it did not start from here".to_string() } else { said.clone() };
            v.write(&format!("> {s}"), "warn");
            v.status(&if said.is_empty() { dlss5_i18n::t!("status.did_not_start") } else { said });
        }
        Ok(())
    }

    // ---------------------------------------------------------------- checks
    pub fn preview(&mut self, v: &mut dyn View) -> PyResult<()> {
        let Some(g) = self.game.clone() else { return Ok(()) };
        if self.busy {
            return Ok(());
        }
        let opt = self.opts(None)?;
        self.busy = true;
        self.action = "preview".into();
        v.write("", "");
        v.write("=== what will happen ===", "head");
        v.toggle_log(true);
        let core = self.core.clone();
        let oj = opt.to_json();
        v.spawn(Box::new(move |post: &dyn Post| match core.call("installer.preview", vec![gj(&g), oj]) {
            Ok(pv) => post.post(Msg::Preview(Ok(pv))),
            Err(e) => {
                let _ = core.call("log.exception", vec![json!("preview")]);
                post.post(Msg::Preview(Err(e)));
            }
        }));
        Ok(())
    }

    pub(crate) fn on_preview(&mut self, v: &mut dyn View, pv: Result<V, PyErr>) -> PyResult<()> {
        self.idle(v);
        let pv = match pv {
            Ok(p) => p,
            Err(e) => {
                v.write(&format!("!! preview failed: {}", e.msg), "err");
                return Ok(());
            }
        };
        for line in sl(&self.c("installer.preview_lines", vec![pv])?) {
            let tag = if line.starts_with("cannot") {
                "err"
            } else if line.starts_with("warning") || line.starts_with("outside") {
                "warn"
            } else {
                ""
            };
            v.write(&format!("   {line}"), tag);
        }
        v.write("   nothing is downloaded or written by this preview", "");
        Ok(())
    }

    pub fn check_versions(&mut self, v: &mut dyn View) -> PyResult<()> {
        let Some(g) = self.game.clone() else { return Ok(()) };
        if self.busy {
            return Ok(());
        }
        if !g.installed()? {
            v.write("> nothing is installed in this folder yet", "warn");
            return Ok(());
        }
        self.busy = true;
        self.action = "checking".into();
        v.write("", "");
        v.write("=== component versions ===", "head");
        v.toggle_log(true);
        let core = self.core.clone();
        v.spawn(Box::new(move |post: &dyn Post| match core.call("components.check", vec![json!(g.install_dir())]) {
            Ok(c) => post.post(Msg::Components(c)),
            Err(_) => {
                let _ = core.call("log.exception", vec![json!("checking component versions")]);
                post.post(Msg::Components(json!([])));
            }
        }));
        Ok(())
    }

    pub(crate) fn on_components(&mut self, v: &mut dyn View, its: V) -> PyResult<()> {
        self.idle(v);
        let list = items(&its);
        if list.is_empty() {
            v.write("  could not read any recorded versions - install again to record them", "warn");
            return Ok(());
        }
        for it in &list {
            let (name, inst, latest) = (pstr(at(it, "name")), pstr(at(it, "installed")), pstr(at(it, "latest")));
            if truthy(at(it, "note")) {
                v.write(&format!("[!!]   {name}: {inst} - {}", pstr(at(it, "note"))), "warn");
            } else if truthy(at(it, "outdated")) {
                v.write(&format!("[!!]   {name}: {inst} -> {latest}"), "warn");
            } else if !py::val::eq(at(it, "installed"), at(it, "latest")) {
                v.write(&format!("[--]   {name}: {inst} (current is {latest}, a different build)"), "");
            } else {
                v.write(&format!("[ok]   {name}: {inst}"), "ok");
            }
        }
        let stale = list.iter().any(|i| truthy(at(i, "outdated")));
        let summary = pstr(&self.c("components.summary", vec![its.clone()])?);
        v.write(&format!("> {summary}"), if stale { "warn" } else { "ok" });
        if stale {
            v.write("  press update - your settings and backups are kept", "");
        }
        Ok(())
    }

    pub fn compare(&mut self, v: &mut dyn View) {
        let Some(g) = self.game.clone() else { return };
        if let Err(e) = v.open_compare(&g.install_dir(), &g.name.to_string()) {
            let _ = self.c("log.exception", vec![json!("compare window")]);
            v.error("before / after", &format!("could not open the comparison:\n{e}"));
        }
    }

    /// 'record before/after': a clip of the running game, effect on, off,
    /// on - only while the watcher sees this installed game running, the one
    /// time the switch has a picture to act on. `running`: is_running(game).
    pub fn clip_offer(&self, running: bool) -> bool {
        let Some(g) = self.game.as_ref() else { return false };
        if self.clipping || !g.installed().unwrap_or(false) {
            return false;
        }
        running
    }

    pub fn record_clip(&mut self, v: &mut dyn View) {
        let Some(g) = self.game.clone() else { return };
        let running = v.is_running(&g);
        if !self.clip_offer(running) {
            return;
        }
        self.clipping = true;
        let target = g.exe.clone().filter(|e| !e.is_empty()).unwrap_or_else(|| g.install_dir());
        v.write(
            &format!("> recording {} s of {}: the effect goes on, off, on - keep the game in front", { let x = dlss5_clip::DEFAULT_SECONDS; if x.fract() == 0.0 { format!("{}", x as i64) } else { format!("{x}") } }, g.name),
            "head",
        );
        let core = self.core.clone();
        v.spawn(Box::new(move |post: &dyn Post| {
            let r = core.call_with("clip.record", vec![json!(target)], &mut |_, a| {
                post.post(Msg::Log(format!("  {}", a.first().map(pstr).unwrap_or_default()), String::new()));
                Ok(V::Null)
            });
            match r {
                Ok(out) => post.post(Msg::Clipped { g, out: pstr(&out), err: String::new() }),
                Err(e) => {
                    let err = if e.msg.is_empty() { e.cls.clone() } else { e.msg.clone() };
                    post.post(Msg::Clipped { g, out: String::new(), err })
                }
            }
        }));
        v.refresh("game", true);
    }

    pub(crate) fn on_clipped(&mut self, v: &mut dyn View, g: Game, out: String, err: String) {
        self.clipping = false;
        if !out.is_empty() {
            v.write(&format!("> {}: clip saved - {out}", g.name), "ok");
            v.status(&format!("clip saved: {}", py::path::name(&out)));
        } else {
            v.write(&format!("[fail] {}: no clip - {err}", g.name), "err");
        }
        v.refresh("game", true);
    }

    pub fn open_folder(&mut self, v: &mut dyn View) -> PyResult<()> {
        if let Some(g) = &self.game {
            v.open_url(&g.install_dir()).map_err(|e| PyErr::new("RuntimeError", e))?;
        }
        Ok(())
    }

    pub fn pick_renodx(&mut self, v: &mut dyn View) -> PyResult<()> {
        let Some(p) = v.pick_file("select the renodx add-on you downloaded", &[("reshade add-on", "*.addon64 *.addon"), ("all files", "*.*")]) else { return Ok(()) };
        if p.is_empty() {
            return Ok(());
        }
        let p = py::path::pathlib_str(&p);
        self.c("prefs.remember_renodx", vec![json!(p)])?;
        // the list reads the file found on entry; the one just chosen
        // replaces it for its own family
        if let Ok(sf) = self.c("prefs.is_renodx_sf", vec![json!(p)]) {
            if let Some(e) = self.entry.as_mut() {
                let sf = truthy(&sf);
                let rl = e.renodx_local.get_or_insert_with(Vec::new);
                if let Some(x) = rl.iter_mut().find(|x| x.0 == sf) {
                    x.1 = Some(p.clone());
                } else {
                    rl.push((sf, Some(p.clone())));
                }
            }
        }
        self.settings.insert("renodx".into(), json!("local"));
        v.write(&format!("> dlss5 add-on: your own file {}", py::path::name(&p)), "ok");
        v.refresh("game", true);
        Ok(())
    }

    /// The page's "the last install was taken back out" line, kept to what
    /// the folder holds now (gate 2.0.7).
    pub(crate) fn set_stopped(&mut self, g: Option<&Game>, why: &str) {
        if g.is_some() && same(g, self.game.as_ref()) {
            if let Some(e) = self.entry.as_mut() {
                e.stopped = Some(why.to_string());
            }
        }
    }

    /// 'add your own...' beside 'frame generation files' (#370).
    pub fn pick_own_fg(&mut self, v: &mut dyn View) -> PyResult<()> {
        let ps = v.pick_files(
            "select the frame generation files you downloaded (version.dll, and dlssg_sm86.ini for dlssg_for_sm86)",
            &[("dll and ini", "*.dll *.ini"), ("all files", "*.*")],
        );
        if ps.is_empty() {
            return Ok(());
        }
        let paths: Vec<String> = ps.iter().map(|p| py::path::pathlib_str(p)).collect();
        let r = (|| -> PyResult<String> {
            let (key, files) = pair(&self.c("ownfg.identify", vec![json!(paths)])?)?;
            self.c("ownfg.store", vec![key.clone(), files])?;
            Ok(pstr(&key))
        })();
        let key = match r {
            Ok(k) => k,
            Err(e) if e.isa("OwnFgError") => {
                v.write(&format!("[fail] frame generation files: {}", e.msg), "err");
                v.error("frame generation files", &e.msg);
                return Ok(());
            }
            Err(e) if e.isa("OSError") => {
                v.write(&format!("[fail] frame generation files: could not copy them ({})", e.msg), "err");
                v.error("frame generation files", &format!("could not copy them ({})", e.msg));
                return Ok(());
            }
            Err(e) => return Err(e),
        };
        if let Some(e) = self.entry.as_mut() {
            let mut have = e.own_fg.clone().map(|x| items(&x)).unwrap_or_default();
            if !have.iter().any(|h| h.as_str() == Some(key.as_str())) {
                have.push(json!(key));
            }
            e.own_fg = Some(V::Array(have));
        }
        self.settings.insert("own_fg".into(), json!(key));
        v.write(&format!("> frame generation files: {} - {} go in with the next install", dlss5_ownfg::label(&key), dlss5_ownfg::dests(&key).join(", ")), "ok");
        v.write(&format!("  {}", dlss5_ownfg::UNTRIED), "warn");
        let sm = self.sm_();
        if key.starts_with("sm86") && sm.map(|s| s != 0 && s >= 89).unwrap_or(false) {
            v.write("  this card runs DLSS frame generation itself - dlssg_for_sm86 is for RTX 30", "warn");
        }
        v.refresh("game", true);
        Ok(())
    }

    /// 'forget frame generation files': the tool's copy of the chosen set is
    /// deleted, for every game, and the choice goes back to none.
    pub fn forget_own_fg(&mut self, v: &mut dyn View) -> PyResult<()> {
        let key = txt(self.settings.get("own_fg").unwrap_or(&V::Null));
        if self.busy || !ownfg_known(&key) {
            return Ok(());
        }
        let label = dlss5_ownfg::label(&key);
        if !v.ask(
            &dlss5_i18n::t!("ask.forget_fg.title"),
            &format!("Delete the tool's copy of {label}? Every game that has them installed loses them on its next install or uninstall."),
            &dlss5_i18n::t!("btn.forget"),
            &dlss5_i18n::t!("btn.cancel"),
            true,
        ) {
            return Ok(());
        }
        self.c("ownfg.forget", vec![json!(key)])?;
        if let Some(e) = self.entry.as_mut() {
            let have = e.own_fg.clone().map(|x| items(&x)).unwrap_or_default();
            e.own_fg = Some(V::Array(have.into_iter().filter(|k| k.as_str() != Some(key.as_str())).collect()));
        }
        self.settings.insert("own_fg".into(), json!(""));
        let on_record = match &self.game {
            Some(g) => (|| -> PyResult<bool> {
                let man = self.c("installer._previous_manifest", vec![json!(g.install_dir())])?;
                Ok(dlss5_ownfg::recorded(&man)?.0 == key)
            })()
            .unwrap_or(false),
            None => false,
        };
        v.write(&format!("> frame generation files: {label} forgotten - the tool's copy is deleted, for every game"), "ok");
        if on_record {
            v.write("  they are still in this game's folder: 'update' or 'uninstall' takes them out", "");
        }
        v.refresh("game", true);
        Ok(())
    }

    // ---------------------------------------------------------------- profiles
    pub fn profile_names(&self) -> Vec<String> {
        let mut out = vec!["(none)".to_string()];
        if let Ok(V::Array(a)) = self.c("profiles.list_profiles", vec![]) {
            // Quality/Balanced/Performance are work-area steps only; on this
            // route and API nothing reads the work area.
            let applies = self.work_applies(None);
            for n in a.iter().map(pstr) {
                if applies || !truthy(&self.c("profiles.is_builtin", vec![json!(n)]).unwrap_or(V::Null)) {
                    out.push(n);
                }
            }
        }
        out
    }

    pub fn load_profile(&mut self, v: &mut dyn View, name: &str) -> PyResult<()> {
        self.profile = name.to_string();
        self.profile_extra = None;
        if name == "(none)" {
            v.refresh("game", true);
            return Ok(());
        }
        let opt = match self.c("profiles.load", vec![json!(name)]) {
            Ok(o) => dlss5_installbase::Options::from_json(&o),
            Err(e) => {
                v.error("profile", &e.msg);
                return Ok(());
            }
        };
        self.profile_extra = Some(opt.clone());
        // A built-in preset is three work-area steps for any route; it
        // carries no route of its own.
        let builtin = truthy(&self.c("profiles.is_builtin", vec![json!(name)])?);
        if builtin && !self.work_applies(None) {
            self.profile = "(none)".to_string();
            self.profile_extra = None;
            v.write(&format!("!! profile '{name}' only sets the work area, which {} does not read on this game", self.route), "warn");
            v.refresh("game", true);
            return Ok(());
        }
        if builtin {
        } else if self.support.is_some() && sup_options(self.support.as_ref()).contains(&opt.path) {
            self.apply_route(v, &opt.path)?;
        } else if opt.path != self.route {
            v.write(&format!("!! profile wants the {} route, which this game does not offer - keeping {}", opt.path, self.route), "warn");
        }
        self.settings_from(&opt, None, builtin)?;
        let d = sl(&self.c("profiles.describe", vec![opt.to_json()])?);
        v.write(&format!("> profile '{name}': {}", d.join(", ")), "ok");
        v.refresh("game", true);
        Ok(())
    }

    /// Options - a profile, or the record of the install in this folder -
    /// into the page's settings, for the rows the route shows. Each value
    /// is checked against the dropdown it lands in: a record or a profile
    /// is a file another version (or a person) wrote.
    pub(crate) fn settings_from(&mut self, opt: &Options, man: Option<&V>, dials_only: bool) -> PyResult<()> {
        use crate::control::jv;
        let feed = jv(&opt.feed);
        let nr = jv(&opt.nr);
        let feed = if feed.is_object() { feed } else { json!({}) };
        let nr = if nr.is_object() { nr } else { json!({}) };
        let g0 = |d: &V, k: &str, def: V| d.get(k).cloned().unwrap_or(def);
        let numd = |x: &V, def: i64| py::ops::int_round(x).unwrap_or(def);
        let ws = at(&nr, "WorkingScale").clone();
        if self.route == dlss::OPTI && !ws.is_null() {
            let w = match &ws {
                V::Bool(b) => py::ops::round_int(*b as i64 as f64 * 100.0).ok().and_then(|i| i.to_i64()),
                V::Number(n) => py::ops::round_int(n.as_f64().unwrap_or(0.0) * 100.0).ok().and_then(|i| i.to_i64()),
                V::String(s) => py::int::parse_float_str(s).ok().and_then(|f| py::ops::round_int(f * 100.0).ok()).and_then(|i| i.to_i64()),
                _ => None,
            };
            if let Some(w) = w {
                if (dlss5_optiscaler::NR_SCALE_MIN..=dlss5_optiscaler::NR_SCALE_MAX).contains(&w) {
                    self.settings.insert("workres".into(), json!(w));
                }
            }
        } else if self.route == dlss::FEEDER && self.shown_setting("workres")? && !at(&feed, "work_resolution").is_null() {
            if let Some(wr) = py::ops::int_round(at(&feed, "work_resolution")) {
                if (50..=100).contains(&wr) {
                    self.settings.insert("workres".into(), json!(wr));
                }
            }
        }
        let has = |t: &[(i64, &str)], k: i64| t.iter().any(|x| x.0 == k);
        if self.shown_setting("preset")? {
            let p = numd(&g0(&feed, "preset", json!(0)), 0);
            if has(dlss5_feedcfg::PRESETS, p) {
                self.settings.insert("preset".into(), json!(p));
            }
        }
        if self.shown_setting("nr_preset")? {
            let p = numd(&g0(&nr, "Preset", json!(0)), 0);
            if has(&dlss5_optiscaler::NR_PRESETS, p) {
                self.settings.insert("nr_preset".into(), json!(p));
            }
        }
        if dials_only {
            self.refresh_notes()?;
            return Ok(());
        }
        if self.shown_setting("hdr")? {
            let h = numd(&g0(&feed, "hdr", json!(-1)), -1);
            if has(dlss5_feedcfg::HDR, h) {
                self.settings.insert("hdr".into(), json!(h));
            }
        }
        if self.shown_setting("nr_style")? {
            let st = numd(&g0(&nr, "Style", json!(0)), 0);
            if has(&dlss5_optiscaler::NR_STYLES, st) {
                self.settings.insert("nr_style".into(), json!(st));
            }
        }
        let ps = numd(&g0(&nr, "Passes", json!(0)), 0);
        if has(&dlss5_optiscaler::NR_PASSES, ps) {
            self.settings.insert("nr_passes".into(), json!(ps));
        }
        if self.shown_setting("provider")? {
            if let Some(p) = opt.provider.to_i64() {
                if dlss5_reshade_ini::PROVIDERS.iter().any(|x| x.0 == p) {
                    self.settings.insert("provider".into(), json!(p));
                }
            }
        }
        // dxvk before the proxy and keep_dlss before dlss: each decides
        // whether the other's row is shown
        if self.shown_setting("dxvk")? {
            let d = opt.dxvk
                || man.map(|m| truthy(at(&or_dict(m.clone()), "dxvk"))).unwrap_or(false)
                || self.entry_or_empty().dxvk.unwrap_or(false);
            self.settings.insert("dxvk".into(), json!(d));
        }
        if self.shown_setting("keep_dlss")? {
            self.settings.insert("keep_dlss".into(), json!(opt.keep_game_dlss));
        }
        for (key, value) in [("fg", opt.fg), ("mfg", opt.mfg), ("vr", opt.vr), ("remix_swap", opt.remix_swap), ("gpu_pref", opt.gpu_pref), ("feed_helper", opt.feed_helper)] {
            if self.shown_setting(key)? {
                self.settings.insert(key.into(), json!(value));
            }
        }
        // 3.0 switches, in the order each decides the next one's row
        if self.shown_setting("probe")? {
            self.settings.insert("probe".into(), json!(opt.probe));
        }
        for (key, value) in [("nr_off", opt.nr_off), ("vr_headset", opt.vr_headset), ("highlight_protect", opt.highlight_protect)] {
            if self.shown_setting(key)? {
                self.settings.insert(key.into(), json!(value));
            }
        }
        if self.shown_setting("fps_cap")? {
            let cap = opt.fps_cap;
            self.settings.insert("fps_cap".into(), json!(if crate::v30::FPS_CAPS.contains(&cap) { cap } else { 0 }));
        }
        for (key, value) in [("hp_strength", opt.highlight_strength), ("hp_threshold", opt.highlight_threshold)] {
            if self.shown_setting(key)? {
                let v = crate::v30::dial(Some(&json!(value)));
                let (lo, hi, _) = crate::v30::look_dial(key).unwrap();
                self.settings.insert(key.into(), json!(if lo <= v && v <= hi { v } else { -1 }));
            }
        }
        if let (true, V::Object(fov)) = (self.shown_setting("fov_scale")?, jv(&opt.fov)) {
            for (k, v) in crate::v30::fov_settings(&fov) {
                self.settings.insert(k.into(), v);
            }
        }
        if let (true, V::Object(look)) = (self.shown_setting("look_tone")?, jv(&opt.look)) {
            for (key, name) in [("look_tone", "LocalToneStrength"), ("look_skin", "SkinStructureStrength")] {
                self.settings.insert(key.into(), json!(crate::v30::dial(look.get(name))));
            }
            let m = match look.get("AutoMask") {
                Some(V::Number(n)) if n.as_i64() == Some(0) || n.as_i64() == Some(1) => n.as_i64().unwrap(),
                _ => -1,
            };
            self.settings.insert("look_mask".into(), json!(m));
        }
        if self.shown_setting("feeder")? {
            let tag = opt.feeder_tag.clone();
            let f = if !tag.is_empty() && tag != "stable" && tag != "pre" {
                tag
            } else if opt.feeder_prerelease {
                "pre".into()
            } else {
                "stable".into()
            };
            self.settings.insert("feeder".into(), json!(f));
        }
        if self.shown_setting("opti_build")? && dlss5_optiscaler::BUILDS.iter().any(|b| b.0 == opt.opti_build) {
            self.settings.insert("opti_build".into(), json!(opt.opti_build));
        }
        // after the build: only the pre-SR builds read it
        if self.shown_setting("hud_untouched")? {
            self.settings.insert("hud_untouched".into(), json!(opt.hud_untouched));
        }
        if self.shown_setting("own_fg")? {
            let keep = ownfg_known(&opt.own_fg) && !truthy(&self.c("ownfg.forgotten", vec![json!(opt.own_fg)])?);
            self.settings.insert("own_fg".into(), json!(if keep { opt.own_fg.clone() } else { String::new() }));
        }
        let own = py::json::to_serde(&opt.own_files);
        for key in crate::v30::OWN_ROWS {
            if self.shown_setting(key)? {
                let v = match own.get(&key[4..]) {
                    Some(V::String(p)) => p.clone(),
                    _ => String::new(),
                };
                self.settings.insert(key.into(), json!(v));
            }
        }
        if self.shown_setting("opti_proxy")? {
            let p = if dlss5_optiscaler::PROXY_NAMES.contains(&opt.opti_proxy.as_str()) { opt.opti_proxy.clone() } else { String::new() };
            self.settings.insert("opti_proxy".into(), json!(p));
        }
        let mut proxy = opt.reshade_proxy.clone();
        if let (Some(_), Some(g)) = (man, &self.game) {
            // the record keeps the name ReShade went in under; the name auto
            // picks anyway stays auto, and is not drawn as a change
            if proxy == dlss5_installer::proxy_name(&g.api, "") {
                proxy.clear();
            }
        }
        if self.shown_setting("reshade_proxy")? {
            let p = if dlss5_installer::RESHADE_PROXIES.contains(&proxy.as_str()) { proxy } else { String::new() };
            self.settings.insert("reshade_proxy".into(), json!(p));
        }
        if self.shown_setting("dlssd")? {
            let d = if opt.dlssd.is_empty() { DLSSD_KEEP.to_string() } else { opt.dlssd.clone() };
            self.settings.insert("dlssd".into(), json!(d));
        }
        // Builds by label: None is auto - an update stays on auto and
        // fetches the newest, which is what update means.
        for (key, val) in [("renodx", &opt.renodx), ("dlssnr", &opt.dlssnr), ("dlss", &opt.dlss)] {
            if self.shown_setting(key)? {
                let s = match val {
                    Some(x) if !x.is_empty() => x.clone(),
                    _ => AUTO.into(),
                };
                self.settings.insert(key.into(), json!(s));
            }
        }
        self.refresh_notes()?;
        Ok(())
    }

    pub fn save_profile(&mut self, v: &mut dyn View) -> PyResult<()> {
        let Some(name) = v.ask_text(&dlss5_i18n::t!("ask.save_profile.title"), &dlss5_i18n::t!("ask.save_profile.body")) else { return Ok(()) };
        if name.is_empty() {
            return Ok(());
        }
        let n = py::strip(&name).to_string();
        let r = (|| -> PyResult<V> {
            let o = self.opts(None)?;
            self.c("profiles.save", vec![json!(n), o.to_json()])
        })();
        let p = match r {
            Ok(p) => p,
            Err(e) => {
                v.error("profile", &e.msg);
                return Ok(());
            }
        };
        self.profile = n;
        v.write(&format!("> profile saved: {} - pick it from 'profile' on any game", py::path::name(&pstr(&p))), "ok");
        v.refresh("game", true);
        Ok(())
    }

    pub fn delete_profile(&mut self, v: &mut dyn View) -> PyResult<()> {
        let name = self.profile.clone();
        if name == "(none)" || truthy(&self.c("profiles.is_builtin", vec![json!(name)])?) {
            v.info("profile", "pick one of your own profiles to delete");
            return Ok(());
        }
        if v.ask(
            &dlss5_i18n::t!("ask.delete_profile.title"),
            &dlss5_i18n::t!("ask.delete_profile.body", name = name),
            &dlss5_i18n::t!("btn.delete"),
            &dlss5_i18n::t!("btn.keep"),
            true,
        ) {
            self.c("profiles.delete", vec![json!(name)])?;
            self.profile = "(none)".into();
            self.profile_extra = None;
            v.refresh("game", true);
        }
        Ok(())
    }
}
