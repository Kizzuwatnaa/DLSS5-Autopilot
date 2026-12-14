//! ui-real: the shipped window (winapp over dlss5-backend on this machine,
//! as dlss5-autopilot opens it) driven by a drive.rs script, for captures
//! and measurements of the real program.
//!
//!   ui-real [--script S.json] [--out DIR] [--report R.json]
//!           [--scale 1.0] [--size 1400x900] [--pos 10,10] [--frozen] [--first-frame F]
//!
//! The caller points LOCALAPPDATA and APPDATA at a scratch folder first:
//! settings, the library, caches and the log land there. The store scan
//! still reads this machine's real libraries (read-only). The browser never
//! opens (DLSS5_UI_NO_BROWSER) and every question the window asks is
//! answered "no" unless the script says otherwise ({"answer": null}).
//! --first-frame writes the milliseconds from process start to the first
//! drawn frame into F.

use std::sync::{Arc, Mutex};
use std::time::Instant;

use dlss5_ui::app::RunOptions;
use dlss5_ui::drive::Driver;
use dlss5_ui::winapp::{self, Opts};
use serde_json::{json, Value};

/// (passed, failed, done)
type Outcome = Arc<Mutex<Option<(Vec<String>, Vec<String>, bool)>>>;

fn arg(args: &[String], k: &str) -> Option<String> {
    args.iter().position(|a| a == k).and_then(|i| args.get(i + 1)).cloned()
}

fn pair(s: &str, sep: char) -> Option<(f32, f32)> {
    let (a, b) = s.split_once(sep)?;
    Some((a.trim().parse().ok()?, b.trim().parse().ok()?))
}

fn main() {
    let t0 = Instant::now();
    let args: Vec<String> = std::env::args().skip(1).collect();
    std::env::set_var("DLSS5_UI_NO_BROWSER", "1");
    dlss5_ui::art::set_fetcher(Some(Arc::new(dlss5_net::fetch::Http::default())));
    let back = Arc::new(dlss5_backend::Backend {
        visual: Some(Arc::new(dlss5_ui::visual::Visual)),
        opener: Box::new(dlss5_backend::shell_open),
        ..dlss5_backend::Backend::live()
    });
    let run = RunOptions {
        scale: arg(&args, "--scale").and_then(|s| s.parse().ok()),
        size: arg(&args, "--size").and_then(|s| pair(&s, 'x')),
        pos: arg(&args, "--pos").and_then(|s| pair(&s, ',')),
        title: None,
        no_persist: true,
        frozen_motion: args.iter().any(|a| a == "--frozen"),
    };
    let steps = arg(&args, "--script")
        .and_then(|p| std::fs::read_to_string(p).ok())
        .and_then(|t| serde_json::from_str::<Value>(&t).ok())
        .and_then(|v| match v {
            Value::Array(l) => Some(l),
            Value::Object(o) => o.get("steps").and_then(|s| s.as_array()).cloned(),
            _ => None,
        });
    let first = arg(&args, "--first-frame");
    let result: Outcome = Arc::new(Mutex::new(None));
    let mut d = steps.map(|s| {
        let mut d = Driver::new(s);
        d.out = arg(&args, "--out").map(std::path::PathBuf::from);
        d.timeout = std::time::Duration::from_secs(900);
        d
    });
    let res = result.clone();
    let mut said_first = false;
    let f: winapp::Driver = Box::new(move |shell, ctx, rt| {
        if !said_first {
            said_first = true;
            if let Some(p) = &first {
                let _ = std::fs::write(p, format!("{}", t0.elapsed().as_millis()));
            }
        }
        let Some(d) = d.as_mut() else { return true };
        let go = d.frame(shell, ctx, rt);
        if !go || d.done {
            *res.lock().unwrap() = Some((d.passed.clone(), d.failures.clone(), d.done));
        }
        go
    });
    let opts = Opts {
        run,
        page: None,
        quiet: false,
        auto_answer: Some(false),
        log_path: dlss5_core::log::path().to_string_lossy().into_owned(),
        cleaned: false,
    };
    let b: dlss5_ui::rt::Backends = (back.clone(), back);
    let r = winapp::run(opts, b, Some(f));
    let mut code = if r.is_ok() { 0 } else { 2 };
    if let Some(p) = arg(&args, "--report") {
        let got = result.lock().unwrap().clone();
        let (passed, failed, done) = got.unwrap_or((vec![], vec!["the window closed before the script ended".into()], false));
        if !failed.is_empty() || !done {
            code = 1;
        }
        let _ = std::fs::write(&p, serde_json::to_string_pretty(&json!({"passed": passed, "failed": failed, "done": done})).unwrap());
    }
    std::process::exit(code);
}
