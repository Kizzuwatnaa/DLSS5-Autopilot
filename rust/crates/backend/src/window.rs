//! The window-level core calls by Python name (core/ui/app.py, remixpage.py,
//! vrpage.py): the update check and self-update, the bug report, the remix
//! mods and the OpenXR layer. Kept apart from `calls::NAMES` (the game
//! page's table, diffed against Python's real core) because several of
//! these act on the machine at once (restart, registry, browser): the test
//! runs only the harmless ones and checks the rest by their arm.

use std::path::Path;

use dlss5_core::py::err::{PyErr, PyResult};
use dlss5_core::py::json::{from_serde, J};
use dlss5_ctl_game::pstr;
use serde_json::{json, Value as V};

use crate::calls::{self, Cb};
use crate::*;

/// Every name `window` answers (ui's HANDOFF, "Call names the pages use").
pub const WINDOW_NAMES: &[&str] = &[
    "app.report_bug", "app.to_clipboard",
    "openxr.existing_registration", "openxr.is_ours", "openxr.unregister",
    "remix.is_remix_game",
    "remixdl.install", "remixdl.installed", "remixdl.remove",
    "remixlist.BUILT_IN", "remixlist.MODS", "remixlist.MORE", "remixlist.for_library",
    "reportout.save_zip",
    "selfupdate.apply_and_restart", "selfupdate.fetch", "selfupdate.running_exe", "selfupdate.settle",
    "update.check",
];

/// app.REPO_URL
pub const REPO_URL: &str = "https://github.com/Kizzuwatnaa/DLSS5-Autopilot";

fn mod_json(m: &dlss5_remixlist::RemixMod) -> V {
    json!({"game": m.game, "mod": m.mod_, "url": m.url, "note": m.note, "installable": m.installable,
           "patterns": m.patterns})
}

fn path_or_null(p: Option<std::path::PathBuf>) -> V {
    p.map(|p| json!(p.to_string_lossy())).unwrap_or(V::Null)
}

/// diagnose_model.Report out of the page's JSON (dreport_json's keys).
pub fn dreport_of(v: &V) -> Option<dlss5_diagnose_model::Report> {
    if !v.is_object() {
        return None;
    }
    let s = |k: &str| v.get(k).map(pstr).unwrap_or_default();
    let b = |k: &str| v.get(k).map(dlss5_ctl_game::truthy).unwrap_or(false);
    let findings = v["findings"]
        .as_array()
        .map(|l| {
            l.iter()
                .map(|f| dlss5_diagnose_model::Finding {
                    level: f.get("level").map(pstr).unwrap_or_default(),
                    title: f.get("title").map(pstr).unwrap_or_default(),
                    detail: f.get("detail").map(pstr).unwrap_or_default(),
                })
                .collect()
        })
        .unwrap_or_default();
    Some(dlss5_diagnose_model::Report {
        ran: b("ran"),
        verdict: s("verdict"),
        route: s("route"),
        findings,
        log_time: s("log_time"),
        never_ran: b("never_ran"),
        no_record: b("no_record"),
    })
}

/// webbrowser.open: the default browser, through the shell. With
/// DLSS5_UI_NO_BROWSER set (a check or a capture) nothing opens and the
/// link is only logged.
pub fn shell_open(url: &str) -> bool {
    if std::env::var_os("DLSS5_UI_NO_BROWSER").is_some() {
        dlss5_core::log::write(&format!("open (suppressed): {url}"), "");
        return true;
    }
    use windows_sys::Win32::UI::Shell::ShellExecuteW;
    let w = |s: &str| s.encode_utf16().chain(std::iter::once(0)).collect::<Vec<u16>>();
    let (op, f) = (w("open"), w(url));
    let r = unsafe { ShellExecuteW(std::ptr::null_mut(), op.as_ptr(), f.as_ptr(), std::ptr::null(), std::ptr::null(), 1) };
    (r as isize) > 32
}

impl Backend {
    /// One window-level call, or None when `name` is not one of them.
    pub(crate) fn window(&self, name: &str, args: &[V], cb: Cb<'_>) -> Option<PyResult<V>> {
        if !WINDOW_NAMES.contains(&name) {
            return None;
        }
        Some(self.window_call(name, args, cb))
    }

    fn window_call(&self, name: &str, args: &[V], cb: Cb<'_>) -> PyResult<V> {
        let arg = |i: usize| args.get(i).unwrap_or(&V::Null);
        let p = |i: usize| pstr(arg(i));
        Ok(match name {
            "update.check" => {
                // the Rust build asks about its own asset (PORTING.md, Divergences)
                let (newer, latest, url) = dlss5_update::check_rs(&self.net(), false);
                json!([newer, latest, url])
            }
            "selfupdate.running_exe" => path_or_null(dlss5_selfupdate::running_exe()),
            "selfupdate.fetch" => {
                let net = self.net();
                let mut prog = |d: i64, t: i64| {
                    let _ = cb("prog", vec![json!(d), json!(t)]);
                };
                json!(dlss5_selfupdate::fetch_rs(&net, Some(&mut prog))?.to_string_lossy())
            }
            "selfupdate.apply_and_restart" => {
                dlss5_selfupdate::apply_and_restart(&p(0))?;
                V::Null
            }
            // app.py calls settle() with its default version ""
            "selfupdate.settle" => json!(dlss5_selfupdate::settle(args.first().map(pstr).as_deref().unwrap_or(""))?),

            "app.to_clipboard" => json!(self.visual.as_ref().map(|v| v.set_clipboard(&p(0))).unwrap_or(false)),
            "app.report_bug" => self.report_bug(arg(0))?,
            "reportout.save_zip" => {
                let dir = arg(1).as_str().filter(|d| !d.is_empty()).map(String::from);
                path_or_null(dlss5_reportout::save_zip(&*self.machine, &p(0), dir.as_deref(), &p(2))?)
            }

            "remixlist.BUILT_IN" => V::Array(dlss5_remixlist::BUILT_IN.iter().map(mod_json).collect()),
            "remixlist.MODS" => V::Array(dlss5_remixlist::MODS.iter().map(mod_json).collect()),
            "remixlist.MORE" => V::Array(dlss5_remixlist::MORE.iter().map(|(a, b)| json!([a, b])).collect()),
            // [(index into the games, mod)]: the page holds the games
            "remixlist.for_library" => {
                let games: Vec<dlss5_remixlist::LibGame> = arg(0)
                    .as_array()
                    .map(|l| {
                        l.iter()
                            .map(|g| {
                                let gm = game_of(g);
                                dlss5_remixlist::LibGame {
                                    name: gm.name.py_str(),
                                    exe_name: gm.exe.as_deref().map(|e| dlss5_core::py::path::split(e).1.to_string()).unwrap_or_default(),
                                    folder: gm.folder.clone(),
                                    broken: !g.is_object(),
                                }
                            })
                            .collect()
                    })
                    .unwrap_or_default();
                V::Array(dlss5_remixlist::for_library(&games).into_iter().map(|(i, m)| json!([i, mod_json(m)])).collect())
            }
            "remix.is_remix_game" => json!(dlss5_remix::is_remix_game(Path::new(&p(0)))),
            "remixdl.installed" => dlss5_remixdl::installed(&p(0))?.unwrap_or(V::Null),
            "remixdl.install" => {
                let net = self.net();
                let cb = std::cell::RefCell::new(cb);
                let mut log = |t: &str| {
                    let _ = (cb.borrow_mut())("log", vec![json!(t)]);
                };
                let mut prog = |d: V, t: V| {
                    let _ = (cb.borrow_mut())("prog", vec![d, t]);
                };
                json!(dlss5_remixdl::install(&net, &p(0), &p(1), &mut log, Some(&mut prog))?)
            }
            "remixdl.remove" => {
                let mut log = |t: &str| {
                    let _ = cb("log", vec![json!(t)]);
                };
                json!(dlss5_remixdl::remove(&p(0), &mut log)?)
            }

            "openxr.existing_registration" => json!(dlss5_installer::openxr().existing_registration()),
            "openxr.is_ours" => json!(dlss5_installer::openxr().is_ours(&p(0))),
            "openxr.unregister" => json!(dlss5_installer::openxr().unregister()),
            _ => return Err(calls::unknown(name)),
        })
    }

    /// app.report_bug's core half: diagnose.issue_body, issue_url and
    /// reportout.deliver (save, copy, open). The page asked the questions;
    /// nothing is sent, the browser shows the issue and the person decides.
    /// Answers {"text": what happened, "body": the report}.
    fn report_bug(&self, req: &V) -> PyResult<V> {
        let s = |k: &str| req.get(k).and_then(|x| x.as_str()).unwrap_or("").to_string();
        let nop = &mut |_: &str, _: Vec<V>| Ok(V::Null);
        let drv = match self.dispatch("gpu.driver_version", &[], nop) {
            Ok(V::Null) | Err(_) => "?".to_string(),
            Ok(V::String(d)) if d.is_empty() => "?".to_string(),
            Ok(d) => pstr(&d),
        };
        let game = req.get("game").filter(|g| g.is_object()).map(game_of);
        let install_dir = req.get("install_dir").and_then(|d| d.as_str()).map(String::from);
        let mut route = "-".to_string();
        if let Some(d) = install_dir.as_deref().filter(|d| !d.is_empty()) {
            let m = dlss5_diagnose::evidence::manifest(d);
            if let Some(J::Str(r)) = m.get_str("path") {
                if !r.is_empty() {
                    route = r.clone();
                }
            }
        }
        if route == "-" && game.is_some() && !s("route").is_empty() {
            route = s("route");
        }
        let last_error = install_dir.as_deref().map(dlss5_installer::last_failure).unwrap_or_default();
        let diag_v = req.get("last_diag").map(|d| d.get("answered_from").filter(|a| a.is_object()).unwrap_or(d));
        let diag = if game.is_some() { diag_v.and_then(dreport_of) } else { None };
        let crash = if game.is_some() { req.get("last_crash").and_then(crash_of) } else { None };
        let answers = match req.get("answers").map(from_serde) {
            Some(J::Dict(d)) => Some(d),
            _ => None,
        };
        let sm = req.get("sm").map(from_serde).unwrap_or(J::Null);
        let log_path = dlss5_core::log::path().to_string_lossy().into_owned();
        let body = dlss5_diagnose::body::issue_body(
            &*self.machine,
            dlss5_update::VERSION,
            &s("card"),
            &sm,
            &drv,
            game.as_ref(),
            &route,
            diag.as_ref(),
            &dlss5_core::log::tail(60, 6000),
            &log_path,
            install_dir.as_deref(),
            &last_error,
            &dlss5_core::log::last_error(),
            answers.as_ref(),
            crash.as_ref(),
        );
        let repo = req.get("repo").and_then(|r| r.as_str()).unwrap_or(REPO_URL).to_string();
        let title = s("title");
        let (url, cut) = dlss5_diagnose::body::issue_url(&repo, &title, &body, dlss5_diagnose::body::URL_MAX, false);
        let clip = |t: &str| -> Result<bool, PyErr> { Ok(self.visual.as_ref().map(|v| v.set_clipboard(t)).unwrap_or(false)) };
        let opener = |u: &str| -> Result<bool, PyErr> { Ok((self.opener)(u)) };
        let link = |ok: bool| -> Result<(String, bool), PyErr> {
            Ok(dlss5_diagnose::body::issue_url(&repo, &title, &body, dlss5_diagnose::body::URL_MAX, ok))
        };
        let name = game.as_ref().map(|g| g.name.py_str()).unwrap_or_default();
        let done = dlss5_reportout::deliver(&body, &url, cut, &clip, &opener, &name, Some(&link))?;
        Ok(json!({"text": done.text, "body": body}))
    }
}
