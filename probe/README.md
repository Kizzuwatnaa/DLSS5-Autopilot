# dlss5-probe

A ReShade add-on that answers what `core/autopilot.py` `run()` cannot: did the
game present frames through ReShade, did effects run, and which techniques
(DLSS5_Feed, DLSS5_AIO_Feed, ...) were enabled. Its overlay tab also takes an
on/off screenshot, asks the Autopilot window for a 20 s clip, runs a
60 s effects-on/effects-off benchmark and shows the game's video memory
use. The installer puts it beside the ReShade of every ReShade route.

- Source: `probe.cpp`, version 0.4.0
- Build: `build.bat` -> `out\dlss5-probe.addon64`, `out\dlss5-probe.addon32`
  (MSVC via vswhere, `/O2 /MT /W4`, imports KERNEL32.dll only). The release
  workflow builds both on its Windows runner and ships them in the zip.
- Headers: `third_party\reshade\include`, crosire/reshade tag **v6.8.0**
  (commit 18deaa52de0c425a78b329e9cb3c497281cd00ec), BSD-3-Clause
  (`third_party\reshade\LICENSE.md`; the header files say BSD-3-Clause OR MIT).
  API version 20.
- ImGui header: `third_party\imgui\imgui.h` + `imconfig.h`, ocornut/imgui tag
  **v1.92.5-docking** (commit af84778eeaab75bee0b54420f3157cf3ee00618f,
  `IMGUI_VERSION_NUM 19250`, the version ReShade 6.8.0's
  `reshade_overlay.hpp` requires), MIT (`third_party\imgui\LICENSE.txt`).
  Header only: every ImGui call goes through the function table ReShade hands
  out (`ReShadeGetImGuiFunctionTable`), so nothing is linked and the imports
  stay KERNEL32.dll only. With `imgui.h` included, `register_addon` fails on a
  ReShade build without add-on/ImGui support, so the probe does not load there.
- PNG encoder: `third_party\stb\stb_image_write.h`, nothings/stb **v1.19**
  (commit 6b5799bae8a1fe3792691ef4b72ae26434c3e799, the last one touching the
  file; SHA-256 5d89edc8bffd848f3e138b2a1dbec67aadbed591894bde16ade7c83dc233af9b),
  public domain or MIT (licence text at the end of the file). Compiled in with
  `STBI_WRITE_NO_STDIO` (memory output only), so no new imports.
- Smoke test: `test\run_test.bat` builds a fake ReShade host (exports
  `ReShadeRegisterAddon/Event/Overlay`, `ReShadeGetConfigValue`,
  `DLSS5ProbeTestVram` and a stub ImGui function table) with a stub effect
  runtime (`test\stub_runtime.h`, generated from the v6.8.0 header: every
  method returns zero except the effects state, the back buffer size and
  `capture_screenshot`, which fills a pattern that differs with effects on
  and off) and a stub device and swap chain (`test\stub_device.h`, written
  by `test\gen_stub_device.py`: d3d11, 40x30 `b8g8r8a8_unorm`, the LUID of
  this machine's first DXGI adapter). It loads each add-on, runs
  2.3 s of frames with effects (4 ms injected) and 2.3 s without, draws the
  overlay through the stub table, clicks every button, types a note, and
  asserts the overlay lines, the JSON, three screenshots (4:3 side by side,
  2.67:1 on over off, a failed second capture) decoded with WIC (size, which
  half is on/off, the label, the effects state put back, the `-2` name on a
  same-second clash) and the clip request (JSON, no temp left, the 5 s "not
  running" line with and without a reader), `init_swapchain` (api and back
  buffer in the JSON), the video memory fields (real DXGI, then 7400 of
  8000 MB through the seam with the warning line) and the benchmark: a
  300 s old request deleted and ignored, a 5 s request refused with its
  reason, a 10 s request run to `dlss5-bench.json` (key order, about 4 ms
  between the halves, effects state put back, no temp left), and the
  button followed by the runtime going away and by an unload, each putting
  the effects state back. It sets `USERPROFILE` to the test folder, so the
  PNGs land in `test\Pictures\DLSS5-Autopilot`. Exit code 1 on any FAIL.
  Takes about 35 s per architecture.

## Overlay tab

`reshade::register_overlay("DLSS 5 Autopilot", ...)` adds a tab to ReShade's
overlay (Home key by default). Lines:

```
API: d3d11, back buffer 1920x1080 b8g8r8a8_unorm
Frames presented: 5120
Effects: on, ran on 118 of the last 120 frames
DLSS 5 feed technique: DLSS5_Feed.fx:DLSS5_Feed
Frame time: 16.7 ms avg over the last 2 s
Effects cost: 3.1 ms per frame (412 frames with, 380 without)
VRAM: 6.8 of 7.0 GB budget
Near the VRAM limit - a lower work area or another route may help
Did DLSS 5 work in this game?
[works] [does not work]  note (optional) [________]
Saved: works at 2026-12-12T20:23:04.881Z
[on/off screenshot] [record 20 s clip] [benchmark 60 s]
Screenshot saved: C:\Users\me\Pictures\DLSS5-Autopilot\game-20261212T202304Z.png
Clip requested - the Autopilot window records it
Benchmark: effects on 16.9 ms avg (1% low 21.0), off 13.0 ms avg (1% low 15.2)
```

- VRAM: the process's use of the adapter's local memory against the
  budget Windows gives it (`IDXGIAdapter3::QueryVideoMemoryInfo`, segment
  group local), for the adapter whose LUID the device reports
  (`device_properties::adapter_luid`). `dxgi.dll` is loaded from the system
  folder at run time, so a ReShade `dxgi.dll` proxy in the game folder is
  not the one asked and the imports stay KERNEL32.dll only. WDDM keeps these
  numbers per process whatever the API, so a Vulkan game gets the same
  figures `VK_EXT_memory_budget` reports. Read once a second. Without a LUID
  (no swap chain yet, or an API whose device does not report one) or
  without DXGI 1.4 the line and the JSON fields are left out. The warning
  line shows above 90 % of the budget.

- Feed technique: the enabled entries whose effect file is `DLSS5_Feed.fx`,
  `DLSS5_AIO_Feed.fx` or `Uplift.fx` (the files `core/reshade_ini.py`,
  `core/installer.py` and `core/sources.py` install), else "none enabled".
  The standalone and Uplift add-ons can run their technique themselves, so
  "none enabled" there is not a failure by itself.
- Effects cost: mean frame time of frames where effects ran minus frames where
  they did not, over the last 1024 frames, shown once both sides have 30
  frames. Until then the line names ReShade's effect toggle key
  (`[INPUT] KeyEffects`, read through `ReShadeGetConfigValue`; key names come
  from a small table, no USER32) so the person can switch effects off for a
  few seconds. Without a readable key the line is left out. Frames in loading
  screens or menus count too; it is an estimate.
- Buttons write the heartbeat at once (`reason: "user_verdict"`, same atomic
  temp + `MoveFileExW`). Editing the note after an answer rewrites it; a
  second click replaces the first answer.

### "on/off screenshot"

One PNG with the same scene twice: effects on (left, labelled "on") and
effects off (right, "off"). A frame wider than 1.6:1 is stacked instead, on
above off, so the file stays a sane shape. RGB, back buffer size per half.

1. The click remembers `get_effects_state()` and switches effects on if they
   were off.
2. In the overlay callback of the first frame whose effects ran
   (`reshade_finish_effects` seen since the last `reshade_present`), it calls
   `capture_screenshot`, then `set_effects_state(false)`.
3. In the overlay callback of the next frame without effects it captures
   again and puts the effects state back at once.
4. A worker thread composes, labels (built-in 5x7 font), encodes and writes
   the PNG, so the 4K encode does not stall the game. It holds a reference
   on the add-on DLL (`FreeLibraryAndExitThread`), so unloading mid-save is
   safe.

Why the overlay callback: ReShade builds its ImGui frame after the effects
and renders it into the back buffer afterwards, so there this frame's effects
are done and neither image shows the ReShade window. `reshade_present` is
documented as "after ReShade has rendered its overlay". At
`reshade_finish_effects` the back buffer is presumably still in the
render-target state on D3D12/Vulkan, while `capture_screenshot` reads it as a
presented buffer. Both points come from reading ReShade, not from a game (see
Untested).

The effects state is put back on every exit: after the second capture
(success or not), when another add-on refuses the change
(`reshade_set_effects_state` returning true), on a size change between the
frames, and after 120 frames without the frame it waits for (the tab was
closed, or nothing ran). If the runtime is destroyed mid-shot there is nothing
to put back. One shot at a time; clicks while one runs are ignored.

Formats: the back buffer is read as RGBA8. Allowed are the 8-bit and
`r10g10b10a2` formats from the format table (and format 0, no
`init_swapchain` seen yet, with a buffer sized for 8 bytes per pixel so an
HDR buffer cannot overrun it). `r16g16b16a16_float` / `r11g11b10_float` (HDR)
and anything else show "Screenshot not supported for a ... back buffer" and
nothing is toggled.

### "record 20 s clip"

Writes `{"seconds": 20, "utc": <unix seconds>}` to `dlss5-clip-request.json`
next to the exe (temp `dlss5-clip-request.json.tmp`, then `MoveFileExW`
REPLACE_EXISTING | WRITE_THROUGH) and shows "Clip requested - the Autopilot
window records it". The Autopilot window's watcher (`core/clip.py`
`take_request` -> `parse_request`, 3-120 s, utc from 120 s ago to 5 s ahead)
reads and removes it and records the on/off/on clip. If the file is still
there 5 s after the click, the line changes to "Autopilot is not running -
start it to record". A later click rewrites the file with a fresh time. A
request nobody takes stays on disk; `parse_request` rejects it once it is
older than 120 s.

### "benchmark 60 s"

The button shows only while a DLSS 5 feed technique is enabled: the
benchmark switches ReShade's effects off and on, so without the feed among
them it would time something else. Started by the button, or by `dlss5-bench-request.json` next to the exe:
`{"seconds": 60, "utc": <unix seconds>}`. The probe looks for the request
at most once a second, reads it and deletes it whatever it held. A request
whose `utc` is older than 120 s or more than 5 s ahead is a leftover and is
ignored; a fresh one asking for anything outside 10 to 300 s (a missing
`seconds` means 60) fails with the reason. Write it through a temp file and
a rename: a half-written file is read as nothing usable.

1. The effects state is remembered and effects are switched on.
2. Half the time with effects on, then `set_effects_state(false)` and half
   the time off. Frame times are the Present-to-Present intervals; the
   first 2 s after each switch are not counted.
3. The effects state is put back at once, then the two halves are summed up
   and written to `dlss5-bench.json`.

The effects state is also put back when another add-on refuses a switch,
when the runtime is destroyed mid-run (the runtime is still valid inside
`destroy_effect_runtime`) and on unload while one runs. It fails without
writing a result when either half has fewer than 10 frames, when effects
ran in fewer than half of the effects-on frames (nothing enabled, or the
toggle key was pressed) or in more than half of the effects-off frames.
One at a time; a screenshot and a benchmark refuse each other.

`dlss5-bench.json` (temp `dlss5-bench.json.tmp`, then `MoveFileExW`
REPLACE_EXISTING | WRITE_THROUGH), written only on success:

```json
{"probe": "dlss5-probe", "probe_version": "0.4.0", "utc": 1797155086,
 "api": "d3d11", "width": 1920, "height": 1080, "seconds": 60,
 "on": {"frames": 2580, "avg_ms": 16.912, "p1_low_ms": 21.004},
 "off": {"frames": 3380, "avg_ms": 12.981, "p1_low_ms": 15.220},
 "feed_technique": "DLSS5_Feed.fx:DLSS5_Feed", "exe": "game.exe", "work_area": 85}
```

- `utc`: unix seconds when the file was written.
- `width`, `height`: the back buffer from `init_swapchain`, else the
  runtime's screenshot size.
- `avg_ms`: mean frame time of the half; `p1_low_ms`: the 1% low, the
  frame time at index ceil(0.99 n) - 1 of the sorted frame times.
- `feed_technique`: the enabled feed entries (as in the overlay line)
  joined with ", ", "" when none is enabled.
- `exe`: the process exe's file name.
- `work_area`: the add-on's work area in percent (25 to 100), read once
  at load from the config beside the exe: `work_resolution` in
  dlss5-feed.cfg, else `WorkingScale` x 100 in OptiScaler.ini (a locale
  comma is a decimal point). Left out when neither file has the key.

## What it writes

Four files, nothing else, and reads and deletes one:

| File | Where | When |
|---|---|---|
| `dlss5-probe.json` (+ `.tmp`) | next to the exe | heartbeat, below |
| `dlss5-clip-request.json` (+ `.tmp`) | next to the exe | "record 20 s clip" |
| `dlss5-bench.json` (+ `.tmp`) | next to the exe | a benchmark finished |
| `<exe stem>-<UTC yyyymmddThhmmssZ>.png` (+ `.png.tmp`) | `%USERPROFILE%\Pictures\DLSS5-Autopilot` (created if missing) | "on/off screenshot" |

A second PNG in the same second gets `-2` ... `-9`; the PNG is written to
`.png.tmp` and moved to a free name without replacing anything.

`dlss5-probe.json` is in the folder of the process exe
(`GetModuleFileNameW(NULL)`). It is written to `dlss5-probe.json.tmp` first and
moved over the old file with `MoveFileExW(REPLACE_EXISTING | WRITE_THROUGH)`,
so a reader never sees a half file. Writes happen:

- on `AddonInit` (`reason: "init"`),
- on `init_effect_runtime` / `destroy_effect_runtime`,
- at most once a second from `reshade_present` (`reason: "tick"`),
- when a benchmark starts, switches half, finishes or fails
  (`reason: "bench"`),
- on `AddonUninit` (`reason: "shutdown"`).

`dlss5-bench-request.json` next to the exe is read and deleted (see
"benchmark 60 s").

No network, no registry. If the game folder is not writable the probe writes
no JSON and carries on; the clip line then says "Clip request failed: cannot
write ...".

## Schema

```json
{
  "probe": "dlss5-probe",
  "probe_version": "0.4.0",
  "reshade_api_version": 20,
  "pid": 8900,
  "exe": "C:\\Games\\X\\x64\\game.exe",
  "reason": "init | tick | init_effect_runtime | destroy_effect_runtime | user_verdict | bench | shutdown",
  "api": "d3d9 | d3d10 | d3d11 | d3d12 | opengl | vulkan | unknown",
  "back_buffer": {"width": 1920, "height": 1080, "format": 87, "format_name": "b8g8r8a8_unorm"},
  "swapchains_inited": 1,
  "presents": 5120,
  "reshade_presents": 5120,
  "effect_runtimes": 1,
  "effect_runtimes_total": 1,
  "effect_frames": 5080,
  "frame_ms_last": 16.6,
  "frame_ms_avg": 16.7,
  "techniques_total": 3,
  "techniques_enabled": ["DLSS5_Feed.fx:DLSS5_Feed"],
  "frames_last_120": 120,
  "effect_frames_last_120": 118,
  "frame_ms_avg_2s": 16.7,
  "effects_cost_ms": 3.1,
  "vram_used_mb": 6963,
  "vram_budget_mb": 7181,
  "bench_state": "idle | running_on | running_off | done | failed",
  "bench_msg": "",
  "user_verdict": "works",
  "user_verdict_utc": "2026-12-12T20:15:30.004Z",
  "user_note": "fps fine, image sharper",
  "started_utc": "2026-12-12T20:14:33.189Z",
  "written_utc": "2026-12-12T20:15:33.190Z",
  "last_present_utc": "2026-12-12T20:15:33.180Z"
}
```

- `api`, `back_buffer`: from the last `init_swapchain`. `format` is the ReShade
  `api::format` value (DXGI numbering); `format_name` is null for formats
  outside a short table.
- `presents`: `present` events (the game's own Present). `reshade_presents`:
  frames ReShade's effect runtime handled.
- `effect_frames`: frames with a `reshade_begin_effects` ->
  `reshade_finish_effects` pair, i.e. effects actually ran (0 when effects are
  toggled off or nothing is enabled).
- `frame_ms_avg`: mean Present-to-Present time over the last heartbeat window.
- `techniques_total` / `techniques_enabled`: from
  `enumerate_techniques(nullptr)` + `get_technique_state`, entries are
  `"<effect file>:<technique>"`, capped at 64. Both keys are absent until a
  runtime has been seen.
- `effect_runtimes`: live count; `effect_runtimes_total`: ever created.
- `frames_last_120` / `effect_frames_last_120`: of the last (up to) 120
  Present intervals, how many belong to a frame whose effects ran.
- `frame_ms_avg_2s`: mean Present-to-Present time over the last 2 s.
- `effects_cost_ms`: as in the overlay; `null` until there are 30 frames with
  and 30 without effects in the last 1024.
- `vram_used_mb` / `vram_budget_mb`: integers (MiB), as in the overlay's
  VRAM line; both absent when unknown.
- `bench_state`: the last benchmark's state, `idle` until one starts;
  `bench_msg`: the reason when `failed`, else "". Both always present.
- `user_verdict`: `"works"` or `"not_working"`, the person's answer from the
  overlay; `user_verdict_utc`: when they clicked; `user_note`: the note field
  (may be ""). All three are absent until the first click.
- Loaded add-ons: **omitted**. ReShade 6.8.0's add-on API has no call that
  lists other add-ons.
- `last_present_utc` is null until the first frame.

## Untested

Not run inside a real ReShade or a game. Needs a real game:
- that ReShade 6.8.0 accepts the ImGui table version and shows the tab, and
  how it looks (widths, the note field, DPI);
- `init_swapchain` (api, back buffer) and technique enumeration (the stub
  runtime enumerates nothing);
- the KeyEffects value shape from real ReShade (the stub returns
  `"145,0,0,0"`; the parser also accepts NUL separators);
- that ReShade renders effects between the `present` event and
  `reshade_present`, which the frame attribution of `effects_cost_ms` assumes,
  and that the toggle key really stops `reshade_begin/finish_effects`;
- the screenshot on real APIs: that `capture_screenshot` inside the overlay
  callback sees this frame's effects and no overlay pixels, that it returns
  RGBA (not BGRA) for `b8g8r8a8` and 8-bit data for `r10g10b10a2`, that
  `set_effects_state(false)` stops `reshade_finish_effects` from the next
  frame, the cost of the GPU readback (a stall of a frame or more at 4K), and
  D3D12/Vulkan/OpenGL behaviour; an add-on that renders effects itself
  (`render_effects` before the UI) also needs a look;
- the clip request against the running Autopilot window (only
  `clip.parse_request` was run on the written JSON: 20 s accepted, a 200 s
  old one refused);
- the benchmark in a game: that `set_effects_state(false)` really stops the
  effects cost for the off half on every API, and how loading screens or a
  camera that moves between the halves skew the two means;
- the VRAM numbers against a real game's device LUID on D3D12 and Vulkan,
  and whether ReShade's D3D9 and OpenGL devices report a LUID.

The fake host covers registration, exports, overlay registration and
unregistration, the overlay lines and buttons through a stub ImGui table,
the present/effects counters, frame timing, the effects-cost estimate
(4 ms injected, 2.5-4.5 ms measured; Sleep granularity), JSON escaping of
the note, the immediate verdict write, the shutdown write keeping the answer,
the "Effects: on/off" line, `init_swapchain`, the VRAM fields and lines,
the benchmark (request rules, result file, the state put back on success,
on a destroyed runtime and on unload), the on/off screenshot (both starting states, both
layouts, the label, the effects state put back after success and after a
failed capture, the same-second name suffix) and the clip request with its
5 s line. A mutation (the restore after the second capture removed) fails the
suite, and so does one removing the restore after the benchmark's off half.
