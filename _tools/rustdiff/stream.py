r"""core/stream.py against the port: sunshine.conf's file_apps, the service's
ImagePath, detect() over fake install folders, the Steam appid from a
library's manifests, the apps.json entry, and add/remove over apps.json in
every shape another program could leave (BOM, CRLF, a key written twice,
broken, not UTF-8, lone surrogates, deep, NaN, big numbers, foreign
entries, Apollo's uuid, read-only) - each in its own side folder, the
written bytes compared. One detect() reads this machine's registry and
process list (read only).
"""
from __future__ import annotations

import dataclasses
import json
import os
from pathlib import Path

from core import stream as S
from core.games import Game

from .games import side_answer


def _game(req: dict) -> Game:
    g = Game(name=req.get("name", ""), folder=Path(req.get("folder", "")))
    g.exe = Path(req["exe"]) if isinstance(req.get("exe"), str) else None
    return g


def _server(d: dict) -> S.Server:
    return S.Server(**{f.name: d.get(f.name, False if f.type in ("bool",) else "")
                       for f in dataclasses.fields(S.Server)})


def _sj(s: S.Server) -> dict:
    return dict(dataclasses.asdict(s), apps_ok=s.apps_ok)


def _answer(req: dict):
    op = req["op"]
    if op == "conf_value":
        return S.conf_value(req["text"], req["key"])
    if op == "service_folder":
        return S.service_folder(req["img"])
    if op == "plan":
        return S.plan_add_game(_game(req), req.get("appid", ""), req.get("uuid", ""), req.get("args", ""))
    if op == "notes":
        return S.notes(_server(req["server"]) if req.get("server") else None)
    if op == "detect":
        sv = req.get("services")
        return [_sj(x) for x in S.detect(None if sv is None else dict((a, b) for a, b in sv),
                                          req.get("running"))]
    if op == "steam_appid":
        return S.steam_appid(_game(req))
    if op == "add":
        return dataclasses.asdict(S.add_game(_game(req), _server(req["server"]),
                                             now=req.get("now", ""), uuid=req.get("uuid", ""),
                                             args=req.get("args")))
    if op == "remove":
        return dataclasses.asdict(S.remove_game(_game(req), _server(req["server"]), now=req.get("now", "")))
    raise AssertionError(op)


def py_answer(req: dict):
    if "dir" not in req:
        return {"ok": _answer(req)}

    def go(r):
        old = {k: os.environ.get(k) for k in (r.get("env") or {})}
        for k, v in (r.get("env") or {}).items():
            if v is None:
                os.environ.pop(k, None)
            else:
                os.environ[k] = v
        try:
            return {"ok": _answer(r)}
        finally:
            for k, v in reversed(list(old.items())):
                if v is None:
                    os.environ.pop(k, None)
                else:
                    os.environ[k] = v
    out = side_answer(req, go)
    # apps.json holds the side folder JSON-escaped (doubled backslashes)
    root = str(Path(req["dir"]) / "py")
    esc = root.replace("\\", "\\\\").encode("utf-8").hex()
    return json.loads(json.dumps(out).replace(esc, "{side}".encode("utf-8").hex()))


def T(s: str) -> str:
    return "TEXT:" + s


def H(b: bytes) -> str:
    return b.hex()


SUN = json.dumps({"env": {"PATH": "$(PATH);$(ProgramFiles(x86))\\Steam"}, "apps": [
    {"name": "Desktop", "image-path": "desktop.png", "zz-unknown": [1, {"a": None}]},
    {"name": "Steam Big Picture", "detached": ["steam://open/bigpicture"], "image-path": "steam.png"}]},
    indent=4)
APOLLO = json.dumps({"version": 2, "env": {}, "apps": [
    {"name": "Desktop", "uuid": "8E2F0C1A-0000-4000-8000-000000000001", "virtual-display": True}]}, indent=4)

APPS_SHAPES = [
    ("sun", T(SUN)),
    ("apollo", T(APOLLO)),
    ("bom", H(b"\xef\xbb\xbf" + SUN.encode())),
    ("crlf", T(SUN.replace("\n", "\r\n"))),
    ("bomcrlf", H(b"\xef\xbb\xbf" + SUN.replace("\n", "\r\n").encode())),
    ("compact", T(json.dumps(json.loads(SUN)))),
    ("empty-apps", T('{"env": {}, "apps": []}')),
    ("no-env", T('{"apps": [{"name": "X"}]}')),
    ("dup-top", T('{"apps": [], "apps": []}')),
    ("dup-inner", T('{"apps": [{"name": "a", "name": "b"}]}')),
    ("dup-escaped", T('{"apps": [{"n\\u0061me": "a", "name": "b"}]}')),
    ("dup-pair", T('{"apps": [{"\\ud83d\\ude00": 1, "\U0001F600": 2}]}')),
    ("not-dup-string", T('{"apps": [{"name": "{\\"a\\":1,\\"a\\":2}"}], "x": "a"}')),
    ("broken", T('{"apps": [')),
    ("empty", T("")),
    ("not-utf8", H(b'{"apps": ["\xff"]}')),
    ("surrogate-bytes", H(b'{"apps": ["\xed\xa0\x80"]}')),
    ("lone-surrogate", T('{"apps": [{"name": "\\udc80"}]}')),
    ("double-bom", H(b"\xef\xbb\xbf\xef\xbb\xbf" + SUN.encode())),
    ("apps-not-list", T('{"apps": {}}')),
    ("top-list", T('[{"apps": []}]')),
    ("apps-null", T('{"apps": null}')),
    ("deep-ok", T('{"apps": [], "x": ' + "[" * 60 + "]" * 60 + "}")),
    ("deep", T('{"apps": [], "x": ' + "[" * 70 + "]" * 70 + "}")),
    ("very-deep", T('{"apps": [], "x": ' + "[" * 2500 + "]" * 2500 + "}")),
    ("nan-big", T('{"apps": [{"name": "N", "v": NaN, "w": -Infinity, "big": 123456789012345678901234567890, '
                  '"f": 1e5, "g": 1.10, "h": -0.0, "t": true}]}')),
    ("unicode", T(json.dumps({"apps": [{"name": "Caf\u00e9 \u00c7\u0131k", "x": "\u2028\U0001F600"}]},
                             ensure_ascii=False))),
    ("escapes", T('{"apps": [{"name": "a\\/b\\u00e9\\t"}]}')),
    ("non-dict-apps", T('{"apps": [1, "s", null, [], {"name": 5}]}')),
    ("version-str", T('{"version": "2", "apps": []}')),
    ("version-true", T('{"version": true, "apps": []}')),
    ("version-3", T('{"version": 3, "apps": []}')),
    ("version-float", T('{"version": 2.0, "apps": []}')),
    ("version-1", T('{"version": 1, "apps": []}')),
    ("ws-trailing", T(SUN + "\n\n")),
]


def requests(base: Path, games: list[Path]):
    n = 0

    def d():
        nonlocal n
        n += 1
        return str(base / f"r{n}")

    # sunshine.conf
    texts = ["", "file_apps = a.json", "file_apps=a.json", "  file_apps =   b.json  # c", "#file_apps = x",
             "file_apps = \nfile_apps = c", "=x\nfile_apps = d", "file_apps = e\nfile_apps = f",
             "x = 1\r\nfile_apps = g\r\n", "\tfile_apps\t=\tC:\\x\\apps.json", "file_apps # = z",
             "FILE_APPS = h", "file_apps = [a,\nb]", "\x0bfile_apps = v", "file_apps = caf\u00e9.json",
             "file_apps = a#b", "file_apps = \u00a0x", "\u00a0file_apps = y", "file_apps\u3000= z",
             "\r\rfile_apps = r\r\r", "a = b = c\nfile_apps = q = r"]
    for t in texts:
        for k in ("file_apps", "x", "a", ""):
            yield {"op": "conf_value", "text": t, "key": k}

    for img in ['"C:\\Program Files\\Sunshine\\tools\\sunshinesvc.exe"',
                'C:\\Program Files\\Sunshine\\tools\\sunshinesvc.exe',
                'C:\\Program Files\\Sunshine\\tools\\sunshinesvc.exe --flag',
                '  "C:\\Apollo\\TOOLS\\sunshinesvc.exe"  ', '"C:\\a b\\svc.exe" x "y"', '"unterminated',
                "C:\\x\\svc.EXE", "C:\\x\\nofile", "", " ", "svc.exe", "\\\\server\\share\\tools\\s.exe",
                "C:\\\u0130x\\tools\\a.exe", "C:\\a.exe.exe\\b", "\u2003C:\\y\\tools\\s.exe\u2003",
                "C:/fwd/tools/s.exe", "%ProgramFiles%\\Sunshine\\tools\\sunshinesvc.exe", "C:\\tools\\s.exe"]:
        yield {"op": "service_folder", "img": img}

    names = ["Cool Game", "Caf\u00e9 \"Q\"", "\U0001F600", "", "a\\b"]
    exes = [None, "C:\\Games\\Cool\\bin\\cool.exe", "C:\\a b\\x.exe", "x.exe", "C:/f/g.exe"]
    for nm in names:
        for ex in exes:
            for appid in ("", "4242"):
                for uu in ("", "U-1"):
                    yield {"op": "plan", "name": nm, "folder": "C:\\Games\\Cool", "exe": ex, "appid": appid, "uuid": uu}
                    yield {"op": "plan", "name": nm, "folder": "C:\\Games\\Cool", "exe": ex, "appid": appid,
                           "uuid": uu, "args": '-dx12 "a b" C:\\x'}

    srv = {"kind": "Sunshine", "folder": "x", "exe": "", "config": "", "apps": "", "conf": "", "version": "",
           "service": False, "running": False}
    yield {"op": "notes", "server": None}
    for kind in ("Sunshine", "Apollo", "Other"):
        for running in (False, True):
            yield {"op": "notes", "server": dict(srv, kind=kind, running=running)}

    # detect
    layouts = [
        [],
        [["pf/Sunshine/sunshine.exe", T("MZ")], ["pf/Sunshine/config/apps.json", T(SUN)]],
        [["pf/Sunshine/config/", ""]],
        [["pf/Apollo/sunshine.exe", T("MZ")]],
        [["pf/Apollo/apollo.exe", T("MZ")], ["pf/Apollo/config/sunshine.conf", T("file_apps = my.json")]],
        [["pf/Sunshine/sunshine.exe/", ""], ["pf/Sunshine/config/sunshine.conf/", ""]],
        [["pf/Sunshine/readme.txt", T("x")]],
        [["svc/S/sunshine.exe", T("MZ")], ["svc/S/config/sunshine.conf", T("file_apps = C:\\elsewhere\\a.json")]],
        [["svc/S/sunshine.exe", T("MZ")], ["svc/S/config/sunshine.conf", H(b"file_apps = caf\xe9\xff.json")]],
        [["svc/S/sunshine.exe", T("MZ")], ["svc/S/config/sunshine.conf", T("file_apps = \\root.json")]],
        [["svc/S/sunshine.exe", T("MZ")], ["svc/S/config/sunshine.conf", T("file_apps = D:rel.json")]],
        [["svc/S/sunshine.exe", T("MZ")], ["pf/Sunshine/sunshine.exe", T("MZ")]],
    ]
    svcs = [None, [], [["Sunshine", "{side}\\svc\\S"]], [["Apollo", "{side}\\svc\\S"], ["Sunshine", "{side}\\PF\\SUNSHINE"]],
            [["Sunshine", ""], ["Apollo", "{side}\\missing"]], [["Sunshine", "{side}\\pf\\Sunshine"]]]

    runs = [[], ["{side}\\pf\\sunshine\\SUNSHINE.EXE"], ["{side}\\svc\\S\\sunshine.exe", "x"]]
    for lay in layouts:
        for sv in svcs:
            for rn in runs:
                if sv is None and rn:
                    continue
                yield {"op": "detect", "dir": d(), "files": lay, "services": [] if sv is None else sv,
                       "running": rn, "env": {"ProgramFiles": "{side}\\pf"}}
            yield {"op": "detect", "dir": d(), "files": lay, "services": sv or [], "running": [],
                   "env": {"ProgramFiles": None}}
    # this machine: registry, processes and %ProgramFiles%, read only
    yield {"op": "detect", "dir": d(), "services": None, "running": None}

    # Steam appid
    acf = '"AppState"\n{\n\t"appid"\t\t"%s"\n\t"installdir"\t\t"%s"\n}\n'
    libs = [
        [["lib/steamapps/appmanifest_4242.acf", T(acf % ("4242", "Cool Game"))]],
        [["lib/steamapps/appmanifest_4242.acf", T(acf % ("4242", "cool game"))]],
        [["lib/steamapps/appmanifest_1.acf", T(acf % ("1", "Other"))],
         ["lib/steamapps/APPMANIFEST_2.ACF", T(acf % ("2", "Cool Game"))]],
        [["lib/steamapps/appmanifest_9.acf", T('"appid" "x9"\n"installdir" "Cool Game"')]],
        [["lib/steamapps/appmanifest_9.acf", T('"installdir" "Cool Game"')]],
        [["lib/steamapps/appmanifest_9.acf/", ""], ["lib/steamapps/appmanifest_8.acf", T(acf % ("8", "Cool Game"))]],
        [["lib/steamapps/appmanifest_5.acf", H(b'"appid" "5"\n"installdir" "Cool Game\xff"')]],
        [["lib/steamapps/appmanifest_6.acf", T(acf % ("6", "Cool Game")) + T("")[5:]],
         ["lib/steamapps/appmanifest_7.acf", T(acf % ("7", "Cool Game"))]],
        [["lib/steamapps/b.acf", T(acf % ("3", "Cool Game"))]],
        [["lib/steamapps/appmanifest_\u00e9.acf", T(acf % ("11", "Cool Game"))]],
        [["lib/steamapps/appmanifest_10.acf", T('"appid"\u2003"10"\n"installdir"\u00a0"Cool Game"')]],
        [["lib/steamapps/appmanifest_12.acf", T('"appid" "\u0661\u0662"\n"installdir" "Cool Game"')]],
    ]
    for lay in libs:
        for folder in ("{side}\\lib\\steamapps\\common\\Cool Game", "{side}\\lib\\SteamApps\\Common\\COOL GAME",
                       "{side}\\lib\\other\\common\\Cool Game", "{side}\\lib\\steamapps\\common\\Missing"):
            yield {"op": "steam_appid", "dir": d(), "files": lay + [["lib/steamapps/common/Cool Game/", ""]],
                   "name": "Cool Game", "folder": folder}

    # add / remove
    sun = dict(srv, kind="Sunshine", folder="{side}\\S", config="{side}\\S\\config",
               apps="{side}\\S\\config\\apps.json")
    apo = dict(sun, kind="Apollo")
    steam_lib = [["lib/steamapps/appmanifest_4242.acf", T(acf % ("4242", "Cool Game"))],
                 ["lib/steamapps/common/Cool Game/", ""]]
    gms = [
        {"name": "Loose", "folder": "C:\\Games\\Loose", "exe": "C:\\Games\\Loose\\bin\\loose.exe"},
        {"name": "Cool Game", "folder": "{side}\\lib\\steamapps\\common\\Cool Game",
         "exe": "{side}\\lib\\steamapps\\common\\Cool Game\\cool.exe"},
        {"name": "Desktop", "folder": "{side}\\d", "exe": "{side}\\d\\x.exe"},
        {"name": "NoExe", "folder": "{side}\\n"},
        {"name": "Caf\u00e9 \U0001F600", "folder": "{side}\\u", "exe": "{side}\\u\\\u00e9.exe"},
    ]
    for label, data in APPS_SHAPES:
        for sv in (sun, apo):
            for g in gms:
                files = steam_lib + [["S/config/apps.json", data]]
                for op in ("add", "remove"):
                    yield dict(g, op=op, dir=d(), files=files, server=sv, now="20261213-120000", uuid="U-NEW")

    # ours already there: once, twice, a foreign copy, an edited one
    loose = gms[0]
    mk = {"name": "Loose", "cmd": "\"old\"", "working-dir": "old", S.MARK: "C:\\Games\\Loose"}
    states = [
        {"apps": [mk]},
        {"apps": [dict(mk, uuid="OLD-UUID", extra=1)], "version": 2},
        {"apps": [dict(mk, uuid=""), {"name": "Mid"}, dict(mk, name="Loose 2")]},
        {"apps": [dict(mk, **{S.MARK: "C:\\GAMES\\LOOSE"})]},
        {"apps": [dict(mk, **{S.MARK: 5})]},
        {"apps": [{"name": "Loose", S.MARK: "C:\\Games\\Loose", "detached": ["steam://rungameid/1"]}]},
        {"apps": [{"name": "Loose", "cmd": "\"C:\\Games\\Loose\\bin\\loose.exe\"",
                   "working-dir": "C:\\Games\\Loose\\bin", S.MARK: "C:\\Games\\Loose"}]},
        {"apps": [{S.MARK: "C:\\Games\\Loose", "uuid": 7}]},
    ]
    for st in states:
        text = json.dumps(st, indent=4)
        for sv in (sun, apo):
            for op in ("add", "remove"):
                yield dict(loose, op=op, dir=d(), files=[["S/config/apps.json", T(text)]], server=sv,
                           now="20261213-120000", uuid="U-NEW")
    # refusals around the write: missing file, a folder, read-only, hidden,
    # a backup name taken, the temp name taken by a folder
    base_files = [["S/config/apps.json", T(SUN)]]
    cases = [
        ([], [], sun),
        ([["S/config/apps.json/", ""]], [], sun),
        (base_files, [["S/config/apps.json", True, False]], sun),
        (base_files, [["S/config/apps.json", False, True]], sun),
        (base_files + [["S/config/apps.json.dlss5-backup-20261213-120000", T("x")],
                       ["S/config/apps.json.dlss5-backup-20261213-120000-2/", ""]], [], sun),
        (base_files + [["S/config/apps.json.dlss5-tmp/", ""]], [], sun),
        (base_files + [["S/config/.dlss5-autopilot-write-test/", ""]], [], sun),
        (base_files + [["S/config/.dlss5-autopilot-write-test", T("old")]],
         [["S/config/.dlss5-autopilot-write-test", False, True]], sun),
        (base_files, [], dict(sun, apps="{side}\\S\\config\\nothere\\apps.json")),
        (base_files, [], dict(sun, apps="")),
    ]
    for files, attrs, sv in cases:
        for g in (gms[0], gms[1]):
            for op in ("add", "remove"):
                yield dict(g, op=op, dir=d(), files=steam_lib + files, attrs=attrs, server=sv,
                           now="20261213-120000", uuid="U-NEW")
    # the launch arguments on the command line (3.0 gate), and one backup
    # kept: the first; a folder by the name is no backup
    for args in ("", "-dx12", '-x "a b" C:\\y'):
        for g in (gms[0], gms[1]):
            yield dict(g, op="add", dir=d(), files=steam_lib + base_files, server=sun, now="20261213-120000",
                       uuid="U-NEW", args=args)
    for extra in ([["S/config/apps.json.dlss5-backup-20200101-000000", T("first")],
                   ["S/config/apps.json.dlss5-backup-20250101-000000", T("second")]],
                  [["S/config/apps.json.dlss5-backup-20200101-000000/", ""]],
                  [["S/config/apps.json.dlss5-backup-", T("bare")]],
                  [["S/config/Apps.json.dlss5-backup-1", T("case")]]):
        for op in ("add", "remove"):
            yield dict(loose, op=op, dir=d(), files=[["S/config/apps.json", T(json.dumps({"apps": [mk]}))]] + extra,
                       server=sun, now="20261213-120000", uuid="U-NEW", args="-a")
    # remove after add, with ours present in a read-only file
    text = json.dumps({"apps": [mk]})
    yield dict(loose, op="remove", dir=d(), files=[["S/config/apps.json", T(text)]],
               attrs=[["S/config/apps.json", True, False]], server=sun, now="20261213-120000")
