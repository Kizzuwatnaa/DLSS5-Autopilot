# dlss5-ui: handoff

The window's view layer in egui/eframe 0.37 (pinned `=0.37.0`). Phase 1 is
done: theme, kit, motion, imaging, art, win, the icon and the shell are
ported, and there is a preview binary plus a Tk-vs-egui capture. Phase 2 is
the pages.

## Backend: wgpu on OpenGL, else Direct3D 12 (WARP); never Vulkan

`app.rs` picks `eframe::Renderer::Wgpu` with ONE backend per instance:
`hardware_gl()` makes a throwaway GL-only wgpu instance before the window;
when it lists a hardware OpenGL adapter the window's instance is GL only,
otherwise DX12 only. An instance holding both loads both drivers.
- Measured 2026-11-28 on the 4060 Ti (working set / private MB, idle with an
  empty library, then a scanned 15-game library; 3 + 2 runs each):

  | backend | idle | library |
  |---|---|---|
  | D3D12 + GL instance, D3D12 drawn (the old default) | 181 / 221 | 195 / 233 |
  | same, default memory hints (DLSS5_WGPU_PERF=1) | 241 / 401 | 256 / 413 |
  | D3D12 + GL instance, GL drawn | 153 / 206 | 164 / 208 |
  | D3D12 + GL, PowerPreference::LowPower (picks the Ryzen iGPU) | 233-251 / 314 | 256 / 325 |
  | D3D12 + GL, webgl2 limits | 181-192 / 221-229 | 211 / 250 |
  | D3D12 + GL, Fifo, frame latency 1 | 181 / 220 | 191 / 230 |
  | D3D12 only | 150 / 176 | 163 / 189 |
  | WARP (D3D12 only, Basic Render Driver) | 141 / 187 | 159 / 205 |
  | **GL only (the default now)** | **95 / 132** | **107 / 132** |
  | glow (eframe's own GL renderer) | 85 / 94 | 102 / 106 |
  | Python Tk window | 59 / 33 | 78 / 55 |

  glow is ~10 MB lower still but was not taken: it needs eframe's glow
  feature (egui_glow + glutin, +exe size), and when its context fails
  there is no fallback inside one run (the event loop cannot start again
  with wgpu without rebuilding the app closures). MSAA is already off
  (NativeOptions.multisampling 0). The window shows ~85 ms later (the GL
  probe and context: 105-127 ms vs 21-34 ms with D3D12).
- `DLSS5_WGPU_BACKEND=dx12|gl` forces one (a driver whose OpenGL draws
  wrong); `WGPU_ADAPTER_NAME=<part of a name>` picks an adapter and implies
  D3D12 (WARP: "Microsoft Basic Render Driver"). The chosen adapter is
  logged as "window adapter: ..." in every run.
- `adapter_rank` (unit-tested): hardware GL, then hardware D3D12, then
  WARP; software GL (GDI's 1.1, llvmpipe) never.
- No Vulkan: this tool registers ReShade as a *global* Vulkan layer, so a
  Vulkan-drawn window could load the tool's own layer into itself.
- WARP re-checked 2026-11-28 (forced by name): the capture walk drew the
  library, covers and the game pages.
- PrintWindow(PW_RENDERFULLCONTENT) captures both the GL and D3D12 windows.

## Units and DPI

egui runs at one point per physical pixel (`set_pixels_per_point(1.0)`
every frame). Every length goes through `theme::px()` (Python's
round-half-even), and a font of N points is `floor(N * scale * 96/72 + .5)`
px of em, which is Tk's own formula. So every number in core/ui/*.py ports
unchanged. `RunOptions.scale` forces theme.SCALE (a capture draws 350% on
a 100% display). `win::dpi_aware()` sets per-monitor v2 before the window
exists. As in Tk, the scale is read once at the start.

## Fonts

`fonts.rs` loads the same files Tk resolves (`C:\Windows\Fonts` and the
per-user font folder): Cascadia Mono, then Consolas, then Courier New, plus
Segoe Fluent Icons, then MDL2, then Segoe UI Symbol. Segoe UI and Segoe UI
Symbol are fallbacks for missing letters. Nothing is embedded, because the
Microsoft fonts may not be redistributed. Bold Cascadia is the variable
font at wght 700.

GDI rounds advances to whole pixels and spaces lines by the OS/2 Windows
ascent and descent. Each text run therefore carries letter spacing
`(round(adv) - egui_adv)` and `line_height = Tk linespace`, and `place()`
puts the baseline where Tk's anchor box puts it (half sizes rounded down).
The result: `width()` equals Tk's `font.measure` and text lands on the same
pixel rows (checked by crops at 100/150/200/350%).

## What each file is

| file | ports | notes |
|---|---|---|
| theme.rs | theme.py | colours as `Rgb` (hex-exact), GLYPH, px, mono/icons, width, fit, api_name |
| motion.rs | motion.py | ease_out, mix, ink_on (Python's rounding, unit-tested against motion.py's answers); `Motion` is keyed jobs read by `at(key)` each frame; `frozen` puts every animation at its end (captures) |
| fonts.rs | (Tk's font engine) | see above |
| kit.rs | kit.py | the controls, layers, menus, tooltip |
| shell.rs | shell.py | Page trait, Shell, Handle, rail, bottom, log drawer, banner, toast, dialog |
| imaging.rs | imaging.py | GDI+ through windows-sys: picture, gradient_band, backdrop, exe_icon, brightness, accent (colorsys ported); `texture()` turns RGB into an egui texture |
| art.rs | art.py | find/peek/listen/choose/reset/retry/forget over dlss5-covers and dlss5-games; online lookups only with `set_fetcher(Some(..))` |
| win.rs | win.py + icon_png.py | DPI, screen/desktop, dark title bar (DWM 20/35/36/34), ico beside settings.json, our own HWND by thread, a small PNG reader for the 64 px icon; assets/icon.png and icon.ico are icon_png.py's bytes |
| app.rs | Shell.__init__'s window half | `run(RunOptions, setup, on_frame)`, window restore (#641 rules, `restore()`), egui style, `inject()` |

## The kit (immediate mode)

A page calls the constructors every frame with Tk's canvas coordinates.
Each control answers what happened to it this frame. Ids are stable:
kind + label (or `key`) + occurrence in the area.

- `text`, `glyph`, `rect`/`rect_w` (Tk fill + outline on the edge pixels),
  `line`, `oval`, `image`, `measure`.
- `link(x, y, label, Link{glyph, colour, hot, size, anchor_e, nav, tip})`
  returns (Hit, width).
- `button(x, y, w, label, Btn{glyph, kind: Primary|Secondary|Ghost|Danger,
  accent, h, enabled, tip, size, progress, nav})` returns a Hit (`.clicked`).
  Colours come from `button_colours` (kit.py's `_colours`). A disabled
  button shows no hand cursor. That is a deliberate change: Tk showed one.
- `dropdown(x, y, w, value, options, Drop{label, enabled, changed, accent,
  tip, auto_hint})` returns a DropAnswer. `picked` arrives the frame after
  the menu row is clicked. The "auto"/auto_hint rule is as in kit.py.
- `toggle(x, y, label, value, Tog{..})` returns `flipped: Option<bool>`
  (the caller owns the bool).
- `slider(x, y, w, value, lo, hi, step, Sld)` returns `changed: (v, released)`.
- `field(x, y, w, placeholder, &mut String, Fld{glyph, enter, down})`:
  a real egui TextEdit. The placeholder shows only while empty and not
  focused, there is a clear button, Enter (and Down in a search box)
  answers `entered` and keeps the caret, and Esc with text clears it
  (the shell routes Esc).
- `menu(owner, x, y, items, Menu{opener, width, current, accent, max_rows})`:
  opens upwards when there is no room, scrolls with the wheel, and its
  pick comes back through `take_pick(owner)`.
- Tooltips: 450 ms rest; they hide on click and on leave.
- Layers (`KitState.layers`): a press outside the top layer closes it and
  the click goes nowhere except to `nav` controls, and a second click on
  the opener closes the layer (`swallow`). Esc closes the top layer.
  Menus, toasts and the dialog draw on egui's Foreground order and
  `interact` their own rect, so a text box under them cannot take their
  clicks. That fixes Tk's "the Entry cuts through the menu".
- A click fires when the button comes up over the control (egui's
  click), never inside the press.
- `KitState.controls`: every control drawn this frame (kind, label,
  screen rect, enabled). This is what `find(label)` uses, and what the
  tick-text check and real-event tests should read.
- `forced_hot` (draw as hovered) and `press` (act as clicked next draw)
  exist for captures. Real input goes through `app::inject(ctx, events)`,
  one event per frame through egui's own path.

## The shell

- `Page { name, rail, draw(kit, cmds, width) -> height, shown, hidden, back, key }`.
  A page pushes `Cmd`s (Show, Home, Back, Status, Busy, ScrollTo, Toast,
  Banner, Ask, Log, ToggleLog, SetRailHidden) that the shell applies after
  the draw.
- `Handle` (Send + Clone) is for controllers on worker threads: `status`,
  `busy`, `write`, `toast`, `banner`, `show`, `watching`, `help`, and
  `ask`/`ask_yes`/`ask_text`. Those three block the calling thread until
  the person answers, as Tk's `wait_variable` did. Closing the window
  answers the way cancel does. Never call them on the UI thread: there use
  `Shell::ask(q) -> token` and read `Event::Answer`.
- `Shell.events` holds Watch, Help(i), Banner{key, action}, Toast{action},
  Answer{token}, Closing. The app drains them in `on_frame`.
- What is ported: the rail with all four RAIL_SHAPES, the "more" item,
  hover hints when labels are hidden, the right-click "hide from the
  sidebar" menu (#293) with prefs `rail_hidden`, logo -> home, and watch
  and help.
- Also ported: the wheel glide (160 ms, px(90) a notch; the wheel over a
  menu scrolls the menu; the log scrolls itself) and the thumb. The thumb
  can now also be dragged and brightens on hover. That is new: Tk's could
  only be wheeled.
- The log drawer: 220 ms, its height from `log_share`, drag to resize,
  double click to reset, and close, pop out (a second viewport), open
  file, copy and clear. The lines are colour-tagged, selectable and stay
  at the end.
- Banners, toasts (slide in/out, 9 s timeout, actions, closed by any
  click outside like every layer) and dialogs (in-window card over a 55%
  dim; Enter = ok, Esc or a click on the dim = cancel; the text field is
  focused with its text selected; the card widens before it grows, #302).
- Esc order: dialog, then menu (even from a text box), then the field
  (clear, or leave it), then toast, then log, then the page's back.
  Backspace goes back outside text, and Ctrl+H goes home.
- Window: the size is min(px(1400), 95% of the screen) x min(px(900), 90%),
  with the matching minimum size. `restore()` keeps the size while it fits
  the desktop and the place while the title bar stays reachable, and
  opens maximised when nothing is remembered (#641). `remember_window()`
  runs on close.

## Capture (the check)

- `rust/crates/ui/tools/tk_gallery.py` is the real core.ui `Shell` with a
  gallery page, isolated by `_tools/ui_sandbox.Sandbox`.
- `src/bin/ui-preview.rs` is the same gallery in egui. **Keep the two in
  step.**
- `rust/crates/ui/tools/compare.py [--case 1.5] [--state menu] [--out DIR]`
  starts each as its own process at the same scale, client size and
  position. It finds that process's windows by pid, captures them with
  PrintWindow (the window's own pixels, never the screen), and composites
  the Tk dialog's scrim and card windows onto the main one. It kills only
  the pid it started. It writes `<out>/<case>/<state>-tk|rs|pair.png`, a
  mean-difference number, and `<out>/index.html`.
- Cases: 100% in 1400x900, and 150/200/350% in 1880x990 (the largest
  window this 1080p screen holds). States: base, hover, menu, toast, log,
  dialog, scrolled.
- The preview writes only to `%TEMP%\dlss5-ui-preview` (or
  `DLSS5_UI_SCRATCH`): settings.json, the .ico and the log.

## Known differences from the Tk window (as of the last capture)

1. Text is anti-aliased in grayscale by egui, where GDI uses ClearType: a
   touch softer and brighter at 100%, and the same from 200% up.
2. The Tk dialog is a separate window and may grow past the main window
   (at 350% it is wider than the window and is placed off it). The egui
   card stays inside the window and wraps.
3. At 350% with a banner, the Tk toast was placed before the banner took
   its row and its buttons ran under the status line. The egui toast is
   placed against the current view every frame and stays whole.
4. Toasts stay fixed in the view while the page scrolls. In Tk they were
   canvas items that scrolled with the page.
5. The log drawer shows from the first line when everything fits. Tk's
   trailing newline scrolled it one line down.
6. The thumb is draggable and has a hover state, and disabled buttons have
   no hand cursor (both are improvements).
7. The text caret blinks, so a capture may catch it on or off.

## Phase 2 (in progress, 2026-11-28): the pages and the runtime

State: phase incomplete - see "Phase 2 status" at the end.

### The runtime (rt.rs) - how the controllers meet the window

- `rt::St { game: GameControl, ctl: Ctl, app: AppState }` behind one mutex.
- The controller thread runs every handler (clicks, picks, keys), every Msg
  a worker posts and every timer, in order. A handler may ask (`View::ask`,
  `ask_text`, `error`, `info`, the native file/folder pickers): that blocks
  the controller thread only; `shell::Handle::ask` puts the dialog in the
  window, which keeps drawing. Post with `Rt::game(|g, v| ..)`,
  `Rt::ctl(|c, v, b| ..)`, `Rt::run(|st, sh| ..)`.
- Workers: `View::spawn` starts a thread; its Msgs go to the controller
  thread's queue (`Work::GMsg` / `Work::CMsg`), so they arrive in order and
  are handled by `ctl_game::pump` / `Ctl::handle` (errors: log, free the
  job flag for JOB_ENDS kinds, "!! internal error - see the log file (..)",
  offer the crash report once).
- Timers: ctl_game's `after(ms) -> id` / `after_cancel`, ctl's `after(ms)`;
  the controller thread keeps them and fires them in due order.
- Drawing: pages `Rt::try_st()` (never blocks). `Frame::draw` replays the
  shapes the page drew last time (read back from egui's GraphicLayers) when
  a handler holds the state, so the page never blanks behind a dialog.
  Queries that take a View run on the UI thread with `Rt::win`; a question
  asked from the UI thread is refused (logged, answered as cancel).
- Cross calls: GameControl -> rest of the app (forget_row, dlss_reread,
  remember_library, watch_refresh, check_stale, remember_plan) and Ctl ->
  game page (open_game, autopilot) are `Later`s, run right after the
  handler that made them, before the next queue item. watch_on reads
  `Shared::watching` (set by WatchView::set_watching).
- Shared fields: GameControl's verdicts/plans/sm are copied from Ctl
  before every item and back after (`sync_in` / `sync_out`); the job flag
  and action are GameControl.busy / .action (ctl's job_busy reads them).
- `AppState.shown` is the library's shared G of the open game; a
  GameControl copy coming back through forget_row updates it in place.
- Pictures: `LibraryView::photo` stores RGB under a key ("pyimageN");
  `Rt::pic(ctx, key)` makes the texture on the UI thread on first use. The
  decode itself is the controller's job (LibraryCore::picture on a worker).
- What only the UI thread can do arrives as `UiCmd`s; winapp routes the
  page ones into `Rt::inbox(page)` (Refresh, OpenSettings, PaintProgress
  -> "game", DlssProgress -> "dlss", VideoProgress -> "video").

### winapp.rs (app.py)

Pages, _open_start, the shell events (watch, help, banner/toast actions,
closing -> on_close, which withdraws to the tray or destroys), the watch
menu (WatchView::rail_menu -> shell.rail_menu, pick -> Ctl::menu_pick),
help items and shortcuts, report_bug, suggest, the update banner and
restart, settle, already_open (mutex + FindWindow + the tray window), and
`start_window(backends, log_path)` for dlss5_app::main.

Window-level core calls go through ctl_game's call-by-name Core (the
backend implements them): update.check, selfupdate.running_exe/fetch/
apply_and_restart/settle, app.report_bug (diagnose.issue_body + issue_url +
reportout.deliver in one: {"text", "body"}), reportout.save_zip,
app.to_clipboard.

### Binaries

- `dlss5-autopilot` (src/bin/dlss5-autopilot.rs): dlss5_app::main with the
  window as start_window, over dlss5-backend (see "The real program").
- `ui-pages` (src/bin/ui-pages.rs): the real window over fake.rs with a
  JSON fixture, everything written to a scratch folder, optional --script
  (drive.rs), --report, --calls, --invert.
- `ui-preview`: the phase-1 gallery.

### fake.rs and drive.rs

- fake.rs is probe-ctl's Stub made a library: every Backend method and
  every GameControl core call answers from {"answers": {name: [..]}} (sticky;
  "<name>@<first arg>" wins), games are {"g": i}.
- drive.rs: a script of steps (page, open, click/hover/wheel by control
  label, key, type, wait, until, fake, answer, capture handshake, expect).
  `check()` holds the assertions (exists/absent/enabled/page/layers/
  count_min/whole/min_w/log_has/status_has/banner_has/opened_has/called/
  value). `--invert` turns every assertion around: each check must fail
  that way, which proves it can fail.
- Dropdowns register as "label=value" in KitState.controls so a check can
  read the value.

## Phase 2 status (2026-11-29)

| file | ports | state |
|---|---|---|
| rt.rs | app.py's queue/_pump, App's shared fields | done; see above |
| winapp.rs | app.py | done; report_bug/update/settle go through the call-by-name names listed above |
| libpage.rs | libpage.py | done; one column when two cards do not fit, search on its own row under px(150) |
| gamepage.rs, setpanel.rs | gamepage.py, setpanel.py | done; a click outside closes settings (new), chips wrap at 350% |
| dlsspage.rs, vidpage.rs, remixpage.rs, vrpage.rs | the four pages | done; remix/vr have their own workers; video buttons wrap only when a row overflows |
| tray.rs | tray.py | done; message-only window "dlss5AutopilotTray", its menu owned by a short-lived hidden window |
| compareui.rs, reportui.rs | compareui.py (+ compare.py export/_load_capped), reportui.py | in-window modal overlays drawn after the shell (app::run_with's `after`) |
| dialogs.rs | tkinter.filedialog, webbrowser | GetOpenFileNameW / SHBrowseForFolderW / ShellExecuteW; under auto-answer a picker records "picker: <title>" in OPENED |
| drive.rs, fake.rs | - | the check/capture driver and the fake backend |

Call names the pages use that the backend must answer (call-by-name Core):
remixlist.BUILT_IN/MODS/MORE/for_library, remix.is_remix_game, remixdl.installed/
install (call_with log/prog)/remove (call_with log) (NotAModError), openxr.existing_registration/
is_ours/unregister, log.exception, plus winapp's (above).

### Checks

- `python rust/crates/ui/tools/checks.py` (run from src): 61 checks in checks/*.json
  (fixtures: checks/fixture*.json and checks/fixtures/), each run normally and with
  --invert at its scales; ok = every assertion holds and none holds inverted.
  Last full run (2026-11-28, on the OpenGL backend): 61 checks, 0 bad, 394
  assertions per scale run; every one held normally and failed inverted. New:
  library_update_tab, library_focus_ring (fails with the old hover rule), settings_thumb.
- `python rust/crates/ui/tools/ticktext.py`: every "tick/press/use/under 'X'" in the
  ui/ctl/ctl_game sources names a drawn control: 0 missing (OptiScaler's overlay
  item listed as external). It failed first, with 5 missing, before the game fixture.
- `python rust/crates/ui/tools/compare.py --pages [--rerecord] [--case 1.0|1.5|2.0|3.5]`:
  record.py records Python's real answers into the fixture, tk_pages.py walks
  the real Tk App, ui-pages walks the egui one; pairs and index.html in
  %TEMP%/dlss5-ui-compare-pages.

Bugs the checks found in phase-1 code (fixed): the help/more menu reopened on a
second click (no opener on rail_menu); Esc never cleared a text field (egui
drops focus on Esc unless the TextEdit's event_filter takes it); the wheel could
never scroll a menu down (f32::signum(0.0) == 1.0); keys and the wheel reached
the page under a modal overlay.

Last capture (100% / 350%, mean diff /255): game pages, settings, installing,
result, failed, dlss, video, remix, vr 0.5-3.3; library 0.5-1.0 / 7.3-13.9 (Tk's
overlapping header, see 1); compare 14.2 / 23.1 and report questions 11.1 /
14.3 (see 2: dim + Tk's own window frame; the card content matches).

### Known differences from the Tk window (pages)

1. Library at 350%: Tk draws the search box over "add a game" and "scan"; egui
   moves the search to its own row (min px(150), measure-what-the-person-needs).
2. Compare and report are in-window overlays (Tk: separate Toplevels; the compare
   one was wider than the main window at 350%).
3. The wheel step per notch differs slightly, so scrolled states land a few px apart.
4. The fixture cannot answer imaging.exe_icon (no game icons on the egui side in
   ui-pages captures) or watch.Recorder(.add); the real backend does (ui-real).
5. 3 whole dlss rows cannot fit at 350% in 1880x990 (one row is 371 px); the
   check asserts 3 at 150/200% and 1 at 350%.
6. `{"whole": ...}` counts a control cut by the bottom edge as cut; scope it with
   "label" on long pages.

### The real program (2026-11-28)

- dlss5-autopilot runs on dlss5-backend: `backends()` is
  `Backend { visual: Some(visual::Visual), ..Backend::live() }` and the art
  layer gets the Http fetcher (covers itself reads `online_art`).
- visual.rs implements dlss5_backend::Visual: art find/peek/choose/reset/
  retry/forget (Art as {cover, hero, blur, logo, exe, accent "#rrggbb",
  chosen}), imaging.picture (bg T.BG) and exe_icon (bg T.SURF) as
  ctl_library asks them, brightness, and the Win32 clipboard (set + read
  back, as app._to_clipboard).
- rt.rs: the Lookout's events arrive as `Work::Look` (the backend calls the
  wake function set with `WatchCore::lookout_wake`) and are stepped as
  ctl Msgs on the controller thread.
- `ui-real` (src/bin/ui-real.rs): the shipped window over the real backend
  plus a drive.rs script (--script/--out/--report/--size/--pos/--scale,
  --first-frame). The caller sets LOCALAPPDATA/APPDATA to a scratch folder.
  The browser never opens and every question is answered "no".
- WARP: `WGPU_ADAPTER_NAME=<part of a name>` picks the adapter (app.rs's
  native_adapter_selector) and logs "window adapter: ...". Forced to
  "Microsoft Basic Render Driver" (Dx12, Cpu) here: the library, covers
  and a game page with its backdrop all drew.
- CJK: fonts::ensure_cjk adds Yu Gothic, Microsoft YaHei and Malgun Gothic
  (from the Windows font folder) as fallbacks the first time a drawn text
  holds a CJK letter (every text goes through fonts::galley, the text box
  too). They are tens of MB, so a library without such a name never reads
  them. The bold family gets their bold files (YuGothB, msyhbd, malgunbd;
  the regular one where a bold file is missing): the bold card names drew
  27-61% more ink after (kana 14964 -> 24077), Latin unchanged.

- app.rs asks wgpu for `MemoryHints::MemoryUsage` (DLSS5_WGPU_PERF=1 gives
  the default back): the idle window went from 241 MB working set / 402 MB
  private to 181 / 220 MB on the 4060 Ti. The rest is the D3D12 driver and
  device; Python's Tk window is ~59 / 33 MB.
- Measured 2026-11-28 (this PC, scratch LOCALAPPDATA, 19 games found):
  exe 18.0 MB (Python one-file v2.1.1: 12.8 MB); spawn -> first drawn frame
  ~360 ms warm, 640 ms cold (window visible at 22 ms; Python from source
  shows its window at ~275 ms, the one-file exe at ~760 ms); games.scan_all
  0.31 s vs 1.21 s; "find my games" -> cards 0.27 s vs ~1.0 s; RAM with the
  scanned library 195 MB WS / 232 MB private vs 78 / 55 MB.
- Capture walk (Python App vs ui-real, same script, PrintWindow of each
  process's own windows): library, three game pages, settings, dlss, video,
  remix, vr, help menu and the report questions match (mean diff 0.8-7 /255,
  report 22.7 for the in-window card vs Tk's Toplevel).
- Fixed 2026-11-28: the first card's ring and the header's accent tint at
  start came from hover: the click on "find my games" sits where the first
  card lands, and egui reports a still pointer as hovering whatever is drawn
  under it. Tk lights a card on <Enter>, which needs motion; libpage now
  selects by hover only in a frame with a PointerMoved event (check
  library_focus_ring: fails with the old rule).
- "update 1" missing in one capture was not a port bug: under GitHub's
  rate limit (60/hour, spent by earlier runs) components.stale_counts falls
  back to github.com's pages and takes 12-15 s on both sides (measured with
  a forced 403), so the answer landed after the capture. Online both take
  1.5-3 s and the Rust walk shows the tab. Check library_update_tab covers
  the tab arriving after the cards are drawn; drive.rs has "lib.check_stale".
- The page scrollbar thumb is drawn whenever the content overflows, as in
  Tk (pixel rows identical in the settings capture); check settings_thumb.
- `Kind::Mark`: a drawn state, not a control, registered for checks
  ("focus ring" on a lit card, "scroll thumb").

### Next

- Re-record fixtures recorded before 02:40 (stale Elden Ring install files).
- Checks not written: library "update all"/"uninstall dlss 5" and the empty
  library (need an installed/stale game / an empty fixture), the game page's
  "before / after" link (needs a real install marker).

## Next (phase 2: the pages) - the plan as it was

- Port libpage.py, gamepage.py, setpanel.py, dlsspage.py, vidpage.py,
  remixpage.py, vrpage.py and tray.py onto `Page`, plus app.py's routing
  onto `run(.., on_frame)`. The controllers (ctl_game, ctl) plug in
  through `Handle` and their View traits. Not depended on yet.
- The covers grid needs background decode: `art::find` plus
  `imaging::picture` on a worker, with `texture()` made on the UI thread
  from the RGB the worker sends.
- Per-game accent and backdrop (imaging::backdrop) for the game page.
- Keyboard through cards (Page::key gets every key outside text), and
  Ctrl+F / typing into search.
- Real-event checks: drive `app::inject` with
  PointerMoved/PointerButton/MouseWheel/Key events and read
  `KitState.controls`. Make each check fail once first.
- A scaling check like gui_scale_check (list rows, whole buttons, search
  width) over `KitState.controls`.
- Force the WARP fallback once.
- The CJK font fallback (a game name in Japanese) is not loaded. Segoe UI
  has no CJK, so it needs Yu Gothic / Microsoft YaHei, loaded on demand.
