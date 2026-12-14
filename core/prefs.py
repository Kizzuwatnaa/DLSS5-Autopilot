r"""Persistent preferences + locating a local renodx add-on.

renodx builds shared on Discord are not on the public mirror. Once the user
points at a file, remember it and use it as the default for every game.

Search order:
    1. previously chosen / remembered file
    2. the  renodx\  folder next to the executable    <- portable install
    3. Downloads / Desktop (up to one subfolder deep)
    4. none found -> download from the rhi-repo mirror
"""
from __future__ import annotations

import json
import os
import sys
import threading
import time
from pathlib import Path

FILE = Path(os.environ.get("LOCALAPPDATA", Path.home())) / "dlss5-autopilot" / "settings.json"


def app_dir() -> Path:
    """Folder next to the executable (PyInstaller onefile aware)."""
    if getattr(sys, "frozen", False):
        return Path(sys.executable).parent
    return Path(__file__).resolve().parent.parent


# One read-modify-write at a time. The watcher's worker, the DLSS worker and
# the Tk thread all call set_; two of them interleaved used to lose the
# first one's key, and a read that met a half-written file came back {} -
# which the next set_ then wrote back as a one-key file, installs list gone.
_lock = threading.RLock()
# The text of the last settings read whole or written, per file (tests move
# FILE), so a file that cannot be read for a moment is not taken for an
# empty one. Text, not the dict: a caller that appends to a list it got
# must not change the copy kept.
_good: dict[str, str] = {}


def _last_good() -> dict:
    try:
        return json.loads(_good.get(str(FILE)) or "{}")
    except ValueError:
        return {}


def _read() -> tuple[dict, bool]:
    """(settings, readable). A missing file is readable and empty; a
    truncated, locked or hand-broken one, or JSON that is not an object,
    is not - and hands back the last good copy instead of {}."""
    key = str(FILE)
    try:
        text = FILE.read_text(encoding="utf8")
        data = json.loads(text)
    except FileNotFoundError:
        _good[key] = "{}"
        return {}, True
    except (OSError, ValueError):
        return _last_good(), False
    if not isinstance(data, dict):
        # a top-level [] or "x": every get() would raise AttributeError
        return _last_good(), False
    _good[key] = text
    return data, True


def load() -> dict:
    with _lock:
        return _read()[0]


def save(data: dict) -> None:
    with _lock:
        try:
            FILE.parent.mkdir(parents=True, exist_ok=True)
            text = json.dumps(data, ensure_ascii=False, indent=2)
            # Written beside and moved over: a reader sees the old file or
            # the new one, never the half of one that was being written.
            tmp = FILE.with_name(f"{FILE.name}.{os.getpid()}.tmp")
            tmp.write_text(text, encoding="utf8")
            for attempt in range(6):
                try:
                    os.replace(tmp, FILE)
                    break
                except PermissionError:
                    # another process has it open for reading this moment
                    if attempt == 5:
                        try:
                            tmp.unlink()
                        except OSError:
                            pass
                        FILE.write_text(text, encoding="utf8")
                        break
                    time.sleep(0.02)
            _good[str(FILE)] = text
        except OSError:
            pass


def get(key: str, default=None):
    return load().get(key, default)


def set_(key: str, value) -> None:
    with _lock:
        d, readable = _read()
        if not readable and str(FILE) not in _good:
            # Nothing good seen yet this run: once more after a moment (a
            # foreign writer mid-write), then keep the unreadable file beside
            # it before writing, so what was in it can still be put back.
            time.sleep(0.05)
            d, readable = _read()
            if not readable and str(FILE) not in _good:
                try:
                    FILE.with_name(FILE.name + ".unreadable").write_bytes(FILE.read_bytes())
                except OSError:
                    pass
        d[key] = value
        save(d)


def is_renodx(path: Path) -> bool:
    """Is this actually a RenoDX DLSS 5 add-on (either family)?

    DLSS5-Feeder's own dlss5-feed.addon64 shares the extension, so we do not
    trust the name - we look for the signature string inside the binary.
    Installing the wrong file would break the install silently.
    """
    try:
        if not path.is_file() or path.stat().st_size < 200_000:
            return False
        data = path.read_bytes()
        if data[:2] != b"MZ":
            return False
        return b"RenoDX" in data and b"DLSS" in data
    except OSError:
        return False


def is_renodx_sf(path: Path) -> bool:
    """ShortFuse's renodx-dlss build, as opposed to Krish's renodx-dlss5.

    The two are not interchangeable: the SF build hooks D3D9/D3D11/D3D12
    itself and carries its own module name in the PE, so that is what is
    checked - not the file name, which people rename freely.
    """
    try:
        if not is_renodx(path):
            return False
        data = path.read_bytes()
        return (b"renodx-dlss.addon64" in data
                or "renodx-dlss.addon64".encode("utf-16-le") in data)
    except OSError:
        return False


def find_renodx(sf: bool = False) -> tuple[Path | None, list[Path]]:
    """(file_to_use, [file_to_use]) of the requested family, or (None, []).

    Only a file the person picked (remember_renodx) is ever used, and only if
    it is of the right family - a remembered renodx-dlss5 must not be handed
    to the renodx-dlss route. Nothing is searched for: a search of the app
    folder, Downloads and the Desktop took a stray "renodx-dlss (1).addon64"
    lying beside the source checkout and installed it into Moon Sweepers
    (2026-12-13), and a file nobody chose is not "your own file".
    """
    saved = get("renodx_local")
    if saved:
        p = Path(saved)
        if p.is_file() and is_renodx_sf(p) == sf:
            return p, [p]
    return None, []


def remember_renodx(path: Path | None) -> None:
    set_("renodx_local", str(path) if path else None)


# --- Vulkan installs ----------------------------------------------------
# The Vulkan layer is registered once for the whole user, not per game, so it
# must only be removed when the LAST Vulkan game that needs it is uninstalled.

def installs() -> list[str]:
    """Every folder this tool has set up (and not removed since)."""
    return [str(x) for x in (get("installs") or [])]


def add_install(install_dir) -> None:
    lst = installs()
    if str(install_dir) not in lst:
        lst.append(str(install_dir))
        set_("installs", lst)


def drop_install(install_dir) -> None:
    lst = [x for x in installs() if x != str(install_dir)]
    set_("installs", lst)


def vulkan_games() -> list[str]:
    v = get("vulkan_games", [])
    return v if isinstance(v, list) else []


def vulkan_games_or_none() -> list[str] | None:
    """The same list, or None when the settings cannot be read right now.

    For the one caller that DELETES on "no Vulkan install left": a locked or
    half-written settings file reads as an empty list through get(), and an
    empty list there takes a registration away that installs still need
    (gate 2.0.9)."""
    with _lock:
        data, readable = _read()
    if not readable:
        return None
    v = data.get("vulkan_games", [])
    return v if isinstance(v, list) else []


def add_vulkan_game(install_dir) -> None:
    d = str(install_dir)
    games_ = vulkan_games()
    if d not in games_:
        games_.append(d)
        set_("vulkan_games", games_)


def drop_vulkan_game(install_dir) -> list[str]:
    """Forget this game and return the ones still registered."""
    d = str(install_dir)
    games_ = [g for g in vulkan_games() if g != d]
    set_("vulkan_games", games_)
    return games_


# The VR installs that rely on our OpenXR layer registration, so the last
# uninstall is the one that removes it.
def openxr_games() -> list[str]:
    v = get("openxr_games", [])
    return v if isinstance(v, list) else []


def add_openxr_game(install_dir) -> None:
    d = str(install_dir)
    games_ = openxr_games()
    if d not in games_:
        games_.append(d)
        set_("openxr_games", games_)


def drop_openxr_game(install_dir) -> list[str]:
    d = str(install_dir)
    games_ = [g for g in openxr_games() if g != d]
    set_("openxr_games", games_)
    return games_


# 3.0 (Dalga F, request #15): the arguments a game is started with, per game,
# keyed by its folder as Windows compares names. One line of text: what the
# person typed, passed to the game unchanged by autopilot and the shortcuts.
LAUNCH_ARGS = "launch_args"
LAUNCH_ARGS_MAX = 1024


def _game_key(install_dir) -> str:
    return os.path.normcase(str(Path(install_dir)))


def _clean_args(text) -> str:
    """One line, no control characters, at most LAUNCH_ARGS_MAX long."""
    s = "".join(" " if ord(c) < 32 or ord(c) == 127 else c for c in str(text or ""))
    return s.strip()[:LAUNCH_ARGS_MAX].strip()


def launch_args(install_dir) -> str:
    """The arguments set for this game, or ""."""
    m = get(LAUNCH_ARGS)
    v = m.get(_game_key(install_dir)) if isinstance(m, dict) else None
    return _clean_args(v) if isinstance(v, str) else ""


def set_launch_args(install_dir, text) -> str:
    """Set (or, with "", clear) this game's arguments; returns what was kept."""
    clean = _clean_args(text)
    with _lock:
        m = get(LAUNCH_ARGS)
        m = dict(m) if isinstance(m, dict) else {}
        if clean:
            m[_game_key(install_dir)] = clean
        else:
            m.pop(_game_key(install_dir), None)
        set_(LAUNCH_ARGS, m)
    return clean
