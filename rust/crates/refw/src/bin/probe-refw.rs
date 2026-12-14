//! probe-refw: core/refw.py's questions, answered by the port.
#![allow(clippy::result_large_err)] // PyErr is a whole Python exception: class, text, chain

use std::path::PathBuf;

use dlss5_core::probe::{arg, serve};
use dlss5_net::testkit::{answer, fake_net, setup};
use serde_json::json;

fn main() {
    serve(|op, req| {
        let dir = setup(req);
        let (n, fake) = fake_net(req, &dir);
        let r = match op {
            "resolve" => dlss5_refw::resolve(&n).map(|x| json!(x)),
            "is_reframework" => Ok(json!(dlss5_refw::is_reframework(&PathBuf::from(arg(req, "path"))))),
            "install" => {
                let mut lines: Vec<String> = Vec::new();
                let exe_dir = dir.join(arg(req, "exe_dir"));
                let r = dlss5_refw::install(&n, &exe_dir, &mut |l: &str| lines.push(l.to_string()));
                r.map(|w| json!([w, lines]))
            }
            _ => return None,
        };
        Some(answer(&n, &fake, &dir, r))
    });
}
