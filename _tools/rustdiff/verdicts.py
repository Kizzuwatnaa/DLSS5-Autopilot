r"""core/verdicts.py against the port: stage, route_failed, not_a_route,
why_next, outcome - on every fragment of the tables in several dresses, on
every string constant core/diagnose and the window print, and on JSON
values that are not strings at all.
"""
from __future__ import annotations

import ast
from pathlib import Path

from core import verdicts

from . import ROOT

OPS = ("stage", "not_a_route", "route_failed", "outcome")


def py_answer(req: dict):
    op = req["op"]
    v = req.get("verdict")
    try:
        if op == "stage":
            return {"ok": list(verdicts.stage(v))}
        if op == "not_a_route":
            return {"ok": verdicts.not_a_route(v)}
        if op == "route_failed":
            return {"ok": verdicts.route_failed(v)}
        if op == "why_next":
            return {"ok": verdicts.why_next(v, req.get("route"))}
        if op == "outcome":
            return {"ok": verdicts.outcome(v)}
        if op == "tables":
            return {"ok": {"chain": verdicts.CHAIN, "route_failed": verdicts.ROUTE_FAILED,
                           "not_a_route": verdicts.NOT_A_ROUTE,
                           "retired": verdicts.RETIRED, "unseen": verdicts.UNSEEN}}
    except Exception as e:      # an uncaught exception is an answer too
        return {"err": type(e).__name__}
    return {"err": f"unknown op {op}"}


def _printed_strings() -> list[str]:
    """Every string constant the diagnosis and the window can print."""
    files = list((ROOT / "core" / "diagnose").glob("*.py"))
    files += [ROOT / "core" / "ui" / n for n in ("ctl_game.py", "ctl_watch.py")]
    out: list[str] = []
    for f in files:
        try:
            tree = ast.parse(f.read_text(encoding="utf-8"))
        except (OSError, SyntaxError):
            continue
        for node in ast.walk(tree):
            if isinstance(node, ast.Constant) and isinstance(node.value, str):
                if 8 <= len(node.value) <= 400:
                    out.append(node.value)
    return list(dict.fromkeys(out))


HOSTILE = [None, "", "   ", "\x1c\x85", 0, 1, 0.0, 2.5, -1e20, 1e-7, True, False, [], {},
           ["Working"], ["The install crashed", 3], {"Working": 1}, {"a": [None, True]},
           "WORKING", "working", "not working at all", "Working" * 2000,
           "\u0130 the install crashed", "\u00d6l\u00fcm \u2028 Working",
           "\ufeffThe install crashed", "x" * 39 + "\u00e9" * 5, "\U0001f600" * 50,
           "Another DLSS hook was loaded beside ours (Working)",
           "another dlss hook was loaded beside ours",
           "Working. another dlss hook was loaded beside ours too (The install crashed)",
           "Not run yet. Another DLSS hook was loaded beside ours too (Working)",
           "Xanother dlss hook was loaded beside ours The install crashed",
           "it's \"quoted\" and 'single' \\ back\tslash\n"]


def requests(base: Path, games: list[Path]):
    yield {"op": "tables"}
    frags = [s for _n, _w, starts in verdicts.CHAIN for s in starts]
    frags += list(verdicts.NOT_A_ROUTE) + [s for _n, s in verdicts.RETIRED]
    frags += list(verdicts._PERSON_SAID_FAILED)
    texts = []
    for s in frags:
        texts += [s, s.upper(), s.lower(), f"Something first. {s} and after.",
                  s[:-1], s + " Another DLSS hook was loaded beside ours too (x)",
                  "Another DLSS hook was loaded beside ours. " + s]
    texts += _printed_strings()
    texts += HOSTILE
    for t in texts:
        for op in OPS:
            yield {"op": op, "verdict": t}
    for t in texts[::7] + HOSTILE:
        for route in ("bridge", "OptiScaler", "", None, 5, ["a"], "\u00f6"):
            yield {"op": "why_next", "verdict": t, "route": route}
