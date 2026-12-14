//! probe-pe: core/pe.py's questions, answered by the port.

use dlss5_core::probe::{err, ok, path, serve};
use dlss5_core::{pe, py};

fn s(p: &std::path::Path) -> String {
    p.to_string_lossy().into_owned()
}

fn pe_err(e: pe::PeError) -> serde_json::Value {
    match e {
        pe::PeError::Pe(_) => err("PEError"),
        pe::PeError::BadManifest => err("TypeError"),
    }
}

fn main() {
    serve(|op, req| {
        let p = path(req, "path");
        Some(match op {
            "bitness" => pe::exe_bitness(&p).map(ok).unwrap_or_else(pe_err),
            "imports" => ok(pe::pe_imports(&p, false)),
            "imports_delay" => ok(pe::pe_imports(&p, true)),
            "detect" => pe::detect_api(&p).map(|(a, w)| ok([a, w])).unwrap_or_else(pe_err),
            "find" => ok(pe::find_game_exes(&p).iter().map(|x| s(x)).collect::<Vec<_>>()),
            "resolve" => pe::resolve_target(&p)
                .map(|(c, all)| ok((s(&c), all.iter().map(|x| s(x)).collect::<Vec<_>>())))
                .unwrap_or_else(pe_err),
            "agility_export" => ok(pe::agility_export(&p)),
            "agility_unmet" => ok(pe::agility_unmet(&p)),
            "file_version" => ok(pe::file_version(&p)),
            "launcher_like" => ok(pe::launcher_like(&p)),
            "looks_like_game" => ok(pe::looks_like_game(&p)),
            "real_exe_for" => ok(pe::real_exe_for(&p, None).map(|x| s(&x))),
            "norm" => ok(s(&py::norm(dlss5_core::probe::arg(req, "path")))),
            "cheeky" => {
                let names: Vec<String> = req["names"]
                    .as_array()
                    .map(|a| a.iter().filter_map(|x| x.as_str().map(String::from)).collect())
                    .unwrap_or_default();
                ok(serde_json::json!([
                    pe::cheeky_files(&p),
                    pe::cheeky_keep(&p),
                    pe::cheeky_nr(&p),
                    pe::cheeky_warning(&p),
                    pe::cheeky_refusal(&p, &names)
                ]))
            }
            _ => return None,
        })
    });
}
