//! probe-verdicts: core/verdicts.py's questions, answered by the port.

use dlss5_core::probe::{ok, serve};
use dlss5_verdicts as v;

fn main() {
    serve(|op, req| {
        let t = v::text_of(&req["verdict"]);
        Some(match op {
            "stage" => ok(v::stage(&t)),
            "not_a_route" => ok(v::not_a_route(&t)),
            "route_failed" => ok(v::route_failed(&t)),
            "why_next" => ok(v::why_next(&t, &dlss5_core::py::val::str_of(&req["route"]))),
            "outcome" => ok(v::outcome(&t)),
            "tables" => ok(serde_json::json!({
                "chain": v::CHAIN, "route_failed": v::ROUTE_FAILED,
                "not_a_route": v::NOT_A_ROUTE, "retired": v::RETIRED, "unseen": v::UNSEEN})),
            _ => return None,
        })
    });
}
