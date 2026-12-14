# Porting core/ to Rust

The tool moves to Rust one module at a time, from the bottom of core/'s
import graph up. Until the last module lands the shipping build stays
Python; nothing here changes what users run.

## Layout

    rust/crates/core         dlss5-core: py (Python behaviours), winreg (+ store),
                             testkit, log, probe, pe
    rust/crates/<module>     dlss5-<module>: one crate per ported core/ module
      src/lib.rs             the port
      src/bin/probe-<module>.rs
    _tools/rustdiff/<module>.py   the questions for that module
    _tools/rust_diff.py           runs them: python _tools/rust_diff.py <module>

One crate per module so a module that does not build stops nobody else.
A crate depends on dlss5-core and on the crates of the modules its Python
twin imports.

## Done means equal

A module is ported when `python _tools/rust_diff.py <module>` reports 0
differ on:

- fixtures: hand-built inputs in the scratch folder `requests()` is given,
  one for every branch of every function, plus hostile ones (wrong JSON
  types, truncated files, wrong encodings, empty, huge, unicode names);
- this machine's game folders, where the module reads folders.

Before trusting a 0, make the diff fail once: feed a mutated answer and
see it caught. A harness that cannot fail proves nothing.

## The rules

1. Same answer, same order, same text. Every user-facing string is copied
   byte for byte; the diagnosis and the reports read them.
2. Python semantics, not Rust defaults. Every Python behaviour has one
   copy, in dlss5-core's `py` (see py/mod.rs for the list); a crate
   needing a new one adds it there, not beside itself. `py` has str.strip/isspace/
   splitlines, Path.parts/parents/stem/suffix, Windows path order. Watch:
   - str.lower() is Unicode; bytes.lower() is ASCII only
   - `in` on a string is a substring test
   - dict order is insertion order; set order is not observable
   - sorted(..., reverse=True) is stable
   - WindowsPath == and sorting ignore case
   - read_text() turns \r\n and \r into \n
   - an exception the Python does not catch is an answer too: return the
     class name in {"err": ...} and make the port fail the same way
3. Copy the comments that explain WHY a rule exists (they carry the issue
   numbers). Do not copy comments that narrate the code.
4. No Turkish characters in source. Non-ASCII test data goes in as
   escapes (backslash-u00f6, not the letter).
5. Do not edit core/ or the Python tests while porting. A Python bug found
   on the way goes in the Findings list below with the issue it would
   cause; it is fixed in Python (and the port) as its own change.
6. Deliberate differences are listed under Divergences with the reason.
   There should be almost none.
7. Windows calls go through windows-sys. No new dependency without a line
   here saying why:
   - ureq 2 + rustls 0.23 (ring) + rustls-native-certs + webpki-roots:
     one root store = Windows store + Mozilla bundle, the same union as
     net.ssl_context() (#54); rustls errors are typed, so untrusted()
     can still branch on the reason (#175). schannel cannot add a bundle
     and words its errors in the local language.
   - sha2 (hash pins); flate2 + crc32fast (zip extraction, py::zip in
     dlss5-core; crc32fast is also setcode's check, zlib.crc32's twin).
   - image 0.25 (png only) + skrifa 0.44 (dlss5-sharecard): the share
     card's PNG in and out, and the font outlines for its words. Both were
     already in the lock through eframe/epaint; the glyph rasteriser
     (sharecard/src/glyphs.rs) is ours, ~150 lines.
8. No network in a probe. Downloads are diffed on their parsing and
   decisions, fed recorded responses.

## Order

From `python` import-graph levels (level 0 imports nothing of ours):

1. foundation: prefs, log, verdicts, anticheat, wincrash, feedcfg,
   reengine, remix, remixlist, reshade_ini, autotune, sessioncard, gpu,
   gpupref, net + sources (a cycle; one crate), refw, update, compare
2. detection: pe (done), games + emulators (a cycle), vulkan, dxvk,
   openxr, watch, covers, library, selfupdate, child
3. components: optiscaler, remixdl, mfg, ownfg, dlss, installer,
   components, profiles, dlssupdate, community, video, lookout, autopilot
4. diagnose (model, layer, evidence, helper, process, live, routes, body,
   chain) - checked by replaying the 185 reports through both
5. the window
6. the switch: release.yml builds the Rust exe
   - upload it as its own asset, DLSS5-Autopilot-rs.exe (a bare .exe,
     never a .zip: every Python copy takes the first .zip of a release,
     and falls back to the first .exe only when there is none), and add
     its line to SHA256SUMS.txt (`sha256sum ... DLSS5-Autopilot-rs.exe`;
     Python's _expected_hash matches by endswith("dlss5-autopilot.exe"),
     which this name does not end with) and to the provenance attestation.
     The Rust build's check_rs/fetch_rs read only that asset (Divergences).
   - from 3.0 the release zip holds the Rust build as dlss5-autopilot.exe
     and SHA256SUMS.txt lists that path (out/dlss5-autopilot.exe) as the
     only line ending "dlss5-autopilot.exe", so every Python copy (2.1.1
     included) updates to the Rust build; the Python build is not published
     (one program per release, owner 2026-12-13). Proven
     2026-12-13 with 2.1.1's own selfupdate against a local 3.0-shaped
     release: it fetched the Rust exe, the swap started it, and it read the
     2.1.1 settings, install record and backup.
   - status 2026-11-28: wired, not committed, not run on GitHub yet (see
     "Phase 6" below).

## Status

| module | crate | diff |
|---|---|---|
| pe | core | 2343 questions, 0 differ, mutation caught (2026-12-13, amd route exclusions) |
| log | core | file format by hand; no probe |
| wincrash | wincrash | 47106 questions, 0 differ, mutation caught (2026-11-26); still shells out to powershell like the Python |
| remix | remix | 4104 questions, 0 differ, mutation caught (2026-11-26) |
| remixlist | remixlist | 374 questions, 0 differ, mutation caught (2026-11-26) |
| verdicts | verdicts | 15038 questions, 0 differ, mutation caught (2026-11-26) |
| sessioncard | sessioncard | 1052, 0 differ, mutation caught |
| benchmark | benchmark | 5097, 0 differ, mutation caught (2026-12-13, new in 3.0: SKEW 5->6); result file over every key/range/stale/other-exe/too-big/not-UTF-8, state() on real folders, request write |
| setcode | setcode | 10711, 0 differ, mutation caught (2026-12-13, new in 3.0: wa low 25->24); every typo of every code, 4000 random payloads with a valid check |
| sharecard | sharecard | 508, 0 differ, mutation caught (2026-12-13, new in 3.0: clip box y); plans compared whole, make() compares the PNG's name and size - not pixels (Pillow/FreeType vs glyphs.rs) |
| anticheat | anticheat | 1672, 0 differ, mutation caught |
| reengine | reengine | 86, 0 differ, mutation caught |
| feedcfg | feedcfg | 1322, 0 differ, mutation caught; written bytes compared |
| gpu | gpu | 26876, 0 differ, mutation caught (2026-12-13, adapters + second GPU state + feeder adapter lines); live: RTX 4060 Ti sm89 + Radeon iGPU via DXGI |
| prefs | prefs | 118 scripts, 0 differ, mutation caught |
| reshade_ini | reshade_ini | 984, 0 differ, written bytes compared, mutation caught |
| autotune | autotune | 17786, 0 differ, mutation caught |
| compare | compare | 9585, 0 differ, mutation caught; export_side_by_side + _load_capped (Tk PNG) left for the window layer |
| net | net | 2052, 0 differ, mutation caught; injected fetcher, no live request yet; hidden/system destinations and mid-path files compared |
| sources | net | 2607, 0 differ, mutation caught |
| refw | refw | 71, 0 differ, mutation caught |
| update | update | 2705, 0 differ, mutation caught; settings through dlss5-prefs; check_rs (Divergences) asked beside every check |
| dxvk | dxvk | 943, 0 differ, mutation caught; own tar.gz reader (tar.rs), real cached archives |
| watch | watch | 4003, 0 differ, mutation caught; 39 live processes read-only |
| vulkan | vulkan | 2589, 0 differ, mutation caught; fake winreg + scratch key, real lists untouched |
| openxr | openxr | 296, 0 differ, mutation caught |
| amdnr | amdnr | 662, 0 differ, mutation caught (2026-12-13); prepare() diffed through installer |
| diagnose.model | diagnose_model | 3750, 0 differ, mutation caught; 19 patterns over the 185 reports |
| covers | covers | 3284, 0 differ, mutation caught; normcase via LCMapStringEx, unicodedata 15.1 table generated |
| selfupdate | selfupdate | 559, 0 differ, mutation caught; prepare_restart only, nothing launched; fetch_rs (Divergences) asked beside every fetch |
| child | child | 58, 0 differ, mutation caught; the DLL-directory lift (#287) is a no-op in Rust, env cleaning (#136) stays |
| games | games | 1320, 0 differ, mutation caught; every store, live scan read-only |
| emulators | games | 4206, 0 differ, mutation caught; backend edits byte-exact |
| library | library | 677, 0 differ, mutation caught |
| ownfg | ownfg | 276, 0 differ, mutation caught |
| mfg | mfg | 470, 0 differ, mutation caught; private find_dlss_files + ini_set to switch to dlss/optiscaler |
| optiscaler | optiscaler | 5169, 0 differ, mutation caught; 7-Zip/tar/7zr behind a Sys trait, the real path not run by the diff |
| remixdl | remixdl | 407, 0 differ, mutation caught |
| dlss | dlss | 87944, 0 differ, mutation caught (2026-12-13, amd route); detect over api x bits x sm x driver x shared results |
| community | dlss | 151983, 0 differ, mutations caught (2026-12-13: MIN_SETTINGS 3->2; 3.0.0 settings + untried routes; 3.0 bench: BENCH_FPS 2000->1999); 185 baseline verdicts round-tripped |
| gpupref | gpupref | 2721, 0 differ, mutation caught; registry only under HKCU\Software\dlss5-rustdiff-test |
| installer | installer | 18843, 0 differ, mutation caught (2026-12-13, amd route end to end: 16 install scenarios with the real models, reinstall, switch, Stop, bad digest, API down; real zip through the probe); every route, uninstall, update-all; no disk-full injection, OptiScaler 7z/tar path not reached (zip fixtures only) |
| profiles | profiles | 1854, 0 differ, mutation caught (2026-11-27); Options copy to move to installbase |
| video | video | 923, 0 differ, mutation caught; Sys/Desktop traits stubbed, real launch/GDI capture not diffed |
| mirror | mirror | 959, 0 differ, mutation caught (261); helper exe embedded by build.rs from src/mirror/out; prepare/start launch or copy a real exe and are not diffed (stubbed in app) |
| components | components | 959, 0 differ, mutation caught (2026-12-13, dlssnr-amd); live resolver over Net not diffed |
| lookout | lookout | 179, 0 differ, mutation caught |
| drivernote | drivernote | 1867, 0 differ, mutation caught (2026-12-12); notes, install records (19 real folders read only), check over a scratch settings file; detect() walk real, community.cached() default not diffed |
| dlssupdate | dlssupdate | 527, 0 differ, mutation caught; "changed while downloading" branch not reached |
| autopilot | autopilot | 2769, 0 differ, mutation caught (2026-12-13, amd is the whole plan on a Radeon); World/Hooks traits, launch recorded only |
| diagnose | diagnose | 27806, 0 differ, mutation caught (2026-12-13, amd verdicts); all 185 reports replayed through both sides (analyse, answer applied, report text); Machine trait for live reads |
| reportout | reportout | 140, 0 differ, mutation caught; zips cross-read by the other side's reader |
| ui.ctl_game | ctl_game | 2722, 0 differ, two mutations caught (2026-11-28); core calls are RECORDED STUBS - the adapter to the real crates is not written yet |
| ui.ctl_library/dlss/video/watch | ctl | 5483, 0 differ, mutation caught (2026-11-28); core calls RECORDED STUBS, no real Backend yet |
| clip | clip | 2184, 0 differ, mutation caught (2026-12-12); pure parts + request-file parse; ffmpeg run, window lookup and SendInput not ported |
| stream | stream | 1295, 0 differ, mutation caught (2026-12-13); written apps.json bytes compared, hostile files, read-only/hidden/taken names; one live detect (registry, processes); the 120 s tempfile retry avoided on both sides |
| (real core for the controllers) | backend | 1743, 0 differ, mutation caught (2026-11-28); same scripts as ctl_game/ctl with real core both sides, installs in scratch fixtures; Visual trait (covers/pictures/clipboard) still to implement in ui |
| ui pages, tray, compareui, reportui, app.py | ui | 58 real-event checks x2 (inverted run must fail), tick-text 0 missing; Tk pairs 0.5-3.3/255 except library@350 (Tk overlap bug), compare/report (in-window cards) |
| dlss5_autopilot.py | app | 1944, 0 differ, mutation caught; read-only calls real, writers stubbed |
| ui theme/kit/motion/art/imaging/win/shell/icon | ui | egui 0.37 (wgpu D3D12, GL fallback); PrintWindow pairs vs Tk at 100/150/200/350%: 24 of 28 mean diff 0.8-3.0/255 |

Consolidated 2026-11-26: the per-crate copies (verdicts/feedcfg pyval,
prefs pyint/pyjson/pyos/probeutil, net pyerr/pyjson/pyval/pypath/pyzip,
gpu pyish/reg, wincrash, remix, anticheat helpers, update's Prefs) are
one copy each in dlss5-core py/*, winreg and testkit; json.loads is one
scanner with two front doors (loads: Python's value model; loads_value:
serde_json, with JSONDecodeError text). pe's walk uses py::scandir.
Full diff after: 112721 questions, 0 differ, mutation caught.

Second consolidation 2026-11-26: games' pyx.rs, vulkan's open_wb/
crt_err/mkdirs/unlink/testkit/reg, selfupdate's tempfile/unlink/rmtree/
environ/list2cmdline/with_suffix, covers' normcase/sha1/splitext/
unlink/replace/base64/json-bytes/int()/"not iterable", watch's normcase/
j_lt/sort_by_lt, dxvk's pname/pstem/int8, prefs' replace, diagnose_model's
Pat and the log capture of games/covers are one copy each in dlss5-core:
py::fs (new), py::re (new), py::hashlib, py::tempfile, py::subprocess,
py::path (name/parent/parts/with_suffix/splitext/normcase), py::text,
py::json (type_name, iter_j, int_of, py_lt, loads_bytes, recursion_err),
py::int (parse_radix, invalid_literal), py::val::sort_indices,
winreg::store (Reg, Memory, WinReg), testkit, log::capture. py::name and
py::stem answer ".." for "..". Every crate another crate uses is in
[workspace.dependencies]. covers' normtab stays in covers: it is
covers.norm()'s own table, not unicodedata.
PORT BUG fixed: net::extract_one/extract_tree overwrote a hidden or system
destination that Python's open(dest, "wb") refuses, download() opened a
hidden .part the same way, and net::mkdirs named the leaf where pathlib
names the failing piece. Fixtures added (want_filename, attrs): 9 differ
before, 0 after. dxvk's _extract had the same open; it uses the same
helpers now. The log: DLSS5_LOG_DIR moves it (core/src/log.rs);
rust_diff.py sets it for every probe and points core.log at the same
scratch folder.
Full diff after: 134132 questions, 0 differ; a mutated py::fs::crt_errno
(EACCES -> ENOMEM) was caught by net 7, dxvk 7, vulkan 19, games 10,
emulators 69.
Deliberate: diagnose_model's INSTALL_MODULES is hard-coded (the Python
reads installer bytecode); the diff compares it while Python ships.

Third consolidation 2026-11-27: three core wording/limit bugs fixed.
py::zip::ZipFile::open words a failed open as open() does ("[Errno 2]
No such file or directory: 'x'", a folder "[Errno 13]"), so mfg's
open_rb-first workaround went. py::json nests to 2998 levels for both
front doors (measured on CPython 3.13.7: arrays, objects and both mixed,
at the top of a script and 200 calls down), and loads_value names the
container that overflowed; to_serde runs on the parse thread. Every
binary links with a 16 MB main stack (rust/.cargo/config.toml): a
2997-deep api cache killed probe-sources on the 1 MB default once
loads_value let it through. py::os::write_text_py words open() errors
with the CRT's errno and leaves the file empty on a lone surrogate;
dlssupdate's own write_atomic is gone (it uses installer's), and
installer's record writes now say "[Errno 13] Permission denied" as
Python does. One copy each now: py::fs rename/copyfile (ownfg,
optiscaler, dlssupdate), mkdir (video), lexists/access_w/rglob_name
(installer), disk_free; py::subprocess::which; py::url::urlparse
(remixdl); py::path suffix (net, video, installer), relative_to (games,
installer), posix_normpath (dlssupdate); py::os::mtime_ns (community);
py::text::universal_lines (video); py::tempfile::write_probe
(installer); py::err PyErr::strerror, qualname, exc_text (installer,
dlssupdate); py::json::dumps_compact_sorted (community); py::ops (dlss's
pyops moved whole, plus components' v[k]/v[0] errors, float()/round()/
round(x, n)/divmod from video, profiles and community); testkit::
copy_tree (probe-installer). reshade_ini::py_err and overlay_key_name_py
replace installer's ini_e/ini_err/key_name and optiscaler's wrapper;
sources::tag_is_prerelease and gpu::driver_at_least_known replace
components' copies (optiscaler uses the latter too). installbase holds
Options (installer and profiles re-export it) and FEEDER; mfg calls
dlss::find_dlss_files and optiscaler::ini_set. Every crate-to-crate
dependency is a workspace dependency. _tools: make_pe(version=) writes
the version resource dlssupdate's vpe patched in (fixtures byte-
identical); depth-boundary fixtures added to sources and prefs.
Kept apart on purpose: games' mtime_ns (a FILETIME cache key, not
st_mtime_ns); remixdl/mfg read records with loads_py (NaN/Infinity).
Lines in rust/crates: 51105 before, 50785 after.
Full diff before: 324025 questions, 0 differ; after: 324111, 0 differ
(+86 are the new depth fixtures, which the old limits, 900 and 2990, would
have failed). A mutated py::path::relative_to (joined with "/") was
caught by games 22 and installer 252; dlssupdate turns "\" into "/"
itself, so it cannot see that one.

## Findings (Python bugs seen while porting)

Every finding listed here until 2026-11-28 is fixed in the port (next
section) except these; core/ itself is unchanged - the owner decides
separately whether to patch Python.

- pe (deferred): the d3d9 branch's "a sibling DLL loads d3d12/d3d11 at run
  time" rescue can never fire from a sibling (every such exe names
  d3d9.dll itself). Making it fire changes real verdicts; this machine has
  one 64-bit d3d9 game, so the effect cannot be measured here. Needs the
  185-report replay first.
- wincrash (no visible effect, not changed): the ".NET Runtime" provider
  (1026) never matches - one multi-line property. Matched, it would still
  give no crash: the event names no module, and describe() says nothing
  without one. A .NET crash is also logged as Application Error 1000
  (clr.dll / coreclr.dll), which is read.
- selfupdate._fetch one-folder release (_internal not verified) and the
  first .exe in a zip (not reachable in the Rust build): fetch_rs takes only
  the bare DLSS5-Autopilot-rs.exe and SHA256SUMS.txt, so the zip branch
  never runs there. The fix belongs in core/.
- ctl_game.py:900-902 reset_settings (not reproduced): both arms give
  support.recommended, which is what the page says; the variable is dead
  but nothing a person sees is wrong.
- profiles save (not reproduced): no hand-edited value makes save() raise
  apart from prefs' lone-surrogate case (fixed there).
- installer rollback-record (fixed in core/ 2026-12-13): a failed fresh
  install was taken back out, but the record holding only the reason was
  written back only when there was a note, so a Stop, a timeout or a
  missing GITC-Uplift release left no record and Report.written still
  listing removed files. Python now does what the port did.

## Fixed in the port

Fix round 2026-11-28 (rust/FIXROUND.md). Each entry: what was wrong, the
fix, the proof. A proof is a FIXED fixture in _tools/rustdiff/<m>.py (core/'s
answer and the port's answer both literal), a recorded proof in
_tools/rustdiff/fixed/<m>.json (labelled by hand from `--dump`), or the
module's py_fixed twin (the fix written in Python, applied in the diff
only). rust_diff.py reports "N differ, M fixed-as-expected"; a fix the port
loses shows as `_regressed`, a fix that spreads as a plain differ.
Shared helpers: dlss5-core fixes.rs (lift_hidden, decode_text, one_line,
clear_readonly).

- wincrash-hang (HIGH, wincrash.py:158-166): an Application Hang (1002)
  carries the exe's full path at field 5, so it read as "faulting in its
  own code (no code)" and a newer hang hid the real crash. parse() skips
  the Application Hang provider. Proof: FIXED hang-then-crash (py: the
  hang, rs: the ReShade64.dll crash) + twin over every recorded line set
  (195 questions).
- wincrash-since (wincrash.py:149, and the TypeError finding): with a
  numeric `since`, an event whose date does not parse is not evidence
  about the install (it skipped the filter); a `since` that is not a
  number is no filter (it raised TypeError). Proof: FIXED "yesterday|..."
  and since "1764000000"; twin (602).
- feedcfg-inf (HIGH, feedcfg.py:124-134, :237-245, #69's class): describe/
  describe_bridge read inf/nan/1e400 as the fallback instead of raising
  OverflowError/ValueError out of the install. Proof: FIXED 4 settings
  shapes; twin (13).
- feedcfg-bom (feedcfg.py:92): a UTF-8 BOM is dropped and a UTF-16 cfg
  decoded as UTF-16 (fixes::decode_text), for read() and write_bridge's
  stamp line. Proof: FIXED BOM and UTF-16 reads; twin (41).
- feedcfg-hidden (feedcfg.py:107, :217): a hidden/system cfg is written
  with those bits lifted and put back (fixes::lift_hidden; read-only stays
  a refusal). Proof: FIXED hidden write = core/'s write of the same file
  not hidden; unit test core fixes::hidden_lifted_and_put_back.
- feedcfg-newline: a key/value line break is written as a space
  (fixes::one_line). Proof: FIXED "a\nb=1"; twin (23).
- remix-prior (HIGH, remix + installer ~3578/~4847): the person's own
  lines of the key are recorded in the install record as "conf_prior"
  (latin-1 code points, one line each) before ours goes in; a reinstall
  over our own record carries that record's lines; uninstall puts them
  back where ours is (remix::restore_option). A conf_prior that is not one
  line of that key is ignored (record = foreign input) and the old remove
  runs. Proof: installer _fixround_requests (own line, reinstall, no final
  newline, BOM + duplicate, hostile conf_prior), recorded in
  rustdiff/fixed/installer.json.
- remix-bom: a key right after a UTF-8 BOM is matched, a replaced or
  removed first line keeps the BOM. Proof: FIXED option_set on a BOM file
  (py False, rs True); twin (17).
- remix-newline: an in-place replace keeps the line's own ending (none
  when it had none). Proof: FIXED last line without newline; twin (9).
- mfg-partial (HIGH, mfg.py:396-431 + installer.py:4304): mfg::install
  takes back out what it created when it fails part way (and puts a loader
  it backed up back), and the installer treats every mfg failure as a
  warning. Proof: mfg twin of install over the locked/read-only/folder
  dinput8 fixtures (6), installer scenario "mfg" with dinput8.ini a folder.
- mfg-shapes (mfg.py:251-262, :84-90): "assets" not a list / an asset not
  a dict is no asset; a record "files" not a list, undecodable or too deep
  is no file list. Proof: rustdiff/fixed/mfg.json (27).
- mfg-tag-name: a tag goes into a cache name with <>:"/\|?* and controls
  as "_" (a ':' made an NTFS stream, "../x" climbed out of the cache).
  Proof: mfg twin (4).
- late-refusals (HIGH, installer.py:3205-3317): the hand-installed
  OptiScaler is moved aside and stale ReShade copies cleared after every
  refusal (DX10 feeder tag, built-in vectors / helper tag, Uplift ReShade,
  OptiScaler card/own-FG). Proof: installer scenario hand-opti DX10 feeder
  v0.7.0 (py: refusal with the person's dxgi.dll gone; rs: refusal, folder
  untouched).
- rollback-record (HIGH, installer.py:4651-4721): after every rollback of
  a fresh install the record holding only the reason is put back (it was
  only with a note), so the next uninstall does not clean by known names
  and take the game's nvngx_dlss.dll / ReShade.ini. Proof: installer
  scenarios locked nvngx_dlss.dll and 403 rate limit with the game's own
  files present. Fixed in core/ too (2026-12-13): the GITC-Uplift stop and
  timeout scenarios showed it as 4 plain differs; _roll_back now rewrites
  the record after every rollback and the 65 proofs left fixed/installer.json.
- carried-provider (MEDIUM, installer.py:2821): "U+00B2 (superscript two)" (isdigit, int()
  refuses) and a 5000-digit provider read as the default. carried-proxy
  (:2863): only a bare file name is carried as opti_proxy. Proof: the
  "folder" op over _manifests provider-sup2/provider-huge/opti-proxy-*.
- preflight-denied (MEDIUM, installer.py:2985, was UNCONFIRMED): measured
  2026-11-28 - CPython's tempfile was still retrying after 120 s on a
  write-denied folder. The port's write_probe gives up after eight denied
  names with PermissionError, so the Xbox hint / "run as administrator"
  appear (dlssupdate's probe_write uses the same). Proof: unit test
  installer install::tests::denied_folder_is_refused_fast (icacls deny in
  temp); not diffed - the Python side would take minutes per question.
- delete-readonly (MEDIUM, installer.py:5093-5096): a file whose only
  attribute is read-only gets FILE_ATTRIBUTE_NORMAL and goes
  (fixes::clear_readonly). Proof: scenario attrs read-only on
  nvngx_dlssnr.dll then uninstall; unit test in core fixes.
- manifest-readonly (MEDIUM, installer.py:5050): the record is deleted the
  same way; one that still cannot go is logged, not raised. Proof:
  scenario read-only record then uninstall.
- backup-bare-name (installer.py:4802): a file named exactly
  ".dlss5-autopilot-backup" is skipped instead of raising ValueError
  before any restore. Proof: scenario.
- record-shape (#69's class, installer.py:4640-4700, 4862, 4917, and
  _previous_manifest): uninstall reads a record that is not a dict, not
  UTF-8 or too deep as an unreadable one; sane_record keeps files/dosyalar/
  sidelined as lists of strings, "remix" a dict with string conf/key, "exe"
  a string, and logs each field it dropped; previous_manifest skips such
  records. Proof: scenarios (files with 5/None, remix "x", sidelined 7,
  exe 3, a list record) and the existing files-int/files-str manifests.
  Ported back to core/ in 3.0 (_previous_manifest, _sane_record, the same
  log line), so these questions now agree and the proofs were removed.
- optiscaler-ini-dup (MEDIUM, optiscaler._ini_set): every copy of the
  section and every line of a key is set; new keys go to the first copy.
  Proof: twin over the ini_set/enable_nr fixtures (and mfg's ini_set).
- optiscaler-newline / optiscaler-key / optiscaler-describe /
  optiscaler-unpacked (LOW): values as one line; an overlay code outside
  1-254 writes nothing; describe_nr prints a non-number Preset/Style as it
  is and no WorkingScale line for inf/1e200/text; a FILE where the
  unpacked folder goes is removed first. Proof: optiscaler twin.
- pe-files (pe.py _ours_in/_ships_dlss): a record whose "files" was a
  number raised TypeError out of detect_api; a string or dict was walked as
  letters or keys. manifest_names reads a list's strings only. Proof:
  pe FIXED (d3d9 exe + game DLSS + {"files": 5} gives the DX12 rescue).
- gpupref-last (gpupref.py:200 vs :259): chosen() read the first
  GpuPreference token, restore() the last, so on "2;1" uninstall never took
  our value out. chosen() reads the last token. Proof: gpupref FIXED.
- gpu-names (gpu.py:134): no_dlss_here looked only at "NVIDIA" names; it
  uses sm_for_name's words (NVIDIA/GEFORCE/RTX/QUADRO), so "GeForce GTX
  1650" is refused before the first write (#770's class). Proof: gpu FIXED.
- compare-stamp (compare.py:79, :148): a stamp before 1970 local time or
  after 3000 raised OSError; any refusal of the name's date falls back to
  the file's mtime. Proof: compare FIXED.
- prefs-surrogate (prefs.py:79-83): a lone surrogate loaded but could not
  be written; save writes it as its \uXXXX escape. Proof: prefs FIXED.
- autotune-inf / autotune-dict / autotune-suggest (autotune.py:166, :213,
  :221, :247, :260, :274, :285, :292, :353): non-finite or over-long
  numbers are rejected (num, ran_at_exact, newest, points); a hand-edited
  "autotune" that is not a dict is empty; a non-positive target or model
  cost returns None. Proof: autotune FIXED + twin (2978).
- reshade-key (reshade_ini.py:211): overlay_key outside 1-254 (1e400, -5)
  is the route's own key, set_overlay_key writes nothing for it. Proof:
  reshade_ini FIXED.
- watch-at (watch.remember / last_sighting): remember() reads a non-dict
  record or a non-number "at" as 0 and trims junk first; last_sighting()
  answers {} for a sighting whose "at" is not a number - it cannot be
  placed after the install (a first version returned the record and the
  diagnosis's ts_of then raised TypeError in evidence.opti_sighting, 22
  differ found by the full run). Proof: watch FIXED (since 1.7e9 and 0).
- Recorded proofs of one module's fix seen through another: games
  (pe-files, 4: enrich/manual on a record with "files": 5), installer
  (reshade-key 4),
  optiscaler (sources-cache 7, reshade-key 1).
- vulkan-in-use (MEDIUM, vulkan.install_layer): a locked layer DLL is
  reworded as openxr does ("is in use by a running Vulkan or OpenXR program
  - close it and install again") and stays a PermissionError, so the
  installer's lock path and the autopilot's wait still see it. Proof: the
  read-only blocker fixtures (class only).
- vulkan-manifest (vulkan._place, openxr.install_layer): a setup manifest
  not UTF-8, too deep or with a non-object layer is left as it came.
  Proof: vulkan/openxr SHAPES fixtures.
- vulkan-dedup (vulkan.registrations): de-duplicated with "/" as "\".
  Proof: the mixed-separator registration fixture.
- ownfg-forgotten (ownfg.py:232-262): only a list counts; forget()
  replaces junk with [key]. Proof: ownfg FIXED.
- child-decode (MEDIUM, child.run text mode): output the code page refuses
  is decoded with errors="replace" (was stdout None / UnicodeDecodeError).
  Proof: child FIXED with two pipes and with one.
- video-probe (MEDIUM, video.py:386) and video-nrprog/-download/-stamp/
  -known (LOW): nb_frames/height N/A, a missing height, 0/0 rate, 1e400
  duration, "NRPROG 5 1.2.3", "[download] 1.2.3%", a stamp hour>=24 and a
  non-string video_player_dir no longer raise. Proof: video FIXED + twin.
- profiles-list (MEDIUM, profiles.py:76-80): a bad profile file lists
  under its name and load() says it is not valid JSON; profiles-dials
  (LOW): undecodable dials are left out, a non-number provider keeps the
  default. Proof: profiles FIXED. profiles save: not reproduced (no input
  but prefs' lone surrogate makes it raise).
- dlssupdate-record (MEDIUM, dlssupdate.py:256 + LOW :282/246/353):
  a list/dict family is skipped, an unreadable size is 0, a too-deep
  record/manifest/cache is unreadable; dlssupdate-catalog/-held (LOW).
  Proof: dlssupdate FIXED + twin.
- components-record / autopilot-record (LOW): a record that is not a dict
  (or too deep) is none; only a list's text entries are file names.
  Proof: components FIXED, autopilot twin.
- selfupdate-hash (LOW, Rust build): fetch_rs matches the listed file's own
  name, so an "old-DLSS5-Autopilot-rs.exe" line first no longer refuses a
  good build. selfupdate-bat: one CRLF per line. Proof: 5 fetch_rs
  fixtures, prepare_restart twin.
- sources-cache (MEDIUM, sources.py:429-461): an api cache that is not
  UTF-8 or too deep is a corrupt cache: refetched, never the fallback.
  Proof: sources FIXED (7b22ff227d; 2999 deep).
- sources-reshade (sources.py:513-528): one request per pass, the 5xx kept
  with its body (get_keep_5xx). Proof: a 500 carrying the setup link
  resolves 6.4.1 in 1 request.
- net-host (net.py:632/:437/:647, sources.py:371/:386/:391): nth_slash
  answers with the whole URL instead of IndexError. Proof: "x:y" + 17.
- net-lower (net.py:599): extract_tree cuts after the characters whose
  lower case spells the key (U+0130). Proof: root/U+0130x/a.fx.
- net-gz (LOW, #140's class, partly): a .gz is decoded whole before it is
  cached; a cut download without Content-Length is WrongContent. A cut
  .exe/.dll without a length still passes (nothing can tell). Proof: cut
  and HTML .tar.gz, 10 dxvk install fixtures.
- dxvk-sparse: a cut old-GNU sparse block is ReadError. Proof:
  sparse_ext_cut.
- remixdl-remove (MEDIUM, security): every record entry must be a string
  resolving inside the game folder (absolute allowed when inside), a backup
  must be <name>.dlss5-autopilot-backup; files/backups must be lists.
  install()'s own writes pass. Proof: 3 remove fixtures + 38 hostile records.
- remixdl-installed / remixdl-root: an undecodable or too-deep record is
  none; equal-length roots: the first in archive order (twin only).
- community-fetch (MEDIUM, community.py:211-228) / community-counts: a
  non-dict, too-deep cache or a FILE named cache is no cache (the live list
  is still asked for); every count goes through one rule (cnt). Proof: 83
  fetch/cached fixtures, 3733 count fixtures.
- diagnose-meas (MEDIUM, routes.py:905): an unparseable meas is no
  measurement. Proof: FIXED routes.upstream meas=1.2.3.
- diagnose-files (MEDIUM, evidence.py:270/:1253, chain.py:284): sane_record
  turns a truthy non-list "files" into []; none of the 185 reports moved.
  Proof: FIXED chain.analyse with files 5 / true.
- diagnose-bitness, body-presence, diagnose-modules, diagnose-standalone-
  log (LOW): "32" as text is 32-bit; a non-text proxy or odd remix/
  components skip that field; "modules": true is no count;
  STANDALONE_LOG falls back to SHGetKnownFolderPath. Proof: FIXED/twins.
- ctl-fault-folder, ctl-disk-full, ctl-dlss-scan, ctl-library-row,
  ctl-watch-plan (LOW): a folder test needs a trailing "\" (fixed in
  core/ 2026-12-13, backend proofs retired); a failing
  disk-full check is "not full"; hand-edited scan/row/plan values read as
  absent. Proof: ctl_game/ctl FIXED and twins.
  ctl_game reset_settings keep_route: not reproduced - both arms give
  support.recommended, which is what the page says.
- app-check-exit: fixed in core/ too (3.0 gate) - both exit 1 unless supported
  and not refused. app-args (LOW, :289/:293): flag values popped
  by index; a flag given last is an error (exit 2). Proof: app twin (110).
- games-name (HIGH, games.py:918/:986): one store record with a non-text
  name made scan_all/quick_scan's sort raise and the whole library
  disappeared. store_name() puts the folder's name in place of a non-text
  name (GOG, Battle.net, Epic, Heroic, reg_walk); sort_by_name sorts any
  non-str name by str() of it. Proof: games FIXED sort [5, "b game"] + the
  "names" world.
- games-path (MEDIUM, games.py:372/:403/:487/:563, emulators.py:224, and
  the empty-path and SteamPath findings): a non-str install path dropped
  the store; an empty or relative one was read against the cwd and listed
  as a game; a bad SteamPath gave up on the registry. store_path /
  store_json_path keep only absolute str paths (ntpath.isabs) and skip just
  that record. Proof: Epic "relgame" + the *_type worlds and world b (twin).
- games-flags / games-epic / games-heroic / games-deep (LOW, :277,
  :329-347, :615, :713): StateFlags past 4300 digits, one bad Epic .item,
  a non-UTF-8 / deep / odd Heroic installed.json and a deep record no longer
  lose the store or raise. Proof: games FIXED fixtures.
- emulators-readonly (emulators.py:609-612): no backup is copied when the
  write will be refused (read-only, hidden or system); the same
  PermissionError still comes out. Proof: the cycle attribute fixtures (46).
- covers-drive (covers._xbox_file): a manifest image path with a drive is
  refused. covers-overflow / covers-deep: a miss too large for a float, an
  id of inf and a deep meta.json/catcache/.item are bad records, not
  exceptions. Proof: covers FIXED + twin.

## Divergences

- amd route (2026-12-13, closed the same day): dlss5-amdnr ports all of
  amdnr, prepare() included (the release zip checked against GitHub's
  digest, the unpack, nvngx_dlssnr read out by the package's extractor,
  the made networks, the file list); the installer copies, records and
  uninstalls it. LIMIT: unpack() skips a member whose path part holds a
  ':' (Python would write an NTFS stream). Python fixed with it (late
  refusal, MEDIUM): core/ refused and fetched the amd route AFTER a hand
  OptiScaler was moved aside and stale ReShade copies cleared; both now
  refuse and prepare before the first write.
- update/selfupdate (deliberate, 2026-11-28): a Rust build updates only to
  a Rust build. dlss5_update::check_rs keeps its cache under
  update_latest_rs / update_checked_at_rs (a Python copy sharing
  settings.json writes update_latest) and reads a release without the
  asset RUST_ASSET = "DLSS5-Autopilot-rs.exe" as this version, so no
  banner offers a build it cannot fetch; dlss5_selfupdate::fetch_rs looks
  only at that asset (exact name) and SHA256SUMS.txt, and checks the hash
  under that name. The window (backend window.rs) calls these two; check()
  and fetch() stay Python's, byte for byte. The diffs ask every check as
  check_rs and every fetch as fetch_rs: the Python side answers with its
  own check()/_fetch() under the two rules made explicit (prefs keys
  suffixed, release filtered to the Rust asset, hash looked up under its
  name); release fixtures with both builds show Python taking its zip and
  Rust its .exe. update 2705 / 0 differ, selfupdate 559 / 0 differ; a
  case-blind name match (16 differ) and a missing tag override (823
  differ) were caught.

- diagnose: Report.route is a string in diagnose_model, so a non-string
  record "path" carries str() of it (the diff converts the same way).
- diagnose: a few patterns use Rust's \b; differs only on the code points
  py::chars documents.

- prefs: a lone surrogate is held as U+100000 + (u - 0xD800) since a
  Rust string cannot hold one; a real U+100000-U+1007FF character in
  settings.json would be read as one.
- py::chars: \w and isprintable() use the regex crate's Unicode tables,
  not Python 15.1's; a code point assigned after 15.1 is a letter /
  printable here and not in Python. (isdecimal is Python's own table.)
- py::scandir: a listing that fails part way is an error for every
  caller (os.walk's answer); remix used to keep the part it had read.
- Python's re.I also matches U+0130/U+0131 for i, U+212A for k, U+017F
  for s; Rust's folding does not - spell those out where it matters.

Fourth consolidation 2026-11-28. New py::time (localtime_s, Tm,
time.localtime/strftime, datetime.fromtimestamp/timestamp(), calendar.
timegm, time.strptime("%Y-%m-%d<sep>%H:%M:%S") on CPython 3.13's own
patterns): compare's local-time block, diagnose's localtime (process,
reportout), ctl_game's event_epoch and wincrash's utc_stamp (both had a
days_from_civil and a strptime regex; ctl_game's lacked 3.13's " \d" hour)
are one copy. pe::engine_default is pub; diagnose's pe_engine.rs is gone.
py::path relpath/commonpath (from diagnose), py::text::capitalize (now
str.capitalize: the first character TITLE-cased from 3.13's table - "\u00df"
-> "Ss", "\u01c6" -> "\u01c5", Georgian kept - and the rest lowered in the
whole string's context, so a final sigma after the first letter is
U+03C2; it used to upper-case the first and lower the rest alone).
py::zip::ZipOut (reportout's writestr-only writer; reportout drops flate2/
crc32fast). py::val at/txt/items/dget/or_dict/or_list (ctl_game re-exports
them with obj/truthy/str_of as pstr; backend's obj and remixpage's truthy
went). py::ops int_float/int_round (ctl_game's int_float/number).
installbase Options::asdict/to_json/from_json replace ctl_game's
opts_json/opts_of and probe-installer's copies; probe-profiles maps asdict
through its own marker (its opt_of stays: Options(**kw) by truthiness).
py::path::abspath is GetFullPathNameW(normpath(p)) as 3.13 calls it, so
"C:\a\" -> "C:\a" (a root and "C:\a\..." keep theirs; unit test with 13
cases measured on 3.13.7); ctl watch::folder_key dropped its normpath.
The "no [workspace.dependencies] entry yet" comments in eight Cargo.toml
files described entries that already existed; gone. Four crate docs
(autopilot, diagnose, lookout, profiles) had indented blocks rustdoc ran
as doctests; they are ```text now, so `cargo test --workspace` passes
(35 tests). _tools/rustdiff: DLSS5_RUSTDIFF_RELEASE points the diff at
another target folder's probes.
Kept apart: backend's probe world.rs trims abspath's backslash for its own
containment test; wincrash's/ctl_game's regex callers keep their sep.
Lines (.rs under rust/crates, build.rs and the new unit tests included):
90987 before, 90923 after (90711 without ui/build.rs).
Full diff before: 365471 questions, 0 differ; after: 365471, 0 differ.
A mutated py::path::relpath (joined with "/") was caught by diagnose
(12 differ). cargo clippy --workspace --all-targets: 0 errors; ui
checks.py 61 checks, 0 bad; ticktext 0 missing.

## Phase 6 (the switch): status 2026-11-28

Wired in the tree, not committed, not yet run on GitHub.

- rust/rust-toolchain.toml pins 1.100.0 (minimal profile + clippy), the
  compiler the port was diffed with.
- .github/workflows/release.yml: a `rust` job (windows-latest) installs
  that channel with rustup (no third-party action), on a tag checks
  rust/Cargo.toml's version against the tag, runs `cargo test --workspace
  --release --locked` (35 unit tests; only the tray-icon test is skipped,
  it puts an icon in the notification area; none reaches the network),
  builds `-p dlss5-ui --bin dlss5-autopilot --release --locked`, copies it
  to DLSS5-Autopilot-rs.exe, checks its version block and hands it to the
  `build` job (needs: rust) as an artifact. `build` signs it through the
  same SignPath steps as a second request (same artifact configuration,
  same policy, same checks), appends `sha256sum DLSS5-Autopilot-rs.exe`
  to SHA256SUMS.txt AFTER the unchanged Python lines, adds it to the
  provenance attestation, the release upload and the run's artifact. The
  Python exe, zip and their hash lines are produced exactly as before.
  actionlint 1.7.7: clean (also the old file).
- rust/crates/ui/build.rs writes the exe's .res itself (no rc.exe, no
  build dependency; link.exe takes a .res): the icon (ui/assets/icon.ico =
  dlss5-autopilot.ico), version_info.txt's strings with the workspace
  version (OriginalFilename DLSS5-Autopilot-rs.exe), and PyInstaller's
  manifest (asInvoker, supportedOS, longPathAware, Common Controls 6) plus
  dpiAware true/pm + dpiAwareness PerMonitorV2, PerMonitor. It refuses to
  build when dlss5-update's VERSION or version_info.txt's ProductVersion
  is not the workspace version.
- Local dry run of the job's steps: toolchain install, tests (35 passed),
  --locked build, resource check (DLSS 5 Autopilot 2.1.1.0), `--version`
  prints 2.1.1, SHA256SUMS built the same way: Python's _expected_hash
  still picks dlss5-autopilot.exe, the Rust lookup picks the -rs line.
- For the owner: Cargo.lock and rust/ must be committed for --locked; a
  failed Rust build now stops the whole release (needs: rust); on the
  release policy every release asks for two SignPath approvals, waited
  for one after the other (up to two hours each).
