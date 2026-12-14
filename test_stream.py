"""core/stream.py over fake Sunshine/Apollo folders: detect, the entry, add,
update, remove, and the refusals that must come before any write."""
import json
import os
import shutil
import sys
import tempfile
from pathlib import Path

sys.path.insert(0, str(Path(__file__).parent))
from core import stream as S
from core.games import Game

root = Path(tempfile.mkdtemp(prefix="dlss5-stream-"))
fails = []


def check(what, ok, extra=""):
    print(("ok   " if ok else "FAIL ") + what)
    if not ok:
        fails.append(what)
        if extra:
            print("     ", extra)


def server(kind="Sunshine", apps_text=None, conf=None, name=None):
    folder = root / (name or kind)
    shutil.rmtree(folder, ignore_errors=True)
    (folder / "config").mkdir(parents=True)
    (folder / "sunshine.exe").write_bytes(b"MZ")
    if conf is not None:
        (folder / "config" / "sunshine.conf").write_text(conf, encoding="utf-8")
    if apps_text is not None:
        (folder / "config" / "apps.json").write_bytes(
            apps_text.encode("utf-8") if isinstance(apps_text, str) else apps_text)
    pf = os.environ.get("ProgramFiles")
    os.environ["ProgramFiles"] = str(root / "nopf")
    try:
        got = S.detect(services={kind: str(folder)}, running=[str(folder / "sunshine.exe")])
    finally:
        os.environ["ProgramFiles"] = pf or ""
    return got[0]


SUN = json.dumps({"env": {"PATH": "$(PATH)"}, "apps": [
    {"name": "Desktop", "image-path": "desktop.png", "zz-unknown": [1, {"a": None}]},
    {"name": "Steam Big Picture", "detached": ["steam://open/bigpicture"]}]}, indent=4)

lib = root / "lib" / "steamapps"
(lib / "common" / "Cool Game").mkdir(parents=True)
(lib / "appmanifest_4242.acf").write_text('"AppState"\n{\n "appid" "4242"\n "installdir" "cool game"\n}\n')
steam = Game(name="Cool Game", folder=lib / "common" / "Cool Game", source="Steam")
steam.exe = steam.folder / "cool.exe"
loose = Game(name="Loose", folder=root / "games" / "Loose")
loose.exe = loose.folder / "bin" / "loose.exe"

# detect
s = server(apps_text=SUN, conf="# c\n file_apps = my apps.json # here\nfile_apps = other.json\n")
check("detect: kind, running, service", s.kind == "Sunshine" and s.running and s.service)
check("detect: file_apps from sunshine.conf, first one wins",
      s.apps == os.path.join(s.config, "my apps.json"), s.apps)
check("detect: nothing installed -> []", S.detect(services={}, running=[]) == [] or
      all(x.folder.lower().startswith(os.environ.get("ProgramFiles", "?").lower()) for x in S.detect(services={}, running=[])))
check("service_folder strips quotes and tools",
      S.service_folder('"C:\\Program Files\\Sunshine\\tools\\sunshinesvc.exe" --x') == "C:\\Program Files\\Sunshine")

# the entry
check("plan: Steam game -> detached rungameid",
      S.plan_add_game(steam, "4242")["detached"] == ["steam://rungameid/4242"])
e = S.plan_add_game(loose)
check("plan: exe -> quoted cmd + working dir",
      e["cmd"] == f'"{loose.exe}"' and e["working-dir"] == str(loose.exe.parent) and e[S.MARK] == str(loose.folder))
check("plan: nothing to start -> None", S.plan_add_game(Game(name="x", folder=root)) is None)
check("steam_appid from the manifest", S.steam_appid(steam) == "4242")

# add / update / remove on Sunshine
s = server(apps_text=SUN)
before = (Path(s.apps).read_text(encoding="utf-8"))
c = S.add_game(steam, s, now="20261213-120000")
doc = json.loads(Path(s.apps).read_text(encoding="utf-8"))
check("add: added, backup beside it", c.ok and c.action == "added" and Path(c.backup).read_text(encoding="utf-8") == before, c)
check("add: foreign entries kept whole and first",
      doc["apps"][:2] == json.loads(SUN)["apps"] and doc["env"] == {"PATH": "$(PATH)"})
check("add: no uuid on Sunshine", "uuid" not in doc["apps"][2])
c2 = S.add_game(steam, s, now="20261213-120001")
check("add twice: unchanged, no new backup", c2.action == "unchanged" and
      len(list(Path(s.config).glob("apps.json.dlss5-backup-*"))) == 1, c2)
c3 = S.remove_game(steam, s, now="20261213-120000")
check("remove: back to the same list", c3.action == "removed" and
      json.loads(Path(s.apps).read_text(encoding="utf-8")) == json.loads(SUN), c3)
# one backup only (3.0 gate): the first is the person's own list and is
# never overwritten; later changes point at it instead of adding more
check("remove: the first backup is reused, never overwritten or multiplied",
      c3.backup == c.backup and Path(c.backup).read_text(encoding="utf-8") == before
      and len(list(Path(s.config).glob("apps.json.dlss5-backup-*"))) == 1, c3.backup)
check("remove again: absent", S.remove_game(steam, s).action == "absent")
check("same name already there -> exists, untouched",
      S.add_game(Game(name="Desktop", folder=root / "d", exe=root / "d" / "x.exe"), s).action == "exists")

# Apollo: a uuid, and kept on update
s = server("Apollo", json.dumps({"version": 2, "apps": [{"name": "Desktop", "uuid": "AAAA"}]}))
c = S.add_game(loose, s, uuid="1234")
d = json.loads(Path(s.apps).read_text(encoding="utf-8"))
check("Apollo: uuid added", c.action == "added" and d["apps"][1]["uuid"] == "1234", d)
d["apps"][1]["cmd"] = "changed"
d["apps"][1]["extra"] = 1
Path(s.apps).write_text(json.dumps(d), encoding="utf-8")
c = S.add_game(loose, s, uuid="9999")
d = json.loads(Path(s.apps).read_text(encoding="utf-8"))
check("Apollo update: uuid and person's extra kept, cmd restored",
      c.action == "updated" and d["apps"][1]["uuid"] == "1234" and d["apps"][1]["extra"] == 1
      and d["apps"][1]["cmd"] == f'"{loose.exe}"', d)

# refusals: nothing written
for label, text in (("broken JSON", "{"), ("duplicate key", '{"apps": [], "apps": []}'),
                    ("no apps list", '{"env": {}}'), ("not UTF-8", b'{"apps": ["\xff"]}'),
                    ("lone surrogate", '{"apps": ["\\udc80"]}')):
    s = server(apps_text=text)
    c = S.add_game(loose, s)
    raw = text.encode("utf-8") if isinstance(text, str) else text
    check(f"refused, untouched: {label}", not c.ok and c.action == "refused"
          and Path(s.apps).read_bytes() == raw and len(os.listdir(s.config)) == 1, c)
s = server()
check("missing apps.json -> refused", S.add_game(loose, s).action == "refused")

# BOM and CRLF survive
s = server(apps_text=b"\xef\xbb\xbf" + SUN.replace("\n", "\r\n").encode())
S.add_game(loose, s)
b = Path(s.apps).read_bytes()
check("BOM and CRLF kept", b.startswith(b"\xef\xbb\xbf") and b"\r\n" in b and b"\n" not in b.replace(b"\r\n", b""))

# read-only apps.json -> admin steps BEFORE any write
s = server(apps_text=SUN)
os.chmod(s.apps, 0o444)
c = S.add_game(steam, s)
os.chmod(s.apps, 0o666)
check("read-only -> admin steps, no backup, untouched",
      c.action == "admin" and any("steam://rungameid/4242" in x for x in c.steps)
      and Path(s.apps).read_text(encoding="utf-8") == SUN and len(os.listdir(s.config)) == 1, c)

check("notes: Apollo names the virtual screen", any("virtual screen" in n for n in S.notes(server("Apollo", SUN))))
check("notes: no server -> install first", S.notes(None)[0].startswith("Install"))

shutil.rmtree(root, ignore_errors=True)
print()
print(f"{len(fails)} failed" if fails else "ALL STREAM TESTS PASSED")
sys.exit(1 if fails else 0)
