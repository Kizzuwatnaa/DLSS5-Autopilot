//! probe-community: core/community.py's questions, answered by the port.
//! Every answer is json.dumps of the result (a string), so ints of any
//! size, NaN and Infinity compare exactly; values come in as JSON text and
//! are read with json.loads' own model on both sides.
#![allow(clippy::result_large_err)]

use dlss5_core::probe::{err, ok, serve};
use dlss5_core::py::err::{PyErr, PyResult};
use dlss5_core::py::int::PyInt;
use dlss5_core::py::json::{self as pyjson, J};
use dlss5_dlss::community::{self as c, Game};
use dlss5_dlss::Exe;
use dlss5_net::testkit::{answer as net_answer, fake_net, setup};
use serde_json::Value;

fn opt<'a>(req: &'a Value, k: &str) -> Option<&'a str> {
    req[k].as_str()
}

fn st<'a>(req: &'a Value, k: &str) -> &'a str {
    req[k].as_str().unwrap_or("")
}

fn strs(v: &Value) -> Option<Vec<String>> {
    v.as_array().map(|a| a.iter().map(|x| x.as_str().unwrap_or("").to_string()).collect())
}

/// json.loads(req[k]) when it is text; None for null/absent.
fn jt(req: &Value, k: &str) -> PyResult<Option<J>> {
    match req[k].as_str() {
        Some(t) => pyjson::loads_py(t).map(Some),
        None => Ok(None),
    }
}

fn game(req: &Value) -> Game {
    let g = &req["game"];
    Game {
        exe: g["exe"].as_str().map(str::to_string),
        name: g["name"].as_str().map(str::to_string),
        api: g["api"].as_str().map(str::to_string),
    }
}

fn exe(req: &Value) -> Exe<'_> {
    match (opt(req, "exe"), opt(req, "exe_kind")) {
        (Some(e), Some("str")) => Exe::Str(e),
        (Some(e), _) => Exe::Path(e),
        (None, _) => Exe::None,
    }
}

fn js(v: &str) -> J {
    J::s(v)
}

fn list(v: Vec<J>) -> J {
    J::List(v)
}

fn strl(v: &[String]) -> J {
    list(v.iter().map(|s| js(s)).collect())
}

fn int_arg(req: &Value, k: &str) -> PyInt {
    PyInt::parse_str(st(req, k)).unwrap_or_else(|_| PyInt::zero())
}

fn data(req: &Value) -> PyResult<J> {
    Ok(jt(req, "data")?.unwrap_or(J::Null))
}

fn run(op: &str, req: &Value) -> Option<PyResult<J>> {
    let offer = strs(&req["offer"]);
    let offer = offer.as_deref();
    Some((|| -> PyResult<J> {
        Ok(match op {
            "route_name" => js(&c::route_name(st(req, "route"))),
            "game_class" => js(&c::game_class(opt(req, "api"), req["native"].as_bool().unwrap_or(false), st(req, "upscaler"))),
            "record" => {
                let result = jt(req, "result")?.unwrap_or(J::Null);
                let sm = jt(req, "gpu_sm")?.unwrap_or(J::Null);
                let measured = jt(req, "measured")?;
                c::record(
                    &game(req),
                    st(req, "route"),
                    &result,
                    st(req, "api"),
                    st(req, "build"),
                    &sm,
                    st(req, "gpu_name"),
                    st(req, "driver"),
                    st(req, "version"),
                    measured.as_ref(),
                    st(req, "said_by"),
                    st(req, "upscaler"),
                )?
            }
            "record_block" => {
                let measured = jt(req, "measured")?;
                let r = c::record(&game(req), st(req, "route"), &js("worked"), "", "", &J::Null, "", "", "", measured.as_ref(), st(req, "said_by"), st(req, "upscaler"))?;
                js(&c::block(&r)?)
            }
            "record_settings" => {
                let sm = jt(req, "gpu_sm")?.unwrap_or(J::Null);
                let measured = jt(req, "measured")?;
                let settings = jt(req, "settings")?;
                c::record_settings(
                    &game(req), st(req, "route"), &js("worked"), st(req, "api"), "", &sm, "", "", "",
                    measured.as_ref(), st(req, "said_by"), st(req, "upscaler"), settings.as_ref(),
                )?
            }
            "record_bench" => {
                let sm = jt(req, "gpu_sm")?.unwrap_or(J::Null);
                let settings = jt(req, "settings")?;
                let bench = jt(req, "bench")?;
                c::record_full(
                    &game(req), st(req, "route"), &js("worked"), st(req, "api"), "", &sm, st(req, "gpu_name"), "", "",
                    None, "", "", settings.as_ref(), bench.as_ref(),
                )?
            }
            "clean_bench" => c::clean_bench(jt(req, "raw")?.as_ref()),
            "bench_words" => js(&c::bench_words(jt(req, "raw")?.as_ref())),
            "bench_rows" => c::bench_rows(jt(req, "samples")?.as_ref()),
            "bench_consts" => list(vec![
                J::Int(PyInt::from_i64(c::BENCH_FPS.0)),
                J::Int(PyInt::from_i64(c::BENCH_FPS.1)),
                strl(&c::BENCH_KEYS.iter().map(|s| s.to_string()).collect::<Vec<_>>()),
                J::Int(PyInt::from_i64(c::MAX_BENCH_ROWS as i64)),
            ]),
            "clean_settings" => c::clean_settings(jt(req, "raw")?.as_ref()),
            "settings_of" => c::settings_of(&jt(req, "man")?.unwrap_or(J::Null), st(req, "route")),
            "page_settings" => c::page_settings(jt(req, "settings")?.as_ref(), st(req, "route")),
            "settings_row" => c::settings_row(jt(req, "sets")?.as_ref())?,
            "worked_settings" => {
                let (s, n, of) = c::worked_settings(&data(req)?, &game(req), st(req, "route"));
                list(vec![s, J::Int(n), J::Int(of)])
            }
            "untried_routes" => strl(&c::untried_routes(&data(req)?, &game(req), offer, st(req, "klass"), st(req, "driver"))?),
            "untried_note" => js(&c::untried_note(&data(req)?, &game(req), st(req, "route"))?),
            "said_verdict" => js(&c::said_verdict(opt(req, "body").unwrap_or(""))),
            "counts" => J::Bool(c::counts(&jt(req, "rec")?.unwrap_or(J::Null), st(req, "body"))?),
            "block" => js(&c::block(&jt(req, "rec")?.unwrap_or(J::Null))?),
            "parse" => c::parse(st(req, "text"))?.unwrap_or(J::Null),
            "for_game" => {
                let d = data(req)?;
                c::for_game(&d, &game(req))?.cloned().unwrap_or(J::Null)
            }
            "reports_for" => J::Int(c::reports_for(&data(req)?, exe(req))?),
            "advice" => {
                let e = jt(req, "entry")?;
                list(c::advice(e.as_ref(), st(req, "route"), st(req, "driver"))?.iter().map(|s| js(s)).collect())
            }
            "measured_note" => js(&c::measured_note(jt(req, "entry")?.as_ref(), st(req, "route"))?),
            "totals" => c::totals(&data(req)?)?,
            "rate" => {
                let (w, n) = c::rate(jt(req, "counts")?.as_ref())?;
                list(vec![J::Int(w), J::Int(n)])
            }
            "driver_bad" => js(&c::driver_bad(&data(req)?, st(req, "driver"), st(req, "route"))?),
            "driver_note" => js(&c::driver_note(&data(req)?, st(req, "driver"), st(req, "route"))?),
            "confidence" => J::Float(c::confidence(&int_arg(req, "w"), &int_arg(req, "n"))?),
            "ceiling" => J::Float(c::ceiling(&int_arg(req, "w"), &int_arg(req, "n"))?),
            "table" => c::table(&data(req)?, st(req, "name"), st(req, "key"))?,
            "driver_key" => list(c::driver_key(st(req, "v")).into_iter().map(J::Int).collect()),
            "class_counts" => c::class_counts(&data(req)?, st(req, "klass"))?,
            "class_pick" => {
                let (a, b) = c::class_pick(&data(req)?, st(req, "klass"), offer, st(req, "current"))?;
                list(vec![js(&a), js(&b)])
            }
            "class_words" => js(&c::class_words(st(req, "klass"))),
            "class_line" => js(&c::class_line(&data(req)?, st(req, "klass"), st(req, "route"), offer)?),
            "rank_routes" => list(
                c::rank_routes(&data(req)?, &game(req), offer, st(req, "klass"), st(req, "driver"))?
                    .into_iter()
                    .map(|(a, b)| list(vec![js(&a), js(&b)]))
                    .collect(),
            ),
            "next_route" => js(&c::next_route(&data(req)?, &game(req), st(req, "tried"), offer, st(req, "klass"))?),
            "issue_url" => js(&c::issue_url(&jt(req, "rec")?.unwrap_or(J::Null), st(req, "note"))?),
            "consts" => list(vec![
                js(c::FEED_URL),
                js(c::CACHE_NAME),
                js(c::PAGE_URL),
                J::Int(PyInt::from_i64(c::FRESH_SECONDS as i64)),
                J::Int(PyInt::from_i64(c::MIN_REPORTS)),
                J::Int(PyInt::from_i64(c::MIN_MEASURED)),
                js(c::MARKER),
                strl(&c::UPSCALER_CLASSES.iter().map(|s| s.to_string()).collect::<Vec<_>>()),
                J::Int(PyInt::from_i64(c::MIN_CLASS)),
                J::Int(PyInt::from_i64(c::MIN_DRIVER)),
                J::Int(PyInt::from_i64(c::MIN_SETTINGS)),
                strl(&c::SET_KEYS.iter().map(|s| s.to_string()).collect::<Vec<_>>()),
            ]),
            _ => return Err(PyErr::new("__unknown__", "")),
        })
    })())
}

fn dumped(r: PyResult<J>) -> Value {
    match r {
        Ok(j) => match pyjson::dumps(&j, None, true) {
            Ok(t) => ok(t),
            Err(cls) => err(cls),
        },
        Err(e) => err(&e.cls),
    }
}

fn main() {
    serve(|op, req| {
        match op {
            "fetch" | "cached" | "cached_twice" => {
                let dir = setup(req);
                let (n, fake) = fake_net(req, &dir);
                c::reset_cached();
                let r: PyResult<Value> = (|| -> PyResult<Value> {
                    let d = |j: J| -> PyResult<Value> {
                        Ok(Value::String(pyjson::dumps(&j, None, true).map_err(|e| PyErr::new(e, ""))?))
                    };
                    match op {
                        "fetch" => d(c::fetch(&n, req["force"].as_bool().unwrap_or(false))?),
                        "cached" => d(c::cached(&n)?),
                        _ => {
                            let first = c::cached(&n)?;
                            // rewrite the file, then put its mtime back
                            let p = dir.join("cache").join(c::CACHE_NAME);
                            let mt = std::fs::metadata(&p).and_then(|m| m.modified()).ok();
                            let _ = std::fs::write(&p, st(req, "rewrite"));
                            if let Some(t) = mt {
                                if let Ok(f) = std::fs::OpenOptions::new().write(true).open(&p) {
                                    let _ = f.set_modified(t);
                                }
                            }
                            let second = c::cached(&n)?;
                            Ok(serde_json::json!([d(first)?, d(second)?]))
                        }
                    }
                })();
                let mut v = net_answer(&n, &fake, &dir, r);
                if let Some(o) = v.as_object_mut() {
                    o.remove("msg");
                }
                Some(v)
            }
            _ => {
                let r = run(op, req)?;
                if matches!(&r, Err(e) if e.cls == "__unknown__") {
                    return None;
                }
                Some(dumped(r))
            }
        }
    });
}
