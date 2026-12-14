//! core/diagnose/body.py: the text of a bug report - the excerpts, the
//! folder's file list, the person's own answer applied to the verdict, and
//! the issue link.
//!
//! GitHub's URL cap is the reason everything here is measured: over it,
//! the report has to go through the clipboard, which loses people.

use std::collections::BTreeSet;
use std::path::Path;
use std::sync::LazyLock;

use dlss5_core::py::err::{PyErr, PyResult};
use dlss5_core::py::json::{py_eq, Dict, J};
use dlss5_core::py::path as pp;
use dlss5_core::py::re::{ci, Pat, Tail};
use dlss5_games::games::Game;

use crate::evidence::{self as ev, pat, TAIL_FEED, TAIL_HOST, TAIL_OPTI, TAIL_RESHADE, TAIL_REMIX, TAIL_STANDALONE};
use crate::model::{self, Finding, Report};
use crate::{clen, cut, g, is_file, items_or_empty, join, rstrip, s, s_or, tail_chars, when, Machine, BAD, INFO};

fn hook_sub(ln: &str) -> String {
    cut(&model::HOOK_ADDRESSES.sub("", rstrip(ln)), 200).to_string()
}

fn jlen(lines: &[String]) -> usize {
    clen(&lines.join("\n"))
}

/// The ReShade.log lines a report carries, fitted to its budget. Over
/// budget, the lines nothing reads go first (the hook lines are written at
/// the start of a session and must not be the first to go).
pub fn reshade_excerpt(text: &str, n: usize, budget: usize) -> Vec<String> {
    let every: Vec<&str> = dlss5_core::py::splitlines(text);
    let every_s: Vec<String> = every.iter().map(|x| x.to_string()).collect();
    let nrpre: BTreeSet<usize> = ev::nrpre_picks(&every_s).into_iter().collect();
    let kept: Vec<&str> = every
        .iter()
        .enumerate()
        .filter(|(i, ln)| nrpre.contains(i) || model::RESHADE_KEEP.iter().any(|k| ln.contains(k)))
        .map(|(_, l)| *l)
        .collect();
    let held: BTreeSet<String> = nrpre.iter().map(|&i| hook_sub(every[i])).collect();
    if kept.is_empty() && !dlss5_core::py::strip(text).is_empty() {
        // A log with none of those lines is still a log (#155).
        let all: Vec<String> = every.iter().filter(|l| !dlss5_core::py::strip(l).is_empty()).map(|l| hook_sub(l)).collect();
        let k = n.min(12);
        let from = if k == 0 { 0 } else { all.len().saturating_sub(k) };
        return all[from..].to_vec();
    }
    let lastk = |v: Vec<usize>, k: usize| -> Vec<usize> {
        let from = v.len().saturating_sub(k);
        v[from..].to_vec()
    };
    let mut firm: BTreeSet<usize> = BTreeSet::new();
    firm.extend(lastk(
        (0..kept.len()).filter(|&i| model::RESHADE_FIRM.iter().any(|k| kept[i].contains(k))).collect(),
        8,
    ));
    firm.extend((0..kept.len()).filter(|&i| kept[i].contains("[NRPRE] ")));
    firm.extend(lastk(
        (0..kept.len()).filter(|&i| model::RESHADE_ALSO.iter().any(|k| kept[i].contains(k))).collect(),
        8,
    ));
    // The diagnosis tells a Direct3D 9 device from a DXGI swap chain by these
    // two lines alone (#823): the newest line of each key is held.
    let mut pinned: BTreeSet<String> = BTreeSet::new();
    for key in model::RESHADE_DECIDES {
        if let Some(last) = (0..kept.len()).rev().find(|&i| kept[i].contains(key)) {
            firm.insert(last);
            pinned.insert(hook_sub(kept[last]));
        }
    }
    let rest_all: Vec<usize> = (0..kept.len()).filter(|i| !firm.contains(i)).collect();
    let rest = if n == 0 { rest_all } else { lastk(rest_all, n) };
    let mut idx: BTreeSet<usize> = firm.clone();
    idx.extend(rest);
    let mut lines: Vec<String> = idx.iter().map(|&i| hook_sub(kept[i])).collect();
    let firm_also: Vec<&str> = model::RESHADE_FIRM.iter().chain(model::RESHADE_ALSO.iter()).copied().collect();
    for stage in 0..3 {
        let spare = |ln: &str| -> bool {
            match stage {
                0 => !held.contains(ln) && !firm_also.iter().any(|k| ln.contains(k)),
                1 => !held.contains(ln) && !model::RESHADE_FIRM.iter().any(|k| ln.contains(k)),
                _ => true,
            }
        };
        while lines.len() > n || jlen(&lines) > budget {
            // one occurrence of each pinned line stays (the last)
            let keep_at: BTreeSet<usize> =
                pinned.iter().filter_map(|p| (0..lines.len()).rev().find(|&j| &lines[j] == p)).collect();
            let Some(i) = (0..lines.len()).find(|i| !keep_at.contains(i) && spare(&lines[*i])) else { break };
            lines.remove(i);
        }
    }
    lines
}

/// The last `n` lines, plus the newest line of every kind `kind(line)`
/// names, fitted to `budget` by dropping the oldest unkeyed lines first
/// (#458, #289).
pub fn keyed_lines(text: &str, kind: &dyn Fn(&str) -> String, n: usize, budget: usize, width: usize) -> Vec<String> {
    let lines: Vec<String> = dlss5_core::py::splitlines(text).into_iter().map(|l| rstrip(l).to_string()).collect();
    let mut newest: Vec<(String, usize)> = Vec::new();
    for (i, ln) in lines.iter().enumerate() {
        let k = kind(ln);
        if !k.is_empty() {
            match newest.iter_mut().find(|(x, _)| *x == k) {
                Some(e) => e.1 = i,
                None => newest.push((k, i)),
            }
        }
    }
    let firm: BTreeSet<usize> = newest.iter().map(|x| x.1).collect();
    let mut idx: BTreeSet<usize> = firm.clone();
    idx.extend(lines.len().saturating_sub(n)..lines.len());
    let mut out: Vec<(usize, String)> = idx
        .into_iter()
        .filter(|&i| !dlss5_core::py::strip(&lines[i]).is_empty() || firm.contains(&i))
        .map(|i| (i, cut(&lines[i], width).to_string()))
        .collect();
    while out.len() > 1 && clen(&out.iter().map(|x| x.1.as_str()).collect::<Vec<_>>().join("\n")) > budget {
        let j = out.iter().position(|(i, _)| !firm.contains(i)).unwrap_or(0);
        out.remove(j);
    }
    out.into_iter().map(|x| x.1).collect()
}

/// The standalone add-on lines _analyse_standalone decides on.
pub fn standalone_kind(ln: &str) -> String {
    ["pipeline FAILED at", "contract ready:", "on-present frame "]
        .iter()
        .find(|k| ln.contains(*k))
        .map(|k| k.to_string())
        .unwrap_or_default()
}

/// Original present result:\s*(?!0)[0-9A-Fa-f]{8}
fn present_nonzero(ln: &str) -> bool {
    const KEY: &str = "Original present result:";
    for (at, _) in ln.match_indices(KEY) {
        let rest = ln[at + KEY.len()..].trim_start_matches(dlss5_core::py::isspace);
        let hex: Vec<char> = rest.chars().take(8).collect();
        if hex.len() == 8 && hex.iter().all(|c| c.is_ascii_hexdigit()) && hex[0] != '0' {
            return true;
        }
    }
    false
}

pat!(SETTING, r"DlssNr\.\w+:");
static D_MS: LazyLock<Pat> = LazyLock::new(|| Pat::new(r"\d\s*ms\b", r"\d\s*ms", Tail::WordEnd));
pat!(FINISHED1, r"finished picture:\s*[1-9]");
pat!(FEED_FRAME, r"frame \d+ (?:delivered|evaluated)");

/// The OptiScaler lines _analyse_optiscaler decides on (#168 #311 #768).
pub fn opti_kind(ln: &str) -> String {
    let r = (|| {
        if ln.contains("forwarder loaded") {
            return "forwarder";
        }
        if present_nonzero(ln) {
            return "present";
        }
        if ln.to_lowercase().contains("present failed") {
            return "presentfail";
        }
        if ln.contains("[writeMiniDump] Exception detected") {
            return "dump";
        }
        if ln.contains("Vulkan is creating swapchain") {
            return "vulkan";
        }
        // whether OptiScaler saw the game's FSR / XeSS calls (_check_inputs)
        if model::INPUT_SEEN.iter().chain(model::INPUT_NEVER.iter()).any(|k| ln.contains(k)) {
            return "input";
        }
        if !(ln.contains("DLSS-NR") || ln.to_lowercase().contains("dlssnr")) {
            return "";
        }
        if SETTING.search(ln).is_some() {
            return "setting";
        }
        let low = ln.to_lowercase();
        if ["create failed", "unavailable", "did not run", "not found beside", "would not load", "disabling for this session", "refused"]
            .iter()
            .any(|k| low.contains(k))
        {
            return "failed";
        }
        if ln.contains("running at") || D_MS.search(ln).is_some() || FINISHED1.search(ln).is_some() {
            return "work";
        }
        "nr"
    })();
    r.to_string()
}

const FEED_KINDS: &[(&str, &str)] = &[
    ("attached", "attached."),
    ("provider", "DLSS5_MV_PROVIDER="),
    ("addon", "DLSS 5 add-on:"),
    ("technique", "DLSS5_Feed.fx technique"),
    ("notloaded", "is not loaded"),
    ("mv", "MV probe"),
    ("depth", "Depth probe"),
    ("spawned", "host spawned"),
    ("connected", "host connected"),
    ("building", "building: "),
    ("fault", " stack, by module (innermost first):"),
    // the other half of the driver-fault rule (#917)
    ("raised", "evaluate raised"),
    // feeder 1.18.0-beta: NGX's own result and the helper mode
    ("ngxresult", "FeatureInitResult"),
    ("inprocess", "would not set DLSS up inside this game's process"),
    ("standsdown", "stands down"),
];

/// The dlss5-feed.log lines the feeder chain decides on (chain.py).
pub fn feed_kind(ln: &str) -> String {
    if model::FEED_SESSION.search(ln).is_some() {
        return "attached".into();
    }
    for (k, word) in FEED_KINDS {
        if ln.contains(word) {
            return k.to_string();
        }
    }
    if FEED_FRAME.search(ln).is_some() {
        return "frame".into();
    }
    String::new()
}

pub fn last_lines(text: &str, n: usize, keep: Option<&dyn Fn(&str) -> bool>, width: usize) -> Vec<String> {
    let mut lines: Vec<String> = dlss5_core::py::splitlines(text).into_iter().map(|l| rstrip(l).to_string()).collect();
    if let Some(k) = keep {
        lines.retain(|l| k(l));
    }
    let from = if n == 0 { 0 } else { lines.len().saturating_sub(n) };
    lines[from..].iter().map(|l| cut(l, width).to_string()).collect()
}

/// A fenced log excerpt that never exceeds its share of the report.
pub fn block(title: &str, lines: &[String], budget: usize) -> String {
    let mut body = if lines.is_empty() { "(none)".to_string() } else { lines.join("\n") };
    if clen(&body) > budget {
        // body[-budget:]; body[-0:] is all of it
        let t = if budget == 0 { body.as_str() } else { tail_chars(&body, budget) };
        let after = match t.find('\n') {
            Some(i) => &t[i + 1..],
            None => t,
        };
        body = format!("...\n{after}");
    }
    format!("\n**{title}**\n```\n{body}\n```\n")
}

/// Where the person's own copy of the provider shader is, or "". Only when
/// it really did not write it: the manifest's own file list has the last
/// word (#13, #84, #164).
pub fn their_provider(install_dir: &str, prov: &str, man: &Dict) -> PyResult<String> {
    let want = format!("reshade-shaders/shaders/{prov}").to_lowercase();
    let ours: Vec<String> = items_or_empty(g(man, "files"))?.into_iter().filter_map(|f| f.as_str().map(str::to_string)).collect();
    if ours.iter().any(|f| f.replace('\\', "/").to_lowercase() == want) {
        return Ok(String::new()); // we wrote it; it is gone, say so
    }
    let Some(hit) = dlss5_installer::foreign_lumenite(install_dir, &ours, prov) else { return Ok(String::new()) };
    Ok(pp::relative_to(&hit, install_dir).map(|r| r.replace('\\', "/")).unwrap_or_default())
}

const RECORD_LEVELS: usize = 4;

/// The folder holding the dlss page's record for this install, or None: the
/// game's own folder when the caller knows it, else a bounded climb.
pub fn dlss_record_root(install_dir: &str, game_root: Option<&str>) -> Option<String> {
    let rec = dlss5_dlssupdate::RECORD;
    if let Some(gr) = game_root.filter(|x| !x.is_empty()) {
        let gr = pp::pathlib_str(gr);
        if is_file(&join(&gr, rec)) {
            return Some(gr);
        }
    }
    let mut d = pp::pathlib_str(install_dir);
    for _ in 0..=RECORD_LEVELS {
        if is_file(&join(&d, rec)) {
            return Some(d);
        }
        let p = pp::parent(&d);
        if pp::eq(&p, &d) {
            break;
        }
        d = p;
    }
    None
}

/// FIXED (body-presence): a "components" that is not a dict is none; core/
/// raised AttributeError and the report lost its whole file list.
fn comp_get<'a>(man: &'a Dict, k: &str) -> PyResult<&'a J> {
    let c = g(man, "components");
    if !matches!(c, J::Dict(_)) {
        return Ok(&J::Null);
    }
    crate::jg(c, k)
}

/// One line per file that decides whether anything can load at all.
/// `game_root` is the game's own folder when the caller knows it.
pub fn presence(m: &dyn Machine, install_dir: &str, man: &Dict, route: &str, game_root: Option<&str>) -> PyResult<Vec<String>> {
    let mut names: Vec<J> = Vec::new();
    let mut extra: Vec<String> = Vec::new();
    // Whether there is an install record at all has to be IN the report
    // (#43, #194).
    if ev::manifest_file(install_dir).is_none() {
        extra.push("- install record: MISSING (no install recorded in this folder)".into());
    }
    let proxy = g(man, "proxy").clone();
    if g(man, "vr").truthy() {
        let reg = dlss5_openxr::OpenXr::default().existing_registration();
        extra.push(format!(
            "- ReShade OpenXR layer (VR): {}",
            if reg.is_some() { "registered" } else { "NOT REGISTERED - install again" }
        ));
        if g(man, "vr_headset").truthy() && !g(man, "proxy").truthy() {
            extra.push("- VR headset mode: on (no proxy DLL; ReShade only in the headset, never in the window on the monitor)".into());
        }
    }
    let bits32 = py_eq(g(man, "bitness"), &J::Int(dlss5_core::py::int::PyInt::from_i64(32)));
    if crate::is_str(&proxy, model::VULKAN_LAYER) {
        // Not a file, so it cannot be looked for in the folder.
        let (any_layer, mine) = m.layer_state(&J::Dict(man.clone()))?;
        let bits = if bits32 { 32 } else { 64 };
        // Which list: a game started as administrator reads only the
        // machine's (#562).
        let wh = match m.reaches_elevated(bits == 64) {
            Ok(true) => " (for this user and on the machine's list)",
            Ok(false) => " (for this user only)",
            Err(_) => "",
        };
        extra.push(format!(
            "- ReShade {bits}-bit Vulkan layer: {}",
            if mine {
                format!("registered{wh}")
            } else {
                format!(
                    "NOT REGISTERED{}",
                    if any_layer { " (another ReShade layer is, for the other architecture)" } else { "" }
                )
            }
        ));
    } else if matches!(proxy, J::Str(_)) && proxy.truthy() {
        // FIXED (body-presence): a proxy that is not text is no file name;
        // core/ raised TypeError on it and printed no file list at all.
        names.push(proxy.clone());
    }
    names.extend(ev::addons(man)?.into_iter().map(J::Str));
    if route == "standalone" {
        names.push(J::s("nvngx.dll"));
    }
    if route == "remix" {
        use dlss5_remix as rx;
        // Nothing of ours sits beside the executable on this route.
        let trex = rx::find_runtime(Path::new(install_dir));
        let mut out = vec![format!(
            "- .trex: {}",
            match &trex {
                Some(t) => format!("found at {}", t.to_string_lossy()),
                None => "MISSING".into(),
            }
        )];
        if let Some(t) = &trex {
            let tn = dlss5_core::py::name(t);
            for n in [rx::RUNTIME_DLL, rx::DLSSNR, rx::REMIX_NVNGX] {
                out.push(format!(
                    "- {tn}/{n}: {}",
                    if dlss5_core::py::os::is_file(&t.join(n)) { "present" } else { "MISSING" }
                ));
            }
            let fl = rx::runtime_flavour(t);
            out.push(format!("- runtime flavour: {}", if fl.is_empty() { "no DLSS 5 pass" } else { fl }));
            // The mod's own runtime, or one this install swapped in (#218).
            out.push(format!(
                "- Remix runtime: {}",
                if comp_get(man, "remix_runtime")?.truthy() {
                    "swapped by this install (the mod's own is backed up)"
                } else {
                    "the mod's own, left alone"
                }
            ));
        }
        let rxv = g(man, "remix");
        let empty = J::Dict(Dict::new());
        // FIXED (body-presence): a "remix" that is not a dict, a key that is
        // not text, a conf that is not text are no option to look for.
        let rxv = if matches!(rxv, J::Dict(_)) { rxv } else { &empty };
        let key = crate::jg(rxv, "key")?.clone();
        if matches!(key, J::Str(_)) && key.truthy() {
            let cv = crate::jg(rxv, "conf")?;
            let conf_s = if let J::Str(c) = cv { c.clone() } else { String::new() };
            let mut conf = pp::pathlib_str(&conf_s);
            if !pp::is_absolute(&conf) {
                conf = join(install_dir, &conf);
            }
            let set = rx::option_set_k(Path::new(&conf), key.as_str()).map_err(|e| PyErr::new(e.0, ""))?;
            out.push(format!("- {}: {}", s(&key), if set { "set" } else { "NOT SET" }));
        }
        // The lines that are not about files belong in a Remix report too.
        out.extend(extra);
        return Ok(out);
    }
    // What the add-on has written about itself.
    if let Some(st) = dlss5_reshade_ini::addon_state(Path::new(install_dir)) {
        if ["native", "bridge", "feeder"].contains(&route) {
            extra.push(format!(
                "- DLSS 5 add-on switch: {}",
                match &st.switch {
                    Some(sw) => format!("{}={sw}", dlss5_reshade_ini::ADDON_SWITCH),
                    None => format!("no [{}] line in ReShade.ini", dlss5_reshade_ini::ADDON_SECTION),
                }
            ));
        }
    }
    // The person's own frame generation files (#370) and the Windows
    // graphics setting (#427).
    let _ = (|| -> PyResult<()> {
        let own = g(man, "own_fg");
        if let J::Dict(own) = own {
            if g(own, "recipe").truthy() {
                let fl: Vec<String> = items_or_empty(g(own, "files"))?.iter().map(s).collect();
                let parts: Vec<String> = fl
                    .iter()
                    .take(4)
                    .map(|f| format!("{f} {}", if is_file(&join(install_dir, f)) { "present" } else { "MISSING" }))
                    .collect();
                extra.push(format!("- frame generation files: {} ({})", s(g(own, "recipe")), parts.join(", ")));
            }
        }
        let gp = g(man, "gpu_pref");
        let rows: Vec<J> = match gp {
            J::List(l) => l.iter().take(3).cloned().collect(),
            J::Str(t) => t.chars().take(3).map(|c| J::Str(c.to_string())).collect(),
            v if !v.truthy() => Vec::new(),
            _ => return Err(PyErr::new("TypeError", "unhashable type: 'slice'")),
        };
        for r in rows {
            let J::Dict(r) = r else { continue };
            let exe = g(&r, "exe");
            if exe.truthy() {
                let now = dlss5_gpupref::chosen(&dlss5_gpupref::WinReg::default(), &s(exe));
                let said = match now.as_deref() {
                    None => "not set".to_string(),
                    Some("0") => "let Windows decide".into(),
                    Some("1") => "power saving".into(),
                    Some("2") => "High performance".into(),
                    Some(o) => o.to_string(),
                };
                extra.push(format!("- Windows graphics setting: {}: {said}", crate::pname(&s(exe))));
            }
        }
        Ok(())
    })();
    let files: Vec<J> = items_or_empty(g(man, "files"))?;
    let rr = comp_get(man, "dlssd")?.clone();
    if rr.truthy() {
        let wh = files
            .iter()
            .filter_map(|f| f.as_str())
            .find(|f| f.replace('\\', "/").to_lowercase().ends_with(model::RR_RUNTIME) && !f.ends_with(model::BACKUP_SUFFIX))
            .unwrap_or(model::RR_RUNTIME)
            .to_string();
        let there = is_file(&join(install_dir, &wh));
        extra.push(format!(
            "- {wh}: {} (swapped to {}; the game's own is backed up)",
            if there { "present" } else { "MISSING" },
            s(&rr)
        ));
    }
    // The game's own nvngx_dlss.dll replaced where it keeps it (#225); every
    // one of them, not the first the walk reached (gate 1.9.1).
    let dl = comp_get(man, "dlss")?.clone();
    if dl.truthy() {
        let want = format!("nvngx_dlss.dll{}", model::BACKUP_SUFFIX);
        for f in files.iter().filter_map(|f| f.as_str()) {
            let last = f.replace('\\', "/").to_lowercase();
            if last.rsplit('/').next().unwrap_or("") != want {
                continue;
            }
            let k = clen(f) - clen(model::BACKUP_SUFFIX);
            let w = cut(f, k).to_string();
            let p = if pp::is_absolute(&w) { pp::pathlib_str(&w) } else { join(install_dir, &w) };
            extra.push(format!(
                "- {w}: {} (swapped to {}; the game's own is backed up)",
                if is_file(&p) { "present" } else { "MISSING" },
                s(&dl)
            ));
        }
    }
    // The dlss page swaps runtimes outside any install record.
    let _ = (|| -> PyResult<()> {
        let Some(gf) = dlss_record_root(install_dir, game_root) else { return Ok(()) };
        let mut gm = Game::new(dlss5_games::games::Name::s(""), &gf, "");
        gm.install_root = Some(pp::pathlib_str(install_dir));
        for e in dlss5_dlssupdate::load_record(&gm)? {
            let p = join(&gf, &e.path);
            let label = if e.label.truthy() {
                s(&e.label)
            } else if !e.written.is_empty() {
                e.written.clone()
            } else {
                "?".into()
            };
            extra.push(
                format!(
                    "- {}: {} (updated on the dlss page to {label}; the game's own {} kept beside it)",
                    e.path,
                    if is_file(&p) { "present" } else { "MISSING" },
                    e.original
                )
                .replace("own  kept", "own kept"),
            );
        }
        Ok(())
    })();
    if route == "optiscaler" {
        // Three builds can be installed here and their packages differ (#364).
        let c = g(man, "components");
        let otag_v = if let J::Dict(c) = c { g(c, "optiscaler").clone() } else { J::s("") };
        let otag = if otag_v.truthy() { s(&otag_v) } else { String::new() };
        let build = s_or(g(man, "opti_build"));
        extra.push(format!(
            "- optiscaler build: {}{}",
            if build.is_empty() { "Dagherbou".to_string() } else { build },
            if otag.is_empty() { String::new() } else { format!(" ({otag})") }
        ));
    } else if route != "foveated" && !(route == "amd" && is_file(&join(install_dir, "OptiScaler.ini"))) {
        // (the foveated route and amd's OptiScaler plugin install no ReShade)
        names.push(J::s("ReShade.ini"));
    }
    names.extend(crate::layer::dxvk_files(man)?.into_iter().map(J::Str));
    // DXVK's own log beside the game is the proof it ran (#400).
    if g(man, "dxvk").truthy() && g(man, "exe").truthy() {
        let since = ev::installed_at(install_dir);
        let exe = dlss5_core::py::norm(&s(g(man, "exe")));
        for n in dlss5_dxvk::logs_for(Some(&exe)) {
            let p = join(install_dir, &n);
            if is_file(&p) {
                extra.push(format!(
                    "- {n}: present ({})",
                    if ev::fresh(&p, since) { "written since the install" } else { "from before the install" }
                ));
            }
        }
    }
    // On the 32-bit feeder route the DLSS runtimes live in host64/.
    if route == "feeder" && (bits32 || g(man, "feed_helper").truthy()) {
        names.push(J::s("host64/nvngx_dlssnr.dll"));
    } else if route == "uplift" {
        // its runtime is in its own folder; one beside the exe is moved aside
        for n in [
            "GITC-Uplift/nvngx_dlssnr.dll",
            "gitc-uplift-helper64.exe",
            "reshade-shaders/Shaders/Uplift.fx",
            "reshade-shaders/Shaders/UpliftMask.fx",
        ] {
            names.push(J::s(n));
        }
    } else if route == "foveated" {
        // CheekyFoveatedDLSS: its loader, its folder, the NR runtime and logs
        // (the loader is the record's proxy, listed above)
        for n in [
            "CheekyFoveatedDLSS/CheekyFoveatedDLSSHost.dll",
            "CheekyFoveatedDLSS/CheekyFoveatedDLSSRuntime.dll",
            "CheekyFoveatedDLSS/CheekyFoveatedDLSS.ini",
            "nvngx_dlssnr.dll",
            "CheekyFoveatedDLSS-Loader.log",
            "CheekyFoveatedDLSS/CheekyFoveatedDLSS-Host.log",
        ] {
            names.push(J::s(n));
        }
    } else if route == "amd" {
        // DLSSNR-AMD: no NVIDIA runtime; its config, its model and the loader
        for n in ["dlssnr-amd.ini", "dxgi.dll", "dlssnr-amd/CC_SMALL_FP8.bin", "dlssnr-amd.log"] {
            names.push(J::s(n));
        }
        if is_file(&join(install_dir, "OptiScaler.ini")) {
            names.push(J::s("OptiScaler.ini"));
            names.push(J::s("OptiScaler/plugins/dlssnr-amd.asi"));
        } else if !dlss5_core::py::json::py_eq(g(man, "bitness"), &J::Int(dlss5_core::py::int::PyInt::from_i64(32))) {
            names.push(J::s("dlssnr_amd.addon64"));
        } else {
            names.push(J::s("dlssnr_amd.addon32"));
        }
    } else {
        names.push(J::s("nvngx_dlssnr.dll"));
    }
    let mut prov: Option<String> = None;
    if route == "feeder" {
        // The feed is a shader technique plus a motion-vector provider (#13).
        names.push(J::s("reshade-shaders/Shaders/DLSS5_Feed.fx"));
        let pv = g(man, "provider");
        if matches!(pv, J::List(_) | J::Dict(_)) {
            return Err(PyErr::new("TypeError", format!("unhashable type: '{}'", pv.type_name())));
        }
        prov = model::PROVIDER_FX
            .iter()
            .find(|(k, _)| !matches!(pv, J::Bool(_)) && py_eq(pv, &J::Int(dlss5_core::py::int::PyInt::from_i64(*k))))
            .map(|(_, v)| v.to_string());
        if let Some(p) = &prov {
            names.push(J::Str(format!("reshade-shaders/Shaders/{p}")));
        }
    } else if route == "standalone" {
        // The same two files under different names, and the same failure (#212).
        names.push(J::Str(format!("reshade-shaders/Shaders/{}", dlss5_installer::STANDALONE_FX)));
        prov = Some(dlss5_installer::VORT_FX.to_string());
        names.push(J::Str(format!("reshade-shaders/Shaders/{}", dlss5_installer::VORT_FX)));
    }
    // The in-game probe (3.0): its add-on where the install recorded one, and
    // whether a heartbeat is there - the zip carries what it held.
    for f in items_or_empty(g(man, "files"))? {
        if let J::Str(t) = &f {
            let fw = t.replace('\\', "/");
            let base = fw.rsplit('/').next().unwrap_or("").to_lowercase();
            if dlss5_probe::ADDONS.contains(&base.as_str()) {
                names.push(J::Str(fw));
            }
        }
    }
    let hb = join(install_dir, dlss5_probe::HEARTBEAT);
    if is_file(&hb) {
        extra.push(format!(
            "- {}: present ({})",
            dlss5_probe::HEARTBEAT,
            if ev::fresh(&hb, ev::installed_at(install_dir)) { "written since the install" } else { "from before the install" }
        ));
    }
    let mut out: Vec<String> = Vec::new();
    let mut done: Vec<J> = Vec::new();
    for n in names {
        if done.iter().any(|x| dlss5_core::py::json::key_eq(x, &n)) {
            continue;
        }
        done.push(n.clone());
        let ns = match &n {
            J::Str(t) => t.clone(),
            other => {
                return Err(PyErr::new(
                    "TypeError",
                    format!("unsupported operand type(s) for /: 'WindowsPath' and '{}'", other.type_name()),
                ))
            }
        };
        let missing = !is_file(&join(install_dir, &ns));
        out.push(format!("- {ns}: {}", if missing { "MISSING" } else { "present" }));
        if missing && (route == "feeder" || route == "standalone") {
            if let Some(p) = &prov {
                if ns.ends_with(p.as_str()) {
                    // The install does not write this one when the person
                    // already has the pack (#164): say where theirs is.
                    let mine = their_provider(install_dir, p, man)?;
                    if !mine.is_empty() {
                        *out.last_mut().unwrap() = format!("- {ns}: not written by this install - your own copy is at {mine}");
                    }
                }
            }
        }
    }
    out.extend(extra);
    // The game's own compiler beside the exe is the cause of the silent
    // "frames flow, nothing happens" case.
    if is_file(&join(install_dir, "d3dcompiler_47.dll")) {
        out.push("- d3dcompiler_47.dll: present (the game's own)".into());
    } else if dlss5_core::py::scandir::scandir(Path::new(install_dir))
        .map(|es| es.iter().any(|e| pp::glob_match(&e.name_str().to_lowercase(), "d3dcompiler_47.dll.*")))
        .unwrap_or(false)
    {
        out.push("- d3dcompiler_47.dll: renamed aside".into());
    }
    Ok(out)
}

/// The tool's own log for a report: this run, and not the other games.
pub fn tool_log_lines(tail: &str, game_name: &str, install_dir: &str, n: usize) -> Vec<String> {
    let mut text = tail;
    if let Some(c) = text.rfind(&"=".repeat(70)) {
        text = &text[c..];
    }
    let marks: Vec<String> = [game_name, install_dir].iter().filter(|m| !m.is_empty()).map(|m| m.to_lowercase()).collect();
    let keep = |ln: &str| -> bool {
        if model::SCAN_NOISE.search(ln).is_none() {
            return true;
        }
        let low = ln.to_lowercase();
        marks.iter().any(|m| low.contains(m.as_str()))
    };
    last_lines(text, n, Some(&keep), 200)
}

/// Does this route, in this game, have a work area the add-on reads?
pub fn has_dial(game: Option<&Game>, route: &str) -> bool {
    if route == "optiscaler" {
        return true;
    }
    if route != "feeder" {
        return false;
    }
    let Some(gm) = game else { return false };
    py_eq(&gm.bitness, &J::Int(dlss5_core::py::int::PyInt::from_i64(64))) && s(&gm.api).to_uppercase() == "DX11"
}

/// "- work area: 75%", when the add-on's own config says so.
pub fn work_area(install_dir: Option<&str>, route: &str, game: Option<&Game>) -> String {
    let Some(d) = install_dir.filter(|x| !x.is_empty()) else { return String::new() };
    if !has_dial(game, route) {
        return String::new();
    }
    match dlss5_autotune::ran_at_exact(d, route) {
        Ok(Some(v)) => format!("- work area: {v}%\n"),
        _ => String::new(),
    }
}

/// "- bridge contract: synthetic" when the bridge was installed for a game
/// that ships no DLSS (#862).
pub fn contract(install_dir: Option<&str>, route: &str) -> String {
    let Some(d) = install_dir.filter(|x| !x.is_empty()) else { return String::new() };
    if route != "bridge" {
        return String::new();
    }
    let man = ev::manifest(d);
    if matches!(g(&man, "native_dlss"), J::Bool(false)) {
        "- bridge contract: synthetic\n".into()
    } else {
        String::new()
    }
}

// What the person answers in the report dialog (reportui.STARTED).
pub const CLOSED_ITSELF: &str = "closed itself";
pub const NEVER_STARTED: &str = "never started";

// Verdicts that send the person to look at something in a running game, or
// that call the session fine (#412; 2.0.5: #460, #461).
const LOOK_IN_GAME: &[&str] = &[
    "confirm in the",
    "check '",
    "the switch is on",
    "open the overlay",
    "the only live picture",
    "Working.",
    "Add-ons loaded",
    "Inconclusive",
    "Loaded and set up",
    "not switched on",
    "the game's own upscaler has to be on",
    "made no D3D12 DLSS call",
    "never called DLSS",
    "no neural frame followed",
    // the bridge's frames, and the panel to compare them in
    "whether the neural pass drew them",
    "delivered no frame",
];

static OVERLAY_ASK: LazyLock<Pat> = LazyLock::new(|| {
    Pat::new(
        r"\b(open|press|check)\b[^.]{0,60}\b(overlay|panel|tab)\b",
        &format!(
            r"\b({}|{}|{})\b[^.]{{0,60}}\b({}|{}|{})\b",
            ci("open"),
            ci("press"),
            ci("check"),
            ci("overlay"),
            ci("panel"),
            ci("tab")
        ),
        Tail::None,
    )
});

/// CLOSED_ITSELF, NEVER_STARTED or "" from a report's own answer line.
pub fn said_started(text: &str) -> &'static str {
    let low = text.to_lowercase();
    if low.is_empty() || low.contains("yes / no") {
        return "";
    }
    if low.contains("never started") {
        return NEVER_STARTED;
    }
    if low.contains("closed itself") {
        return CLOSED_ITSELF;
    }
    ""
}

/// "X.exe faulted in Y.dll 0xC0000005" from a wincrash.Crash, or "".
pub fn event_line(crash: Option<&dlss5_wincrash::Crash>) -> String {
    match crash {
        Some(c) if !c.module.is_empty() => dlss5_core::py::strip(&format!("{} faulted in {} {}", c.exe, c.module, c.code)).to_string(),
        _ => String::new(),
    }
}

static EVENT_MOD: LazyLock<Pat> = LazyLock::new(|| {
    Pat::new(r"faulted in (.+?)(?:\s+0x[0-9A-Fa-f]+)?\s*$", r"faulted in (.+?)(?:\s+0x[0-9A-Fa-f]+)?\s*\z", Tail::None)
});

/// The module out of a report's "<exe> faulted in <module> <code>" line; a
/// module can be a whole path with spaces in it (#480).
pub fn event_module(event: &str) -> String {
    // `$` without re.M also matches before a final newline
    let hay = event.strip_suffix('\n').unwrap_or(event);
    let m = EVENT_MOD.search(hay).or_else(|| EVENT_MOD.search(event));
    match m {
        Some(m) => {
            let h = if EVENT_MOD.search(hay).is_some() { hay } else { event };
            let g1 = dlss5_core::py::strip(m.group(h, 1).unwrap_or("")).replace('/', "\\");
            g1.rsplit('\\').next().unwrap_or("").to_string()
        }
        None => String::new(),
    }
}

/// Why Windows would not list the game's modules on its last run since the
/// install, or "".
pub fn refused_reason(m: &dyn Machine, install_dir: &str) -> String {
    let d = pp::pathlib_str(install_dir);
    match dlss5_watch::last_sighting(&d, ev::installed_at(&d), &m.watch_record()) {
        Ok(J::Dict(x)) => s_or(g(&x, "refused")),
        _ => String::new(),
    }
}

/// 'nProtect GameGuard (GameGuard)' when an anti-cheat is beside the game.
pub fn anticheat_named(install_dir: &str, folder: Option<&str>) -> String {
    let d = pp::pathlib_str(install_dir);
    let f = match folder.filter(|x| !x.is_empty()) {
        Some(f) => pp::pathlib_str(f),
        None => pp::parent(&d),
    };
    let found = dlss5_anticheat::detect(Path::new(&d), Path::new(&f));
    if !found.present() {
        return String::new();
    }
    if found.evidence.is_empty() {
        found.summary()
    } else {
        format!("{}, found: {}", found.summary(), found.evidence.iter().take(3).cloned().collect::<Vec<_>>().join(", "))
    }
}

/// The verdict, corrected by what the person saw (#412). `presence` is the
/// report's own "Files in the folder" lines; `kind` the install's.
pub fn answered(rep: &mut Report, started: &str, presence: &[String], kind: &str, event: &str, protected: &str, anticheat: &str) {
    let said = said_started(started);
    if said.is_empty() || rep.verdict.is_empty() || kind == "video" {
        return;
    }
    let look = LOOK_IN_GAME.iter().any(|n| rep.verdict.contains(n));
    // The two anti-cheat answers below also replace "not run yet" (#1047).
    let not_run = rep.verdict.starts_with("Not run yet") || rep.verdict.starts_with("Not started since the install");
    let emod = event_module(event);
    let blocked = said == NEVER_STARTED
        && emod.is_empty()
        && (protected.to_lowercase().contains("protected") || !dlss5_core::py::strip(anticheat).is_empty());
    if !look && !(not_run && blocked) {
        return;
    }
    let prune = |rep: &mut Report| {
        rep.findings.retain(|f| {
            !(f.title.starts_with("You said") || f.title.starts_with("Neural rendering was switched on"))
                && !f.detail.contains("graphics menu")
        });
    };
    // Windows refusing to show a protected process's modules, and "it never
    // started": an anti-cheat closing it over our files (#992).
    if protected.to_lowercase().contains("protected") && said == NEVER_STARTED && emod.is_empty() {
        prune(rep);
        let mut c = protected.chars();
        let cap = match c.next() {
            Some(f) => f.to_uppercase().collect::<String>() + c.as_str(),
            None => String::new(),
        };
        rep.findings.insert(
            0,
            Finding::new(
                BAD,
                "You said the game never started, and Windows would not let this tool look into its process.",
                &format!(
                    "{cap}. An anti-cheat does \
that, and so does a store build or a game started as \
administrator. If the game showed its own message naming one of \
the files here, its anti-cheat refused them, and no route of \
this tool gets past that. Press uninstall on the game's page."
                ),
            ),
        );
        rep.verdict = "The game is protected and stopped with our files in - \
most likely its anti-cheat. If it named one of our \
files, uninstall; no route gets past it."
            .into();
        return;
    }
    // An anti-cheat the install found beside the game (#1047).
    let ac = dlss5_core::py::strip(anticheat);
    if !ac.is_empty() && said == NEVER_STARTED && emod.is_empty() {
        prune(rep);
        rep.findings.insert(
            0,
            Finding::new(
                BAD,
                &format!("You said the game never started, and it ships an anti-cheat: {ac}."),
                "An anti-cheat refuses files injected into the game's process, \
and every route of this tool injects one. No route gets past \
that. Press uninstall on the game's page and the game starts \
as before; do not use this in an online game.",
            ),
        );
        rep.verdict = "The game never started with our files in - its \
anti-cheat refuses them. Uninstall; no route gets \
past it."
            .into();
        return;
    }
    let lines: Vec<String> =
        presence.iter().map(|x| dlss5_core::py::strip(x).trim_start_matches(['-', ' ']).to_string()).collect();
    let head = |x: &str| x.split(':').next().unwrap_or("").to_string();
    let swaps: Vec<String> = lines.iter().filter(|x| x.contains("updated on the dlss page")).map(|x| head(x)).collect();
    let ours_swapped: Vec<String> =
        lines.iter().filter(|x| x.contains("swapped to") && x.contains("backed up")).map(|x| head(x)).collect();
    let ran = rep.verdict.starts_with("Working");
    let mut steps: Vec<String> = Vec::new();
    // Another mod's add-on ran in ReShade beside ours (#944: Prey Luma).
    let beside = rep
        .findings
        .iter()
        .find(|f| {
            f.title.starts_with("Other ReShade add-ons are loaded:") || f.title.starts_with("Another DLSS hook was loaded beside ours:")
        })
        .map(|f| dlss5_core::py::strip(f.title.split_once(':').map_or("", |x| x.1)).to_string())
        .unwrap_or_default();
    if !beside.is_empty() {
        steps.push(format!(
            "move {beside} out of the game folder first - ReShade \
loads every add-on it finds there, this one is not \
ours, and it ran beside ours - and start the game once"
        ));
    }
    if !swaps.is_empty() {
        steps.push(format!(
            "undo what the dlss page changed first - \
{} - with 'restore original' on \
that page, and start the game once: a runtime swap is \
the first suspect when a game stops starting",
            swaps.iter().take(3).cloned().collect::<Vec<_>>().join(", ")
        ));
    }
    if !ours_swapped.is_empty() {
        steps.push(format!(
            "this install also swapped {} (uninstall puts the game's own back)",
            ours_swapped.iter().take(3).cloned().collect::<Vec<_>>().join(", ")
        ));
    }
    steps.push(
        "press uninstall on the game's page and start the game \
once with nothing of ours in it. If it closes the same \
way, it is not this install. If it runs, install again \
with another route - where the window shows 'what other \
people found', it says which worked for this game"
            .into(),
    );
    let what = if said == CLOSED_ITSELF { "closed itself" } else { "never started" };
    // Windows' own record of the fault, when the report carries one (#460).
    let event = dlss5_core::py::strip(event);
    let seen = if event.is_empty() { String::new() } else { format!("Windows recorded it: {event}. ") };
    let lead = if ran {
        format!(
            "The logs say neural rendering ran, and you say the game \
{what} - so the session did not end well, whatever the \
logs got as far as. {seen}"
        )
    } else {
        format!(
            "{seen}{}",
            if !event.is_empty() {
                "The add-on logs could not show why. "
            } else {
                "The logs could not show why, and the check they would \
have asked for needs a running game. "
            }
        )
    };
    let detail = format!("{lead}In this order: {}.", steps.join("; then "));
    // The findings that said the same thing as the verdict go with it (#171).
    rep.findings.retain(|f| !(f.level == INFO && OVERLAY_ASK.search(&format!("{} {}", f.title, f.detail)).is_some()));
    rep.findings.insert(0, Finding::new(BAD, &format!("You said the game {what}."), &detail));
    let modn = event_module(event);
    rep.verdict = if ran && said == CLOSED_ITSELF && !event.is_empty() {
        // Windows recorded the fault: it crashed, it did not close itself (#749).
        format!(
            "It ran, and then the game crashed - Windows recorded the fault{}",
            if modn.is_empty() { ".".to_string() } else { format!(" in {modn}.") }
        )
    } else if ran && said == CLOSED_ITSELF {
        "Neural rendering ran, then the game closed itself - see below for what to take out first.".into()
    } else if ran {
        // The logs describe an earlier launch than the one being reported.
        "The logs show an earlier session that ran; this time \
the game never started - see below for what to take \
out first."
            .into()
    } else if !event.is_empty() {
        "Windows recorded the game faulting - see below for what to take out first.".into()
    } else if said == CLOSED_ITSELF {
        "The game closed itself and nothing here recorded why - see below for what to take out first.".into()
    } else {
        "The game never started with this install in - see below for what to take out first.".into()
    };
}

/// The report's lines on how Windows starts the game, or "".
pub fn start_lines(m: &dyn Machine, game: Option<&Game>) -> String {
    let mut out = String::new();
    if let Some(exe) = game.and_then(|g| g.exe.as_deref()) {
        let flags = m.start_flags(exe);
        if !flags.is_empty() {
            if dlss5_wincrash::runs_as_admin(&flags) {
                out.push_str(&format!("- starts as administrator: {flags}\n"));
            } else {
                out.push_str(&format!("- compatibility flags: {flags}\n"));
            }
        }
    }
    if m.elevated() {
        out.push_str("- this tool: running as administrator\n");
    }
    out
}

pub const URL_MAX: usize = 7800;
pub const PASTE_FIRST: &str = "**The whole report is on your clipboard: click in this box, \
press Ctrl+A, then Ctrl+V, then submit.** Below is only its \
start.\n\n";
// The clipboard did not take the report (gate 2.1.0: the link said it did).
pub const NO_PASTE_FIRST: &str = "**Only the start of the report fits here - attach the zip \
from 'save zip' in the tool.**\n\n";

fn quote(s: &str) -> String {
    dlss5_core::py::text::quote_from_bytes(s.as_bytes())
}

/// (the new-issue link, whether the body had to be cut): the longest start
/// of the report that fits, under the instruction (#751 #770).
pub fn issue_url(repo: &str, title: &str, body: &str, limit: usize, pasted: bool) -> (String, bool) {
    // A long game name in a non-Latin script costs nine characters a letter.
    let words: Vec<&str> = title.split(dlss5_core::py::isspace).filter(|w| !w.is_empty()).collect();
    let title = cut(&words.join(" "), 120).to_string();
    let base = format!("{repo}/issues/new?title={}&body=", quote(&title));
    let full = format!("{base}{}", quote(body));
    if clen(&full) <= limit {
        return (full, false);
    }
    let first = if pasted { PASTE_FIRST } else { NO_PASTE_FIRST };
    let lines = dlss5_core::py::text::splitlines_keep(body);
    let fits = |s: &str| clen(&base) + clen(&quote(&format!("{first}{s}"))) <= limit;
    let (mut lo, mut hi) = (0usize, lines.len());
    while lo < hi {
        let mid = (lo + hi).div_ceil(2);
        if fits(&lines[..mid].concat()) {
            lo = mid;
        } else {
            hi = mid - 1;
        }
    }
    if lo > 0 {
        return (format!("{base}{}", quote(&format!("{first}{}", lines[..lo].concat()))), true);
    }
    // Not even the first line fits: cut inside it.
    let (mut lo, mut hi) = (0usize, clen(body));
    while lo < hi {
        let mid = (lo + hi).div_ceil(2);
        if fits(cut(body, mid)) {
            lo = mid;
        } else {
            hi = mid - 1;
        }
    }
    (format!("{base}{}", quote(&format!("{first}{}", cut(body, lo)))), true)
}

/// game.name as the f-string prints it, "" for none
fn game_name(game: Option<&Game>) -> String {
    match game {
        Some(gm) => match &gm.name {
            dlss5_games::games::Name::J(j) if !j.truthy() => String::new(),
            n => n.py_str(),
        },
        None => String::new(),
    }
}

/// The text of a bug report, with the evidence already in it.
pub fn issue_body(
    m: &dyn Machine,
    version: &str,
    gpu_name: &str,
    sm: &J,
    driver: &str,
    game: Option<&Game>,
    route: &str,
    last_diag: Option<&Report>,
    autopilot_tail: &str,
    autopilot_log_path: &str,
    install_dir: Option<&str>,
    last_error: &str,
    session_error: &str,
    answers: Option<&Dict>,
    crash: Option<&dlss5_wincrash::Crash>,
) -> String {
    let d: Option<String> = install_dir.filter(|x| !x.is_empty()).map(pp::pathlib_str);
    let d_is_dir = d.as_deref().is_some_and(crate::is_dir);
    let folder = game.map(|g| g.folder.clone());
    let mut pres: Vec<String> = Vec::new();
    if d_is_dir {
        let dd = d.as_deref().unwrap();
        pres = presence(m, dd, &ev::manifest(dd), route, folder.as_deref()).unwrap_or_default();
    }
    let kind = game.map(|g| s_or(&g.kind)).filter(|k| !k.is_empty()).unwrap_or_else(|| "game".into());
    // What the person answered decides whether a "look in the overlay"
    // verdict can stand (#412). A copy, so the window's own diagnosis is not
    // rewritten behind its back.
    let mut diag_rep: Option<Report> = last_diag.cloned();
    if let (Some(r), Some(a)) = (diag_rep.as_mut(), answers) {
        if !a.is_empty() {
            let started = s_or(g(a, "started"));
            let prot = d.as_deref().map(|x| refused_reason(m, x)).unwrap_or_default();
            let acn = d.as_deref().map(|x| anticheat_named(x, folder.as_deref())).unwrap_or_default();
            answered(r, &started, &pres, &kind, &event_line(crash), &prot, &acn);
        }
    }
    let diag = match &diag_rep {
        Some(r) => format!(
            "\n**Diagnosis**: {}\n{}",
            r.verdict,
            r.findings.iter().map(|f| format!("- [{}] {}\n", f.level, f.title)).collect::<String>()
        ),
        None => String::new(),
    };
    let exe = game.and_then(|g| g.exe.as_deref()).map(crate::pname).filter(|x| !x.is_empty()).unwrap_or_else(|| "-".into());
    let asked = match answers.filter(|a| !a.is_empty()) {
        Some(a) => {
            let said = dlss5_core::py::strip(&s_or(g(a, "happened"))).to_string();
            let st = g(a, "started");
            format!(
                "**Did the game start?** {}\n\n**What happened**\n{said}\n\n",
                if st.truthy() { s(st) } else { "-".into() }
            )
        }
        None => "**Did the game start?** yes / no / it closed itself\n\n**What happened**\n\n\n**What I expected**\n\n\n".into(),
    };
    let gname = game_name(game);
    let bit_label = game.map(|g| g.bit_label()).unwrap_or_default();
    let api = game.map(|g| s_or(&g.api)).unwrap_or_default();
    let api_why = game.map(|g| s_or(&g.api_why)).unwrap_or_default();
    let ac = anticheat_named(install_dir.unwrap_or(""), folder.as_deref());
    let ac = if install_dir.is_none() { String::new() } else { ac };
    let mut head = String::new();
    head.push_str(&asked);
    head.push_str("---\n");
    head.push_str(&format!("- version: {version}\n"));
    head.push_str(&format!("- gpu: {gpu_name} (sm_{}), driver {driver}\n", s(sm)));
    head.push_str(&format!("- game: {}\n", if gname.is_empty() { "-" } else { &gname }));
    head.push_str(&format!("- exe: {exe}\n"));
    head.push_str(&format!(
        "- arch/api: {} / {}{}\n",
        if bit_label.is_empty() { "-" } else { &bit_label },
        if api.is_empty() { "-" } else { &api },
        if api_why.is_empty() { String::new() } else { format!(" ({api_why})") }
    ));
    head.push_str(&format!("- route: {}\n", if route.is_empty() { "-" } else { route }));
    // What the install saw beside the game (#1047).
    if !ac.is_empty() {
        head.push_str(&format!("- anti-cheat: {ac}\n"));
    }
    head.push_str(&work_area(install_dir, route, game));
    head.push_str(&contract(install_dir, route));
    // What Windows recorded, when there is one.
    if let Some(c) = crash.filter(|c| !c.module.is_empty()) {
        head.push_str(&format!("- windows event: {} faulted in {} {} at {} UTC\n", c.exe, c.module, c.code, c.when));
    }
    head.push_str(&start_lines(m, game));
    head.push_str(cut(&diag, 1200));

    let mut files = String::new();
    let (mut reshade, mut feed, mut opti) = (String::new(), String::new(), String::new());
    if d_is_dir {
        let dd = d.as_deref().unwrap();
        files = format!("\n**Files in the folder**\n{}\n", pres.join("\n"));
        reshade = ev::tail(&join(dd, model::RESHADE_LOG), TAIL_RESHADE);
        feed = ev::tail(&join(dd, model::FEED_LOG), TAIL_FEED);
        if route == "optiscaler" {
            if let Some(p) = ev::opti_log(dd) {
                // the last run, as _analyse_optiscaler reads it
                opti = crate::routes::last_run(&ev::tail(&p, TAIL_OPTI)).to_string();
            }
        }
    }
    let mut parts: Vec<String> = vec![head, files, ev::loaded_block(m, d.as_deref()).unwrap_or_default()];
    // The last session only, as analyse() reads it.
    parts.push(block("ReShade.log", &reshade_excerpt(ev::last_session(&reshade), 25, 1500), 1500));
    if route == "bridge" {
        if let Some(dd) = d.as_deref() {
            let bl = join(dd, model::BRIDGE_LOG);
            if is_file(&bl) {
                parts.push(block(
                    model::BRIDGE_LOG,
                    &crate::live::bridge_excerpt(&crate::live::bridge_text(&bl, 65_536, 1_000_000), 6, 900, 200),
                    900,
                ));
            }
        }
    }
    // The last session, as chain.py reads it, and its deciding lines kept.
    parts.push(block(
        "dlss5-feed.log",
        &keyed_lines(&ev::strip_ngx(ev::last_feed_session(&feed)), &feed_kind, 20, 1400, 200),
        1400,
    ));
    // A 32-bit game's DLSS runs in the helper (#252).
    if route == "feeder" {
        if let Some(dd) = d.as_deref() {
            let hl = join(dd, model::HOST_LOG);
            if is_file(&hl) {
                parts.push(block("dlss5-feed-host.log", &crate::helper::helper_excerpt(&ev::tail(&hl, TAIL_HOST), 14), 900));
            }
        }
    }
    if route == "optiscaler" {
        parts.push(block("OptiScaler.log", &keyed_lines(&opti, &opti_kind, 20, 900, 200), 900));
    }
    if route == "standalone" {
        // One file for every game: one written before this install is
        // another game's (#787).
        let mut title = "standalone-dlssnr.log".to_string();
        let sa = m.standalone_log().unwrap_or_default();
        let since = d.as_deref().map(ev::installed_at).unwrap_or(0.0);
        if since != 0.0 && is_file(&sa) && !ev::fresh(&sa, since) {
            if let Some(t) = crate::mtime(&sa) {
                if let Ok(w) = when(t) {
                    title.push_str(&format!(" (last written {w}, before this install - not this game's)"));
                }
            }
        }
        parts.push(block(&title, &keyed_lines(&ev::tail(&sa, TAIL_STANDALONE), &standalone_kind, 20, 900, 200), 900));
    }
    if route == "remix" {
        if let Some(dd) = d.as_deref() {
            // Only the lines that say anything about the neural pass.
            let lp = dlss5_remix::log_path(Path::new(dd)).to_string_lossy().into_owned();
            let rtx_log = ev::tail(&lp, TAIL_REMIX);
            let keep = |ln: &str| ln.contains("DLSS-NR") || ln.to_lowercase().contains("dlssnr") || ln.contains("Neural");
            let mut nr_lines = last_lines(&rtx_log, 20, Some(&keep), 200);
            // A log with no such line is itself the answer (#155's shape).
            if nr_lines.is_empty() && !dlss5_core::py::strip(&rtx_log).is_empty() {
                nr_lines = vec!["(no DLSS-NR line in this log - its last lines:)".into()];
                nr_lines.extend(last_lines(&rtx_log, 8, None, 200));
            }
            parts.push(block("remix-dxvk.log", &nr_lines, 1200));
        }
    }
    if route == "foveated" {
        if let Some(dd) = d.as_deref() {
            // CheekyFoveatedDLSS's own logs: the lines its reader uses, else
            // the last few. One block per log that exists, named by its file.
            use crate::routes::{FOV_DIR, FOV_KEEP, FOV_LOADER_LOG, FOV_LOGS};
            let mut logs: Vec<(&str, String)> = vec![(FOV_LOADER_LOG, join(dd, FOV_LOADER_LOG))];
            for n in FOV_LOGS {
                logs.push((n, join(&join(dd, FOV_DIR), n)));
                logs.push((n, join(dd, n)));
            }
            let keep = |ln: &str| {
                let low = ln.to_lowercase();
                FOV_KEEP.iter().any(|w| low.contains(w))
            };
            let mut shown = 0;
            for (n, p) in logs {
                let text = ev::tail(&p, crate::evidence::TAIL_FEED);
                if dlss5_core::py::strip(&text).is_empty() {
                    continue;
                }
                let mut lines = last_lines(&text, 12, Some(&keep), 200);
                if lines.is_empty() {
                    lines = vec!["(none of the lines this tool reads - its last lines:)".into()];
                    lines.extend(last_lines(&text, 6, None, 200));
                }
                parts.push(block(n, &lines, 900));
                shown += 1;
            }
            if shown == 0 {
                parts.push(block("CheekyFoveatedDLSS logs", &["(no log beside the game or in CheekyFoveatedDLSS/)".into()], 200));
            }
        }
    }
    if route == "amd" {
        if let Some(dd) = d.as_deref() {
            // DLSSNR-AMD's own log: the lines its reader uses, else the last few
            use dlss5_amdnr as amd;
            let text = ev::tail(&join(dd, amd::LOG), crate::evidence::TAIL_FEED);
            let keep = |ln: &str| amd::LOG_KEEP.iter().any(|w| ln.contains(w));
            let mut lines = last_lines(&text, 12, Some(&keep), 200);
            if lines.is_empty() && !dlss5_core::py::strip(&text).is_empty() {
                lines = vec!["(none of the lines this tool reads - its last lines:)".into()];
                lines.extend(last_lines(&text, 6, None, 200));
            }
            if lines.is_empty() {
                lines = vec![format!("(no {} beside the game)", amd::LOG)];
            }
            parts.push(block(amd::LOG, &lines, 900));
        }
    }
    if !last_error.is_empty() {
        parts.push(format!("\n**Last error**\n```\n{}\n```\n", tail_chars(last_error, 900)));
    } else if !session_error.is_empty() {
        // Not from an install into this folder, under a heading that says so.
        parts.push(format!(
            "\n**Last error in this session (not from an install into this folder)**\n```\n{}\n```\n",
            tail_chars(session_error, 900)
        ));
    }
    parts.push(block(
        &format!("autopilot.log (`{autopilot_log_path}`)"),
        &tool_log_lines(autopilot_tail, &gname, install_dir.unwrap_or(""), 15),
        900,
    ));
    let body = parts.concat();
    cut(&body, 6000).to_string()
}
