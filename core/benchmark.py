"""The DLSS 5 benchmark: ask the probe add-on for a run, read what it wrote.

The probe add-on (_research/probe) runs inside the game. Asked, it plays
the same scene for `seconds` with DLSS 5 on and then off and writes one file
next to the game's executable:

    dlss5-bench.json
    {"probe": "dlss5-probe", "probe_version": "0.4.0", "utc": <unix>,
     "api": "d3d11", "width": 1920, "height": 1080, "seconds": 60,
     "on":  {"frames": 3480, "avg_ms": 17.2, "p1_low_ms": 24.1},
     "off": {"frames": 4320, "avg_ms": 13.9, "p1_low_ms": 19.0},
     "feed_technique": "DLSS5_AIO_Feed.fx:DLSS5_AIO_Feed",
     "exe": "game.exe", "work_area": 75}

`work_area` (the add-on's work area in percent) is optional; when it is
there the run is also an autotune sample (remember()).

The app asks with dlss5-bench-request.json {"seconds": 60, "utc": <unix>}
beside it, written to a temp file and moved over, so the add-on never reads
half a request.

The result is a file another program wrote (dlss5-foreign-writers): every
key is taken one at a time, checked against a range, and everything else is
dropped. A result older than the request it answers is the last run's, not
this one's, and is said to be so rather than shown as new.

What a person reads is frame rates (owner 2026-12-13: "say FPS, not ms"):
summary() turns the probe's milliseconds into "58.3 fps with DLSS 5 on" and
keeps one millisecond number, the cost a frame.

The Rust twin is rust/crates/benchmark (rust_diff benchmark).
"""
from __future__ import annotations

import json
import math
import os
import re
import time
from pathlib import Path

from . import community, probe

RESULT = "dlss5-bench.json"
REQUEST = "dlss5-bench-request.json"
PROBE = "dlss5-probe"
BOM = chr(0xFEFF)
DEFAULT_SECONDS = 60
MIN_SECONDS = 10
MAX_SECONDS = 300
# A result file bigger than this is not one the probe wrote.
MAX_BYTES = 64 * 1024
# A result older than this is not about the install on disk now.
MAX_AGE = 30 * 86400
# Clocks: the probe's and ours are the same machine's, but a file written
# while the request was being moved into place can carry the second before.
SKEW = 5
# How long after a request's own length a run may still be on its way: the
# person has to start the game, load in and stand somewhere first.
LOST_AFTER = 15 * 60
MIN_FRAMES = 30
MAX_FRAMES = 10 ** 8
FRAME_MS = (0.1, 2000.0)
SIZE = {"width": (320, 16384), "height": (240, 16384)}
APIS = ("d3d9", "d3d10", "d3d11", "d3d12", "opengl", "vulkan")
VERSION = re.compile(r"[0-9]{1,3}(\.[0-9]{1,3}){1,3}")
TECH_CHARS = frozenset("abcdefghijklmnopqrstuvwxyzABCDEFGHIJKLMNOPQRSTUVWXYZ"
                       "0123456789._:+- ")
EXE_BAD = frozenset('/\\:*?"<>|')

NONE = "No benchmark has run in this game yet."
PENDING = ("The benchmark is running - keep the game in front with DLSS 5 on "
           "until the probe says it is done.")
LOST = ("A benchmark was asked for and no result came back. Is the probe "
        "add-on installed in this game, and was the game in front?")
STALE = "The benchmark result in the game folder is from an earlier run."
OLD = "The benchmark result in the game folder is more than 30 days old."
OTHER = "The benchmark result in the game folder is from {exe}, not {want}."
BAD = "The benchmark file in the game folder could not be read ({why})."
NO_WRITE = "Could not ask the game for a benchmark: {folder} cannot be written to."
FAILED = "The probe stopped the benchmark."

# The routes a benchmark can measure. The probe measures by switching
# ReShade's effects off for the second half; that takes DLSS 5 away only
# when DLSS 5 IS a ReShade technique, and only the feeder route enables one
# in the preset (installer: reshade_ini.write_preset, feeder only - helper
# mode included). Everywhere else the neural pass is an add-on or a plugin
# that keeps running: renodx on Moon Sweepers came back "effects did not run
# in the effects-on half". Standalone and Uplift schedule their .fx from
# their own add-on, with no technique enabled in the preset.
ROUTES = ("feeder",)
# A heartbeat written this soon after the request can still carry the last
# run's "failed": the probe picks a request up on its next one-second tick.
PICKED_UP_S = 3


class BenchError(Exception):
    pass


def _num(v):
    """A finite number out of a value somebody else wrote, as a float, or None."""
    if isinstance(v, bool) or not isinstance(v, (int, float)):
        return None
    if isinstance(v, float) and not math.isfinite(v):
        return None
    if isinstance(v, int) and not -2 ** 53 <= v <= 2 ** 53:
        return None
    return float(v)


def _ms(v):
    x = _num(v)
    if x is None or not FRAME_MS[0] <= x <= FRAME_MS[1]:
        return None
    return round(x, 3)


def _side(v):
    """One half of the run: {"frames", "avg_ms", "p1_low_ms"?}, or None."""
    if not isinstance(v, dict):
        return None
    frames = community._small(v.get("frames"), MIN_FRAMES, MAX_FRAMES)
    avg = _ms(v.get("avg_ms"))
    if frames is None or avg is None:
        return None
    out = {"frames": frames, "avg_ms": avg}
    low = _ms(v.get("p1_low_ms"))
    # the 1% low is the slow end of the run: a "low" faster than the
    # average is not one
    if low is not None and low >= avg:
        out["p1_low_ms"] = low
    return out


def _exe_name(v):
    if (not isinstance(v, str) or not 5 <= len(v) <= 120
            or any(c in EXE_BAD or ord(c) < 0x20 for c in v)
            or _lower(v[-4:]) != ".exe"):
        return None
    return v


def _lower(s: str) -> str:
    """ASCII lower case: an exe name is compared without the language's case rules."""
    return "".join(chr(ord(c) + 32) if "A" <= c <= "Z" else c for c in s)


def parse(text: str, now: float, since: float | None = None,
          exe: str = "") -> tuple[str, dict | None, str]:
    """(state, result, why) for the text of a result file.

    state is "ok" (result is the cleaned run), "stale" (older than `since`,
    the request it should answer, or than MAX_AGE), "other" (another
    executable's run in the same folder) or "bad" (not a run the probe
    wrote). `why` is the sentence for the person, "" when ok."""
    if len(text) > MAX_BYTES:
        return "bad", None, BAD.format(why="too big")
    try:
        data = json.loads(text.lstrip(BOM))
    except (ValueError, RecursionError):
        return "bad", None, BAD.format(why="not JSON")
    if not isinstance(data, dict):
        return "bad", None, BAD.format(why="not JSON")
    if data.get("probe") != PROBE:
        return "bad", None, BAD.format(why="not written by the probe")
    pv = data.get("probe_version")
    if not isinstance(pv, str) or not VERSION.fullmatch(pv):
        return "bad", None, BAD.format(why="no probe version")
    utc = _num(data.get("utc"))
    if utc is None or not 0 <= utc < 2 ** 33:
        return "bad", None, BAD.format(why="no time")
    if utc > now + SKEW:
        return "bad", None, BAD.format(why="dated in the future")
    on, off = _side(data.get("on")), _side(data.get("off"))
    if on is None or off is None:
        return "bad", None, BAD.format(why="no frame times for DLSS 5 on and off")
    name = _exe_name(data.get("exe"))
    if name and exe and _lower(name) != _lower(exe):
        return "other", None, OTHER.format(exe=name, want=exe)
    if since is not None and utc < since - SKEW:
        return "stale", None, STALE
    if utc < now - MAX_AGE:
        return "stale", None, OLD
    out: dict = {"probe_version": pv, "utc": int(utc)}
    api = data.get("api")
    if isinstance(api, str) and api in APIS:
        out["api"] = api
    for key in ("width", "height"):
        n = community._small(data.get(key), *SIZE[key])
        if n is not None:
            out[key] = n
    s = community._small(data.get("seconds"), MIN_SECONDS, MAX_SECONDS)
    if s is not None:
        out["seconds"] = s
    out["on"], out["off"] = on, off
    tech = data.get("feed_technique")
    if isinstance(tech, str) and 0 < len(tech) <= 80 and all(c in TECH_CHARS for c in tech):
        out["feed_technique"] = tech
    if name:
        out["exe"] = name
    wa = community._small(data.get("work_area"), 25, 100)
    if wa is not None:
        out["work_area"] = wa
    return "ok", out, ""


def parse_request(text: str) -> tuple[int, int] | None:
    """(seconds, utc) of a request file, or None."""
    try:
        data = json.loads(text.lstrip(BOM))
    except (ValueError, RecursionError):
        return None
    if not isinstance(data, dict):
        return None
    s = community._small(data.get("seconds"), MIN_SECONDS, MAX_SECONDS)
    utc = community._small(data.get("utc"), 0, 2 ** 33)
    if s is None or utc is None:
        return None
    return s, utc


def folder_of(game_dir, exe=None) -> Path:
    """The folder the probe writes in: the executable's own (a game root and
    its Binaries\\Win64 are two folders)."""
    return Path(exe).parent if exe else Path(game_dir)


def _read(p: Path, cap: int) -> str | None:
    """The file's text; None when there is no file. A file over `cap` bytes,
    or not UTF-8, comes back as text parse() turns down."""
    try:
        with open(p, "rb") as f:
            raw = f.read(cap + 1)
    except OSError:
        return None
    if len(raw) > cap:
        return " " * (MAX_BYTES + 1)
    try:
        return raw.decode("utf-8")
    except UnicodeDecodeError:
        return "-"


def request(game_dir, exe=None, seconds: int = DEFAULT_SECONDS,
            now: int | None = None) -> int:
    """Ask the probe in this game for a run of `seconds`. Returns the request's
    time - hand it to state()/read() as `since`. Raises ValueError for a
    length out of range, BenchError when the folder cannot be written."""
    if isinstance(seconds, bool) or not isinstance(seconds, int) \
            or not MIN_SECONDS <= seconds <= MAX_SECONDS:
        raise ValueError(f"a benchmark runs {MIN_SECONDS} to {MAX_SECONDS} seconds")
    now = int(time.time()) if now is None else int(now)
    folder = folder_of(game_dir, exe)
    tmp, dst = folder / (REQUEST + ".tmp"), folder / REQUEST
    try:
        tmp.write_bytes(json.dumps({"seconds": seconds, "utc": now}).encode("ascii"))
        os.replace(tmp, dst)
    except OSError:
        try:
            tmp.unlink()
        except OSError:
            pass
        raise BenchError(NO_WRITE.format(folder=folder)) from None
    return now


def cancel(game_dir, exe=None) -> bool:
    """Take an unanswered request back. True when there was one."""
    try:
        (folder_of(game_dir, exe) / REQUEST).unlink()
        return True
    except OSError:
        return False


def state(game_dir, exe=None, since: float | None = None,
          now: float | None = None) -> tuple[str, dict | None, str]:
    """(state, result, why) of the game's benchmark, for the page to show.

    "ok", "stale", "other", "bad" as parse() says, and:
      "none"     nothing was asked for and nothing is there
      "pending"  a request is waiting and its run cannot have ended long ago
      "lost"     a request is older than its run plus LOST_AFTER and nothing
                 answered it: the probe is not there, or the game was not run
    A waiting request is the `since` when none is given."""
    now = time.time() if now is None else now
    folder = folder_of(game_dir, exe)
    want = Path(exe).name if exe else ""
    raw = _read(folder / REQUEST, 4096)
    req = parse_request(raw) if raw is not None else None
    if since is None and req is not None:
        since = req[1]
    text = _read(folder / RESULT, MAX_BYTES)
    got = parse(text, now, since, want) if text is not None else None
    if got is not None and got[0] == "ok":
        return got
    if req is not None:
        if now <= req[1] + req[0] + LOST_AFTER:
            return "pending", None, PENDING
        return "lost", None, LOST
    if got is not None:
        return got
    return "none", None, NONE


def read(game_dir, exe=None, since: float | None = None,
         now: float | None = None) -> dict | None:
    """The cleaned result when there is a current one, else None."""
    st, result, _why = state(game_dir, exe, since, now)
    return result if st == "ok" else None


def _fps(ms):
    return round(1000.0 / ms, 1) if ms else None


def _clean(result) -> dict | None:
    """parse()'s result checked again: the page hands in whatever it kept,
    and a copy somebody edited must not raise."""
    if not isinstance(result, dict):
        return None
    on, off = _side(result.get("on")), _side(result.get("off"))
    if on is None or off is None:
        return None
    out: dict = {"on": on, "off": off}
    for key in ("width", "height"):
        n = community._small(result.get(key), *SIZE[key])
        if n is not None:
            out[key] = n
    s = community._small(result.get("seconds"), MIN_SECONDS, MAX_SECONDS)
    if s is not None:
        out["seconds"] = s
    if isinstance(result.get("api"), str) and result["api"] in APIS:
        out["api"] = result["api"]
    wa = community._small(result.get("work_area"), 25, 100)
    if wa is not None:
        out["work_area"] = wa
    return out


def available(route) -> bool:
    """Whether a benchmark on this route measures DLSS 5 (ROUTES)."""
    return isinstance(route, str) and route in ROUTES


def probe_failed(heart, since) -> str | None:
    """The probe's own reason, verbatim, when its heartbeat says the run
    asked for at `since` failed - it writes no result file then, so without
    this the page would wait LOST_AFTER for nothing. None otherwise."""
    if not isinstance(heart, dict) or heart.get("bench_state") != "failed":
        return None
    if isinstance(since, bool) or not isinstance(since, (int, float)):
        return None
    written = probe.utc(heart.get("written_utc"))
    if written is None or written < since + PICKED_UP_S:
        return None
    msg = heart.get("bench_msg")
    return msg if isinstance(msg, str) and msg.strip() else FAILED


def summary(result: dict) -> dict:
    """Frame rates for display: {"on_fps", "off_fps", "cost_ms", "on_low_fps",
    "off_low_fps", "lines"}. {} for anything that is not a run."""
    r = _clean(result)
    if r is None:
        return {}
    on, off = r["on"], r["off"]
    on_fps, off_fps = _fps(on["avg_ms"]), _fps(off["avg_ms"])
    cost = round(on["avg_ms"] - off["avg_ms"], 2)
    on_low, off_low = _fps(on.get("p1_low_ms")), _fps(off.get("p1_low_ms"))
    lines = [f"DLSS 5 on: {on_fps} fps" + (f" (1% low {on_low})" if on_low else ""),
             f"DLSS 5 off: {off_fps} fps" + (f" (1% low {off_low})" if off_low else "")]
    if cost > 0:
        lines.append(f"DLSS 5 costs {cost} ms a frame")
    else:
        lines.append("No cost measured: the run with DLSS 5 on was as fast as the one without")
    size = []
    if "width" in r and "height" in r:
        size.append(f"{r['width']}x{r['height']}")
    if "api" in r:
        size.append(r["api"])
    if "seconds" in r:
        size.append(f"{r['seconds']} s run")
    if size:
        lines.append(", ".join(size))
    return {"on_fps": on_fps, "off_fps": off_fps, "cost_ms": cost,
            "on_low_fps": on_low, "off_low_fps": off_low, "lines": lines}


def share_fields(result: dict) -> dict:
    """What a shared result carries of this run (community.record's
    `bench`): the two frame rates, the size, the length. {} when it is not
    a run."""
    r, s = _clean(result), summary(result)
    if not s:
        return {}
    return community.clean_bench({"on": s["on_fps"], "off": s["off_fps"],
                                  "w": r.get("width"), "h": r.get("height"),
                                  "s": r.get("seconds")})


def measured(result: dict, route: str) -> dict | None:
    """The run as an autotune sample, when it says what work area it ran at:
    {"route", "resolution", "fps", "frames", "source"} - the frame rate with
    DLSS 5 on, at that work area. None otherwise."""
    r, s = _clean(result), summary(result)
    if not s or not route or "work_area" not in r:
        return None
    return {"route": route, "resolution": r["work_area"], "fps": s["on_fps"],
            "frames": r["on"]["frames"], "source": "benchmark"}


def remember(install_dir, result: dict, route: str) -> bool:
    """Put the run into autotune's history for this game. True when it was one."""
    m = measured(result, route)
    if m is None:
        return False
    from . import autotune
    autotune.remember(install_dir, autotune.Measured(**m))
    return True


__all__ = ["request", "cancel", "state", "read", "summary", "share_fields", "measured",
           "remember", "parse", "parse_request", "BenchError", "RESULT", "REQUEST",
           "DEFAULT_SECONDS"]
