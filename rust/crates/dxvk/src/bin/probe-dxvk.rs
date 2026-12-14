//! probe-dxvk: core/dxvk.py's questions, answered by the port.
#![allow(clippy::result_large_err)]

use std::path::{Path, PathBuf};

use dlss5_core::probe::{arg, ok, path, serve};
use dlss5_core::py::path as pypath;
use dlss5_dxvk as dxvk;
use dlss5_net::testkit::{answer, fake_net, setup};
use serde_json::{json, Value};

fn under(dir: &Path, rel: &str) -> PathBuf {
    PathBuf::from(pypath::pjoin(&dir.to_string_lossy(), rel))
}

fn opt_path(req: &Value, k: &str) -> Option<PathBuf> {
    req[k].as_str().map(dlss5_core::py::norm)
}

fn icacls(p: &Path, args: &[&str]) {
    let _ = std::process::Command::new("icacls").arg(p).args(args).output();
}

fn main() {
    serve(|op, req| {
        Some(match op {
            "consts" => ok(json!({
                "API": dxvk::API,
                "FILES_BY_API": dxvk::FILES_BY_API.iter().map(|(a, f)| json!([a, f])).collect::<Vec<_>>(),
                "FILES": dxvk::FILES,
                "ALL_FILES": dxvk::ALL_FILES,
                "NEEDS_DXVK": dxvk::NEEDS_DXVK.iter().map(|(a, f)| json!([a, f])).collect::<Vec<_>>(),
                "APIS": dxvk::APIS,
                "SOURCE_RENDERER": dxvk::SOURCE_RENDERER,
                "TARGET_DIRS": dxvk::TARGET_DIRS,
                "BACKUP_SUFFIX": dxvk::BACKUP_SUFFIX,
            })),
            "files_for" => ok(dxvk::files_for(arg(req, "api"))),
            "target_dir" => ok(dxvk::target_dir(&path(req, "dir"), req["x64"].as_bool().unwrap_or(false), arg(req, "api"))),
            "wanted" => ok(dxvk::wanted(opt_path(req, "exe").as_deref())),
            "logs_for" => ok(dxvk::logs_for(opt_path(req, "exe").as_deref())),
            "is_dxvk" => ok(dxvk::is_dxvk(&path(req, "path"))),
            "extract" | "resolve" | "install" => {
                let dir = setup(req);
                let (n, fake) = fake_net(req, &dir);
                let deny: Vec<PathBuf> = req["deny"]
                    .as_array()
                    .map(|a| a.iter().filter_map(|x| x.as_str()).map(|r| under(&dir, r)).collect())
                    .unwrap_or_default();
                for p in &deny {
                    icacls(p, &["/deny", "*S-1-1-0:(RD)"]);
                }
                let mut log: Vec<String> = Vec::new();
                let r = match op {
                    "extract" => dxvk::extract(&under(&dir, arg(req, "tgz")), arg(req, "suffix"), &under(&dir, arg(req, "dest")))
                        .map(|_| Value::Null),
                    "resolve" => dxvk::resolve(&n).map(|(a, b)| json!([a, b])),
                    _ => {
                        let mut f = |s: &str| log.push(s.to_string());
                        dxvk::install(&n, &under(&dir, arg(req, "game")), req["x64"].as_bool().unwrap_or(false), &mut f, arg(req, "api"))
                            .map(|(v, w)| json!([v, w]))
                    }
                };
                for p in &deny {
                    icacls(p, &["/reset"]);
                }
                let mut a = answer(&n, &fake, &dir, r);
                // zlib's own wording is not miniz's; the diff keeps the first words
                if a["err"] == "ReadError" && a["msg"].as_str().is_some_and(|m| m.starts_with("zlib error")) {
                    a["msg"] = json!("zlib error");
                }
                a["log"] = json!(log);
                a
            }
            _ => return None,
        })
    });
}
