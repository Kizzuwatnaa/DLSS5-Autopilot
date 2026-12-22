"""One game: its routes, its settings, and everything done to it.

Logic only - gamepage and setpanel draw it. Ported from the 1.9 window's
install page with every rule kept (route visibility, the install-options
contract, the crash overrides, the autotune order, share consent), and three
of its bugs fixed on the way:

* settings live in `self.settings`, not in widgets, so nothing drifts
  between what the page shows and what the install does;
* a setting whose row is not shown for the route never reaches Options -
  the 1.9 window sent the feeder's preset and HDR to OptiScaler too;
* nvngx_dlss has an "auto" choice, so an untouched page no longer pins the
  first build the catalog happened to list.

The game's detection (dlss.detect, anti-cheat, manifests) runs on a worker
when the page opens; the 1.9 window did it on the Tk thread on every pick.
"""
from __future__ import annotations

import json
import math
import os
import threading
import time as _time
import traceback
import webbrowser
from pathlib import Path

from .. import (amdnr, anticheat, autopilot, autotune, benchmark, clip, community, components, diagnose, dlss,
                dxvk, feedcfg, games, gpu, gpupref, installer, log, net, optiscaler, pe, prefs, probe, profiles,
                reengine, reshade_ini, setcode, sharecard, sources, update, video, watch, wincrash)
from .. import i18n
from .. import mfg as _mfg
from .. import ownfg
from .ctl_library import first_line

AUTO = "auto"
DLSSD_KEEP = "keep"
# installer.NR_OFF_ROUTES: the routes whose component has an off switch the
# tool can set ('test without DLSS 5')
# Attempt.drawing (the in-game probe's word on an autopilot launch), as the
# result card's list says it
DRAWING_WORDS = {"drawing": "the probe saw frames drawn", "no-frames": "the probe saw no frames",
                 "frames-no-feed": "the probe saw frames but no DLSS 5 feed"}
NR_OFF_ROUTES = (dlss.NATIVE, dlss.BRIDGE, dlss.FEEDER, dlss.RENODX, dlss.UPLIFT, dlss.OPTI, dlss.AMD,
                 dlss.FOVEATED)
# OptiScaler's [Framerate] FramerateLimit, offered in fps (0 = off)
FPS_CAPS = (0, 30, 40, 45, 50, 60, 72, 90, 100, 120, 144, 165, 240)
# the look dials in whole percents and where unset (-1) sits on the slider:
# the shader's / add-on's own value
LOOK_DIALS = {"hp_strength": (0, 100, 50), "hp_threshold": (50, 98, 80),
              "look_tone": (0, 100, 100), "look_skin": (0, 100, 100),
              # the foveated route's NrWorkingScale, in percent (0.10-1.00)
              "fov_scale": (10, 100, 100)}
FOV_ROWS = ("fov_scale", "fov_preset", "fov_passes", "fov_foveated")
# 3.0 "use your own file" (#806): one row per installer.OWN_KINDS entry, the
# path of the person's file ("" = download it)
OWN_ROWS = ("own_dlssnr", "own_optiscaler", "own_reshade", "own_feeder")
# the groups 'reset' sets back, by the settings panel's own groups
RESET_GROUPS = {
    "setup": ("opti_proxy", "reshade_proxy", "provider", "renodx", "dlssnr", "dlss", "dlssd") + OWN_ROWS,
    "picture": ("workres", "preset", "nr_preset", "nr_style", "nr_passes", "hdr", "feeder", "opti_build",
                "hud_untouched", "fps_cap"),
    "look": ("highlight_protect", "hp_strength", "hp_threshold", "look_tone", "look_skin", "look_mask"),
    "extras": ("keep_dlss", "fg", "mfg", "own_fg", "dxvk", "feed_helper", "vr", "vr_headset", "remix_swap",
               "gpu_pref", "probe", "nr_off"),
    "foveated": FOV_ROWS,
}
F10_CLASH = ("!! the overlay key is F10, which is also the standalone add-on's "
             "before/after key - pick another one under 'overlay key'")


SITE_INDEX = "games-index.json"


def _site_slugs() -> dict:
    """{exe name, lower case: its address} out of the site's own
    /games/index.json - fetched and kept in the cache, the cached copy when
    the site cannot be reached, {} without either. The site gives a game
    whose name is taken its exe's name as a suffix; only its index knows."""
    where = Path(str(net.cache_dir())) / SITE_INDEX
    try:
        raw = net.fetch_text(community.PAGE_URL + "games/index.json")
        raw = raw.decode("utf8") if isinstance(raw, bytes) else raw
        if not isinstance(raw, str):
            raise ValueError("no text")
        try:
            where.write_text(raw, encoding="utf8")
        except OSError:
            pass
    except Exception:
        try:
            raw = where.read_text(encoding="utf8")
        except (OSError, ValueError):
            raw = ""
    try:
        data = json.loads(raw) if raw else {}
    except (ValueError, RecursionError):
        data = {}
    out: dict = {}
    for x in (data.get("games") if isinstance(data, dict) else None) or []:
        if isinstance(x, dict) and isinstance(x.get("x"), str) and isinstance(x.get("s"), str) and x["s"]:
            out.setdefault(x["x"].lower(), x["s"])
    return out


def _bench_exe(g):
    """The executable the benchmark and the probe are read beside: the
    install folder's (ReShade and the probe sit beside the exe that runs),
    under the game's exe name."""
    return (Path(g.install_dir) / Path(g.exe).name) if g.exe else None


def _bench_request_since(d):
    """The time of the benchmark request waiting in the install folder, or
    None (benchmark.parse_request of its file)."""
    try:
        with open(Path(d) / benchmark.REQUEST, "rb") as f:
            raw = f.read(4096)
    except OSError:
        return None
    req = benchmark.parse_request(raw.decode("utf-8", "replace"))
    return req[1] if req else None


def _stopped_reason(g) -> str:
    """Why the last install here was taken back out, from the record it left
    holding only its reason; "" for a folder with an install, or none."""
    try:
        if g is None or g.installed:
            return ""
        man = installer._previous_manifest(Path(g.install_dir)) or {}
        if net.ROLLED_BACK_NOTE not in (man.get("notes") or []):
            return ""
        return next((str(n)[len(net.STOP_NOTE):] for n in man.get("notes") or []
                     if str(n).startswith(net.STOP_NOTE)), "it did not finish")
    except Exception:
        return ""


def first_sentence(text: str, limit: int = 130) -> str:
    t = " ".join(str(text or "").split())
    for stop in (". ", "; "):
        i = t.find(stop)
        if 0 < i < limit:
            return t[:i + 1]
    return t if len(t) <= limit else t[:limit - 1].rstrip() + "\u2026"


def event_epoch(when: str) -> float:
    import calendar
    import time as _t
    try:
        return calendar.timegm(_t.strptime(str(when)[:19], "%Y-%m-%d %H:%M:%S"))
    except Exception:
        return 0.0


def last_log_write(install_dir) -> float:
    """When the game's own logs were last written (the crash-window bound)."""
    newest = 0.0
    d = Path(install_dir)
    names = [d / "ReShade.log", d / "dlss5-feed.log", d / "OptiScaler.log",
             d / "host64" / "dlss5-feed-host.log", d / "dlss5-bridge.log"]
    try:
        extra = diagnose._opti_log(d)
        if extra:
            names.append(extra)
        from .. import remix as _rx
        names.append(d / getattr(_rx, "LOG", "rtx-remix/logs/remix-dxvk.log"))
        # the standalone add-on's own log, when no other folder shares it (#744)
        if str((diagnose._manifest(d) or {}).get("path") or "") == "standalone" \
                and not diagnose.chain._other_standalone(d):
            names.append(diagnose.model.STANDALONE_LOG)
    except Exception:
        pass
    for f in names:
        try:
            if f.is_file():
                newest = max(newest, f.stat().st_mtime)
        except OSError:
            pass
    if not newest:
        try:
            newest = float(diagnose._installed_at(d) or 0.0)
        except Exception:
            newest = 0.0
    return newest


def session_start(install_dir) -> float:
    """When the last ReShade session began, or 0.0 when the log cannot say.

    ReShade rewrites its log on every launch and stamps each line with the
    local time of day only, so the start is the file's last write minus the
    span between its first and last stamped lines.
    """
    import re as _re
    f = Path(install_dir) / "ReShade.log"
    # Only the first and the last stamped line matter. This runs on the Tk
    # thread (twice per recorded crash), and reading and matching up to 4 MB
    # of log froze the window for as long; two small reads answer the same.
    part = 64 * 1024
    try:
        st = f.stat()
        mtime, size = st.st_mtime, st.st_size
        with f.open("rb") as fh:
            head = fh.read(part)
            tail_at = max(0, size - part)
            if tail_at:
                fh.seek(tail_at)
                tail = fh.read(part)
            else:
                tail = head
    except OSError:
        return 0.0
    stamp = _re.compile(r"^(\d\d):(\d\d):(\d\d):(\d{3})")

    def stamped(blob: bytes, base: int, skip_first: bool):
        """(offset in the file, seconds) of every stamped line in a chunk."""
        out, at = [], base
        lines = blob.split(b"\n")
        for i, raw in enumerate(lines):
            here = at
            at += len(raw) + 1
            if i == 0 and skip_first:
                continue            # a chunk read from the middle starts inside a line
            m = stamp.match(raw.decode("utf8", "replace"))
            if m:
                h, mi, se, ms = (int(x) for x in m.groups())
                out.append((here, h * 3600 + mi * 60 + se + ms / 1000.0))
        return out

    first = stamped(head, 0, False)[:1]
    last = stamped(tail, tail_at, bool(tail_at))[-1:]
    if not first or not last or first[0][0] >= last[0][0]:
        return 0.0
    return mtime - ((last[0][1] - first[0][1]) % 86400)


def crash_is_this_session(crash, install_dir) -> bool:
    when = event_epoch(getattr(crash, "when", ""))
    ran = last_log_write(install_dir)
    if not when or not ran:
        return True
    # A fault from before the session began belongs to an earlier launch:
    # #250's GameWorks crash came 21 seconds before ReShade's first line and
    # the old five-minute window took it for this session.
    start = session_start(install_dir)
    if start and start <= ran:
        return when >= start - 5
    return when >= ran - 300


def fault_in_this_folder(crash, install_dir) -> bool:
    mod = str(getattr(crash, "module", "") or "").replace("/", "\\")
    if not ("\\" in mod or ":" in mod):
        return True
    try:
        here = str(Path(install_dir).resolve()).replace("/", "\\").lower()
    except (OSError, ValueError, TypeError):
        return True
    # The folder must be followed by a separator: a bare substring test read
    # C:\Games\X2\a.dll as inside C:\Games\X, and a fault in
    # another game overrode "never ran" (ctl-fault-folder).
    return here.rstrip("\\") + "\\" in mod.lower()


# OptiScaler's own unload. A process that faults does not write it: Windows
# ends it without running the unload.
_OPTI_UNLOAD = ("DLL_PROCESS_DETACH", "Unloading OptiScaler")
# The standalone add-on's: the game destroying its graphics device. A clean
# exit writes "clean process shutdown" after it; a fault leaves this last.
_SA_CLOSING = ("standalone session ending",)
# A fault this long after the log's last write still belongs to those lines
# (#289: one second). Longer, or before it, and the log is about something else.
_CLOSING_WINDOW_S = 30


def waiting_verdict(rep) -> bool:
    """A verdict that only asks for one more launch ("play once and check
    again"): the logs had nothing yet, which a crash in the same session
    answers. Read by the game page and the watcher alike (#748)."""
    return str(getattr(rep, "verdict", "") or "").endswith("play once and check again.")


def crashed_waiting(mod: str) -> str:
    return ("ReShade loaded, and the game crashed before the add-on got going - Windows recorded the fault"
            + (f" in {mod}." if mod else "."))


def fault_while_closing(install_dir, crash=None) -> bool:
    """Was the game on its way out when Windows recorded this fault?

    #289: FINAL FANTASY VII REBIRTH ran at 78 fps, the person closed it, and
    ntdll recorded a heap fault one second after the game handed back its NGX
    parameters. "It ran, and then the game crashed" was said about a session
    that had been played and closed on purpose - and shared as a failure.

    Three things have to hold, because the log is appended to run after run
    and the markers are not only written at the end of one:
      - the install is the optiscaler route (no other route writes this log);
      - the fault is within _CLOSING_WINDOW_S after the log's last write - a
        game that died before OptiScaler wrote a line leaves the PREVIOUS
        run's unload at the end of the file;
      - the log's last lines are OptiScaler unloading, or the game destroying
        its NGX parameters AFTER releasing the feature. Parameters are also
        destroyed at start-up, right after the capability query.

    LIMIT: an engine that catches its own crash and exits in order writes the
    same ending, and a fault in its teardown then reads as one from closing
    although the person saw a crash. Nothing in the log tells the two apart.
    """
    d = Path(install_dir)
    try:
        route = str((diagnose._manifest(d) or {}).get("path") or "")
        if route == "standalone":
            # #744: the standalone add-on writes its own log, outside the
            # folder; "session ending" is the game tearing its device down.
            # One file for every game: only this folder's when it is the
            # only standalone install.
            if diagnose.chain._other_standalone(d):
                return False
            f = diagnose.model.STANDALONE_LOG
        elif route == "optiscaler":
            f = diagnose._opti_log(d) or d / "OptiScaler.log"
        else:
            return False
        # Windows gives the fault in whole seconds and the file's time has a
        # fraction: a fault in the same second as the last write reads as
        # up to a second BEFORE it.
        after = event_epoch(getattr(crash, "when", "")) - f.stat().st_mtime
        if not -1.0 <= after <= _CLOSING_WINDOW_S:
            return False
        with open(f, "rb") as fh:
            fh.seek(0, 2)
            fh.seek(max(0, fh.tell() - 4096))
            lines = [ln for ln in fh.read().decode("utf8", "replace").splitlines() if ln.strip()]
    except (OSError, TypeError, ValueError):
        return False
    last = lines[-4:]
    if route == "standalone":
        return any(k in ln for ln in last for k in _SA_CLOSING)
    if any(k in ln for ln in last for k in _OPTI_UNLOAD):
        return True
    return any("TryDestroyNGXParameters" in ln for ln in last) \
        and any("ReleaseFeature" in ln for ln in lines[-40:])


CLOSING_FAULT_NOTE = ("        OptiScaler's log or the standalone add-on's ends with the game releasing its DLSS "
                      "resources, tearing its graphics device down, or OptiScaler unloading - what the log shows when a game is on its way out - and "
                      "Windows recorded the fault within "
                      "seconds of that. It is read as a fault from closing, after the session, and does not "
                      "count against the result.")


def note_closing_fault(rep, crash) -> str:
    """The fault that is not counted still goes on the record: a finding, so
    the bug report carries it (its `windows event:` line is only printed for a
    fault that counts), and the sentence for the screen."""
    mod = str(getattr(crash, "module", "") or "")
    said = (f"Windows recorded {getattr(crash, 'exe', 'the game')} faulting" + (f" in {mod}" if mod else "")
            + f" at {getattr(crash, 'when', '?')} UTC, as the game closed - not counted.")
    try:
        # once: the watcher's answer and a late "did it work?" can meet on one report
        if not any(f.title == said for f in rep.findings):
            rep.add(diagnose.INFO, said, " ".join(CLOSING_FAULT_NOTE.split()))
    except Exception:
        pass
    return said


def crash_counts(crash, install_dir) -> bool:
    """A fault of this session that ended it - not one recorded as it closed."""
    return crash_is_this_session(crash, install_dir) and not fault_while_closing(install_dir, crash)


class GameControl:
    # ================================================================ state
    def _game_init(self) -> None:
        self.game = None
        self.support = None
        self.route = ""
        self.route_fit: dict = {}
        self.notes: list[tuple[str, str]] = []
        self.catalog: dict = {}
        self.feeder_tags: list[tuple[str, bool]] = []
        self.entering = False
        self.action = ""            # installing / autopilot / diagnosing / uninstalling / preview ...
        self.progress: tuple | None = None
        self.result: dict | None = None     # what the page shows after an action
        self.steps: list[tuple[str, str]] = []
        self.seen_exe = None
        self.profile = "(none)"
        self.profile_extra = None
        self._auto_stop = False
        self._community = None
        self._watcher = None
        self.clipping = False
        self._noted_routes: set = set()
        self._f10_said = None
        self._why_full = self._tier_full = ""
        self.settings: dict = {}
        self.target_fps = prefs.get("target_fps") or ""
        # The game a running job belongs to. A person may open another game
        # while an autopilot pass waits for the first one to close; what the
        # job says when it ends belongs to its own game, not the page on screen.
        self.job_game = None
        self._prog_job = None
        self._seed_from_record = False
        self._route_notes: list[tuple[str, str]] = []
        self._defaults_for = None
        self._forget_last_session()

    def forget_diagnosis(self) -> None:
        """The last answer and the fault it read, once the folder changed."""
        self._last_diag = None
        self._last_crash = None

    def _forget_last_session(self) -> None:
        self._last_diag = None
        self._last_crash = None
        self._tune = None
        self._measured = None
        self._measured_rows = None
        self._card_measured = None
        self._noted_routes = set()
        self._worked = {}
        self.result = None
        self.seen_exe = None
        # 3.0: the benchmark asked of this game ({"since", "state", "result",
        # "why"}), the built-in DLSS 5 question answered, crash protection
        self.bench = None
        job = getattr(self, "_bench_job", None)
        if job is not None:
            try:
                self.root.after_cancel(job)
            except Exception:
                pass
        self._bench_job = None
        self._builtin_ok = False
        self._crash_guard = False

    def default_settings(self, g) -> dict:
        try:
            prev = installer._previous_manifest(g.install_dir) or {}
            swapped = bool((prev.get("components") or {}).get("remix_runtime"))
        except Exception:
            swapped = False
        return {
            "provider": 3, "renodx": AUTO, "dlssnr": AUTO, "dlss": AUTO, "dlssd": DLSSD_KEEP,
            "keep_dlss": True, "workres": 100, "preset": 0, "hdr": -1, "nr_preset": 0,
            "nr_style": 0, "nr_passes": 0, "fg": False, "feeder": "stable", "opti_build": "",
            "dxvk": False, "mfg": False, "vr": False, "remix_swap": swapped, "gpu_pref": True,
            "feed_helper": False,
            "opti_proxy": "", "reshade_proxy": "", "own_fg": "",
            # 3.0: the in-game probe (on by default), the switches of Dalga
            # B/F/G and the look dials (-1: the component's own value)
            "probe": True, "nr_off": False, "hud_untouched": False, "vr_headset": False, "fps_cap": 0,
            "fov_scale": -1, "fov_preset": -1, "fov_passes": -1, "fov_foveated": True,
            "highlight_protect": False, "hp_strength": -1, "hp_threshold": -1,
            "look_tone": -1, "look_skin": -1, "look_mask": -1,
            "own_dlssnr": "", "own_optiscaler": "", "own_reshade": "", "own_feeder": "",
        }

    def _defaults(self) -> dict:
        """default_settings for the game on the page, read once per entry.

        changed() asks it for every row on every redraw, and each ask read
        the install record from disk on the Tk thread."""
        g = self.game
        hit = self._defaults_for
        if hit is None or hit[0] is not g:
            hit = (g, self.default_settings(g) if g is not None else {})
            self._defaults_for = hit
        return hit[1]

    # ================================================================ entering a game
    def enter_game(self, g) -> None:
        if self.game is not g:
            self._forget_last_session()
            self.settings = self.default_settings(g)
            self.profile, self.profile_extra = "(none)", None
            # A game that is installed opens on what it was installed with,
            # once per entry: re-entering after an api or exe change keeps
            # what the person has set since.
            self._seed_from_record = True
        self.game = g
        self._defaults_for = None
        self.support = None
        self.entry = {}
        self.entering = True
        self.watch_this_game(g)
        sm = self._sm()

        def work():
            try:
                drv = gpu.driver_version()
                sup = dlss.detect(g.install_dir, g.folder, g.api, g.bitness or 0, sm, driver=drv,
                                  shared=community.cached(), exe=g.exe)
                fit = {o: dlss.fit(o, g.api, sup.native_dlss, sm, upscaler=getattr(sup, "upscaler", ""))
                       for o in sup.options}
                ac = anticheat.detect(g.install_dir, g.folder)
                extra = {
                    "ac": ac,
                    "reengine": sup.recommended != dlss.REMIX and reengine.detected(g.install_dir),
                    "shared": games._recorded_exe(g.install_dir),
                    "dxvk": bool(installer.wants_dxvk(g)),
                    "ok": installer.check_supported(g),
                    "seen": self._seen_other_exe_for(g),
                }
                extra.update(self._entry_reads(g, sm))
                extra.update(self._entry_reads_30(g, sup))
                self.q.put(("entered", (g, sup, fit, extra)))
            except Exception:
                log.exception(f"reading {g.name}")
                self.q.put(("enterfail", (g, traceback.format_exc())))
        threading.Thread(target=work, daemon=True).start()
        if not self.catalog:
            self.load_catalog()

    @staticmethod
    def _entry_reads(g, sm) -> dict:
        """What the settings rows ask on every redraw and cannot ask the disk
        there: the multi-frame-generation answer (a bounded walk of the whole
        game folder for DLSS-G), the renodx builds in Downloads/Desktop, the
        install record. Worker thread only - read once per entry."""
        out: dict = {}
        try:
            out["mfg"] = bool(_mfg.applies(sm, g.api, g.install_dir, g.folder)[0])
        except Exception:
            out["mfg"] = False
        try:
            out["renodx_local"] = {sf: prefs.find_renodx(sf=sf)[0] for sf in (False, True)}
        except Exception:
            out["renodx_local"] = {}
        try:
            out["own_fg"] = ownfg.available()
        except Exception:
            out["own_fg"] = []
        out["stopped"] = _stopped_reason(g)
        try:
            out["dlss_beside"] = (Path(g.install_dir) / "nvngx_dlss.dll").is_file()
        except OSError:
            out["dlss_beside"] = False
        try:
            out["manifest"] = installer._previous_manifest(g.install_dir) or {}
            out["installed_opt"] = installer.options_from_manifest(g.install_dir) if out["manifest"] else None
        except Exception:
            out["manifest"], out["installed_opt"] = {}, None
        return out

    @staticmethod
    def _entry_reads_30(g, sup) -> dict:
        """3.0's reads for the page, off the Tk thread, once per entry: does
        the game ship DLSS 5 itself, a foreign foveated hook in the folder,
        an update that took our files out, the versions that worked, a
        crash on launch, the probe's last heartbeat, the benchmark, the
        launch arguments. Each one alone: one failing read leaves the rest."""
        out: dict = {}
        d = g.install_dir
        try:
            out["builtin_nr"] = list(dlss.built_in_nr(d, g.folder, evidence=list(getattr(sup, "evidence", None) or [])))
        except Exception:
            out["builtin_nr"] = []
        try:
            out["cheeky"] = str(pe.cheeky_warning(d) or "")
        except Exception:
            out["cheeky"] = ""
        try:
            up = installer.game_updated(g)
            out["updated"] = up if isinstance(up, dict) and up.get("offer") else None
        except Exception:
            out["updated"] = None
        try:
            # the in-game "works" answer becomes a record here too, not only
            # when the tool was open as the game closed (ctl_watch)
            autopilot.probe_verdict(g)
        except Exception:
            pass
        try:
            out["worked"] = bool(installer.worked_versions(d))
        except Exception:
            out["worked"] = False
        try:
            co = installer.crash_offer(g)
            out["crash"] = co if isinstance(co, dict) and co.get("text") else None
        except Exception:
            out["crash"] = None
        try:
            since = diagnose._installed_at(d)
        except Exception:
            since = None
        try:
            out["probe"] = probe.read(d, since=since)
        except Exception:
            out["probe"] = None
        try:
            # this install's run only: an earlier install's would be printed
            # on the card as this one's
            st, res, why = benchmark.state(d, _bench_exe(g), since)
            asked = _bench_request_since(d) if st == "pending" else None
            out["bench"] = {"since": asked, "state": st, "result": res, "why": why} if st != "none" else None
        except Exception:
            out["bench"] = None
        try:
            out["launch_args"] = str(prefs.launch_args(d) or "")
        except Exception:
            out["launch_args"] = ""
        try:
            name, why = installer.alternate_proxy(g)
            out["alt_proxy"] = [str(name), str(why)] if name else None
        except Exception:
            out["alt_proxy"] = None
        try:
            cards = gpu.list_adapters()
            out["adapters"] = [a for a in cards if isinstance(a, dict)] if isinstance(cards, list) else []
            out["second_gpu"] = gpu.second_gpu_nr(out["adapters"])
        except Exception:
            out["adapters"], out["second_gpu"] = [], None
        return out

    def _on_entered(self, payload) -> None:
        g, sup, fit, extra = payload
        if g is not self.game:
            return
        self.entering = False
        self.support, self.route_fit = sup, fit
        self.entry = extra
        self._defaults_for = None
        # the last benchmark this game ran, unless one asked for now waits
        if not (isinstance(self.bench, dict) and self.bench.get("since")):
            self.bench = extra.get("bench")
        self._bench_on_entry()
        self._builtin_ok = False
        self.settings["dxvk"] = extra.get("dxvk", False)
        self.seen_exe = extra.get("seen")
        self._why_full = str(sup.reason or "")
        try:
            # A GTX 16 is sm 75 and must not read "RTX 20/30 ... works"
            tier = None if gpu.no_dlss_here() else gpu.tier_note(self._sm())
        except Exception:
            tier = gpu.tier_note(self._sm())
        self._tier_full = str(tier or "")
        self.write("")
        self.write(f"=== {g.name} ===", "head")
        if extra["dxvk"]:
            self.write(f"> {g.exe.name if g.exe else g.name} closes itself when ReShade loads inside it - it "
                       f"runs through DXVK (Vulkan) instead, with ReShade as a Vulkan layer.", "ok")
        if sup.native_dlss:
            self.write(f"> this game ships its own dlss ({', '.join(sup.evidence[:3])})", "ok")
        elif getattr(sup, "upscaler", ""):
            self.write(f"> no dlss, but the game ships {sup.upscaler.upper()} "
                       f"({', '.join(sup.upscaler_evidence[:2])}) - optiscaler can redirect those calls "
                       f"into dlss, then neural rendering", "ok")
        elif g.api in ("DX11", "DX12", "Unknown") and g.bitness == 64:
            self.write(f"> no dlss files found under {g.folder} - the native and optiscaler routes need "
                       f"the game's own dlss. if this game does have dlss, use 'report a bug' under help "
                       f"and say where the nvngx_dlss.dll is.", "warn")
        if self._why_full:
            # Moved by shared results: the whole reason, or the counts it
            # rests on are cut off at the first sentence (gate 2.0.6).
            self.write(f"> {self._why_full if getattr(sup, 'shared_from', '') else first_sentence(self._why_full)}")
        if tier:
            self.write(f"> {first_sentence(tier)}")
        self._gpu_note()
        cands = g.candidates or ([g.exe] if g.exe else [])
        if len(cands) > 1:
            self.write(f"!! this folder has {len(cands)} executables; selected {g.exe.name} - if the game "
                       f"launches a different one, change 'target exe' in settings", "warn")
        if not extra.get("ok", (True, ""))[0] and getattr(g, "exe_warning", ""):
            try:
                self.game_page.settings_open = True
            except Exception:
                pass
        route = sup.recommended
        # The route and settings it was installed with, not the tool's pick
        # for a new install: 'update (n)' and 'install again' send opts(), and
        # a game set up on another route (autopilot, try <route>, by hand)
        # was being moved to the recommended one with every setting reset.
        seed = extra.get("installed_opt") if self._seed_from_record else None
        self._seed_from_record = False
        if seed is not None and seed.path not in sup.options:
            self.write(f"> installed on the {seed.path} route, which this game is not offered now - "
                       f"showing {route}", "warn")
            seed = None
        if seed is not None:
            route = seed.path
        elif self.profile_extra is not None and self.profile_extra.path in sup.options:
            route = self.profile_extra.path
        self.apply_route(route)
        if seed is not None:
            self._settings_from(seed, extra.get("manifest") or {})
        self.refresh("game")

    def _on_enterfail(self, payload) -> None:
        g, text = payload
        if g is not self.game:
            return
        self.entering = False
        self.write(text.strip().splitlines()[-1], "err")
        self.refresh("game")

    def _gpu_note(self) -> None:
        try:
            card, _sm = gpu.detect()
        except Exception:
            card = _sm = None
        if card:
            # A card that is NVIDIA's and still cannot run DLSS (#770: a GTX
            # 1650 was told "RTX 20/30 ... works, but heavy").
            no_dlss = gpu.no_dlss_here()
            if no_dlss:
                self.write(f"!! {no_dlss}", "warn")
            return
        vendor = None
        try:
            vendor = gpu.other_vendor()
        except Exception:
            pass
        if vendor == "AMD":
            # A Radeon has its own route (amd, TheAutomatic's DLSSNR-AMD):
            # "will not run here" was the answer before that route existed.
            try:
                name, arch = gpu.amd_card()
                why = gpu.amd_refusal(name, arch)
            except Exception:
                why = None
            if why:
                self.write(f"!! {why}", "warn")
            else:
                self.write("> Radeon card: the amd route (TheAutomatic's DLSSNR-AMD) is the route here - "
                           "pick it and press install", "head")
            return
        self.write("!! no NVIDIA or Radeon card detected - none of the routes can run DLSS 5 on this graphics card", "warn")

    def watch_this_game(self, g) -> None:
        if g is None:
            return
        try:
            man = installer._previous_manifest(g.install_dir) or {}
            if not man:
                return
            if self._watcher is None:
                self._watcher = watch.Recorder()
            self._watcher.add(g.install_dir, list(man.get("files") or []), exe=str(man.get("exe") or ""))
        except Exception:
            pass

    # ================================================================ routes
    def route_label(self, o: str) -> str:
        usable, note = self.route_fit.get(o, (True, ""))
        label = dlss.LABELS[o].split(" - ")[0]
        if not usable:
            return f"{label}  (not for this pc)"
        if self.support and o == self.support.recommended:
            return f"{label}  (recommended)"
        return label

    def level(self, route: str | None = None) -> str:
        if not self.game:
            return ""
        try:
            return installer.reliability(self.game, route or self.route)[0]
        except Exception:
            return ""

    def apply_route(self, path: str) -> None:
        """Choose a route: its notes, and the settings it cannot use set back."""
        g = self.game
        self.route = path
        s = self.settings
        usable, note = self.route_fit.get(path, (True, ""))
        parts: list[tuple[str, str]] = []
        if g and g.exe_warning:
            parts.append(("warn", games.XBOX_EXE_CHOSEN))
        if not usable:
            parts.append(("bad", f"not for this pc - {note}."))
        try:
            foreign = installer.other_ngx_hooks(g.install_dir, path) if g else []
        except Exception:
            foreign = []
        for kind, line in getattr(dlss, "CONFLICTS", {}).get(path, ()):
            if kind == "folder" and foreign:
                parts.append(("warn", f"{', '.join(foreign[:3])} in this folder - {line}"))
        for line in dlss.quirks(g.exe if g else None, g.api if g else ""):
            parts.append(("warn", line))
        try:
            warn = dlss.driver_warning(path, gpu.driver_version(),
                                       offered=getattr(self.support, "options", None))
        except Exception:
            warn = None
        if warn:
            parts.append(("driver", first_sentence(warn, 150)))
        ac = getattr(self, "entry", {}).get("ac")
        if ac is not None and ac.present:
            parts.append(("bad", f"{ac.summary} is installed here ({ac.found}) - an online game's anti-cheat "
                                 f"can refuse to start, remove the files or ban the account"))
        if getattr(self, "entry", {}).get("reengine"):
            parts.append(("note", "RE Engine (Capcom) game - REFramework goes in first so ReShade survives"))
        shared = getattr(self, "entry", {}).get("shared")
        if shared and g and g.exe and shared.lower() != g.exe.name.lower():
            parts.append(("note", f"this folder is already set up for {shared}; both executables use the "
                                  f"same files"))
        if getattr(g, "emu", None):
            parts.append(("note", g.emu.renderer_hint))
        self._route_notes = parts
        # what this route cannot use goes back to its default
        if not self.shown_setting("fg"):
            s["fg"] = False
        if not self.shown_setting("dxvk"):
            s["dxvk"] = False
        if not self.shown_setting("mfg"):
            s["mfg"] = False
        if not self.shown_setting("vr"):
            s["vr"] = False
        if not self.shown_setting("feed_helper"):
            s["feed_helper"] = False
        if not self.shown_setting("remix_swap"):
            s["remix_swap"] = False
        if not self.shown_setting("own_fg"):
            s["own_fg"] = ""
        if not self.shown_setting("dlssd"):
            s["dlssd"] = DLSSD_KEEP
        for key in ("nr_off", "hud_untouched", "vr_headset", "highlight_protect"):
            if not self.shown_setting(key):
                s[key] = False
        if not self.shown_setting("fps_cap"):
            s["fps_cap"] = 0
        if self.work_applies():
            if path == dlss.OPTI:
                if s["workres"] == 100 or s["workres"] < 50:
                    s["workres"] = optiscaler.NR_SCALE_DEFAULT
            elif s["workres"] < 50:
                s["workres"] = 100
        else:
            s["workres"] = 100
        if g and path == dlss.STANDALONE and reshade_ini.overlay_key_name() == "F10":
            k = (str(g.install_dir), path)
            if self._f10_said != k:
                self._f10_said = k
                self.write(F10_CLASH, "warn")
        self._refresh_notes()
        if g:
            level, why = installer.reliability(g, path)
            self.write(f"> route: {dlss.LABELS[path]}  [{level}]", "head")
            self.write(f"  {first_sentence(why)}")
            if not usable:
                self.write(f"  !! not for this pc: {note}", "warn")
            try:
                self.write(f"  plan: {' -> '.join(installer.plan(g, self.opts()))}")
            except Exception:
                pass
            if path not in self._noted_routes:
                self._noted_routes.add(path)
                self.community_note()
                self.hdr_note()

    def _refresh_notes(self) -> None:
        """The notes on the page: what the route says, and before those what
        the current settings put at risk. The runtime swap (#225) and the F10
        clash (#214) were written to the log only, and the log is closed."""
        g, s = self.game, self.settings
        mine: list[tuple[str, str]] = []
        if g is not None and s:
            if self.shown_setting("keep_dlss") and not s.get("keep_dlss", True) and (
                    getattr(self.support, "native_dlss", False) or (getattr(self, "entry", {}) or {}).get(
                        "dlss_beside")):
                mine.append(("bad", self._swap_note("nvngx_dlss.dll")))
            if self.shown_setting("dlssd") and s.get("dlssd", DLSSD_KEEP) != DLSSD_KEEP:
                mine.append(("bad", self._swap_note("nvngx_dlssd.dll")))
            if self.route == dlss.STANDALONE and reshade_ini.overlay_key_name() == "F10":
                mine.append(("warn", F10_CLASH[3:] if F10_CLASH.startswith("!! ") else F10_CLASH))
        e = getattr(self, "entry", {}) or {}
        if g is not None and e.get("builtin_nr"):
            # the game ships DLSS 5 itself: turning it on in the game beats a mod
            mine.append(("warn", dlss.built_in_nr_note(self.sm)))
        if g is not None and e.get("cheeky"):
            mine.append(("bad", str(e["cheeky"])))
        if g is not None and self.route == dlss.FOVEATED:
            mine.append(("info", i18n.t("note.fov_f8")))
            mine.append(("info", i18n.t("note.fov_vr")))
        self.notes = mine + list(self._route_notes)

    @staticmethod
    def _swap_note(name: str) -> str:
        return (f"{name} is swapped: the game's own file is replaced - an online game's anti-cheat can treat "
                f"that as tampering, and a launcher that verifies its files puts its own back. Keep the "
                f"game's own for anything played online.")

    def has_rr(self) -> bool:
        sup = self.support
        if sup is None or self.game is None:
            return False
        return any(str(e).lower().endswith("nvngx_dlssd.dll") for e in (getattr(sup, "evidence", None) or []))

    def work_applies(self, route: str | None = None) -> bool:
        """OptiScaler always; the feeder on the 64-bit D3D11 path only - and not
        through DXVK, where the add-on runs on Vulkan and ignores the value."""
        g = self.game
        route = route or self.route or dlss.FEEDER
        if route == dlss.OPTI:
            return True
        if route != dlss.FEEDER:
            return False
        # the helper mode runs at 100% (DLSS5-Feeder's own notes)
        if self.settings.get("feed_helper"):
            return False
        return bool(g and g.bitness == 64 and g.api == "DX11" and not self.settings.get("dxvk"))

    def shown_setting(self, key: str) -> bool:
        """Is this setting on the page for the route? The one rule the page,
        Options and the reset in apply_route all read.

        Taken from what the installer reads per route, not from what the 1.9
        window showed: Remix reads only dlssnr and the runtime swap, OptiScaler
        returns before ReShade, the add-on and the feed configs, DXVK is refused
        on renodx/upstream/standalone/optiscaler/remix and forced on DX9, and
        preset/hdr are the feeder's alone.
        """
        g, r = self.game, self.route
        opti, feeder, remix = r == dlss.OPTI, r == dlss.FEEDER, r == dlss.REMIX
        api = g.api if g else ""
        reshade_routes = r in (dlss.NATIVE, dlss.BRIDGE, dlss.FEEDER, dlss.RENODX, dlss.UPSTREAM, dlss.STANDALONE,
                               dlss.UPLIFT)
        # Only the rule asked is evaluated. This is asked for every row on
        # every redraw (and by apply_route and opts()); building the whole
        # table each time ran every rule, the disk-reading ones included,
        # about 26 times a redraw.
        rules = {
            # a protected Xbox executable cannot be read: its architecture is
            # asked, like its graphics api (#157)
            "bits": lambda: bool(g) and bool(getattr(g, "exe_warning", "")),
            "exe": lambda: bool(g and len(g.candidates or []) > 1),
            "route": lambda: True,
            "api": lambda: bool(g) and getattr(g, "kind", "") != "video",
            "opti_proxy": lambda: opti,
            "provider": lambda: feeder,
            "reshade_proxy": lambda: reshade_routes and api != "Vulkan"
            and not (api in ("DX9", "DX8") or bool(self.settings.get("dxvk"))),
            "renodx": lambda: r in (dlss.NATIVE, dlss.BRIDGE, dlss.FEEDER, dlss.RENODX),
            "dlssnr": lambda: True,
            # With 'keep the game's own' on and the game's file beside the
            # executable, the install leaves that file alone and never reads
            # this choice; a game with none still gets the build picked here.
            "dlss": lambda: r not in (dlss.UPSTREAM, dlss.REMIX, dlss.UPLIFT, dlss.AMD, dlss.FOVEATED) and not (
                bool(self.settings.get("keep_dlss", True)) and self.shown_setting("keep_dlss")
                and bool((getattr(self, "entry", {}) or {}).get("dlss_beside"))),
            "keep_dlss": lambda: r not in (dlss.UPSTREAM, dlss.REMIX, dlss.UPLIFT, dlss.AMD, dlss.FOVEATED) and (g is None or g.bitness != 32),
            "dlssd": lambda: self.has_rr() and reshade_routes,
            "workres": lambda: self.work_applies(),
            "preset": lambda: feeder,
            "hdr": lambda: feeder,
            "nr_preset": lambda: opti,
            "nr_style": lambda: opti,
            # only the pre-SR forks read [DlssNr] Passes (#957)
            "nr_passes": lambda: opti and optiscaler.is_presr(str(self.settings.get("opti_build") or "")),
            "fg": lambda: opti and api == "DX12",
            "feeder": lambda: feeder,
            # feeder 1.18.0+: NGX in host64's helper process, for a 64-bit
            # game whose own process cannot run it (#1035)
            "feed_helper": lambda: feeder and bool(g) and g.bitness == 64,
            "opti_build": lambda: opti,
            # the person's own frame generation files go in with OptiScaler,
            # and only a D3D12 game has DLSS frame generation to act on
            "own_fg": lambda: bool(g) and opti and api == "DX12",
            # the way out of a chosen set, beside it
            "own_fg_forget": lambda: self.shown_setting("own_fg")
            and (self.settings.get("own_fg") or "") in ownfg.RECIPES,
            # api == DX11, or a game known to close itself on a ReShade DLL
            # whose API somebody has set by hand: hiding the row then forced
            # the box off (apply_route below), and the one game that must have
            # DXVK was installed without it
            "dxvk": lambda: bool(g) and r in (dlss.NATIVE, dlss.BRIDGE, dlss.FEEDER) and (
                api == "DX11" or bool(installer.wants_dxvk(g))),
            "mfg": lambda: bool(g) and reshade_routes and self._mfg_applies(),
            "overlay_key": lambda: bool(g) and not remix,
            "vr": lambda: bool(g) and reshade_routes and (g.bitness or 64) == 64,
            "remix_swap": lambda: bool(g) and remix,
            # only where Windows has two GPUs to choose between (#427)
            "gpu_pref": lambda: bool(g) and gpupref.hybrid(),
            # 3.0. The in-game probe is an add-on: wherever ReShade loads
            # add-ons (installer._place_probe), the amd route's ReShade side too
            "probe": lambda: bool(g) and (reshade_routes or (r == dlss.AMD and self._amd_sub() == amdnr.SUB_RESHADE)),
            # installer.NR_OFF_ROUTES: the component has an off switch
            "nr_off": lambda: bool(g) and r in NR_OFF_ROUTES,
            # installer.hud_applies: the pre-SR forks and the amd route's
            # OptiScaler plugin read it
            "hud_untouched": lambda: bool(g) and ((opti and optiscaler.is_presr(str(self.settings.get("opti_build") or "")))
                                                  or (r == dlss.AMD and self._amd_sub() == amdnr.SUB_OPTI)),
            # the headset mode is the VR layer without a proxy DLL: under 'vr'
            "vr_headset": lambda: self.shown_setting("vr") and bool(self.settings.get("vr")),
            "fps_cap": lambda: bool(g) and opti,
            # CheekyFoveatedDLSS.ini, the foveated route only (installer.FOVEATED_KEYS)
            "fov_scale": lambda: bool(g) and r == dlss.FOVEATED,
            "fov_preset": lambda: bool(g) and r == dlss.FOVEATED,
            "fov_passes": lambda: bool(g) and r == dlss.FOVEATED,
            "fov_foveated": lambda: bool(g) and r == dlss.FOVEATED,
            # installer.HP_ROUTES; the dials only while it is on
            "highlight_protect": lambda: bool(g) and r in (dlss.FEEDER, dlss.BRIDGE),
            "hp_strength": lambda: self.shown_setting("highlight_protect") and bool(self.settings.get("highlight_protect")),
            "hp_threshold": lambda: self.shown_setting("hp_strength"),
            # installer.look_applies: renodx-dlss SF's look, the renodx route
            "look_tone": lambda: bool(g) and r == dlss.RENODX,
            "look_skin": lambda: bool(g) and r == dlss.RENODX,
            "look_mask": lambda: bool(g) and r == dlss.RENODX,
            "launch_args": lambda: bool(g) and getattr(g, "kind", "") != "video",
            # installer.OWN_ROUTES: the routes that install that component;
            # ReShade's own DLL not where ReShade goes in as a layer or
            # through DXVK (installer.own_file_problem refuses it there)
            "own_dlssnr": lambda: bool(g) and r in installer.OWN_ROUTES["dlssnr"],
            "own_optiscaler": lambda: bool(g) and r in installer.OWN_ROUTES["optiscaler"],
            "own_reshade": lambda: bool(g) and r in installer.OWN_ROUTES["reshade"] and api not in (
                "Vulkan", "DX9", "DX8") and not self.settings.get("dxvk") and not self.settings.get("vr"),
            "own_feeder": lambda: bool(g) and r in installer.OWN_ROUTES["feeder"],
        }
        rule = rules.get(key)
        return bool(rule()) if rule is not None else False

    def _mfg_applies(self) -> bool:
        """Read once when the game is entered (a walk of the whole game folder
        for DLSS-G - never on the Tk thread); False until that read lands."""
        return bool((getattr(self, "entry", {}) or {}).get("mfg"))

    def _look_of(self) -> dict:
        """The renodx look dials the person set, as Options.look carries
        them ({reshade_ini.LOOK_KEYS name: percent}, AutoMask 0/1)."""
        s, out = self.settings, {}
        for key, name in (("look_tone", "LocalToneStrength"), ("look_skin", "SkinStructureStrength")):
            v = _dial(s.get(key))
            if v >= 0:
                out[name] = v
        m = _int_or(s.get("look_mask"), -1)
        if m in (0, 1):
            out["AutoMask"] = m
        return out

    def _amd_sub(self) -> str:
        """The amd route's two shapes (amdnr.sub_route), for the game shown."""
        g, sup = self.game, self.support
        if g is None:
            return ""
        return amdnr.sub_route(g.api, g.bitness, bool(getattr(sup, "native_dlss", False)),
                               str(getattr(sup, "upscaler", "") or ""))

    def _renodx_local(self, sf: bool):
        """The renodx build of your own for this family, as read on entry."""
        return ((getattr(self, "entry", {}) or {}).get("renodx_local") or {}).get(bool(sf))

    # ================================================================ settings
    def set_setting(self, key: str, value) -> None:
        s = self.settings
        old = s.get(key)
        s[key] = value
        g = self.game
        if key == "route":
            self.apply_route(value)
        elif key == "keep_dlss" and not value and g is not None and (
                (g.install_dir / "nvngx_dlss.dll").is_file() or getattr(self.support, "native_dlss", False)):
            self.warn_swap("nvngx_dlss.dll")
        elif key == "dlssd" and value != DLSSD_KEEP:
            self.warn_swap("nvngx_dlssd.dll")
        elif key == "opti_proxy" and value and g is not None:
            p = g.install_dir / value
            if p.is_file() and not optiscaler.is_optiscaler(p):
                self.write(f"  note: this game already has its own {value}. It is backed up and restored "
                           f"on uninstall, but another name is safer.")
        elif key == "opti_build" and s.get("nr_preset") not in optiscaler.nr_presets(str(value or ""), self._sm()):
            s["nr_preset"] = 0
        elif key == "feeder" and value not in ("stable", "pre"):
            self.write(f"> feeder pinned to {value} - the matching DLSS 5 add-on build is chosen for it")
            self.hdr_note(value)
        elif key == "overlay_key":
            vk = reshade_ini.OVERLAY_KEYS.get(value, 0)
            prefs.set_("overlay_key", 0 if "default" in value else vk)
            s.pop("overlay_key", None)
            if "default" not in value:
                self.write(f"> the overlay will open on {value} - press install to write it into this game")
            if value == "F10" and self.route == dlss.STANDALONE:
                self.write(F10_CLASH, "warn")
        elif key == "target_fps":
            s.pop("target_fps", None)
            try:
                v = int(float(value)) if value else 0
            except (TypeError, ValueError, OverflowError):
                v = 0
            if v and not 20 <= v <= 480:
                v = 0
            self.target_fps = v or ""
            prefs.set_("target_fps", self.target_fps)
        if key in ("keep_dlss", "dlssd", "overlay_key", "dxvk"):
            self._refresh_notes()
        if old != value:
            self.refresh("game", soft=True)

    def warn_swap(self, name: str) -> None:
        self.write("")
        for line in anticheat.swap_message(name).splitlines():
            self.write(f"!! {line}" if line.strip() else "", "warn")

    def overlay_key(self) -> str:
        try:
            vk = int(prefs.get("overlay_key") or 0)
        except (TypeError, ValueError):
            vk = 0
        for name, code in reshade_ini.OVERLAY_KEYS.items():
            if code == vk and (vk or "default" in name):
                return name
        return "route default"

    def set_api(self, chosen: str) -> None:
        g = self.game
        if not g:
            return
        games.set_api_override(g.folder, chosen or None)
        detected = getattr(g, "api_detected", "") or g.api
        if chosen:
            g.api, g.api_why = chosen, f"set by hand (detected {detected})"
        else:
            try:
                g.api, g.api_why = games.emu_api(g, *pe.detect_api(g.exe))
            except Exception:
                g.api, g.api_why = games.emu_api(g, detected, "detected from the executable")
        self.write(f"> graphics api: {g.api}" + ("" if chosen else " (auto)"))
        self.forget_row(g)
        self.root.after(1, self.remember_library)
        self.enter_game(g)
        self.refresh("game")

    def set_bitness(self, bits) -> None:
        g = self.game
        if not g or not g.exe_warning:
            return
        games.set_bitness_override(g.folder, bits)
        g.bitness = bits
        self.forget_row(g)
        self.remember_library()
        self.enter_game(g)
        self.refresh("game")

    def set_exe(self, exe) -> None:
        g = self.game
        if not g or exe == g.exe:
            return
        self._forget_last_session()
        if exe not in (g.candidates or []):
            g.candidates = list(g.candidates or []) + [exe]
        g.exe = exe
        g.emu = None
        games.enrich(g, chosen=True)
        self.write(f"> target exe -> {g.exe.name}  ({g.bit_label} {g.api}); installing into {g.install_dir}",
                   "head")
        ok, why = installer.check_supported(g)
        if not ok:
            self.write(f"  not supported: {why}", "err")
        self.forget_row(g)
        self.remember_library()
        self.enter_game(g)
        self.refresh("game")

    def reset_settings(self) -> None:
        if not self.game:
            return
        keep_route = self.route
        self.settings = dict(self._defaults())
        self.settings["dxvk"] = bool(getattr(self, "entry", {}).get("dxvk"))
        self.profile, self.profile_extra = "(none)", None
        if self.support:
            self.apply_route(self.support.recommended if keep_route not in self.support.options
                             else self.support.recommended)
        self.write("> every setting is back on auto")
        self.refresh("game", soft=True)

    def changed(self, key: str) -> bool:
        """Did the person change this one? Only then is it drawn as changed."""
        if key == "route":
            return bool(self.support) and self.route != self.support.recommended
        if key == "overlay_key":
            return "default" not in self.overlay_key()
        if key == "api":
            return bool(self.game) and bool(games.api_override(self.game.folder))
        if key in ("exe", "bits"):
            return False
        d = self._defaults() if self.game else {}
        if key == "dxvk":
            return self.settings.get("dxvk") != bool(getattr(self, "entry", {}).get("dxvk"))
        if key == "workres":
            base = optiscaler.NR_SCALE_DEFAULT if self.route == dlss.OPTI else 100
            return self.settings.get("workres") != base
        return key in d and self.settings.get(key) != d[key]

    # ================================================================ catalog
    def load_catalog(self) -> None:
        def work():
            try:
                self.q.put(("catalog", sources.rhi_catalog()))
            except Exception as e:
                self.q.put(("log", (f"!! could not fetch the version list: {e}", "warn")))
            try:
                self.q.put(("feeders", sources.feeder_releases()))
            except Exception as e:
                log.write(f"feeder release list: {e}", "warn")
        threading.Thread(target=work, daemon=True).start()

    def _on_catalog(self, cat: dict) -> None:
        self.catalog = cat or {}
        if sources.last_fallback:
            self.write(f"!! {sources.last_fallback}", "warn")
        counts = {k: len(self.catalog.get(k, [])) for k in ("renodx", "dlssnr", "dlss", "dlssd")}
        self.write(f"> versions: renodx {counts['renodx']}, dlssnr {counts['dlssnr']}, dlss {counts['dlss']}"
                   + (f", ray reconstruction {counts['dlssd']}" if counts["dlssd"] else ""))
        self.refresh("game", soft=True)

    def _on_feeders(self, rels) -> None:
        self.feeder_tags = list(rels or [])
        self.refresh("game", soft=True)

    def choices(self, key: str) -> list[tuple[str, str]]:
        """(value, label) for a dropdown setting."""
        g = self.game
        if key == "route":
            return [(o, self.route_label(o)) for o in (self.support.options if self.support else [])]
        if key == "bits":
            return [("", "not set"), (64, "64-bit"), (32, "32-bit")]
        if key == "exe":
            out = []
            for c in (g.candidates or []):
                try:
                    out.append((c, str(c.relative_to(g.folder))))
                except ValueError:
                    out.append((c, str(c)))
            return out
        if key == "api":
            detected = getattr(g, "api_detected", "") or g.api
            return [("", "auto")] + [(a, _api_label(a)) for a in games.APIS]
        if key == "renodx":
            fam = "renodx_sf" if self.route == dlss.RENODX else "renodx"
            out = [(AUTO, "auto")] + [(e["label"], e["label"]) for e in self.catalog.get(fam, [])]
            # read on entry: find_renodx gives only the file the person
            # picked (or None) - nothing is searched for any more
            found = self._renodx_local(self.route == dlss.RENODX)
            if found:
                out.insert(1, ("local", f"your file: {found.name}"))
            return out
        if key == "dlssnr":
            return [(AUTO, "auto")] + [(e["label"], gpu.build_label(e["label"], amdnr.DLSSNR_PICKS if self.route == dlss.AMD
                                                                 else ()))
                                    for e in self.catalog.get("dlssnr", [])]
        if key == "dlss":
            return [(AUTO, "auto")] + [(e["label"], e["label"]) for e in self.catalog.get("dlss", [])]
        if key == "dlssd":
            return [(DLSSD_KEEP, "keep the game's own")] + [(e["label"], e["label"])
                                                           for e in self.catalog.get("dlssd", [])]
        if key == "opti_proxy":
            return [("", "auto")] + [(n, n) for n in optiscaler.PROXY_NAMES]
        if key == "reshade_proxy":
            return [("", "auto")] + [(n, n) for n in installer.RESHADE_PROXIES]
        if key == "provider":
            # On OpenGL the installer swaps LumeniteFX for VORT (it reads 0%
            # motion there), so those two are not offered as if they worked.
            gl = bool(g) and g.api == "OpenGL"
            # Feeder 2.0.0's built-in vectors are not verified by upstream on
            # Direct3D 10 or Vulkan, so they are not offered there.
            unproven = bool(g) and g.api in ("DX10", "Vulkan")
            return [(k, v[0]) for k, v in reshade_ini.PROVIDERS.items()
                    if not (gl and k in (3, 4)) and not (unproven and k == reshade_ini.BUILTIN)]
        if key == "preset":
            return [(k, "auto" if k == 0 else v) for k, v in feedcfg.PRESETS.items()]
        if key == "hdr":
            return [(k, "auto" if k == -1 else v.lower()) for k, v in feedcfg.HDR.items()]
        if key == "nr_preset":
            # wilsjo2's INT8/FP8/NVFP4 presets, on the cards they run on
            return [(k, "auto" if k == 0 else v.lower()) for k, v in optiscaler.nr_presets(
                str(self.settings.get("opti_build") or ""), self._sm()).items()]
        if key == "nr_style":
            return [(k, v.lower()) for k, v in optiscaler.NR_STYLES.items()]
        if key == "nr_passes":
            return list(optiscaler.NR_PASSES.items())
        if key == "feeder":
            return [("stable", "newest release"), ("pre", "newest pre-release")] + [
                (t, t + ("  (pre-release)" if pre or "beta" in t.lower() else "")) for t, pre in self.feeder_tags]
        if key == "opti_build":
            return [(k, v.split("  -  ")[0]) for k, v in optiscaler.BUILDS.items()]
        if key == "own_fg":
            # read on entry and after 'add your own...': the stored sets
            have = list((getattr(self, "entry", {}) or {}).get("own_fg") or [])
            cur = self.settings.get("own_fg") or ""
            if cur and cur not in have:
                have.append(cur)          # on the install record, kept in place
            return [("", "none")] + [(k, f"{ownfg.label(k)}  -  your files") for k in have
                                     if k in ownfg.RECIPES]
        if key == "overlay_key":
            return [(k, k) for k in reshade_ini.OVERLAY_KEYS]
        if key == "fps_cap":
            return [(v, "off" if v == 0 else f"{v} fps") for v in FPS_CAPS]
        if key == "fov_preset":
            return [(-1, "auto")] + [(v, str(v)) for v in range(0, 8)]
        if key == "fov_passes":
            return [(-1, "auto")] + [(v, str(v)) for v in (1, 2, 3)]
        if key == "look_mask":
            return [(-1, "auto"), (1, "on"), (0, "off")]
        return []

    def auto_says(self, key: str) -> str:
        """What 'auto' resolves to, shown dim beside it."""
        g = self.game
        if key == "api":
            detected = getattr(g, "api_detected", "") or (g.api if g else "")
            return _api_label(games.emu_api(g, detected, "")[0])
        if key == "reshade_proxy":
            return installer._proxy_name(g.api if g else "", "") if g else ""
        if key == "renodx":
            return "newest that works here"
        if key == "dlssnr":
            return "matches your card"
        if key == "dlss":
            return "newest"
        if key == "opti_proxy":
            return "a free name"
        if key == "overlay_key":
            return "Insert" if self.route == dlss.OPTI else "Home"
        return ""

    # ================================================================ the install contract
    def opts(self, route: str | None = None) -> installer.Options:
        """The settings, for the route shown or for another one (autopilot).

        A dial belongs to the route it is shown for: another route gets the
        tool's own defaults for it, never this route's values - and a setting
        whose row the route does not show is never sent at all.
        """
        shown = self.route
        route = route or shown or dlss.FEEDER
        s = self.settings
        other = bool(route and shown and route != shown)
        saved = self.route
        self.route = route           # visibility is asked about the route being built
        try:
            vis = self.shown_setting
            local = None
            renodx = None
            if s.get("renodx") == "local":
                local = self._renodx_local(route == dlss.RENODX)
            elif s.get("renodx") not in (None, AUTO):
                renodx = s["renodx"]
            feed: dict = {}
            if self.work_applies(route) and not other and s["workres"] != 100 and route == dlss.FEEDER:
                feed["work_resolution"] = s["workres"]
            if vis("preset") and not other and s["preset"]:
                feed["preset"] = s["preset"]
            if vis("hdr") and not other and s["hdr"] != -1:
                feed["hdr"] = s["hdr"]
            nr: dict = {}
            if route == dlss.OPTI and other:
                nr["WorkingScale"] = round(optiscaler.NR_SCALE_DEFAULT / 100, 2)
            elif route == dlss.OPTI:
                nr["WorkingScale"] = round(s["workres"] / 100, 2)
                # a preset another build or card was offered is not this one's
                if s["nr_preset"] and s["nr_preset"] in optiscaler.nr_presets(
                        str(s.get("opti_build") or ""), self._sm()):
                    nr["Preset"] = s["nr_preset"]
                if s["nr_style"]:
                    nr["Style"] = s["nr_style"]
                # auto is written as 1 on these builds: OptiScaler.ini is kept
                # across installs, and a Passes=3 left in it would go on
                # costing three times while the page says auto (gate 2.1.0)
                if vis("nr_passes"):
                    nr["Passes"] = s.get("nr_passes") or 1
            extra = self.profile_extra
            # A profile's own feed and model dials (depth, say) go to the
            # route that reads them, and to the route shown only: the feed
            # config is the feeder's, [DlssNr] OptiScaler's.
            if extra is not None and not other:
                if route == dlss.FEEDER:
                    ef = dict(extra.feed or {})
                    if not self.work_applies(route):
                        ef.pop("work_resolution", None)
                    feed = {**ef, **feed}
                if route == dlss.OPTI:
                    nr = {**(extra.nr or {}), **nr}
            feeder = s.get("feeder", "stable")
            return installer.Options(
                provider=s["provider"],
                renodx=renodx if vis("renodx") else None,
                renodx_local=local if vis("renodx") else None,
                dlssnr=None if s["dlssnr"] == AUTO else s["dlssnr"],
                dlss=None if s["dlss"] == AUTO or not vis("dlss") else s["dlss"],
                dlssd="" if s["dlssd"] == DLSSD_KEEP or not vis("dlssd") else s["dlssd"],
                keep_game_dlss=s["keep_dlss"],
                feed=feed,
                nr=nr,
                feeder_prerelease=route == dlss.FEEDER and feeder == "pre",
                feeder_tag=feeder if route == dlss.FEEDER and feeder not in ("stable", "pre") else "",
                dxvk=bool(s["dxvk"]) and vis("dxvk") and not other,
                fg=bool(s["fg"]) and route == dlss.OPTI and vis("fg") and not other,
                mfg=bool(s["mfg"]) and vis("mfg") and not other,
                vr=bool(s["vr"]) and vis("vr") and not other,
                feed_helper=bool(s.get("feed_helper")) and vis("feed_helper") and not other,
                remix_swap=bool(s["remix_swap"]) and route == dlss.REMIX,
                gpu_pref=bool(s.get("gpu_pref", True)),
                path=route,
                native_dlss=bool(self.support and self.support.native_dlss),
                upscaler=str(getattr(self.support, "upscaler", "") or ""),
                opti_proxy=s["opti_proxy"] if route == dlss.OPTI else "",
                opti_build=s["opti_build"] if route == dlss.OPTI else "",
                own_fg=(s.get("own_fg") or "") if route == dlss.OPTI and vis("own_fg") and not other else "",
                reshade_proxy=s["reshade_proxy"] if vis("reshade_proxy") else "",
                # 3.0: every switch to the route it is shown for, never to
                # another one autopilot builds
                probe=bool(s.get("probe", True)),
                nr_off=bool(s.get("nr_off")) and vis("nr_off") and not other,
                hud_untouched=bool(s.get("hud_untouched")) and vis("hud_untouched") and not other,
                look=self._look_of() if vis("look_tone") and not other else {},
                crash_guard=bool(self._crash_guard) and not other,
                vr_headset=bool(s.get("vr_headset")) and vis("vr_headset") and not other,
                fps_cap=_int_or(s.get("fps_cap"), 0) if vis("fps_cap") and not other else 0,
                fov=_fov_of(s) if vis("fov_scale") and not other else {},
                confirm_builtin_nr=bool(self._builtin_ok),
                highlight_protect=bool(s.get("highlight_protect")) and vis("highlight_protect") and not other,
                highlight_strength=_dial(s.get("hp_strength")) if vis("hp_strength") and not other else -1,
                highlight_threshold=_dial(s.get("hp_threshold")) if vis("hp_threshold") and not other else -1,
                own_files={k[4:]: str(s[k]) for k in OWN_ROWS
                           if isinstance(s.get(k), str) and s[k] and vis(k) and not other},
            )
        finally:
            self.route = saved

    # ================================================================ actions
    def _anticheat_ok(self, verb: str) -> bool:
        g = self.game
        try:
            ac = anticheat.detect(g.install_dir, g.folder)
        except Exception:
            return True
        if not ac.present:
            return True
        return self.shell.ask(i18n.t("ask.anticheat.title", anticheat=ac.summary),
                              f"{ac.found}.\n\n" + i18n.t("ask.anticheat.body"),
                              i18n.t("btn.install_anyway" if verb == "install anyway" else "btn.go_on_anyway"),
                              i18n.t("btn.cancel"), danger=True)

    def _builtin_asked(self) -> bool:
        """A game that ships DLSS 5 itself (dlss.built_in_nr, read on entry):
        turning it on in the game beats a mod, so the person is asked before
        the first write - once per entry, never for a folder we installed
        into (installer.builtin_nr_refusal asks the same of the record)."""
        g = self.game
        found = [str(x) for x in ((getattr(self, "entry", {}) or {}).get("builtin_nr") or [])]
        if not found or self._builtin_ok or g is None or g.installed:
            return True
        if not self.shell.ask(i18n.t("ask.builtin_nr.title"), i18n.t("ask.builtin_nr.body", files=", ".join(found[:2])),
                              i18n.t("btn.install_anyway"), i18n.t("btn.cancel")):
            return False
        self._builtin_ok = True
        return True

    def install(self) -> None:
        g = self.game
        if self.busy or not g or self.support is None or not installer.check_supported(g)[0]:
            return
        if not self._anticheat_ok("install anyway"):
            return
        if not self._builtin_asked():
            return
        self.busy, self.action, self.progress = True, "installing", (0, "starting")
        self.job_game = g
        self.result = None
        opt = self.opts()
        route = self.route
        self.write("")
        self.write(f"=== {g.name}: install ({self.route}) ===", "head")
        self.refresh("game", soft=True)

        def work():
            # every answer carries its game: the page may show another by then
            try:
                rep = installer.install(
                    g, opt,
                    on_step=lambda i, n, name: self.q.put(("step", (i, n, name))),
                    on_prog=lambda p, m: self.q.put(("prog", (p, m))),
                    on_log=lambda t: self.q.put(("log", t)))
                self.q.put(("installed", (g, rep, route)))
            except installer.InstallError as e:
                self.q.put(("fail", (g, str(e))))
            except Exception as e:
                log.exception("installing", e)
                if net.is_disk_full(e):
                    self.q.put(("fail", (g, net.disk_full_message(e, g.install_dir, net.CACHE))))
                else:
                    self.q.put(("fail", (g, traceback.format_exc())))
        threading.Thread(target=work, daemon=True).start()

    def _job_of(self, payload, size: int) -> tuple:
        """(game, *rest) from a job's answer. An answer without its game (the
        shape before 2.0.0, still sent by a few checks) belongs to the job's
        game, or the page's when no job is recorded."""
        if isinstance(payload, tuple) and len(payload) == size and (
                payload[0] is None or hasattr(payload[0], "install_dir")):
            return payload
        return (self.job_game or self.game, payload) + (None,) * (size - 2)

    def _on_step(self, payload) -> None:
        i, n, name = payload
        self.progress = (int(i * 100 / max(1, n)), name)
        self.shell.busy(f"[{i + 1}/{n}] {name}")
        self.refresh("game", soft=True)

    def _on_prog(self, payload) -> None:
        """A download sends one of these per 256 KB chunk - about 650 for the
        largest component - and the queue hands them over all at once. Each
        one redrew the whole page, and the window stopped answering. The
        value is kept; the button is repainted at most every 100 ms, in place."""
        p, m = payload
        self.progress = (p, m)
        if self._prog_job is not None:
            return
        try:
            self._prog_job = self.root.after(100, self._paint_progress)
        except Exception:
            self._prog_job = None

    def _paint_progress(self) -> None:
        self._prog_job = None
        page = getattr(self, "game_page", None)
        try:
            if page is not None and page.paint_progress():
                return
        except Exception:
            pass
        self.refresh("game", soft=True)

    def _idle(self) -> None:
        self.busy = False
        self.action = ""
        self.progress = None
        self.job_game = None
        if self._prog_job is not None:
            try:
                self.root.after_cancel(self._prog_job)
            except Exception:
                pass
            self._prog_job = None
        self.shell.busy("")

    def _on_installed(self, payload) -> None:
        g, rep, route = self._job_of(payload, 3)
        here = g is not None and self.game is g
        self._set_stopped(g, "")
        route = route or self.route
        self._idle()
        self.forget_row(g)
        self.dlss_reread(g)
        self.remember_library()
        self.write("")
        self.write(f"> done{'' if here or g is None else f' ({g.name})'} - {len(rep.written)} files written",
                   "ok")
        self.watch_this_game(g)
        for n in rep.notes:
            self.write(f"    {n}")
        for w in rep.warnings:
            self.write(f"!!  {w}", "warn")
        if rep.skipped:
            self.write(f"    left untouched: {', '.join(rep.skipped)}")
        if g is not None:
            self.verdicts.pop(str(g.install_dir), None)
            prefs.set_("last_verdicts", self.verdicts)
        if here:
            # the diagnosis described the install this one replaced: a report
            # made now must not carry it under the new route (#761's class)
            self.forget_diagnosis()
            # what the folder said before this install is history now: the
            # probe's last launch, the update that took files out, the crash
            if isinstance(getattr(self, "entry", None), dict):
                for k in ("probe", "updated", "crash"):
                    self.entry[k] = None
            self._crash_guard = False
        self.watch_refresh()
        self.check_stale()
        if not here:
            # the page shows another game: its steps, result and route are its own
            self.shell.status(i18n.t("status.game_install_complete", game=g.name if g is not None else 'the game'))
            self.refresh("library", soft=True)
            return
        self._defaults_for = None
        if getattr(g, "kind", "") == "video":
            import re as _re
            self.steps = [("warn" if line.startswith("!") else "step", _re.sub(r"^(\d+\.|!)\s*", "", line))
                          for line in video.CHECKLIST]
            self.steps.append(("warn", "neural rendering re-draws everything in the window, menus and "
                                       "subtitles included - use the player fullscreen"))
        else:
            self.steps = self.route_steps(route)
        self._write_steps(self.steps)
        title = "installed - not recorded" if installer.record_lost(rep) else "installed"
        comps = getattr(rep, "components", None)
        amd_tag = comps.get("dlssnr-amd") if route == dlss.AMD and isinstance(comps, dict) else None
        if title == "installed" and isinstance(amd_tag, str) and amd_tag:
            # the amd route's one component: which DLSSNR-AMD build is in
            title = f"installed - DLSSNR-AMD {amd_tag}"
        self.result = {"kind": "installed", "warnings": list(rep.warnings), "title": title}
        self.shell.status(i18n.t("status.install_complete"))
        self.refresh("game")

    def _write_steps(self, steps) -> None:
        self.write("> now launch the game and:", "head")
        n = 0
        for kind, text in steps:
            if kind == "step":
                n += 1
                self.write(f"   {n}. {text}")
            else:
                self.write(f"   !  {text}", "warn" if kind == "warn" else "")
        self.write("")
        if self.watch_on():
            self.write("> play, then close the game - the answer comes up here by itself.", "head")
        else:
            self.write("> played it? come back and press 'did it work?' - it reads the logs and tells you what "
                       "happened.", "head")

    def _on_fail(self, payload) -> None:
        g, text = self._job_of(payload, 2)
        here = g is None or self.game is g
        if g is not None:
            self._set_stopped(g, _stopped_reason(g))
        self._idle()
        text = str(text)
        self.write(text, "err")
        self.shell.status(i18n.t("status.failed") if here else i18n.t("status.game_failed", game=g.name))
        # A traceback's last line is the error; a refusal is the whole text -
        # its last line alone was "That file was not written..." without the
        # sentence that named the file.
        if "Traceback" in text:
            last = text.strip().splitlines()[-1]
        else:
            last = " ".join(text.split()) or "it stopped"
        if here:
            self.result = {"kind": "failed", "title": "it stopped", "detail": last}
        if "Traceback" in text:
            self.offer_crash_report()
        self.refresh("game")

    def autopilot(self, routes: list | None = None, ask: bool = True, skip=()) -> None:
        """Install and test. `routes` and ask=False continue a pass the person
        already agreed to - the "try <route>" a watched game offers after the
        route it had did not work. `skip`: the routes a failed result already
        had ('let autopilot try the rest')."""
        g = self.game
        if self.busy or not g or self.support is None or not installer.check_supported(g)[0]:
            return
        if not self._anticheat_ok("go on anyway"):
            return
        if not self._builtin_asked():
            return
        opt = self.opts()
        offer = list(self.support.options or [self.route])
        planned = autopilot.plan(self.route or opt.path, offer, self._community, g, klass=self.game_class(),
                                 driver=gpu.driver_version() or "")
        if routes:
            routes = [r for r in routes if r in offer] or planned
        elif skip:
            # the plan is capped, and it starts with the route that failed
            routes = ([r for r in planned if r not in skip]
                      or [r for r in offer if r not in skip and r not in dlss.NEVER_AUTO])
        else:
            routes = planned
        if not routes:
            return
        # a hand-edited settings file can hold anything under a game's key
        kept = self.plans.get(str(g.install_dir)) if isinstance(self.plans, dict) else None
        kept = kept.get("routes") if isinstance(kept, dict) else None
        kept = [r for r in kept if isinstance(r, str)] if isinstance(kept, list) else []
        full_plan = list(dict.fromkeys(kept + planned)) if not ask else list(planned)
        self._pass_plan = (full_plan, [r for r in full_plan if r not in routes])
        if not ask:
            self._autopilot_run(g, opt, routes)
            return
        may, why = autopilot.may_start(g)
        start = f"start {g.exe.name if g.exe else 'the game'}" if may else f"ask you to start the game - {why}"
        if not self.shell.ask(
                "autopilot",
                f"This is experimental. It will:\n\n"
                f"1. install the {routes[0]} route\n"
                f"2. {start}\n"
                f"3. read which DLLs the running game loaded (it reads the process, it writes nothing "
                f"into it)\n"
                f"4. if ours are not in it, wait for you to close the game, install the next route and "
                f"go round again\n\n"
                f"Routes it may try, in order: {', '.join(routes)}. It installs the next one without "
                f"asking again, and stops after those or when you press stop.",
                "go ahead", "cancel"):
            return
        self._autopilot_run(g, opt, routes)

    def _autopilot_run(self, g, opt, routes) -> None:
        self.busy, self.action, self._auto_stop = True, "autopilot", False
        self.job_game = g
        self.result = None
        self.write("")
        self.write(f"=== {g.name}: autopilot ({', '.join(routes)}) ===", "head")
        # why that order, when other people's results put it there
        try:
            for name, why in autopilot.plan_reasons(routes, self._community, g, klass=self.game_class(),
                                                     driver=gpu.driver_version() or ""):
                if why:
                    self.write(f"> {name}: {why}")
        except Exception:
            pass
        per_route = {r: self.opts(r) for r in routes}
        pass_plan = getattr(self, "_pass_plan", None)
        offered = list(getattr(self.support, "options", None) or [])

        def work():
            try:
                hooks = autopilot.Hooks(
                    install=lambda gg, oo: installer.install(gg, oo, on_log=lambda t: self.q.put(("log", t))),
                    options=lambda base, route: per_route.get(route, base),
                    log=lambda t, kind="": self.q.put(("log", (t, kind))),
                    stop=lambda: self._auto_stop)
                self.q.put(("autopilot", (g, autopilot.run(g, opt, routes, hooks), pass_plan, offered)))
            except installer.InstallError as e:
                self.q.put(("autofail", (g, str(e), pass_plan, offered)))
            except Exception:
                log.exception("the autopilot pass")
                self.q.put(("autofail", (g, traceback.format_exc(), pass_plan, offered)))
        threading.Thread(target=work, daemon=True).start()
        self.refresh("game", soft=True)

    def stop_autopilot(self) -> None:
        self._auto_stop = True
        self.write("> stopping when this install finishes", "warn")
        self.action = "stopping"
        self.refresh("game", soft=True)

    def _on_autofail(self, payload) -> None:
        g, text, plan, offered = self._job_of(payload, 4)
        self._on_autopilot((g, autopilot.Outcome(stopped=str(text)), plan, offered))
        self.write(str(text), "err")

    def _on_autopilot(self, payload) -> None:
        g, out, pass_plan, offered = self._job_of(payload, 4)
        # The pass waits for the person to close the game, so another game's
        # page is often open by the time it ends. Its plan, row, verdict and
        # watch are its own game's; the page's route and result only when
        # that game is the one on screen.
        here = g is not None and self.game is g
        self._auto_stop = False
        self._idle()
        self.write("")
        self.write(f"> {'' if here or g is None else g.name + ': '}{autopilot.summary(out)}",
                   "ok" if out.ok else "warn")
        left = out.installed or getattr(out, "left", "")
        options = list(offered if offered is not None else (getattr(self.support, "options", None) or []))
        if left and options and left not in options:
            self.write(f"> the folder's record says a {left} install is in it - 'uninstall' takes that out.",
                       "warn")
            left = ""
        tries = []
        for a in getattr(out, "attempts", []) or []:
            note = getattr(a, "note", "") or ("loaded" if getattr(a, "loaded", False) else "")
            # what the in-game probe saw on that launch (Attempt.drawing)
            seen_ = DRAWING_WORDS.get(str(getattr(a, "drawing", "") or ""), "")
            if seen_:
                note = f"{note} - {seen_}" if note else seen_
            tries.append({"route": getattr(a, "route", ""), "ok": bool(getattr(a, "loaded", False)), "note": note})
        # The pass is remembered: when the game closes and its logs say the
        # route that loaded still did not work, the watcher offers the next.
        plan, before = pass_plan or getattr(self, "_pass_plan", None) or (list(out.tried), [])
        if g is not None:
            self.remember_plan(g, plan, list(before) + list(out.tried))
            # what the card and page said came from the install before this
            # pass (and its offer of a next route): it describes files that
            # are gone now
            self.verdicts.pop(str(g.install_dir), None)
            prefs.set_("last_verdicts", self.verdicts)
            self.dlss_reread(g)
        self.watch_refresh()
        if left and g is not None:
            self.forget_row(g)
            self.watch_this_game(g)
            self.remember_library()
        if here:
            self.result = {"kind": "autopilot", "ok": bool(out.ok), "title": autopilot.summary(out),
                           "tries": tries}
            if left and left in options:
                self.apply_route(left)
            if out.ok and getattr(g, "kind", "") != "video" and left:
                self.steps = self.route_steps(left, running=True)
                self._write_steps(self.steps)
        self.check_stale()
        self.refresh("game")
        self.refresh("library", soft=True)

    def uninstall(self) -> None:
        g = self.game
        if self.busy or not g:
            return
        if not self.shell.ask(i18n.t("ask.uninstall.title"), i18n.t("ask.uninstall.body", game=g.name),
                              i18n.t("btn.uninstall"), i18n.t("btn.keep"), danger=True):
            return
        self.busy, self.action = True, "uninstalling"
        self.job_game = g
        self.write("")
        self.write("=== uninstalling ===", "head")

        def work():
            try:
                self.q.put(("removed", (g, installer.uninstall(g, on_log=lambda t: self.q.put(("log", t))))))
            except (sources.RateLimited, sources.Unavailable) as e:
                self.q.put(("fail", (g, str(e))))
            except Exception:
                log.exception("uninstalling")
                self.q.put(("fail", (g, traceback.format_exc())))
        threading.Thread(target=work, daemon=True).start()
        self.refresh("game", soft=True)

    def _on_removed(self, payload) -> None:
        g, items = self._job_of(payload, 2)
        here = g is not None and self.game is g
        self._set_stopped(g, "")
        self._idle()
        self.forget_row(g)
        self.dlss_reread(g)
        self.remember_library()
        if g is not None:
            self.verdicts.pop(str(g.install_dir), None)
            prefs.set_("last_verdicts", self.verdicts)
            self.plans.pop(str(g.install_dir), None)
            prefs.set_("autopilot_plans", self.plans)
        self.write(f"> uninstalled{'' if here or g is None else f' {g.name}'} ({len(items)} items)", "ok")
        self.watch_refresh()
        if here:
            # The last diagnosis described files that are gone now: a report
            # made after this must not carry it (#761 printed "Working."
            # over an empty folder). result is set again on the next line.
            self._forget_last_session()
            self._defaults_for = None
            self.result = {"kind": "removed", "title": "uninstalled - the game's own files are back"}
            self.steps = []
        # The one thing an uninstall can leave behind, said where it is seen:
        # the log drawer is closed after an uninstall (gate 2.0.9).
        try:
            from .. import vulkan
            left = vulkan.machine_leftover() \
                if prefs.vulkan_games_or_none() == [] else []
        except Exception:
            left = []
        # The sentence itself is in the uninstall's own log lines; here it
        # only has to be seen - as a warning on the card (amber, not the
        # green of a clean uninstall), or in the status line when another
        # game is on the page.
        if left:
            text = installer.machine_leftover_text(left)
            if here:
                self.result = {"kind": "removed",
                               "title": "uninstalled - the game's own files are back",
                               "warnings": [text]}
            else:
                # One line, so the instruction is not what gets cut off.
                try:
                    self.shell.status("ReShade's Vulkan layer is still "
                                      "registered for all users - start this "
                                      "tool once as administrator to remove it")
                except Exception:
                    pass
        self.check_stale()
        self.refresh("game")
        self.refresh("library", soft=True)

    def start_game(self) -> None:
        g = self.game
        if g is None or self.busy:
            return
        if not g.installed:
            self.write("> nothing of ours is installed in this folder yet - the game starts as it always does",
                       "warn")
        self.launching = True
        self.watch_this_game(g)

        def work():
            try:
                ok, said = autopilot.start(g)
            except Exception as ex:
                log.exception("starting the game")
                ok, said = False, f"it could not be started from here ({ex})"
            self.q.put(("launched", (g, ok, said)))
        threading.Thread(target=work, daemon=True).start()
        self.refresh("game", soft=True)

    def _on_launched(self, payload) -> None:
        g, ok, said = payload
        name = g.exe.name if g.exe else g.name

        def again():
            self.launching = False
            self.refresh("game", soft=True)
        self.root.after(10000 if ok else 0, again)
        if ok:
            self.write(f"> started {name}", "ok")
            if said:
                self.write(f"   {said}")
            if g.installed:
                self.write("   play, then close the game - the answer comes up here by itself"
                           if self.watch_on() else
                           "   the tool is watching for it - play, close the game, then press 'did it work?'")
            self.shell.status(i18n.t("status.started", game=name))
        else:
            self.write(f"> {said or 'it did not start from here'}", "warn")
            self.shell.status(said or i18n.t("status.did_not_start"))

    # ---------------------------------------------------------------- checks
    def preview(self) -> None:
        g = self.game
        if not g or self.busy:
            return
        opt = self.opts()
        self.busy, self.action = True, "preview"
        self.write("")
        self.write("=== what will happen ===", "head")
        self.shell.toggle_log(True)

        def work():
            try:
                self.q.put(("preview", installer.preview(g, opt)))
            except Exception as e:
                log.exception("preview")
                self.q.put(("preview", e))
        threading.Thread(target=work, daemon=True).start()

    def _on_preview(self, pv) -> None:
        self._idle()
        if isinstance(pv, Exception):
            self.write(f"!! preview failed: {pv}", "err")
            return
        for line in installer.preview_lines(pv):
            tag = "err" if line.startswith("cannot") else "warn" if line.startswith(("warning", "outside")) else ""
            self.write(f"   {line}", tag)
        self.write("   nothing is downloaded or written by this preview")

    def check_versions(self) -> None:
        g = self.game
        if self.busy or not g:
            return
        if not g.installed:
            self.write("> nothing is installed in this folder yet", "warn")
            return
        self.busy, self.action = True, "checking"
        self.write("")
        self.write("=== component versions ===", "head")
        self.shell.toggle_log(True)

        def work():
            try:
                self.q.put(("components", components.check(g.install_dir)))
            except Exception:
                log.exception("checking component versions")
                self.q.put(("components", []))
        threading.Thread(target=work, daemon=True).start()

    def _on_components(self, items) -> None:
        self._idle()
        if not items:
            self.write("  could not read any recorded versions - install again to record them", "warn")
            return
        for it in items:
            if getattr(it, "note", ""):
                self.write(f"[!!]   {it.name}: {it.installed} - {it.note}", "warn")
            elif it.outdated:
                self.write(f"[!!]   {it.name}: {it.installed} -> {it.latest}", "warn")
            elif it.installed != it.latest:
                self.write(f"[--]   {it.name}: {it.installed} (current is {it.latest}, a different build)")
            else:
                self.write(f"[ok]   {it.name}: {it.installed}", "ok")
        stale = [i for i in items if i.outdated]
        self.write(f"> {components.summary(items)}", "warn" if stale else "ok")
        if stale:
            self.write("  press update - your settings and backups are kept")

    def compare(self) -> None:
        g = self.game
        if not g:
            return
        try:
            from .. import compareui
            compareui.show(self.root, g.install_dir, g.name)
        except Exception as e:
            log.exception("compare window")
            self.shell.error("before / after", f"could not open the comparison:\n{e}")

    def clip_offer(self) -> bool:
        """'record before/after': a clip of the running game, effect on, off,
        on - only while the watcher sees this installed game running, the one
        time the switch has a picture to act on."""
        g = self.game
        if g is None or self.clipping or not getattr(g, "installed", False):
            return False
        try:
            return bool(self.is_running(g))
        except Exception:
            return False

    def record_clip(self) -> None:
        g = self.game
        if not self.clip_offer():
            return
        self.clipping = True
        target = g.exe or g.install_dir
        self.write(f"> recording {clip.DEFAULT_SECONDS:g} s of {g.name}: the effect goes on, off, on - keep "
                   f"the game in front", "head")

        def work():
            try:
                out = clip.record(target, on_log=lambda t: self.q.put(("log", (f"  {t}", ""))))
                self.q.put(("clipped", (g, str(out), "")))
            except Exception as e:
                self.q.put(("clipped", (g, "", str(e) or type(e).__name__)))
        threading.Thread(target=work, daemon=True).start()
        self.refresh("game", soft=True)

    def _on_clipped(self, payload) -> None:
        g, out, err = payload
        self.clipping = False
        name = getattr(g, "name", "the game")
        if out:
            self.write(f"> {name}: clip saved - {out}", "ok")
            self.shell.status(f"clip saved: {Path(out).name}")
        else:
            self.write(f"[fail] {name}: no clip - {err}", "err")
        self.refresh("game", soft=True)

    def open_folder(self) -> None:
        if self.game:
            webbrowser.open(str(self.game.install_dir))

    def pick_renodx(self) -> None:
        from tkinter import filedialog
        p = filedialog.askopenfilename(title="select the renodx add-on you downloaded", parent=self.root,
                                       filetypes=[("reshade add-on", "*.addon64 *.addon"), ("all files", "*.*")])
        if not p:
            return
        prefs.remember_renodx(Path(p))
        # the list reads the file found on entry; the one just chosen replaces
        # it for its own family (is_renodx_sf reads one file, not a folder)
        try:
            sf = prefs.is_renodx_sf(Path(p))
            if isinstance(getattr(self, "entry", None), dict):
                self.entry.setdefault("renodx_local", {})[bool(sf)] = Path(p)
        except Exception:
            pass
        self.settings["renodx"] = "local"
        self.write(f"> dlss5 add-on: your own file {Path(p).name}", "ok")
        self.refresh("game", soft=True)

    def _set_stopped(self, g, why: str) -> None:
        """The page's "the last install was taken back out" line, kept to
        what the folder holds now (gate 2.0.7: it outlived an install)."""
        if g is not None and self.game is g and isinstance(getattr(self, "entry", None), dict):
            self.entry["stopped"] = why

    def pick_own_fg(self) -> None:
        """'add your own...' beside 'frame generation files' (#370): the
        files the person downloaded, identified, copied into the tool's own
        folder, and chosen for the next install."""
        from tkinter import filedialog
        ps = filedialog.askopenfilenames(
            title="select the frame generation files you downloaded (version.dll, and dlssg_sm86.ini "
                  "for dlssg_for_sm86)", parent=self.root,
            filetypes=[("dll and ini", "*.dll *.ini"), ("all files", "*.*")])
        if not ps:
            return
        try:
            key, files = ownfg.identify([Path(p) for p in ps])
            ownfg.store(key, files)
        except ownfg.OwnFgError as e:
            self.write(f"[fail] frame generation files: {e}", "err")
            self.shell.error("frame generation files", str(e))
            return
        except OSError as e:
            self.write(f"[fail] frame generation files: could not copy them ({e})", "err")
            self.shell.error("frame generation files", f"could not copy them ({e})")
            return
        if isinstance(getattr(self, "entry", None), dict):
            have = list(self.entry.get("own_fg") or [])
            if key not in have:
                have.append(key)
            self.entry["own_fg"] = have
        self.settings["own_fg"] = key
        self.write(f"> frame generation files: {ownfg.label(key)} - "
                   f"{', '.join(ownfg.dests(key))} go in with the next install", "ok")
        self.write(f"  {ownfg.UNTRIED}", "warn")
        sm = self._sm()
        if key.startswith("sm86") and sm and sm >= 89:
            self.write("  this card runs DLSS frame generation itself - dlssg_for_sm86 is for RTX 30", "warn")
        self.refresh("game", soft=True)

    def forget_own_fg(self) -> None:
        """'forget frame generation files': the tool's copy of the chosen
        set is deleted, for every game, and the choice goes back to none. A
        game that has them installed keeps them until its next install or
        uninstall, which take them out (ownfg.forgotten keeps a record that
        names the set from choosing it again)."""
        key = self.settings.get("own_fg") or ""
        if self.busy or key not in ownfg.RECIPES:
            return
        if not self.shell.ask(i18n.t("ask.forget_fg.title"),
                              f"Delete the tool's copy of {ownfg.label(key)}? Every game that has "
                              f"them installed loses them on its next install or uninstall.",
                              ok=i18n.t("btn.forget"), cancel=i18n.t("btn.cancel"), danger=True):
            return
        ownfg.forget(key)
        if isinstance(getattr(self, "entry", None), dict):
            self.entry["own_fg"] = [k for k in (self.entry.get("own_fg") or []) if k != key]
        self.settings["own_fg"] = ""
        g = self.game
        on_record = False
        try:
            on_record = g is not None and ownfg.recorded(
                installer._previous_manifest(Path(g.install_dir)))[0] == key
        except Exception:
            pass
        self.write(f"> frame generation files: {ownfg.label(key)} forgotten - the tool's copy is "
                   f"deleted, for every game", "ok")
        if on_record:
            self.write("  they are still in this game's folder: 'update' or "
                       "'uninstall' takes them out")
        self.refresh("game", soft=True)

    # ---------------------------------------------------------------- profiles
    def profile_names(self) -> list[str]:
        try:
            names = profiles.list_profiles()
        except Exception:
            return ["(none)"]
        if not self.work_applies():
            # Quality/Balanced/Performance are work-area steps only; on this
            # route and API nothing reads the work area.
            names = [n for n in names if not profiles.is_builtin(n)]
        return ["(none)"] + names

    def load_profile(self, name: str) -> None:
        self.profile, self.profile_extra = name, None
        if name == "(none)":
            self.refresh("game", soft=True)
            return
        try:
            opt = profiles.load(name)
        except Exception as e:
            self.shell.error("profile", str(e))
            return
        self.profile_extra = opt
        # A built-in preset is three work-area steps for any route; it carries
        # no route of its own (Options' default would have moved every game
        # it was picked on to the feeder).
        builtin = profiles.is_builtin(name)
        if builtin and not self.work_applies():
            self.profile, self.profile_extra = "(none)", None
            self.write(f"!! profile '{name}' only sets the work area, which {self.route} does not read "
                       f"on this game", "warn")
            self.refresh("game", soft=True)
            return
        if builtin:
            pass
        elif self.support and opt.path in self.support.options:
            self.apply_route(opt.path)
        elif opt.path != self.route:
            self.write(f"!! profile wants the {opt.path} route, which this game does not offer - keeping "
                       f"{self.route}", "warn")
        self._settings_from(opt, dials_only=builtin)
        self.write(f"> profile '{name}': " + ", ".join(profiles.describe(opt)), "ok")
        self.refresh("game", soft=True)

    def _settings_from(self, opt, man: dict | None = None, dials_only: bool = False) -> None:
        """Options - a profile, or the record of the install in this folder -
        into the page's settings, for the rows the route shows.

        What each value may be is checked against the dropdown it lands in:
        a record or a profile is a file another version (or a person) wrote.
        Called after the route is set, so visibility is the route's."""
        s, vis = self.settings, self.shown_setting
        feed = opt.feed if isinstance(getattr(opt, "feed", None), dict) else {}
        nr = opt.nr if isinstance(getattr(opt, "nr", None), dict) else {}

        def number(v, default=None):
            try:
                return int(round(float(v)))
            except (TypeError, ValueError, OverflowError):
                return default

        if self.route == dlss.OPTI and nr.get("WorkingScale") is not None:
            try:
                ws = int(round(float(nr["WorkingScale"]) * 100))
            except (TypeError, ValueError, OverflowError):
                ws = None
            if ws is not None and optiscaler.NR_SCALE_MIN <= ws <= optiscaler.NR_SCALE_MAX:
                s["workres"] = ws
        elif self.route == dlss.FEEDER and vis("workres") and feed.get("work_resolution") is not None:
            wr = number(feed["work_resolution"])
            if wr is not None and 50 <= wr <= 100:
                s["workres"] = wr
        if vis("preset") and number(feed.get("preset", 0), 0) in feedcfg.PRESETS:
            s["preset"] = number(feed.get("preset", 0), 0)
        if vis("nr_preset") and number(nr.get("Preset", 0), 0) in optiscaler.NR_PRESETS:
            s["nr_preset"] = number(nr.get("Preset", 0), 0)
        if dials_only:
            self._refresh_notes()
            return
        if vis("hdr") and number(feed.get("hdr", -1), -1) in feedcfg.HDR:
            s["hdr"] = number(feed.get("hdr", -1), -1)
        if vis("nr_style") and number(nr.get("Style", 0), 0) in optiscaler.NR_STYLES:
            s["nr_style"] = number(nr.get("Style", 0), 0)
        if number(nr.get("Passes", 0), 0) in optiscaler.NR_PASSES:
            s["nr_passes"] = number(nr.get("Passes", 0), 0)
        if vis("provider") and opt.provider in reshade_ini.PROVIDERS:
            s["provider"] = opt.provider
        # dxvk before the proxy and keep_dlss before dlss: each decides
        # whether the other's row is shown
        if vis("dxvk"):
            s["dxvk"] = bool(opt.dxvk) or bool((man or {}).get("dxvk")) or bool(
                (getattr(self, "entry", {}) or {}).get("dxvk"))
        if vis("keep_dlss"):
            s["keep_dlss"] = bool(opt.keep_game_dlss)
        for key, value in (("fg", opt.fg), ("mfg", opt.mfg), ("vr", opt.vr), ("remix_swap", opt.remix_swap),
                           ("gpu_pref", opt.gpu_pref), ("feed_helper", getattr(opt, "feed_helper", False))):
            if vis(key):
                s[key] = bool(value)
        # 3.0 switches, in the order each decides the next one's row
        if vis("probe"):
            s["probe"] = bool(getattr(opt, "probe", True))
        for key in ("nr_off", "vr_headset", "highlight_protect"):
            if vis(key):
                s[key] = bool(getattr(opt, key, False))
        if vis("fps_cap"):
            cap = _int_or(getattr(opt, "fps_cap", 0), 0)
            s["fps_cap"] = cap if cap in FPS_CAPS else 0
        for key, field_ in (("hp_strength", "highlight_strength"), ("hp_threshold", "highlight_threshold")):
            if vis(key):
                v = _dial(getattr(opt, field_, -1))
                lo, hi, _mid = LOOK_DIALS[key]
                s[key] = v if lo <= v <= hi else -1
        fov = getattr(opt, "fov", None)
        if vis("fov_scale") and isinstance(fov, dict):
            s.update(_fov_settings(fov))
        look = getattr(opt, "look", None)
        if vis("look_tone") and isinstance(look, dict):
            for key, name in (("look_tone", "LocalToneStrength"), ("look_skin", "SkinStructureStrength")):
                s[key] = _dial(look.get(name))
            m = look.get("AutoMask")
            s["look_mask"] = m if isinstance(m, int) and not isinstance(m, bool) and m in (0, 1) else -1
        if vis("feeder"):
            tag = str(opt.feeder_tag or "")
            s["feeder"] = tag if tag and tag not in ("stable", "pre") else ("pre" if opt.feeder_prerelease
                                                                            else "stable")
        if vis("opti_build") and opt.opti_build in optiscaler.BUILDS:
            s["opti_build"] = opt.opti_build
        # after the build: only the pre-SR builds read it
        if vis("hud_untouched"):
            s["hud_untouched"] = bool(getattr(opt, "hud_untouched", False))
        if vis("own_fg"):
            s["own_fg"] = (opt.own_fg if opt.own_fg in ownfg.RECIPES
                           and not ownfg.forgotten(opt.own_fg) else "")
        own = getattr(opt, "own_files", None)
        own = own if isinstance(own, dict) else {}
        for key in OWN_ROWS:
            if vis(key):
                v = own.get(key[4:])
                s[key] = v if isinstance(v, str) else ""
        if vis("opti_proxy"):
            s["opti_proxy"] = opt.opti_proxy if opt.opti_proxy in optiscaler.PROXY_NAMES else ""
        proxy = str(opt.reshade_proxy or "")
        g = self.game
        if man is not None and g is not None and proxy == installer._proxy_name(g.api, ""):
            # the record keeps the name ReShade went in under; the name auto
            # picks anyway stays auto, and is not drawn as a change
            proxy = ""
        if vis("reshade_proxy"):
            s["reshade_proxy"] = proxy if proxy in installer.RESHADE_PROXIES else ""
        if vis("dlssd"):
            s["dlssd"] = str(opt.dlssd) if getattr(opt, "dlssd", "") else DLSSD_KEEP
        # Builds by label: None is auto. The install record keeps what went
        # in, not whether it was asked for, so an update stays on auto and
        # fetches the newest - which is what update means.
        for key in ("renodx", "dlssnr", "dlss"):
            v = getattr(opt, key, None)
            if vis(key):
                s[key] = str(v) if isinstance(v, str) and v else AUTO
        self._refresh_notes()

    def save_profile(self) -> None:
        name = self.shell.ask_text(i18n.t("ask.save_profile.title"), i18n.t("ask.save_profile.body"))
        if not name:
            return
        try:
            p = profiles.save(name.strip(), self.opts())
        except Exception as e:
            self.shell.error("profile", str(e))
            return
        self.profile = name.strip()
        self.write(f"> profile saved: {p.name} - pick it from 'profile' on any game", "ok")
        self.refresh("game", soft=True)

    def delete_profile(self) -> None:
        name = self.profile
        if name == "(none)" or profiles.is_builtin(name):
            self.shell.info("profile", "pick one of your own profiles to delete")
            return
        if self.shell.ask(i18n.t("ask.delete_profile.title"), i18n.t("ask.delete_profile.body", name=name),
                          i18n.t("btn.delete"), i18n.t("btn.keep"), danger=True):
            profiles.delete(name)
            self.profile, self.profile_extra = "(none)", None
            self.refresh("game", soft=True)

    # ---------------------------------------------------------------- notes before the install
    def game_class(self) -> str:
        """The class of game the shared tables count this one under, or ""
        before the page has read the game (community.game_class)."""
        g, sup = self.game, self.support
        if g is None or sup is None:
            return ""
        return community.game_class(g.api, getattr(sup, "native_dlss", False), getattr(sup, "upscaler", ""))

    def community_note(self) -> None:
        g = self.game
        if g is None:
            return
        route, applies = self.route, self.work_applies()
        klass = self.game_class()
        offer = list(getattr(self.support, "options", None) or [])
        want_slugs = getattr(self, "_slugs", None) is None
        if want_slugs:
            self._slugs = {}

        def work():
            if want_slugs:
                try:
                    self.q.put(("slugs", _site_slugs()))
                except Exception:
                    pass
            try:
                data = community.fetch()
                entry = community.for_game(data, g)
                drv = gpu.driver_version() or ""
                lines = community.advice(entry, route, drv)
                if not lines:
                    # Nobody (or too few) reported this game: what games
                    # like it did, as counts. Only where advice() had
                    # nothing, so a game's own results are never talked
                    # over by its class.
                    lines = [x for x in (community.class_line(data, klass, route, offer),) if x]
                said = community.driver_note(data, drv, route)
                if said:
                    lines.append(said)
                rows = _route_rows(entry)
            except Exception:
                return
            try:
                said = community.measured_note(entry, route) if applies else ""
                if said:
                    lines.append(said)
            except Exception:
                pass
            # a game where every shared result failed: the route on the page
            # is one nobody has reported here yet
            try:
                said = community.untried_note(data, g, route)
                if said:
                    lines.append(said)
            except Exception:
                pass
            # "apply what worked (n of m)": the settings enough working
            # results on this route agree on, as the page's own names
            worked = None
            try:
                got, n, of = community.worked_settings(data, g, route)
                if got:
                    worked = (route, community.page_settings(got, route), n, of)
            except Exception:
                worked = None
            # every route reported here failed: the offered ones nobody has
            # a result for, best-ranked first (the notes promise the list)
            untried: list = []
            try:
                names = community.untried_routes(data, g, offer, klass, drv)
                if isinstance(names, list) and names and community.untried_note(data, g, names[0]):
                    untried = [str(x) for x in names if isinstance(x, str)]
            except Exception:
                untried = []
            self.q.put(("community", (g.install_dir, data, lines, rows, worked, untried)))
        threading.Thread(target=work, daemon=True).start()

    def _on_community(self, payload) -> None:
        where, data, lines, rows = payload[:4]
        if data is not None:
            self._community = data
        if self.game is None or self.game.install_dir != where:
            return
        if len(payload) > 4 and payload[4] is not None:
            self._worked[payload[4][0]] = payload[4][1:]
        if len(payload) > 5:
            self._untried = (str(where), list(payload[5] or []))
        if rows is not None:
            self.others, self.others_for = rows, str(where)
        if lines:
            self.write("")
            self.write("=== what other people found ===", "head")
            for ln in lines:
                self.write(f"> {ln}")
        self.refresh("game", soft=True)

    def hdr_note(self, tag: str = "") -> None:
        if self.route not in ("", dlss.FEEDER):
            return
        try:
            if gpu.hdr_on() is not True:
                return
            if tag and sources.feeder_key(tag) >= sources.feeder_key(sources.FEEDER_HDR_MIN):
                return
        except Exception:
            return
        if tag:
            self.write(f"!! this display is in HDR, and feeder {tag} is older than {sources.FEEDER_HDR_MIN} - "
                       f"its highlights come out blown or flat. Set 'feeder build' back to the newest "
                       f"release, or turn HDR off in Windows while you play.", "warn")
        else:
            self.write(f"> this display is in HDR: feeder {sources.FEEDER_HDR_MIN} or newer handles it, and "
                       f"the newest release will normally be that.")

    # ================================================================ diagnosis
    def diagnose(self) -> None:
        g = self.game
        if self.busy or not g:
            return
        self.busy, self.action = True, "diagnosing"
        self.job_game = g
        route, fallback, applies = self.route or "", self.settings.get("workres", 100), self.work_applies()

        def work():
            try:
                rep = diagnose.analyse(g.install_dir, installer.last_failure(g.install_dir))
                m = self._measure_session(g.install_dir, route, fallback) if applies and rep.ran else None
                self.q.put(("diagnosed", (g.install_dir, rep, m)))
            except Exception:
                log.exception("reading the logs back")
                self.q.put(("diagfail", traceback.format_exc()))
        threading.Thread(target=work, daemon=True).start()
        self.refresh("game", soft=True)

    @staticmethod
    def _measure_session(where, route: str, fallback: int):
        try:
            d = Path(where)
            feed_txt = diagnose._last_feed_session(diagnose._tail(d / diagnose.FEED_LOG, diagnose.TAIL_FEED))
            opti_p = diagnose._opti_log(d)
            opti_txt = diagnose._last_run(diagnose._tail(opti_p, diagnose.TAIL_OPTI)) if opti_p else ""
            exact = autotune.ran_at_exact(d, route)
            log_path = opti_p if route == "optiscaler" else d / diagnose.FEED_LOG
            if exact is not None and log_path is not None and autotune.written_after(d, route, log_path):
                exact = None
            m = autotune.measure(feed_txt, opti_txt, route, fallback if exact is None else exact)
            if m is not None and exact is None:
                m.from_config = False
            return m
        except Exception:
            return None

    def _on_diagfail(self, text) -> None:
        self._idle()
        self.write(str(text), "err")
        self.refresh("game", soft=True)

    def _on_diagnosed(self, payload) -> None:
        where, rep, measured = payload
        self._idle()
        g = self.game
        if g is None or Path(g.install_dir) != Path(where):
            return
        self._last_diag = rep
        self.write("")
        self.write(f"=== diagnosis{f' :: log {rep.log_time}' if rep.log_time else ''} ===", "head")
        self.write(f"> {rep.verdict}", "ok" if rep.verdict.startswith("Working") else ("warn" if rep.ran else "err"))
        for f_ in rep.findings:
            mark = {"ok": "[ok]  ", "warn": "[!!]  ", "bad": "[fail]", "info": "[--]  "}[f_.level]
            tag = {"ok": "ok", "warn": "warn", "bad": "err", "info": ""}[f_.level]
            self.write(f"{mark} {f_.title}", tag)
            if f_.detail:
                self.write(f"        {f_.detail}")
        self.seen_exe = self._seen_other_exe_for(g)
        working = rep.verdict.startswith("Working")
        self.result = {"kind": "diagnosis", "ok": working, "ran": bool(rep.ran), "title": rep.verdict,
                       "at": _time.time(),
                       "findings": [(f.level, f.title) for f in rep.findings if f.level in ("bad", "warn")][:3]}
        self._card_measured = measured
        self._record_verdict(rep, measured)
        if not working:
            self.what_next(rep)
            self.write("")
            self.write("> stuck? 'report a bug' is under help - the diagnosis above and the log tail go into the "
                       "report, you post it.", "head")
        self._autotune(rep, measured)
        self._windows_crash(rep)
        if working and self._last_crash is None:
            self._remember_working("did_it_work")
        self.reread_session()
        self.refresh("game")

    def _remember_working(self, source: str) -> None:
        """A session marked as working: the installer writes down the
        component versions it had, which 'roll back' can later put back."""
        g = self.game
        if g is None:
            return
        try:
            installer.remember_working(g.install_dir, source)
        except Exception as e:
            log.exception("remember_working", e)

    def _record_verdict(self, rep, measured) -> None:
        """What the card says afterwards: only the tool's own reading of a session."""
        g = self.game
        if g is None or not g.installed:
            return
        fps = getattr(measured, "fps", None) if measured is not None else None
        self.verdicts[str(g.install_dir)] = {
            "ok": rep.verdict.startswith("Working") and self._last_crash is None,
            "said": first_sentence(rep.verdict, 90),
            "fps": int(round(fps)) if isinstance(fps, (int, float)) and fps else None,
        }
        prefs.set_("last_verdicts", self.verdicts)

    def what_next(self, rep) -> None:
        g = self.game
        if g is None:
            return
        tried = str(getattr(rep, "route", "") or self.route or "")
        offer = list(getattr(self.support, "options", None) or [])
        klass = self.game_class()

        def work():
            try:
                data = community.fetch()
                lines = [x for x in (community.next_route(data, g, tried, offer, klass),
                                     community.driver_note(data, gpu.driver_version() or "", tried)) if x]
            except Exception:
                return
            if lines:
                self.q.put(("community", (g.install_dir, data, lines, None)))
        threading.Thread(target=work, daemon=True).start()

    def _windows_crash(self, rep) -> None:
        g = self.game
        if g is None:
            return
        self._last_crash = None
        exe = getattr(getattr(g, "exe", None), "name", "") or ""
        if not exe:
            return
        where = g.install_dir
        try:
            since = diagnose._installed_at(where) or 0.0
            man = diagnose._manifest(where) or {}
            proxy = str(man.get("proxy") or "")
            written = tuple(str(f) for f in (man.get("files") or []) if isinstance(f, str))
        except Exception:
            since, proxy, written = 0.0, "", ()

        def work():
            try:
                c = wincrash.last_crash(exe, since=since)
                said = wincrash.describe(c, proxy, written)
            except Exception:
                return
            if said:
                self.q.put(("wincrash", (where, c, said)))
        threading.Thread(target=work, daemon=True).start()

    def _on_wincrash(self, payload) -> None:
        where, crash, said = payload
        g = self.game
        if g is None or g.install_dir != where:
            return
        self._last_crash = crash if crash_counts(crash, g.install_dir) else None
        self.write("")
        self.write("=== what Windows recorded ===", "head")
        if crash_is_this_session(crash, g.install_dir) and self._last_crash is None:
            # #289: played, closed on purpose, and a fault as the process went
            self.write(f"[--]   {note_closing_fault(self._last_diag, crash)}")
            self.write(CLOSING_FAULT_NOTE)
        else:
            self.write(f"[fail] {said[0]}", "err")
            self.write(f"        {said[1]}")
        self.crash_overrides(crash)
        if self._last_diag is not None:
            self._record_verdict(self._last_diag, self._measured)
        self.refresh("game", soft=True)

    def crash_overrides(self, crash) -> None:
        """A recorded fault outranks a log that stopped in a good place (#98, #171)."""
        d = self._last_diag
        g = self.game
        if d is None or g is None:
            return
        working = str(getattr(d, "verdict", "")).startswith("Working")
        never_ran = bool(getattr(d, "never_ran", False))
        pending = waiting_verdict(d)
        if not working and not never_ran and not pending:
            return
        if not crash_counts(crash, g.install_dir):
            return
        mod = str(getattr(crash, "module", "") or "")
        if pending and not never_ran:
            # #748: "play once and check again" over a game that crashed 2 s
            # after ReShade's last line - there was nothing left to play.
            d.verdict = crashed_waiting(mod)
            # "play once and check again" goes with the verdict that said it
            d.findings = [f for f in d.findings if "play once and check again" not in f"{f.title} {f.detail}"]
            d.add(diagnose.BAD, f"Windows recorded {getattr(crash, 'exe', 'the game')} faulting"
                  + (f" in {mod}." if mod else "."),
                  "ReShade had loaded, and the game crashed before the add-on wrote a line of its own.")
            self._reprint_verdict(d)
            return
        if never_ran:
            if not fault_in_this_folder(crash, g.install_dir):
                return
            d.verdict = ("It started, and nothing here recorded the session - Windows recorded the fault"
                         + (f" in {mod}." if mod else "."))
            d.never_ran = False
            d.findings = diagnose.drop_never_ran(
                [f for f in d.findings if not f.title.startswith("If you DID start it")
                 and not f.title.startswith("The likeliest reason:")])
            d.add(diagnose.BAD, f"Windows recorded {getattr(crash, 'exe', 'the game')} faulting"
                  + (f" in {mod}." if mod else "."),
                  "So it was started. Nothing here wrote a line that describes this session - a fault on "
                  "record, and no session of our own in the logs.")
            self._reprint_verdict(d)
            route = str(getattr(d, "route", ""))
            drop = "'loads as'" if route == "optiscaler" else "" if route == "remix" else "'reshade loads as'"
            after = (f"and if it faults the same way, try another name in the {drop} setting." if drop else
                     "and if it faults the same way, say so in an issue with this report - a game that dies "
                     "before anything loads is worth a look.")
            self.write("> so it WAS started: nothing here recorded the session, and Windows recorded the game "
                       "faulting - which is what a game that dies before the add-ons load looks like. "
                       f"Uninstall, check the game starts on its own, then install again - {after}", "warn")
            return
        d.verdict = "It ran, and then the game crashed - Windows recorded the fault" + (f" in {mod}." if mod else ".")
        self._reprint_verdict(d)
        self.write("")
        self.write("> the neural pass did run, so the install is right - but Windows recorded this game faulting "
                   "afterwards, and a session that ends in a crash is not a working one.", "warn")
        if str(getattr(d, "route", "")) == "optiscaler":
            self.write("> the test that splits it in two: open OptiScaler.ini beside the game, set Enabled=false "
                       "under [DlssNr], and start it again. Survives = the neural pass is what crashes it "
                       "(Dragon's Dogma 2, #98) - set it back to true and try another 'optiscaler build', or "
                       "switch the route to feeder. Still crashes = the fault is OptiScaler's or the game's "
                       "own, and neural rendering was never the reason.", "warn")
        else:
            self.write("> the test that splits it in two: uninstall (the game's own files go back) and play the "
                       "same spot again. Still crashes = the game or another mod, and this was never it. "
                       "Survives = it is what we installed - say so in an issue with this report, and the "
                       "module Windows named above says whose it is.", "warn")

    def _reprint_verdict(self, rep) -> None:
        self.write("")
        self.write(f"> {rep.verdict}", "ok" if str(rep.verdict).startswith("Working") else "err")
        for f_ in getattr(rep, "findings", [])[-1:]:
            if f_.level == diagnose.BAD and "faulting" in f_.title:
                self.write(f"[fail] {f_.title}", "err")
                if f_.detail:
                    self.write(f"        {f_.detail}")
        if self.result and self.result.get("kind") == "diagnosis":
            self.result.update(ok=str(rep.verdict).startswith("Working"), title=rep.verdict,
                               findings=[(f.level, f.title) for f in rep.findings
                                         if f.level in ("bad", "warn")][:3])

    # ---------------------------------------------------------------- tuning and sharing
    def target(self) -> int:
        # a hand-edited settings file can hold anything: 1e999 overflows int()
        try:
            v = int(float(str(self.target_fps or 0).strip() or 0))
        except (TypeError, ValueError, OverflowError):
            return 0
        return v if 20 <= v <= 480 else 0

    def _autotune(self, rep, measured) -> None:
        self._tune = self._measured = self._measured_rows = None
        g, target = self.game, self.target()
        if g is None or not rep.ran or measured is None:
            return
        try:
            m = measured
            if getattr(m, "from_config", True):
                autotune.remember(g.install_dir, m)
            self._measured = m
            rows = autotune.history(g.install_dir)
            self._measured_rows = rows
            cost = autotune.cost_lines(rows, m)
            if cost:
                self.write("")
                self.write("=== what the work area costs here ===", "head")
                for ln in cost:
                    self.write(f"> {ln}")
            if not target:
                if cost:
                    self.write('> set "aim for" in settings and the next session turns this into a setting, '
                               'not just a number to read.', "head")
                return
            # one session of the person's own: the shared results for this
            # game on this route are the second point
            sug = autotune.suggest(rows, target, m.resolution, self.route or "", m,
                                   community.for_game(community.cached(), g))
            if sug is None:
                return
            self.write("")
            self.write(f"=== aiming for {target} fps ===", "head")
            for ln in sug.lines:
                self.write(f"> {ln}")
            if sug.resolution != m.resolution:
                self._tune = sug
        except Exception:
            log.exception("working out what the session cost")

    def measured_for(self, route: str) -> dict:
        m, g = self._measured, self.game
        if m is None or g is None or getattr(m, "route", "") != route:
            return {}
        try:
            rows = self._measured_rows
            return autotune.shared(rows if rows is not None else autotune.history(g.install_dir), m)
        except Exception:
            return {}

    def apply_tune(self) -> None:
        sug, g = self._tune, self.game
        if sug is None or g is None:
            return
        self.settings["workres"] = sug.resolution
        if not self._write_work(sug.resolution):
            return
        self._tune = None
        self.refresh("game", soft=True)

    # what "apply what worked" says it set, in the page's words
    WORKED_NAMES = {"workres": "work area", "preset": "preset", "nr_preset": "preset", "nr_style": "style",
                    "nr_passes": "passes", "opti_build": "build", "dlssnr": "NR build",
                    "provider": "motion vectors", "fg": "frame generation", "mfg": "frame generation"}

    def _worked_fits(self, key: str, v) -> bool:
        """A shared value lands only where this page would take it: a row
        on screen for the route, and a value its dropdown offers (a slider
        or a toggle: the same kind of value it holds)."""
        if not self.shown_setting(key):
            return False
        try:
            vals = [c for c, _l in self.choices(key)]
        except Exception:
            return False
        if vals:
            return any(type(c) is type(v) and c == v for c in vals)
        cur = self.settings.get(key)
        return isinstance(v, (bool, int)) and type(v) is type(cur)

    def worked_offer(self):
        """(settings to change, agreeing, of) for 'apply what worked (n of m)',
        or None: nothing shared for this route, or the page has it all."""
        g = self.game
        if g is None or self.busy:
            return None
        got = self._worked.get(self.route or "")
        if not got:
            return None
        page, n, of = got
        if not isinstance(page, dict):
            return None
        todo = {k: v for k, v in page.items()
                if self._worked_fits(k, v) and not (type(self.settings.get(k)) is type(v)
                                                    and self.settings.get(k) == v)}
        return (todo, n, of) if todo else None

    def apply_worked(self) -> None:
        got = self.worked_offer()
        if got is None:
            return
        todo, n, of = got
        # the build first: it decides which presets the next row offers
        keys = sorted(todo, key=lambda k: k != "opti_build")
        done = []
        for k in keys:
            if k != "opti_build" and not self._worked_fits(k, todo[k]):
                continue
            self.set_setting(k, todo[k])
            v = todo[k]
            said = ("on" if v else "off") if isinstance(v, bool) else (f"{v}%" if k == "workres" else str(v))
            done.append(f"{self.WORKED_NAMES.get(k, k)} {said}")
        self.write(f"> set what worked for {n} of {of} people here: {', '.join(done)} - press install to "
                   f"put it in", "ok")
        self.refresh("game", soft=True)

    def _write_work(self, res) -> bool:
        """The work area into the installed game now, the way install writes
        it: the value is read when the game starts."""
        d, route = self.game.install_dir, self.route or ""
        try:
            if route == dlss.OPTI:
                optiscaler.enable_nr(d, log=lambda t: self.write(t),
                                     settings={"WorkingScale": round(res / 100.0, 3)})
            else:
                feedcfg.write(d, {"work_resolution": res})
                self.write(f"      dlss5-feed.cfg: work_resolution={res}%")
        except Exception as e:
            self.write(f"[fail] could not write the setting ({e}) - press install instead, it writes the "
                       f"same value.", "err")
            return False
        self.write(f"> set to {res}%. It is read when the game starts, so it applies to the next run "
                   f"- play again and press 'did it work?' to see where it landed.", "ok")
        return True

    def compare_in_result(self) -> bool:
        """A working answer carries 'before / after' in its own row: the link
        in the strip under the buttons then steps aside, one of each."""
        r, g = self.result, self.game
        return (isinstance(r, dict) and r.get("kind") == "diagnosis" and bool(r.get("ok"))
                and g is not None and bool(g.installed))

    WORK_TRY = 50            # 'try work area 50%' under a crash

    def work_area_offer(self) -> bool:
        """'try work area 50%' under a verdict where the game crashed or closed
        itself: only where the work area is this route's setting, set above
        that. A lighter pass is the cheapest thing to try first."""
        r, g = self.result, self.game
        if self.busy or g is None or not g.installed or not isinstance(r, dict):
            return False
        if r.get("kind") != "diagnosis" or r.get("ok"):
            return False
        low = str(r.get("title", "")).lower()
        if "crash" not in low and "closed itself" not in low and "fault" not in low and self._last_crash is None:
            return False
        v = self.settings.get("workres", 100)
        if isinstance(v, bool) or not isinstance(v, (int, float)):
            return False
        return v > self.WORK_TRY and self.work_applies()

    def try_work_area(self) -> None:
        if not self.work_area_offer():
            return
        self.set_setting("workres", self.WORK_TRY)
        self._write_work(self.WORK_TRY)

    def rest_routes(self) -> list:
        """The routes this game is offered that the failed result has not had:
        not the route it came from, none its autopilot pass already tried,
        none autopilot never picks by itself."""
        g, sup = self.game, self.support
        if g is None or sup is None:
            return []
        r = self.result if isinstance(self.result, dict) else {}
        rep = self._last_diag if r.get("kind") == "diagnosis" else None
        done = {str(getattr(rep, "route", "") or self.route or "")}
        plan = self.plans.get(str(g.install_dir)) if isinstance(self.plans, dict) else None
        tried = plan.get("tried") if isinstance(plan, dict) else None
        if isinstance(tried, list):
            done |= {t for t in tried if isinstance(t, str)}
        return [o for o in (sup.options or []) if o not in done and o not in dlss.NEVER_AUTO]

    def rest_offer(self) -> bool:
        """'let autopilot try the rest' under a failed result: an install that
        stopped on a game with nothing in, or a verdict another route could
        change (verdicts.route_failed) - and a route left to try."""
        from .. import verdicts
        r, g = self.result, self.game
        if self.busy or g is None or not isinstance(r, dict):
            return False
        if r.get("kind") == "failed":
            if g.installed:
                return False         # an uninstall or a reinstall stopped: not a route question
        elif (r.get("kind") != "diagnosis" or r.get("ok") or not r.get("ran")
              or not verdicts.route_failed(str(r.get("title", "")))):
            return False
        ok = (self.entry if isinstance(self.entry, dict) else {}).get("ok", (True, ""))
        return bool(ok[0]) and bool(self.rest_routes())

    def autopilot_rest(self) -> None:
        if not self.rest_offer():
            return
        rest = self.rest_routes()
        self.autopilot(skip=[o for o in (self.support.options or []) if o not in rest])

    def share_offer(self) -> bool:
        """'share result': never for an install with the neural pass off
        ("test without DLSS 5") - that session is not a result of the route."""
        e = getattr(self, "entry", {}) or {}
        man = e.get("manifest")
        return not ((isinstance(man, dict) and man.get("nr_off"))
                    or getattr(e.get("installed_opt"), "nr_off", False) is True)

    def share_result(self) -> None:
        rep, g = self._last_diag, self.game
        if rep is None or g is None:
            return
        # the install's own choices (remember_working refuses the same)
        try:
            opt0 = installer.options_from_manifest(g.install_dir)
        except Exception:
            opt0 = None
        if getattr(opt0, "nr_off", False) is True:
            self.write("!! not shared: this install has 'test without DLSS 5' on - the session says nothing about DLSS 5 on this route. Install again with it off, then share.", "warn")
            return
        route = self.route or ""
        from .. import verdicts
        seen = verdicts.outcome(str(getattr(rep, "verdict", "")))
        said_by = ""
        if self._last_crash is not None:
            # Windows recorded the game faulting: an answer, on any route -
            # and marked, or a "confirm in the tab" verdict beside it would
            # leave the failure out of the list as an unseen outcome.
            worked, said_by = False, "crash"
        elif seen is None and probe.user_answer((getattr(self, "entry", {}) or {}).get("probe")) is not None:
            # the person answered in the game's own overlay (the probe's
            # works / does not work): asked again here it would be twice
            worked = bool(probe.user_answer(self.entry.get("probe"))[0])
            said_by = "person"
        elif seen is None:
            # The logs cannot tell (a route that logs no frames, a second
            # hook beside ours): the person watched the game, so they answer.
            # Before 2.0.5 this wrote "failed" - #414's "WORKED FINE" went
            # into the list as a failure, and renodx/native/bridge could
            # never share a success. The next question repeats the answer
            # before anything opens, so a stray Esc here is seen and undone.
            worked = self.shell.ask(
                i18n.t("ask.share.title"), i18n.t("ask.did_it_show"),
                i18n.t("btn.it_showed"), i18n.t("btn.it_did_not"))
            said_by = "person"
        else:
            worked = seen == "worked"
        if worked:
            self._remember_working("share_result")
        try:
            name, sm = gpu.detect()
        except Exception:
            name, sm = "unknown", None
        try:
            man = diagnose._manifest(g.install_dir) or {}
        except Exception:
            man = {}
        rec = community.record(
            g, route or str(man.get("path") or ""), "worked" if worked else "failed",
            # The game's own API, not the record's: a DXVK install records
            # "Vulkan", and its results went into the Vulkan class of games
            # instead of the DirectX 9 one they belong to (gate 2.0.6).
            api=str(getattr(g, "api", "") or man.get("api") or ""), build=str(man.get("opti_build") or ""),
            gpu_sm=sm, gpu_name=name or "", driver=gpu.driver_version() or "", version=update.VERSION,
            measured=self.measured_for(route), said_by=said_by,
            upscaler=self.game_class().partition("/")[2],
            settings=community.settings_of(man, route or str(man.get("path") or "")),
            bench=self._bench_share())
        carried = "your card and driver, this tool's version, whether it worked, and the one-line verdict"
        if rec.get("up"):
            carried = "whether the game ships DLSS, FSR or XeSS, " + carried
        if rec.get("res"):
            carried = (("whether the game ships DLSS, FSR or XeSS, " if rec.get("up") else "")
                       + "your card and driver, this tool's version, whether it worked, the one-line verdict, and "
                       f"what it cost ({rec['res']}% work area"
                       + ((f", {rec['ms']} ms a frame for the model and feed together"
                           if (rec.get("route") or route) == dlss.FEEDER else f", {rec['ms']} ms of model a frame")
                          if rec.get("ms") else "")
                       + (f", {rec['fps']} fps" if rec.get("fps") else "") + ")")
        chosen = rec.get("set")
        if isinstance(chosen, dict) and chosen:
            carried += (", and the settings used ("
                        + ", ".join(f"{SHARED_SET_NAMES.get(k, k)} "
                                    + (("on" if v else "off") if isinstance(v, bool) else str(v))
                                    for k, v in chosen.items()) + ")")
        ran = community.bench_words(rec.get("bench"))
        if ran:
            carried += f", and the benchmark ({ran})"
        if said_by:
            carried = carried.replace("whether it worked", "that it " + ("worked" if worked else "did not work")
                                      + (" (Windows recorded a crash)" if said_by == "crash"
                                         else " (your answer)"))
        if not self.shell.ask(i18n.t("ask.share.title"),
                              "A browser window opens with the result in it - nothing is sent unless you post "
                              f"it. It carries the game's name and executable, the route and build, the graphics "
                              f"api, {carried}. No paths, no user name, nothing else.",
                              i18n.t("btn.open_it"), i18n.t("btn.cancel")):
            return
        try:
            webbrowser.open(community.issue_url(rec, str(getattr(rep, "verdict", ""))))
        except Exception as e:
            self.write(f"[fail] could not open the browser ({e})", "err")

    def _bench_share(self) -> dict | None:
        """The benchmark a shared result carries (benchmark.share_fields)."""
        b = self.bench
        if not isinstance(b, dict) or b.get("state") != "ok":
            return None
        return benchmark.share_fields(b.get("result")) or None

    def _seen_other_exe_for(self, g):
        if g is None:
            return None
        try:
            seen = watch.last_sighting(g.install_dir, diagnose._installed_at(g.install_dir))
            other = Path(str(seen.get("exe") or ""))
            recorded = str((installer._previous_manifest(g.install_dir) or {}).get("exe") or "")
        except Exception:
            return None
        if not seen or not other.name or not recorded:
            return None
        # The same name in another folder counts too (a game root and its
        # bin\x64, gate 2.0.8): the whole path decides, not the name.
        rec_path = Path(recorded)
        if not rec_path.is_absolute():
            rec_path = Path(g.install_dir) / rec_path.name
        try:
            if other.resolve() == rec_path.resolve():
                return None
        except OSError:
            if os.path.normcase(str(other)) == os.path.normcase(str(rec_path)):
                return None
        try:
            if not other.is_file() or g.folder not in other.parents:
                return None
        except OSError:
            return None
        return other

    def use_seen_exe(self) -> None:
        g, other = self.game, self.seen_exe
        if g is None or other is None:
            return
        self.set_exe(other)
        self.write("  press install to set it up beside the executable that actually runs. the files beside the "
                   "old one stay until you uninstall there.", "warn")

    # ================================================================ 3.0: probe, benchmark, card, code
    BENCH_TICK_MS = 2000

    def probe_view(self) -> dict | None:
        """What the in-game probe said about the last launch, for the page:
        {"state": probe.state(), "vram": its line, "tight": over 90%}, or
        None when no heartbeat of this install was read."""
        d = (getattr(self, "entry", {}) or {}).get("probe")
        if not isinstance(d, dict) or self.game is None:
            return None
        try:
            st = probe.state(d, self._installed_route(), now=_time.time())
            vram = probe.vram_line(d)
            tight = bool(probe.vram_tight(d))
        except Exception:
            return None
        if st == "unknown" and not vram:
            return None
        return {"state": st, "vram": vram, "tight": tight}

    def reread_session(self) -> None:
        """After a session: the probe's heartbeat and crash protection's
        offer again, off the Tk thread."""
        g = self.game
        if g is None:
            return

        def work():
            out: dict = {}
            d = g.install_dir
            try:
                out["probe"] = probe.read(d, since=diagnose._installed_at(d))
            except Exception:
                out["probe"] = None
            try:
                co = installer.crash_offer(g)
                out["crash"] = co if isinstance(co, dict) and co.get("text") else None
            except Exception:
                out["crash"] = None
            try:
                out["worked"] = bool(installer.worked_versions(d))
            except Exception:
                out["worked"] = False
            self.q.put(("session30", (str(d), out)))
        threading.Thread(target=work, daemon=True).start()

    def _on_slugs(self, payload) -> None:
        """The site's addresses (_site_slugs), once per window. No redraw:
        site_url() is asked when the link is pressed, and a redraw here
        would move a page the person has scrolled."""
        if isinstance(payload, dict):
            self._slugs = payload

    def _on_session30(self, payload) -> None:
        where, out = payload
        g = self.game
        if g is None or str(g.install_dir) != where or not isinstance(getattr(self, "entry", None), dict):
            return
        self.entry.update(out)
        self.refresh("game", soft=True)

    def _installed_route(self) -> str:
        """The route the folder was installed with (its record); the page's
        dropdown only before there is one."""
        man = (getattr(self, "entry", {}) or {}).get("manifest")
        r = man.get("path") if isinstance(man, dict) else None
        return r if isinstance(r, str) and r else (self.route or "")

    def _installed_probe(self) -> bool:
        """Did the install put the probe in? Its add-on in the record's files
        (an install made with the probe off, or before 3.0, has none)."""
        man = (getattr(self, "entry", {}) or {}).get("manifest")
        files = man.get("files") if isinstance(man, dict) else None
        if not isinstance(files, list):
            return False
        want = {n.lower() for n in probe.ADDONS}
        return any(isinstance(f, str) and f.replace("\\", "/").rsplit("/", 1)[-1].lower() in want for f in files)

    def bench_offer(self) -> bool:
        """'benchmark 60 s': an installed game whose install carries the probe."""
        g = self.game
        return (g is not None and bool(g.installed) and not self.busy and self._installed_probe()
                and benchmark.available(self._installed_route()))

    def _bench_on_entry(self) -> None:
        """Entering a game: a run asked for earlier is polled again (leaving
        the page dropped its timer), and a finished run the in-game tab
        started goes into the aim-for history when it is newer than it."""
        g, b = self.game, self.bench
        if g is None or not isinstance(b, dict):
            return
        if b.get("state") == "pending":
            if b.get("since") is not None and self._bench_job is None:
                self._bench_job = self.root.after(self.BENCH_TICK_MS, self._bench_tick)
            return
        res = b.get("result")
        if b.get("state") != "ok" or not isinstance(res, dict):
            return
        try:
            utc = res.get("utc")
            rows = autotune.history(g.install_dir)
            if isinstance(utc, (int, float)) and any(isinstance(x, dict) and isinstance(x.get("at"), (int, float))
                                                     and x["at"] >= utc for x in rows or []):
                return
            benchmark.remember(g.install_dir, res, self._installed_route())
        except Exception:
            log.exception("keeping the benchmark as a work-area sample")

    def run_benchmark(self) -> None:
        g = self.game
        if g is None or not self.bench_offer():
            return
        if isinstance(self.bench, dict) and self.bench.get("state") == "pending":
            return
        try:
            since = benchmark.request(g.install_dir, _bench_exe(g), benchmark.DEFAULT_SECONDS)
        except (ValueError, benchmark.BenchError) as e:
            self.shell.error(i18n.t("bench.title"), str(e))
            return
        self.bench = {"since": since, "state": "pending", "result": None, "why": benchmark.PENDING}
        self.write("")
        half = benchmark.DEFAULT_SECONDS // 2
        self.write(f"> benchmark asked of {g.name}: {half} s with ReShade's effects on, then {half} s off. "
                   f"Start the game (or bring it to the front) and stand somewhere - the probe runs it.", "head")
        self._bench_job = self.root.after(self.BENCH_TICK_MS, self._bench_tick)
        self.refresh("game", soft=True)

    def cancel_benchmark(self) -> None:
        g = self.game
        b = self.bench
        if g is None or not isinstance(b, dict) or b.get("state") != "pending":
            return
        try:
            benchmark.cancel(g.install_dir, _bench_exe(g))
        except Exception:
            pass
        if self._bench_job is not None:
            try:
                self.root.after_cancel(self._bench_job)
            except Exception:
                pass
            self._bench_job = None
        self.bench = None
        self.write("> benchmark cancelled")
        self.refresh("game", soft=True)

    def _bench_tick(self) -> None:
        self._bench_job = None
        g, b = self.game, self.bench
        if g is None or not isinstance(b, dict) or b.get("state") != "pending":
            return
        since = b.get("since")

        def work():
            try:
                st, res, why = benchmark.state(g.install_dir, _bench_exe(g), since)
            except Exception as e:
                st, res, why = "bad", None, first_line(e)
            if st == "pending":
                # a failed run writes no result file; the probe's heartbeat
                # says so, in its own words
                try:
                    msg = benchmark.probe_failed(probe.read(g.install_dir), since)
                except Exception:
                    msg = None
                if msg:
                    st, res, why = "failed", None, msg
            self.q.put(("bench", (str(g.install_dir), since, st, res, why)))
        threading.Thread(target=work, daemon=True).start()

    def _on_bench(self, payload) -> None:
        where, since, st, res, why = payload
        g, b = self.game, self.bench
        if g is None or str(g.install_dir) != where or not isinstance(b, dict) or b.get("since") != since \
                or b.get("state") != "pending":
            return
        if st == "pending":
            # one chain: a timer already set (by entering the page) is it
            if self._bench_job is None:
                self._bench_job = self.root.after(self.BENCH_TICK_MS, self._bench_tick)
            return
        self.bench = {"since": since, "state": st, "result": res, "why": why}
        if st == "ok":
            sm = benchmark.summary(res)
            self.write("")
            self.write("=== benchmark ===", "head")
            for ln in sm.get("lines", []):
                self.write(f"> {ln}", "ok")
            try:
                if benchmark.remember(g.install_dir, res, self._installed_route()):
                    self.write("  kept as a work-area sample for this game")
            except Exception:
                pass
        else:
            self.write(f"!! benchmark: {why}", "warn")
        self.refresh("game", soft=True)

    def bench_view(self) -> dict | None:
        """The benchmark for the page: {"state", "on", "off", "why"} with
        frame rates (owner: FPS, not ms), or None when nothing was asked."""
        b = self.bench
        if not isinstance(b, dict):
            return None
        st = str(b.get("state") or "")
        out = {"state": st, "on": None, "off": None, "why": str(b.get("why") or "")}
        if st == "ok":
            sm = benchmark.summary(b.get("result"))
            if not sm:
                return None
            out["on"], out["off"] = sm.get("on_fps"), sm.get("off_fps")
        return out

    def make_card(self) -> None:
        """'make share card': the game, the card, the route and the
        benchmark as one picture in Pictures. No signature, no watermark."""
        g = self.game
        if g is None or self.busy or not g.installed:
            return
        try:
            name, _sm = gpu.detect()
        except Exception:
            name = ""
        drv = gpu.driver_version() or ""
        b = self.bench if isinstance(self.bench, dict) and self.bench.get("state") == "ok" else None
        bench = b.get("result") if b else None
        route = self.route or ""
        self.shell.status(i18n.t("card.making"))

        def work():
            try:
                path = sharecard.make(g.name, g.exe, route=route, gpu_name=str(name or ""), driver=str(drv),
                                      bench=bench, version=update.VERSION)
                self.q.put(("card", (g.name, str(path), "")))
            except sharecard.CardError as e:
                self.q.put(("card", (g.name, "", str(e))))
            except Exception as e:
                log.exception("share card", e)
                self.q.put(("card", (g.name, "", first_line(e))))
        threading.Thread(target=work, daemon=True).start()

    def _on_card(self, payload) -> None:
        name, path, said = payload
        if said:
            self.shell.error(i18n.t("card.failed"), said)
            return
        self.write(f"> share card: {path}", "ok")
        self.shell.status(i18n.t("card.saved", game=name))
        try:
            webbrowser.open(str(Path(path).parent))
        except Exception as e:
            self.write(f"[fail] could not open the folder ({e})", "err")

    def settings_code(self) -> str:
        """The settings code (setcode) for the route and settings on the
        page, or "" when this route has none."""
        g, route = self.game, self.route or ""
        if g is None or not route:
            return ""
        try:
            opt = self.opts()
        except Exception:
            return ""
        man = {"path": route, "components": {"dlssnr": opt.dlssnr} if opt.dlssnr else {},
               "nr": dict(opt.nr or {}), "opti_build": opt.opti_build, "fg": bool(opt.fg),
               "feed_cfg": dict(opt.feed or {}), "provider": opt.provider, "mfg": bool(opt.mfg)}
        try:
            return setcode.encode(route, community.settings_of(man, route))
        except Exception:
            return ""

    # ---------------------------------------------------------- launch the game elsewhere
    def steam_shortcut(self) -> None:
        """'add to Steam': the game's launch arguments into Steam's shortcut
        list, for every Steam account on this PC. While Steam runs nothing is
        written: autopilot.steam_shortcut says the steps to do it by hand."""
        g = self.game
        if g is None or self.busy:
            return
        try:
            running = bool(autopilot.steam_running())
            files = list(autopilot.shortcut_files() or [])
        except Exception as e:
            self.shell.error(i18n.t("launch.steam_title"), first_line(e))
            return
        if not files:
            self.shell.error(i18n.t("launch.steam_title"), i18n.t("launch.no_steam"))
            return
        said = []
        for f in (files[:1] if running else files):
            try:
                r = autopilot.steam_shortcut(f, g, running)
                text = str(r[1]) if isinstance(r, (list, tuple)) and len(r) == 2 else ""
            except Exception as e:
                text = first_line(e)
            if text and text not in said:
                said.append(text)
        if not said:
            return
        self.write("> add to Steam: " + " / ".join(" ".join(s.split()) for s in said))
        self.shell.info(i18n.t("launch.steam_title"), "\n\n".join(said))

    def copy_launch(self, what: str) -> None:
        """'copy command line' / 'copy Playnite action': the game with its
        launch arguments, for a launcher this tool does not write to."""
        g = self.game
        if g is None:
            return
        try:
            if what == "playnite":
                d = autopilot.playnite_action(g)
                text = "\n".join(f"{k}: {v}" for k, v in d.items()) if isinstance(d, dict) else ""
            else:
                text = str(autopilot.launch_line(g) or "")
        except Exception as e:
            self.shell.error(i18n.t("launch.copy_title"), first_line(e))
            return
        if not text:
            self.shell.error(i18n.t("launch.copy_title"), i18n.t("launch.no_exe"))
            return
        put = getattr(self, "_to_clipboard", None)
        if put is not None and put(text):
            self.shell.status(i18n.t("launch.copied"))
        else:
            self.shell.info(i18n.t("launch.copy_title"), text)

    def copy_code(self) -> None:
        code = self.settings_code()
        if not code:
            self.shell.error(i18n.t("code.title"), i18n.t("code.none"))
            return
        put = getattr(self, "_to_clipboard", None)
        if put is not None and put(code):
            self.shell.status(i18n.t("code.copied", code=code))
            self.write(f"> settings code: {code}")
        else:
            self.shell.info(i18n.t("code.title"), code)

    def paste_code(self, text: str | None = None) -> None:
        """'paste code': a code from the site or a friend, onto this page.
        The route must be one this game is offered; every value is checked
        against the dropdown it lands in, as 'apply what worked' does."""
        g = self.game
        if g is None or self.busy or self.support is None:
            return
        if text is None:
            text = self.shell.ask_text(i18n.t("code.paste_title"), i18n.t("code.paste_prompt"))
        if not text or not str(text).strip():
            return
        try:
            route, sets = setcode.decode(str(text))
        except setcode.CodeError as e:
            self.shell.error(i18n.t("code.title"), _code_error(str(e)))
            return
        if route not in (self.support.options or []):
            self.shell.error(i18n.t("code.title"), i18n.t("code.not_here", route=community.route_name(route)))
            return
        if route != self.route:
            self.set_setting("route", route)
        page = community.page_settings(sets, route)
        if not isinstance(page, dict):
            page = {}
        done, skipped = [], []
        for k in sorted(page, key=lambda k: k != "opti_build"):
            v = page[k]
            said = ("on" if v else "off") if isinstance(v, bool) else (f"{v}%" if k == "workres" else str(v))
            if k != "opti_build" and not self._worked_fits(k, v):
                # a value this game's page does not offer (another card's
                # preset, a row this route hides): said, never dropped quietly
                skipped.append(f"{self.WORKED_NAMES.get(k, k)} {said}")
                continue
            self.set_setting(k, v)
            done.append(f"{self.WORKED_NAMES.get(k, k)} {said}")
        self.write(f"> settings code {setcode.normal(str(text))}: {route}"
                   + (f", {', '.join(done)}" if done else "") + " - press install to put it in", "ok")
        if skipped:
            self.write(f"  not used here (this game's page does not offer it): {', '.join(skipped)}", "warn")
        self.shell.status(i18n.t("code.applied"))
        self.refresh("game", soft=True)

    def community_line(self) -> dict | None:
        """The line at the top of the game page: what the shared results say
        for this game - {"ok", "n", "route", "url"} - or None."""
        g = self.game
        rows = getattr(self, "others", None) if getattr(self, "others_for", None) == str(getattr(g, "install_dir", "")) else None
        if g is None or not rows:
            return None
        route, ok, n = rows[0]
        return {"ok": ok, "n": n, "route": route, "url": self.site_url()}

    def site_url(self) -> str:
        """This game's page on the compatibility site (/games/<slug>/), when
        the shared results know it; the site's own list otherwise."""
        g = self.game
        if g is None:
            return community.PAGE_URL
        try:
            entry = community.for_game(getattr(self, "_community", None) or {}, g)
        except Exception:
            entry = None
        name = entry.get("name") if isinstance(entry, dict) and isinstance(entry.get("name"), str) else ""
        exe = Path(str(g.exe)).stem if g.exe else ""
        # the site's own address when its index is here; else its rule
        # (compat_page.slugs): the name, the exe's name when the name is the
        # exe or has no letters, "game" without either
        known = (getattr(self, "_slugs", None) or {}).get(Path(str(g.exe)).name.lower()) if g.exe else None
        stem = slugify(exe) or "game"
        slug = known or ((slugify(name or g.name) if (name or g.name) != (Path(str(g.exe)).name if g.exe else "")
                          else stem) or stem)
        return community.PAGE_URL + (f"games/{slug}/" if entry else "")

    def open_site(self) -> None:
        try:
            webbrowser.open(self.site_url())
        except Exception as e:
            self.write(f"[fail] could not open the browser ({e})", "err")

    # ---------------------------------------------------------- repair, rollback, crash
    def repair_offer(self) -> str:
        """The update-repair sentence (installer.game_updated), or ""."""
        g = self.game
        up = (getattr(self, "entry", {}) or {}).get("updated")
        if g is None or self.busy or not isinstance(up, dict) or not up.get("offer"):
            return ""
        return str(up.get("text") or "")

    def repair(self) -> None:
        if self.repair_offer():
            self._job("repair")

    def rollback_offer(self) -> bool:
        """'go back to what worked' under a failed answer on a game whose
        earlier session was marked as working."""
        r, g = self.result, self.game
        if self.busy or g is None or not g.installed or not isinstance(r, dict):
            return False
        if r.get("kind") != "diagnosis" or r.get("ok"):
            return False
        return bool((getattr(self, "entry", {}) or {}).get("worked"))

    def rollback(self) -> None:
        g = self.game
        if g is None or not self.rollback_offer():
            return
        try:
            chk = installer.rollback_check(g)
        except Exception as e:
            self.shell.error(i18n.t("rollback.title"), first_line(e))
            return
        if not isinstance(chk, dict) or not chk.get("ok"):
            self.shell.error(i18n.t("rollback.title"), str((chk or {}).get("text") or ""))
            return
        if not self.shell.ask(i18n.t("rollback.title"), str(chk.get("text") or ""), i18n.t("btn.rollback"),
                              i18n.t("btn.cancel")):
            return
        self._job("rollback")

    def crash_offer_text(self) -> str:
        """Crash protection's question after a crash on launch, or ""."""
        co = (getattr(self, "entry", {}) or {}).get("crash")
        if self.busy or self.game is None or not self.game.installed or not isinstance(co, dict):
            return ""
        return str(co.get("text") or "") if co.get("offer") else ""

    # ---------------------------------------------------------- 3.0: own files, proxy name, cards
    OWN_TYPES = {"dlssnr": [("nvngx_dlssnr.dll", "nvngx_dlssnr.dll"), ("dll", "*.dll")],
                 "optiscaler": [("OptiScaler package", "*.zip *.7z")],
                 "reshade": [("ReShade DLL", "ReShade64.dll ReShade32.dll *.dll")],
                 "feeder": [("DLSS5-Feeder add-on", "*.addon64 *.addon32")]}

    def own_value(self, key: str) -> str:
        """The file name a 'your own file' row shows, "" for the download."""
        v = self.settings.get(key)
        return Path(v).name if isinstance(v, str) and v else ""

    def pick_own(self, key: str) -> None:
        """'choose...' on a 'your own file' row: the file, checked the way
        a download is (installer.own_file_problem) before it is kept."""
        g = self.game
        if g is None or self.busy or key not in OWN_ROWS or not self.shown_setting(key):
            return
        kind = key[4:]
        from tkinter import filedialog
        p = filedialog.askopenfilename(title=f"your own {installer.OWN_NAMES[kind]}", parent=self.root,
                                       filetypes=self.OWN_TYPES[kind] + [("all files", "*.*")])
        if not p:
            return
        p = str(Path(p))
        try:
            why = installer.own_file_problem(kind, p, g, self.opts())
        except Exception as e:
            why = first_line(e)
        if why:
            self.shell.error(i18n.t("set.own_file"), str(why))
            return
        self.settings[key] = p
        self.write(f"> {installer.OWN_NAMES[kind]}: your own file {Path(p).name} - press install to use it", "ok")
        self.refresh("game", soft=True)

    def clear_own(self, key: str) -> None:
        if key not in OWN_ROWS or self.busy or not self.settings.get(key):
            return
        self.settings[key] = ""
        self.refresh("game", soft=True)

    def alt_proxy_offer(self) -> str:
        """installer.alternate_proxy's sentence: the game ran and never loaded
        the proxy, and another name this route loads under is free; ""."""
        g = self.game
        alt = (getattr(self, "entry", {}) or {}).get("alt_proxy")
        if self.busy or g is None or not g.installed or not isinstance(alt, list) or len(alt) != 2:
            return ""
        key = "opti_proxy" if self._installed_route() == dlss.OPTI else "reshade_proxy"
        if self.route != self._installed_route() or not self.shown_setting(key):
            return ""
        return str(alt[1])

    def alt_proxy_name(self) -> str:
        alt = (getattr(self, "entry", {}) or {}).get("alt_proxy")
        return str(alt[0]) if isinstance(alt, list) and len(alt) == 2 else ""

    def use_alt_proxy(self) -> None:
        """Install again under the other name."""
        if not self.alt_proxy_offer():
            return
        key = "opti_proxy" if self.route == dlss.OPTI else "reshade_proxy"
        self.set_setting(key, self.alt_proxy_name())
        self.install()

    def adapters_view(self) -> dict | None:
        """The PC's graphics cards for the settings: [(name, memory, arch)]
        and, with two or more, why NR cannot run on the second one."""
        e = getattr(self, "entry", {}) or {}
        cards = e.get("adapters")
        if not isinstance(cards, list) or not cards:
            return None
        rows = []
        for a in cards:
            mb = a.get("vram_mb")
            mem = f"{mb / 1024:.0f} GB" if isinstance(mb, int) and not isinstance(mb, bool) and mb >= 1024 else (
                f"{mb} MB" if isinstance(mb, int) and not isinstance(mb, bool) and mb > 0 else "")
            rows.append((str(a.get("name") or a.get("vendor") or "?"), mem, str(a.get("arch") or "")))
        sec = e.get("second_gpu")
        why = str(sec.get("why") or "") if isinstance(sec, dict) and len(rows) > 1 else ""
        return {"cards": rows, "why": why}

    def untried_line(self) -> str:
        """The offered routes nobody has shared a result for in this game,
        best-ranked first, when every route reported here failed; ""."""
        g = self.game
        hit = getattr(self, "_untried", None)
        if g is None or not hit or hit[0] != str(g.install_dir) or not hit[1]:
            return ""
        return i18n.t("page.untried", routes=", ".join(community.route_name(r) for r in hit[1]))

    def install_nr_off(self) -> None:
        """Install again with the neural pass off - crash protection's answer."""
        if not self.crash_offer_text():
            return
        self._crash_guard = True
        self.set_setting("nr_off", True)
        self.install()

    def _job(self, kind: str) -> None:
        """repair / rollback: an install with the folder's own record, as
        installer.repair / installer.rollback run it."""
        g = self.game
        if self.busy or g is None:
            return
        self.busy, self.action, self.progress = True, "installing", (0, "starting")
        self.job_game = g
        self.result = None
        route = self.route
        self.write("")
        self.write(f"=== {g.name}: {kind} ===", "head")
        self.refresh("game", soft=True)
        fn = installer.repair if kind == "repair" else installer.rollback

        def work():
            try:
                rep = fn(g, on_step=lambda i, n, name: self.q.put(("step", (i, n, name))),
                         on_prog=lambda p, m: self.q.put(("prog", (p, m))),
                         on_log=lambda t: self.q.put(("log", t)))
                self.q.put(("installed", (g, rep, route)))
            except installer.InstallError as e:
                self.q.put(("fail", (g, str(e))))
            except Exception as e:
                log.exception(kind, e)
                self.q.put(("fail", (g, traceback.format_exc())))
        threading.Thread(target=work, daemon=True).start()

    # ---------------------------------------------------------- launch arguments, groups, notes
    def launch_args(self) -> str:
        return str((getattr(self, "entry", {}) or {}).get("launch_args") or "")

    def edit_launch_args(self) -> None:
        g = self.game
        if g is None or self.busy:
            return
        text = self.shell.ask_text(i18n.t("set.launch_args"), i18n.t("set.launch_args.prompt"), self.launch_args())
        if text is None:
            return
        try:
            kept = prefs.set_launch_args(g.install_dir, text)
        except Exception as e:
            self.shell.error(i18n.t("set.launch_args"), first_line(e))
            return
        if isinstance(getattr(self, "entry", None), dict):
            self.entry["launch_args"] = str(kept or "")
        self.write(f"> launch arguments: {kept}" if kept else "> launch arguments cleared")
        self.refresh("game", soft=True)

    def group_changed(self, group: str) -> bool:
        return any(self.shown_setting(k) and self.changed(k) for k in RESET_GROUPS.get(group, ()))

    def reset_group(self, group: str) -> None:
        """One group of the settings panel back to auto, the rest kept."""
        keys = RESET_GROUPS.get(group)
        if not keys or self.game is None or self.busy:
            return
        d = self._defaults()
        for k in keys:
            if k == "dxvk":
                self.settings["dxvk"] = bool((getattr(self, "entry", {}) or {}).get("dxvk"))
            elif k == "workres":
                self.settings["workres"] = optiscaler.NR_SCALE_DEFAULT if self.route == dlss.OPTI else 100
            elif k in d:
                self.settings[k] = d[k]
        self._refresh_notes()
        self.write(f"> {group} settings are back on auto")
        self.refresh("game", soft=True)

    def option_note(self, key: str) -> str:
        """One line about the value chosen in a dropdown, where its name alone
        does not say it (ISTEK 7); "" elsewhere."""
        v = self.settings.get(key)
        num = isinstance(v, int) and not isinstance(v, bool)    # True is not a value of these
        if key == "opti_build":
            full = optiscaler.BUILDS.get(str(v or ""), "")
            rest = full.split("  -  ", 1)[1] if "  -  " in full else ""
            return i18n.t_or(f"opt.opti_build.{v or 'default'}", rest)
        if key == "nr_preset" and num and v:
            name = str(optiscaler.NR_PRESETS.get(v, "")).lower()
            fam = "int8" if "int8" in name else "fp8" if "fp8" in name else "nvfp4" if "nvfp4" in name else ""
            if fam:
                return i18n.t(f"opt.nr_preset.{fam}")
            return ""
        if key == "preset" and num:
            label = str(feedcfg.PRESETS.get(v, ""))
            if "legacy CNN" in label:
                return i18n.t("opt.preset.cnn")
            if "transformer" in label:
                return i18n.t("opt.preset.transformer")
            return ""
        if key == "nr_passes" and num and v in (2, 3):
            return i18n.t("opt.nr_passes.n", n=v)
        if key == "fps_cap" and num and v:
            return i18n.t("opt.fps_cap.on")
        return ""

    # ================================================================ what to do in the game
    def route_steps(self, route: str, running: bool = False) -> list[tuple[str, str]]:
        """What to press in the game, for the route that was installed: (kind, text)
        with kind step / warn / note. Written to the log and shown on the page."""
        g = self.game
        s = self.settings
        out: list[tuple[str, str]] = []
        for kind, line in getattr(dlss, "CONFLICTS", {}).get(route, ()):
            if kind == "ingame":
                out.append(("warn", line))
        key = reshade_ini.overlay_key_name()
        if route == dlss.OPTI:
            out += [("step", f"press {reshade_ini.overlay_key_name('Insert')} to open the optiscaler overlay"),
                    ("step", "neural rendering is switched on already; if the overlay says it refused, it tells "
                             "you why right there"),
                    ("step", f"model resolution is set to {s.get('workres', 100)}% - the slider in the overlay "
                             f"changes it live")]
            if g and g.api == "DX11":
                out.append(("step", "on d3d11 the upscaler is FSR on D3D12 - leave it, dlss cannot be the upscaler "
                                    "on this route"))
            out.append(("note", "set the game's dlss quality mode as you like - it still applies"))
        elif route == dlss.RENODX:
            out += [("note", "reshade's overlay will say 'no .fx files found' - normal on this route"),
                    ("step", f"press {key} to open reshade, then the RenoDX DLSS tab"),
                    ("step", "neural rendering is enabled; the tab shows its status and lets you tune it"),
                    ("step", "turn OFF the game's own MSAA/SSAA")]
        elif route == dlss.REMIX:
            out += [("note", "there is no reshade here and Home does nothing - everything lives in the remix menu"),
                    ("step", "press Alt+X in game, then 'Developer Settings Menu'"),
                    ("step", "open the Post-Processing tab and tick 'Enable Neural Uplift (DLSS-NR)'"),
                    ("step", "style, intensity and the structure sliders are right under it"),
                    ("note", "leave the game's own dlss and ray reconstruction as they are")]
        elif route == dlss.STANDALONE:
            out += [("step", "in the game turn OFF its own DLSS, frame generation and anti-aliasing - this add-on "
                             "brings all three"),
                    ("step", "it shows the result in its own window on top; set resolution and display mode "
                             "BEFORE starting"),
                    ("step", f"press {key} for reshade, then the 'Standalone DLSS-NR + SR' tab"),
                    ("step", "F10 flips between the processed and the original picture"),
                    ("note", "a lower in-game resolution than your monitor = DLSS super resolution; same "
                             "resolution = DLAA")]
        elif route == dlss.UPLIFT:
            out += [("step", f"press {key} to open reshade, then the GITC Uplift tab"),
                    ("step", "tick Enable - the card at the top of the tab says whether it is working"),
                    ("step", "NR stage: Present works in every game; After DLSS runs before the hud in "
                             "64-bit d3d11/d3d12/vulkan games that use dlss"),
                    ("note", "resolution and pass count in the same tab are the fps levers")]
        elif route == dlss.FOVEATED:
            out += [("note", "no reshade here - CheekyFoveatedDLSS has its own loader"),
                    ("step", "turn the game's own DLSS ON - it runs at full cost only in the centre"),
                    ("step", "press F8 for CheekyFoveatedDLSS's own menu")]
        elif route == dlss.UPSTREAM:
            out += [("note", "reshade's overlay will say 'no .fx files found' - normal on this route"),
                    ("step", "keep the game's own DLSS ON - the network runs before it"),
                    ("step", f"press {key} to open reshade, then the 'NR Pre-Upscale' tab"),
                    ("step", "using DLSS Frame Generation? set cadence to Quality (every frame)"),
                    ("step", "turn OFF the game's own MSAA/SSAA")]
        elif route == dlss.AMD:
            sup = self.support
            sub = amdnr.sub_route(g.api if g else "", g.bitness if g else None,
                                  bool(getattr(sup, "native_dlss", False)), str(getattr(sup, "upscaler", "") or ""))
            if sub == amdnr.SUB_OPTI:
                out += [("step", "turn DLSS, FSR or XeSS on in the game's own settings - DLSSNR-AMD runs as an "
                                 "OptiScaler plugin on that pass"),
                        ("step", "press End for NR Control: every NR setting is there"),
                        ("note", "Insert opens OptiScaler's own menu - upscaling and frame generation only")]
            else:
                out += [("step", f"press {key} to open reshade, then its Add-ons page - DLSSNR-AMD's settings "
                                 f"are there"),
                        ("note", f"the same settings are in {amdnr.INI} in the game folder")]
            out.append(("note", "Radeon RX 7000 and 700M/800M graphics run NR only with ACO Mode on - "
                                + ("NR Control" if sub == amdnr.SUB_OPTI else "the Add-ons page") + " has it"))
            out.append(("note", f"its log is {amdnr.LOG} in the game folder"))
        elif route in (dlss.NATIVE, dlss.BRIDGE):
            out += [("note", "reshade's overlay will say 'no .fx files found' - normal on this route"),
                    ("step", f"press {key} to open reshade, then the DLSS 5 tab"),
                    ("step", "turn on neural rendering there (F5 toggles it in the 4.6+ builds)"),
                    ("step", "keep the game's dlss ON - the add-on hooks it"),
                    ("step", "turn OFF the game's own MSAA/SSAA")]
        else:
            out.append(("step", f"press {key} to open reshade"))
            p = reshade_ini.PROVIDERS.get(s.get("provider", 3), reshade_ini.PROVIDERS[3])
            if s.get("provider") == reshade_ini.BUILTIN:
                out.append(("step", "switch on DLSS 5 Feed in reshade's list - its motion vectors are built in, nothing else to enable"))
            else:
                out.append(("step", f"tick '{p[0]}' and 'DLSS 5 Feed', provider ABOVE the feed" if p[1]
                            else "put your provider's technique ABOVE DLSS 5 Feed"))
            if g and g.bitness == 32:
                out.append(("step", "turn on neural rendering in the DLSS 5 page of this overlay - it drives the "
                                    "64-bit helper for you"))
                out.append(("warn", "do NOT alt-tab to the helper's own window while playing - it minimizes the "
                                    "game and DLSS is rebuilt every time"))
            else:
                out.append(("step", "turn on neural rendering in the DLSS 5 panel"))
            # feeder 2.0.0: its own menu, the same in every mode
            ftag = str(s.get("feeder") or "stable")
            if ftag in ("stable", "pre") or (
                    ftag.startswith("v") and sources.feeder_key(ftag) >= sources.feeder_key("v2.0.0")):
                out.append(("note", "alt+c in the game opens the feeder's own menu: the neural "
                                    "settings, its cost per frame and the motion vectors in use"))
            out.append(("step", "turn OFF the game's own MSAA/SSAA"))
            out.append(("warn", "play BORDERLESS or true fullscreen at your display's own resolution - a bordered "
                                "window presents a few pixels short and the result never lands (Bayonetta)"))
            out.append(("step", "NVIDIA Smooth Motion and this feeder do not mix - turn it off for this game"))
        if route != dlss.REMIX and "default" in self.overlay_key():
            out.append(("note", "no such key on your keyboard? change 'overlay key' in settings"))
        out.append(("warn", "set your resolution BEFORE enabling neural rendering, and use borderless"))
        if self.settings.get("dxvk"):
            out.append(("warn", "dxvk: the game renders on vulkan now - set it to borderless/windowed first, "
                                "then enable neural rendering"))
        if self.sm is not None and self.sm < 89:
            out.append(("warn", "RTX 20/30: the pass is heavy on your card - lower the work area or turn v-sync "
                                "off if the drop is too much"))
        return out


# A shared result's settings (community.SET_KEYS), named in the consent
# question before anything opens
SHARED_SET_NAMES = {"fg": "frame generation", "mv": "motion vectors", "nr": "NR build", "ob": "OptiScaler build",
                    "pa": "passes", "pr": "preset", "st": "style", "wa": "work area"}


_CODE_KEYS = {setcode.NOT_A_CODE: "code.not_a_code", setcode.NEWER: "code.newer", setcode.TYPO: "code.typo",
              setcode.NO_ROUTE: "code.no_route", setcode.OUT_OF_RANGE: "code.out_of_range"}


def _code_error(text: str) -> str:
    """setcode's sentence in the window's language."""
    key = _CODE_KEYS.get(text)
    return i18n.t(key) if key else text


def _int_or(v, default: int) -> int:
    """A whole number setting (not a bool), or `default`."""
    return v if isinstance(v, int) and not isinstance(v, bool) else default


def _fov_of(s) -> dict:
    """Options.fov from the foveated rows: CheekyFoveatedDLSS.ini keys, a row
    on auto left out (the component's own value)."""
    out = {}
    sc = _int_or(s.get("fov_scale"), -1)
    if 10 <= sc <= 100:
        out["NrWorkingScale"] = sc / 100
    p = _int_or(s.get("fov_preset"), -1)
    if 0 <= p <= 7:
        out["NrPreset"] = p
    n = _int_or(s.get("fov_passes"), -1)
    if 1 <= n <= 3:
        out["NrPasses"] = n
    out["NrFoveated"] = bool(s.get("fov_foveated", True))
    return out


def _fov_settings(fov: dict) -> dict:
    """The foveated rows from an install's Options.fov (a record a person can
    edit: every key checked against its range)."""
    def num(v):
        return isinstance(v, (int, float)) and not isinstance(v, bool)
    sc, p, n, f = (fov.get(k) for k in ("NrWorkingScale", "NrPreset", "NrPasses", "NrFoveated"))
    # half away from zero, as the Rust twin rounds (round() would take 12.5 to 12)
    return {"fov_scale": int(math.floor(sc * 100 + 0.5)) if num(sc) and 0.1 <= sc <= 1.0 else -1,
            "fov_preset": p if isinstance(p, int) and not isinstance(p, bool) and 0 <= p <= 7 else -1,
            "fov_passes": n if isinstance(n, int) and not isinstance(n, bool) and 1 <= n <= 3 else -1,
            "fov_foveated": bool(f) if isinstance(f, (bool, int)) else True}


def _dial(v) -> int:
    """A look dial as Options carries it: 0-100, or -1 for the component's own."""
    v = _int_or(v, -1)
    return v if 0 <= v <= 100 else -1


def slugify(text: str) -> str:
    """The compatibility site's address for a name (compat_page.slugify)."""
    import re
    import unicodedata
    t = unicodedata.normalize("NFKD", str(text or "")).encode("ascii", "ignore").decode()
    return "-".join(re.findall(r"[a-z0-9]+", t.lower()))[:60].strip("-")


def _api_label(api: str) -> str:
    return {"DX8": "DirectX 8", "DX9": "DirectX 9", "DX10": "DirectX 10", "DX11": "DirectX 11", "DX12": "DirectX 12"}.get(api, api)


def _route_rows(entry) -> list[tuple[str, int, int]] | None:
    """(route, worked, reports) from a compatibility entry, most reports first."""
    if not entry:
        return None
    rows = []
    try:
        routes = entry.get("routes") if isinstance(entry, dict) else None
        if isinstance(routes, dict):
            for r, v in routes.items():
                if isinstance(v, dict):
                    ok = int(v.get("worked", 0) or 0)
                    n = ok + int(v.get("failed", 0) or 0)
                    if n:
                        rows.append((r, ok, n))
    except Exception:
        return None
    rows.sort(key=lambda x: (-x[1], -x[2]))
    return rows or None
