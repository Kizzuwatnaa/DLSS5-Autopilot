#![recursion_limit = "512"]
#![allow(clippy::result_large_err)]
//! probe-backend: the window controllers' scripts (the questions of
//! _tools/rustdiff/ctl_game.py and ctl.py) played against the REAL backend.
//!
//! Each question runs in a child process of its own, so no crate's static
//! state carries from one question to the next, with LOCALAPPDATA, APPDATA
//! and USERPROFILE inside the question's side folder (prepared by the
//! Python side from one template). The answer is the run's record plus
//! every file left in the side folder, each spelling of it "{side}".

use std::io::{BufRead, Read, Write};
use std::path::Path;
use std::sync::Arc;

use serde_json::{json, Value as V};

mod ctlrun;
mod game;
mod world;

const MARK: &str = "dlss5-rustdiff-backend";

fn tree_into(root: &Path, d: &Path, out: &mut Vec<(String, i64, String)>) {
    let Ok(rd) = std::fs::read_dir(d) else { return };
    for e in rd.flatten() {
        let p = e.path();
        let rel = p.strip_prefix(root).unwrap_or(&p).to_string_lossy().replace('\\', "/");
        if p.is_dir() {
            out.push((format!("{rel}/"), -1, String::new()));
            tree_into(root, &p, out);
        } else if rel.starts_with("lad/dlss5-autopilot/cache/") {
            // the download cache's archives by size only
            out.push((rel, std::fs::metadata(&p).map(|m| m.len() as i64).unwrap_or(0), String::new()));
        } else {
            match std::fs::read(&p) {
                Ok(b) if b.len() >= 24 && b.starts_with(b"\x89PNG\r\n\x1a\n") => {
                    // a picture by its pixel size: two encoders and font
                    // engines never agree on the bytes
                    let be = |i: usize| u32::from_be_bytes([b[i], b[i + 1], b[i + 2], b[i + 3]]);
                    out.push((rel, -2, format!("png {}x{}", be(16), be(20))))
                }
                Ok(b) => {
                    let n = b.len() as i64;
                    let mut b = b;
                    for s in spellings(&root.to_string_lossy()) {
                        b = bytes_replace(&b, s.as_bytes(), b"{side}");
                    }
                    let b = stamps_marked(&b);
                    out.push((rel, n, dlss5_core::py::hashlib::sha1_hexdigest(&b)[..16].to_string()))
                }
                Err(_) => out.push((rel, std::fs::metadata(&p).map(|m| m.len() as i64).unwrap_or(0), "locked".into())),
            }
        }
    }
}

/// Every folder and file under root: [rel, size (-1 a folder), sha1[:16]].
fn tree(root: &Path) -> V {
    let mut out = Vec::new();
    tree_into(root, root, &mut out);
    out.sort();
    json!(out.into_iter().map(|(a, b, c)| json!([a, b, c])).collect::<Vec<_>>())
}

fn side_of(req: &V) -> Option<String> {
    let s = req["side_rs"].as_str()?;
    (s.contains(MARK) && Path::new(s).is_dir()).then(|| s.to_string())
}

fn stamp_re() -> &'static regex::Regex {
    static R: std::sync::OnceLock<regex::Regex> = std::sync::OnceLock::new();
    // no look-behind in the regex crate: a non-digit (or the start) before it
    R.get_or_init(|| regex::Regex::new(r"(?:^|\D)(\d{8}T\d{6}Z)").unwrap())
}

/// 20261213T173106Z as seconds since 1970 (UTC).
fn stamp_epoch(s: &str) -> f64 {
    let n = |a: usize, b: usize| s[a..b].parse::<i64>().unwrap_or(0);
    let (y, mo, d) = (n(0, 4), n(4, 6), n(6, 8));
    let (y2, m2) = if mo <= 2 { (y - 1, mo + 9) } else { (y, mo - 3) };
    let era = y2.div_euclid(400);
    let yoe = y2 - era * 400;
    let doy = (153 * m2 + 2) / 5 + d - 1;
    let doe = yoe * 365 + yoe / 4 - yoe / 100 + doy;
    let days = era * 146097 + doe - 719468;
    (days * 86400 + n(9, 11) * 3600 + n(11, 13) * 60 + n(13, 15)) as f64
}

/// A stamp written during the run (a record's mtime) as "<now>": each side
/// writes it at its own moment.
fn now_marked(x: V, now: f64) -> V {
    match x {
        V::Number(n) if (n.as_f64().unwrap_or(0.0) - now).abs() < 3600.0 => json!("<now>"),
        V::String(s) if stamp_re().is_match(&s) => {
            // sharecard's file names: game-card-20261213T173106Z.png, the real clock
            let out = stamp_re().replace_all(&s, |c: &regex::Captures| {
                let (all, m) = (&c[0], &c[1]);
                let lead = &all[..all.len() - m.len()];
                if (stamp_epoch(m) - now).abs() < 3600.0 { format!("{lead}<now>") } else { all.to_string() }
            });
            V::String(out.into_owned())
        }
        V::String(s) if s.starts_with("Traceback (most recent call last):\n") => {
            // a traceback's frames are not the port's: its last line
            json!(format!("{}\n", s.trim().lines().last().unwrap_or("")))
        }
        V::Array(l) => V::Array(l.into_iter().map(|v| now_marked(v, now)).collect()),
        V::Object(o) => V::Object(o.into_iter().map(|(k, v)| (k, now_marked(v, now))).collect()),
        o => o,
    }
}

/// The answer with the side folder spelled "{side}".
fn leave(a: V, root: &str) -> V {
    let now = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map(|d| d.as_secs_f64()).unwrap_or(0.0);
    // on the values, not the text: serde_json's parser can round a float's
    // last digit, so the answer is never printed and read back
    let sp = spellings(root);
    fn walk(x: V, sp: &[String]) -> V {
        match x {
            V::String(mut s) => {
                for p in sp {
                    s = s.replace(p.as_str(), "{side}");
                }
                V::String(s)
            }
            V::Array(l) => V::Array(l.into_iter().map(|v| walk(v, sp)).collect()),
            V::Object(o) => V::Object(
                o.into_iter()
                    .map(|(mut k, v)| {
                        for p in sp {
                            k = k.replace(p.as_str(), "{side}");
                        }
                        (k, walk(v, sp))
                    })
                    .collect(),
            ),
            o => o,
        }
    }
    walk(now_marked(a, now), &sp)
}

/// The side folder as text can hold it: as is, lower-cased, and each with
/// its backslashes doubled (a JSON file's own escaping), longest first.
fn spellings(root: &str) -> Vec<String> {
    let mut out = vec![];
    for s in [root.to_string(), root.to_lowercase()] {
        out.push(s.replace('\\', "\\\\"));
        out.push(s);
    }
    out
}

/// A file's own clock readings (a profile's "saved", an autotune row's
/// "at") as <now>: each side writes them at its own second.
fn stamps_marked(b: &[u8]) -> Vec<u8> {
    use regex::bytes::Regex;
    let now = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map(|d| d.as_secs_f64()).unwrap_or(0.0);
    let iso = Regex::new(r"\d{4}-\d\d-\d\dT\d\d:\d\d:\d\d").unwrap();
    let b = iso.replace_all(b, &b"<now>"[..]).into_owned();
    let epoch = Regex::new(r"\b1\d{9}(?:\.\d+)?\b").unwrap();
    epoch
        .replace_all(&b, |c: &regex::bytes::Captures| {
            let v: f64 = std::str::from_utf8(&c[0]).ok().and_then(|s| s.parse().ok()).unwrap_or(0.0);
            if (v - now).abs() < 3600.0 { b"<now>".to_vec() } else { c[0].to_vec() }
        })
        .into_owned()
}

fn bytes_replace(b: &[u8], pat: &[u8], with: &[u8]) -> Vec<u8> {
    let mut out = Vec::with_capacity(b.len());
    let mut i = 0;
    while i < b.len() {
        if !pat.is_empty() && b[i..].starts_with(pat) {
            out.extend_from_slice(with);
            i += pat.len();
        } else {
            out.push(b[i]);
            i += 1;
        }
    }
    out
}

/// The child: one question, in this process's fresh world.
fn one() -> V {
    let mut line = String::new();
    let _ = std::io::stdin().read_to_string(&mut line);
    let req: V = match serde_json::from_str(&line) {
        Ok(v) => v,
        Err(_) => return json!({"err": "bad request"}),
    };
    let Some(side) = side_of(&req) else { return json!({"err": "no side folder"}) };
    // "{side}" in the question is this side's folder
    let esc = side.replace('\\', "\\\\");
    let mut req: V = serde_json::from_str(&line.replace("{side}", &esc)).unwrap_or(V::Null);
    req["side"] = json!(side);
    let lad = std::env::var("LOCALAPPDATA").unwrap_or_default();
    if !world::inside(&side, &lad) {
        return json!({"err": "LOCALAPPDATA is not in the side folder"});
    }
    let ctx = world::Ctx { req: Arc::new(req.clone()), depth: Default::default() };
    ctx.enter();
    let run = match req["op"].as_str() {
        Some("script") => game::run(&req, ctx.clone()),
        Some("ctl") => ctlrun::run(&req, ctx.clone()),
        _ => return json!({"err": "unknown op"}),
    };
    let a = json!({"ok": {"run": run, "files": tree(Path::new(&side))}});
    leave(a, &side)
}

fn ask_child(me: &Path, line: &str) -> String {
    let req: V = serde_json::from_str(line).unwrap_or(V::Null);
    let Some(side) = side_of(&req) else { return json!({"err": "no side folder"}).to_string() };
    let child = std::process::Command::new(me)
        .env("DLSS5_BACKEND_ONE", "1")
        .env("LOCALAPPDATA", format!("{side}\\lad"))
        .env("APPDATA", format!("{side}\\appdata"))
        .env("USERPROFILE", format!("{side}\\home"))
        .stdin(std::process::Stdio::piped())
        .stdout(std::process::Stdio::piped())
        .spawn();
    let Ok(mut child) = child else { return json!({"err": "could not start the child"}).to_string() };
    if let Some(mut i) = child.stdin.take() {
        let _ = i.write_all(line.as_bytes());
    }
    let reader = child.stdout.take().map(|mut o| {
        std::thread::spawn(move || {
            let mut s = String::new();
            let _ = o.read_to_string(&mut s);
            s
        })
    });
    // a question that hangs is an answer too, not a stuck diff
    let deadline = std::time::Instant::now() + std::time::Duration::from_secs(180);
    loop {
        match child.try_wait() {
            Ok(Some(_)) => break,
            Ok(None) if std::time::Instant::now() < deadline => std::thread::sleep(std::time::Duration::from_millis(20)),
            _ => {
                let _ = child.kill();
                let _ = child.wait();
                return json!({"err": "Timeout"}).to_string();
            }
        }
    }
    let out = reader.and_then(|r| r.join().ok()).unwrap_or_default();
    // passed on as printed: reading it back could round a float
    match serde_json::from_str::<V>(out.trim()) {
        Ok(_) => out.trim().to_string(),
        Err(_) => json!({"err": "ProbeDied", "out": out.chars().take(400).collect::<String>()}).to_string(),
    }
}

fn main() {
    if std::env::var_os("DLSS5_BACKEND_ONE").is_some() {
        let a = one();
        println!("{a}");
        return;
    }
    let me = std::env::current_exe().expect("own path");
    let stdin = std::io::stdin();
    let mut out = std::io::stdout();
    for line in stdin.lock().lines() {
        let Ok(line) = line else { break };
        if line.trim().is_empty() {
            continue;
        }
        let a = ask_child(&me, &line);
        let _ = writeln!(out, "{a}");
        let _ = out.flush();
    }
}
