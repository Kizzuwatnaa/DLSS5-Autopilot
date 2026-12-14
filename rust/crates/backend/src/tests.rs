//! The call table against the page's own sources.

use super::*;

/// Every `"module.name"` string the game page passes to its Core.
fn page_names() -> Vec<String> {
    let src = [
        include_str!("../../ctl_game/src/lib.rs"),
        include_str!("../../ctl_game/src/control.rs"),
        include_str!("../../ctl_game/src/actions.rs"),
        include_str!("../../ctl_game/src/diag.rs"),
    ]
    .concat();
    let re = regex::Regex::new(r#"\b(?:c|call|call_with)\(\s*"([a-z_]+(?:\.[A-Za-z_]+)+)""#).unwrap();
    let mut out: Vec<String> = re.captures_iter(&src).map(|c| c[1].to_string()).collect();
    // names passed on their own line (self.c(\n "autopilot.plan", ...))
    let re2 = regex::Regex::new(r#"\(\s*\n\s*"([a-z_]+(?:\.[A-Za-z_]+)+)","#).unwrap();
    out.extend(re2.captures_iter(&src).map(|c| c[1].to_string()));
    out.sort();
    out.dedup();
    out
}

#[test]
fn every_page_name_is_in_the_table() {
    let names = page_names();
    assert!(names.len() > 80, "the scan found only {} names", names.len());
    let missing: Vec<&String> = names.iter().filter(|n| !answered(n)).collect();
    assert!(missing.is_empty(), "the page calls names the backend does not answer: {missing:?}");
}

#[test]
fn an_unknown_name_is_a_lookup_error() {
    let b = Backend::live();
    let e = b.dispatch("installer.instal", &[], &mut |_, _| Ok(serde_json::Value::Null)).unwrap_err();
    assert_eq!(e.cls, "LookupError");
    assert!(e.msg.contains("installer.instal"));
}

/// Each name in the table reaches its own arm (never the unknown one).
/// Called with no arguments, in a scratch LOCALAPPDATA with no network:
/// most raise on the missing game, which is fine - only LookupError is not.
#[test]
fn every_table_name_is_dispatched() {
    let dir = std::env::temp_dir().join(format!("dlss5-backend-test-{}", std::process::id()));
    let _ = std::fs::create_dir_all(&dir);
    std::env::set_var("LOCALAPPDATA", &dir);
    std::env::set_var("DLSS5_LOG_DIR", &dir);
    dlss5_prefs::set_file(dir.join("settings.json"));
    let fake = dlss5_net::fetch::Fake::new(serde_json::json!({}), serde_json::json!({"exc": {"cls": "URLError", "reason": "no network in a test"}}));
    dlss5_installer::set_net(Some(dlss5_net::Net::new(Box::new(fake), dir.join("cache"), dir.join("api"))));
    let b = Backend { world: Box::new(NoLaunch), ..Backend::live() };
    for n in NAMES {
        if matches!(*n, "autopilot.run" | "autopilot.start" | "autopilot.may_start" | "watch.Recorder" | "watch.Recorder.add") {
            continue; // a game is required before these touch anything; checked below
        }
        if V30_ACTS.contains(n) {
            continue; // act on this machine at once (a recording, a card in Pictures): every_v30_name_is_dispatched
        }
        // a folder argument points into the scratch folder
        let args = [serde_json::json!(dir.to_string_lossy())];
        if let Err(e) = b.dispatch(n, &args, &mut |_, _| Ok(serde_json::Value::Null)) {
            assert!(!(e.cls == "LookupError" && e.msg.starts_with("backend:")), "{n} fell through: {}", e.msg);
        }
    }
    for n in ["autopilot.run", "autopilot.start", "autopilot.may_start"] {
        let e = b.dispatch(n, &[], &mut |_, _| Ok(serde_json::Value::Null)).unwrap_err();
        assert_eq!(e.cls, "AttributeError", "{n}");
    }
    let _ = std::fs::remove_dir_all(&dir);
}

struct NoLaunch;

impl dlss5_autopilot::World for NoLaunch {
    fn sys(&self) -> &dyn dlss5_watch::Sys {
        &dlss5_watch::Live
    }
    fn elevated(&self) -> bool {
        false
    }
    fn reaches_elevated(&self, _x64: bool) -> PyResult<bool> {
        Ok(false)
    }
    fn record(&self) -> std::path::PathBuf {
        dlss5_watch::record_path()
    }
    fn popen(&self, _argv: &[String], _cwd: &str) -> PyResult<()> {
        Err(PyErr::new("OSError", "a test launches nothing"))
    }
}


// ------------------------------------------------------------ the window's names

fn read(p: &std::path::Path) -> String {
    std::fs::read_to_string(p).unwrap_or_default()
}

fn ui_dir() -> std::path::PathBuf {
    std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../ui")
}

/// Every name the ui crate's fake backend answers that the window asks by
/// name: the `call("x.y"` / `call_with("x.y"` strings in the ui's pages, and
/// the keys of every check fixture's "answers" that no trait method of the
/// fake stands for (those the real Backend answers by its impl, which the
/// compiler holds to the trait).
fn fake_names() -> Vec<String> {
    let call = regex::Regex::new(r#"\b(?:call|call_with)\(\s*"([a-z_]+(?:\.[A-Za-z_]+)+)""#).unwrap();
    let lit = regex::Regex::new(r#""([a-z_]+(?:\.[A-Za-z_]+)+)""#).unwrap();
    let src = ui_dir().join("src");
    let mut out = vec![];
    let mut trait_backed = std::collections::HashSet::new();
    for e in std::fs::read_dir(&src).unwrap().flatten() {
        let p = e.path();
        if p.extension().map(|x| x != "rs").unwrap_or(true) {
            continue;
        }
        let t = read(&p);
        if p.file_name().unwrap() == "fake.rs" {
            // the fake's own trait methods name their answers
            let traits = t.split("impl dlss5_ctl_game::Core for Stub").next().unwrap_or("");
            trait_backed.extend(lit.captures_iter(traits).map(|c| c[1].to_string()));
            continue;
        }
        out.extend(call.captures_iter(&t).map(|c| c[1].to_string()));
    }
    let mut files = vec![];
    for d in [ui_dir().join("checks"), ui_dir().join("checks").join("fixtures")] {
        for e in std::fs::read_dir(d).into_iter().flatten().flatten() {
            if e.path().extension().map(|x| x == "json").unwrap_or(false) {
                files.push(e.path());
            }
        }
    }
    fn walk(v: &serde_json::Value, out: &mut Vec<String>) {
        match v {
            serde_json::Value::Object(m) => {
                if let Some(serde_json::Value::Object(a)) = m.get("answers") {
                    out.extend(a.keys().map(|k| k.split('@').next().unwrap_or("").to_string()));
                }
                m.values().for_each(|x| walk(x, out));
            }
            serde_json::Value::Array(l) => l.iter().for_each(|x| walk(x, out)),
            _ => {}
        }
    }
    let mut keys = vec![];
    for f in &files {
        if let Ok(v) = serde_json::from_str::<serde_json::Value>(&read(f)) {
            walk(&v, &mut keys);
        }
    }
    assert!(files.len() > 10 && keys.len() > 50, "the fixtures were not found ({} files)", files.len());
    out.extend(keys.into_iter().filter(|k| !trait_backed.contains(k)));
    // recorded by record.py from inside Python's installer (its seam, set
    // around an install by the backend's own installer crate): never asked
    out.retain(|n| n != "gpupref.other_gpu");
    out.sort();
    out.dedup();
    out
}

#[test]
fn every_fake_name_is_answered_by_the_real_backend() {
    let names = fake_names();
    for must in ["remixlist.for_library", "app.report_bug", "openxr.unregister", "update.check", "watch.Recorder.add"] {
        assert!(names.iter().any(|n| n == must), "the scan missed {must}: {names:?}");
    }
    let missing: Vec<&String> = names.iter().filter(|n| !answered(n)).collect();
    assert!(missing.is_empty(), "the window asks names the real backend does not answer: {missing:?}");
}

/// Each window name has its own arm. The harmless ones are called (scratch
/// folder, no network, no window); the ones that act on this machine at
/// once (restart, the registry, the browser, a download) are checked by
/// their arm in the source.
#[test]
fn every_window_name_is_dispatched() {
    let src = include_str!("window.rs");
    for n in WINDOW_NAMES {
        assert!(src.contains(&format!("\"{n}\" =>")), "{n} has no arm");
        assert!(!NAMES.contains(n), "{n} is in both tables");
    }
    let dir = std::env::temp_dir().join(format!("dlss5-backend-wtest-{}", std::process::id()));
    let _ = std::fs::create_dir_all(&dir);
    let d = serde_json::json!(dir.to_string_lossy());
    let b = Backend { world: Box::new(NoLaunch), opener: Box::new(|_| false), ..Backend::live() };
    let nop = &mut |_: &str, _: Vec<serde_json::Value>| Ok(serde_json::Value::Null);
    let ask = |n: &str, a: Vec<serde_json::Value>| b.dispatch(n, &a, &mut |_, _| Ok(serde_json::Value::Null));
    let mods = ask("remixlist.MODS", vec![]).unwrap();
    assert!(mods.as_array().unwrap().len() > 5 && mods[0]["url"].is_string() && mods[0]["mod"].is_string());
    assert!(ask("remixlist.BUILT_IN", vec![]).unwrap().as_array().unwrap()[0]["installable"].is_boolean());
    assert!(ask("remixlist.MORE", vec![]).unwrap()[0][1].is_string());
    // a game the table knows, by its exe; a non-game entry is skipped
    let m0 = &dlss5_remixlist::MODS[0];
    let g = serde_json::json!({"name": m0.game, "folder": dir.to_string_lossy(), "source": "Manual"});
    let lib = ask("remixlist.for_library", vec![serde_json::json!([null, g])]).unwrap();
    assert_eq!(lib[0][0], 1, "{lib}");
    assert_eq!(ask("remix.is_remix_game", vec![d.clone()]).unwrap(), serde_json::json!(false));
    assert_eq!(ask("remixdl.installed", vec![d.clone()]).unwrap(), serde_json::Value::Null);
    let e = b.dispatch("remixdl.remove", &[d.clone()], nop).unwrap_err();
    assert_eq!(e.cls, "NotAModError");
    assert!(ask("openxr.existing_registration", vec![]).is_ok());
    assert_eq!(ask("openxr.is_ours", vec![d.clone()]).unwrap(), serde_json::json!(false));
    assert!(ask("selfupdate.running_exe", vec![]).unwrap().is_string());
    // no window: the clipboard is not there to take it
    assert_eq!(ask("app.to_clipboard", vec![serde_json::json!("x")]).unwrap(), serde_json::json!(false));
    let _ = std::fs::remove_dir_all(&dir);
}


// ------------------------------------------------------------ every name the window's crates ask

/// Answered by the real backend: one of its three tables.
fn answered(n: &str) -> bool {
    NAMES.contains(&n) || WINDOW_NAMES.contains(&n) || V30_NAMES.contains(&n)
}

fn rs_files(dir: &std::path::Path, out: &mut Vec<std::path::PathBuf>) {
    for e in std::fs::read_dir(dir).into_iter().flatten().flatten() {
        let p = e.path();
        let fname = p.file_name().map(|x| x.to_string_lossy().into_owned()).unwrap_or_default();
        if p.is_dir() {
            // the probes and check binaries answer from scripts of their own
            if fname != "bin" {
                rs_files(&p, out);
            }
        } else if fname.ends_with(".rs") && fname != "fake.rs" {
            out.push(p);
        }
    }
}

/// The sources of the window's crates (ui, ctl, ctl_game), without their
/// probe binaries and the ui's scripted fake core.
fn window_sources() -> Vec<(String, String)> {
    let crates = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("..");
    let mut files = vec![];
    for c in ["ui", "ctl", "ctl_game"] {
        rs_files(&crates.join(c).join("src"), &mut files);
    }
    files.sort();
    files.iter().map(|p| (p.to_string_lossy().replace('\\', "/"), read(p))).collect()
}

/// The call sites whose name is not a string literal, each with the rule
/// that reads its names: (file suffix, the call's text, the regex whose
/// first group is the name, the prefix put before it).
const DYNAMIC: &[(&str, &str, &str, &str)] = &[
    // the wrappers themselves: every caller passes a literal
    ("ctl_game/src/control.rs", "self.core.call(name", "", ""),
    ("ctl_game/src/lib.rs", "self.call(name", "", ""),
    // remix tables through a closure: get("remixlist.MODS")
    ("ui/src/remixpage.rs", "core.call(n", r#"\bget\(\s*"([a-z_]+(?:\.[A-Za-z_]+)+)""#, ""),
    // repair / rollback: format!("installer.{kind}") with job(v, "repair")
    ("ctl_game/src/v30.rs", "core.call_with(&name", r#"\bself\.job\(\s*v\s*,\s*"([a-z_]+)"\s*\)"#, "installer."),
];

/// Every core name the window's crates pass to `c(...)`, `call(...)` or
/// `call_with(...)`: literals (on the same line or the next), both arms of
/// `call(if x { "a" } else { "b" }, ...)`, and the names behind the
/// DYNAMIC sites. A call site with a computed name that DYNAMIC does not
/// list fails the scan, so a new one cannot slip past it.
fn window_call_names() -> (Vec<String>, Vec<String>) {
    let lit = regex::Regex::new(r#"\b(?:c|call|call_with)\(\s*"([a-z_]+(?:\.[A-Za-z_]+)+)""#).unwrap();
    let ifs = regex::Regex::new(
        r#"\b(?:c|call|call_with)\(\s*if\b[^{]*\{\s*"([a-z_]+(?:\.[A-Za-z_]+)+)"\s*\}\s*else\s*\{\s*"([a-z_]+(?:\.[A-Za-z_]+)+)"\s*\}"#,
    )
    .unwrap();
    // a call on a receiver whose first argument is not a literal
    let other = regex::Regex::new(r#"([A-Za-z_][A-Za-z_0-9.()]*)\.(c|call|call_with)\(\s*([^"\s)])"#).unwrap();
    let mut out = vec![];
    let mut unread = vec![];
    for (path, src) in window_sources() {
        out.extend(lit.captures_iter(&src).map(|c| c[1].to_string()));
        for c in ifs.captures_iter(&src) {
            out.push(c[1].to_string());
            out.push(c[2].to_string());
        }
        for c in other.captures_iter(&src) {
            let whole = c.get(0).unwrap();
            let after = &src[whole.end() - 1..];
            if after.starts_with("if ") || after.starts_with("if\n") {
                continue; // the if/else form, read above
            }
            // `T::BG.c()`-like colour calls take no argument
            let site = format!("{}.{}({}", &c[1], &c[2], after.split([',', ')']).next().unwrap_or(""));
            if c[2] == *"c" && !c[1].ends_with("self") && !c[1].ends_with("core") {
                continue;
            }
            match DYNAMIC.iter().find(|d| path.ends_with(d.0) && site.starts_with(d.1)) {
                Some(d) if !d.2.is_empty() => {
                    let re = regex::Regex::new(d.2).unwrap();
                    let got: Vec<String> = re.captures_iter(&src).map(|x| format!("{}{}", d.3, &x[1])).collect();
                    if got.is_empty() {
                        unread.push(format!("{path}: {site} (its rule found no name)"));
                    }
                    out.extend(got);
                }
                Some(_) => {}
                None => unread.push(format!("{path}: {site}")),
            }
        }
    }
    out.sort();
    out.dedup();
    (out, unread)
}

#[test]
fn every_window_call_name_is_registered() {
    let (names, unread) = window_call_names();
    assert!(unread.is_empty(), "call sites with a name the scan cannot read (add them to DYNAMIC): {unread:?}");
    // the scan reaches every crate and every form
    for must in [
        "installer.install",
        "openxr.cheeky_layers",
        "stream.add_game",
        "stream.remove_game",
        "remixlist.MODS",
        "installer.repair",
        "installer.rollback",
        "benchmark.request",
        "autopilot.plan",
    ] {
        assert!(names.iter().any(|n| n == must), "the scan missed {must}");
    }
    assert!(names.len() >= 140, "the scan found only {} names", names.len());
    let missing: Vec<&String> = names.iter().filter(|n| !answered(n)).collect();
    assert!(missing.is_empty(), "the window asks names the real backend does not register: {missing:?}");
}

/// Each V30 name has its own arm and sits in no other table. The ones that
/// read only are called (scratch folder, no network); the ones in V30_ACTS
/// act on the machine at once and are checked by their arm.
#[test]
fn every_v30_name_is_dispatched() {
    let src = include_str!("v30.rs");
    let arm = |n: &str| src.contains(&format!("\"{n}\" =>")) || src.contains(&format!("\"{n}\" |")) || src.contains(&format!("| \"{n}\" =>"));
    // the page's 3.0 names live in NAMES and are answered here
    for n in NAMES.iter().filter(|n| n.starts_with("benchmark.") || n.starts_with("probe.") || **n == "installer.repair") {
        assert!(arm(n), "{n} has no arm in v30.rs");
    }
    for n in V30_NAMES {
        assert!(arm(n), "{n} has no arm");
        assert!(!NAMES.contains(n) && !WINDOW_NAMES.contains(n), "{n} is in two tables");
    }
    for n in V30_ACTS {
        assert!(V30_NAMES.contains(n) || NAMES.contains(n), "{n} is not a registered name");
        assert!(arm(n), "{n} has no arm in v30.rs");
    }
    let dir = std::env::temp_dir().join(format!("dlss5-backend-v30test-{}", std::process::id()));
    let _ = std::fs::create_dir_all(&dir);
    let d = serde_json::json!(dir.to_string_lossy());
    let b = Backend { world: Box::new(NoLaunch), opener: Box::new(|_| false), ..Backend::live() };
    for n in V30_NAMES.iter().filter(|n| !V30_ACTS.contains(n)) {
        if matches!(*n, "autopilot.steam_running" | "autopilot.shortcut_files" | "gpu.amd_card" | "mirror.running_game" | "mirror.targets" | "stream.detect" | "openxr.cheeky_layers") {
            // read this machine; each answers its shape
            let r = b.dispatch(n, &[], &mut |_, _| Ok(serde_json::Value::Null));
            assert!(r.is_ok(), "{n}: {r:?}");
            continue;
        }
        if n.starts_with("prefs.") || *n == "benchmark.remember" || *n == "installer.remember_working" {
            continue; // these write the person's own settings / history
        }
        if let Err(e) = b.dispatch(n, std::slice::from_ref(&d), &mut |_, _| Ok(serde_json::Value::Null)) {
            assert!(!(e.cls == "LookupError" && e.msg.starts_with("backend:")), "{n} fell through: {}", e.msg);
        }
    }
    let nop = &mut |_: &str, _: Vec<serde_json::Value>| Ok(serde_json::Value::Null);
    // shapes the page reads
    let _ = b.dispatch("benchmark.cancel", std::slice::from_ref(&d), nop);
    let st = b.dispatch("benchmark.state", &[d.clone(), serde_json::Value::Null], nop).unwrap();
    assert_eq!(st[0], "none", "{st}");
    assert_eq!(st.as_array().unwrap().len(), 3);
    assert_eq!(b.dispatch("benchmark.available", &[serde_json::json!("feeder")], nop).unwrap(), serde_json::json!(dlss5_benchmark::available("feeder")));
    assert_eq!(b.dispatch("probe.read", &[d.clone(), serde_json::json!({"since": 0})], nop).unwrap(), serde_json::Value::Null);
    let g = serde_json::json!({"name": "T", "folder": dir.to_string_lossy(), "source": "Manual"});
    let up = b.dispatch("installer.game_updated", std::slice::from_ref(&g), nop).unwrap();
    assert!(up["offer"].is_boolean() && up["text"].is_string() && up["gone"].is_array(), "{up}");
    let co = b.dispatch("installer.crash_offer", std::slice::from_ref(&g), nop).unwrap();
    assert_eq!(co, serde_json::json!({"offer": false, "text": ""}));
    let rb = b.dispatch("installer.rollback_check", std::slice::from_ref(&g), nop).unwrap();
    assert_eq!(rb["ok"], false, "{rb}");
    assert!(rb["text"].is_string() && rb["missing"].is_array() && rb["versions"].is_object());
    let code = b.dispatch("setcode.encode", &[serde_json::json!("feeder"), serde_json::json!({})], nop).unwrap();
    let back = b.dispatch("setcode.decode", std::slice::from_ref(&code), nop).unwrap();
    assert_eq!(back[0], "feeder", "{code} -> {back}");
    let e = b.dispatch("setcode.decode", &[serde_json::json!("nope")], nop).unwrap_err();
    assert_eq!(e.cls, "CodeError");
    let e = b.dispatch("installer.repair", &[], nop).unwrap_err();
    assert_eq!(e.cls, "AttributeError");
    let e = b.dispatch("installer.rollback", std::slice::from_ref(&g), nop).unwrap_err();
    assert_eq!(e.cls, "InstallError", "{e:?}");
    let ws = b.dispatch("community.worked_settings", &[serde_json::json!({}), g.clone(), serde_json::json!("feeder")], nop).unwrap();
    assert_eq!(ws, serde_json::json!([{}, 0, 0]));
    assert!(b.dispatch("autopilot.playnite_action", std::slice::from_ref(&g), nop).unwrap().is_object());
    assert_eq!(b.dispatch("autopilot.launch_line", std::slice::from_ref(&g), nop).unwrap(), serde_json::json!(""));
    assert_eq!(b.dispatch("autopilot.probe_verdict", std::slice::from_ref(&g), nop).unwrap(), serde_json::Value::Null);
    let _ = std::fs::remove_dir_all(&dir);
}

/// The window passes the game's shared entry as the 6th argument; the
/// backend once dropped it (suggest, not suggest_with), so the egui page
/// never used the community point the Tk page uses. core/autotune.suggest
/// answers 50 with this entry and 85 without.
#[test]
fn autotune_suggest_uses_the_shared_entry() {
    let b = Backend::live();
    let m = serde_json::json!({"route": "feeder", "resolution": 100, "fps": 30.0, "model_ms": null,
                               "frames": 600, "source": "OptiScaler.log", "from_config": false});
    let entry = serde_json::json!({"measured": {"feeder": {"n": 5, "res": 50, "fps": 60.0}}});
    let ask = |e: serde_json::Value| {
        let args = [serde_json::json!([]), serde_json::json!(60), serde_json::json!(100), serde_json::json!("feeder"),
                    m.clone(), e];
        b.dispatch("autotune.suggest", &args, &mut |_, _| Ok(serde_json::Value::Null)).unwrap()
    };
    assert_eq!(ask(entry)["resolution"], 50);
    assert_eq!(ask(serde_json::Value::Null)["resolution"], 85);
}

/// installer.alternate_proxy / own_file_problem, gpu.list_adapters /
/// second_gpu_nr, community.untried_routes: what the GUI's ctl_game asks.
/// The expected values are core/'s answers to the same questions.
#[test]
fn gui_names_answer_as_core_does() {
    let b = Backend::live();
    let ask = |n: &str, args: Vec<serde_json::Value>| {
        b.dispatch(n, &args, &mut |_, _| Ok(serde_json::Value::Null)).unwrap_or_else(|e| panic!("{n}: {e:?}"))
    };
    let d = std::env::temp_dir().join(format!("dlss5-gui-names-{}", std::process::id()));
    std::fs::create_dir_all(&d).unwrap();
    std::fs::write(d.join("g.exe"), b"MZ").unwrap();
    std::fs::write(d.join("x.dll"), b"not a dll").unwrap();
    let ds = d.to_string_lossy().to_string();
    let g = serde_json::json!({"name": "T", "folder": ds, "exe": format!("{ds}\\g.exe"), "bitness": 64, "api": "DX11"});
    let x = format!("{ds}\\x.dll");
    assert_eq!(ask("installer.alternate_proxy", vec![g.clone()]), serde_json::json!(["", ""]));
    assert_eq!(ask("installer.own_file_problem", vec![serde_json::json!("nope"), serde_json::json!(x), g.clone(), serde_json::json!({})]),
               serde_json::json!("'nope' is not a component that can come from your own file."));
    assert_eq!(ask("installer.own_file_problem", vec![serde_json::json!("reshade"), serde_json::json!(x), g.clone(), serde_json::json!({})]),
               serde_json::json!("Your own ReShade DLL (ReShade64.dll or ReShade32.dll) is not a Windows binary \
                                  (Not a Windows executable (no MZ signature).): x.dll"));
    let a = ask("gpu.list_adapters", vec![]);
    assert!(a.is_array(), "{a}");
    let two = ask("gpu.second_gpu_nr", vec![a.clone()]);
    for k in ["possible", "state", "why", "adapters", "dlss_cards"] {
        assert!(two.get(k).is_some(), "second_gpu_nr lacks {k}: {two}");
    }
    assert_eq!(ask("gpu.second_gpu_nr", vec![serde_json::json!([])]),
               serde_json::json!({"possible": false, "state": "one_gpu", "why": "This PC has one GPU.", "adapters": 0, "dlss_cards": 0}));
    assert_eq!(ask("community.untried_routes", vec![serde_json::json!({}), g, serde_json::json!(["feeder", "optiscaler"]),
                                                     serde_json::json!(""), serde_json::json!("")]),
               serde_json::json!(["feeder", "optiscaler"]));
    let _ = std::fs::remove_dir_all(&d);
}
