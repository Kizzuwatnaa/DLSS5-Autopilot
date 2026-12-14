r"""DLSS 5 on any window (EXPERIMENTAL, 3.0): the direct-present mirror.

dlss5-mirror.exe (src/mirror, a small D3D11 program of ours) lays a
borderless, click-through window exactly over a chosen window or monitor
and shows what is under it through its own swap chain. The feeder route is
installed beside it like on any DX11 game, so ReShade and the DLSS 5 feed
run over whatever that window shows - a video, an emulator, a program that
takes no proxy DLL. The research build is _research/mirror.

It shares the GPU with whatever it mirrors. Alone it ran at 100 frames/s
and the neural pass on it at 51 fps (RTX 4060 Ti, 1080p); with a 90-fps
game running beside it the mirror and the game both fell to single digits
(the memory note dlss5-mirror-experiment). So start() refuses while a game
runs - a process out of a folder this tool installed into, or out of a
store's game library - and says so. The game itself takes the per-game
install instead.

Untested as a product: never picked automatically, and the label says
experimental. The window that starts it (the video page) passes one of
video.list_screens()'s entries; the command line takes the same text or a
window title.
"""
from __future__ import annotations

import re
from pathlib import Path

from . import games, log

HELPER = "dlss5-mirror.exe"
HELPER_LOG = "dlss5-mirror.log"
DIR_NAME = "mirror"
ROUTE = "feeder"
RECORD = "dlss5-autopilot.json"          # the install record the feeder route leaves
HOTKEY = "Ctrl+Alt+Shift+M"
LABEL = "DLSS 5 on any window (experimental)"
BLURB = ("Runs DLSS 5 over another window or a whole monitor through a "
         "click-through copy of it. It shares the graphics card with what it "
         "shows, so it is refused while a game is running - games take their "
         "own install. " + HOTKEY + " closes it.")
# The same prefixes as video.list_screens(), so the video page's picker
# feeds this unchanged.
SCREEN_PREFIX = "screen "
WINDOW_PREFIX = "window: "
# A process running out of one of these is a game: the stores' own library
# folders (lower case, backslashes). Their launchers live elsewhere, except
# Epic's, which is taken back out.
GAME_DIR_MARKS = ("\\steamapps\\common\\", "\\epic games\\", "\\gog galaxy\\games\\",
                  "\\xboxgames\\", "\\ubisoft game launcher\\games\\", "\\ea games\\",
                  "\\riot games\\", "\\battle.net\\games\\", "\\amazon games\\library\\")
# ...and the tools that live in a store's library and run beside a game all
# day: Wallpaper Engine, Lossless Scaling, SteamVR, Steam's redistributables.
# Each of them blocked the mirror for as long as it ran (3.0 gate).
NOT_GAME_MARKS = ("\\epic games\\launcher\\", "\\epic games\\epic online services\\",
                  "\\riot games\\riot client\\",
                  "\\steamapps\\common\\wallpaper_engine\\",
                  "\\steamapps\\common\\lossless scaling\\",
                  "\\steamapps\\common\\steamvr\\",
                  "\\steamapps\\common\\steamworks shared\\")

# Where the built helper is read from: None is the copy this build carries
# (PyInstaller puts it in sys._MEIPASS/mirror; a source checkout reads
# src/mirror/out). A test points it at a folder of its own.
HELPER_DIR: Path | None = None


class MirrorError(Exception):
    pass


def default_dir() -> Path:
    """The mirror's own folder: beside the tool's log, never a game's."""
    return Path(log.path()).parent / DIR_NAME


def _norm(p: str) -> str:
    return str(p).replace("/", "\\").lower()


def _under(path: str, folder: str) -> bool:
    f = _norm(folder).rstrip("\\")
    return bool(f) and _norm(path).startswith(f + "\\")


def game_running(procs, installs, exclude) -> str:
    """The name of the first process that is a game, or "".

    `procs` is [(name, image path)] or [(name, image path, has a visible
    window)]: a process with no window of its own (a store's updater, an
    anti-cheat service, a game's crash handler) is not a game being played.
    `installs` the folders this tool set up (prefs.installs()), `exclude` the
    folders that are not games although an install went into them (the
    mirror's own, the video player's)."""
    for p in procs:
        name, path = p[0], p[1]
        if len(p) > 2 and not p[2]:
            continue
        if not path or any(_under(path, x) for x in exclude):
            continue
        low = _norm(path)
        if any(_under(path, d) for d in installs):
            return str(name)
        if any(m in low for m in GAME_DIR_MARKS) and not any(m in low for m in NOT_GAME_MARKS):
            return str(name)
    return ""


def refusal(name: str) -> str:
    """What start() says when a game is running."""
    return (f"{name} is running. The mirror shares the graphics card with it and "
            f"both slow to a crawl (an RTX 4060 Ti fell to single-digit frame "
            f"rates) - close the game first, or install DLSS 5 into the game "
            f"itself.")


def target_args(target: str, monitors, windows) -> list[str]:
    """The helper's arguments for one target.

    `target` is a video.list_screens() entry ("screen 2", "window: Title") or
    a window title; `monitors` [(left, top, right, bottom)] in that list's
    order; `windows` [(title, hwnd)] as the list found them. A bare title is
    the exact one first, then the one title that contains it (any case).
    """
    t = str(target or "").strip()
    if not t:
        raise MirrorError("name a window or a screen to run DLSS 5 on")
    if t.lower().startswith(SCREEN_PREFIX):
        n = t[len(SCREEN_PREFIX):].strip()
        if not re.fullmatch(r"[0-9]{1,3}", n) or not 1 <= int(n) <= len(monitors):
            raise MirrorError(f"there is no {t} - this PC has {len(monitors)}")
        left, top, right, bottom = monitors[int(n) - 1]
        return ["--rect", f"{left},{top},{right},{bottom}"]
    if t.startswith(WINDOW_PREFIX):
        t = t[len(WINDOW_PREFIX):]
    exact = [h for title, h in windows if title == t]
    if exact:
        return ["--window", str(exact[0])]
    low = t.lower()
    hits = [(title, h) for title, h in windows if low in title.lower()]
    if len(hits) == 1:
        return ["--window", str(hits[0][1])]
    names = ", ".join(f"'{title}'" for title, _ in (hits or windows)[:8]) or "none"
    if hits:
        raise MirrorError(f"several windows match '{t}': {names} - give more of the title")
    raise MirrorError(f"no window is called '{t}' - open ones: {names}")


def helper_source() -> Path | None:
    """The built helper, or None when this build carries none (a source
    checkout where src/mirror was never built)."""
    import sys
    if HELPER_DIR is not None:
        dirs = [Path(HELPER_DIR)]
    else:
        dirs = [Path(__file__).resolve().parent.parent / "mirror" / "out"]
        if getattr(sys, "frozen", False) and getattr(sys, "_MEIPASS", None):
            dirs.insert(0, Path(sys._MEIPASS) / "mirror")
    for d in dirs:
        p = d / HELPER
        try:
            if p.is_file() and p.stat().st_size > 0:
                return p
        except OSError:
            continue
    return None


def as_game(folder: Path) -> games.Game:
    g = games.manual(Path(folder) / HELPER)
    g.name = LABEL
    g.kind = "video"
    g.source = "Video"
    return g


def prepare(folder: Path, on_log=None) -> games.Game:
    """The helper in `folder` (copied when missing or different), as a Game
    the feeder route installs into. Nothing is written anywhere else."""
    say = on_log or (lambda *_: None)
    folder = Path(folder)
    src = helper_source()
    if src is None:
        raise MirrorError(f"this build carries no {HELPER} (src/mirror was never built)")
    folder.mkdir(parents=True, exist_ok=True)
    dst = folder / HELPER
    data = src.read_bytes()
    if not dst.is_file() or dst.read_bytes() != data:
        dst.write_bytes(data)
        say(f"      {HELPER} -> {folder}")
    return as_game(folder)


def ready(folder: Path) -> bool:
    """The helper and a finished feeder install are both in `folder`."""
    import json
    folder = Path(folder)
    try:
        if not (folder / HELPER).is_file():
            return False
        rec = json.loads((folder / RECORD).read_text(encoding="utf8"))
        return isinstance(rec, dict) and rec.get("complete") is True and rec.get("path") == ROUTE
    except (OSError, ValueError):
        return False


def _excluded() -> list[str]:
    out = [str(default_dir())]
    try:
        from . import prefs, video
        out.append(str(prefs.get(video.PREF_KEY) or video.default_dir()))
    except Exception:
        pass
    return out


def windowed_pids() -> set[int] | None:
    """The processes with a visible top-level window; None when the list
    cannot be read (every process then counts as having one)."""
    try:
        import ctypes
        from ctypes import wintypes as w
        u32 = ctypes.windll.user32
        out: set[int] = set()
        proc = ctypes.WINFUNCTYPE(w.BOOL, w.HWND, w.LPARAM)

        def each(h, _):
            if u32.IsWindowVisible(h):
                pid = w.DWORD(0)
                u32.GetWindowThreadProcessId(h, ctypes.byref(pid))
                out.add(int(pid.value))
            return True
        if not u32.EnumWindows(proc(each), 0):
            return None
        return out
    except Exception:
        return None


def running_game() -> str:
    """The game running on this PC right now, or ""."""
    from . import prefs, watch
    try:
        shown = windowed_pids()
        procs = [(p.name, p.path, shown is None or p.pid in shown) for p in watch.procs()]
        installs = prefs.installs()
    except Exception:
        return ""
    return game_running(procs, installs, _excluded())


def targets() -> list[str]:
    """What can be mirrored: video.list_screens()'s entries."""
    from . import video
    return video.list_screens()


def start(folder: Path, target: str):
    """Start the helper on `target`; the Popen. Raises MirrorError when a
    game is running, the target is not found, or the folder is not ready."""
    from . import child, video
    folder = Path(folder)
    name = running_game()
    if name:
        raise MirrorError(refusal(name))
    if not ready(folder):
        raise MirrorError(f"the mirror is not installed in {folder} yet - install it first")
    video.list_screens()                     # fills the title -> window map
    args = target_args(target, video.monitors(), list(video._windows_by_title.items()))
    cmd = [str(folder / HELPER)] + args + ["--log", str(folder / HELPER_LOG)]
    log.write("mirror: " + " ".join(cmd))
    return child.popen(cmd, cwd=str(folder))
