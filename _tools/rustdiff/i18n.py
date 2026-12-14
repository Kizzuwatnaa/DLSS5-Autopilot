r"""core/i18n.py against the port: every key of every language, plain and
plural, with and without its placeholders; plural categories on whole,
fractional and hostile numbers; language codes; Windows LANGIDs; verdict
headlines in each language.

Both sides read the same lang/*.json (the port has them built in), so
python _tools/rust_diff.py i18n needs the probe rebuilt after a lang edit.
"""
from __future__ import annotations

import json
from pathlib import Path

from core import i18n

from . import ROOT

HOSTILE_KEYS = ["", " ", "btn.", "nav.games ", "NAV.GAMES", "no.such.key", "verdict.", "{n}", "\u00e9", None, 5,
                True, [], {}]
HOSTILE_CODES = ["", "auto", "EN", "ru-RU", "pt_br", "zh-TW", "zh", "de", "x-ru", " es ", "\u0130", 5, None,
                 True, [], {}]
NUMBERS = [0, 1, 2, 3, 4, 5, 11, 12, 13, 14, 21, 22, 23, 24, 25, 34, 104, 114, 1004, 101, 111, 112, 1000001, -1, -21, 1.0, 2.0, 21.0, 1.5,
           0.5, -3.0, "1", "3", None, True, False, [], {}, 1e15, 2 ** 53]
FMT_VALUES = ["Doom", "", "{n}", "\u00e9\u4e2d", 7, -2, 2.5, True, None, [1], {"a": 1}]


def _code(c):
    # the probe reads a non-string code as "" (unknown); Python's None would
    # mean "the window's language", which the probe cannot share
    return c if isinstance(c, str) else ""


def py_answer(req: dict):
    op = req["op"]
    try:
        if op == "t":
            key = req.get("key")
            fmt = req.get("fmt") if isinstance(req.get("fmt"), dict) else {}
            return {"ok": i18n._get(key, req.get("n"), fmt, code=_code(req.get("code")))}
        if op == "plural":
            return {"ok": i18n.plural_category(_code(req.get("code")), req.get("n"))}
        if op == "normalise":
            return {"ok": i18n.normalise(req.get("code"))}
        if op == "langid":
            n = req.get("n")
            return {"ok": i18n.from_langid(n if isinstance(n, int) and not isinstance(n, bool) else -1)}
        if op == "verdict":
            return {"ok": i18n.verdict(req.get("text"), _code(req.get("code")))}
    except Exception as e:      # an uncaught exception is an answer too
        return {"err": type(e).__name__}
    return {"err": f"unknown op {op}"}


def requests(base: Path, games: list[Path]):
    tables = {c: json.loads((ROOT / "lang" / f"{c}.json").read_text(encoding="utf-8")) for c in i18n.LANGS}
    en = tables["en"]
    keys = list(en) + HOSTILE_KEYS
    for c in list(i18n.LANGS) + HOSTILE_CODES:
        for k in keys:
            v = en.get(k) if isinstance(k, str) else None
            names = sorted(_names(v))
            yield {"op": "t", "code": c, "key": k}
            if names:
                yield {"op": "t", "code": c, "key": k, "fmt": {n: "X" + n for n in names}}
            if isinstance(v, dict):
                for n in (0, 1, 2, 4, 5, 14, 21, 24, 1.5, None, "2"):
                    yield {"op": "t", "code": c, "key": k, "n": n, "fmt": {"n": n if n is not None else 0}}
    for v in FMT_VALUES:
        yield {"op": "t", "code": "en", "key": "toast.closed", "fmt": {"game": v}}
        yield {"op": "t", "code": "ru", "key": "btn.apply_worked", "fmt": {"n": v, "m": v, "extra": v}}
    for c in list(i18n.LANGS) + ["", "xx"]:
        for n in NUMBERS:
            yield {"op": "plural", "code": c, "n": n}
    for c in HOSTILE_CODES + list(i18n.LANGS) + ["es-419", "pt-PT", "PT", "ru_ru.utf8", "en-US", "zh-Hans-CN"]:
        yield {"op": "normalise", "code": c}
    for lid in (0x0409, 0x0419, 0x0422, 0x0804, 0x0404, 0x0C04, 0x0416, 0x0816, 0x0C0A, 0x080A, 0x0407, 0,
                0x3FF, 0xFFFF, -1, 1 << 20):
        yield {"op": "langid", "n": lid}
    heads = [v for k, v in en.items() if k.startswith("verdict.") and isinstance(v, str)]
    texts = []
    for h in heads:
        texts += [h, h + " And more.", h[:-1], h.upper(), "x" + h, h + h]
    texts += ["", "Working", "Working.", "Working. Working.", None, 5, [1], "\u00e9 Working."]
    for c in list(i18n.LANGS) + ["", "de", 5]:
        for t in texts:
            yield {"op": "verdict", "code": c, "text": t}


def _names(v) -> set:
    forms = list(v.values()) if isinstance(v, dict) else [v]
    return {m for f in forms if isinstance(f, str) for m in i18n._PH.findall(f)}
