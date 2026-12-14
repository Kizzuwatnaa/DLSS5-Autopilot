//! probe-sessioncard: core/sessioncard.py's questions, answered by the port.

use dlss5_core::probe::{err, ok, serve};
use dlss5_sessioncard as sc;

fn main() {
    serve(|op, req| {
        Some(match op {
            "stat_line" => sc::stat_line(&req["m"]).map(ok).unwrap_or_else(err),
            "state_of" => sc::state_of(&req["result"]).map(ok).unwrap_or_else(err),
            "build" => sc::build(&req["result"], &req["entry"], &req["measured"], &req["running"])
                .map(ok)
                .unwrap_or_else(err),
            _ => return None,
        })
    });
}
