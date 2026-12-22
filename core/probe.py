r"""What the in-game probe says about the last launch.

dlss5-probe (src/probe, a ReShade add-on every ReShade route installs)
writes dlss5-probe.json next to the game exe: the frames the game
presented through ReShade, the frames whose effects ran, the techniques
that were enabled, and the person's own "works" / "does not work" from its
overlay tab. Until it existed the tool stopped at "our DLL is in the module
list"; this is the first evidence of whether anything was drawn.

The file is written by another program into a game folder, so it is read
the way every foreign writer's file is (#69): a whitelist of fields, each
type-checked and dropped on its own when it is wrong, never the whole file
trusted. An earlier launch's file stays on disk, so it is tied to the launch
by its own clock (started_utc), never by merely existing.
"""
from __future__ import annotations

import json
import math
import re
from pathlib import Path

HEARTBEAT = "dlss5-probe.json"
NAME = "dlss5-probe"
ADDON64, ADDON32 = "dlss5-probe.addon64", "dlss5-probe.addon32"
ADDONS = (ADDON64, ADDON32)
# The name it registers with ReShade under (probe.cpp NAME).
ADDON_NAME = "dlss5-probe"
CLIP_REQUEST = "dlss5-clip-request.json"
BENCH = "dlss5-bench.json"
BENCH_REQUEST = "dlss5-bench-request.json"
# Everything the add-on (and the window, for the requests) writes beside the
# exe while the game runs. Uninstall removes them with the logs.
FILES = (HEARTBEAT, HEARTBEAT + ".tmp", CLIP_REQUEST, CLIP_REQUEST + ".tmp",
         BENCH, BENCH + ".tmp", BENCH_REQUEST, BENCH_REQUEST + ".tmp")

# A heartbeat is about 2 KB; anything far past that is not one.
MAX_BYTES = 256 * 1024
# The add-on's clock and the install record's are the same machine's; the
# probe starts with the game, after the install was written.
SKEW_S = 2.0
# A running game writes the heartbeat once a second.
STALE_S = 5.0

_INTS = ("reshade_api_version", "pid", "swapchains_inited", "presents",
         "reshade_presents", "effect_runtimes", "effect_runtimes_total",
         "effect_frames", "techniques_total", "frames_last_120",
         "effect_frames_last_120", "vram_used_mb", "vram_budget_mb")
_FLOATS = ("frame_ms_last", "frame_ms_avg", "frame_ms_avg_2s", "effects_cost_ms")
_STRS = {"probe_version": 32, "exe": 1024, "user_note": 160, "bench_msg": 200}
_ENUMS = {
    "reason": ("init", "tick", "init_effect_runtime", "destroy_effect_runtime",
               "user_verdict", "shutdown", "bench"),
    "api": ("d3d9", "d3d10", "d3d11", "d3d12", "opengl", "vulkan", "unknown"),
    "user_verdict": ("works", "not_working"),
    "bench_state": ("idle", "running_on", "running_off", "done", "failed"),
}
_TIMES = ("started_utc", "written_utc", "last_present_utc", "user_verdict_utc")
# The order read() hands the fields back in.
KEYS = ("probe", "probe_version", "reshade_api_version", "pid", "exe", "reason",
        "api", "back_buffer", "swapchains_inited", "presents", "reshade_presents",
        "effect_runtimes", "effect_runtimes_total", "effect_frames",
        "frame_ms_last", "frame_ms_avg", "techniques_total", "techniques_enabled",
        "frames_last_120", "effect_frames_last_120", "frame_ms_avg_2s",
        "effects_cost_ms", "vram_used_mb", "vram_budget_mb", "bench_state",
        "bench_msg", "user_verdict", "user_verdict_utc", "user_note",
        "started_utc", "written_utc", "last_present_utc")
_MAX_INT = 2 ** 53
_MAX_FLOAT = 1e9
MAX_TECHNIQUES = 64
_TECH_LEN = 300

# The effect files a route enables in ReShade's technique list (the files
# reshade_ini, the installer and sources put down). The standalone and
# Uplift add-ons can run theirs without it being enabled there, so only the
# feeder route needs one to count as drawn.
FEED_FILES = ("dlss5_feed.fx:", "dlss5_aio_feed.fx:", "uplift.fx:")
NEEDS_FEED = ("feeder",)

_UTC = re.compile(r"([0-9]{4})-([0-9]{2})-([0-9]{2})T([0-9]{2}):([0-9]{2}):"
                  r"([0-9]{2})(\.[0-9]{1,9})?Z")
_UPPER = str.maketrans("ABCDEFGHIJKLMNOPQRSTUVWXYZ", "abcdefghijklmnopqrstuvwxyz")


def _days_from_civil(y: int, m: int, d: int) -> int:
    y -= m <= 2
    era = (y if y >= 0 else y - 399) // 400
    yoe = y - era * 400
    doy = (153 * (m + (-3 if m > 2 else 9)) + 2) // 5 + d - 1
    doe = yoe * 365 + yoe // 4 - yoe // 100 + doy
    return era * 146097 + doe - 719468


def utc(text) -> float | None:
    """'2026-12-12T20:15:30.004Z' as Unix seconds, None for anything else."""
    if not isinstance(text, str):
        return None
    m = _UTC.fullmatch(text)
    if not m:
        return None
    y, mo, d, h, mi, s = (int(x) for x in m.groups()[:6])
    leap = y % 4 == 0 and (y % 100 != 0 or y % 400 == 0)
    dim = (31, 29 if leap else 28, 31, 30, 31, 30, 31, 31, 30, 31, 30, 31)
    if not (1 <= mo <= 12 and 1 <= d <= dim[mo - 1] and h < 24 and mi < 60 and s < 60):
        return None
    whole = _days_from_civil(y, mo, d) * 86400 + h * 3600 + mi * 60 + s
    frac = float("0" + m.group(7)) if m.group(7) else 0.0
    return float(whole) + frac


def _clean_str(v, limit: int) -> str | None:
    # A lone surrogate from a \ud800 escape is not text anybody wrote.
    if not isinstance(v, str) or any(0xD800 <= ord(c) <= 0xDFFF for c in v):
        return None
    return v[:limit]


def _clean_int(v) -> int | None:
    if type(v) is not int or not 0 <= v <= _MAX_INT:
        return None
    return v


def _clean_float(v) -> float | None:
    if type(v) is int:
        return float(v) if -_MAX_FLOAT <= v <= _MAX_FLOAT else None
    if type(v) is not float or not math.isfinite(v) or not -_MAX_FLOAT <= v <= _MAX_FLOAT:
        return None
    return v


def parse(text: str) -> dict | None:
    """The heartbeat's whitelisted fields, or None when it is not one."""
    try:
        data = json.loads(text)
    except (ValueError, RecursionError):
        return None
    if not isinstance(data, dict) or data.get("probe") != NAME:
        return None
    got: dict = {"probe": NAME}
    for k in _INTS:
        v = _clean_int(data.get(k))
        if v is not None:
            got[k] = v
    for k in _FLOATS:
        v = _clean_float(data.get(k))
        if v is not None:
            got[k] = v
    for k, limit in _STRS.items():
        v = _clean_str(data.get(k), limit)
        if v is not None:
            got[k] = v
    for k, allowed in _ENUMS.items():
        v = data.get(k)
        if isinstance(v, str) and v in allowed:
            got[k] = v
    for k in _TIMES:
        v = data.get(k)
        if utc(v) is not None:
            got[k] = v
    bb = data.get("back_buffer")
    if isinstance(bb, dict):
        out = {}
        for k in ("width", "height", "format"):
            v = _clean_int(bb.get(k))
            if v is not None:
                out[k] = v
        fn = _clean_str(bb.get("format_name"), 40)
        if fn is not None:
            out["format_name"] = fn
        got["back_buffer"] = out
    techs = data.get("techniques_enabled")
    if isinstance(techs, list):
        got["techniques_enabled"] = [s for s in (_clean_str(t, _TECH_LEN) for t in techs)
                                     if s is not None][:MAX_TECHNIQUES]
    # The verdict without its time, or the time without the verdict, is not
    # an answer.
    if "user_verdict" not in got or "user_verdict_utc" not in got:
        for k in ("user_verdict", "user_verdict_utc", "user_note"):
            got.pop(k, None)
    return {k: got[k] for k in KEYS if k in got}


def read(folder, since: float | None = None, pid: int | None = None) -> dict | None:
    """The heartbeat in `folder` for a launch that started at or after
    `since` (Unix seconds; the install time, or the launch), or None.
    Never raises."""
    p = Path(folder) / HEARTBEAT
    try:
        with open(p, "rb") as f:
            raw = f.read(MAX_BYTES + 1)
    except OSError:
        return None
    if len(raw) > MAX_BYTES:
        return None
    try:
        text = raw.decode("utf-8")
    except UnicodeDecodeError:
        return None
    d = parse(text)
    if d is None:
        return None
    started = utc(d.get("started_utc"))
    if started is None:
        return None                     # cannot be tied to a launch
    if since is not None and started < since - SKEW_S:
        return None                     # an earlier launch's file
    if pid is not None and d.get("pid") != pid:
        return None
    return d


def feed_techniques(d: dict) -> list[str]:
    """The enabled entries that are a DLSS 5 feed technique."""
    return [t for t in d.get("techniques_enabled") or []
            if t.translate(_UPPER).startswith(FEED_FILES)]


def state(d: dict, route: str = "", now: float | None = None,
          stale_s: float = STALE_S) -> str:
    """"drawing", "frames-no-feed", "no-frames", "stalled" or "unknown".

    "drawing" proves the ReShade side presented frames (and, on the feeder
    route, that the feed technique ran); whether DLSS 5 itself produced an
    image still comes from the feeder / OptiScaler logs. `now` (Unix
    seconds) is for a game still running: a heartbeat that stopped coming
    without a shutdown is "stalled".
    """
    presents = d.get("presents")
    if presents is None:
        return "unknown"
    if presents == 0:
        return "no-frames"
    if route in NEEDS_FEED and (not d.get("effect_frames") or not feed_techniques(d)):
        return "frames-no-feed"
    if now is not None and d.get("reason") != "shutdown":
        last = utc(d.get("last_present_utc"))
        if last is None or now - last > stale_s:
            return "stalled"
    return "drawing"


def user_answer(d: dict | None) -> tuple[bool, str] | None:
    """(worked, note) when the person answered in the overlay during the
    launch `d` describes, else None. No answer is unknown, not a failure.
    The note is free text somebody typed: show it, never parse it."""
    if not d or d.get("user_verdict") not in ("works", "not_working"):
        return None
    return d["user_verdict"] == "works", str(d.get("user_note") or "")


def vram_line(d: dict) -> str:
    """'VRAM: 6.8 of 8.0 GB budget', or "" when the probe could not read it."""
    used, budget = d.get("vram_used_mb"), d.get("vram_budget_mb")
    if used is None or not budget:
        return ""
    return f"VRAM: {used / 1024:.1f} of {budget / 1024:.1f} GB budget"


def vram_tight(d: dict) -> bool:
    """Usage above 90 % of the budget the driver gives the game."""
    used, budget = d.get("vram_used_mb"), d.get("vram_budget_mb")
    return used is not None and bool(budget) and used * 10 > budget * 9


# What a bug report carries of the heartbeat (3.0): the counts, timings and
# the techniques, never the exe's path (it holds the person's user name),
# the pid, or the note somebody typed in the overlay (the diagnosis quotes
# that note itself, as theirs).
EXCERPT = "dlss5-probe-excerpt.txt"
REPORT_KEYS = ("probe_version", "reshade_api_version", "reason", "api",
               "back_buffer", "swapchains_inited", "presents", "reshade_presents",
               "effect_runtimes", "effect_frames", "frame_ms_avg", "frame_ms_avg_2s",
               "effects_cost_ms", "techniques_total", "techniques_enabled",
               "frames_last_120", "effect_frames_last_120", "vram_used_mb",
               "vram_budget_mb", "bench_state", "user_verdict", "started_utc",
               "written_utc", "last_present_utc")
REPORT_TECHNIQUES = 8
_REPORT_TEXT = 80


def _printable(s: str, limit: int = _REPORT_TEXT) -> str:
    """One line of plain text: control characters become '?'."""
    return "".join("?" if ord(c) < 32 or ord(c) == 127 else c for c in s[:limit])


def report_lines(d: dict | None) -> list[str]:
    """The heartbeat's report fields as 'key: value' lines, in REPORT_KEYS
    order; [] for no heartbeat. `d` is what read()/parse() returned."""
    if not d:
        return []
    out = []
    for k in REPORT_KEYS:
        if k not in d:
            continue
        v = d[k]
        if k == "back_buffer":
            if not isinstance(v, dict):
                continue
            s = f"{v['width']}x{v['height']}" if "width" in v and "height" in v else "?"
            if "format_name" in v:
                s += " " + _printable(v["format_name"])
            if "format" in v:
                s += f" (format {v['format']})"
        elif k == "techniques_enabled":
            if not isinstance(v, list):
                continue
            s = ", ".join(_printable(t) for t in v[:REPORT_TECHNIQUES]) or "(none)"
            if len(v) > REPORT_TECHNIQUES:
                s += f" (+{len(v) - REPORT_TECHNIQUES} more)"
        elif isinstance(v, bool):
            continue
        elif isinstance(v, float):
            s = repr(v)
        elif isinstance(v, int):
            s = str(v)
        elif isinstance(v, str):
            s = _printable(v)
        else:
            continue
        out.append(f"{k}: {s}")
    return out
