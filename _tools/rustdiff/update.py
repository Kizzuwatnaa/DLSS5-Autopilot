r"""core/update.py against the port: version parsing, the six-hour cache
kept in the settings file (fresh, stale, wrong types, unreadable file),
the API answer's shapes, github.com's page fallback, and what ends up in
the settings file. prefs.FILE points into each request's scratch folder;
the stored time stamp is blanked on both sides.
"""
from __future__ import annotations

import json
import re
import time
from pathlib import Path

from core import prefs, update

from .net import E, _ok, _x, run
from .sources import GH, J, assets_page, latest

_STAMP = re.compile(r'("update_checked_at(?:_rs)?": )[0-9.e+\-]+')

# Deliberate divergence (rust/PORTING.md): "check_rs" is the Rust build's
# check, answered here by Python's own check() with two changes made
# explicit - the cache lives under update_latest_rs/update_checked_at_rs,
# and a release that does not list RUST_ASSET reads as this version. Every
# "check" question is also asked as "check_rs"; the releases below that
# carry RUST_ASSET (or not) show Python announcing what Rust does not.
RUST_ASSET = "DLSS5-Autopilot-rs.exe"


class _RsPrefs:
    def get(self, k, default=None):
        return prefs.get(k + "_rs" if k.startswith("update_") else k, default)

    def set_(self, k, v):
        return prefs.set_(k + "_rs" if k.startswith("update_") else k, v)


def _check_rs(force):
    real_net, real_prefs = update.net.json_get, update.prefs

    def json_get(url, *a, **k):
        r = real_net(url, *a, **k)
        if isinstance(r, dict) and not any(isinstance(x, dict) and x.get("name") == RUST_ASSET
                                           for x in (r.get("assets") if isinstance(r.get("assets"), list) else [])):
            r = dict(r, tag_name=update.VERSION)
        return r
    update.net.json_get, update.prefs = json_get, _RsPrefs()
    try:
        return update.check(force)
    finally:
        update.net.json_get, update.prefs = real_net, real_prefs


def py_answer(req: dict):
    op = req["op"]
    if op == "parse":
        out = run(req, lambda: list(update._parse(req["v"])))
        out["files"] = []
        out["settings"] = None
        return out
    d = Path(req["dir"])
    saved = prefs.FILE
    prefs.FILE = d / "settings.json"
    prefs._good.clear()
    try:
        f = _check_rs if op == "check_rs" else update.check
        out = run(req, lambda: list(f(req.get("force", False))))
    finally:
        prefs.FILE = saved
        prefs._good.clear()
    out["files"] = [f[0] for f in out["files"]]
    p = d / "settings.json"
    out["settings"] = _STAMP.sub(r"\g<1>T", p.read_bytes().decode("utf8", "replace")) if p.is_file() else None
    return out


def requests(base: Path, games: list[Path]):
    """Every check question twice: Python's check and the Rust build's check_rs."""
    for r in _requests(base, games):
        yield r
        if r["op"] == "check":
            yield dict(r, op="check_rs", dir=r["dir"] + "rs")


def _requests(base: Path, games: list[Path]):
    for v in ("v1.2.3", "2.1.1", "2.1.10", "", None, "abc", "v\u0663.1", "1.2.3-beta.4", "v99", 5, 0, [1],
              True, "2.1.1.0", "v2_1"):
        yield {"op": "parse", "v": v}
    n = 0

    def d():
        nonlocal n
        n += 1
        return str(base / f"r{n}")

    now = time.time()
    REPO = update.REPO
    def rel(tag, **kw):
        return {"tag_name": tag, "html_url": f"{GH}/{REPO}/releases/tag/{tag}", **kw}
    apis = [J(rel("v2.1.1")), J(rel("v2.2.0")), J(rel("V3")), J(rel("2.1.0")), J(rel("v2.1.1.1")),
            J({"tag_name": "v9"}), J({"tag_name": "v9", "html_url": ""}), J({"tag_name": "v9", "html_url": 5}),
            J({"tag_name": ""}), J({"tag_name": "vvv"}), J({"tag_name": None}), J({"tag_name": 5}),
            J({}), J([]), J("x"), _ok("<html>"), _x(E("HTTPError", "Not Found", code=404)),
            _x(E("HTTPError", "rate limit", code=403)),
            _x(E("URLError", reason=E("gaierror", "getaddrinfo failed", errno=11001))),
            # which build a release carries: Python announces 2.2.0 on all of
            # these, the Rust build only where RUST_ASSET is listed
            J(rel("v2.2.0", assets=[{"name": "DLSS5-Autopilot-v2.2.0-win64.zip"}, {"name": RUST_ASSET}])),
            J(rel("v2.2.0", assets=[{"name": "DLSS5-Autopilot-v2.2.0-win64.zip"}, {"name": "SHA256SUMS.txt"}])),
            J(rel("v2.2.0", assets=[{"name": RUST_ASSET.lower()}])), J(rel("v2.2.0", assets=[5, None, {"name": RUST_ASSET}])),
            J(rel("v2.2.0", assets={"name": RUST_ASSET})), J(rel("v2.2.0", assets=RUST_ASSET)),
            J(rel("v2.0.0", assets=[{"name": RUST_ASSET}])), J(rel("v2.2.0", assets=[{"name": [RUST_ASSET]}]))]
    pages = {f"{GH}/{REPO}/releases/latest": latest(REPO, "v2.3.0"),
             f"{GH}/{REPO}/releases/expanded_assets/v2.3.0": assets_page(REPO, "v2.3.0", ["dlss5-autopilot.exe"])}
    pages_rs = {f"{GH}/{REPO}/releases/latest": latest(REPO, "v2.3.0"),
                f"{GH}/{REPO}/releases/expanded_assets/v2.3.0": assets_page(REPO, "v2.3.0", [RUST_ASSET, "SHA256SUMS.txt"])}
    settings = [None, {}, {"update_latest": "2.5.0", "update_checked_at": now - 60},
                {"update_latest_rs": "2.5.0", "update_checked_at_rs": now - 60},
                {"update_latest": "2.5.0", "update_checked_at": now - 60,
                 "update_latest_rs": "2.0.0", "update_checked_at_rs": now - 7 * 3600},
                {"update_latest": "2.5.0", "update_checked_at": now - 7 * 3600},
                {"update_latest": "2.5.0", "update_checked_at": now - 6.5 * 3600},
                {"update_latest": "2.5.0", "update_checked_at": now - 5.5 * 3600},
                {"update_latest": "2.0.0", "update_checked_at": now - 60, "other": [1, {"a": "\u00e9\n"}]},
                {"update_latest": "", "update_checked_at": now},
                {"update_latest": 5, "update_checked_at": now},
                {"update_latest": "3.0", "update_checked_at": "abc"},
                {"update_latest": "3.0", "update_checked_at": str(now - 10)},
                {"update_latest": "3.0", "update_checked_at": None},
                {"update_latest": "3.0", "update_checked_at": True},
                {"update_latest": "3.0", "update_checked_at": now + 1e6},
                {"update_latest": "3.0"},
                {"update_latest": [1], "update_checked_at": now},
                "[1, 2]", "{broken", "\ufeff{}", b"\xff\xfe{}", "",
                {"z": 1, "a": 2.5, "update_latest": "1.0", "update_checked_at": 0}]
    for s in settings:
        setup = []
        if isinstance(s, dict):
            setup = [{"path": "settings.json", "text": json.dumps(s, indent=2)}]
        elif isinstance(s, str):
            setup = [{"path": "settings.json", "text": s}]
        elif isinstance(s, bytes):
            setup = [{"path": "settings.json", "hex": s.hex()}]
        for api in apis:
            for force in (False, True):
                yield {"op": "check", "dir": d(), "force": force, "setup": setup,
                       "net": {update.API: api}}
        yield {"op": "check", "dir": d(), "setup": setup,
               "net": {update.API: _x(E("HTTPError", "rate limit", code=403)), **pages}}
        yield {"op": "check", "dir": d(), "setup": setup,
               "net": {update.API: _x(E("HTTPError", "rate limit", code=403)), **pages_rs}}
    yield {"op": "check", "dir": d(), "setup": [{"path": "settings.json", "dir": True}],
           "net": {update.API: J(rel("v2.2.0"))}}
