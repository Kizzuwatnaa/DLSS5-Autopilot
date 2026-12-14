r"""core/reengine.py against the port: the RE Engine marker file, in fixture
folders (marker as a file, as a folder, in another case, one level down,
empty) and in this machine's game folders, and the warning text.
"""
from __future__ import annotations

from pathlib import Path

from core import reengine

from . import touch


def py_answer(req: dict):
    op = req["op"]
    try:
        if op == "detected":
            return {"ok": reengine.detected(req["folder"])}
        if op == "message":
            return {"ok": reengine.message()}
    except Exception as e:      # an uncaught exception is an answer too
        return {"err": type(e).__name__}
    return {"err": f"unknown op {op}"}


def fixtures(base: Path) -> list:
    out = []
    d = base / "re4"
    touch(d / "re_chunk_000.pak", b"KPKA")
    out += [d, str(d) + "\\", str(d).replace("\\", "/"), str(d).upper()]
    d = base / "upper"
    touch(d / "RE_CHUNK_000.PAK")
    out.append(d)
    d = base / "asdir"
    (d / "re_chunk_000.pak").mkdir(parents=True)
    out.append(d)
    d = base / "deeper"
    touch(d / "x" / "re_chunk_000.pak")
    out += [d, d / "x"]
    d = base / "near"
    touch(d / "re_chunk_001.pak")
    touch(d / "re_chunk_000.pak.patch_001.pak")
    out.append(d)
    d = base / "\u00d6l\u00fcm"
    touch(d / "re_chunk_000.pak")
    out.append(d)
    out += [base / "missing", base / "re4" / "re_chunk_000.pak", base, None, 5, ["x"]]
    return out


def requests(base: Path, games: list[Path]):
    yield {"op": "message"}
    for f in fixtures(base):
        yield {"op": "detected", "folder": f if f is None or isinstance(f, (int, list)) else str(f)}
    for g in games:
        yield {"op": "detected", "folder": str(g)}
        try:
            subs = sorted(p for p in g.iterdir() if p.is_dir())[:6]
        except OSError:
            subs = []
        for s in subs:
            yield {"op": "detected", "folder": str(s)}
