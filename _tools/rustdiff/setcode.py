r"""core/setcode.py against the port: encode over the whitelist's edges and
hostile settings, decode over every code that made, each one mistyped
(every character swapped, dropped, doubled), read loosely (lower case, O/I/L,
hyphens), and over random payloads with a valid check - so every branch
of the bit reader, every out-of-range value and every unknown tag kind is
reached with a checksum that passes.
"""
from __future__ import annotations

import json
import random
from pathlib import Path

from core import setcode as S


def _answer(req):
    op = req["op"]
    st = json.loads(req["settings"]) if req.get("settings") is not None else None
    try:
        if op == "encode":
            return S.encode(req.get("route", ""), st)
        if op == "decode":
            r, s = S.decode(req.get("code"))
            return [r, s]
        if op == "normal":
            return S.normal(req.get("code"))
        if op == "roundtrip":
            c = S.encode(req.get("route", ""), st)
            r, s = S.decode(c)
            return [c, r, s]
    except S.CodeError as e:
        return {"code_error": str(e)}
    raise KeyError(op)


def py_answer(req):
    try:
        return {"ok": json.dumps(_answer(req))}
    except Exception as e:
        return {"err": type(e).__name__}


SETS = [{}, {"fg": True}, {"fg": False}, {"pa": 1}, {"pa": 10}, {"pa": 11}, {"pa": 0}, {"pr": 0}, {"pr": 63},
        {"pr": 64}, {"st": 15}, {"mv": 0}, {"mv": 15}, {"wa": 25}, {"wa": 100}, {"wa": 24}, {"wa": 75.0},
        {"wa": 75.5}, {"pa": True}, {"fg": 1}, {"nr": "310.8.0"}, {"nr": "0"}, {"nr": "0.0.0.0"},
        {"nr": "1.2.3.4.5"}, {"nr": "32767"}, {"nr": "32768"}, {"nr": "01.2"}, {"nr": "1..2"}, {"nr": ".1"},
        {"nr": "v1.2"}, {"nr": "a" * 40}, {"nr": "a" * 41}, {"nr": ""}, {"nr": "x<y"}, {"nr": " (z) +-_."},
        {"ob": "wilsjo2"}, {"ob": "wilsjo2-mfg"}, {"ob": "WILSJO2"}, {"ob": "jlrouzies"}, {"ob": "y4my4my4m"},
        {"ob": chr(0x661) + chr(0x662)}, {"nr": chr(0xb2)},
        {"fg": False, "nr": "310.8.0", "ob": "wilsjo2", "pa": 2, "pr": 0, "st": 0, "wa": 75},
        {"fg": True, "mv": 2, "nr": "310.8.0", "pr": 5, "wa": 80},
        {"fg": True, "mv": 15, "nr": "Z" * 40, "ob": "q" * 40, "pa": 10, "pr": 63, "st": 15, "wa": 100},
        {"x": 1, "pa": 3}, [], "x", None]
ROUTES = list(S.ROUTES) + ["", "Feeder", "nope"]


def requests(base: Path, games: list[Path]):
    codes = []
    for st in SETS:
        t = json.dumps(st)
        for r in ROUTES:
            yield {"op": "encode", "route": r, "settings": t}
            yield {"op": "roundtrip", "route": r, "settings": t}
            if r in S.ROUTES:
                codes.append(S.encode(r, st))
    rnd = random.Random(5)
    seen = set()
    for c in codes[:120]:
        for v in (c, c.lower(), c.replace("0", "O").replace("1", "l"), "  " + c[:6] + "-" + c[6:] + "\n",
                  c[3:], "d5" + c[3:], c + "0", c[:-1], c.replace("-", "")):
            if v not in seen:
                seen.add(v)
                yield {"op": "decode", "code": v}
                yield {"op": "normal", "code": v}
        for i in range(3, len(c)):
            for ch in (rnd.choice(S.ALPHABET), "U", "*"):
                yield {"op": "decode", "code": c[:i] + ch + c[i + 1:]}
            yield {"op": "decode", "code": c[:i] + c[i + 1:]}
            yield {"op": "decode", "code": c[:i] + c[i] + c[i:]}
            if i + 1 < len(c):
                yield {"op": "decode", "code": c[:i] + c[i + 1] + c[i] + c[i + 2:]}
    # random payloads with a check that passes
    for n in range(4000):
        ver = "1" if n % 10 else rnd.choice(S.ALPHABET)
        body = ver + "".join(rnd.choice(S.ALPHABET) for _ in range(rnd.randint(1, 20)))
        yield {"op": "decode", "code": S.PREFIX + body + S._check(body)}
    for v in [None, 5, "", "D5", "D5-", "D5-000", "hello", "D6-1ABCDEF", "D5-" + "1" * 200, "D5-" + chr(0x131) + chr(0x17f),
              "d5-1", "D5-1" + chr(0xdf), "D5\t-\t1"]:
        yield {"op": "decode", "code": v}
        yield {"op": "normal", "code": v}
