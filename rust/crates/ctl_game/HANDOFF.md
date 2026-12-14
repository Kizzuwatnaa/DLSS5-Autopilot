# ctl_game: core/ui/ctl_game.py -> dlss5-ctl-game

State 2026-11-28: phase 1 (the controller) green.
`python _tools/rust_diff.py ctl_game` = 2722 questions, 0 differ, with the
19 game folders on this machine (2361 with `--fixtures`). Mutations caught:
a changed stop sentence (2 differ), `fg` shown on any non-DX11 api (41
differ). `cargo clippy -p dlss5-ctl-game --release` clean.

## Layout

- `src/lib.rs` - the seams (Core, View, Post/Job, Msg, Timer, pump), the
  JSON helpers, and the module functions ctl_watch also imports
  (event_epoch, last_log_write, session_start, crash_is_this_session,
  fault_in_this_folder, fault_while_closing, crash_counts,
  note_closing_fault, waiting_verdict, crashed_waiting, CLOSING_FAULT_NOTE,
  stopped_reason, first_sentence, api_label, route_rows). They take
  `&dyn Core`; the ctl agent can depend on this crate for them.
- `src/control.rs` - GameControl's state, enter_game/_on_entered, routes,
  shown_setting, set_setting, set_api/bits/exe, reset, changed, catalog,
  choices, auto_says, opts(), handle() (the queue), timer().
- `src/actions.rs` - install, autopilot, uninstall, start, preview,
  versions, compare, folder, own renodx / frame generation files,
  profiles, settings_from.
- `src/diag.rs` - community notes, hdr note, diagnose, Windows' fault
  record and crash_overrides, autotune, apply_tune, share_result,
  use_seen_exe, route_steps.
- `src/bin/probe-ctl_game.rs` - ScriptedCore + recording View + script
  runner + snapshot.
- `_tools/rustdiff/ctl_game.py` - the same fake window around Python's real
  GameControl, and the questions.

## The View trait (for the egui layer)

Pull-based, like the Python page: the window reads pub fields and queries
(`shown_setting`, `changed`, `choices`, `auto_says`, `route_label`,
`level`, `opts`, ...) every frame, and calls the handlers with
`&mut dyn View`. View is what the controller writes and asks: `write`
(log line + tag), `refresh(page, soft)`, `status`, `busy`, `toggle_log`,
`open_settings`, `paint_progress`, dialogs that block for an answer (`ask`,
`ask_text`, `error`, `info`, `pick_file`, `pick_files`), `open_url`,
`open_compare`, timers (`after(ms, Timer)` / `after_cancel`; on fire call
`GameControl::timer`), `spawn(Job)` (run off the UI thread; the job posts
`Msg`s; hand each to `pump`/`handle` on the UI thread, in order), and the
app's other controllers (`forget_row`, `dlss_reread`, `remember_library`,
`watch_refresh`, `check_stale`, `watch_on`, `offer_crash_report`,
`remember_plan`).

The App's shared fields (`busy`, `verdicts`, `plans`, `sm`) are pub fields
on GameControl; the app keeps them in step with the library controller.
A Game is held by value: after set_api / set_bitness / set_exe the window
takes `ctl.game` back into its library list (forget_row gets it). Python
mutated the one shared object; identity is `Game::id`.

## Core (the controller's way to the ported crates)

`Core::call(name, args) -> PyResult<V>` named after the Python function;
`call_with` for the calls that report back while they run
(installer.install: step/prog/log; installer.uninstall and
optiscaler.enable_nr: log; autopilot.run: the hooks options/log/stop/
install). Args: a game is `{"name", "dir"}`, Options are
dataclasses.asdict (`opts_json`), paths are str(), keyword arguments are
one trailing object. Answers are the Python return value as JSON (a
dataclass as an object).

Every name the controller calls:

anticheat.detect, autopilot.{may_start,plan,plan_reasons,run,start,summary},
autotune.{cost_lines,history,measure,ran_at_exact,remember,shared,suggest,written_after},
community.{advice,cached,class_line,driver_note,fetch,for_game,issue_url,measured_note,next_route,record},
components.{check,summary},
diagnose.{_installed_at,_last_feed_session,_last_run,_manifest,_opti_log,_tail,analyse,chain._other_standalone},
feedcfg.write, games.{_recorded_exe,api_override,enrich,set_api_override,set_bitness_override},
gpu.{detect,driver_version,hdr_on,no_dlss_here,other_vendor}, gpupref.hybrid,
installer.{_previous_manifest,check_supported,install,last_failure,machine_leftover_text,options_from_manifest,other_ngx_hooks,plan,preview,preview_lines,reliability,uninstall,wants_dxvk},
log.{exception,write}, mfg.applies, net.{disk_full_message,is_disk_full},
optiscaler.{enable_nr,is_optiscaler}, ownfg.{available,forget,forgotten,identify,store},
pe.detect_api, prefs.{find_renodx,get,is_renodx_sf,remember_renodx,set_,vulkan_games_or_none},
profiles.{delete,describe,is_builtin,list_profiles,load,save}, reengine.detected,
reshade_ini.overlay_key_name, sources.{feeder_releases,last_fallback,rhi_catalog},
time.time, vulkan.machine_leftover, watch.{Recorder,Recorder.add,last_sighting},
wincrash.{describe,last_crash}.

Pure tables and functions are called directly from the ported crates (and
run for real on both sides of the diff): dlss LABELS/CONFLICTS/fit/quirks/
driver_warning, community::game_class, optiscaler/feedcfg/reshade_ini
tables, ownfg label/dests/recipes/recorded/UNTRIED, sources::feeder_key,
gpu::tier_note/AMD_ANSWER, anticheat::swap_message, games emu_api/APIS/
XBOX_EXE_CHOSEN, verdicts::outcome, installer record_lost/proxy_name/
RESHADE_PROXIES, video::CHECKLIST, net notes, remix::LOG,
diagnose_model::standalone_log/drop_never_ran/FEED_LOG.

## What the diff stubs, and what it reads for real

Recorded stubs: every Core call (scripted answers in the question; the
same JSON to both sides). Real: the folder reads the controller makes
itself (ReShade.log / OptiScaler.log / the standalone log stamps and
mtimes, nvngx_dlss.dll beside the exe, the seen exe's is_file/parents,
Game.installed, Path.resolve) - on scratch fixtures dated to one moment
(2023-11-14 22:13:20 UTC) so a fault can be placed a second after them,
and on this machine's 19 game folders read-only. The standalone log's
LOCALAPPDATA is moved into the scratch folder per question ("lad").
Nothing is installed, no settings/registry/network is touched.

## Python lines no question reaches (all checked)

- widget failures the Rust View cannot have: game_page.settings_open,
  root.after / after_cancel, game_page.paint_progress, shell.status
  raising (ctl_game.py 488, 1201, 1210, 1222, 1521)
- `_job_of`'s pre-2.0.0 payload shape (1182): every Msg carries its game
- g None guards behind callers that never pass None (542, 1896, 2052,
  2071, 2342)
- OSError from stat/is_file/resolve on a path that exists (95, 175, 433,
  2359-2366)

## Deliberate divergences

- A traceback has no frames: `tb()` is "Traceback (most recent call
  last):\n" + exc_text (py::err). The diff keeps only Python's last line.
- Options are typed (installbase): a record or profile value of the wrong
  JSON type for a typed field (provider "3", fg "yes") cannot be carried
  into Options; opts_of falls back to the default. Python would carry it
  and fail later. The diff's records/profiles are well-typed; feed/nr
  (free dicts) take hostile values.
- open_folder: a failing browser is RuntimeError (Python: whatever
  webbrowser raised).

## Next

1. The app's Core: a dispatch from the names above to the ported crates
   (installer::install/uninstall/preview, dlss::detect, diagnose::analyse,
   wincrash, autotune, community, profiles, prefs, ...), with the JSON
   shapes the scripted core uses. Diff it by pointing the diff's read-only
   calls (installer._previous_manifest, options_from_manifest,
   check_supported, reliability, plan, wants_dxvk, anticheat.detect,
   dlss.detect, diagnose._manifest/_opti_log/_installed_at, mfg.applies)
   at the real crates on both sides over the 19 game folders.
2. The egui layer implements View (other agent, rust/crates/ui).
