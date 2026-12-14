//! core/diagnose/evidence.py from _live_evidence on; re-exported by
//! evidence.rs, so callers name everything as evidence::*.

use std::path::Path;

use crate::evidence::{installed_at, manifest, pat};
use crate::model::{self, Report};

use dlss5_core::py::err::{PyErr, PyResult};
use dlss5_core::py::json::{to_serde, Dict, J};
use dlss5_core::py::path as pp;
use serde_json::Value;

use crate::layer::{addon_in, dxvk_files, layer_clash, layer_detail, through_layer};
use crate::{
    clen, cut, g, is_file, join, is_str, items_or_empty, join_j, pname, s, s_or, when, Machine, BAD, INFO, OK, WARN,
};

fn jlist(v: &[String]) -> J {
    J::List(v.iter().map(|x| J::Str(x.clone())).collect())
}

/// sorted({Path(p).name for p in v}) of strings
fn sorted_names(v: &[String]) -> Vec<String> {
    let mut out: Vec<String> = v.iter().map(|p| pname(p)).collect();
    out.sort();
    out.dedup();
    out
}

/// The same over json.loads values: Path(p) of a non-str raises TypeError.
fn sorted_names_j(v: &[J]) -> PyResult<Vec<String>> {
    Ok(sorted_names(&strs_or_type(v)?))
}

fn strs_or_type(v: &[J]) -> PyResult<Vec<String>> {
    v.iter()
        .map(|x| match x {
            J::Str(t) => Ok(t.clone()),
            o => Err(PyErr::new(
                "TypeError",
                format!("argument should be a str or an os.PathLike object, not '{}'", o.type_name()),
            )),
        })
        .collect()
}

fn app_of(man: &Dict) -> &'static str {
    if is_str(g(man, "kind"), "video") {
        "app"
    } else {
        "game"
    }
}

/// Ask the running game itself, instead of guessing from an absent log.
/// True when it settled the question and wrote a verdict.
pub fn live_evidence(m: &dyn Machine, install_dir: &str, man: &Dict, rep: &mut Report) -> PyResult<bool> {
    // What the process would have to hold for this to say anything. With no
    // install record there is nothing in it.
    let files = items_or_empty(g(man, "files"))?;
    let want: Vec<String> = files
        .iter()
        .filter_map(|f| match f {
            J::Str(t) => {
                let l = t.to_lowercase();
                (l.ends_with(".dll") || l.ends_with(".addon64") || l.ends_with(".addon32")).then(|| t.clone())
            }
            _ => None,
        })
        .collect();
    let want_v = Value::Array(want.iter().map(|x| Value::String(x.clone())).collect());
    let seen = match m.inspect(install_dir, &want_v, &s_or(g(man, "exe"))) {
        Ok(v) => v,
        Err(_) => return Ok(false),
    };
    if seen.is_empty() {
        // The game has closed. Whatever the watcher wrote down while it WAS
        // running is the same evidence, dated - the common path.
        let r = (|| -> PyResult<bool> {
            let rec = dlss5_watch::last_sighting(install_dir, installed_at(install_dir), &m.watch_record())?;
            remembered_evidence(m, install_dir, man, rep, rec)
        })();
        return Ok(r.unwrap_or(false));
    }
    let sg = &seen[0];
    let app = app_of(man);
    let running = pname(&sg.proc.path);

    // Whatever else is true, the game IS running.
    if !sg.loaded.known() {
        rep.add(
            WARN,
            &format!("{running} is running now, and will not say what it has loaded."),
            &format!(
                "{}. So the {app} has been \
started - what could not be checked is whether the files \
here are in it. Anti-cheat and ReShade add-ons do not \
coexist; if this game has anti-cheat, that is the answer.",
                dlss5_core::py::text::capitalize(&sg.loaded.refused)
            ),
        );
        rep.verdict = format!(
            "{running} is running and nothing here has written a \
log - the process is protected, so nothing of ours \
can be read in it."
        );
        rep.never_ran = false;
        return Ok(true);
    }
    let recorded = s_or(g(man, "exe"));
    if !recorded.is_empty() && running.to_lowercase() != pname(&recorded).to_lowercase() {
        let rn = pname(&recorded);
        rep.add(
            BAD,
            &format!("The {app} is running from {running}, not {rn}."),
            &format!(
                "{} is the process that is up. The install went \
beside {rn}, and a process only loads what \
is beside the executable it started from. Point the tool at \
{running} and install again.",
                sg.proc.path
            ),
        );
        rep.verdict = format!("The {app} runs from {running}, and the install went beside {rn} - install again there.");
        rep.never_ran = false;
        return Ok(true);
    }
    let elsewhere = not_ngx_runtimes_s(&sg.elsewhere);
    if !elsewhere.is_empty() {
        let names = sorted_names(&elsewhere).join(", ");
        rep.add(
            BAD,
            &format!("The {app} loaded {names} from somewhere else, not from this folder."),
            &format!(
                "Its own copy is in the process: {}. A DLL already loaded under that name is never loaded a \
second time, so the one written here is ignored - another \
mod, an overlay, or the folder the game was started from \
got there first. Remove the other one, or install under a \
different name in the 'reshade loads as' dropdown.",
                elsewhere.iter().take(3).cloned().collect::<Vec<_>>().join("; ")
            ),
        );
        rep.verdict = format!("The {app} is loading {names} from another folder - ours is never reached.");
        rep.never_ran = false;
        return Ok(true);
    }
    let ours_j = jlist(&sg.ours);
    let has_addon = addon_in(&ours_j).unwrap_or(false);
    if !sg.ours.is_empty() && through_layer(man) && !has_addon {
        // DXVK (or the game itself) is in, and ReShade reaches this game as
        // a Vulkan layer: there is no proxy DLL to be "reached" (#238).
        if layer_clash(m, man).is_some() {
            rep.add(BAD, CLASH_TITLE, &format!("Loaded right now: {}{CLASH_REST}", sorted_names(&sg.ours).join(", ")));
            rep.verdict = CLASH_VERDICT.into();
            rep.never_ran = false;
            return Ok(true);
        }
        let detail = layer_detail(&sg.ours, &sg.missing, man, "right now")?;
        rep.add(WARN, &format!("Our files are loaded in {running}, and ReShade's Vulkan layer has written no log."), &detail);
        rep.verdict =
            format!("Loaded into {running}, and no log was written - ReShade's Vulkan layer is not reaching the game.");
        rep.never_ran = false;
        return Ok(true);
    }
    if !sg.ours.is_empty() && has_addon && !pp_exists(&join(install_dir, model::RESHADE_LOG)) {
        return Ok(no_log_written(rep, &running, "right now", &sg.ours, app));
    }
    if !sg.ours.is_empty() {
        rep.add(
            WARN,
            &format!("Our files are loaded in {running}, and nothing has written a log."),
            &format!(
                "Loaded right now: {}. So the proxy and the executable are both right, and \
what failed is further in - ReShade writes its log the \
moment it initialises, so it has been loaded and has not \
got that far. Close the game and press this again; if \
there is still no log, say so in an issue with this \
report.",
                sorted_names(&sg.ours).join("; ")
            ),
        );
        rep.verdict =
            format!("Loaded into {running}, and no log was written - the proxy is reached and ReShade is not initialising.");
        rep.never_ran = false;
        return Ok(true);
    }
    if want.is_empty() {
        rep.add(
            WARN,
            &format!("{running} is running, and nothing is recorded here to look for in it."),
            "What is read out of a running game is the list of files an \
install wrote; this folder's record names none, so this can \
say the game is up and nothing more. Close the game, \
install again, and the next run answers it.",
        );
        rep.verdict = format!("{running} is running - close it and install again, so there is a record to read it against.");
        rep.never_ran = false;
        return Ok(true);
    }
    // Not for a video app: its 'graphics api' row is not on the page.
    let graphics = (sg.loaded.known() && !is_str(g(man, "kind"), "video")).then(|| jlist(&sg.graphics));
    if wrong_api_verdict(install_dir, man, rep, &running, app, graphics.as_ref(), "") {
        return Ok(true);
    }
    if layer_only(man) {
        return Ok(layer_not_reached(rep, &running, "is running", app));
    }
    let modules = J::Int(dlss5_core::py::int::PyInt::from_i64(sg.loaded.paths.len() as i64));
    let gj = jlist(&sg.graphics);
    if !is_str(g(man, "kind"), "video")
        && sg.loaded.known()
        && starter_verdict(install_dir, man, rep, &running, "when the tool looked", &modules, &gj)
    {
        return Ok(true);
    }
    if !is_str(g(man, "kind"), "video")
        && sg.loaded.known()
        && not_drawing_yet(man, rep, &running, "when the tool looked", &modules, &gj)
    {
        return Ok(true);
    }
    rep.add(
        BAD,
        &format!("{running} is running and has loaded none of the files here."),
        &format!(
            "Windows lists every DLL in a process, and not one of this \
install's is in {running}. The {app} has been started, so it is \
not that - it does not load this folder's \
{} at all. Try another name in \
the 'reshade loads as' dropdown in the game's settings.",
            proxy_or(man)
        ),
    );
    rep.verdict = format!("{running} is running and has loaded nothing from this folder - try another proxy name.");
    rep.never_ran = false;
    Ok(true)
}

fn pp_exists(p: &str) -> bool {
    std::fs::metadata(p).is_ok()
}

/// man.get('proxy') or 'proxy DLL', as an f-string prints it
fn proxy_or(man: &Dict) -> String {
    let p = g(man, "proxy");
    if p.truthy() {
        s(p)
    } else {
        "proxy DLL".into()
    }
}

const CLASH_TITLE: &str = "The 32-bit ReShade layer carries the layer name \
the 64-bit one uses, so the Vulkan loader throws \
it away.";
const CLASH_REST: &str = ". Both of ReShade's layer manifests are called \
VK_LAYER_reshade, and an implicit layer name may \
only appear once: the loader keeps the 64-bit one, \
then refuses it because a 32-bit game cannot load \
it. Install again with this version - it gives the \
32-bit layer its own name.";
const CLASH_VERDICT: &str = "The 32-bit Vulkan layer is being discarded as a \
duplicate name - install again to rewrite it.";

/// Drop the DLSS runtimes from an "elsewhere" list. NGX and Streamline
/// load nvngx_*.dll by full path (#740), so another copy is never one that
/// "got there first". Only System32's could stand in front of ours.
pub fn not_ngx_runtimes(paths: &J) -> PyResult<Vec<J>> {
    let mut out = Vec::new();
    for p in items_or_empty(paths)? {
        let low = s(&p).replace('/', "\\").to_lowercase();
        let base = low.rsplit('\\').next().unwrap_or("");
        if base.starts_with("nvngx") && !low.contains("\\system32\\") {
            continue;
        }
        out.push(p);
    }
    Ok(out)
}

fn not_ngx_runtimes_s(paths: &[String]) -> Vec<String> {
    not_ngx_runtimes(&jlist(paths)).unwrap_or_default().iter().map(s).collect()
}

/// An add-on in the process and no log anywhere: ReShade did initialise
/// and could not write its files here (#787).
pub fn no_log_written(rep: &mut Report, running: &str, when_: &str, ours: &[String], app: &str) -> bool {
    rep.add(
        WARN,
        &format!("ReShade ran in {running} {when_} - its add-on is in the process - and wrote no log here."),
        &format!(
            "Loaded: {}. ReShade writes ReShade.log beside the {app} as it starts, \
so most likely it cannot write to this folder. Two known \
reasons: the {app} is a Microsoft Store / Xbox app build, \
whose folder is read-only to it; or the folder is one only an \
administrator can write to (Program Files outside a Steam \
library) and the {app} does not run as administrator. \
ReShade then cannot save its settings or shaders either.",
            sorted_names(ours).join("; ")
        ),
    );
    rep.verdict = format!("ReShade ran in {running} and wrote no log here - most likely it cannot write to this folder.");
    rep.never_ran = false;
    true
}

/// A native Vulkan install: nothing beside the exe for the game to load by
/// name, so "try another proxy name" cannot be the answer (#740).
pub fn layer_only(man: &Dict) -> bool {
    is_str(g(man, "proxy"), model::VULKAN_LAYER) && !g(man, "dxvk").truthy()
}

pub fn layer_not_reached(rep: &mut Report, running: &str, ran: &str, app: &str) -> bool {
    rep.add(
        BAD,
        &format!("{running} {ran} and ReShade's Vulkan layer did not come into it."),
        &format!(
            "Windows lists every DLL in a process, and none of this \
install's was in it - not ReShade, not the add-ons - although \
the layer is registered. One at a time: close programs that \
bring a Vulkan layer of their own (RivaTuner / MSI Afterburner, \
OBS, Discord's overlay) and start the {app} again; start its \
executable directly once, not through a launcher; and check it \
is not set to run as administrator (Properties - \
Compatibility). If it still does not come in, say so in an \
issue with this report."
        ),
    );
    rep.verdict = format!("{running} {ran}, and ReShade's Vulkan layer did not reach it - nothing of this install was loaded.");
    rep.never_ran = false;
    true
}

/// One folder, whatever the spelling: a junction or a symlinked library
/// folder is the same place.
pub fn same_dir(a: &str, b: &str) -> bool {
    match (pp::resolve(a), pp::resolve(b)) {
        (Ok(x), Ok(y)) => pp::path_eq(&x, &y),
        _ => pp::normcase(&pp::normpath(a)) == pp::normcase(&pp::normpath(b)),
    }
}

/// The OptiScaler route with no log: ask what the game had loaded (#577).
/// True when it settled the question and wrote a verdict.
pub fn opti_sighting(m: &dyn Machine, install_dir: &str, man: &Dict, rep: &mut Report, logging_on: bool) -> PyResult<bool> {
    let proxy = s_or(g(man, "proxy"));
    if proxy.is_empty() {
        return Ok(false);
    }
    let files = items_or_empty(g(man, "files"))?;
    let want: Vec<String> = files
        .iter()
        .filter_map(|f| match f {
            J::Str(t) if t.to_lowercase().ends_with(".dll") => Some(t.clone()),
            _ => None,
        })
        .collect();
    // The watcher only looks for what the record names.
    if !want.iter().any(|f| pp::basename(f).to_lowercase() == proxy.to_lowercase()) {
        return Ok(false);
    }
    let got = (|| -> PyResult<Option<J>> {
        let want_v = Value::Array(want.iter().map(|x| Value::String(x.clone())).collect());
        let live = m.inspect(install_dir, &want_v, &s_or(g(man, "exe")))?;
        // Only the game's own process answers (gate 2.0.8 pass 3).
        let rec_name = pname(&s_or(g(man, "exe"))).to_lowercase();
        let live: Vec<_> = live.into_iter().filter(|x| x.proc.name.to_lowercase() == rec_name).collect();
        if let Some(sg) = live.first() {
            if !sg.loaded.known() {
                return Ok(None);
            }
            let mut d = Dict::new();
            d.set(J::s("name"), J::Str(sg.proc.name.clone()));
            d.set(J::s("exe"), J::Str(sg.proc.path.clone()));
            d.set(J::s("now"), J::Bool(true));
            d.set(J::s("ours"), J::List(sg.ours.iter().map(|p| J::Str(pp::basename(p))).collect()));
            d.set(J::s("elsewhere"), jlist(&sg.elsewhere));
            Ok(Some(J::Dict(d)))
        } else {
            let rec = dlss5_watch::last_sighting(install_dir, installed_at(install_dir), &m.watch_record())?;
            Ok(Some(dlss5_watch::settle(&rec, &to_serde(g(man, "files")))))
        }
    })();
    let seen = match got {
        Ok(Some(J::Dict(d))) => d,
        _ => return Ok(false),
    };
    if seen.is_empty() || g(&seen, "refused").truthy() {
        return Ok(false);
    }
    // A clock, never "just now": the verdict is shared and read later.
    let t = if g(&seen, "now").truthy() {
        m.now()
    } else {
        crate::ts_of(seen.get_str("at").unwrap_or(&J::Int(dlss5_core::py::int::PyInt::zero())))?
    };
    let when_ = format!("at {}", when(t)?);
    let running = {
        let n = g(&seen, "name");
        if n.truthy() {
            s(n)
        } else {
            "the game".to_string()
        }
    };
    let recorded = pname(&s_or(g(man, "exe")));
    let low = proxy.to_lowercase();
    let ours = items_or_empty(g(&seen, "ours"))?;
    let mut loaded = false;
    for n in &ours {
        let J::Str(n) = n else {
            return Err(PyErr::new("TypeError", "expected str, bytes or os.PathLike object"));
        };
        if pp::basename(n).to_lowercase() == low {
            loaded = true;
            break;
        }
    }
    let exe_seen = s_or(g(&seen, "exe"));
    let ran_in = pp::split(&exe_seen).0;
    let here = !pp::isabs(&ran_in) || same_dir(&ran_in, install_dir);
    // The proxy in the process answers "was it reached" before any guess
    // from names and folders (gate 2.0.8 pass 2).
    if !recorded.is_empty() && running.to_lowercase() != recorded.to_lowercase() && !loaded {
        if here {
            // Another program in the same folder - a launcher still up when
            // the watcher looked. It is not the game.
            return Ok(false);
        }
        let started = if g(&seen, "exe").truthy() { s(g(&seen, "exe")) } else { running.clone() };
        rep.add(
            BAD,
            &format!("The game ran from {running} ({when_}), not {recorded}."),
            &format!(
                "{started} is what started. The install \
went beside {recorded}, and a process only loads what is \
beside the executable it started from. Set 'target exe' to \
{running} in the game's settings and install again."
            ),
        );
        rep.verdict = format!("The game runs from {running}, and the install went beside {recorded} - install again there.");
        rep.never_ran = false;
        return Ok(true);
    }
    // The same exe name in another folder (gate 2.0.8).
    if !here && !loaded {
        rep.add(
            BAD,
            &format!("{running} ran from {ran_in} ({when_}), and this install is in {install_dir}."),
            &format!(
                "A process only loads a proxy from the folder its executable \
started from, so OptiScaler's {proxy} here is never \
reached. Set 'target exe' to {} in the \
game's settings and install again.",
                s(g(&seen, "exe"))
            ),
        );
        rep.verdict = format!(
            "{running} runs from another folder, and the install \
went beside a copy that does not start - install \
again there."
        );
        rep.never_ran = false;
        return Ok(true);
    }
    if loaded {
        if logging_on {
            rep.add(
                WARN,
                &format!("OptiScaler ({proxy}) was loaded in {running} {when_}, and wrote no log."),
                "The proxy and the executable are both right, and \
OptiScaler.ini asks for a log. Close the game and press \
'did it work?' again; if there is still no log, say so \
in an issue with this report.",
            );
            rep.verdict = format!("OptiScaler was loaded into {running} {when_}, and no log was written.");
            rep.never_ran = false;
            return Ok(true);
        }
        return Ok(false); // loaded, log off: the log-off answer is right
    }
    // A launcher recorded as the game starts the real one as another
    // process (#191).
    if launcher_installed(install_dir, &recorded) {
        return Ok(false);
    }
    let mut other: Vec<String> = Vec::new();
    for p in items_or_empty(g(&seen, "elsewhere"))? {
        let J::Str(p) = p else {
            return Err(PyErr::new("TypeError", "expected str, bytes or os.PathLike object"));
        };
        if pp::basename(&p).to_lowercase() == low {
            other.push(p);
        }
    }
    let first = match other.first() {
        Some(o) => format!(
            "It had {proxy} from somewhere else: {o}. A DLL already \
loaded under that name is never loaded a second time. "
        ),
        None => format!(
            "Windows lists every DLL in a process, and {proxy} was not one \
of them. No OptiScaler log was written either. "
        ),
    };
    rep.add(
        BAD,
        &format!("When the tool looked ({when_}), {running} had not loaded this folder's {proxy}."),
        &format!(
            "{first}Set 'loads as' to another name in the game's settings{} and install again.",
            if low == "dxgi.dll" { "" } else { " (dxgi.dll is the first one auto picks)" }
        ),
    );
    rep.verdict = format!("{running} ran, and OptiScaler's {proxy} was not loaded in it - try another 'loads as' name.");
    rep.never_ran = false;
    Ok(true)
}

/// What the game had loaded when it last ran, for the report: which
/// executable ran and whether our files were in it.
pub fn loaded_block(m: &dyn Machine, install_dir: Option<&str>) -> PyResult<String> {
    let Some(install_dir) = install_dir else { return Ok(String::new()) };
    let man = manifest(install_dir);
    let got = (|| -> PyResult<(J, Vec<J>)> {
        let rec = dlss5_watch::last_sighting(install_dir, installed_at(install_dir), &m.watch_record())?;
        let seen = dlss5_watch::settle(&rec, &to_serde(g(&man, "files")));
        let proxy = Value::String(s_or(g(&man, "proxy")));
        let also: Value = if g(&man, "dxvk").truthy() {
            Value::Array(dlss5_dxvk::ALL_FILES.iter().map(|x| Value::String(x.to_string())).collect())
        } else {
            Value::Array(Vec::new())
        };
        let missing = match &seen {
            J::Dict(d) => g(d, "missing").clone(),
            _ => J::Null,
        };
        let mut need = Vec::new();
        for n in items_or_empty(&missing)? {
            if dlss5_watch::essential(&to_serde(&n), &proxy, &also)? {
                need.push(n);
            }
        }
        Ok((seen, need))
    })();
    let Ok((seen, need)) = got else { return Ok(String::new()) };
    let J::Dict(seen) = seen else { return Ok(String::new()) };
    if seen.is_empty() {
        return Ok(String::new());
    }
    let at = seen.get_str("at").cloned().unwrap_or(J::Int(dlss5_core::py::int::PyInt::zero()));
    let w = when(crate::ts_of(&at)?)?;
    let name = g(&seen, "name");
    let mut out = vec![
        format!("\n**What ran, and what it loaded** (seen at {w})"),
        format!("- process: {}", if name.truthy() { s(name) } else { "?".into() }),
    ];
    // Where it ran from, relative to the install folder (no user paths in a
    // report): the replay needs it for "ran from another folder" (gate 2.0.8).
    let ran = s_or(g(&seen, "exe"));
    if !ran.is_empty() {
        // Only inside the game's own tree: a path that climbs to the drive or
        // the user profile would carry a user name into a public issue.
        let r = (|| -> PyResult<String> {
            let rel = pp::relpath(&ran, install_dir)?;
            let base = pp::commonpath(&[pp::abspath(&ran), pp::abspath(install_dir)])?;
            let deep = pp::parts(&pp::pathlib_str(&base)).len() >= 3; // e.g. C:\ Games Foo
            let inside = rel.split('\\').next().unwrap_or("") != "..";
            Ok(format!("- ran from: {}", if inside || deep { rel } else { "outside the game folder".into() }))
        })();
        out.push(r.unwrap_or_else(|_| "- ran from: outside the game folder".into())); // another drive
    }
    let refused = g(&seen, "refused");
    if refused.truthy() {
        out.push(format!("- DLL list: refused - {}", s(refused)));
    } else {
        let modules = seen.get_str("modules").cloned().unwrap_or(J::Int(dlss5_core::py::int::PyInt::zero()));
        out.push(format!("- DLLs in the process: {}", s(&modules)));
        if let J::List(gl) = g(&seen, "graphics") {
            let gs: Vec<&str> = gl.iter().filter_map(J::as_str).collect();
            let j = gs.join(", ");
            out.push(format!("- graphics DLLs in the process: {}", if j.is_empty() { "none" } else { &j }));
        }
        let ours = join_j(", ", &items_or_empty(g(&seen, "ours"))?)?;
        out.push(format!("- ours, loaded: {}", if ours.is_empty() { "none" } else { &ours }));
        let ew = g(&seen, "elsewhere");
        if ew.truthy() {
            out.push(format!("- same name, loaded from elsewhere: {}", join_j(", ", &dlss5_core::py::json::iter_j(ew)?)?));
        }
        if !need.is_empty() {
            out.push(format!("- ours, not loaded: {}", join_j(", ", &need)?));
        }
        let rest: Vec<J> = items_or_empty(g(&seen, "missing"))?
            .into_iter()
            .filter(|n| !need.iter().any(|x| dlss5_core::py::json::py_eq(x, n)))
            .collect();
        if !rest.is_empty() {
            // Printed apart, because both #225 and #238 read the one list as
            // the fault (gate 1.9.1).
            out.push(format!(
                "{}{}",
                if g(&man, "files").truthy() {
                    "- also written, loaded only if the game asks: "
                } else {
                    "- not loaded: "
                },
                join_j(", ", &rest)?
            ));
        }
    }
    Ok(out.join("\n") + "\n")
}

/// The same answers, from what the watcher saw while the game was up:
/// dated, and said as the past tense it is.
pub fn remembered_evidence(m: &dyn Machine, install_dir: &str, man: &Dict, rep: &mut Report, seen: J) -> PyResult<bool> {
    let seen = dlss5_watch::settle(&seen, &to_serde(g(man, "files")));
    let J::Dict(mut seen) = seen else { return Ok(false) };
    if seen.is_empty() {
        return Ok(false);
    }
    let at = seen.get_str("at").cloned().unwrap_or(J::Int(dlss5_core::py::int::PyInt::zero()));
    let when_ = when(crate::ts_of(&at)?)?;
    let running = {
        let n = g(&seen, "name");
        if n.truthy() {
            s(n)
        } else {
            "the game".to_string()
        }
    };
    let app = app_of(man);
    let recorded = pname(&s_or(g(man, "exe")));

    let refused = g(&seen, "refused").clone();
    if refused.truthy() {
        rep.add(
            WARN,
            &format!("{running} ran at {when_}, and would not say what it had loaded."),
            &format!(
                "{}. So the {app} HAS been \
started since the install - what could not be read is \
whether the files here were in it. Anti-cheat and ReShade \
add-ons do not coexist; if this game has anti-cheat, that \
is the answer.",
                dlss5_core::py::text::capitalize(&s(&refused))
            ),
        );
        rep.verdict = format!(
            "{running} ran at {when_} and wrote no log - it is a \
protected process, so nothing of ours could be read \
in it."
        );
        rep.never_ran = false;
        return Ok(true);
    }
    if !recorded.is_empty() && running.to_lowercase() != recorded.to_lowercase() {
        let started = if g(&seen, "exe").truthy() { s(g(&seen, "exe")) } else { running.clone() };
        rep.add(
            BAD,
            &format!("At {when_} the {app} ran from {running}, not {recorded}."),
            &format!(
                "{started} is what started. The install \
went beside {recorded}, and a process only loads what is \
beside the executable it started from. Point the tool at \
{running} and install again."
            ),
        );
        rep.verdict = format!("The {app} runs from {running}, and the install went beside {recorded} - install again there.");
        rep.never_ran = false;
        return Ok(true);
    }
    if g(&seen, "elsewhere").truthy() {
        let kept = not_ngx_runtimes(g(&seen, "elsewhere"))?;
        seen.set(J::s("elsewhere"), J::List(kept));
    }
    if g(&seen, "elsewhere").truthy() {
        let ew = dlss5_core::py::json::iter_j(g(&seen, "elsewhere"))?;
        let names = sorted_names_j(&ew)?.join(", ");
        let first3: Vec<J> = ew.iter().take(3).cloned().collect();
        rep.add(
            BAD,
            &format!("At {when_} the {app} had {names} loaded from somewhere else, not from this folder."),
            &format!(
                "It had: {}. A DLL already loaded under that name is never loaded a \
second time, so the one written here is ignored. Remove \
the other one, or install under a different name in the \
'reshade loads as' dropdown.",
                join_j("; ", &first3)?
            ),
        );
        rep.verdict = format!("The {app} loads {names} from another folder - ours is never reached.");
        rep.never_ran = false;
        return Ok(true);
    }
    let ours = g(&seen, "ours").clone();
    if ours.truthy() && through_layer(man) && !addon_in(&ours)? {
        let ol = dlss5_core::py::json::iter_j(&ours)?;
        if layer_clash(m, man).is_some() {
            rep.add(BAD, CLASH_TITLE, &format!("Loaded then: {}{CLASH_REST}", join_j(", ", &ol)?));
            rep.verdict = CLASH_VERDICT.into();
            rep.never_ran = false;
            return Ok(true);
        }
        let missing = items_or_empty(g(&seen, "missing"))?;
        let detail = layer_detail(&strs_or_type(&ol)?, &strs_or_type(&missing)?, man, "then")?;
        rep.add(WARN, &format!("At {when_} our files WERE loaded in {running}, and ReShade's Vulkan layer wrote no log."), &detail);
        rep.verdict = format!(
            "Loaded into {running} at {when_}, and no log was \
written - ReShade's Vulkan layer is not reaching the \
game."
        );
        rep.never_ran = false;
        return Ok(true);
    }
    if ours.truthy() && addon_in(&ours)? && !pp_exists(&join(install_dir, model::RESHADE_LOG)) {
        let ol = strs_or_type(&dlss5_core::py::json::iter_j(&ours)?)?;
        return Ok(no_log_written(rep, &running, &format!("at {when_}"), &ol, app));
    }
    if ours.truthy() {
        let ol = dlss5_core::py::json::iter_j(&ours)?;
        rep.add(
            WARN,
            &format!("At {when_} our files WERE loaded in {running}, and nothing wrote a log."),
            &format!(
                "Loaded then: {}. So the proxy and the executable are both right and what \
failed is further in - ReShade writes its log the moment \
it initialises. Say so in an issue with this report.",
                join_j(", ", &ol)?
            ),
        );
        rep.verdict = format!(
            "Loaded into {running} at {when_}, and no log was \
written - the proxy is reached and ReShade is not \
initialising."
        );
        rep.never_ran = false;
        return Ok(true);
    }
    let graphics = if is_str(g(man, "kind"), "video") { None } else { Some(g(&seen, "graphics").clone()) };
    if wrong_api_verdict(install_dir, man, rep, &running, app, graphics.as_ref(), &when_) {
        return Ok(true);
    }
    if layer_only(man) {
        return Ok(layer_not_reached(rep, &running, &format!("ran at {when_}"), app));
    }
    let modules = g(&seen, "modules").clone();
    let gr = g(&seen, "graphics").clone();
    if starter_verdict(install_dir, man, rep, &running, &format!("at {when_}"), &modules, &gr) {
        return Ok(true);
    }
    if !is_str(g(man, "kind"), "video") && not_drawing_yet(man, rep, &running, &format!("at {when_}"), &modules, &gr) {
        return Ok(true);
    }
    rep.add(
        BAD,
        &format!("{running} ran at {when_} with none of this folder's files loaded."),
        &format!(
            "Windows lists every DLL in a process and not one of this \
install's was in it, so the {app} HAS been started - it does \
not load this folder's {} at \
all. Try another name in the 'reshade loads as' dropdown in \
the game's settings.",
            proxy_or(man)
        ),
    );
    rep.verdict = format!("{running} ran at {when_} and loaded nothing from this folder - try another proxy name.");
    rep.never_ran = false;
    Ok(true)
}

// A process that draws holds a hundred modules and at least one graphics
// runtime. Fewer than this, and none: a starter that hands over to another
// executable (#850 #874: 19 and 28 modules).
const STARTER_MODULES: i64 = 45;

/// isinstance(modules, int): the int, bool included
/// FIXED (diagnose-modules): a true/false "modules" is no module count;
/// core/'s isinstance(True, int) let it through and printed "had True
/// modules".
fn int_of_modules(v: &J) -> Option<dlss5_core::py::int::PyInt> {
    match v {
        J::Int(i) => Some(i.clone()),
        _ => None,
    }
}

/// Say the executable the install went beside is a starter, when the
/// process read says so. LIMITS: ONE reading of the module list.
pub fn starter_verdict(install_dir: &str, man: &Dict, rep: &mut Report, running: &str, when_: &str, modules: &J, graphics: &J) -> bool {
    let J::List(gl) = graphics else { return false };
    if !gl.is_empty() {
        return false;
    }
    let Some(n) = int_of_modules(modules) else { return false };
    if !(n.cmp_i64(0).is_gt() && n.cmp_i64(STARTER_MODULES).is_lt()) {
        return false;
    }
    let _ = man;
    let dir = Path::new(install_dir);
    let better: Vec<std::path::PathBuf> = dlss5_core::pe::find_game_exes(dir)
        .into_iter()
        .filter(|p| {
            dlss5_core::py::lname(p) != running.to_lowercase()
                && dlss5_core::pe::looks_like_game(p)
                && !dlss5_core::pe::launcher_like(p)
                && !pp::path_eq(&p.parent().map(|x| x.to_string_lossy().into_owned()).unwrap_or_default(), install_dir)
        })
        .collect();
    let ms = s(modules);
    let pick = better.first().map(|b| {
        (dlss5_core::py::name(b), b.parent().map(dlss5_core::py::name).unwrap_or_default())
    });
    rep.add(
        BAD,
        &format!(
            "{running} had {ms} modules and no graphics DLL loaded {when_} - that is what a starter looks like, not the executable that draws."
        ),
        &format!(
            "Windows lists every DLL in a process: a game that is drawing has \
a graphics DLL (d3d9, d3d11, d3d12, opengl32, vulkan-1) in it \
and well over a hundred modules, and {running} had neither. A \
starter runs another program and hands over, and a process only loads what is beside \
the executable it started from, so nothing put beside \
{running} is ever reached - whatever name is chosen in 'reshade \
loads as'. {}If the game was still at a launcher window, start it again \
and press 'did it work?' once it is drawing.",
            match &pick {
                Some((n, p)) => format!(
                    "{n} in {p} looks like the \
one that draws: pick it in the game's details and install \
again. "
                ),
                None => "Pick the executable the game itself runs from - on Unreal \
games the one ending in -Win64-Shipping.exe under \
Binaries\\Win64, elsewhere usually under a Binaries or Bin \
folder - in the game's details and install again. "
                    .into(),
            }
        ),
    );
    rep.verdict = format!(
        "{running} looked like a starter (no graphics DLL loaded) - {}",
        match &pick {
            Some((n, _)) => format!("install beside {n} instead."),
            None => "install beside the executable that draws.".into(),
        }
    );
    rep.never_ran = false;
    true
}

/// A big process with no graphics DLL in it had not opened its graphics
/// runtime yet (#975). LIMITS: runs after starter_verdict.
pub fn not_drawing_yet(man: &Dict, rep: &mut Report, running: &str, when_: &str, modules: &J, graphics: &J) -> bool {
    let J::List(gl) = graphics else { return false };
    if !gl.is_empty() {
        return false;
    }
    let Some(n) = int_of_modules(modules) else { return false };
    if n.cmp_i64(STARTER_MODULES).is_lt() {
        return false;
    }
    let p = g(man, "proxy");
    let proxy = if p.truthy() { s(p) } else { "dxgi.dll".into() };
    rep.add(
        WARN,
        &format!("{running} had {} modules and no graphics DLL {when_} - it had not started drawing.", s(modules)),
        &format!(
            "A proxy such as {proxy} is only loaded when the game opens its \
graphics runtime, and it had not opened one - not ours, not \
Windows' own. So that reading cannot say whether the name is \
right. Start the game, get past any launcher or login into the \
game itself, and press 'did it work?' while it is drawing."
        ),
    );
    rep.verdict = format!("{running} was read before it loaded any graphics DLL - press 'did it work?' again while the game is drawing.");
    rep.never_ran = false;
    true
}

// Proxy names a game only loads if it draws through DXGI (D3D10/11/12).
const DXGI_FAMILY: &[&str] = &["dxgi.dll", "d3d11.dll", "d3d12.dll", "d3d10.dll"];

/// (api, why) when the engine beside the exe draws with something a
/// DXGI-family proxy never sees (#403).
pub fn engine_says_not_dxgi(install_dir: &str, man: &Dict) -> Option<(String, String)> {
    let proxy = s_or(g(man, "proxy")).to_lowercase();
    let exe = s_or(g(man, "exe"));
    if !DXGI_FAMILY.contains(&proxy.as_str()) || exe.is_empty() {
        return None;
    }
    let hit = dlss5_core::pe::engine_default(Path::new(&join(install_dir, &exe)), None)?;
    if ["DX10", "DX11", "DX12"].contains(&hit.0.as_str()) {
        return None;
    }
    Some(hit)
}

// The values of the tool's 'graphics api' setting, by the runtime a process
// holds instead of DXGI. DirectDraw is not one of them.
const PROCESS_API: &[(&str, &str)] =
    &[("d3d9.dll", "DirectX 9"), ("d3d8.dll", "DirectX 8"), ("opengl32.dll", "OpenGL"), ("vulkan-1.dll", "Vulkan")];
const DDRAW: &str = "ddraw.dll";

/// The renderers the PROCESS held, when it held no DXGI at all (#682).
/// LIMITS: ONE reading of the module list.
pub fn process_says_not_dxgi(man: &Dict, graphics: Option<&J>) -> Option<Vec<String>> {
    let J::List(gl) = graphics? else { return None };
    if !DXGI_FAMILY.contains(&s_or(g(man, "proxy")).to_lowercase().as_str()) {
        return None;
    }
    let have: Vec<String> = gl.iter().filter_map(J::as_str).map(str::to_lowercase).collect();
    if have.iter().any(|x| DXGI_FAMILY.contains(&x.as_str())) {
        return None;
    }
    let drew: Vec<String> = have
        .iter()
        .filter_map(|x| PROCESS_API.iter().find(|(k, _)| k == x).map(|(_, a)| a.to_string()))
        .collect();
    if drew.is_empty() && have.iter().any(|x| x == DDRAW) {
        return Some(vec!["DirectDraw".into()]);
    }
    (!drew.is_empty()).then_some(drew)
}

/// Say the install was made for the wrong renderer, when it was. `when_`
/// is the clock of a remembered sighting; empty for a running process.
pub fn wrong_api_verdict(install_dir: &str, man: &Dict, rep: &mut Report, running: &str, app: &str, graphics: Option<&J>, when_: &str) -> bool {
    if let Some(drew) = process_says_not_dxgi(man, graphics) {
        let named = drew.join(" and ");
        let looked = if when_.is_empty() { "when the tool looked".to_string() } else { format!("at {when_}") };
        let head = format!(
            "{running} had {named} loaded and none of DirectX \
10/11/12's DLLs {looked} - this install went in for a \
DirectX 10/11/12 game."
        );
        let why = format!(
            "Windows lists every DLL in a process, and {running} held \
none of dxgi.dll, d3d10.dll, d3d11.dll or d3d12.dll, from \
any folder. A game that draws with DirectX 10/11/12 has \
dxgi.dll loaded once it shows a picture, so if the {app} \
was already in its menu or in play, the \
{} written here is never loaded, whichever \
DirectX 10/11/12 name is chosen in 'reshade loads as'. If \
it was still at a launcher or a settings window of its \
own, start it again and press 'did it work?' once it is \
drawing. ",
            s(g(man, "proxy"))
        );
        if drew == ["DirectDraw"] {
            rep.add(
                BAD,
                &head,
                &format!(
                    "{why}No route reaches DirectDraw. If the \
{app} offers a DirectX 9 or OpenGL renderer in its \
own settings, switch to it, then set 'graphics api' \
here to the same and install again."
                ),
            );
            rep.verdict = format!(
                "{running} had only DirectDraw loaded when the \
tool looked, which no route reaches - start it \
and check again once it is drawing."
            );
        } else if drew.len() == 1 {
            rep.add(
                BAD,
                &head,
                &format!("{why}Otherwise set 'graphics api' to {named} in the {app}'s settings here and install again."),
            );
            rep.verdict = format!(
                "{running} had {named} loaded and no DirectX \
10/11/12 when the tool looked - if it was already \
drawing, set 'graphics api' to {named} and \
install again."
            );
        } else {
            rep.add(
                BAD,
                &head,
                &format!(
                    "{why}Otherwise set 'graphics api' in the \
{app}'s settings here to {} and install again; \
if 'did it work?' still finds no log, try \
{}.",
                    drew[0],
                    drew[1..].join(", then ")
                ),
            );
            rep.verdict = format!(
                "{running} had {named} loaded and no DirectX \
10/11/12 when the tool looked - if it was already \
drawing, set 'graphics api' to one of them and \
install again."
            );
        }
        rep.never_ran = false;
        return true;
    }
    let Some((api, why)) = engine_says_not_dxgi(install_dir, man) else { return false };
    let known = api != "Unknown";
    rep.add(
        BAD,
        &format!(
            "This install went in for a DXGI game, and {running} draws with {}.",
            if known { api.as_str() } else { "a renderer nothing here reaches" }
        ),
        &format!(
            "The engine beside the exe says so: {why}. A \
{} proxy is only ever loaded by a Direct3D \
10/11/12 game, so no name in 'reshade loads as' would have \
worked. {}",
            s(g(man, "proxy")),
            if known {
                "The scan reads this engine: run 'full rescan' in the scan \
menu so the game is read again, then install again - it is \
set up for that renderer."
            } else {
                "No route reaches this renderer. If the game's ini offers an \
OpenGL or Direct3D 9 RenderDevice, switch to it and run \
'full rescan' in the scan menu."
            }
        ),
    );
    rep.verdict = if known {
        format!("{running} ran and draws with {api}, not DXGI - 'full rescan', then install again.")
    } else {
        format!("{running} ran on a renderer this tool cannot reach - see below.")
    };
    rep.never_ran = false;
    true
}

/// Did this install go in front of a launcher rather than the game (#191)?
pub fn launcher_installed(_install_dir: &str, exe: &str) -> bool {
    if exe.is_empty() {
        return false;
    }
    dlss5_core::pe::launcher_like(&dlss5_core::py::norm(exe))
}

/// Which route installed here, read off the folder - only for a folder
/// whose record is gone. Ordered by how exclusive the marker is.
pub fn route_from_files(install_dir: &str) -> String {
    use dlss5_installer as i;
    let there = |names: &[&str]| names.iter().any(|n| is_file(&join(install_dir, n)));
    if there(&["OptiScaler.ini", "OptiScaler.log"]) {
        return "optiscaler".into();
    }
    let trex_bridge = dlss5_core::py::scandir::scandir(Path::new(install_dir))
        .map(|es| {
            es.iter().any(|e| {
                let n = e.name_str();
                pp::glob_match(&n.to_lowercase(), "*.trex")
                    && std::fs::metadata(join(&join(install_dir, &n), "NvRemixBridge.exe")).is_ok()
            })
        })
        .unwrap_or(false);
    if trex_bridge || crate::is_dir(&join(install_dir, ".trex")) {
        return "remix".into();
    }
    if there(&[i::BRIDGE_ADDON]) {
        return "bridge".into();
    }
    // Before the feeder and standalone: nvngx.dll.addon64 is only ever the
    // upstream add-on.
    if there(&[i::UPSTREAM_ADDON]) {
        return "upstream".into();
    }
    if there(&[i::FEEDER_ADDON64, i::FEEDER_ADDON32, i::FEEDER_HELPER64, "dlss5-feed.log"]) {
        return "feeder".into();
    }
    if there(&[i::STANDALONE_ADDON, i::STANDALONE_BRIDGE]) {
        return "standalone".into();
    }
    if there(&["gitc-uplift.addon64", "gitc-uplift.addon32"]) {
        return "uplift".into();
    }
    if there(&["dlssnr_amd.addon64", "dlssnr_amd.addon32", "dlssnr-amd.ini"]) {
        return "amd".into();
    }
    // Last: the feeder and the bridge put renodx-dlss5.addon64 down too.
    if there(&[i::RENODX_SF]) {
        return "renodx".into();
    }
    if there(&[i::RENODX]) {
        return "native".into();
    }
    String::new()
}

/// The first file in the folder that only this tool would have put there.
pub fn anything_of_ours(install_dir: &str) -> String {
    for n in model::OUR_MARKS {
        if is_file(&join(install_dir, n)) {
            return n.to_string();
        }
    }
    // The amd route's files - unless DLSSNR-AMD's own installer put them
    // there (its record, dlssnr-amd-install.txt, beside them).
    if !is_file(&join(install_dir, "dlssnr-amd-install.txt")) {
        for n in ["dlssnr_amd.addon64", "dlssnr_amd.addon32", "dlssnr-amd.ini"] {
            if is_file(&join(install_dir, n)) {
                return n.to_string();
            }
        }
    }
    // Nothing this tool writes on the Remix route sits beside the executable:
    // the runtime files go inside .trex. A Remix mod ships a runtime, not a
    // neural one: nvngx_dlssnr.dll inside .trex is what an install of ours
    // puts there.
    if let Some(trex) = dlss5_remix::find_runtime(Path::new(install_dir)) {
        if dlss5_core::py::os::is_file(&trex.join(dlss5_remix::DLSSNR)) {
            return format!("{}/{}", dlss5_core::py::name(&trex), dlss5_remix::DLSSNR);
        }
    }
    String::new()
}

/// The exception line of a traceback: the last unindented line.
pub fn exc_line(text: &str) -> String {
    let t = dlss5_core::py::strip(text);
    for ln in dlss5_core::py::splitlines(t).into_iter().rev() {
        let ln = dlss5_core::py::strip(ln);
        if !ln.is_empty()
            && !["File ", "Traceback", "During handling", "The above exception"].iter().any(|p| ln.starts_with(p))
        {
            return ln.to_string();
        }
    }
    String::new()
}

pat!(FRAME, r#"(?:[\\/](\w+)[\\/])?(\w+)\.py", line \d+, in "#);

/// (why, the exception line) from the traceback the install left behind;
/// ("", "") when the last error did not come out of the install path. The
/// frames, not the text (#197, #148).
pub fn install_crash(last_error: &str) -> (String, String) {
    let frames: Vec<String> = FRAME
        .finditer(last_error)
        .iter()
        .filter(|m| {
            let d = m.group(last_error, 1).unwrap_or("").to_lowercase();
            d != "ui" && d != "gui"
        })
        .map(|m| m.group(last_error, 2).unwrap_or("").to_string())
        .collect();
    let mods = model::install_modules();
    if !frames.iter().any(|f| mods.contains(&f.as_str())) {
        return (String::new(), String::new());
    }
    let line = exc_line(last_error);
    let low = line.to_lowercase();
    for (key, why) in model::CRASH_CAUSES {
        if low.contains(key) {
            return (why.to_string(), cut(&line, 200).to_string());
        }
    }
    ("it stopped with an error".into(), cut(&line, 200).to_string())
}

/// Say that the install crashed, when that is what emptied this folder.
pub fn crash_verdict(rep: &mut Report, last_error: &str) -> bool {
    let (why, line) = install_crash(last_error);
    if why.is_empty() {
        return false;
    }
    let (kind, what, todo) = net_cause(last_error);
    // Not "before it wrote anything": since 2.0.6 a failed fresh install is
    // also taken back out (installer._roll_back).
    rep.add(
        BAD,
        "The install stopped with an error, and nothing of it is in this folder.",
        &format!(
            "Nothing is installed here: {}. It said: \
{line} - so there is nothing here for the game to load, and \
nothing to clean up. {}",
            if what.is_empty() { &why } else { &what },
            if todo.is_empty() { "Install again." } else { &todo }
        ),
    );
    rep.verdict = net_verdict(&kind).unwrap_or("The install crashed before it finished - install again.").into();
    rep.ran = false;
    true
}

// By net.net_kind(); each starts with the stage-1 fragment "The install
// stopped", and none is "install again" alone (#434, #438).
pub const NET_VERDICTS: &[(&str, &str)] = &[
    (
        "blocked",
        "The install stopped: Windows blocked the download - allow this tool through the firewall, then install again.",
    ),
    (
        "cut",
        "The install stopped: the download kept being cut off - try another network or turn off the VPN/proxy, then install again.",
    ),
    (
        "dns",
        "The install stopped: this PC could not look up the download server - check the connection, then install again.",
    ),
    ("refused", "The install stopped: the download server could not be reached - try another network, then install again."),
    ("timeout", "The install stopped: the download server did not answer in time - try again later or from another network."),
];

pub fn net_verdict(kind: &str) -> Option<&'static str> {
    NET_VERDICTS.iter().find(|(k, _)| *k == kind).map(|(_, v)| *v)
}

pat!(UNREACHABLE, r"Unreachable: ([\w.-]+):");

/// (net kind, what happened, what to do) for an install traceback that
/// ends in a connection fault with a name, else ("", "", "").
pub fn net_cause(last_error: &str) -> (String, String, String) {
    let line = if !install_crash(last_error).0.is_empty() { exc_line(last_error) } else { String::new() };
    let kind = if line.is_empty() { "" } else { dlss5_net::net::net_kind(dlss5_net::net::Failure::Text(&line)) };
    if kind.is_empty() {
        return (String::new(), String::new(), String::new());
    }
    let host = UNREACHABLE.search(&line).map(|m| m.group(&line, 1).unwrap_or("").to_string()).unwrap_or_default();
    let (a, b) = dlss5_net::net::net_explain(kind, &host);
    (kind.to_string(), a, b)
}

/// An unfinished install whose own traceback names the connection fault:
/// "install again" cannot help a socket Windows refuses (#434).
pub fn net_stop(rep: &mut Report, last_error: &str) -> bool {
    let (kind, what, todo) = net_cause(last_error);
    if !kind.is_empty() {
        let mut c = what.chars();
        let cap = match c.next() {
            Some(f) => f.to_uppercase().collect::<String>() + c.as_str(),
            None => String::new(),
        };
        rep.add(BAD, "The install did not finish: the download could not get through.", &format!("{cap}. {todo}"));
        rep.verdict = net_verdict(&kind).unwrap_or("").into();
    }
    !kind.is_empty()
}

/// _manifest(install_dir).get("path") or "" - the value as recorded,
/// whatever its type.
pub fn route(install_dir: &str) -> J {
    let man = manifest(install_dir);
    let v = g(&man, "path");
    if v.truthy() {
        v.clone()
    } else {
        J::s("")
    }
}

/// Is this log from the current install rather than an earlier one?
pub fn fresh(path: &str, since: f64) -> bool {
    is_file(path) && crate::mtime(path).is_some_and(|t| t >= since - 60.0)
}

/// The add-on files the install recorded - the ones antivirus goes for.
pub fn addons(man: &Dict) -> PyResult<Vec<String>> {
    Ok(items_or_empty(g(man, "files"))?
        .into_iter()
        .filter_map(|f| match f {
            J::Str(t) => {
                let l = t.to_lowercase();
                (l.ends_with(".addon64") || l.ends_with(".addon32")).then_some(t)
            }
            _ => None,
        })
        .collect())
}

pub fn missing_addons(install_dir: &str, man: &Dict) -> PyResult<Vec<String>> {
    Ok(addons(man)?.into_iter().filter(|f| !is_file(&join(install_dir, f))).collect())
}

/// (recorded, gone) for the standalone route's two shaders: recorded-and-
/// gone, never "not on disk".
pub fn feed_shaders(install_dir: Option<&str>, man: Option<&Dict>) -> PyResult<(Vec<String>, Vec<String>)> {
    let (Some(install_dir), Some(man)) = (install_dir, man) else { return Ok((vec![], vec![])) };
    if man.is_empty() {
        return Ok((vec![], vec![]));
    }
    let want = [dlss5_installer::STANDALONE_FX.to_lowercase(), dlss5_installer::VORT_FX.to_lowercase()];
    let (mut recorded, mut gone) = (Vec::new(), Vec::new());
    for f in items_or_empty(g(man, "files"))? {
        let J::Str(f) = f else { continue };
        let norm = f.replace('\\', "/");
        let base = norm.rsplit('/').next().unwrap_or("").to_string();
        if !want.contains(&base.to_lowercase()) {
            continue;
        }
        recorded.push(base.clone());
        if !is_file(&join(install_dir, &f)) {
            gone.push(base);
        }
    }
    Ok((recorded, gone))
}

/// The feeder's shaders (DLSS5_Feed.fx and the provider's) that the install
/// wrote down and that are gone now (#1086).
pub fn feeder_shaders_gone(install_dir: Option<&str>, man: Option<&Dict>) -> PyResult<Vec<String>> {
    let (Some(install_dir), Some(man)) = (install_dir, man) else { return Ok(vec![]) };
    if man.is_empty() {
        return Ok(vec![]);
    }
    let mut want = vec!["dlss5_feed.fx".to_string()];
    let pv = g(man, "provider");
    if !matches!(pv, J::List(_) | J::Dict(_) | J::Bool(_)) {
        if let Some((_, p)) = model::PROVIDER_FX
            .iter()
            .find(|(k, _)| dlss5_core::py::json::py_eq(pv, &J::Int(dlss5_core::py::int::PyInt::from_i64(*k))))
        {
            want.push(p.to_lowercase());
        }
    }
    let mut gone: Vec<String> = Vec::new();
    for f in items_or_empty(g(man, "files"))? {
        let J::Str(f) = f else { continue };
        let norm = f.replace('\\', "/");
        let base = norm.rsplit('/').next().unwrap_or("").to_string();
        if want.contains(&base.to_lowercase()) && !is_file(&join(install_dir, &f)) && !gone.contains(&base) {
            gone.push(base);
        }
    }
    Ok(gone)
}

/// Note when another build of this tool set the folder up (#215) - a
/// finding, never a verdict.
pub fn stale_install(rep: &mut Report, man: &Dict) {
    let was = s_or(g(man, "tool"));
    let v = dlss5_update::VERSION;
    if was.is_empty() || was == v {
        return;
    }
    let pa = dlss5_update::parse(&Value::String(was.clone())).unwrap_or_default();
    let pb = dlss5_update::parse(&Value::String(v.into())).unwrap_or_default();
    if pa > pb {
        // A rollback, or a shared machine.
        rep.add(
            INFO,
            &format!("This folder was set up by version {was}, which is newer than the {v} running now."),
            "What is read below was written by that build.",
        );
        return;
    }
    rep.add(
        INFO,
        &format!("This folder was set up by version {was}; you are running {v}."),
        "Install again so it gets this build's files and fixes - \
your settings and backups are kept. Everything below is read \
from what that older install wrote.",
    );
}

/// Say what the DLSS 5 add-on's own switch is set to: "on", "off",
/// "default" or "". The caller writes the verdict.
pub fn addon_switch(install_dir: &str, rep: &mut Report) -> String {
    use dlss5_reshade_ini as ini;
    let Some(state) = ini::addon_state(Path::new(install_dir)) else { return String::new() };
    let Some(switch) = state.switch.clone() else {
        if state.overlay_seen {
            rep.add(
                INFO,
                "The add-on has written no settings of its own yet.",
                &format!(
                    "ReShade.ini has no [{}] section, so \
nobody has switched the neural pass either way in this \
game - the overlay's DLSS 5 tab says where it stands.",
                    ini::ADDON_SECTION
                ),
            );
            return "default".into();
        }
        return String::new();
    };
    let value = dlss5_core::py::strip(&switch).to_lowercase();
    if value.is_empty() {
        return String::new(); // the key is there with nothing in it
    }
    let on = !["0", "false", "off", "no"].contains(&value.as_str());
    if on {
        rep.add(
            OK,
            "The add-on's own switch is on.",
            &format!(
                "ReShade.ini beside the game has \
[{}] {}={switch}, so \
this is not a case of it never having been turned on.",
                ini::ADDON_SECTION,
                ini::ADDON_SWITCH
            ),
        );
        return "on".into();
    }
    rep.add(
        BAD,
        "The neural pass is switched OFF in the add-on itself.",
        &format!(
            "ReShade.ini beside the game has \
[{}] {}={switch}. Open the \
ReShade overlay in the game and tick it back on in the DLSS 5 \
tab. Installing again will not do it for you: a switch you \
turned off is left alone, because turning it back on behind \
you would be worse.",
            ini::ADDON_SECTION,
            ini::ADDON_SWITCH
        ),
    );
    "off".into()
}

/// Recorded files that the install wrote and are no longer there.
pub fn missing_core(install_dir: &str, man: &Dict) -> PyResult<Vec<String>> {
    let mut out = Vec::new();
    for f in items_or_empty(g(man, "files"))? {
        let J::Str(f) = f else { continue };
        let norm = f.replace('\\', "/");
        let base = norm.rsplit('/').next().unwrap_or("").to_lowercase();
        if !(base.ends_with(".addon64") || base.ends_with(".addon32") || base.ends_with(".fx") || model::CORE_NAMES.contains(&base.as_str())) {
            continue;
        }
        if !is_file(&join(install_dir, &f)) {
            out.push(f);
        }
    }
    Ok(out)
}

/// OptiScaler writes next to itself by default, or under Logs/.
pub fn opti_log(install_dir: &str) -> Option<String> {
    let mut cands = vec![join(install_dir, model::OPTI_LOG)];
    let logs = join(install_dir, "Logs");
    if let Ok(es) = dlss5_core::py::scandir::scandir(Path::new(&logs)) {
        let mut found: Vec<(String, f64)> = Vec::new();
        let mut ok = true;
        for e in es {
            let n = e.name_str();
            if !pp::glob_match(&n.to_lowercase(), "*.log") {
                continue;
            }
            let p = join(&logs, &n);
            match crate::mtime(&p) {
                Some(t) => found.push((p, t)),
                None => {
                    ok = false;
                    break;
                }
            }
        }
        if ok {
            // sorted(..., reverse=True) is stable
            found.sort_by(|a, b| b.1.partial_cmp(&a.1).unwrap_or(std::cmp::Ordering::Equal));
            cands.extend(found.into_iter().map(|x| x.0));
        }
    }
    cands.into_iter().find(|c| is_file(c))
}

/// (title, detail, verdict) when the Vulkan layer cannot reach this game.
pub fn layer_gone(m: &dyn Machine, man: &Dict) -> PyResult<Option<(String, String, String)>> {
    let (any_layer, mine) = m.layer_state(&J::Dict(man.clone()))?;
    let bits = if dlss5_core::py::json::py_eq(g(man, "bitness"), &J::Int(dlss5_core::py::int::PyInt::from_i64(32))) {
        32
    } else {
        64
    };
    if mine {
        return Ok(None);
    }
    if any_layer {
        return Ok(Some((
            format!("A ReShade Vulkan layer is registered, but not the {bits}-bit one this game needs."),
            format!(
                "A {bits}-bit game can only load the {bits}-bit ReShade \
layer. Install again with this tool - it registers the \
missing one beside the other."
            ),
            format!("The {bits}-bit ReShade Vulkan layer is not registered - install again."),
        )));
    }
    Ok(Some((
        "ReShade's Vulkan layer is not registered any more.".into(),
        "This game reaches ReShade as a Vulkan layer - a registry entry, \
not a file in the folder. Something removed or disabled it: \
ReShade's own installer with Vulkan unticked, a cleanup tool, or \
another user account. Install again with this tool."
            .into(),
        "ReShade's Vulkan layer is not registered - install again.".into(),
    )))
}

/// DXVK files the install recorded that are no longer in the folder.
pub fn dxvk_gone(install_dir: &str, man: &Dict) -> PyResult<Vec<String>> {
    Ok(dxvk_files(man)?.into_iter().filter(|n| !is_file(&join(install_dir, n))).collect())
}

/// What this game's per-user folder is plausibly called.
pub fn user_data_names(install_dir: &str, exe: &str) -> Vec<String> {
    let mut names: Vec<String> = Vec::new();
    let mut stem = pp::stem_of(&pname(exe));
    if exe.is_empty() {
        stem = String::new();
    }
    for c in ["-Win64-Shipping", "-WinGDK-Shipping", "-Win32-Shipping", "-Shipping"] {
        if stem.to_lowercase().ends_with(&c.to_lowercase()) {
            let n = clen(&stem) - c.len();
            stem = cut(&stem, n).to_string();
        }
    }
    if !stem.is_empty() {
        names.push(stem.clone());
        for t in ["Client", "Game", "_x64", "64"] {
            if stem.to_lowercase().ends_with(&t.to_lowercase()) && clen(&stem) > t.len() {
                let n = clen(&stem) - t.len();
                names.push(cut(&stem, n).to_string());
            }
        }
    }
    // Up through the container folders only. One more step and this is the
    // launcher's name, and %LOCALAPPDATA%\Steam is not this game's data.
    let mut p = pp::pathlib_str(install_dir);
    for _ in 0..=model::RAN_PARENTS {
        let n = pp::name(&p);
        if !n.is_empty() {
            names.push(n.clone());
        }
        let parent = pp::parent(&p);
        if !model::RAN_CONTAINERS.contains(&n.to_lowercase().as_str()) || pp::eq(&parent, &p) {
            break;
        }
        p = parent;
    }
    let mut out: Vec<String> = Vec::new();
    let mut low: Vec<String> = Vec::new();
    for n in names {
        let n = dlss5_core::py::strip(&n).to_string();
        let l = n.to_lowercase();
        if !n.is_empty() && !low.contains(&l) && !model::RAN_NOT_A_NAME.contains(&l.as_str()) {
            low.push(l);
            out.push(n);
        }
    }
    out.truncate(6);
    out
}

/// (what the game wrote after the install, when), or ("", 0). Evidence,
/// not proof: a Steam update writes into a game folder too.
pub fn game_ran(m: &dyn Machine, install_dir: &str, exe: &str, since: f64, ours: &[String]) -> (String, f64) {
    if since == 0.0 {
        return (String::new(), 0.0);
    }
    let since = since + model::RAN_MARGIN;
    let deadline = std::time::Instant::now() + std::time::Duration::from_secs_f64(model::RAN_SECONDS);
    let mut seen: i64 = 0;
    let (mut best, mut best_t) = (String::new(), 0.0f64);
    let mut places: Vec<(String, String)> = Vec::new();
    // The per-user folders first: small, named after this game, and where
    // most engines actually write.
    let names = user_data_names(install_dir, exe);
    for base in m.user_data_roots() {
        for n in &names {
            let d = join(&base, n);
            for rel in model::RAN_LOOK {
                places.push((d.clone(), if rel.is_empty() { d.clone() } else { join(&d, rel) }));
            }
        }
    }
    // Then the folder holding the executable, and only the NAMED subfolders
    // of its parents (a parent itself is somebody else's ground).
    let mut root = pp::pathlib_str(install_dir);
    for depth in 0..=model::RAN_PARENTS {
        for rel in model::RAN_LOOK {
            if !rel.is_empty() {
                places.push((root.clone(), join(&root, rel)));
            } else if depth == 0 {
                places.push((root.clone(), root.clone()));
            }
        }
        // Unreal keeps Saved/ two levels above Binaries/Win64: climb only
        // while standing in one of those container folders.
        let parent = pp::parent(&root);
        if pp::eq(&parent, &root) || !model::RAN_CONTAINERS.contains(&pp::name(&root).to_lowercase().as_str()) {
            break;
        }
        root = parent;
    }
    for (shown_from, d) in places {
        if seen > model::RAN_ENTRIES || std::time::Instant::now() > deadline {
            break;
        }
        let Ok(entries) = dlss5_core::py::scandir::scandir(Path::new(&d)) else { continue };
        for e in entries.into_iter().take(model::RAN_PER_DIR as usize) {
            seen += 1;
            if seen > model::RAN_ENTRIES || std::time::Instant::now() > deadline {
                break;
            }
            let low = e.name_str().to_lowercase();
            if model::RAN_SKIP.contains(&low.as_str())
                || ours.contains(&low)
                || model::RAN_SKIP_SUFFIX.iter().any(|x| low.ends_with(x))
                || model::RAN_SKIP_PART.iter().any(|x| low.contains(x))
                || model::RAN_NOT_EVIDENCE.iter().any(|x| low.ends_with(x))
            {
                continue;
            }
            let path = join(&d, &e.name_str());
            let Ok(md) = std::fs::metadata(&path) else { continue };
            if !md.is_file() {
                continue;
            }
            let Some(t) = crate::mtime(&path) else { continue };
            if t > since && t > best_t {
                best = pp::relative_to(&path, &shown_from).unwrap_or_else(|_| e.name_str());
                best_t = t;
            }
        }
    }
    (best, best_t)
}

pat!(FAILED_TO, r"Failed to (compile|load) ([^\n]{0,200})");
pat!(FX_NAME, r#"([^\\/'"]+\.(?:fxh?|addon64|addon32|dll))\b"#);

/// ReShade's "Failed to compile/load" lines, sorted by whether they matter.
pub fn shader_failures(rtext: &str, provider_tech: &str, rep: &mut Report) {
    let mut essential: Vec<String> = model::FEED_SHADERS.iter().map(|x| x.to_string()).collect();
    if !provider_tech.is_empty() {
        essential.push(provider_tech.to_lowercase() + ".fx");
    }
    let mut others: Vec<String> = Vec::new();
    let mut seen: Vec<(String, String)> = Vec::new();
    for m in FAILED_TO.finditer(rtext) {
        let kind = m.group(rtext, 1).unwrap_or("").to_string();
        let what = dlss5_core::py::strip(m.group(rtext, 2).unwrap_or("")).to_string();
        let name = match FX_NAME.search(&what) {
            Some(f) => f.group(&what, 1).unwrap_or("").to_string(),
            None => cut(&what, 80).to_string(),
        };
        let key = (kind.clone(), name.to_lowercase());
        if seen.contains(&key) {
            continue;
        }
        seen.push(key);
        let nl = name.to_lowercase();
        if (nl.ends_with(".fx") || nl.ends_with(".fxh")) && !essential.contains(&nl) {
            others.push(name);
            continue;
        }
        rep.add(BAD, &format!("ReShade failed to {kind}: {name}"), "");
    }
    if !others.is_empty() {
        let k = others.len();
        rep.add(
            INFO,
            &format!("{k} other shader{} failed to compile - not used by the feed, ignore.", if k != 1 { "s" } else { "" }),
            &others.join(", "),
        );
    }
}

/// (crash, (title, detail)) Windows recorded for this game since the
/// install, or None. Worker only: it asks PowerShell (about 1 s).
pub fn windows_crash(m: &dyn Machine, install_dir: &str, exe_name: &str) -> Option<(dlss5_wincrash::Crash, (String, String))> {
    let man = manifest(install_dir);
    let written: Vec<String> = items_or_empty(g(&man, "files"))
        .ok()?
        .into_iter()
        .filter_map(|f| match f {
            J::Str(t) => Some(t),
            _ => None,
        })
        .collect();
    let c = m.last_crash(exe_name, installed_at(install_dir));
    let said = dlss5_wincrash::describe(c.as_ref(), &s_or(g(&man, "proxy")), &written)?;
    Some((c?, said))
}
