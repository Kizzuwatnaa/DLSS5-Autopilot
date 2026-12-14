# Fix round (2026-11-28)

Every PORTING.md finding fixed in the port, core/ untouched. Mechanism:
_tools/rust_diff.py reports "N differ, M fixed-as-expected"; a module
declares FIXED (proof fixtures, core/'s and the port's answers both
literal; rustdiff.load_fixed reads recorded ones from rustdiff/fixed/<m>.json)
and py_fixed(req) (the Python twin of the fix, applied in the diff only).
`--dump=FILE` writes every differ for labelling. Shared fix helpers:
rust/crates/core/src/fixes.rs. Entries: PORTING.md "Fixed in the port".

## Done
- every module but backend: full run with this machine's 19 game folders,
  364141 questions; the 26 differ it found (diagnose 22: watch-at spread
  into evidence.opti_sighting; games 4: pe-files seen through enrich) are
  fixed / recorded, and those modules re-run 0 differ
- installer: 18543 questions, 0 differ, 197 fixed-as-expected (two dumps
  identical); backend: 15 recorded proofs
- clippy --workspace --all-targets: 0 errors; cargo test --workspace --lib:
  all pass (incl. installer denied_folder_is_refused_fast, core fixes)
- ui checks.py 61 checks, 0 bad; ticktext 0 missing
- PORTING.md: Findings -> "Fixed in the port"; deferred / not reproduced
  kept under Findings
- _tools/rustdiff/*.py and fixed/*.json escaped to ASCII

- backend (game folders): 1784 questions, 0 differ, 15 fixed-as-expected
- mutation: wincrash-hang reverted -> 232 differ; restored -> 0

## Next
- the owner: whether to patch core/ the same way (each twin in
  _tools/rustdiff/<m>.py is the Python form of its fix); the deferred
  pe d3d9 rescue needs the 185-report replay first
