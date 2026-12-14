# backend: the real core behind the window controllers (dlss5-backend)

State 2026-11-28: green. `python _tools/rust_diff.py backend` = 1743
questions, 0 differ, with the 19 game folders on this machine (python
1632 s, rust 706 s). A mutated default overlay key in calls.rs ("Home" ->
"End") was caught (every standalone install question). `cargo clippy -p
dlss5-backend --release --all-targets` clean; `cargo test -p
dlss5-backend` 3 tests. No file in the 19 game folders changed during the
runs (checked by mtime).

## What it is

`dlss5_backend::Backend` implements

- `dlss5_ctl_game::Core` (`call(name, args)` / `call_with`): `src/calls.rs`
  dispatches every name in `NAMES` (= ctl_game's call table) to the ported
  crate. An unknown name is `LookupError("backend: no core call named ...")`.
  `cargo test -p dlss5-backend` checks the table against the page's own
  sources (every `"module.name"` ctl_game passes is in `NAMES`), that every
  name in `NAMES` reaches its own arm, and that an unknown one raises.
- `dlss5_ctl::Backend` (Core + LibraryCore + DlssCore + VideoCore +
  WatchCore): `src/ctl.rs`, mostly through the same `dispatch`, so both
  pages read one answer. update all is `dlss5_installer::update_all`.

Seams (fields of `Backend`; `Backend::live()` is this PC):
`world` (autopilot World: process table, launch), `machine` (diagnose
Machine), `video` (dlss5_video::Video), `clock`/`mono`, `visual` (the
window's pictures, cover art and clipboard - `Visual`, implemented by the
egui layer over dlss5_ui::art/imaging; None = RuntimeError "<call>: no
window to ask"). Downloads go through `dlss5_installer::net()` (one Net, as
Python's net/sources are module globals). The Lookout's events are queued:
the window drains `Backend::lookout_msgs()` into `Ctl::handle`.

## Changes outside this crate (all found by the real-core diff)

- ctl_game `apply_enrich` applied only api/api_why/api_detected/bitness/
  exe_warning/kind/error; Python's enrich also moves exe (a chosen exe that
  is gone falls back to the first candidate), candidates, install_root,
  emu and an emulator's name. It applies those too now.
- ctl_game's autopilot install hook posted every installer event as a log
  line (a step showed as "0"); Python passes on_log only, so it posts the
  "log" events only.
- probe answers are never printed and read back: serde_json's parser
  rounds a float's last digit (an mtime came back one ULP off).

## Seam change outside this crate

`dlss5_ctl_game::gj` (a game as a Core argument) carried only
`{name, dir}`; the real core installs from the whole game (exe, api,
bitness, emu, install_root). It now carries every Game field, and
_tools/rustdiff/ctl_game.py's `jv(Game)` (`game_arg`) the same keys.
`python _tools/rust_diff.py ctl_game` stayed 2722 questions, 0 differ.

## Diff (_tools/rustdiff/backend.py, probe-backend)

The SAME scripts as ctl_game.py and ctl.py (their scripted core answers
dropped), plus install scripts on installer.py's preview folders with its
hand-made archives in the download cache and its fake network. Both sides
record every core call with its arguments and its answer (ctl_game) or as
the stubs recorded it (ctl), everything the window was told, the
snapshots, and the whole side folder tree afterwards.

- one fresh process per question per side (a Python worker started with
  `-I`, a probe child), LOCALAPPDATA/APPDATA/USERPROFILE inside the side
  folder; both sides are copied from one template by the Python side
  before either runs; "{side}" in every answer.
- writers (install, uninstall, autopilot, enable_nr, feedcfg.write, DLSS
  update/restore, update all) refuse any folder outside the side with
  PermissionError on both sides; nothing launches (autopilot popen and the
  video calls raise OSError "the diff launches nothing"); the installer's
  seams (fake winreg, graphics preferences in memory, gpu, sleep) are set
  around the install calls exactly as installer.py sets them; the Lookout
  is never started; the autopilot's waits run on a clock 25x fast.

- normalised on both sides before comparing: the side folder in every
  spelling (as is, lower-cased, JSON-escaped; also inside files before
  hashing), a float within an hour of the wall clock ("<now>": an install
  record's mtime), a traceback string to its last line (Python's
  last_failure keeps format_exc(), Rust the exception line). The download
  cache's archives are compared by size only.
- questions are de-duplicated with the scripted answers dropped: 1228
  game-page scripts, 264 four-page scripts, the install scripts, plus the
  real-folder scripts when game folders are on.
- `python _tools/rust_diff.py backend` (slow: two fresh processes per
  question, ~2-4 s each; Python dominates). For a quick look at one slice
  with a structured diff, see the scratch `be_try.py` pattern: requests(),
  py_answer, Probe("backend").ask.

## Deliberate, in the diff only

- the Lookout is never started (a live poller would see whatever runs on
  this PC); `lookout_start` is recorded only. Backend::lookout_start is real.
- video calls that launch or download (player, yt-dlp, ffmpeg, webcam,
  screen capture, toggle_nr, list_cameras, clipboard) refuse with OSError
  on both sides; the backend's real bodies call dlss5_video.
- art/imaging/clipboard: the backend has no window (`visual: None`), so
  RuntimeError "<name>: no window to ask"; the Python side raises the same.
- du.running's process list is recorded as "procs" (it is the live table).
- update all with any target outside the side folder is refused whole in
  the Rust recorder; such scripts are not asked (they would install into
  this PC's games on the Python side's first target).

## 2026-11-28 (later): the real exe

Full `python _tools/rust_diff.py`: 363350 questions, 1 differ, a remixdl
install whose fake download came back empty on the Rust side once under
load (rust 10.9 s on one rerun: Defender scanning the fresh zip). Three
reruns of `rust_diff.py remixdl` gave 407 / 0 differ each; remixdl and net
were not touched. Backend 1743 / 0, installer 18487 / 0, dlssupdate 527 / 0,
ctl 5483 / 0, ctl_game 2722 / 0.

## The window's own names (src/window.rs, 2026-11-28)

`WINDOW_NAMES`, answered by `Backend::window` from dispatch's fallthrough
(kept out of `NAMES`, which is the game page's diffed table):

- update.check -> [newer, latest, url]; selfupdate.running_exe / fetch
  (call_with "prog" [done, total]) / apply_and_restart / settle (app.py's
  default version "").
- app.report_bug(req) -> {"text", "body"}: diagnose issue_body (route from
  the install record, else the page's; installer.last_failure; the shown
  diagnosis or its `answered_from`; log tail/path/last_error) + issue_url +
  reportout.deliver (save, clipboard through Visual, browser through
  `Backend.opener`). app.to_clipboard -> Visual::set_clipboard (false with
  no window). reportout.save_zip(body, dir, name) -> path or null.
- remixlist.BUILT_IN / MODS / MORE / for_library ([[index, mod]] over the
  page's games), remix.is_remix_game, remixdl.installed / install
  (call_with "log" [text], "prog" [done, total]) / remove (NotAModError).
- openxr.existing_registration / is_ours / unregister (through
  dlss5_installer::openxr(), so the installer's registry seam applies).

`Backend.opener` (webbrowser.open) is `shell_open`: ShellExecuteW, or only a
log line when DLSS5_UI_NO_BROWSER is set. `Backend.wake` is set by the window
(`WatchCore::lookout_wake`, a default no-op in dlss5_ctl): the Lookout's
callback calls it after queueing, the controller thread then drains
`WatchCore::lookout_msgs()` (Work::Look in ui's rt.rs). No polling.

`Visual` gained `set_clipboard` (put + read back, line ends aside). It is
implemented by dlss5_ui::visual over art/imaging and the Win32 clipboard;
dlss5-autopilot and ui-real hand it in.

Also closed: update all posts each message the moment the loop reaches it
(dlss5_installer::update_all_each; update_all is the same loop collecting),
and du_update passes the window's progress callback into
dlss5_dlssupdate::update's new last parameter (followed by each download).

Tests (`cargo test -p dlss5-backend`, 5): besides the three above,
`every_fake_name_is_answered_by_the_real_backend` (the ui pages' call
names plus every check fixture's answer keys that no trait method of the
fake stands for; gpupref.other_gpu, an installer seam record.py records,
is skipped) and `every_window_name_is_dispatched` (each name's arm is in the
source; the harmless ones are called in a scratch folder). Mutating
"update.check" in WINDOW_NAMES fails both.

## Self-update (2026-11-28)

The window's update.check / selfupdate.fetch call dlss5_update::check_rs and
dlss5_selfupdate::fetch_rs: only the release asset DLSS5-Autopilot-rs.exe
counts, so a Rust build never downloads the Python one (PORTING.md,
Divergences, and the Phase 6 note for release.yml). No release carries that
asset yet, so a Rust build offers no update until release.yml uploads it.

## 3.0 core names (2026-12-13)

The 3.0 window asked 28 core names that calls.rs did not dispatch; each fell
through to "backend: no core call named ...". They are wired now:

- calls.rs NAMES holds every name a page asks through its Core (Python's
  `Real` in _tools/rustdiff/backend.py records only NAMES, the Rust
  Recording records every call, so a page-asked name must be in NAMES).
  Added: autopilot.launch_line/playnite_action/shortcut_files/steam_running/
  steam_shortcut, benchmark.cancel/remember/request/state, clip.record,
  community.page_settings/settings_of/untried_note/worked_settings,
  gpu.amd_card/amd_refusal, installer.crash_offer/game_updated/
  remember_working/repair/rollback/rollback_check/worked_versions,
  pe.cheeky_warning, prefs.launch_args/set_launch_args, probe.read,
  sharecard.make.
- v30.rs: the arms for those names and V30_NAMES, the names the window
  computes directly or the ctl modules reach (probe.state, setcode.*,
  stream.*, mirror.*, dlss.built_in_nr*, ...). They stay out of NAMES so
  the Python recorder does not see a call Rust never makes. V30_ACTS are
  the ones a test never calls (they launch, write or record).
- Dispatch order: calls.rs arms, then window() (WINDOW_NAMES), then v30().
- clip/src/machine.rs ports core/clip.py's recording half (ffmpeg, nvenc /
  ddagrab probe, the window, SendInput) so clip.record and the watcher's
  clip_poll have a real Rust side. WatchCore gained probe_verdict and
  clip_poll.

The permanent check: tests.rs `every_window_call_name_is_registered` reads
every name passed to c()/call/call_with in the ui, ctl and ctl_game crates
(literal, both arms of an if/else, and the DYNAMIC table for computed
names) and fails on one that is not dispatched; a computed call site the
table does not read also fails. test_all has the Python twin ("3.0: every
core name the Rust window asks is registered in the real backend"). Taking
"stream.notes" out of V30_NAMES fails both. `every_v30_name_is_dispatched`
calls the read-only names in a scratch folder and checks their shapes.

The backend diff (rust_diff backend): 2104 differ at the start (the harness
predated 3.0), 55 after the probe and harness caught up, then these five
classes, each settled by a targeted replay of the dump:

| class | n | cause | fix |
|---|---|---|---|
| rename/remove steps raise | 20 | probe-backend ctlrun.rs lacked the 3.0 card-menu ops | ops copied from probe-ctl.rs |
| mirror.default_dir | 15 | each Python worker made its own log folder (mkdtemp) instead of the parent's DLSS5_LOG_DIR | rustdiff.log_dir reuses DLSS5_LOG_DIR; both products write to <log folder>\mirror |
| stale proofs | 15 | rollback-record (12) and ctl-fault-folder (3) are fixed in core/, so Python gives the port's answer | proofs removed from fixed/backend.json (now empty, deleted) |
| fault_in_this_folder | 3 | core/ui/ctl_game.py read bin2\x.dll as inside bin (substring) | core/ takes the port's separator rule; ctl_game twin retired; test_all check |
| sharecard.make | 2 | the worker runs python -I, which drops the user site where Pillow is | the worker adds the parent's user site; a PNG is compared by pixel size, a card-name stamp within the hour as <now> (both sides) |
