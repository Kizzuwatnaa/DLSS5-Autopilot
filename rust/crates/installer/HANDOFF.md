# installer port - handoff

core/installer.py (5099 lines) -> crate dlss5-installer, probe probe-installer,
diff _tools/rustdiff/installer.py. Build: `cargo build --release -p dlss5-installer`;
diff: `PYTHONIOENCODING=utf-8 python _tools/rust_diff.py installer [--fixtures]`
(PYTHONIOENCODING: a differ line with non-ASCII text kills the runner on cp1254).

## State (2026-11-27, second agent; Phase 2 the third, Phase 3 the fourth)

Phase 1 DONE: the decisions, preview(), the failure record, preflight and the
first refusals of install(). Diff: 16525 questions (19 game folders), 0
differ; fixtures alone 15402. Mutations caught: "(previous {pname} install)"
-> 1314, qualname "core.installer" -> 74, preflight's running-game text ->
158 (first agent's architecture text: 1998). Clippy clean (result_large_err
allowed crate-wide; PyErr is the shared type).

### Ported and diffed
src/lib.rs (first agent):
- every name/constant above line ~300 of installer.py (+ ROUTE_ADDONS as
  route_addons(), RESHADE_PROXY_HELP, LUMENITE_*, MFG_NO_DLSSG/MFG_FSR_FG,
  ROLLBACK_HEADS); installbase's constants are re-exported, not duplicated
- Options (all fields, defaults; GUI-auto None/"" defaults, #30), Report,
  Preview
- reliability, _vkey, _is_reshade, _proxy_name, _known_api, wants_dxvk,
  uses_dxvk, dxvk_api, via_dxvk, check_supported, _split, _mode_switch,
  _feeder_addon
- _previous_manifest, _previous_route, _previously_ours (sorted Vec: a set
  in Python), other_ngx_hooks, hook_warning, _foreign_addons,
  foreign_lumenite, _carried_provider, options_from_manifest
- _no_record_text, _finish_record's text, record_lost, cause_of, _ver,
  _swapped, _is_win64_dll, _opti_needs_dlss, launcher_warning
- remix_runtime, remix_state, _runtime_stamp, _remix_swap_record,
  _remix_runtime_is_ours, _remix_runtime_replaced
- plan (all routes), preview_lines

src/preview.rs (this round): preview() and what it needs - _gpu_exes,
_gpu_pref_line, _running_processes, _cached_zip_members, _opti_proxy_for,
_own_fg_refusal, _mfg_warnings, _find_runtime, _nested_game_dlss,
_same_path, _opti_dlss_target, _preview_swap (Ctx::swap), relative_to
(pathlib 3.12+ rules), os.access(W_OK).

src/failure.rs: note_failure / clear_failure / last_failure /
forget_failures, set_clock (the time.time seam), exc_text
(traceback.format_exception of an exception never raised: module-qualified
class names, the __cause__ chain, the last 4000 characters).

src/install.rs: install_error(), write_probe (NamedTemporaryFile with
_mkstemp_inner's retry rules), preflight(), refuse_first() = install()
3086-3115 (last_fallback reset, forget_walk twice, check_supported, the
Remix refusal, no_dlss, preflight). The diff runs Python's REAL install()
with preflight wrapped to raise a sentinel after it, so "reached" is a
compared answer.

### Seams (module state; the probe sets them per question, None = real)
- the card: `set_gpu(Some((name, sm)), Some(no_dlss))`; Python world()
  patches gpu.detect / gpu.no_dlss_here.
- settings: request "prefs" -> prefs::set_file + reset_good.
- set_running (tasklist) / Python ins._running_processes.
- set_other_gpu / Python gpupref.other_gpu.
- set_net(Net): net.CACHE + sources._API_CACHE + the fetcher; net() hands
  it out. Phase 2 uses the same Net. Python: net.CACHE, sources._API_CACHE.
- set_registry(Memory, elevated): vulkan() / openxr() share ONE Memory
  through `Shared`, so writes survive between them; registry_now() reads it
  back. Python: rustdiff.vulkan.FakeWinreg into sys.modules["winreg"] and
  wincrash.elevated.
- set_clock / Python ins.time = SimpleNamespace(time=...).

### Diff fixtures (requests())
_caches: empty / a hand-made OptiScaler release in the api cache + its zip,
with the real LumeniteFX and VORT zips COPIED from the real cache (source
read only) / junk under the same names. _regs: four registry seeds over
scratch layer manifests. _pv_folders: 31 shapes (hand OptiScaler under
dxgi.dll, foreign dxgi.dll, ReShade copies + orphans, five previous routes
with backups/host64/logs, sideline, RE Engine with and without a backup,
Source bin/ and bin/win64, three Unreal nested layouts, MFG on / plugins /
off / loader-only, own_fg, three Remix, anti-cheat, LumeniteFX+VORT present,
launcher, read-only file, Agility export, missing folder, a file). Preview
also runs over every record shape of the "folder" fixtures (hits
TypeError/AttributeError/UnicodeDecodeError/RecursionError) and the 19 real
game folders read only. _failure_requests: 7 root spellings x 8 exceptions
x the KEEP window. "refuse": install/preflight over the pv folders.
Not reachable from the diff: a folder the ACL refuses (10000 retries, see
findings), a locked-store path that refuses writes, a full disk.

## Phase 2 (third agent, 2026-11-27): started, incomplete

### Done and diffed
src/writes.rs: _backup (backup), _clear_stale_reshade, install_pre() =
install() 3117-3317 in its order: the OpenGL VORT switch (a local copy of
the options), plan() before via_dxvk, reliability, the shared-exe note,
the subfolder note, launcher/hook/anti-cheat/RE Engine warnings, the
hand-OptiScaler move, rep.preinstalled, _clear_stale_reshade, the late
refusals (DX10 feeder tag; BUILTIN->3 on DX10/Vulkan, which mutates the
CALLER's Options as Python does; BUILTIN/helper tags; Uplift's ReShade;
OPTI card + own_fg). Returns Pre {g, opt, root, x64, steps, dxvk_from,
proxy, host, trex, flavour, swap}. The Report is passed in (&mut) so a
refusal still shows what was written: the known bug (writes before the
late refusals) is reproduced and visible in the "bug": "late-refusal"
fixtures (hand-opti, reshade-copies, second-reshade x DX10 / BUILTIN /
helper / Uplift refusals): dxgi.dll + nvngx.dll_dlssnr.dll + OptiScaler.ini
backed up and deleted, ReShade copies renamed to .orphan / backed up and
deleted, then InstallError with no record.

src/uninstall.rs: uninstall() whole (4625-5057), _restore_sidelined,
machine_leftover_text, _forget_walk (forget_walk_end), _delete (delete),
the no-record name list, rglob_suffix (3.13 rglob order: a folder stack,
scandir order, the last folder found walked next, case-insensitive,
matching folders yielded too). Seams: set_no_sleep (the diff's
time.sleep), set_gpupref(Some(gpupref::Memory)) / gpupref_now() = Python
gpupref.backend = gpupref.Memory().

### Harness (ops "pre" and "uninstall"; probe src/bin/probe-installer/side.rs)
Each question gets its own side folder (dir/py, dir/rs): "src" [[folder,
rel]] is copied in (copy2, attributes kept), then "write" [[rel, text or
JSON value]] (a value is dumped COMPACT on both sides: a JSON TEXT holding
"{side}" gets single backslashes from the substitution and turns
unreadable - that silently made every hand-made record JSONDecodeError
once), then "attrs" [[rel, ro, hidden]]. "{side}" in the request is the
side folder; every spelling of it in the answer is put back to "{side}".
Answer: r (reached / err+msg for pre; the removed list / err cls for
uninstall), the log lines, the Report (pre), the registry dump, the
gpupref values, the settings file as TEXT (its hash in the tree is
blanked: it holds the side path), and the whole tree [rel, size,
sha1[:16]]. Network: one table ("net") for both - Python patches
urllib.request.urlopen / time.sleep with rustdiff.net.FakeNet, Rust
builds Net::new(Fake::new(table, default)); the caches live in the side
({side}/c). "pre" stops on install()'s OWN call of _previous_route
(sys._getframe: the own_fg refusal calls it too); Python's Report is
captured by wrapping ins.Report.
Fixtures: the 31 pv folders x 7 api/bitness x 23 options (sampled; 1142
incl. the 15 late-refusal ones); uninstall over every pv folder x 3
layer-list/gpupref variants, every record shape in base/folders, and 33
hand-made records (absolute entries inside/outside the game, ../ entries,
nested backups claimed/unclaimed/no record, seven "sidelined" shapes,
eight remix shapes, DXVK logs, the Logs folder, a legacy record + legacy
suffixes, a read-only record, read-only files, a file named only the
suffix, a folder named like a backup, no record with and without Remix,
an undecodable record).
Fast loop: a small script that runs requests() and asks only the ops it
is given (python + probe), printing the first differing spot - the
full run copies a folder per question and takes minutes.

Diff: pre 1142 + uninstall 242 = 1384 new questions; full run then 17909 (19 game
folders), 0 differ. Mutations
caught: "copy:: {name}" -> 32 differ, "restored:  {oname}" -> 31.

(Phase 2's NEXT items 1-4 are done or carried into Phase 3 below.)

## Phase 3 (fourth agent, 2026-11-27): install() end to end, update all

### Done and diffed
src/route.rs: install() whole = refuse_first + install_pre + install_rest
(3319-4610): the previous route's uninstall (log discarded), _purge_foreign_
addons, _sideline, the emulator backend switch (games::emulators), fresh =
nothing of ours here; the try block as try_body(); the three except arms
(PermissionError / RateLimited+Unavailable / Exception: disk-full note, the
install's own refusal as STOP_NOTE, Unreachable / net_kind words, bare
re-raise); the quarantine check; clear_failure, _set_gpu_pref,
_write_manifest(complete) + _finish_record, prefs.add_install.
Helpers: sideline, purge_foreign_addons, write_atomic, write_manifest,
finish_record, roll_back (Rewrite closure), overlay_key_pref,
ask_for_the_pass, extract, copy, place_entry, place_family (pointer
identity for `x is not e`), swap_nested_dlss, set_gpu_pref,
install_feeder_parts, install_vort, feeder_config, addon_config,
overlay_key_step, bridge_cfg, renodx_addon (local build, SF, the driver /
OpenGL / feeder pins). Ctx = begin/dl/log; begin returns PyResult (the
window's Stop raised from on_step).
PORTED = upstream, native, bridge, renodx, feeder. Any other route answers
{"err": "Unported"} right after install_pre (before the previous route
comes out): remix (3409-3606), optiscaler (3608-3826), standalone
(3968-4012, 4254-4283, its config branch), uplift (_install_uplift 1331,
its config branch) are NOT ported. REFramework / DXVK / MFG / VR / Vulkan
layer steps are ported but only Vulkan and VR are reached by the fixtures
(REFramework/DXVK/MFG need their archives in the comp cache: add them).
src/updateall.rs: update_all(targets, log) = ctl_library.update_all's
worker (options_from_manifest, anti-cheat read again, install, stop on a
lost record), returning the queue messages in order.

### Harness (probe ops "install", "update_all"; side.rs)
"install": "seq" of {"do": "install", "opt", "stop_at"} | "uninstall" |
"attrs" | "lock" (the probe/Python open the file with share mode 0 and
hold it) | "unlock"; each step answers r, log, steps, rep, provider,
renodx_local, the tree (hashes of settings.json, the record and c/ blanked;
a locked file hashes as "locked") and the record parsed ("man" is its
folder). LOCALAPPDATA points into the side ({side}/lad) for the Vulkan /
OpenXR layer folders. Components: _comp(base, drop) builds hand-made
archives once (ReShade setup = MZ stub + zip with >1 MB DLLs holding
"ReShade", add-ons, dlssnr/dlss/dlssd/renodx zips, feeder zips per tag,
LumeniteFX, VORT) copied to {side}/c/cache, so download() never fetches;
_inst_net(variant) answers the APIs (reshade.me, upstream, bridge, RHI,
feeder list, shader headers). "update_all": the REAL
LibraryControl.update_all over a fake window (shell says yes, queue is a
list, the thread runs in place, ctl_library.log stubbed); "prep" installs
first, "attrs" after.
Questions: 19 opts x pv folders (4 folders x DX11/Vulkan/DX9-32) = install
then uninstall; 50+ scenarios x (with/without the game's own nvngx_dlss.dll,
d3dcompiler_47.dll, ReShade.ini): reinstall, route switches, read-only
ReShade.ini / preset / game DLL, locked game DLL / dxgi.dll / dlssnr,
read-only record (the did-it-stick False path), Stop at steps 0-3 fresh /
reinstall / switch, missing download, timeout, an HTML page for a zip,
reshade.me down, the RHI API down / 403, foreign keys in dlss5-bridge.cfg
and dlss5-feed.cfg, legacy bridge, orphaned feed add-on, the game's own
nvngx_dlssd.dll, overlay_key 121/"F10"/36/"0x24"/99999/-3/[1]/2.9/True,
their LumeniteFX / VORT, carried keys; update_all x 4.
Fast loop: a 60-line script (not kept in the tree) that walks requests(base, []),
keeps one op (and a substring of the request), asks py_answer and
rustdiff.Probe("installer") and prints the first differing JSON path.
Mutation: the rollback log line -> 22 differ.
Diff after Phase 3: full run 18322 questions (19 game folders), 0 differ;
clippy clean.

### Python findings this phase
- installer.py:4651-4721 uninstall without a record (HIGH): it cleans up
  by known names, and the list holds nvngx_dlss.dll and ReShade.ini. A
  fresh install that fails is rolled back, which deletes the record; the
  game is as it was. Pressing uninstall then deletes the GAME's own
  nvngx_dlss.dll and ReShade.ini (scenarios lock-game-dlss,
  timeout-dlssnr, html-dlss, rate, with game files). Port copies it.
- sources.py:969 rhi_catalog (MEDIUM): an API answer that is a JSON object
  (a 403 rate-limit body that _json returns) is iterated as a list:
  AttributeError "'str' object has no attribute 'get'" ends the install
  after ReShade was written (rolled back), instead of the rate-limit words.

### Divergences this phase
- reshade_ini, prefs, feedcfg errors carry the class only: ini_e()
  recovers an OSError's text by opening the file it writes for append
  (nothing changes) and printing it CRT style; a non-OSError keeps "".
- the window's progress callback (prog) is called with the same values
  but nothing compares it.
- update_all: log.exception's traceback lines are not produced.

### NEXT (Phase 3's list: 1 and 2 done in Phase 4, see below)
3. disk full is not injected (no small volume in the harness).

## Phase 4 (fifth agent, 2026-11-27): every route, the engine steps

Diff after Phase 4: full run 18487 questions (19 game folders), 0 differ;
the new questions alone: routes 119 + engine 42 + update all 2 (+2 added
scenarios). Mutations (one string each in remix / optiscaler / standalone /
uplift) -> 83 of 119 route questions differ, every route family caught;
reverted. Clippy clean. install() is now ported whole.

### Done and diffed
src/routes.rs: remix_body (3409-3606, finishes inside the try: clear_failure,
_set_gpu_pref, the record, add_install, prog), opti_body (3608-3826, finishes
inside the try without clear_failure/add_install; `oproxy` handed back for
the except arms' `oproxy or proxy`), place_own_fg (1429), standalone_parts
(3968-4012, the zip and the loose-file shapes), dlssg_step (4254),
install_uplift (1331), shader_route_config (the Uplift / standalone arms of
4398-4432), shader_headers (shared with the feeder now). route.rs: try_body
returns Ok(true) for the two routes that finish inside it (install_rest then
returns at once - no quarantine check, as in Python), the renodx step is the
four-way branch, Ctx::dl's body is dl_with (optiscaler.install takes it as
its Dl). PORTED and the "Unported" answer are gone: every route runs.
RuntimeError (and its subclasses RateLimited/Unavailable/WrongContent) out of
optiscaler.resolve/install becomes InstallError(str(e)), as Python does.

### Harness additions
- seq step {"do": "write", "write": [[rel, text]]} on both sides (a mod
  replacing its runtime between installs).
- components.remix_runtime_stamp is [size, mtime_ns]: the time is the side's
  own copy time, so both sides blank [1] to "t" in "rep" and "man".
- _comp: ReShade setup now carries ReShade64.json / ReShade32.json /
  ReShade64_XR.json (rustdiff.vulkan's GOOD64/GOOD32/_xr) - before, every
  Vulkan and VR install died on "does not contain ReShade64.json"; dlssg zips;
  remix runtime (d3d9.dll must start "MZ": net._looks_right refetches a .dll
  that does not); OptiScaler zips under optiscaler._archive_name (full, no FG
  libraries, a folder-wrapped one, one without OptiScaler.dll for #364);
  standalone 64-bit zips (full / no StandaloneBoundary.fx / no
  DLSS5_AIO_Feed.fx) and the loose files; GITC-Uplift v1.0 / v0.9 (no
  UpliftMask.fx) with a SHA256SUMS.txt (mixed case, a junk line); REFramework,
  DXVK tar.gz (v2.7.1 and a v0.1 without x32/d3d9.dll), the MFG unlock and
  Ultimate ASI Loader zips.
- _inst_net: the APIs of all of those; variants sa-loose, sa-noboundary,
  sa-nofeed, sa-missing, up-badsum, up-nosums, up-old, up-none, api-down,
  no-dlssg, rhi-503, refw-none, dxvk-old, mfg-shape, mfg-list, mfg-noloader.
- _route_requests (remix 33, optiscaler 49, standalone 23, uplift 19):
  install/uninstall, reinstall, switches, swap / reswap / the mod's own
  runtime returned (with and without the pass, locked backup, locked
  runtime), conf without final newline or holding the key, locked and
  read-only rtx.conf, every fork build (sm 89 given for the MFG package),
  own_fg with stored files, hand-opti / foreign-dxgi / unreal folders, locked
  dxgi.dll / dlssnr, read-only OptiScaler.ini / ReShade.ini, Stop at 0-4,
  downloads that do not arrive, APIs down. _engine_requests (42): REFramework
  (re, re-backup, locked dinput8, no asset, no zip), DXVK on DX9 32/64, DX8,
  DX11+dxvk, Vulkan-set DX11, Source bin/ and bin/win64, a game wrapper
  d3d9.dll, MFG on DX12/Vulkan/DX11/RTX 50, every MFG failure shape.
  _update_route_requests (2): update all over those records.
- "gpu" in kw must be a TUPLE: _inst_req concatenates list values.

### Python findings this phase
- WITHDRAWN: Phase 3's "sources.py:969 rhi_catalog (MEDIUM)". The "rate"
  fixture hands the fake a 403 RESPONSE ({"status": 403}); real urlopen
  raises HTTPError for every 4xx/5xx, and _get turns 403 on api.github.com
  into RateLimited. The same holds for {"status": 503}: the JSONDecodeError
  the no-rhi / no-reshade-site scenarios end in is the fake's, not Python's.
  Realistic outages use {"exc": {"cls": "HTTPError", "code": ...}} (variant
  rhi-503 / api-down). The HIGH uninstall-without-record finding stands (it
  is reproduced with the lock and the timeout too).

### Not reached
- the 7-Zip/tar path of optiscaler.install (RealSys; every fixture is a zip).
- InstallError's implicit __context__ (Python `raise X` inside except) is not
  carried; only note_failure's text would show it, and nothing compares it.

## Divergences
- options_from_manifest: a non-string truthy "proxy" on an OptiScaler record
  becomes its str() in Options.opti_proxy (Python keeps the list/number in
  the dataclass field and fails later, at the file name). Not in the fixtures.
- Big ints in answers print as {"bigint": "<digits>"} on both sides.
- exc_text (note_failure's text): a Rust error has no frames, so the text is
  what format_exception prints for an exception never raised - no
  "Traceback / File ..." lines. diagnose's _install_crash keys on
  'installer.py", line N, in' frames: the diagnose port must take this text
  as an install crash by where it came from, not by frames.
- uninstall's remix line "could not edit {conf}: {e}": remix's PyErr carries the
  class only, so the Rust line ends in the class name, not the OSError text
  (no fixture reaches it: needs a read-only rtx.conf).
- uninstall: a provider past i64 in the record goes to
  remove_our_techniques as None (Python passes the big int).
- running_processes: tasklist output decoded as UTF-8 (lossy); Python uses
  the locale codec (cp1254 here) and a 15 s timeout (none here).

## Gotchas
- json "null" in the record is "no record" (and stops the legacy search).
- read_text(encoding="utf8"): UnicodeDecodeError ESCAPES _previous_manifest
  (only OSError/JSONDecodeError caught); a BOM is JSONDecodeError (skipped).
  RecursionError escapes too.
- `x in notes`: a str notes is a substring test, a dict a key test, a number
  TypeError (py_in).
- Python 3.13 rglob/glob with a literal name returns the PATTERN's spelling
  and checks lexists (symlinks not entered).
- mfg carries private copies of find_dlss_files/_ini_set: leave mfg alone.
- pyfs::is_file raises where pathlib 3.13 does (not ENOENT/ENOTDIR/...): use
  `?` where Python does not catch, unwrap_or(false) inside its try blocks
  (the sideline loop in preview is one: an OSError ends it quietly).
- remix's enable_key returns remix's own PyErr(&str): map it.
- the probe's `answer` returns the whole answer: Some(res(..)), not
  ok(res(..)) (that nests {"ok": {"ok": ...}}).
- Bash heredocs with doubled backslashes are refused by a hook: write edit
  scripts with the Write tool.

## Python findings so far
- installer.py:5093-5096 _delete (MEDIUM): CPython 3.13's Path.chmod on
  Windows writes FILE_BASIC_INFO, where attributes 0 mean "unchanged", so
  a file whose ONLY attribute is read-only (no ARCHIVE) stays read-only;
  the last unlink fails and uninstall says "could not remove: x (locked -
  is the game or its launcher still running?)", keeps the record with
  complete False, and every later uninstall says the same. Read-only plus
  any other attribute works (probed: 0x1 -> 0x1 fails, 0x3 -> 0x2 and
  0x21 -> 0x20 delete). The port copies it (delete()).
- installer.py:5050 uninstall (MEDIUM): `man.unlink(missing_ok=True)` is
  outside any try: a read-only record raises PermissionError after every
  file is already gone - a crash for a finished uninstall (un/ro-record).
- installer.py:4802 uninstall (LOW): a file named exactly
  ".dlss5-autopilot-backup" anywhere under the folder (the rglob net's "*"
  matches empty) makes with_name("") raise ValueError outside the try:
  uninstall crashes before anything is restored (un/only-suffix).
- installer.py:4640-4700, 4862, 4917 uninstall (LOW, foreign writers #69):
  a record that is not a dict (list, null, string), "files" a number, a
  non-string entry, "remix" a string or list, "sidelined" holding a
  number, a non-string "exe" with "dxvk" set: each raises
  AttributeError/TypeError out of uninstall; an undecodable record is
  UnicodeDecodeError (only OSError/JSONDecodeError are caught). Nothing is
  removed for those folders.
- installer.py:2863 options_from_manifest copies a non-string "proxy" into
  opti_proxy as is; :2821 a provider "²" (isdigit but not int())
  raises ValueError out of options_from_manifest (update all on that game).
- installer.py:3205-3243 vs 3251-3317 (HIGH, refuse-before-the-first-write):
  a hand-installed OptiScaler under the proxy name is backed up and DELETED
  (3213-3219), and _clear_stale_reshade (3242) renames or deletes ReShade
  copies under other names, BEFORE the late refusals - feeder on DX10 with
  an old pinned tag, BUILTIN or helper mode on an old tag, GITC-Uplift with
  an old cached ReShade (OPTI's card/own_fg refusals skip both writes).
  Those raise outside the try at 3378: no rollback, no record. A previous
  install's ReShade under the old name is sidelined while the rest stays;
  the hand OptiScaler is gone with a backup file and no record.
- installer.py:2985 preflight (MEDIUM): tempfile._mkstemp_inner retries a
  PermissionError on Windows while os.access(dir, W_OK) - True for every
  folder - so a folder the ACL refuses is retried 10000 names and ends in
  FileExistsError "[Errno 17] No usable temporary file name found". The
  PermissionError branch (and the Xbox hint) cannot fire for it; the person
  reads "Cannot write into ...: [Errno 17] ..." after the window has waited
  minutes. Read from CPython's tempfile source; the live test (a scratch
  folder with a write-deny ACE) ran ~30 minutes and printed nothing, so
  the exact outcome is NOT confirmed - re-run it from a script file. The
  port copies the source's rules.
