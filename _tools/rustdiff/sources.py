r"""core/sources.py against the port: every resolver's decisions on recorded
and hand-made GitHub answers - pre-releases by flag and by name, drafts,
nightly tags, missing and renamed assets, a second zip per release, wrong
JSON types - the API cache (fresh, stale, corrupt, BOM, not UTF-8), the
github.com page fallbacks (#175), and the retry/explain wording.

The network is the fake in rustdiff/net.py; the caches live in each
request's own scratch folder.
"""
from __future__ import annotations

import hashlib
import json
from pathlib import Path

from core import sources

from .net import E, _ok, _x, err, pairs, plain, run

GH = "https://github.com"


def rel(repo, tag, names=(), pre=False, draft=False, published=None, **extra):
    r = {"tag_name": tag, "prerelease": pre, "draft": draft,
         "assets": [{"name": n, "browser_download_url": f"{GH}/{repo}/releases/download/{tag}/{n}",
                     "size": 1000 + i} for i, n in enumerate(names)]}
    if published is not None:
        r["published_at"] = published
    r.update(extra)
    return r


def J(v):
    return _ok(json.dumps(v))


def cache_name(url):
    return hashlib.sha256(url.encode("utf8")).hexdigest()[:32] + ".json"


def cache_file(url, text, age):
    return {"path": "api/" + cache_name(url), "text": text, "age": age}


def tags_page(repo, tags, other=()):
    h = "".join(f'<a href="/{repo}/releases/tag/{t}">{t}</a>' for t in tags)
    h += "".join(f'<a href="/{o}/releases/tag/v9.9">x</a>' for o in other)
    return _ok(h)


def assets_page(repo, tag, names):
    return _ok("".join(f'<a href="/{repo}/releases/download/{tag}/{n}" rel="nofollow">{n}</a>'
                       for n in names))


def latest(repo, tag):
    return {"status": 200, "url": f"{GH}/{repo}/releases/tag/{tag}" if tag else f"{GH}/{repo}/releases"}


S503 = _x(E("HTTPError", "Service Unavailable", code=503))
S403 = _x(E("HTTPError", "rate limit exceeded", code=403))
S404 = _x(E("HTTPError", "Not Found", code=404))
DOWN = _x(E("URLError", reason=E("gaierror", "getaddrinfo failed", errno=11001)))
CVF = _x(E("URLError", reason=E("SSLCertVerificationError",
                                "[SSL: CERTIFICATE_VERIFY_FAILED] certificate verify failed: Hostname "
                                "mismatch, certificate is not valid for 'api.github.com'. (_ssl.c:1028)")))

HOSTILE = [[], {}, "str", 5, None, [1, 2], ["x"], [None], [{"tag_name": 5}], [{"tag_name": None}],
           [{"tag_name": ["v1"]}], [{"tag_name": "v1", "assets": None}],
           [{"tag_name": "v1", "assets": "abc"}], [{"tag_name": "v1", "assets": 7}],
           [{"tag_name": "v1", "assets": [{"name": 5, "browser_download_url": "u"}]}],
           [{"tag_name": "v1", "assets": [{"name": "x.zip"}]}],
           [{"tag_name": "v1", "assets": [{"name": ["l"], "browser_download_url": "u"}]}],
           [{"tag_name": "v1", "assets": [{"name": True, "browser_download_url": "a"},
                                          {"name": 1, "browser_download_url": "b"}]}],
           [{"tag_name": "v1", "assets": [[1]]}], [{"tag_name": "v1", "assets": [{}]}],
           {"tag_name": "v1"}, {"tag_name": 3.0, "assets": []}, {"assets": [{"name": "a"}]},
           {"tag_name": "v1", "assets": {"name": "x"}}]


# ----------------------------------------------------------------- answers

def _cat(c):
    return [[f, entries] for f, entries in c.items()]


def py_answer(req: dict):
    op = req["op"]
    if op == "is_prerelease":
        return _pure(lambda: sources._is_prerelease(req["rel"]))
    if op == "feeder_key":
        return _pure(lambda: list(sources.feeder_key(req.get("tag"))))
    if op == "renodx_for_feeder":
        return _pure(lambda: sources.renodx_for_feeder(req.get("tag")))
    if op == "ver_key":
        return _pure(lambda: list(sources._ver_key(req["tag"], req["prefix"])))
    if op == "uplift_sum":
        return _pure(lambda: sources.uplift_sum(req.get("text"), req["name"]))
    if op == "pick":
        return _pure(lambda: _entry(sources.pick(req["entries"], req.get("want"))))

    def go():
        if op == "release_tags_html":
            return [list(t) for t in sources.release_tags_html(req["repo"], req.get("pages", 1))]
        if op == "release_assets_html":
            return pairs(sources.release_assets_html(req["repo"], req["tag"]))
        if op == "release_json_html":
            return sources.release_json_html(req["url"])
        if op == "latest_tag":
            return sources.latest_tag(req["repo"])
        if op == "url_exists":
            return sources._url_exists(req["url"])
        if op == "page":
            return sources._page(req["url"])
        if op == "get":
            return sources._get(req["url"], req.get("timeout", 60), req.get("attempts", 3)).decode(
                "utf8", "replace")
        if op == "cache_path":
            return sources._cache_path(req["url"]).name
        if op == "cached_json":
            return sources.cached_json(req["url"])
        if op == "json":
            return sources._json(req["url"])
        if op == "json_or_html":
            return sources.json_or_html(req["url"])
        if op == "resolve_reshade":
            return list(sources.resolve_reshade())
        if op == "feeder_releases":
            return [list(t) for t in sources.feeder_releases()]
        if op == "resolve_feeder":
            t, a = sources.resolve_feeder(req.get("prerelease", False), req.get("tag", ""))
            return [t, pairs(a)]
        if op == "feeder_html":
            w, a = sources._feeder_html(req.get("prerelease", False), req.get("tag", ""))
            return [w, pairs(a)]
        if op == "resolve_bridge":
            return list(sources.resolve_bridge())
        if op == "resolve_upstream":
            return list(sources.resolve_upstream())
        if op == "resolve_uplift":
            return list(sources.resolve_uplift())
        if op == "resolve_foveated":
            return list(sources.resolve_foveated())
        if op == "resolve_standalone":
            t, a = sources.resolve_standalone()
            return [t, pairs(a)]
        if op == "resolve_remix_runtime":
            t, a = sources.resolve_remix_runtime()
            return [t, pairs(a)]
        if op == "rhi_html_catalog":
            return _cat(sources._rhi_html_catalog())
        if op == "rhi_catalog":
            return _cat(sources.rhi_catalog(req.get("force", False)))
        if op == "rhi_catalog_twice":
            a = _cat(sources.rhi_catalog())
            b = _cat(sources.rhi_catalog(req.get("force", False)))
            return [a, b]
        if op == "nvidia_dlss":
            return [_cat(sources.nvidia_dlss()), _cat(sources.nvidia_dlss())]
        raise AssertionError(f"unknown op {op}")
    return run(req, go)


def _entry(e):
    return {k: (list(v) if isinstance(v, tuple) else v) for k, v in e.items()}


def _pure(fn):
    out = plain(fn)
    out.update(calls=[], sleeps=[], fallback=None, files=[])
    return out


# ----------------------------------------------------------------- questions

def requests(base: Path, games: list[Path]):
    n = 0

    def d():
        nonlocal n
        n += 1
        return str(base / f"r{n}")

    yield from pure_requests()
    yield from page_requests(d)
    yield from cache_requests(d)
    yield from feeder_requests(d)
    yield from single_requests(d)
    yield from uplift_requests(d)
    yield from reshade_requests(d)
    yield from rhi_requests(d)
    # last: the numbered folders above stay where they are
    yield from foveated_requests(d)


def foveated_requests(d):
    """The pinned CheekyFoveatedDLSS zip: found by prefix, refused on a
    digest that is not the vetted one, the fixed URL without the API."""
    FR = sources.FOVEATED_REPO
    Z = sources.FOVEATED_ZIP
    good = "sha256:" + sources.FOVEATED_SHA256
    def a(name, url="u", digest=None):
        x = {"name": name, "browser_download_url": url}
        if digest is not None:
            x["digest"] = digest
        return x
    rels = [
        {"tag_name": "v0.7.0", "assets": [a("CheekyFoveatedDLSS-0.7.0-UEVR-TEST-SIGNED.zip"), a(Z, digest=good)]},
        {"tag_name": "v0.7.0", "assets": [a(Z, digest=good.upper())]},
        {"tag_name": "v0.7.0", "assets": [a(Z, digest="sha256:" + "0" * 64)]},
        {"tag_name": "v0.7.0", "assets": [a(Z, digest="md5:x"), a("x.zip")]},
        {"tag_name": "v0.7.0", "assets": [a("cheekyfoveateddlss-0.8.0-standalone.ZIP")]},
        {"tag_name": "v0.7.0", "assets": [a("CheekyFoveatedDLSS-0.7.0-Standalone.addon64"),
                                          a("CheekyFoveatedDLSS.addon64"), a(Z, url="")]},
        {"tag_name": "v0.7.0", "assets": [a("CheekyFoveatedDLSS-0.7.0-Standalone/../x.zip"), 5, None,
                                          a(None), {"name": Z}]},
        {"tag_name": "v0.7.0", "assets": "x"}, {"tag_name": "v0.7.0", "assets": 5}, {"assets": None},
        [], {}, "x", None, [rel(FR, "v0.7.0", [Z])],
    ]
    for r in rels:
        yield {"op": "resolve_foveated", "dir": d(), "net": {sources.FOVEATED_API: J(r)}}
    for api in (S403, DOWN, _ok("<html>"), S503):
        yield {"op": "resolve_foveated", "dir": d(), "net": {sources.FOVEATED_API: api}}


def pure_requests():
    rels = [{}, {"tag_name": "v1.0"}, {"tag_name": "v1.0-beta.2"}, {"tag_name": "V2-RC1"},
            {"tag_name": "1.0-rc"}, {"tag_name": "x", "prerelease": True}, {"prerelease": 1},
            {"tag_name": None, "prerelease": "yes"}, {"tag_name": 5}, {"tag_name": 0},
            {"tag_name": ["Beta"]}, {"tag_name": {"a": "alpha"}}, {"tag_name": "Preview"},
            {"tag_name": "v1-pre"}, {"tag_name": "nightly-2026"}, {"tag_name": True},
            {"tag_name": 1.5e16}, {"tag_name": 0.0001}, {"tag_name": "\u0130beta"},
            [], "v1-beta", None, 3]
    for r in rels:
        yield {"op": "is_prerelease", "rel": r}
    for t in ("v0.9.0-beta.1", "v0.15.1", "v0.8.0-beta.3", "v0.8.0", "0.7", "", None, "beta",
              "v1.2.3.4.5", "v1.16.0-BETA.7", "v\u0663.\u0661", "x10y20z30w40", "v0.8.0-beta.2",
              "v0.7.9", "v1_000.2"):
        yield {"op": "feeder_key", "tag": t}
        yield {"op": "renodx_for_feeder", "tag": t}
    for t, p in (("dlss-310.8.0", "dlss"), ("dlssnr-310.8.0", "dlssnr"), ("renodx-dlss5-4.55", "renodx-dlss5"),
                 ("renodx-dlss5--4.6", "renodx-dlss5"), ("dlss-", "dlss"), ("dlss", "dlss"),
                 ("v310.4.0", ""), ("dlss-abc", "dlss"), ("renodx-dlss-SF-1.2b", "renodx-dlss-SF"),
                 ("\u00e9t\u00e9-1.2", "\u00e9"), ("x-\u0664.2", "x")):
        yield {"op": "ver_key", "tag": t, "prefix": p}
    h = "a" * 64
    sums = [f"{h}  GITC-Uplift-1.2.zip\n", f"{h.upper()} *GITC-Uplift-1.2.zip\r\n",
            f"{h} ./dist/GITC-Uplift-1.2.zip", f"  {h}\tGITC-Uplift-1.2.zip  ",
            f"{h[:63]}  GITC-Uplift-1.2.zip", f"{h}g  GITC-Uplift-1.2.zip",
            f"{h}\n{'b' * 64}  GITC-Uplift-1.2.zip\n", f"{h}  other.zip\n{'c' * 64}  GITC-Uplift-1.2.zip",
            "", None, "garbage", f"{h}  GITC-Uplift-1.2.zip extra", f"{h}\u2028GITC-Uplift-1.2.zip",
            f"{'b' * 64}\u00a0 GITC-Uplift-1.2.zip", f"x\x1c{h}  GITC-Uplift-1.2.zip"]
    for s in sums:
        for name in ("GITC-Uplift-1.2.zip", "other.zip", ""):
            yield {"op": "uplift_sum", "text": s, "name": name}
    es = [{"tag": "renodx-dlss5-5.2", "label": "5.2", "url": "u1", "size": 1, "key": [5, 2]},
          {"tag": "renodx-dlss5-4.55", "label": "4.55", "url": "u2", "size": 2, "key": [4, 55]},
          {"tag": "t3", "label": "4.55", "url": "u3", "size": 3, "key": [4, 55]}]
    for want in ("4.55", "renodx-dlss5-5.2", "t3", "nope", "", None):
        yield {"op": "pick", "entries": es, "want": want}
        yield {"op": "pick", "entries": [], "want": want}


def page_requests(d):
    R = "o/r"
    rp = sources.RELEASES_PAGE
    pages = {
        rp.format(repo=R, page=1): tags_page(R, ["v2.0", "v2.0-beta.1", "v1%2B1", "v2.0", "caf%C3%A9",
                                                 "bad%ZZ", "%E2%82"], other=["x/y"]),
        rp.format(repo=R, page=2): tags_page(R, ["v1.0", "v2.0", "v0.9-rc1"]),
        rp.format(repo=R, page=3): tags_page(R, ["v2.0"]),
    }
    for pg in (0, 1, 2, 3, 5, -1):
        yield {"op": "release_tags_html", "dir": d(), "repo": R, "pages": pg, "net": pages}
    yield {"op": "release_tags_html", "dir": d(), "repo": "o.r/x+y", "pages": 2,
           "net": {rp.format(repo="o.r/x+y", page=1): tags_page("o.r/x+y", ["t1"]),
                   rp.format(repo="o.r/x+y", page=2): tags_page("oXr/x+y", ["t2"])}}
    yield {"op": "release_tags_html", "dir": d(), "repo": R, "pages": 2,
           "net": {rp.format(repo=R, page=1): _ok(hx="ff" + "3c612068726566".encode().hex())}}
    ea = sources.EXPANDED_ASSETS.format(repo=R, tag="v2.0")
    yield {"op": "release_assets_html", "dir": d(), "repo": R, "tag": "v2.0",
           "net": {ea: _ok(f'<a href="/{R}/releases/download/v2.0/a.zip">'
                           f'<a href="/{R}/releases/download/v2.0/b%20c.dll">'
                           f'<a href="/{R}/releases/download/v2.0/a.zip">'
                           f'<a href="/x/y/releases/download/v2.0/evil.zip">'
                           f'"/{R}/releases/download/v2.0/sub/deep%2Fname.fx"')}}
    yield {"op": "release_assets_html", "dir": d(), "repo": R, "tag": "v2.0", "net": {ea: S404}}
    for u in ("https://example.com/a", "https://example.com/x/y/z", "https://x/y/z#f", "nourl"):
        yield {"op": "latest_tag", "dir": d(), "repo": "o/r",
               "net": {f"{GH}/o/r/releases/latest": {"status": 200, "url": u}}}
    for spec in (latest(R, "v3"), latest(R, ""), {"status": 200, "url": f"{GH}/o/r/releases/tag/v3/"},
                 {"status": 200, "url": f"{GH}/o/r/releases/tag/"}, S404, DOWN,
                 {"status": 200, "url": f"{GH}/o/r/tag/a/tag/b"}):
        yield {"op": "latest_tag", "dir": d(), "repo": R, "net": {f"{GH}/{R}/releases/latest": spec}}
    for st in (200, 204, 301, 399, 400, 404, 500):
        yield {"op": "url_exists", "dir": d(), "url": "https://h/x", "net": {"https://h/x": {"status": st}}}
    yield {"op": "url_exists", "dir": d(), "url": "https://h/x", "net": {"https://h/x": S404}}
    yield {"op": "url_exists", "dir": d(), "url": "bad url", "net": {}}
    for spec in (_ok("hi \u00e9"), _ok(hx="ff00c3"), S503, DOWN, _ok("x", read_exc=E("TimeoutError", "timed out"))):
        yield {"op": "page", "dir": d(), "url": "https://h/p", "net": {"https://h/p": spec}}
    # release_json_html: every URL shape
    lp = {
        f"{GH}/{R}/releases/latest": latest(R, "v2.0"),
        sources.EXPANDED_ASSETS.format(repo=R, tag="v2.0"): assets_page(R, "v2.0", ["a.zip", "b.dll"]),
        sources.EXPANDED_ASSETS.format(repo=R, tag="v2.0-beta.1"): assets_page(R, "v2.0-beta.1", ["c.zip"]),
        sources.EXPANDED_ASSETS.format(repo=R, tag="v1.0"): assets_page(R, "v1.0", []),
        **pages,
    }
    A = f"https://api.github.com/repos/{R}/releases"
    for url in (A + "/latest", A + "/tags/v2.0", A + "/tags/v1.0", A + "/tags/nope", A + "?per_page=5",
                A, A + "/latest?x=1", A + "/latest/extra", A + "/latest\n", A + "\n",
                "https://api.github.com/repos/o/r/releases/tags/v2.0#x", "https://api.github.com/repos/o/releases",
                "http://api.github.com/repos/o/r/releases", "", "https://api.github.com/repos/o/r/tags"):
        yield {"op": "release_json_html", "dir": d(), "url": url, "net": lp}
        yield {"op": "release_json_html", "dir": d(), "url": url, "net": {}}
    # _get retries
    U = "https://api.github.com/repos/o/r/releases/latest"
    H = "https://reshade.me"
    for t in ([S503], [S503, _ok("ok")], [S503, S503, _ok("late")], [S403],
              [_x(E("HTTPError", "Too Many", code=429))], [S404], [DOWN], [DOWN, _ok("x")], [CVF],
              [_x(E("URLError", reason=E("PermissionError", "no", winerror=10013)))],
              [_ok("x", read_exc=E("IncompleteRead", partial=1, expected=4))],
              [_ok("x", read_exc=E("TimeoutError", "timed out"))],
              [_ok("x", read_exc=E("ValueError", "odd"))],
              [_ok("x", read_exc=E("SSLEOFError", "EOF occurred in violation of protocol"))],
              [_x(E("HTTPError", "Request Timeout", code=408))]):
        for url in (U, H, "x:y"):
            for att in (3, 1, 0):
                yield {"op": "get", "dir": d(), "url": url, "attempts": att, "net": {url: t}}
    yield {"op": "get", "dir": d(), "url": "nourl", "net": {}}


def cache_requests(d):
    U = sources.BRIDGE_API
    body = json.dumps(rel("NIGos/dlss5-bridge", "v1.5", ["dlss5-bridge.addon64"]))
    stale = json.dumps(rel("NIGos/dlss5-bridge", "v1.4", ["old.addon64"]))
    for url in (U, "https://x/\u00e9", ""):
        yield {"op": "cache_path", "url": url}
    caches = [None, (stale, 60), (stale, 7 * 3600), (stale, 100 * 3600), ("{bad", 60), ("{bad", 9e4),
              ("\ufeff" + stale, 60), ("\ufeff" + stale, 9e4), ("", 60), (stale.replace("\n", "\r\n"), 60),
              (None, "hex"),
              # json.loads' nesting limit is 2998 on 3.13 (2997 here: the answer
              # wraps it once more and must still be readable); the error names
              # the container
              ("[" * 2997 + "]" * 2997, 60), ("[" * 2999 + "]" * 2999, 60),
              ('{"a":' * 2999 + "1" + "}" * 2999, 60), ('[{"a":' * 1500 + "1" + "}]" * 1500, 60)]
    lives = [J(json.loads(body)), S503, S403, DOWN, _ok("not json"), _ok(hx="80"), _ok("\ufeff{}"),
             _ok('{"a": 1,}'), _ok("[1, 2]\n\n"), _ok('{"k": "v"}\r\n')]
    for c in caches:
        setup = []
        if c == (None, "hex"):
            setup = [{"path": "api/" + cache_name(U), "hex": "7b22ff227d", "age": 60}]
        elif c is not None:
            setup = [cache_file(U, c[0], c[1])]
        yield {"op": "cached_json", "dir": d(), "url": U, "setup": setup}
        for live in lives:
            for op in ("json", "json_or_html"):
                yield {"op": op, "dir": d(), "url": U, "setup": setup, "net": {U: live}}
    # the api cache folder cannot be made
    yield {"op": "json", "dir": d(), "url": U, "setup": [{"path": "api", "text": "file"}],
           "net": {U: J(json.loads(body))}}


FR = sources.FEEDER_REPO


def feeder_net(api_list, api_latest=None, pages=None, assets=None, latest_tag=None):
    t = {}
    if api_list is not None:
        t[sources.FEEDER_LIST_API] = api_list
    if api_latest is not None:
        t[sources.FEEDER_API] = api_latest
    for i, tags in enumerate(pages or [], 1):
        t[sources.RELEASES_PAGE.format(repo=FR, page=i)] = tags_page(FR, tags)
    for tag, names in (assets or {}).items():
        t[sources.EXPANDED_ASSETS.format(repo=FR, tag=tag)] = assets_page(FR, tag, names)
    if latest_tag is not None:
        t[f"{GH}/{FR}/releases/latest"] = latest(FR, latest_tag)
    return t


def feeder_requests(d):
    F = ["dlss5-feed.addon64", "DLSS5_Feed.fx", "dlss5-feed.addon32"]
    good = [rel(FR, "v0.16.0-beta.3", F, pre=False), rel(FR, "v0.16.0-beta.2", F, pre=True),
            rel(FR, "v0.15.2", F, draft=True), rel(FR, "v0.15.1", F), rel(FR, "v0.15.0", F + ["extra.zip"])]
    all_beta = [rel(FR, f"v1.16.0-beta.{i}", F) for i in range(6, 0, -1)]
    api_lists = [J(good), J(all_beta), J([]), J([rel(FR, "v0.15.1", F, draft=True)]), S403, DOWN, CVF,
                 _ok("garbage")] + [J(h) for h in HOSTILE]
    pages_variants = [None, [["v0.16.0-beta.3", "v0.15.1", "v0.15.0"]],
                      [["v1.16.0-beta.6", "v1.16.0-beta.5"], ["v0.15.1"]], [[]],
                      [["v1.16.0-beta.6"], ["v1.16.0-beta.1"]]]
    assets = {"v0.15.1": F, "v0.16.0-beta.3": F, "v1.16.0-beta.6": ["x.addon64"], "v0.15.0": F[:1]}
    latests = [None, J(rel(FR, "v0.15.1", F)), J(rel(FR, "v1.16.0-beta.6", F)), S404, J([1])]
    seen = 0
    for api in api_lists:
        for pv in pages_variants:
            for lt in latests[:3] if pv is None else latests[:1]:
                net = feeder_net(api, lt, pv, assets, latest_tag="v0.15.1")
                for pre, tag in ((False, ""), (True, ""), (False, "v0.15.1"), (False, "v0.15.0"),
                                 (False, "v9.9.9"), (True, "v0.16.0-beta.3")):
                    seen += 1
                    yield {"op": "resolve_feeder", "dir": d(), "prerelease": pre, "tag": tag, "net": net}
                yield {"op": "feeder_releases", "dir": d(), "net": net}
    for pv in pages_variants:
        for lt in ("v0.15.1", "v1.0-beta", None, ""):
            net = feeder_net(None, None, pv, assets, latest_tag=lt)
            for pre, tag in ((False, ""), (True, ""), (False, "v0.15.1"), (False, "nope")):
                yield {"op": "feeder_html", "dir": d(), "prerelease": pre, "tag": tag, "net": net}
    # a fresh cache answers without a request
    yield {"op": "resolve_feeder", "dir": d(), "net": {},
           "setup": [cache_file(sources.FEEDER_LIST_API, json.dumps(good), 60)]}
    yield {"op": "resolve_feeder", "dir": d(), "net": {sources.FEEDER_LIST_API: S503},
           "setup": [cache_file(sources.FEEDER_LIST_API, json.dumps(all_beta), 9e4)]}


def single_requests(d):
    BR, UP, SA, RX = "NIGos/dlss5-bridge", "matiasLombo/neural-upstream", sources.STANDALONE_REPO, \
        "lunks/dxvk-remix-plus-dlssnr"
    variants = {
        "resolve_bridge": (sources.BRIDGE_API, BR, [
            rel(BR, "v1.5", ["dlss5-bridge.addon64", "readme.txt"]), rel(BR, "v1.5", ["X.ADDON64"]),
            rel(BR, "v1.5", ["a.addon32"]), rel(BR, "v1.5", []), {"assets": [{"name": "b.addon64",
                                                                              "browser_download_url": 5}]}]),
        "resolve_upstream": (sources.UPSTREAM_API, UP, [
            rel(UP, "v2", ["nvngx.dll.addon64"]), rel(UP, "v2", ["NVNGX.DLL.ADDON64"]),
            rel(UP, "v2", ["nvngx.dll"]), rel(UP, "nightly-77", ["nvngx.dll.addon64", "nvngx.dll.addon64"])]),
        "resolve_standalone": (sources.STANDALONE_API, SA, [
            rel(SA, "v2.0.0", list(sources.STANDALONE_ASSETS)),
            rel(SA, "v2.2.0", ["DLSS5-ReShade-AIO-v2.2.0-64-bit.zip", "DLSS5-ReShade-AIO-v2.2.0-32-bit.zip"]),
            rel(SA, "v2.3.0", ["DLSS5-ReShade-AIO-v2.3.0-32-bit.zip", "Other-64-BIT.ZIP"]),
            rel(SA, "v2.3.0", ["nvngx.dll", "DLSS5_AIO_Feed.fx"]),
            rel(SA, "v2.0.0", list(sources.STANDALONE_ASSETS) + ["x-64-bit.zip"]),
            {"tag_name": "v3", "assets": [{"name": 5, "browser_download_url": "u"}]}]),
        "resolve_remix_runtime": (sources.REMIX_RUNTIME_API, RX, [
            rel(RX, "v1", ["d3d9.dll", "remix_nvngx.dll"]), rel(RX, "v1", ["d3d9.dll"]),
            rel(RX, "v1", ["remix_nvngx.dll", "d3d9.dll", "extra.zip"]), rel(RX, "v1", [])]),
    }
    for op, (api, repo, rels) in variants.items():
        answers = [J(r) for r in rels] + [J(h) for h in HOSTILE] + [S403, DOWN, CVF, S404, _ok("<html>")]
        for a in answers:
            yield {"op": op, "dir": d(), "net": {api: a}}
        # the API out of reach: github.com's pages and redirects
        tag = "v2.2.0" if op == "resolve_standalone" else "v9"
        names = {"resolve_bridge": ["fall.addon64"], "resolve_upstream": ["nvngx.dll.addon64"],
                 "resolve_standalone": [f"DLSS5-ReShade-AIO-{tag}-64-bit.zip"],
                 "resolve_remix_runtime": ["d3d9.dll", "remix_nvngx.dll"]}[op]
        guess = f"{GH}/{SA}/releases/download/{tag}/DLSS5-ReShade-AIO-{tag}-64-bit.zip"
        for lt in (tag, None):
            for guess_ok in (True, False):
                net = {api: S403, sources.EXPANDED_ASSETS.format(repo=repo, tag=tag): assets_page(repo, tag, names),
                       guess: {"status": 200} if guess_ok else S404}
                if lt:
                    net[f"{GH}/{repo}/releases/latest"] = latest(repo, lt)
                yield {"op": op, "dir": d(), "net": net}
        yield {"op": op, "dir": d(), "net": {api: S403}, "setup": [cache_file(api, json.dumps(rels[0]), 9e5)]}


def uplift_requests(d):
    UR = "ghostinthecamera/GITC-Uplift"
    Z = "GITC-Uplift-1.3.0.zip"
    rels = [
        [rel(UR, "v1.3.0", [Z, "SHA256SUMS.txt"], published="2026-11-10"),
         rel(UR, "v1.2.0", ["GITC-Uplift-1.2.0.zip"], published="2026-11-01")],
        [rel(UR, "v1.2.0", ["GITC-Uplift-1.2.0.zip"], published="2026-11-01"),
         rel(UR, "v1.3.0", [Z], published="2026-11-10")],
        [rel(UR, "v1.4.0-beta", ["GITC-Uplift-1.4.0-beta.zip"], pre=True, published="2026-11-20"),
         rel(UR, "v1.3.0", [Z], published="2026-11-10", draft=True),
         rel(UR, "v1.2.0", ["gitc-uplift-V1.2.0.ZIP", "SHA256SUMS.txt"], published="2026-11-01")],
        [rel(UR, "v1", ["Uplift.zip", "GITC-Uplift-.zip", "GITC-Uplift-x.zip", "GITC-Uplift-1.0.zip\n"])],
        [rel(UR, "v1", ["GITC-Uplift-1.0.zip"])],
        [{"tag_name": None, "assets": [{"name": Z, "browser_download_url": ""}, {"name": "GITC-Uplift-2.zip",
                                                                               "browser_download_url": "u"}]}],
        [{"tag_name": 7, "assets": [{"name": Z, "browser_download_url": "u"}], "published_at": 5},
         {"tag_name": "a", "assets": [{"name": Z, "browser_download_url": "w"}], "published_at": "x"}],
        [{"tag_name": "b", "assets": "GITC", "published_at": None}, {"assets": None}],
        [{"tag_name": "c", "assets": 5}],
        [{"tag_name": "d", "assets": [5, {"name": None, "browser_download_url": "q"},
                                      {"browser_download_url": "z"}]}],
        [{"tag_name": "e", "assets": [{"name": Z, "browser_download_url": "u"}],
          "published_at": [1, 2]}, {"tag_name": "f", "assets": [], "published_at": [1, "a"]}],
        [{"tag_name": "g", "assets": [{"name": Z, "browser_download_url": "u"},
                                      {"name": "SHA256SUMS.txt", "browser_download_url": None}]}],
        [], {}, "x", None, [None, 1, "s"],
    ]
    caches = [[], [{"path": "cache/GITC-Uplift-1.1.0.zip", "text": "z", "age": 500},
                   {"path": "cache/GITC-Uplift-1.0.0.zip", "text": "z", "age": 100},
                   {"path": "cache/gitc-uplift-v0.9.zip", "text": "z", "age": 1000},
                   {"path": "cache/GITC-Uplift-notes.txt", "text": "z", "age": 1},
                   {"path": "cache/GITC-Uplift-.zip", "text": "z", "age": 1}],
              [{"path": "cache/GITC-Uplift-1 2 \u00e9.zip", "text": "z", "age": 5}],
              [{"path": "cache", "text": "not a folder"}]]
    for r in rels:
        yield {"op": "resolve_uplift", "dir": d(), "net": {sources.UPLIFT_API: J(r)}}
    for api in (S403, DOWN, _ok("<html>"), J([])):
        for c in caches:
            yield {"op": "resolve_uplift", "dir": d(), "net": {sources.UPLIFT_API: api}, "setup": c}


def reshade_requests(d):
    H, T = sources.RESHADE_HOME, sources.RESHADE_TAGS_API
    page = '<a href="/downloads/ReShade_Setup_6.4.1_Addon.exe">Download</a>'
    homes = [[_ok(page)], [_ok("no link")], [S503], [_x(E("HTTPError", "Forbidden", code=403, body=page))],
             [_x(E("HTTPError", "Not Found", code=404, body="x"))], [DOWN], [S503, S503, S503, _ok(page)],
             [_ok('<a href="/downloads/ReShade_Setup_6.5.0.1_Addon.exe">'
                  '<a href="/downloads/ReShade_Setup_7.0_Addon.exe">')],
             [_ok('/downloads/ReShade_Setup_\u0661.\u0662_Addon.exe')], [_ok(hx="ff2f646f776e")]]
    tags = [J([{"name": "v6.4.1"}, {"name": "v6.4.0"}]), J([{"name": "nightly"}, {"name": "v7"}, {"name": "v7.0"}]),
            J([]), J({"a": 1}), J(["x"]), J([{"name": 6.4}]), J([{"name": None}, {"name": "v6.1.0"}]),
            S403, DOWN, _ok("<html>"), _ok(hx="ff")]
    caches = [[], [{"path": "cache/ReShade_Setup_6.3.0_Addon.exe", "text": "MZ"},
                   {"path": "cache/ReShade_Setup_6.10.0_Addon.exe", "text": "MZ"},
                   {"path": "cache/reshade_setup_6.9.9_addon.EXE", "text": "MZ"}],
              [{"path": "cache/ReShade_Setup_6.x_Addon.exe", "text": "MZ"}],
              [{"path": "cache/ReShade_Setup__Addon.exe", "text": "MZ"}],
              [{"path": "cache/ReShade_Setup_6_1_Addon.exe", "text": "MZ"},
               {"path": "cache/ReShade_Setup_6.01_Addon.exe", "text": "MZ"},
               {"path": "cache/ReShade_Setup_6.1_Addon.exe", "text": "MZ"}],
              [{"path": "cache/ReShade_Setup_ 6 .+1_Addon.exe", "text": "MZ"}],
              [{"path": "cache", "text": "file"}]]
    for h in homes:
        for t in (tags[:2] if h in homes[:1] else tags):
            yield {"op": "resolve_reshade", "dir": d(), "net": {H: h, T: t}}
    for c in caches:
        yield {"op": "resolve_reshade", "dir": d(), "net": {H: [S503], T: S403}, "setup": c}


def rhi_requests(d):
    RR = sources.RHI_REPO
    def r(tag, names):
        return rel(RR, tag, names)
    full = [r("renodx-dlss5-5.2.1", ["renodx-dlss5-5.2.1.zip"]), r("renodx-dlss5-4.55", ["a.zip", "b.zip"]),
            r("renodx-dlss5-4.60", ["c.zip", "notes.txt"]), r("renodx-dlss-SF-1.0", ["sf.zip"]),
            r("dlssnr-310.8.0", ["nr.zip"]), r("dlssnr-310.10.0", ["nr2.zip"]), r("dlssg-310.9.1", ["g.ZIP", "g.zip"]),
            r("dlss-310.4.0", ["d.zip"]), r("dlss-", ["e.zip"]), r("other-1.0", ["o.zip"]),
            r("dlssd-1.0", ["dd.zip"]), r("renodx-dlss5", ["bare.zip"])]
    apis = [J(full), J([]), J(full[:3]), S403, DOWN, J({"x": 1}), J("s"), J(None), J(5),
            J([{"tag_name": 5}]), J([{"assets": []}]), J([{"tag_name": "dlss-1", "assets": [{"name": "a.zip"}]}]),
            J([{"tag_name": "dlss-1", "assets": [{"name": 1, "browser_download_url": "u"}]}]),
            J([{"tag_name": "x-1", "assets": 5}]), J([{"tag_name": "dlss-1", "assets": None}]),
            J([{"tag_name": "dlss-1", "assets": [{"name": "a.zip", "browser_download_url": "u", "size": None}]}])]
    nvidia = {f"{GH}/{sources.NVIDIA_DLSS_REPO}/releases/latest": latest(sources.NVIDIA_DLSS_REPO, "v310.4.0")}
    tags1 = ["renodx-dlss5-5.2.1", "renodx-dlss5-5.1", "renodx-dlss5-5.0", "renodx-dlss5-4.9", "dlssnr-310.8.0",
             "dlssg-310.9.1", "renodx-dlss-SF-1.0", "dlss-310.4.0", "junk-1"]
    tags2 = ["renodx-dlss5-4.70", "renodx-dlss5-4.60", "renodx-dlss5-4.60", "dlssnr-310.5.0",
             "renodx-dlss5-4.55%2B"]
    tags3 = ["renodx-dlss5-4.55", "dlssnr-1"]
    html = {}
    for i, tags in enumerate((tags1, tags2, tags3), 1):
        html[sources.RELEASES_PAGE.format(repo=RR, page=i)] = tags_page(RR, tags)
    for t in set(tags1 + tags2 + tags3):
        from urllib.parse import unquote
        tt = unquote(t)
        names = [] if tt == "dlssg-310.9.1" else [f"{tt}.zip", "readme.md"]
        html[sources.EXPANDED_ASSETS.format(repo=RR, tag=tt)] = assets_page(RR, tt, names)
    for api in apis:
        for extra in ({}, nvidia, html, {**html, **nvidia}):
            net = {sources.RHI_API: api, **extra}
            yield {"op": "rhi_catalog", "dir": d(), "net": net}
        yield {"op": "rhi_catalog_twice", "dir": d(), "net": {sources.RHI_API: api, **nvidia}}
        yield {"op": "rhi_catalog_twice", "dir": d(), "force": True, "net": {sources.RHI_API: api, **nvidia}}
    for extra in ({}, html, {k: v for k, v in html.items() if "page=3" not in k}):
        yield {"op": "rhi_html_catalog", "dir": d(), "net": extra}
    for spec in (latest(sources.NVIDIA_DLSS_REPO, "v310.4.0"), latest(sources.NVIDIA_DLSS_REPO, "Vv1"),
                 latest(sources.NVIDIA_DLSS_REPO, "310"), S404, [S404, latest(sources.NVIDIA_DLSS_REPO, "v2")]):
        yield {"op": "nvidia_dlss", "dir": d(), "net": {f"{GH}/{sources.NVIDIA_DLSS_REPO}/releases/latest": spec}}


# --- fix round (PORTING.md "Fixed in the port") ---------------------------
# The Python twin of the port's fixes, applied in the diff only:
#   sources-cache   an api-cache file that is not UTF-8 or nests too deep
#                   is a corrupt cache (refetched; no fallback to it)
#   sources-reshade reshade.me is asked once per pass and a 5xx keeps its
#                   body (core/'s _get retried it and raised Unavailable)
#   net-host        url.split("/")[2] is the whole URL when it is short
import contextlib  # noqa: E402
import pathlib  # noqa: E402

from . import net as _netdiff  # noqa: E402

_RT = pathlib.Path.read_text
_GET = sources._get


@contextlib.contextmanager
def twin(reshade=True):
    def rt(self, *a, **kw):
        if self.parent == sources._API_CACHE:
            try:
                text = _RT(self, *a, **kw)
            except UnicodeDecodeError as e:
                raise OSError(str(e)) from None
            try:
                json.loads(text)
            except RecursionError:
                raise OSError("nested too deep") from None
            except ValueError:
                pass
            return text
        return _RT(self, *a, **kw)

    def get(url, timeout=60, attempts=3):
        if reshade and url == sources.RESHADE_HOME:
            saved = sources.RETRY_CODES
            sources.RETRY_CODES = ()
            try:
                return _GET(url, timeout, 1)
            finally:
                sources.RETRY_CODES = saved
        return _GET(url, timeout, attempts)
    pathlib.Path.read_text, sources._get = rt, get
    try:
        with _netdiff.twin():
            yield
    finally:
        pathlib.Path.read_text, sources._get = _RT, _GET


def py_fixed(req):
    op = req.get("op")
    if op in ("is_prerelease", "feeder_key", "renodx_for_feeder", "ver_key", "uplift_sum", "pick",
              "cache_path"):
        return None
    with twin(op == "resolve_reshade"):
        ans = py_answer(_netdiff.with_u(req))
    if op == "resolve_reshade":
        fid = "sources-reshade"
    elif op == "get":
        fid = "net-host"
    else:
        fid = "sources-cache"
    return {"id": fid, "ans": ans}


def FIXED(base):
    U = sources.BRIDGE_API
    body = json.dumps(rel("NIGos/dlss5-bridge", "v1.5", ["dlss5-bridge.addon64"]))
    out = []
    n = [0]

    def d():
        n[0] += 1
        return str(base / "fix" / f"{n[0]:03d}")
    # a fresh cache that is not UTF-8: core/ raises, the port refetches
    req = {"op": "json", "dir": d(), "url": U, "net": {U: J(json.loads(body))},
           "setup": [{"path": "api/" + cache_name(U), "hex": "7b22ff227d", "age": 60}]}
    a, tw = py_answer(req), py_fixed(req)["ans"]
    assert a.get("err") == "UnicodeDecodeError" and tw["ok"] == json.loads(body), (a, tw)
    out.append({"id": "sources-cache", "req": req, "py": a, "rs": tw})
    req = {"op": "cached_json", "dir": d(), "url": U,
           "setup": [cache_file(U, "[" * 2999 + "]" * 2999, 60)]}
    a, tw = py_answer(req), py_fixed(req)["ans"]
    assert a.get("err") == "RecursionError" and tw["ok"] is None, (a, tw)
    out.append({"id": "sources-cache", "req": req, "py": a, "rs": tw})
    # reshade.me's 500 with the page in it is an answer, asked 3 times at most
    H, T = sources.RESHADE_HOME, sources.RESHADE_TAGS_API
    page = '<a href="/downloads/ReShade_Setup_6.4.1_Addon.exe">Download</a>'
    req = {"op": "resolve_reshade", "dir": d(),
           "net": {H: [_x(E("HTTPError", "Internal Server Error", code=500, body=page))], T: S403}}
    a, tw = py_answer(req), py_fixed(req)["ans"]
    assert "err" in a and len(a["calls"]) > 3, a
    assert tw["ok"] == ["6.4.1", H + "/downloads/ReShade_Setup_6.4.1_Addon.exe"] and len(tw["calls"]) == 1, tw
    out.append({"id": "sources-reshade", "req": req, "py": a, "rs": tw})
    # a malformed URL: the error names it instead of IndexError
    req = {"op": "get", "dir": d(), "url": "x:y", "attempts": 1, "net": {"x:y": DOWN}}
    a, tw = py_answer(req), py_fixed(req)["ans"]
    assert a.get("err") == "IndexError" and tw.get("err") != "IndexError", (a, tw)
    out.append({"id": "net-host", "req": req, "py": a, "rs": tw})
    return out
