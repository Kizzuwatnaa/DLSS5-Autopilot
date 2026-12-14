# ctl + app handoff (2026-11-28)

## State

| module | crate | diff |
|---|---|---|
| core/ui/ctl_library.py | ctl (library.rs) | in `ctl`: 5483 questions, 0 differ, mutation caught |
| core/ui/ctl_dlss.py | ctl (dlss.rs) | in `ctl`, mutation caught |
| core/ui/ctl_video.py | ctl (video.rs) | in `ctl`, mutation caught |
| core/ui/ctl_watch.py | ctl (watch.rs) | in `ctl`, mutation caught |
| dlss5_autopilot.py | app | 1944 questions, 0 differ, mutation caught |

`python _tools/rust_diff.py ctl app` - both clippy clean (`--all-targets`).

## Shape

- `dlss5_ctl::Ctl` holds the four controllers' state (`lib`, `dlss`, `video`,
  `watch`); every method takes `(&mut dyn Window, &dyn Backend)`.
- `Window` = View + LibraryView + DlssView + VideoView + WatchView (the egui
  layer implements it). `Backend` = Core + LibraryCore + DlssCore +
  VideoCore + WatchCore. Each module's doc comment lists its traits.
- Workers: `View::spawn(Job)`; a Job runs with `&dyn Backend` and a poster;
  what it posts is a `Msg`, fed back to `Ctl::handle` on the window thread.
  Timers: `View::after(ms, Timer)` -> `Ctl::timer`. Banner/toast/menu
  actions come back as `BannerAct`/`ToastAct`/`MenuAct` through
  `banner_pick`/`toast_pick`/`menu_pick`; picture menu via `picture_pick`.
- Games are `G` (Arc<RwLock<Game>>): one shared object, `is` = pointer.
- The game page (ctl_game, other crate) owns: shown game, the job flag
  (`job_busy`/`job_action`), open_game, forget_diagnosis, autopilot,
  support_ready, set_game_result, and the ctl_game helpers in WatchCore.
- `dlss5_app::main(argv, &dyn AppCore, &mut dyn Out, start_window)`;
  `dlss5_app::Real` is AppCore over the ported crates (used by the real-mode
  questions: --check on the 19 game folders, LOCALAPPDATA in scratch).

## Diff

- ctl: Python's real mixins in a recording fake window; core calls are
  RECORDED STUBS on both sides (answers scripted per call). Real on both
  sides: Game.installed and os.stat on the game folders, and the pure
  helpers (cause_of, record_lost, route_failed, why_next, route_name,
  for_game, game_class, drop_never_ran, outdated, looks_like_url).
  Scenarios x perturbations (every core call raising, cancel, hostile
  prefs/caches) in `_tools/rustdiff/ctl.py`.
- app: "stub" mode records every call; "real" mode runs the read-only calls
  for real (Python modules / dlss5_app::Real) and stubs every writer.

## Not done yet

- A real `Backend` for ctl (the ported crates behind each Core method). The
  probe's `Stub` shows each method's contract. `LibraryCore::update_all`'s
  real body is `dlss5_installer::updateall::update_all` (its loop is diffed in
  installer's questions; the ctl diff stubs the installer calls inside it).
  `art.listen` (covers found online -> `Msg::Art`) is the window's to wire.
- app.py's `_pump` JOB_ENDS reset and "!! internal error" line are the
  window's: `Ctl::handle` returns the error instead.

## For dlss5-core (to hoist)

- `py::path::abspath` keeps GetFullPathNameW's trailing separator; Python
  3.13's abspath drops it. ctl's `watch::folder_key` normalises after it.
