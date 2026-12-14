//! probe-reengine: core/reengine.py's questions, answered by the port.

use dlss5_core::probe::{err, ok, path, serve};
use dlss5_reengine as re;

fn main() {
    serve(|op, req| {
        Some(match op {
            // Path(folder) of anything but a str raises TypeError
            "detected" if !req["folder"].is_string() => err("TypeError"),
            "detected" => ok(re::detected(&path(req, "folder"))),
            "message" => ok(re::message()),
            _ => return None,
        })
    });
}
