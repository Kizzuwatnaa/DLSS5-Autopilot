"""What a driver update did to the routes already installed.

A new NVIDIA driver is the one change on the PC that moves every installed
game at once: 616.64 ran the feeder in 4 of 18 shared results, against 103
of 197 across every driver, and the person who updated found out from a
game that stopped drawing. On the first start after the version changes,
each installed game's route is looked up in the shared results for the new
driver, and only a clear finding (community.driver_bad) is said.
"""
from __future__ import annotations

from pathlib import Path
from types import SimpleNamespace

from . import community, gpu, prefs, sources

# The driver seen at the last start, as gpu.driver_version() gave it.
PREF_KEY = "last_driver"


def driver_change_notes(old: str, new: str, installs: list[dict],
                        data: dict) -> list[str]:
    """The lines to show once after the driver went from `old` to `new`.

    `installs` holds one record per installed game (see installed()):
    name, exe, route, klass, renodx (the renodx-dlss5 build recorded in
    the install, or "") and offer (the routes the game is offered, or None
    when they were not worked out). [] when nothing changed or nothing is
    known about the new driver.
    """
    if not old or not new or old == new:
        return []
    out: list[str] = []
    pin, low = sources.DRIVER_FAULT_RENODX_PIN, sources.DRIVER_FAULT_MIN
    if gpu.driver_at_least(low, new):
        # The installer pins the add-on only at install time: a folder set
        # up on an older driver still carries the build that faults here.
        stale = [r["name"] for r in installs
                 if r.get("renodx") and r["renodx"] != pin]
        head = (f"Driver {new} is one of the {low}+ drivers, where renodx-dlss5 builds "
                f"after {pin} fault inside the driver on every evaluate")
        if stale:
            out.append(f"{head}. Installed with another build: "
                       f"{', '.join(stale)}. With 'dlss5 add-on' on auto, "
                       f"install again puts {pin} in.")
        elif not gpu.driver_at_least(low, old):
            out.append(f"{head}: installs from now on take {pin}.")
    every = (community.totals(data) or {}).get("routes") or {}
    on_new = community._table(data, "by_driver", new)
    for r in installs:
        route = r.get("route") or ""
        if not community.driver_bad(data, new, route):
            continue
        w, n = community.rate(on_new.get(route))
        w2, n2 = community.rate(every.get(route))
        line = (f"{r['name']}: the {community.route_name(route)} route worked "
                f"in {w} of {n} shared results on {new}, against {w2} of "
                f"{n2} on every driver.")
        offer = r.get("offer")
        if offer:
            exe = r.get("exe") or ""
            game = SimpleNamespace(exe=Path(exe) if exe else None)
            ranked = community.rank_routes(data, game, list(offer),
                                           r.get("klass") or "", new)
            top, why = ranked[0] if ranked else ("", "")
            # Only a route with results behind it: an untried one is never
            # put forward on the tool's say-so.
            if top and top != route and why:
                line += (f" The {community.route_name(top)} route ranks first "
                         f"for this game on this driver ({why}): pick it in "
                         f"the route dropdown and install again.")
        out.append(line)
    return out


def _offer(root: Path, game, api: str, bitness) -> list[str] | None:
    from . import dlss
    folder = game.folder if game is not None else root
    try:
        return list(dlss.detect(root, folder, api, bitness).options)
    except Exception:
        return None


def installed(games=None, data: dict | None = None,
              driver: str = "") -> list[dict]:
    """One record per folder the tool has set up, from its install record.

    `games` (the library's Game objects) gives the names people know; a
    folder no game points at is named by its executable. The offered
    routes are worked out (a folder walk) only for a route the shared
    results speak against on `driver`.
    """
    from . import installer
    by_dir = {}
    for g in games or []:
        try:
            by_dir.setdefault(str(g.install_dir).lower(), g)
        except Exception:
            continue
    out = []
    for folder in prefs.installs():
        root = Path(folder)
        try:
            rec = installer._previous_manifest(root)
            route = installer._previous_route(root)
        except Exception:
            continue
        if not isinstance(rec, dict) or not isinstance(route, str) or not route:
            continue
        g = by_dir.get(str(root).lower())
        exe = rec.get("exe") if isinstance(rec.get("exe"), str) else ""
        if g is not None and isinstance(g.name, str) and g.name:
            name = g.name
        else:
            name = Path(exe).stem if exe else root.name
        api = rec.get("api") if isinstance(rec.get("api"), str) else ""
        bits = rec.get("bitness")
        bits = bits if type(bits) is int and abs(bits) < 2 ** 31 else None
        up = rec.get("upscaler") if isinstance(rec.get("upscaler"), str) else ""
        comps = rec.get("components") if isinstance(rec.get("components"), dict) else {}
        renodx = comps.get("renodx") if isinstance(comps.get("renodx"), str) else ""
        offer = None
        if data and community.driver_bad(data, driver, route):
            offer = _offer(root, g, api, bits)
        out.append({"name": name, "exe": exe, "route": route,
                    "klass": community.game_class(api, bool(rec.get("native_dlss")), up),
                    "renodx": renodx, "offer": offer})
    return out


def check_driver_change(games=None, data: dict | None = None,
                        driver: str | None = None) -> list[str]:
    """driver_change_notes for this start, and the driver remembered.

    The first start ever only records the driver. A start that fails to
    read the records says nothing and records nothing, so the next one
    tries again.
    """
    new = gpu.driver_version() if driver is None else driver
    new = new if isinstance(new, str) else ""
    old = prefs.get(PREF_KEY)
    old = old if isinstance(old, str) else ""
    if not new or new == old:
        return []
    if data is None:
        data = community.cached()
    if old and not data:
        # No shared results to read yet (first fetch not done, offline):
        # the note for this change cannot be written, and recording the
        # driver now would lose it for good. The next start tries again.
        return []
    try:
        notes = (driver_change_notes(old, new, installed(games, data, new), data)
                 if old else [])
    except Exception:
        return []
    prefs.set_(PREF_KEY, new)
    return notes
