//! ui-pages: the real window (winapp, every page, the controllers on their
//! thread) over the fake backend, for captures and the real-event checks.
//!
//!   ui-pages --fixture F.json [--page dlss] [--script S.json] [--out DIR]
//!            [--scale 1.5] [--size 1880x990] [--pos 0,0] [--frozen]
//!            [--invert] [--report R.json] [--scratch DIR] [--calls C.json]
//!
//! Everything it writes goes to the scratch folder (LOCALAPPDATA, the
//! settings file and the log are moved there before anything starts), so
//! the person's own settings are never touched. The browser is never
//! opened (DLSS5_UI_NO_BROWSER). --script drives the window (drive.rs) and
//! closes it when the script ends; --report writes what passed and failed.

use std::sync::{Arc, Mutex};

use dlss5_ui::app::RunOptions;
use dlss5_ui::drive::Driver;
use dlss5_ui::winapp::{self, Opts};
use serde_json::{json, Value};

fn arg(args: &[String], k: &str) -> Option<String> {
    args.iter().position(|a| a == k).and_then(|i| args.get(i + 1)).cloned()
}

fn pair(s: &str, sep: char) -> Option<(f32, f32)> {
    let (a, b) = s.split_once(sep)?;
    Some((a.trim().parse().ok()?, b.trim().parse().ok()?))
}

/// A fixture file; "%TEMP%" in its text is this machine's temp folder (JSON-escaped),
/// so a checked-in fixture carries no user name.
fn read(p: &str) -> Value {
    let tmp = std::env::temp_dir().to_string_lossy().trim_end_matches(['\\', '/']).to_string();
    let esc = serde_json::to_string(&tmp).unwrap_or_default();
    let esc = esc.trim_matches('"').to_string();
    std::fs::read_to_string(p)
        .ok()
        .and_then(|t| serde_json::from_str(&t.replace("%TEMP%", &esc)).ok())
        .unwrap_or(Value::Null)
}

fn main() {
    let args: Vec<String> = std::env::args().skip(1).collect();
    let scratch = arg(&args, "--scratch")
        .map(std::path::PathBuf::from)
        .unwrap_or_else(|| std::env::temp_dir().join("dlss5-ui-pages"));
    let _ = std::fs::create_dir_all(&scratch);
    std::env::set_var("LOCALAPPDATA", &scratch);
    std::env::set_var("DLSS5_UI_NO_BROWSER", "1");
    std::env::set_var(dlss5_core::log::DIR_ENV, &scratch);
    dlss5_prefs::set_file(scratch.join("settings.json"));
    let fixture = arg(&args, "--fixture").map(|p| read(&p)).unwrap_or(json!({"answers": {}}));
    // prefs the fixture names are the window's own settings file too
    if let Some(p) = fixture.get("prefs").and_then(|p| p.as_object()) {
        for (k, v) in p {
            let _ = dlss5_prefs::set_(k, dlss5_core::py::json::from_serde(v));
        }
    }
    let stub = Arc::new(dlss5_ui::fake::Stub::from_json(&fixture));
    let run = RunOptions {
        scale: arg(&args, "--scale").and_then(|s| s.parse().ok()),
        size: arg(&args, "--size").and_then(|s| pair(&s, 'x')),
        pos: arg(&args, "--pos").and_then(|s| pair(&s, ',')),
        title: arg(&args, "--title"),
        no_persist: true,
        frozen_motion: args.iter().any(|a| a == "--frozen"),
    };
    let script = arg(&args, "--script").map(|p| read(&p));
    let steps = match &script {
        Some(Value::Array(l)) => Some(l.clone()),
        Some(Value::Object(o)) => o.get("steps").and_then(|s| s.as_array()).cloned(),
        _ => None,
    };
    let result: Arc<Mutex<Option<(Vec<String>, Vec<String>, bool)>>> = Arc::new(Mutex::new(None));
    let driver = steps.map(|steps| {
        let mut d = Driver::new(steps);
        d.out = arg(&args, "--out").map(std::path::PathBuf::from);
        d.fake = Some(stub.clone());
        d.invert = args.iter().any(|a| a == "--invert");
        let res = result.clone();
        let f: winapp::Driver = Box::new(move |shell, ctx, rt| {
            let go = d.frame(shell, ctx, rt);
            if !go || d.done {
                *res.lock().unwrap() = Some((d.passed.clone(), d.failures.clone(), d.done));
            }
            go
        });
        f
    });
    let opts = Opts {
        run,
        page: arg(&args, "--page"),
        quiet: true,
        auto_answer: if args.iter().any(|a| a == "--ask") { None } else { Some(false) },
        log_path: scratch.join("autopilot.log").to_string_lossy().into_owned(),
        cleaned: false,
    };
    let b: dlss5_ui::rt::Backends = (stub.clone(), stub.clone());
    let r = winapp::run(opts, b, driver);
    let mut code = if r.is_ok() { 0 } else { 2 };
    if let Some(p) = arg(&args, "--report") {
        let got = result.lock().unwrap().clone();
        let (passed, failed, done) = got.unwrap_or((vec![], vec!["the window closed before the script ended".into()], false));
        if !failed.is_empty() || !done {
            code = 1;
        }
        let _ = std::fs::write(&p, serde_json::to_string_pretty(&json!({"passed": passed, "failed": failed, "done": done})).unwrap());
    }
    if let Some(p) = arg(&args, "--calls") {
        let _ = std::fs::write(&p, serde_json::to_string_pretty(&Value::Array(stub.calls())).unwrap());
    }
    std::process::exit(code);
}
