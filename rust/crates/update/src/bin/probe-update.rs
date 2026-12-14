//! probe-update: core/update.py's questions, answered by the port.
#![allow(clippy::result_large_err)] // PyErr is a whole Python exception: class, text, chain

use dlss5_core::probe::serve;
use dlss5_net::testkit::{answer, fake_net, setup};
use dlss5_update::{check, check_rs, parse};
use regex::Regex;
use serde_json::{json, Value};

fn main() {
    let stamp = Regex::new(r#"("update_checked_at(?:_rs)?": )[0-9.e+\-]+"#).unwrap();
    serve(|op, req| {
        let dir = setup(req);
        let (n, fake) = fake_net(req, &dir);
        dlss5_prefs::set_file(dir.join("settings.json"));
        dlss5_prefs::reset_good();
        let f2 = fake.clone();
        dlss5_prefs::set_sleep(Some(Box::new(move |s| dlss5_net::fetch::Fetcher::sleep(&f2, s))));
        let r = match op {
            "parse" => parse(&req["v"]).map(|v| json!(v)),
            "check" => Ok(json!(check(&n, req["force"].as_bool().unwrap_or(false)))),
            "check_rs" => Ok(json!(check_rs(&n, req["force"].as_bool().unwrap_or(false)))),
            _ => return None,
        };
        let mut v = answer(&n, &fake, &dir, r);
        // the time stamp changes from run to run: names only, and the
        // settings text with the stamp blanked
        let names: Vec<Value> = v["files"].as_array().map(|a| a.iter().map(|x| x[0].clone()).collect()).unwrap_or_default();
        v["files"] = json!(names);
        v["settings"] = match std::fs::read(dir.join("settings.json")).ok().filter(|_| !dir.as_os_str().is_empty()).ok_or(()) {
            Ok(b) => json!(stamp.replace_all(&String::from_utf8_lossy(&b), "${1}T").into_owned()),
            Err(_) => Value::Null,
        };
        Some(v)
    });
}
