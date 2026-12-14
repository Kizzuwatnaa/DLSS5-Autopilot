r"""core/anticheat.py against the port: the whole-word marker match, detect()
over fixture folders holding every marker as a file and as a folder (and
near-misses beside them), and over this machine's game folders.
"""
from __future__ import annotations

from pathlib import Path

from core import anticheat

from . import touch


def py_answer(req: dict):
    op = req["op"]
    try:
        if op == "match":
            return {"ok": anticheat.match(req["name"])}
        if op == "detect":
            f = anticheat.detect(Path(req["install"]), Path(req["folder"]))
            return {"ok": {"products": f.products, "evidence": f.evidence,
                           "present": f.present, "summary": f.summary, "found": f.found,
                           "message": anticheat.message(f)}}
        if op == "message":
            f = anticheat.Finding(products=req["products"], evidence=req["evidence"])
            return {"ok": {"present": f.present, "summary": f.summary, "found": f.found,
                           "message": anticheat.message(f)}}
        if op == "swap_message":
            return {"ok": anticheat.swap_message(req["name"])}
    except Exception as e:      # an uncaught exception is an answer too
        return {"err": type(e).__name__}
    return {"err": f"unknown op {op}"}


def names() -> list[str]:
    out = []
    for frag, _p in anticheat.MARKERS:
        up = frag.upper()
        out += [frag, up, frag.title(), f"{frag}.exe", f"{frag}_x64.exe", f"{frag}3.sys",
                f"{frag}123", f"{frag}3x", f"{frag}x", f"x{frag}", f"0{frag}", f"_{frag}_",
                f"-{frag}-", f"my {frag} tool", f"{frag}\u0663", f"{frag}\u0663x",
                f"{frag}3\u0663x", f"{frag}\u00e9", f"\u00e9{frag}", f"\u0130{frag}",
                f"{frag[:-1]}", f"{frag}{frag}", f"a{frag} {frag}", f"{frag}\U0001d7d9z"]
    out += ["vanguard_asset.pak", "Vanguard", "RiotVanguard", "battleyesque", "xbeservice",
            "mhyprot3.sys", "EasyAntiCheat_EOS_Setup.exe", "\u212abattleye", "\u212a",
            "cod.exe.bak", "mycod.exe", "cod.exe", "COD.EXE", "Cod.Exe", "cod", "codex.exe",
            "denuvo64.dll", "denuvo-anti-cheat-update-service.exe", "ACE-BASE.sys",
            "GenshinImpact_Data", "StarRail.exe", "HonkaiStarRail", "starrails", "Endfield.exe",
            "Arknights Endfield", "endfields", "faceit.exe", "", " ", "\u0000", "\u2028battleye",
            "ricochet\u0130", "\u03a3battleye\u03a3", "x" * 5000 + "battleye"]
    return out


def fixtures(base: Path) -> list[tuple[Path, Path]]:
    pairs = []

    def game(name: str) -> Path:
        d = base / name
        d.mkdir(parents=True, exist_ok=True)
        return d

    # every marker as a file in the root, one per folder
    for i, (frag, _p) in enumerate(anticheat.MARKERS):
        d = game(f"root{i}")
        touch(d / (frag + ".dll"))
        touch(d / "game.exe")
        pairs.append((d, d))
        d = game(f"sub{i}")
        touch(d / "Support" / (frag.upper() + "_Setup.exe"))
        pairs.append((d, d))
        d = game(f"dir{i}")
        (d / frag).mkdir(exist_ok=True)
        pairs.append((d, d))
    # several products, more than four files of evidence
    d = game("many")
    for n in ("BEService.exe", "BEClient_x64.dll", "EasyAntiCheat", "eac_launcher.exe",
              "vgc.exe", "xigncode3", "punkbuster", "Elytra", "faceit"):
        touch(d / n) if "." in n else (d / n).mkdir(exist_ok=True)
    pairs.append((d, d))
    # near-misses only
    d = game("nearmiss")
    for n in ("vanguard_asset.pak", "battleyesque.dat", "xbeservice.exe", "mycod.exe",
              "codex.exe", "denuvo64.dll", "starrails.bin", "endfields.txt"):
        touch(d / n)
    (d / "Vanguard").mkdir(exist_ok=True)
    pairs.append((d, d))
    # a hidden folder is not looked into, its own name is
    d = game("hidden")
    touch(d / ".battleye" / "x.txt")
    touch(d / ".cache" / "BEService.exe")
    pairs.append((d, d))
    # two levels down is out of reach
    d = game("deep")
    touch(d / "a" / "b" / "BEService.exe")
    pairs.append((d, d))
    # the 81st entry of a folder is not read
    d = game("eighty")
    for i in range(85):
        touch(d / "Data" / f"a{i:03d}.bin")
    touch(d / "Data" / "zzz_battleye.dll")
    touch(d / "Data2" / "aaa_battleye.dll")
    for i in range(85):
        touch(d / "Data2" / f"b{i:03d}.bin")
    pairs.append((d, d))
    # install folder and exe folder apart
    d = game("split")
    touch(d / "Binaries" / "Win64" / "game.exe")
    touch(d / "Binaries" / "Win64" / "EasyAntiCheat" / "Settings.json")
    touch(d / "mhyprot3.sys")
    pairs += [(d, d / "Binaries" / "Win64"), (d / "Binaries", d / "Binaries" / "Win64"),
              (d / "Binaries" / "Win64", d), (d, d / "nope"), (d / "nope", d / "nope"),
              (d / "mhyprot3.sys", d / "mhyprot3.sys"), (d, Path(str(d).upper()))]
    # unicode names
    d = game("\u00d6l\u00fcm \u00e9")
    touch(d / "\u0130battleye.dll")
    touch(d / "\u212abattleye.dll")
    touch(d / "\u00f6ricochet\u00f6.exe")
    touch(d / "mhyprot\u0663.sys")
    pairs.append((d, d))
    d = game("empty")
    pairs.append((d, d))
    return pairs


def requests(base: Path, games: list[Path]):
    for n in names():
        yield {"op": "match", "name": n}
    for i, d in fixtures(base):
        yield {"op": "detect", "install": str(i), "folder": str(d)}
    for prods, ev in (([], []), (["BattlEye"], ["BEService.exe"]),
                      (["BattlEye", "Ricochet", "BattlEye"], ["a", "b"]), (["X"], [])):
        yield {"op": "message", "products": prods, "evidence": ev}
    for n in ("nvngx_dlss.dll", "", "\u00d6.dll", "{name}", "{product}"):
        yield {"op": "swap_message", "name": n}
    for g in games:
        yield {"op": "detect", "install": str(g), "folder": str(g)}
        try:
            subs = sorted(p for p in g.iterdir() if p.is_dir())
        except OSError:
            subs = []
        for s in subs[:4]:
            yield {"op": "detect", "install": str(g), "folder": str(s)}
        seen = 0
        try:
            for p in g.iterdir():
                yield {"op": "match", "name": p.name}
                if p.is_dir() and seen < 30:
                    seen += 1
                    for q in list(p.iterdir())[:40]:
                        yield {"op": "match", "name": q.name}
        except OSError:
            pass
