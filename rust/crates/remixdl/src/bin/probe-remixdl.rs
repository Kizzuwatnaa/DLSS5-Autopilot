//! probe-remixdl: core/remixdl.py's questions, answered by the port, on the
//! fake network of dlss5_net::testkit and a scratch folder per question.
#![allow(clippy::result_large_err)]

use std::cell::RefCell;
use std::path::Path;

use dlss5_core::probe::{arg, serve};
use dlss5_core::py::err::PyResult;
use dlss5_core::py::path as pp;
use dlss5_net::testkit::{answer, fake_net, setup};
use dlss5_remixdl as rd;
use serde_json::{json, Value};

fn at(dir: &Path, rel: &str) -> String {
    let d = pp::pathlib_str(&dir.to_string_lossy());
    if rel.is_empty() {
        d
    } else {
        pp::pjoin(&d, &pp::pathlib_str(rel))
    }
}

fn main() {
    serve(|op, req| {
        let dir = setup(req);
        let (n, fake) = fake_net(req, &dir);
        let lines: RefCell<Vec<String>> = RefCell::new(Vec::new());
        let prog: RefCell<Vec<Value>> = RefCell::new(Vec::new());
        let mut cb = |s: &str| lines.borrow_mut().push(s.to_string());
        let g = at(&dir, arg(req, "game"));
        let r: PyResult<Value> = match op {
            "consts" => Ok(json!([rd::RECORD, rd::BACKUP_SUFFIX, rd::RUNTIME, rd::CONF])),
            "urlparse" => rd::urlparse(arg(req, "url")).map(|(a, b, c)| json!([a, b, c])),
            "repo_of" => rd::repo_of(arg(req, "url")).map(|v| json!(v)),
            "remix_root" => {
                let names: Vec<String> = req["names"]
                    .as_array()
                    .map(|a| a.iter().map(|x| x.as_str().unwrap_or("").to_string()).collect())
                    .unwrap_or_default();
                Ok(json!(rd::remix_root(&names)))
            }
            "inspect" => rd::inspect(Path::new(&at(&dir, arg(req, "zip")))).map(|(r, l)| json!([r, l])),
            "resolve" => rd::resolve(&n, arg(req, "url")).map(|f| f.to_json()),
            "install" => {
                let mut p = |a: Value, b: Value| prog.borrow_mut().push(json!([a, b]));
                let progress: Option<rd::Progress> = if req["progress"].as_bool() == Some(true) { Some(&mut p) } else { None };
                rd::install(&n, arg(req, "url"), &g, &mut cb, progress).map(|v| json!(v))
            }
            "installed" => rd::installed(&g).map(|v| json!(v)),
            "remove" => rd::remove(&g, &mut cb).map(|v| json!(v)),
            "human" => {
                let zero = json!(0);
                let v = if dlss5_core::py::val::truthy(&req["v"]) { &req["v"] } else { &zero };
                rd::human(v).map(|v| json!(v))
            }
            _ => return None,
        };
        let mut v = answer(&n, &fake, &dir, r);
        v["cb"] = json!(*lines.borrow());
        v["progress"] = json!(*prog.borrow());
        Some(v)
    });
}
