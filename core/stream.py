"""Play it on a Steam Deck by streaming: the game runs on this PC with DLSS 5
and Sunshine or Apollo streams it to Moonlight on the Deck.

A side path beside native Deck support (_research/LINUX-DECK.md 3b): the
Deck only decodes video, so every route works as it does on the desktop.
Untested with DLSS 5 here; nothing in the routes depends on it.

apps.json is written by another program (Sunshine's web UI rewrites it with
nlohmann::json, Apollo migrates it and adds a "uuid" to every app), so it is
foreign input: parsed defensively, unknown fields and order kept, entries we
did not create never touched (dlss5-foreign-writers, #69). Ours carry the
MARK field. Both servers read an app by named keys only - Sunshine through
boost property_tree get_optional, Apollo through nlohmann value()/contains()
- so an unknown key is ignored, and the web UI's save moves every other app
over whole. If someone edits our entry in the web UI and the mark is lost,
the entry is theirs from then on and remove_game() leaves it alone.
"""
from __future__ import annotations

import os
import re
import shutil
import time
import uuid as _uuid
from dataclasses import dataclass, field

MARK = "x-dlss5-autopilot"
WEB_UI = "https://localhost:47990"
# (kind, Windows service name): the services install-service.bat creates
SERVERS = (("Sunshine", "SunshineService"), ("Apollo", "ApolloService"))
EXES = ("sunshine.exe", "apollo.exe")   # Apollo kept Sunshine's binary name
BACKUP = ".dlss5-backup-"
_BOM = b"\xef\xbb\xbf"
_MAX_DEPTH = 64     # deeper than any real apps.json; json.dumps(indent=4) recurses in Python


@dataclass
class Server:
    kind: str           # "Sunshine" / "Apollo"
    folder: str         # install folder
    exe: str            # "" when no sunshine.exe / apollo.exe is there
    config: str         # <folder>\config (Sunshine's appdata() on Windows)
    apps: str           # apps.json, sunshine.conf's file_apps honoured
    conf: str           # sunshine.conf, "" when absent
    version: str        # the exe's file version, "" when unknown
    service: bool       # the folder came from the Windows service
    running: bool

    @property
    def apps_ok(self) -> bool:
        return os.path.isfile(self.apps)


@dataclass
class Change:
    ok: bool
    action: str         # added updated removed unchanged exists absent refused admin
    message: str
    backup: str = ""
    steps: list[str] = field(default_factory=list)


# ---------------------------------------------------------------- detect

def conf_value(text: str, key: str) -> str:
    """A sunshine.conf value as Sunshine's parse_config reads it: "name = value",
    '#' starts a comment, the FIRST occurrence wins (try_emplace)."""
    for line in text.split("\n"):
        line = line.rstrip("\r").lstrip(" \t\r\v\f")
        line = line.split("#", 1)[0].rstrip(" \t\r\v\f")
        eq = line.find("=")
        if eq <= 0:
            continue
        name, val = line[:eq].rstrip(" \t"), line[eq + 1:].lstrip(" \t")
        if val and name == key:
            return val
    return ""


def _service_dir(svc: str) -> str:
    """Install folder from the service's ImagePath (<folder>\\tools\\sunshinesvc.exe)."""
    try:
        import winreg
        with winreg.OpenKey(winreg.HKEY_LOCAL_MACHINE,
                            rf"SYSTEM\CurrentControlSet\Services\{svc}") as k:
            img = str(winreg.QueryValueEx(k, "ImagePath")[0])
    except (OSError, ImportError):
        return ""
    return service_folder(img)


def service_folder(image_path: str) -> str:
    img = image_path.strip()
    if img.startswith('"'):
        img = img[1:].split('"', 1)[0]
    else:
        low = img.lower()
        cut = low.find(".exe")
        img = img[:cut + 4] if cut >= 0 else img
    d = os.path.dirname(img)
    if os.path.basename(d).lower() == "tools":
        d = os.path.dirname(d)
    return d


def _running() -> list[str]:
    from . import watch
    return [p.path.lower() for p in watch.procs() if p.path]


def detect(services: dict | None = None, running: list[str] | None = None) -> list[Server]:
    """Every Sunshine/Apollo install: the service's folder first, then
    %ProgramFiles%\\<kind>. `services` maps kind -> folder ("" for none)."""
    if services is None:
        services = {kind: _service_dir(svc) for kind, svc in SERVERS}
    if running is None:
        running = _running()
    run = {p.lower() for p in running}
    pf = os.environ.get("ProgramFiles", "")
    seen: set[str] = set()
    out: list[Server] = []
    cands = [(k, services.get(k, ""), True) for k, _ in SERVERS]
    cands += [(k, os.path.join(pf, k) if pf else "", False) for k, _ in SERVERS]
    for kind, folder, svc in cands:
        if not folder or folder.lower() in seen:
            continue
        exe = next((os.path.join(folder, e) for e in EXES
                    if os.path.isfile(os.path.join(folder, e))), "")
        config = os.path.join(folder, "config")
        if not exe and not os.path.isdir(config):
            continue
        seen.add(folder.lower())
        conf = os.path.join(config, "sunshine.conf")
        apps = os.path.join(config, "apps.json")
        if os.path.isfile(conf):
            try:
                with open(conf, "rb") as f:
                    fa = conf_value(f.read().decode("utf-8", "replace"), "file_apps")
            except OSError:
                fa = ""
            if fa:
                apps = os.path.join(config, fa)
        else:
            conf = ""
        version = ""
        if exe:
            from . import pe
            version = pe.file_version(exe)
        out.append(Server(kind, folder, exe, config, apps, conf, version, svc,
                          bool(exe) and exe.lower() in run))
    return out


# ------------------------------------------------------------- the entry

def steam_appid(game) -> str:
    """The Steam appid of a game in <library>\\steamapps\\common\\<dir>, "" otherwise."""
    folder = str(game.folder)
    common = os.path.dirname(folder)
    apps = os.path.dirname(common)
    if (os.path.basename(common).lower() != "common"
            or os.path.basename(apps).lower() != "steamapps"):
        return ""
    want = os.path.basename(folder).lower()
    try:
        names = sorted(os.listdir(apps), key=str.lower)
    except OSError:
        return ""
    for n in names:
        low = n.lower()
        if not (low.startswith("appmanifest_") and low.endswith(".acf")):
            continue
        try:
            with open(os.path.join(apps, n), "rb") as f:
                t = f.read().decode("utf-8", "replace")
        except OSError:
            continue
        d = re.search(r'"installdir"\s*"([^"]+)"', t)
        a = re.search(r'"appid"\s*"([0-9]+)"', t)
        if d and a and d.group(1).lower() == want:
            return a.group(1)
    return ""


def game_key(game) -> str:
    return str(game.folder)


def plan_add_game(game, appid: str = "", uuid: str = "", args: str = "") -> dict | None:
    """The apps.json entry for this game, or None when there is nothing to
    start (no exe, no appid). Pure: reads nothing. `args` are the game's
    launch arguments (prefs.launch_args), on the command line it starts."""
    exe = str(game.exe) if game.exe else ""
    entry: dict = {"name": str(game.name)}
    if appid:
        # Steam starts the game, so its own launch options and overlay apply
        # ('add to Steam' puts this tool's arguments there)
        entry["detached"] = [f"steam://rungameid/{appid}"]
    elif exe:
        entry["cmd"] = f'"{exe}"' + (f" {args}" if args else "")
        entry["working-dir"] = os.path.dirname(exe)
    else:
        return None
    entry[MARK] = game_key(game)
    if uuid:
        entry["uuid"] = uuid
    return entry


def _hand_steps(entry: dict) -> list[str]:
    steps = [f"Open {WEB_UI}, then Applications, then Add New.",
             f"Application Name: {entry['name']}"]
    if "detached" in entry:
        steps.append(f"Detached Commands: {entry['detached'][0]}")
    else:
        steps += [f"Command: {entry['cmd']}", f"Working Directory: {entry['working-dir']}"]
    steps.append("Save. Moonlight shows it the next time it loads the app list.")
    return steps


# ------------------------------------------------------------- apps.json

def _dup_check(pairs):
    seen = set()
    for k, _ in pairs:
        if k in seen:
            raise ValueError("duplicate key")
        seen.add(k)
    return dict(pairs)


def _depth(v) -> int:
    best, stack = 0, [(v, 1)]
    while stack:
        x, d = stack.pop()
        if isinstance(x, (dict, list)):
            best = max(best, d)
            stack += [(y, d + 1) for y in (x.values() if isinstance(x, dict) else x)]
    return best


def _load(path: str, kind: str):
    """(raw bytes, doc, None) or (None, None, refusal)."""
    import json
    name = os.path.basename(path)
    if not os.path.isfile(path):
        return None, None, Change(False, "refused", f"{name} was not found at {path}. "
                                  f"Start {kind} once; it writes the file on its first start.")
    try:
        with open(path, "rb") as f:
            raw = f.read()
    except OSError:
        return None, None, Change(False, "refused", f"Could not read {path}.")
    body = raw[len(_BOM):] if raw.startswith(_BOM) else raw
    try:
        doc = json.loads(body.decode("utf-8"), object_pairs_hook=_dup_check)
    except (UnicodeDecodeError, ValueError, RecursionError):
        return None, None, Change(False, "refused", f"{path} is not JSON this tool can read "
                                  "safely (broken, not UTF-8, or a key written twice). "
                                  "Left as it is.")
    if (not isinstance(doc, dict) or not isinstance(doc.get("apps"), list)
            or _depth(doc) > _MAX_DEPTH):
        return None, None, Change(False, "refused", f"{path} has no \"apps\" list where "
                                  "Sunshine keeps it. Left as it is.")
    return raw, doc, None


def _dump(raw: bytes, doc: dict) -> bytes | None:
    import json
    text = json.dumps(doc, indent=4, ensure_ascii=False)
    if b"\r\n" in raw:
        text = text.replace("\n", "\r\n")
    try:
        out = text.encode("utf-8")
    except UnicodeEncodeError:
        return None
    return (_BOM + out) if raw.startswith(_BOM) else out


def _writable(path: str) -> str:
    """"" when this account can replace path; "admin" / "other" when not.
    Runs before any write (#79's lesson: refuse before the first write)."""
    try:
        with open(path, "r+b"):
            pass
        # not tempfile: on a write-denied folder it retries 10000 names
        # (over 120 s, measured for the installer) and then says "exists"
        probe = os.path.join(os.path.dirname(path), ".dlss5-autopilot-write-test")
        with open(probe, "wb") as f:
            f.write(b"x")
    except PermissionError:
        return "admin"
    except OSError:
        return "other"
    try:
        os.remove(probe)
    except OSError:
        pass
    return ""


def _stamp() -> str:
    return time.strftime("%Y%m%d-%H%M%S")


def _commit(server: Server, raw: bytes, new: bytes, action: str, what: str,
            entry: dict | None, now: str) -> Change:
    path = server.apps
    w = _writable(path)
    if w == "admin":
        steps = ["Run DLSS5-Autopilot as administrator once and try again, or:"]
        steps += _hand_steps(entry) if entry else [
            f"Open {WEB_UI}, then Applications, and delete the entry by hand."]
        return Change(False, "admin", f"Windows lets only an administrator change {path}.",
                      steps=steps)
    if w:
        return Change(False, "refused", f"{path} cannot be written now. Nothing was changed.")
    # One backup, the first: the list as it was before this tool ever
    # changed it. A copy per add/remove piled up without limit, and every
    # later one holds this tool's own entries anyway.
    kept = _first_backup(path)
    backup = kept or f"{path}{BACKUP}{now}"
    n = 1
    while not kept and os.path.lexists(backup):
        n += 1
        backup = f"{path}{BACKUP}{now}-{n}"
    tmp = path + ".dlss5-tmp"
    try:
        if not kept:
            shutil.copy2(path, backup)
        with open(tmp, "wb") as f:
            f.write(new)
        os.replace(tmp, path)
    except OSError:
        try:
            os.remove(tmp)
        except OSError:
            pass
        return Change(False, "refused", f"Could not write {path}. It was not changed.",
                      backup=backup if os.path.isfile(backup) else "")
    if kept:
        return Change(True, action, f"{what} {server.kind}'s app list. The list from "
                      f"before this tool first changed it is kept as "
                      f"{os.path.basename(backup)}.", backup=backup)
    return Change(True, action, f"{what} {server.kind}'s app list. The old list is "
                  f"saved as {os.path.basename(backup)}.", backup=backup)


def _first_backup(path: str) -> str:
    """The backup an earlier change made of this apps.json, "" for none."""
    folder, want = os.path.dirname(path), os.path.basename(path) + BACKUP
    try:
        names = sorted(n for n in os.listdir(folder) if n.startswith(want))
    except OSError:
        return ""
    for n in names:
        p = os.path.join(folder, n)
        if os.path.isfile(p):
            return p
    return ""


def _ours(app, key: str) -> bool:
    return isinstance(app, dict) and app.get(MARK) == key


def add_game(game, server: Server, now: str = "", uuid: str = "",
             args: str | None = None) -> Change:
    """Add (or refresh) this game's entry in server's apps.json. `args`
    None reads the game's launch arguments (prefs.launch_args)."""
    if args is None:
        try:
            from . import prefs
            args = prefs.launch_args(game.install_dir)
        except Exception:
            args = ""
        args = args if isinstance(args, str) else ""
    raw, doc, refusal = _load(server.apps, server.kind)
    if refusal:
        return refusal
    apps = doc["apps"]
    # Apollo refuses an app without "uuid" and re-migrates the whole list
    apollo = server.kind == "Apollo" or (isinstance(doc.get("version"), int)
                                         and not isinstance(doc.get("version"), bool)
                                         and doc["version"] >= 2)
    key = game_key(game)
    mine = [i for i, a in enumerate(apps) if _ours(a, key)]
    if apollo:
        old = apps[mine[0]].get("uuid") if mine else None
        uuid = old if isinstance(old, str) and old else (uuid or str(_uuid.uuid4()).upper())
    else:
        uuid = ""
    entry = plan_add_game(game, steam_appid(game), uuid, args)
    if entry is None:
        return Change(False, "refused", "This game has no executable to start.")
    if not mine:
        for a in apps:
            if isinstance(a, dict) and a.get("name") == entry["name"]:
                return Change(True, "exists", f"{server.kind} already has an app named "
                              f"\"{entry['name']}\". Left as it is.")
    if mine:
        old = apps[mine[0]]
        merged = dict(old)
        for k in ("cmd", "working-dir", "detached"):
            if k not in entry:
                merged.pop(k, None)
        merged.update(entry)
        apps[mine[0]] = merged
        for i in reversed(mine[1:]):
            del apps[i]
        action, what = "updated", "Updated the entry in"
    else:
        apps.append(entry)
        action, what = "added", "Added the game to"
    new = _dump(raw, doc)
    if new is None:
        return Change(False, "refused", f"{server.apps} holds text that cannot be written "
                      "back unchanged. Left as it is.")
    if new == raw:
        return Change(True, "unchanged", "The entry is already there.")
    return _commit(server, raw, new, action, what, entry, now or _stamp())


def remove_game(game, server: Server, now: str = "") -> Change:
    """Take out the entries this tool made for this game; nothing else."""
    raw, doc, refusal = _load(server.apps, server.kind)
    if refusal:
        return refusal
    key = game_key(game)
    keep = [a for a in doc["apps"] if not _ours(a, key)]
    if len(keep) == len(doc["apps"]):
        return Change(True, "absent", "There is no entry from this tool to remove.")
    doc["apps"] = keep
    new = _dump(raw, doc)
    if new is None:
        return Change(False, "refused", f"{server.apps} holds text that cannot be written "
                      "back unchanged. Left as it is.")
    return _commit(server, raw, new, "removed", "Removed the game from", None, now or _stamp())


# ----------------------------------------------------------------- notes

def notes(server: Server | None = None) -> list[str]:
    """The Deck-side steps, in order."""
    kind = server.kind if server else "Sunshine"
    out = []
    if server is None:
        out.append("Install Sunshine (LizardByte) or Apollo on this PC. Apollo can make a "
                   "virtual screen the size of the Deck's.")
    elif not server.running:
        out.append(f"Start {kind}.")
    out += [
        "On the Deck: Desktop Mode, Discover, install Moonlight.",
        f"Open Moonlight and pick this PC. Type the PIN Moonlight shows into {WEB_UI}, PIN page.",
        "In Moonlight's settings: 1280x800 at 60 or 90 FPS, HEVC.",
    ]
    if kind == "Apollo":
        out.append("Apollo makes a virtual screen at exactly 1280x800, which DLSS 5 needs: "
                   "the routes use the exact screen size.")
    else:
        out.append("The game runs at this PC's screen size. DLSS 5 needs the exact screen "
                   "size; an odd or bordered size can stop the feed. Apollo's virtual screen "
                   "gives a true 1280x800.")
    out.append("Not tested with DLSS 5 yet.")
    return out
