# dlss5-diagnose: hand-off

Port of core/diagnose (minus model.py = dlss5-diagnose-model) and of
core/reportout.py (rust/crates/reportout, dlss5-reportout).

## Conventions (keep them)

- Paths are `String`s in str(Path) form (`dlss5_core::py::path`); `crate::join`
  is `str(Path(a) / b)`, `crate::pname` is `Path(s).name`.
- The install record is a `Dict` (py::json's Python value model, read with
  `pj::loads`); `crate::g(man, "k")` is `man.get("k")`. Sighting records are
  `J` too. Values the probe cannot carry in JSON (NaN, 1e400) come as JSON
  TEXT in the request ("man", "at", "names", "seen", "graphics", "modules")
  and both sides json.loads them.
- Everything the Python reads from the machine goes through
  `crate::Machine` (lib.rs): `Real` is this PC, the probe's `Stub` answers
  from req["machine"], and `_tools/rustdiff/diagnose.py: patched()` patches
  the same seams on the Python side (the ones replay_report.machine()
  patches, plus wincrash.last_crash, prefs.installs, watch.inspect with
  Sighting fixtures, time.time).
- Patterns: `pat!` (evidence.rs) builds a LazyLock<Pat>; `$` without re.M
  is `\z` in the Rust text, `re.match` is `\A`, re.I literals go through
  `ci()` (lower-case input). Look-aheads are walked by hand
  (evidence::strip_ngx, routes::section, body::present_nonzero).
- Byte offsets are fine for slicing; anything Python measures with len() or
  slices by number is in characters (`crate::cut`, `clen`, `tail_chars`).
- Probe ops are "<module>.<function>"; a Report goes in as req["rep"]
  (findings [[level, title, detail]]) and comes back via rep_out.

## Status

| module | state | diff |
|---|---|---|
| layer.py | layer.rs | green |
| helper.py | helper.rs | green |
| process.py | process.rs | green |
| live.py | live.rs | green |
| evidence.py | evidence.rs + evidence2.rs (re-exported as evidence::*); pe._engine_default copied privately (pe_engine.rs) | green |
| routes.py | routes.rs | green |
| body.py | body.rs; issue_body takes dlss5_games::Game | green |
| chain.py | chain.rs | green; 185 reports replayed (analyse, answered, issue_body text) |
| __init__.py | nothing to port (re-exports; lib.rs `pub use model`) | - |
| reportout.py | rust/crates/reportout (own zip writer) | green, zips cross-read |

`python _tools/rust_diff.py diagnose` (with this machine's games): 0
differ; `reportout` 140, 0 differ. Mutations caught: a "Working." verdict
cut to "Working" (5 replays differ), a zip name changed (10 differ). The
replay also matches _tools/verdict_baseline.json on 184 of 185 (the 185th
gets ctl_game's crash override, which is window code, not diagnose).

## Divergences

- Report.route is a String (diagnose_model): a record whose "path" is not
  a str carries str() of it. The diff's rep_out does the same on the
  Python side.
- Rust's `\b` (Unicode word boundary) is used inside a few patterns where
  Python's re uses its own \w (HOOK_WORDS, FX_NAME, LogToFile, uplift's
  "s\b"): they differ only on the code points py::chars documents.

## Helpers to hoist into dlss5-core

- `localtime()`/`when()` (datetime.fromtimestamp + strftime "%d %b %H:%M",
  lib.rs) - compare has its own private localtime too.
- `pe_engine.rs`: make dlss5_core::pe::engine_default pub instead.
- ntpath relpath/commonpath (evidence2.rs).
- a zip writer (reportout's ZipOut): py::zip only reads.
- str.capitalize (evidence2.rs).

## Next

Nothing left in this phase. The window (core/ui) still calls the Python.
