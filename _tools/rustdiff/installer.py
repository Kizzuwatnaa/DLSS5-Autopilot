r"""core/installer.py against the port. Phase 1: the decisions - Options
and its defaults, reliability, the proxy/DXVK/split choices, check_supported,
plan, the record readers (_previous_manifest/_route/_previously_ours,
options_from_manifest) over every shape of record a foreign writer could
leave (#69), other_ngx_hooks/hook_warning, foreign_lumenite, remix_state,
_is_reshade, _is_win64_dll, _ver/_vkey/_swapped, cause_of, record_lost,
_no_record_text and preview_lines - on fixtures and, read-only, on this
machine's game folders. The card is given ("gpu", "no_dlss"); the settings
file is a scratch one. Then preview() (caches, registry, running programs
and the other GPU all given per question), the failure record
(note/clear/last_failure on a pinned clock) and the refusals at the top of
install() - Python's real install(), stopped by a sentinel after preflight.
"""
from __future__ import annotations

import dataclasses
import json
import shutil
import sys
from pathlib import Path

from core import gpu, gpupref, installer as ins, net, optiscaler, prefs, sources, watch, wincrash

from . import make_pe, touch
from .games import game_of, mark

ROUTES = ["feeder", "native", "bridge", "optiscaler", "renodx", "upstream", "standalone", "remix", "uplift"]
APIS = ["DX8", "DX9", "DX10", "DX11", "DX12", "Vulkan", "OpenGL", "Unknown", "?", "", None, 5]


def jv(v):
    """A value as the probe prints it: strings marked, dict keys str()'d."""
    if isinstance(v, str):
        return mark(v)
    if isinstance(v, (list, tuple)):
        return [jv(x) for x in v]
    if isinstance(v, dict):
        return {mark(str(k) if not isinstance(k, str) else k): jv(x) for k, x in v.items()}
    if isinstance(v, Path):
        return mark(str(v))
    if isinstance(v, int) and not isinstance(v, bool) and not -2**63 <= v < 2**63:
        return {"bigint": str(v)}
    return v


def res(fn, conv=lambda v: v):
    try:
        return {"ok": conv(fn())}
    except Exception as e:      # an uncaught exception is an answer too
        return {"err": type(e).__name__}


def opt_of(v: dict) -> ins.Options:
    kw = {k: x for k, x in (v or {}).items()}
    return ins.Options(**kw)


def opts_json(o: ins.Options):
    d = dataclasses.asdict(o)
    return jv({k: (str(x) if isinstance(x, Path) else x) for k, x in d.items()})


_saved = (gpu.detect, gpu.no_dlss_here, prefs.FILE, ins._running_processes, gpupref.other_gpu, net.CACHE,
          sources._API_CACHE, sys.modules.get("winreg"), wincrash.elevated, ins.LAUNCH_CRASHES, watch.RECORD)


def world(req):
    (gpu.detect, gpu.no_dlss_here, prefs.FILE, ins._running_processes, gpupref.other_gpu, net.CACHE,
     sources._API_CACHE, sys.modules["winreg"], wincrash.elevated, ins.LAUNCH_CRASHES, watch.RECORD) = _saved
    if "crashes" in req:
        ins.LAUNCH_CRASHES = Path(req["crashes"])
    if "sightings" in req:
        watch.RECORD = Path(req["sightings"])
    if "running" in req:
        run = set(req["running"])
        ins._running_processes = lambda: set(run)
    if "other_gpu" in req:
        og = req["other_gpu"]
        gpupref.other_gpu = lambda: og
    if "cache" in req:
        net.CACHE = Path(req["cache"])
        sources._API_CACHE = Path(req["api_cache"])
    if "reg" in req:
        from .vulkan import FakeWinreg
        sys.modules["winreg"] = FakeWinreg(req["reg"])
        el = bool(req.get("elevated", False))
        wincrash.elevated = lambda: el
    if "gpu" in req:
        g = tuple(req["gpu"])
        gpu.detect = lambda: g
    if "no_dlss" in req:
        nd = req["no_dlss"]
        gpu.no_dlss_here = lambda: nd
    if req.get("prefs"):
        prefs.FILE = Path(req["prefs"])
        prefs._good.clear()


def _answer(req):
    op = req["op"]
    if op == "consts":
        names = [ins.MANIFEST, ins.UPLIFT_RESHADE_MIN, ins.FEEDER_ADDON64, ins.FEEDER_ADDON32, ins.FEEDER_HOST,
                 ins.FEEDER_FX, ins.RENODX, ins.RENODX_SF, ins.UPSTREAM_ADDON, ins.STANDALONE_ADDON,
                 ins.STANDALONE_BRIDGE, ins.STANDALONE_FX, ins.UPLIFT_DIR, ins.DLSSG, ins.DLSSD, ins.VORT_FX,
                 ins.VORT_TEXTURE, ins.DLSSNR, ins.DLSS, ins.HOST_DIR, ins.FEEDER_HELPER64, ins.FEEDER_HELPER_MIN,
                 ins.REMIX_RUNTIME, ins.REMIX_NVNGX, str(ins.SHADERS), str(ins.INCLUDE), str(ins.VORT_INCLUDE),
                 str(ins.TEXTURES), ins.BRIDGE_ADDON, ins.LEGACY_BRIDGE_ADDON, ins.BRIDGE_CFG, ins.BACKUP_SUFFIX,
                 ins.SUPERSEDED_SUFFIX, ins.SIDELINE_SUFFIX, ins.ORPHAN_SUFFIX, ins.OPTI_LOG_DIR, ins.VULKAN_LAYER,
                 ins.LUMENITE_MARKER, ins.NO_RECORD_HEAD, ins.RECORD_LOST_HEAD, ins.MFG_NO_DLSSG, ins.MFG_FSR_FG]
        return {
            "OTHER_NGX_HOOKS": list(ins.OTHER_NGX_HOOKS), "RESHADE_PROXIES": list(ins.RESHADE_PROXIES),
            "RESHADE_PROXY_HELP": [list(x) for x in ins.RESHADE_PROXY_HELP.items()],
            "RUNTIME_ARTIFACTS": list(ins.RUNTIME_ARTIFACTS), "ROLLBACK_HEADS": list(ins.ROLLBACK_HEADS),
            "ROUTE_ADDONS": [[r, list(n)] for r, n in ins.ROUTE_ADDONS.items()],
            "names": names, "SIDELINE": list(ins.SIDELINE), "LEGACY_MANIFESTS": list(ins.LEGACY_MANIFESTS),
            "LEGACY_BACKUP_SUFFIXES": list(ins.LEGACY_BACKUP_SUFFIXES),
            "LUMENITE_PROVIDER_FX": [list(x) for x in ins.LUMENITE_PROVIDER_FX.items()],
            "LUMENITE_INCLUDES": list(ins.LUMENITE_INCLUDES), "LUMENITE_TEXTURES": list(ins.LUMENITE_TEXTURES),
            "FAILURE_KEEP": ins.FAILURE_KEEP, "levels": [ins.STABLE, ins.BETA, ins.EXPERIMENTAL],
            "defaults": opts_json(ins.Options()),
        }
    if op == "reliability":
        return list(ins.reliability(game_of(req["game"]), req.get("path", ""), req.get("upscaler", ""),
                                    remix_swap=req.get("remix_swap", False)))
    if op == "proxy_name":
        return jv(ins._proxy_name(req["api"], req.get("chosen", "")))
    if op == "route":
        g = game_of(req["game"])
        o = opt_of(req["opt"])
        via = ins.via_dxvk(g, o)
        sup, why = ins.check_supported(g)
        return {
            "known_api": jv(ins._known_api(g)), "wants": ins.wants_dxvk(g), "uses": ins.uses_dxvk(g, o),
            "api": ins.dxvk_api(g, o), "via": jv([via.api, via.api_why]), "split": ins._split(g, o),
            "feeder_addon": ins._feeder_addon(g, o), "supported": [sup, jv(why)],
            "needs_dlss": ins._opti_needs_dlss(o), "launcher": jv(ins.launcher_warning(g)),
            "plan": res(lambda: ins.plan(g, o), jv),
            "proxy": jv(ins._proxy_name(via.api, o.reshade_proxy)),
        }
    if op == "fov_ini":
        return [mark(ins.foveated_ini(f, req.get("api"), nr)) for f in req["fovs"] for nr in (False, True)]
    if op == "fov_members":
        return [jv([list(x) for x in ins.foveated_members(req["names"], b, ld, vk)])
                for b in req["bases"] for ld in ("dxgi.dll", "version.dll") for vk in (False, True)]
    if op == "fov":
        root = Path(req["root"])
        g = game_of(req["game"])
        o = opt_of(req["opt"])
        return {
            "is_rec": res(lambda: ins._is_foveated_record(root)),
            "record": res(lambda: ins._foveated_record(root), jv),
            "loader": res(lambda: ins.foveated_loader(root), jv),
            "refusal": res(lambda: ins._foveated_refusal(g, o), jv),
            "names": res(lambda: ins._cheeky_names(g, o), jv),
            "hook": res(lambda: ins.hook_warning(root, ins.FOVEATED), jv),
            "plan": res(lambda: ins.plan(g, o), jv),
            "rel": jv(list(ins.reliability(g, ins.FOVEATED, "", remix_swap=False))),
            "dxvk": jv(ins.dxvk_api(g, o)),
            "opts": res(lambda: ins.options_from_manifest(root), lambda v: opts_json(v) if v else None),
        }
    if op == "folder":
        root = Path(req["root"])
        g = game_of(req["game"])
        o = opt_of(req["opt"])
        pre = req.get("pre") or []
        hooks = {}
        for p in ("", ins.STANDALONE, ins.UPLIFT, ins.OPTI, ins.FEEDER):
            hooks[p] = jv([ins.other_ngx_hooks(root, p), ins.hook_warning(root, p)])
        trex, flav, swap = ins.remix_state(g, o)
        lum = [ins.foreign_lumenite(root, ()), ins.foreign_lumenite(root, pre),
               ins.foreign_lumenite(root, (), marker=ins.VORT_FX),
               ins.foreign_lumenite(root, pre, marker=ins.VORT_FX)]
        return {
            "manifest": res(lambda: ins._previous_manifest(root), jv),
            "route": res(lambda: ins._previous_route(root), jv),
            "ours": res(lambda: sorted(ins._previously_ours(root)), jv),
            "hooks": hooks,
            "opts": res(lambda: ins.options_from_manifest(root), lambda v: opts_json(v) if v else None),
            "mode_switch": res(lambda: ins._mode_switch(root, g, o)),
            "lumenite": [jv(x) if x is not None else None for x in lum],
            "is_reshade": [ins._is_reshade(root / n) for n in ins.RESHADE_PROXIES],
            "remix": [jv(trex) if trex is not None else None, flav, swap],
        }
    if op == "texts":
        rep = ins.Report(written=list(req.get("written") or []), sidelined=list(req.get("sidelined") or []),
                         notes=list(req.get("notes") or []), remix=dict(req.get("remix") or {}))
        lines = []
        ins._finish_record(False, rep, lines.append)
        return jv([ins._no_record_text(rep), rep.warnings[0]])
    if op == "record_lost":
        return ins.record_lost(ins.Report(warnings=list(req["warnings"])))
    if op == "cause_of":
        cls = {"InstallError": ins.InstallError, "RuntimeError": RuntimeError, "OSError": OSError}[req["cls"]]
        return jv(ins.cause_of(cls(req["text"])))
    if op == "ver":
        return {"ver": jv(list(ins._ver(req["s"]))), "vkey": res(lambda: jv(list(ins._vkey(req["s"])))),
                "swapped": jv(ins._swapped(req["s"], req["label"]))}
    if op == "win64":
        return jv(list(ins._is_win64_dll(Path(req["path"]), req.get("least", 200_000))))
    if op == "foreign_addons":
        return [list(x) for x in ins._foreign_addons(req["keep"])]
    if op == "failure":
        import types
        ins.LAST_FAILURE.clear()
        clock = {"t": 1000.0}
        saved = ins.time
        ins.time = types.SimpleNamespace(time=lambda: clock["t"])
        kinds = {"InstallError": ins.InstallError, "OSError": OSError, "PermissionError": PermissionError,
                 "ValueError": ValueError, "RuntimeError": RuntimeError, "Unavailable": sources.Unavailable,
                 "RateLimited": sources.RateLimited}
        out = []
        try:
            for st in req["steps"]:
                if st[0] == "now":
                    clock["t"] = st[1]
                elif st[0] == "note":
                    e = kinds[st[2]](st[3])
                    if len(st) > 4:
                        e.__cause__ = kinds[st[4]](st[5])
                    ins.note_failure(Path(st[1]), e)
                elif st[0] == "clear":
                    ins.clear_failure(Path(st[1]))
                else:
                    out.append(ins.last_failure(Path(st[1])))
        finally:
            ins.time = saved
            ins.LAST_FAILURE.clear()
        return jv(out)
    if op == "refuse":
        g, o = game_of(req["game"]), opt_of(req["opt"])

        class _Reached(Exception):
            pass

        real = ins.preflight

        def stop(g_):
            real(g_)
            raise _Reached()
        ins.preflight = stop
        try:
            if req["which"] == "preflight":
                stop(g)
            else:
                ins.install(g, o)
        except _Reached:
            return "reached"
        except Exception as e:
            return {"err": type(e).__name__, "msg": mark(str(e))}
        finally:
            ins.preflight = real
        return "returned"
    if op == "preview":
        pv =ins.preview(game_of(req["game"]), opt_of(req["opt"]))
        return {k: jv(getattr(pv, k)) for k in ("steps", "writes", "backups", "removes", "outside", "blockers",
                                                 "warnings")}
    if op == "wave_b":
        g, o = game_of(req["game"]), opt_of(req["opt"])
        root = g.install_dir
        own = o.own_files if isinstance(o.own_files, dict) else {}
        per = [[mark(ins.own_file_problem(k, own.get(k), g, o)),
                (lambda p: None if p is None else mark(str(p)))(ins._own(o, k))]
               for k in ("dlssnr", "optiscaler", "reshade", "feeder", "bogus")]

        def wrap(f, conv):
            try:
                return {"ok": conv(f())}
            except Exception as e:
                return {"err": type(e).__name__}
        man = wrap(lambda: ins._previous_manifest(root), lambda v: jv(v))
        try:
            m = ins._previous_manifest(root)
            tried = None if m is None else wrap(lambda: ins._tried_proxies(m), lambda v: jv(v))
        except Exception as e:
            tried = {"err": type(e).__name__}
        amd_t, amd_l = ins._amd_switches(req.get("amd_ini", ""), o.hud_untouched, o.nr_off)
        return {
            "files": mark(ins.own_files_problem(g, o)), "per": per,
            "nr_off": mark(ins.nr_off_problem(o)), "hud": ins.hud_applies(g, o), "look": ins.look_applies(o),
            "launch": jv(ins.launch_crash(root)),
            "offer": wrap(lambda: ins.crash_offer(g), lambda d: [d["offer"], mark(d["text"])]),
            "alt": wrap(lambda: ins.alternate_proxy(g), lambda t: [t[0], mark(t[1])]),
            "man": man, "tried": tried,
            "choices": list(ins._proxy_choices(req.get("route", ""), req.get("api", ""))),
            "amd": [mark(amd_t), amd_l],
            "switch": ins.NR_SWITCH_OF.get(o.path),
        }
    if op == "own_zip":
        import hashlib
        net.CACHE = Path(req["dir"]) / "py" / "cache"
        src = Path(req["src"])

        def sha(p):
            try:
                return hashlib.sha256(Path(p).read_bytes()).hexdigest()
            except OSError:
                return ""

        def wrap(f, conv):
            try:
                return {"ok": conv(f())}
            except Exception as e:
                return {"err": type(e).__name__}
        return {"entry": wrap(lambda: ins._own_dlssnr_entry(src),
                              lambda e: [mark(e["label"]), mark(Path(e["url"]).name), sha(e["url"])]),
                "pkg": wrap(lambda: ins._own_package(src), lambda p: [mark(p.name), sha(p)])}
    if op == "remember":
        ins.LAUNCH_CRASHES = Path(req["dir"]) / "py" / "launch-crashes.json"
        ins.LAUNCH_CRASHES.unlink(missing_ok=True)
        out = []
        for root, when, module, code in req["steps"]:
            try:
                ins.remember_launch_crash(root, when, module, code)
                out.append(jv(ins.launch_crash(root)))
            except Exception as e:
                out.append({"err": type(e).__name__})
        f = ins.LAUNCH_CRASHES
        return {"steps": out, "file": mark(f.read_bytes().decode("utf-8", "replace")) if f.is_file() else None}
    if op == "preview_lines":
        return jv(ins.preview_lines(ins.Preview(**req["pv"])))
    raise KeyError(op)


# The probe add-ons both sides install: a fixture folder named by the
# question, else none at all (the build's own copy is not the diff's).
NO_PROBE = "C:\\dlss5-rustdiff-no-probe"


def py_answer(req: dict):
    ins.PROBE_DIR = Path(req.get("probe_dir") or NO_PROBE)
    if req.get("op") == "pre":
        return {"ok": _pre(req)}
    if req.get("op") == "uninstall":
        return {"ok": _uninstall(req)}
    if req.get("op") == "install":
        return {"ok": _install(req)}
    if req.get("op") == "update_all":
        return {"ok": _update_all(req)}
    world(req)
    try:
        return {"ok": _answer(req)}
    except Exception as e:      # an uncaught exception is an answer too
        return {"err": type(e).__name__}
    finally:
        world({})


# ------------------------------------------------------------------ fixtures

def _w(p: Path, data) -> Path:
    p.parent.mkdir(parents=True, exist_ok=True)
    p.write_bytes(data if isinstance(data, bytes) else data.encode("utf-8"))
    return p


def _game(folder, exe=None, **kw):
    g = {"name": "G", "folder": str(folder)}
    if exe is not None:
        g["exe"] = str(exe)
    g.update(kw)
    return g


def _manifests():
    """Every shape of dlss5-autopilot.json a foreign writer could leave."""
    J = json.dumps
    RB = "rolled back: nothing of this install was left in the folder"
    files = ["dxgi.dll", "nvngx_dlss.dll.dlss5-autopilot-backup", "reshade-shaders\\Shaders\\DLSS5_Feed.fx",
             "gitc-uplift.addon64", "x.dlss5kur-yedek", "sub/gitc-uplift-helper64.exe"]
    out = {"none": None}
    for r in ROUTES + ["bogus", 5, ["feeder"], "", None]:
        out[f"path-{r}"] = J({"path": r, "files": files})
    out.update({
        "nopath": J({"files": files}),
        "files-str": J({"files": "abc"}),
        "files-int": J({"files": 5}),
        "files-dict": J({"files": {"a.dll": 1}}),
        "files-null-dosyalar": J({"files": None, "dosyalar": ["old.dll", 7, None]}),
        "files-empty-dosyalar-int": J({"files": [], "dosyalar": 3}),
        "rolled": J({"path": "optiscaler", "notes": [RB], "files": []}),
        "rolled-files": J({"path": "optiscaler", "notes": [RB], "files": ["a"]}),
        "rolled-str": J({"path": "bridge", "notes": "xx" + RB + "yy"}),
        "rolled-dict": J({"path": "bridge", "notes": {RB: 1}}),
        "notes-int": J({"path": "bridge", "notes": 4}),
        "notes-true": J({"path": "bridge", "notes": True}),
        "list": "[1, 2]", "empty-list": "[]", "zero": "0", "str": '"feeder"', "null": "null",
        "bom": b"\xef\xbb\xbf" + J({"path": "native"}).encode(),
        "utf16": J({"path": "native"}).encode("utf-16"),
        "bad-utf8": b'{"path": "nat\xffive"}',
        "truncated": '{"path": "feeder", "files": ["dxgi.dll"',
        "empty": "",
        "deep": "[" * 5000 + "]" * 5000,
        "deep-ok": '{"path":"bridge","x":' + "[" * 500 + "]" * 500 + "}",
        "surrogate": '{"path": "feeder", "files": ["a\\udc80.dll"], "feeder_tag": "\\udc81"}',
        "unicode": '{"path": "feeder", "files": ["\\u00f6zel.dll", "\\u0130.addon64"]}',
        "crlf": '{\r\n"path": "native",\r\n"files": ["a"]\r\n}',
        "huge": J({"path": "feeder", "files": [f"f{i}.dll" for i in range(20000)]}),
    })
    provs = [0, 1, 2, 3, 4, 5, "4", "\u00b2", "\uff14", True, False, -1, 99999999999999999999, 2.0, None, [], "x"]
    for i, p in enumerate(provs):
        out[f"prov-{i}"] = J({"path": "feeder", "provider": p})
    for i, f in enumerate([{"a": 1}, [["a", 1], ["b", [2]]], "ab", 5, [], [[1, 2]], [["k", "v", "w"]], True, 0.0]):
        out[f"feed-{i}"] = J({"path": "feeder", "feed_cfg": f, "nr": f})
    for i, (path, proxy, api) in enumerate([
            ("feeder", "d3d11.dll", "DX11"), ("feeder", "dxgi.dll", "DX9"), ("feeder", "dxgi.dll", "DX8"),
            ("feeder", "dxgi.dll", "DX11"), ("bridge", "winmm.dll", "DX11"), ("optiscaler", "winmm.dll", "DX12"),
            ("optiscaler", "", "DX12"), ("remix", "d3d9.dll", "DX9"), ("native", "opengl32.dll", "OpenGL"),
            ("feeder", 5, "DX11"), ("native", "d3d9.dll", None)]):
        out[f"proxy-{i}"] = J({"path": path, "proxy": proxy, "api": api, "dxvk": True, "upscaler": "fsr" if i % 2 else "",
                               "opti_build": "wilsjo2" if i % 3 else 7, "native_dlss": i % 4 == 0,
                               "keep_game_dlss": i % 2 == 0, "feeder_tag": "v1.18.0" if i % 2 else None,
                               "feed_helper": i % 3 == 0, "fg": 1, "mfg": "yes", "vr": 0, "gpu_pref_on": i % 5 == 0,
                               "feeder_prerelease": [1]})
    for i, comp in enumerate([{"remix_runtime": "x", "dlssd": "310.4"}, {"remix_runtime": ""}, "notadict",
                              {"remix_runtime": 1, "remix_runtime_stamp": [100, 5]},
                              {"remix_runtime": 1, "remix_runtime_stamp": [True]},
                              {"remix_runtime": 1, "remix_runtime_stamp": "x"}, None, [1]]):
        out[f"comp-{i}"] = J({"path": "remix", "components": comp})
    for i, fg in enumerate([{"recipe": "sm86", "files": ["dlssg_sm86.ini", "version.dll"]},
                            {"recipe": "enabler", "files": ["x.dll"]}, {"recipe": "nope", "files": []},
                            {"recipe": "sm86", "files": 5}, "str", {"recipe": "sm86-winmm", "files": ["winmm.dll"]}]):
        out[f"ownfg-{i}"] = J({"path": "optiscaler", "own_fg": fg})
        out[f"ownfg-feeder-{i}"] = J({"path": "feeder", "own_fg": fg})
    for fh in (True, False, None, "x"):
        out[f"helper-{fh}"] = J({"path": "feeder", "feed_helper": fh})
    for pr in (True, False, None, 0, 1, "", "no", []):
        out[f"probe-{pr}"] = J({"path": "native", "probe": pr})
    out["helper-bridge"] = J({"path": "bridge", "feed_helper": True})
    # fix round: carried-provider, carried-proxy
    out["provider-sup2"] = J({"path": "feeder", "provider": "\u00b2"})
    out["provider-huge"] = J({"path": "feeder", "provider": "9" * 5000})
    out["opti-proxy-int"] = J({"path": "optiscaler", "proxy": 5})
    out["opti-proxy-path"] = J({"path": "optiscaler", "proxy": "..\\x.dll"})
    # the highlight dials' bounds (a 0..=99 mutation went uncaught)
    for i, (s, t) in enumerate([(100, 0), (101, -1), (99, 1)]):
        out[f"hp-{i}"] = J({"path": "feeder", "highlight_protect": True,
                            "highlight_strength": s, "highlight_threshold": t})
    return out


def _folder_files(base: Path, i: int, root: Path):
    """Extra files laid out in some of the fixture folders."""
    if i % 3 == 0:
        for n in ("OptiScaler.ini", "nvngx.dll", "Foo.addon64", "luma.addon", "gitc-uplift.addon64",
                  "dlssg_sm86.ini", "DLSSNR-Companion.addon64", "dlss5-feed.addon64", "x.addon32"):
            touch(root / n, b"x")
    if i % 3 == 1:
        for n in ("a.addon64", "b.addon64", "c.addon64", "d.addon64", "e.addon64", "f.addon64",
                  "nvngx.dll_dlssnr.dll", "version.dll"):
            touch(root / n, b"x")
        (root / "dir.addon64").mkdir(exist_ok=True)
    if i % 4 == 0:
        _w(root / "reshade-shaders" / "Shaders" / "lumenite_Kernel.fx", "x")
    if i % 4 == 1:
        _w(root / "reshade-shaders" / "Shaders" / "Sub" / "LUMENITE_KERNEL.FX", "x")
        _w(root / "reshade-shaders" / "Shaders" / "vort_Motion.fx", "x")
    if i % 4 == 2:
        _w(root / "reshade-shaders" / "Textures" / "vort_motion.fx" / "x", "x")
    if i % 5 == 0:
        _w(root / "dxgi.dll", b"\0" * (1 << 20) + b"ReShade")
        _w(root / "d3d11.dll", b"ReShade")
        _w(root / "opengl32.dll", b"\0" * (1 << 20) + b"Re")
    if i % 5 == 1:
        _w(root / ".trex" / "d3d9.dll", b"\0" * 100 + b"rtx.neuralRendering" + b"\0" * 10)
    if i % 5 == 2:
        _w(root / "sub" / ".trex" / "d3d9.dll", b"\0" * 100)
    if i % 6 == 0:
        _w(root / "ReShadePreset.ini", "[DLSS5_Feed.fx]\nPreprocessorDefinitions=DLSS5_MV_PROVIDER=4\n")
    if i % 6 == 1:
        _w(root / "ReShadePreset.ini", "PreprocessorDefinitions=DLSS5_MV_PROVIDER=3,X=1\n")
    if i % 6 == 2:
        _w(root / "ReShadePreset.ini", "PreprocessorDefinitions=DLSS5_MV_PROVIDER=9\n")


def requests(base: Path, games: list[Path]):
    yield {"op": "consts"}
    pf = base / "settings.json"
    _w(pf, json.dumps({"own_fg_forgotten": ["sm86-winmm"]}))

    # ---- reliability: every route x api x bitness x upscaler x swap
    for path in ROUTES + ["x"]:
        for api in APIS:
            for bits in (64, 32, None, 32.0, True):
                for up in ("", "fsr", "xess"):
                    for sw in (False, True):
                        if sw and path != "remix":
                            continue
                        yield {"op": "reliability", "game": _game(base, api=api, bitness=bits),
                               "path": path, "upscaler": up, "remix_swap": sw}

    for api in APIS + ["vulkan"]:
        for ch in ("", "dxgi.dll", "d3d9.dll", "opengl32.dll", "dinput8.dll", "DXGI.DLL", "d3d12.dll"):
            yield {"op": "proxy_name", "api": api, "chosen": ch}

    # ---- route: games x options (dxvk, split, plan, supported)
    gdir = base / "games"
    exes = {
        "plain": make_pe(gdir / "plain" / "Game.exe", 64, imports=["dxgi.dll"]),
        "mgsv": make_pe(gdir / "mgsv" / "mgsvtpp.exe", 64),
        "launcher": make_pe(gdir / "launcher" / "GameLauncher.exe", 64),
        "launcher-real": make_pe(gdir / "launcher2" / "GTAVLauncher.exe", 64),
        "mfg": make_pe(gdir / "mfg" / "Mfg.exe", 64, imports=["dinput8.dll", "version.dll"]),
        "re": make_pe(gdir / "re" / "re2.exe", 64, imports=["dinput8.dll"]),
    }
    make_pe(gdir / "launcher2" / "GTA5.exe", 64)
    touch(gdir / "re" / "re_chunk_000.pak", b"x")
    make_pe(gdir / "plugins-game" / "x.exe", 64)
    touch(gdir / "mfg" / "nvngx_dlssg.dll", b"x")
    _w(gdir / "mfg" / "plugins" / "x.asi", "x")
    trexg = gdir / "remixg"
    _w(trexg / ".trex" / "d3d9.dll", b"\0" * 50 + b"rtx.neuralUplift")
    make_pe(trexg / "g.exe", 32)
    games_ = []
    for key, exe in exes.items():
        for api in ("DX11", "DX9", "DX8", "DX12", "Vulkan", "OpenGL", "DX10", "?", None):
            for bits in (64, 32, None):
                for det in ("", "DX11", "DX9", None):
                    games_.append(_game(exe.parent, exe, api=api, bitness=bits, api_detected=det))
    games_ += [_game(base), _game(base, exes["plain"], error="broken exe", bitness=64, api="DX11"),
               _game(base, exes["plain"], exe_warning="xbox", bitness=None, api="DX11"),
               _game(base, exes["plain"], exe_warning="xbox", bitness=64, api="DX12"),
               _game(base, exes["plain"], exe_warning="xbox", bitness=64, api="Foo"),
               _game(base, exes["plain"], error=0, bitness=64, api="DX12"),
               _game(trexg, trexg / "g.exe", api="DX9", bitness=32),
               _game(base, exes["launcher"], candidates=[], api="DX11", bitness=64)]
    opts = []
    for path in ROUTES:
        opts.append({"path": path})
        opts.append({"path": path, "dxvk": True, "reshade_proxy": "d3d11.dll", "dlssd": "310.4", "mfg": True})
    opts += [{"path": "feeder", "feed_helper": True, "provider": 2}, {"path": "feeder", "provider": 4},
             {"path": "feeder", "provider": 0}, {"path": "feeder", "provider": 5, "mfg": True},
             {"path": "optiscaler", "upscaler": "fsr"}, {"path": "optiscaler", "upscaler": "xess", "native_dlss": True},
             {"path": "optiscaler", "opti_build": "wilsjo2-mfg", "own_fg": "sm86"},
             {"path": "optiscaler", "opti_build": "nope", "own_fg": "nope"},
             {"path": "remix", "remix_swap": True}, {"path": "bridge", "dxvk": True, "mfg": True}]
    for gi, g in enumerate(games_):
        for oi, o in enumerate(opts):
            if (gi + oi) % 3:        # every game meets a third of the options
                continue
            yield {"op": "route", "game": g, "opt": o, "gpu": ["NVIDIA GeForce RTX 4060 Ti", 89 if gi % 2 else 120]}
    for o in opts:
        for sm in (89, 86, None):
            yield {"op": "route", "game": _game(exes["mfg"].parent, exes["mfg"], api="DX12", bitness=64),
                   "opt": dict(o, mfg=True), "gpu": ["x", sm]}

    # ---- folder: every record shape x the folder's own files
    fdir = base / "folders"
    for i, (name, man) in enumerate(_manifests().items()):
        root = fdir / f"f{i}"
        root.mkdir(parents=True, exist_ok=True)
        exe = make_pe(root / "game.exe", 64)
        if man is not None:
            target = ins.LEGACY_MANIFESTS[i % 2] if i % 7 == 3 else ins.MANIFEST
            _w(root / target, man)
            if i % 11 == 5:
                _w(root / ins.LEGACY_MANIFESTS[1], json.dumps({"path": "upstream", "files": ["old.dll"]}))
        if name == "comp-3":
            _w(root / ".trex" / "d3d9.dll", b"\0" * 100)
        if name == "comp-4":
            _w(root / ".trex" / "d3d9.dll", b"\0" * 1)
        _folder_files(base, i, root)
        g = _game(root, exe, api="DX11", bitness=64)
        pre = ["reshade-shaders/Shaders/lumenite_Kernel.fx", "reshade-shaders/Shaders/vort_Motion.fx"] if i % 2 else ["x"]
        for o in ({"path": "feeder"}, {"path": "feeder", "feed_helper": True}, {"path": "remix", "remix_swap": True}):
            yield {"op": "folder", "root": str(root), "game": g, "opt": o, "pre": pre, "prefs": str(pf)}
    # a folder that is not there; a file where the folder goes
    yield {"op": "folder", "root": str(base / "missing"), "game": _game(base / "missing"), "opt": {}, "prefs": str(pf)}
    touch(base / "afile", b"x")
    yield {"op": "folder", "root": str(base / "afile"), "game": _game(base / "afile"), "opt": {}, "prefs": str(pf)}
    # a manifest that is a folder; one that cannot be read (locked by attrs is not enough: a folder)
    (base / "mdir" / ins.MANIFEST).mkdir(parents=True, exist_ok=True)
    _w(base / "mdir" / ins.LEGACY_MANIFESTS[0], json.dumps({"path": "native"}))
    yield {"op": "folder", "root": str(base / "mdir"), "game": _game(base / "mdir"), "opt": {}, "prefs": str(pf)}

    # ---- texts
    W = [[], ["dxgi.dll"], ["dxgi.dll", "nvngx_dlss.dll.dlss5-autopilot-backup", "a.dlss5kur-yedek",
                            "b.dlss5-installer-backup", "c.dll"]]
    S = [[], ["d3dcompiler_47.dll"], ["a.dll", "b.dll"]]
    R = [{}, {"conf": "rtx.conf", "key": "rtx.neuralRendering.enable"}, {"conf": "c"}, {"conf": "", "key": "k"},
         {"conf": 5, "key": None}]
    N = [[], ["registered ReShade as a Vulkan layer (x)"], ["registered ReShade as an OpenXR layer",
                                                            "registered ReShade as a Vulkan layer", "other"]]
    for w in W:
        for s in S:
            for r in R:
                for n in N:
                    yield {"op": "texts", "written": w, "sidelined": s, "remix": r, "notes": n}
    for ws in ([], ["x"], [ins.RECORD_LOST_HEAD + "y"], ["a", ins.RECORD_LOST_HEAD], [5, None],
               [" " + ins.RECORD_LOST_HEAD]):
        yield {"op": "record_lost", "warnings": ws}

    heads = list(ins.ROLLBACK_HEADS) + ["Other"]
    texts = ["", "   ", "one line", "first\nsecond", "\n\n  lead\n\nnext para\nline two\n\n",
             "a\n \t\nb", "a\n\u00a0\nb", "a\n\x1c\nb", "a\r\n\r\nb", "a\n\n\n\nb\n\nc", "x\u2028y\n\nz"]
    for h in heads:
        for t in texts:
            for cls in ("InstallError", "RuntimeError", "OSError"):
                yield {"op": "cause_of", "text": h + t, "cls": cls}
                yield {"op": "cause_of", "text": t, "cls": cls}
                yield {"op": "cause_of", "text": t + "\n\n" + h + " x\n\n  why  \n  more  ", "cls": cls}
                yield {"op": "cause_of", "text": h + " x\n\n  why  \n  more  ", "cls": cls}

    vers = ["", "310.10.0.0", "310.1.0", "310.2.1", "0.0", "0", "6.8.0", "v1.18.0-beta.1", "abc",
            "\u0663\u0661\u0660.4", "3\u00b2.1", "1.2.3.4.5", "310.4.0 (NVIDIA SDK)", "..", "99999999999999999999.1"]
    for v in vers:
        for lab in ("310.4.0 (NVIDIA SDK)", "310.10.0", "310.1", "", "(x) 3", ".", "\u0663\u0661\u0660.4 y"):
            yield {"op": "ver", "s": v, "label": lab}

    wdir = base / "win64"
    good = make_pe(wdir / "good.dll", 64, pad=300_000)
    make_pe(wdir / "x86.dll", 32, pad=300_000)
    _w(wdir / "small.dll", b"MZ" + b"\0" * 100)
    _w(wdir / "html.dll", b"<html>" + b"x" * 300_000)
    _w(wdir / "badoff.dll", b"MZ" + b"\0" * 58 + b"\xff\xff\xff\x7f" + b"\0" * 300_000)
    data = bytearray(good.read_bytes())
    off = int.from_bytes(data[0x3C:0x40], "little")
    data[off:off + 4] = b"PX\0\0"
    _w(wdir / "nope.dll", bytes(data))
    (wdir / "adir.dll").mkdir(exist_ok=True)
    for n in ("good.dll", "x86.dll", "small.dll", "html.dll", "badoff.dll", "nope.dll", "adir.dll", "missing.dll"):
        for least in (200_000, 0, 10_000_000):
            yield {"op": "win64", "path": str(wdir / n), "least": least}

    for k in ROUTES + ["", "x"]:
        yield {"op": "foreign_addons", "keep": k}

    for b in ([], ["x"]):
        for w in ([], ["w1", "w2"]):
            for wr in ([], ["a"], ["a", "b", "c"], ["a", "b", "c", "d"]):
                for bk in ([], ["a"]):
                    for o in ([], ["o"]):
                        yield {"op": "preview_lines", "pv": {"steps": [], "writes": wr, "backups": bk,
                                                             "removes": wr[:2], "outside": o, "blockers": b,
                                                             "warnings": w}}

    yield from _preview_requests(base, games)
    yield from _failure_requests(base)
    yield from _pre_requests(base)
    yield from _un_requests(base)
    yield from _install_requests(base)
    yield from _dalgaf_requests(base)
    yield from _update_requests(base)
    yield from _amd_requests(base)
    yield from _probe_requests(base)
    yield from _amd_install_requests(base)
    # last: the numbered folders above stay where they are
    yield from _fov_requests(base)

    # ---- this machine's games, read only
    for d in games:
        exe = next((p for p in sorted(d.glob("*.exe"))), None)
        for o in ({"path": "feeder"}, {"path": "optiscaler"}, {"path": "remix", "remix_swap": True}):
            yield {"op": "folder", "root": str(d), "game": _game(d, exe, api="DX11", bitness=64), "opt": o,
                   "prefs": str(pf)}
        if exe is not None:
            for o in opts:
                yield {"op": "route", "game": _game(d, exe, api="DX12", bitness=64, api_detected="DX11"),
                       "opt": o, "gpu": ["NVIDIA GeForce RTX 4060 Ti", 89]}


# ------------------------------------------------------------------ preview

VK_KEY = r"Software\Khronos\Vulkan\ImplicitLayers"
XR_KEY = r"Software\Khronos\OpenXR\1\ApiLayers\Implicit"
REAL_CACHE = Path.home() / "AppData" / "Local" / "dlss5-autopilot" / "cache"


def _zip_of(p: Path, names):
    import zipfile
    p.parent.mkdir(parents=True, exist_ok=True)
    with zipfile.ZipFile(p, "w") as z:
        for n in names:
            z.writestr(n, b"" if n.endswith("/") else b"x")


def _caches(base: Path):
    """Three caches: empty; a hand-made OptiScaler release and its zip with
    the real LumeniteFX/VORT archives copied beside it (the real cache is a
    read-only source); junk under the same names."""
    out = []
    for k in ("empty", "full", "junk"):
        c, a = base / "caches" / k / "cache", base / "caches" / k / "api"
        c.mkdir(parents=True, exist_ok=True)
        a.mkdir(parents=True, exist_ok=True)
        out.append({"cache": str(c), "api_cache": str(a)})
    full, junk = out[1], out[2]
    old = sources._API_CACHE
    try:
        for spec, bad in ((full, False), (junk, True)):
            sources._API_CACHE = Path(spec["api_cache"])
            rel = [{"tag_name": "v9.9", "published_at": "2026-01-01", "assets": [
                {"name": "OptiScaler_v9.9.zip", "browser_download_url": "https://x/y/OptiScaler_v9.9.zip"}]}]
            for api in {optiscaler.API} | {f[0] for f in optiscaler.FORKS.values()}:
                sources._cache_path(api).write_text(json.dumps(rel), encoding="utf8")
            for b in ("", optiscaler.PRESR_MFG):
                name = optiscaler.archive_name(b)
                if not name:
                    continue
                zp = Path(spec["cache"]) / name
                if bad:
                    zp.write_bytes(b"PK\x03\x04 cut")
                else:
                    _zip_of(zp, ["OptiScaler.dll", "OptiScaler.ini", "nvngx.dll_dlssnr.dll", "setup_windows.bat",
                                 "OptiScaler/", "OptiScaler/a.txt", "Licenses/x.md", "D3D12_Optiscaler/D3D12Core.dll"])
    finally:
        sources._API_CACHE = old
    for n in (sources.LUMENITE_ZIP_NAME, sources.VORT_ZIP_NAME):
        src = REAL_CACHE / n
        if src.is_file():
            shutil.copyfile(src, Path(full["cache"]) / n)
        else:
            _zip_of(Path(full["cache"]) / n, ["root/Shaders/lumenite_Kernel.fx", "root/Shaders/include/lumenite_a.fxh",
                                              "root/Textures/lumenite_b.png", "root/Shaders/Includes/vort_x.fxh"])
    (Path(junk["cache"]) / sources.LUMENITE_ZIP_NAME).mkdir(exist_ok=True)
    (Path(junk["cache"]) / sources.VORT_ZIP_NAME).write_bytes(b"not a zip")
    return out


def _regs(base: Path):
    from .vulkan import GOOD64, GOOD32, _xr
    d = base / "layers"
    _w(d / "ReShade64.json", GOOD64)
    _w(d / "ReShade32.json", GOOD32)
    _w(d / "xr" / "ReShade64_XR.json", _xr())
    return [
        {"entries": []},
        {"entries": [["u", VK_KEY, str(d / "ReShade64.json"), 0],
                     ["u", XR_KEY, str(d / "xr" / "ReShade64_XR.json"), 0]]},
        {"entries": [["m64", VK_KEY, str(d / "ReShade64.json"), 0], ["u", VK_KEY, str(d / "ReShade32.json"), 0]]},
        {"entries": [["u", VK_KEY, str(d / "ReShade64.json"), 1], ["u", XR_KEY, str(d / "missing.json"), 0]]},
    ]


def _pv_folders(base: Path):
    """Game folders in the shapes a preview meets: (key, install root, exe, game folder)."""
    J = json.dumps
    out = []
    pd = base / "pv"

    def new(key, imports=("dxgi.dll",), sub=None, bits=64):
        top = pd / key
        root = top / sub if sub else top
        exe = make_pe(root / "Game.exe", bits, imports=list(imports))
        out.append((key, root, exe, top))
        return root

    new("empty")
    r = new("hand-opti")
    _w(r / "dxgi.dll", b"\0" * (1 << 20) + "OptiScaler.dll".encode("utf-16-le"))
    touch(r / "nvngx.dll_dlssnr.dll", b"x")
    touch(r / "OptiScaler.ini", b"x")
    r = new("foreign-dxgi")
    _w(r / "dxgi.dll", b"MZ" + b"\0" * 200)
    _w(r / "winmm.dll", b"\0" * (1 << 20) + "OptiScaler.dll".encode("utf-16-le"))
    _w(r / "libxess.dll", b"x")
    r = new("second-reshade")
    _w(r / "d3d11.dll", b"ReShade")
    _w(r / "d3d9.dll", b"ReShade")
    _w(r / "opengl32.dll", b"ReShade")
    _w(r / ins.MANIFEST, J({"path": "feeder", "files": ["d3d9.dll", "dxgi.dll"]}))
    for prev in ("feeder", "bridge", "optiscaler", "standalone", "uplift"):
        r = new(f"prev-{prev}")
        files = ["dxgi.dll", "dxgi.dll" + ins.BACKUP_SUFFIX, "nvngx_dlss.dll", "nvngx_dlss.dll.dlss5kur-yedek",
                 "renodx-dlss.addon64", "reshade-shaders\\Shaders\\DLSS5_Feed.fx", "host64/dxgi.dll",
                 "gitc-uplift.addon64", "OptiScaler.ini", "missing.dll", "RTX40MFG.asi", "dinput8.dll",
                 "dinput8.ini", "dlssg_sm86.ini", "nvngx_dlssnr.dll"]
        for f in files:
            if f != "missing.dll":
                touch(r / f.replace("\\", "/"), b"ReShade" if f.startswith("dxgi") else b"x")
        touch(r / "dinput8.dll.dlss5-autopilot-backup", b"x")
        touch(r / "host64" / "sub" / "x.dll", b"x")
        touch(r / "ReShade.log", b"x")
        touch(r / "OptiScaler.log", b"x")
        _w(r / ins.MANIFEST, J({"path": prev, "files": files, "feed_helper": prev == "feeder",
                                "own_fg": {"recipe": "sm86", "files": ["dlssg_sm86.ini", "version.dll"]}}))
    r = new("sideline")
    for n in ("d3dcompiler_47.dll", "D3DCOMPILER_47.DLL.txt", "dlss5-bridge.addon64", "renodx-dlss.addon64",
              "nvngx_dlssnr.dll", "nvngx_dlss.dll", "nvngx_dlssg.dll"):
        touch(r / n, b"x")
    r = new("re", imports=("dinput8.dll",))
    touch(r / "re_chunk_000.pak", b"x")
    touch(r / "dinput8.dll", b"x")
    r = new("re-backup", imports=("dinput8.dll",))
    touch(r / "re_chunk_000.pak", b"x")
    touch(r / "dinput8.dll", b"x")
    touch(r / ("dinput8.dll" + ins.BACKUP_SUFFIX), b"x")
    r = new("source", bits=32, imports=("d3d9.dll",))
    make_pe(r / "bin" / "shaderapidx9.dll", 32)
    touch(r / "bin" / "d3d9.dll", b"x")
    r = new("source64", imports=("d3d9.dll",))
    make_pe(r / "bin" / "win64" / "shaderapidx9.dll", 64)
    new("unreal", sub="Game/Binaries/Win64")
    tp = pd / "unreal" / "Engine" / "Plugins" / "Runtime" / "Nvidia" / "DLSS" / "Binaries" / "ThirdParty" / "Win64"
    for n in ("nvngx_dlss.dll", "nvngx_dlssd.dll", "nvngx_dlssg.dll"):
        touch(tp / n, b"x")
    r = new("unreal-beside", sub="Bin")
    touch(r / "nvngx_dlss.dll", b"x")
    touch(pd / "unreal-beside" / "Plugins" / "DLSS" / "nvngx_dlss.dll", b"x")
    touch(r / ("nvngx_dlss.dll" + ins.BACKUP_SUFFIX), b"x")
    r = new("unreal-ours", sub="Bin")
    tp2 = pd / "unreal-ours" / "Plugins" / "DLSS"
    touch(tp2 / "nvngx_dlss.dll", b"x")
    _w(tp2 / ins.MANIFEST, J({"path": "native", "files": ["nvngx_dlss.dll"]}))
    touch(r / "nvngx_dlss.dll", b"x")
    _w(r / ins.MANIFEST, J({"path": "native", "files": ["nvngx_dlss.dll", "ReShade.ini"]}))
    touch(r / "ReShade.ini", b"x")
    r = new("mfg", imports=("dinput8.dll", "version.dll"))
    touch(r / "nvngx_dlssg.dll", b"x")
    r = new("mfg-plugins", imports=("dinput8.dll",))
    touch(r / "dinput8.dll", b"x")
    (r / "plugins").mkdir(exist_ok=True)
    touch(r / "nvngx_dlssg.dll", b"x")
    r = new("mfg-off", imports=("dinput8.dll",))
    for n in ("RTX40MFGCore.dll", "RTX40MFG.asi", "RTX40MFG-UI.addon64", "dinput8.dll", "dinput8.ini",
              "dinput8.dll.dlss5-autopilot-backup", "plugins/RTX40MFG.asi"):
        touch(r / n, b"x")
    _w(r / ins.MANIFEST, J({"path": "bridge", "files": ["RTX40MFGCore.dll", "RTX40MFG.asi", "DINPUT8.dll",
                                                        "dinput8.ini", "plugins/RTX40MFG.asi", "version.dll"]}))
    r = new("mfg-off-loader-only", imports=("dinput8.dll",))
    touch(r / "dinput8.dll", b"x")
    _w(r / ins.MANIFEST, J({"path": "bridge", "files": ["dinput8.dll", "winmm.ini"]}))
    r = new("ownfg")
    for n in ("dlssg_sm86.ini", "version.dll", "dlssg_sm86.ini" + ins.BACKUP_SUFFIX, "dxgi.dll"):
        touch(r / n, b"x")
    _w(r / ins.MANIFEST, J({"path": "optiscaler", "files": ["dxgi.dll", "dlssg_sm86.ini", "version.dll"],
                            "own_fg": {"recipe": "sm86", "files": ["dlssg_sm86.ini", "version.dll"]}}))
    r = new("remix-neural", imports=("d3d9.dll",), bits=32)
    _w(r / ".trex" / "d3d9.dll", b"\0" * 100 + b"rtx.neuralRendering" + b"\0" * 10)
    _w(r / "dxgi.dll", b"ReShade")
    _w(r / "d3d9.dll", b"ReShade")
    _w(r / "rtx.conf", "rtx.x = 1\n")
    _w(r / ins.MANIFEST, J({"path": "remix", "files": ["dxgi.dll", ".trex/nvngx_dlssnr.dll"]}))
    touch(r / ".trex" / "nvngx_dlssnr.dll", b"x")
    r = new("remix-plain", imports=("d3d9.dll",), bits=32)
    _w(r / ".trex" / "d3d9.dll", b"\0" * 100)
    new("remix-sub", imports=("d3d9.dll",), sub="bin")
    _w(pd / "remix-sub" / ".trex" / "d3d9.dll", b"\0" * 50 + b"rtx.neuralUplift")
    r = new("anticheat")
    touch(r / "EasyAntiCheat" / "EasyAntiCheat_x64.dll", b"x")
    touch(r / "BEService.exe", b"x")
    r = new("lumenite")
    _w(r / "reshade-shaders" / "Shaders" / "lumenite_Kernel.fx", "x")
    _w(r / "reshade-shaders" / "Shaders" / "vort_Motion.fx", "x")
    r = new("launcher")
    out.append(("launcher-exe", r, make_pe(r / "GameLauncher.exe", 64), r))
    big = b"\0" * (1 << 20) + b"ReShade"
    r = new("reshade-copies")
    for n in ("d3d11.dll", "d3d12.dll", "opengl32.dll", "d3d10.dll"):
        _w(r / n, big)
    for n in ("nvngx.dll", "OptiScaler.asi", "dlss5-dx11-bridge.addon64", "nvapi64.dll"):
        touch(r / n, b"x")
    _w(r / ins.MANIFEST, json.dumps({"path": "feeder", "files": ["d3d12.dll", "d3d10.dll", "opengl32.dll"]}))
    r = new("unreal-mixed", sub="Bin")
    touch(r / "nvngx_dlss.dll", b"x")
    touch(pd / "unreal-mixed" / "Plugins" / "DLSS" / "nvngx_dlss.dll", b"x")
    _w(r / ins.MANIFEST, json.dumps({"path": "feeder", "files": ["nvngx_dlss.dll"]}))
    top = pd / "agility"
    exe = make_pe(top / "Game.exe", 64, imports=["d3d12.dll"],
                  exports={"D3D12SDKVersion": 9999, "D3D12SDKPath": ".\\D3D12\\"})
    out.append(("agility", top, exe, top))
    r = new("readonly")
    touch(r / "dxgi.dll", b"ReShade")
    import os
    import stat
    os.chmod(r / "dxgi.dll", stat.S_IREAD)
    out.append(("missing", pd / "missing", pd / "missing" / "Game.exe", pd / "missing"))
    touch(pd / "afile", b"x")
    out.append(("afile", pd / "afile", None, pd / "afile"))
    return out


def _preview_requests(base: Path, games):
    caches = _caches(base)
    regs = _regs(base)
    folders = _pv_folders_cached(base)
    pf = base / "settings.json"
    opts = []
    for path in ROUTES:
        opts.append({"path": path})
        opts.append({"path": path, "dxvk": True, "reshade_proxy": "d3d11.dll", "dlssd": "310.4", "mfg": True,
                     "vr": True, "keep_game_dlss": False, "native_dlss": True})
        opts.append({"path": path, "mfg": True, "gpu_pref": False, "ignore_gpu_mismatch": True,
                     "keep_game_dlss": False})
    opts += [{"path": "feeder", "provider": p, "feeder_tag": t, "feed_helper": fh}
             for p in (2, 3, 4, 5) for t, fh in (("", False), ("v0.12.0", True), ("v1.17.0", False),
                                                  ("v2.0.0", True))]
    opts += [{"path": "optiscaler", "opti_build": "wilsjo2-mfg", "fg": True},
             {"path": "optiscaler", "opti_build": "wilsjo2-mfg", "upscaler": "fsr", "native_dlss": True,
              "keep_game_dlss": False},
             {"path": "optiscaler", "own_fg": "sm86"}, {"path": "optiscaler", "own_fg": "nope"},
             {"path": "optiscaler", "opti_proxy": "winmm.dll", "upscaler": "xess"},
             {"path": "optiscaler", "native_dlss": True, "keep_game_dlss": False},
             {"path": "remix", "remix_swap": True}, {"path": "bridge", "vr": True, "dxvk": True},
             # gate 3.0: the highlight-protect shader and its preset
             {"path": "feeder", "highlight_protect": True}, {"path": "bridge", "highlight_protect": True},
             {"path": "native", "highlight_protect": True}]
    apis = [("DX11", 64), ("DX12", 64), ("DX9", 32), ("DX9", 64), ("Vulkan", 64), ("Vulkan", 32),
            ("OpenGL", 64), ("DX10", 64), (None, None)]
    n = 0
    for fi, (key, root, exe, top) in enumerate(folders):
        for ai, (api, bits) in enumerate(apis):
            extra = {}
            if key == "launcher-exe":
                extra["candidates"] = []
            if fi % 7 == 3 and ai == 0:
                extra["exe_warning"] = "xbox"
            if fi % 5 == 2 and ai in (0, 3):
                extra["emu"] = "pcsx2"
            g = _game(top, exe, api=api, bitness=bits, **extra)
            if root != top:
                g["install_root"] = str(root)
            for oi, o in enumerate(opts):
                if (fi + ai + oi) % 4:
                    continue
                n += 1
                req = {"op": "preview", "game": g, "opt": o, "prefs": str(pf),
                       "gpu": ["NVIDIA GeForce RTX 4060 Ti", [89, 120, None, 86][n % 4]],
                       "running": [exe.name.lower()] if (exe is not None and n % 11 == 0) else ["x.exe"],
                       "other_gpu": "Intel" if n % 2 else "", "reg": regs[n % 4], "elevated": n % 3 == 0,
                       **caches[n % 3]}
                if n % 9 == 0:
                    req["no_dlss"] = "This card cannot run DLSS."
                yield req
    # the refusals at the top of install(), before the first write
    for fi, (key, root, exe, top) in enumerate(folders):
        for ai, (api, bits) in enumerate(apis[:3] + [(None, None)]):
            g = _game(top, exe, api=api, bitness=bits)
            if root != top:
                g["install_root"] = str(root)
            for oi, o in enumerate(opts[:9] + opts[-2:]):
                if (fi + ai + oi) % 3:
                    continue
                for which in ("install", "preflight"):
                    req = {"op": "refuse", "which": which, "game": g, "opt": o, "prefs": str(pf),
                           "gpu": ["NVIDIA GeForce RTX 4060 Ti", 89], "other_gpu": "", "reg": regs[0], **caches[0],
                           "running": [exe.name.lower()] if (exe is not None and (fi + oi) % 5 == 0) else []}
                    if (fi + oi) % 7 == 0:
                        req["no_dlss"] = "This card cannot run DLSS."
                    yield req
    # every record shape a foreign writer could leave (the "folder" fixtures)
    for i, root in enumerate(sorted((base / "folders").iterdir(), key=lambda p: p.name)):
        for oi, o in enumerate(opts):
            if (i + oi) % 9:
                continue
            yield {"op": "preview", "game": _game(root, root / "game.exe", api=["DX11", "Vulkan", "DX9"][i % 3],
                                                   bitness=64), "opt": o, "prefs": str(pf),
                   "gpu": ["NVIDIA GeForce RTX 4060 Ti", 89], "running": [], "other_gpu": "",
                   "reg": regs[i % 4], "elevated": False, **caches[i % 3]}
    for d in games:
        exe = next((p for p in sorted(d.glob("*.exe"))), None)
        for oi, o in enumerate(opts):
            if oi % 3:
                continue
            for api in ("DX12", "Vulkan"):
                yield {"op": "preview", "game": _game(d, exe, api=api, bitness=64), "opt": o, "prefs": str(pf),
                       "gpu": ["NVIDIA GeForce RTX 4060 Ti", 89], "running": [], "other_gpu": "",
                       "reg": regs[0], "elevated": False, **caches[1]}


def _failure_requests(base: Path):
    a, b = base / "fa", base / "fb"
    a.mkdir(exist_ok=True)
    b.mkdir(exist_ok=True)
    roots = [str(a), str(a) + "\\", str(a).upper(), str(a).replace("\\", "/"), str(b), str(base / "fmissing"),
             str(a / ".." / "fa")]
    excs = [["InstallError", "No permission to write into:\nC:\\x\n\nClose the game"], ["OSError", ""],
            ["PermissionError", "[WinError 5] Access is denied: 'x'"], ["Unavailable", "reshade.me answered 503"],
            ["RuntimeError", "x" * 5000], ["ValueError", "\u00f6zel \u0130"],
            ["InstallError", "rolled back", "RateLimited", "GitHub limit"],
            ["RuntimeError", "y" * 3990, "OSError", "z" * 100]]
    for i, r1 in enumerate(roots):
        for j, e in enumerate(excs):
            for r2 in roots[:: (1 if (i + j) % 2 else 2)]:
                yield {"op": "failure", "steps": [["ask", r2], ["note", r1, *e], ["ask", r2], ["now", 4600.0],
                                                  ["ask", r2], ["now", 4600.5], ["ask", r2], ["now", 1500.0],
                                                  ["clear", r2], ["ask", r1], ["note", r1, *e], ["now", -5.0],
                                                  ["ask", r1]]}


# ------------------------------------------------- phase 2: questions that write

class _Reached(Exception):
    pass


def _wipe(d: Path):
    import os
    import stat
    if not d.exists():
        return
    for dp, dirs, files in os.walk(d):
        for n in dirs + files:
            try:
                os.chmod(Path(dp) / n, stat.S_IWRITE)
            except OSError:
                pass
    shutil.rmtree(d, ignore_errors=True)


def _tree(root: Path):
    import hashlib
    import os
    out = []
    for dp, dirs, files in os.walk(root):
        for n in dirs:
            out.append([str((Path(dp) / n).relative_to(root)).replace("\\", "/") + "/", -1, ""])
        for n in files:
            rel = str((Path(dp) / n).relative_to(root)).replace("\\", "/")
            try:
                b = (Path(dp) / n).read_bytes()
            except OSError:         # held open by the "lock" step
                out.append([rel, (Path(dp) / n).stat().st_size, "locked"])
                continue
            out.append([rel, len(b), hashlib.sha1(b).hexdigest()[:16]])
    return sorted(out)


def _side_enter(req):
    root = Path(req["dir"]) / "py"
    _wipe(root)
    root.mkdir(parents=True, exist_ok=True)
    for src, rel in req.get("src") or []:
        if Path(src).is_dir():
            shutil.copytree(src, root / rel, dirs_exist_ok=True)
    esc = json.dumps(str(root))[1:-1]
    r = json.loads(json.dumps(req).replace("{side}", esc))
    for rel, text in r.get("write") or []:
        (root / rel).parent.mkdir(parents=True, exist_ok=True)
        if not isinstance(text, str):       # a JSON value, written compact
            text = json.dumps(text, separators=(",", ":"))
        (root / rel).write_bytes(text.encode("utf-8"))
    for rel, ro, hidden in r.get("attrs") or []:
        from .prefs import set_attrs
        set_attrs(root / rel, ro, hidden)
    return r, root


def _side_leave(a, root: Path):
    _wipe(root)
    esc = json.dumps(str(root))[1:-1]
    esc2 = json.dumps(str(root).replace("\\", "\\\\"))[1:-1]
    return json.loads(json.dumps(a).replace(esc2, "{side}").replace(esc, "{side}"))


def rep_json(r):
    if r is None:
        return None
    return {"written": jv(r.written), "skipped": jv(r.skipped), "notes": jv(r.notes), "warnings": jv(r.warnings),
            "components": jv(r.components), "preinstalled": jv(sorted(r.preinstalled)),
            "sidelined": jv(r.sidelined), "remix": jv(r.remix), "gpu_pref": jv(r.gpu_pref)}


def _writes(req, run):
    """run(r, lines, reps) under the fake network, in the side folder."""
    import time
    import urllib.request
    from .net import FakeNet
    r, root = _side_enter(req)
    world(r)
    fake = FakeNet(r.get("net"), {"exc": {"cls": "URLError", "reason": "no network in the diff"}})
    saved = (urllib.request.urlopen, time.sleep, sources.last_fallback, sources._CATALOG_CACHE,
             sources._NVIDIA_CACHE, ins.Report)
    urllib.request.urlopen = fake.urlopen
    time.sleep = fake.sleep
    sources.last_fallback = None
    sources._CATALOG_CACHE = None
    sources._NVIDIA_CACHE = None
    reps, lines = [], []
    real_rep = ins.Report

    def mk(*a, **k):
        x = real_rep(*a, **k)
        reps.append(x)
        return x
    ins.Report = mk
    try:
        a = run(r, lines, reps)
    finally:
        (urllib.request.urlopen, time.sleep, sources.last_fallback, sources._CATALOG_CACHE,
         sources._NVIDIA_CACHE, ins.Report) = saved
        world({})
    a["files"] = _tree(root)
    return _side_leave(a, root)


def _pre(req):
    """install() up to the previous route's uninstall: stopped by a sentinel
    on install()'s own call of _previous_route (installer.py 3319)."""
    def run(r, lines, reps):
        real = ins._previous_route

        def prev(root_):
            if sys._getframe(1).f_code.co_name == "install":
                raise _Reached()
            return real(root_)
        ins._previous_route = prev
        o = opt_of(r["opt"])
        try:
            ins.install(game_of(r["game"]), o, on_log=lines.append)
            out = "returned"
        except _Reached:
            out = "reached"
        except Exception as e:
            out = {"err": type(e).__name__, "msg": mark(str(e))}
        finally:
            ins._previous_route = real
        return {"r": out, "log": jv(lines), "provider": jv(o.provider), "rep": rep_json(reps[0] if reps else None)}
    return _writes(req, run)


def _feeder_rel(tag, pre=False):
    return {"tag_name": tag, "draft": False, "prerelease": pre, "published_at": "2026-01-01T00:00:00Z",
            "assets": [{"name": "DLSS5-Feeder.zip", "browser_download_url": f"https://x/{tag}/DLSS5-Feeder.zip"}]}


def _nets():
    rels = [_feeder_rel("v2.0.0"), _feeder_rel("v1.18.0-beta.2", True), _feeder_rel("v1.17.0"),
            _feeder_rel("v0.13.1-beta.1", True), _feeder_rel("v0.12.0")]
    old = [_feeder_rel("v0.12.0"), _feeder_rel("v0.11.0")]
    page = '<a href="/downloads/ReShade_Setup_{}_Addon.exe">x</a>'
    return [
        {},
        {sources.FEEDER_LIST_API: {"body": json.dumps(rels)}, sources.RESHADE_HOME: {"body": page.format("6.7.0")}},
        {sources.FEEDER_LIST_API: {"body": json.dumps(old)}, sources.RESHADE_HOME: {"body": page.format("6.9.1")}},
        {sources.FEEDER_LIST_API: {"body": "not json"}, sources.RESHADE_HOME: {"status": 503, "body": "x"}},
    ]


PRE_OPTS = [{"path": p} for p in ROUTES] + [
    {"path": "feeder", "feeder_tag": "v0.12.0"}, {"path": "feeder", "feeder_tag": "v9.9.9"},
    {"path": "feeder", "provider": 5, "feeder_tag": "v1.17.0"}, {"path": "feeder", "provider": 5},
    {"path": "feeder", "feed_helper": True, "feeder_tag": "v1.17.0"},
    {"path": "feeder", "feed_helper": True, "feeder_prerelease": True},
    {"path": "feeder", "provider": 3}, {"path": "feeder", "provider": 4, "dxvk": True},
    {"path": "optiscaler", "opti_build": "wilsjo2-mfg"}, {"path": "optiscaler", "own_fg": "sm86"},
    {"path": "remix", "remix_swap": True}, {"path": "uplift", "reshade_proxy": "d3d11.dll"},
    {"path": "bridge", "upscaler": "fsr"}, {"path": "native", "native_dlss": True}]
PRE_APIS = [("DX11", 64), ("DX10", 64), ("Vulkan", 64), ("OpenGL", 64), ("DX9", 32), ("DX12", 64), ("Vulkan", 32)]


def _side_game(key, root, exe, top, api, bits):
    rel_top = f"pv/{key}"

    def sp(p):
        return "{side}/" + rel_top + "/" + str(Path(p).relative_to(top)).replace("\\", "/")
    g = {"name": "G", "folder": "{side}/" + rel_top, "api": api, "bitness": bits}
    if exe is not None:
        g["exe"] = sp(exe)
    if root != top:
        g["install_root"] = sp(root)
    return g, [[str(top), rel_top]]


def _side_world(base: Path, n: int):
    return {"dir": str(base / "side"), "prefs": str(base / "settings.json"), "gpu": ["NVIDIA GeForce RTX 4060 Ti", [89, 120, 86, None][n % 4]],
            "other_gpu": "", "running": [], "reg": {"entries": []}, "cache": "{side}/c/cache",
            "api_cache": "{side}/c/api", "net": _nets()[n % 4]}


def _pre_requests(base: Path):
    folders = _pv_folders_cached(base)
    n = 0
    for fi, (key, root, exe, top) in enumerate(folders):
        for ai, (api, bits) in enumerate(PRE_APIS):
            for oi, o in enumerate(PRE_OPTS):
                if (fi + ai * 3 + oi) % 5:
                    continue
                n += 1
                g, src = _side_game(key, root, exe, top, api, bits)
                yield {"op": "pre", "src": src, "game": g, "opt": o, **_side_world(base, n)}
    # refuse-before-the-first-write (HANDOFF finding): a hand OptiScaler
    # under dxgi.dll and ReShade copies under other names are moved BEFORE
    # the DX10 / BUILTIN / helper / Uplift refusals raise.
    for key in ("hand-opti", "reshade-copies", "second-reshade"):
        k, root, exe, top = next(f for f in folders if f[0] == key)
        for api, o, ni in (("DX10", {"path": "feeder", "feeder_tag": "v0.12.0"}, 1),
                           ("DX11", {"path": "feeder", "provider": 5, "feeder_tag": "v1.17.0"}, 1),
                           ("DX11", {"path": "feeder", "feed_helper": True, "feeder_tag": "v1.17.0"}, 1),
                           ("Vulkan", {"path": "uplift"}, 1), ("DX11", {"path": "feeder"}, 0)):
            g, src = _side_game(k, root, exe, top, api, 64)
            yield {"op": "pre", "src": src, "game": g, "opt": o, **_side_world(base, ni), "bug": "late-refusal"}


_PV = {}


def _amd_requests(base: Path):
    """The amd route (DLSSNR-AMD): its reliability, the refusals before the
    first write, the preview, the record it leaves and its uninstall. This
    PC has no Radeon, so install() stops at the card; ignore_gpu_mismatch
    reaches the preview's write list."""
    J = json.dumps
    for api in ("DX10", "DX11", "DX12", "Vulkan", "DX9", "OpenGL", None):
        for bits in (64, 32, None):
            for up in ("", "fsr"):
                yield {"op": "reliability", "game": _game(base, api=api, bitness=bits),
                       "path": "amd", "upscaler": up, "remix_swap": False}
    top = base / "amdpv"
    folds = []

    def new(key, files=None):
        t = top / key
        exe = make_pe(t / "Game.exe", 64, imports=["dxgi.dll"])
        for rel, data in (files or {}).items():
            _w(t / rel, data)
        folds.append((key, t, exe, t))
        return t

    man = {"path": "amd", "proxy": "dxgi.dll", "exe": "Game.exe", "bitness": 64, "complete": True,
           "files": ["dxgi.dll", "dlssnr_amd.addon64", "ReShade.ini", "dlssnr-amd.ini",
                     "dlssnr-amd/CC_SMALL_FP8.bin", "dlssnr-amd/nr_present_probe.exe"]}
    new("amd-empty")
    new("amd-hand", {"dlssnr-amd-install.txt": b"x", "dlssnr_amd.addon64": b"MZ"})
    new("amd-installed", {**{f: b"MZ" for f in man["files"]}, ins.MANIFEST: J(man).encode(),
                          "dlssnr-amd/nr-cache.bin": b"x", "dlssnr-amd.log": b"x"})
    new("amd-opti", {"dxgi.dll": b"MZ", "OptiScaler.ini": b"[Plugins]", "dlssnr-amd.ini": b"x",
                     "OptiScaler/plugins/dlssnr-amd.asi": b"MZ", "dlssnr-amd/CC_SMALL_FP8.bin": b"x",
                     ins.MANIFEST: J(dict(man, files=["dxgi.dll", "OptiScaler.ini", "dlssnr-amd.ini",
                                                      "OptiScaler/plugins/dlssnr-amd.asi",
                                                      "dlssnr-amd/CC_SMALL_FP8.bin"])).encode()})
    new("amd-foreign", {"dlssnr_amd.addon64": b"MZ", "other.addon64": b"MZ", "OptiScaler.ini": b"x"})
    pf = base / "settings.json"
    opts = [{"path": "amd"}, {"path": "amd", "native_dlss": True}, {"path": "amd", "upscaler": "fsr"},
            {"path": "amd", "ignore_gpu_mismatch": True},
            {"path": "amd", "ignore_gpu_mismatch": True, "native_dlss": True}]
    n = 0
    for key, root, exe, t in folds:
        for api, bits in (("DX11", 64), ("DX12", 64), ("DX12", 32), ("DX11", 32), ("Vulkan", 64), ("DX9", 32)):
            for oi, o in enumerate(opts):
                n += 1
                g = _game(t, exe, api=api, bitness=bits)
                yield {"op": "preview", "game": g, "opt": o, "prefs": str(pf),
                       "gpu": ["NVIDIA GeForce RTX 4060 Ti", 89], "running": [], "other_gpu": "",
                       "reg": {"entries": []}, "elevated": False}
                if not o.get("ignore_gpu_mismatch"):
                    gs, src = _side_game(key, root, exe, t, api, bits)
                    yield {"op": "pre", "src": src, "game": gs, "opt": o, **_side_world(base, n)}
        for o in ({"path": "feeder"}, {"path": "amd"}):
            yield {"op": "folder", "root": str(root), "game": _game(t, exe, api="DX11", bitness=64), "opt": o,
                   "pre": ["x"], "prefs": str(pf)}
        gs, src = _side_game(key, root, exe, t, "DX11", 64)
        yield {"op": "uninstall", "src": src, "game": gs, **_un_world(base, n)}


def _fov_requests(base: Path):
    """The foveated route (CheekyFoveatedDLSS): its ini, what goes where out
    of the package, the loader name, the refusals before the first write,
    the preview, the record it leaves and its uninstall. The package itself
    is pinned by SHA-256, so install() stops at the download here."""
    J = json.dumps
    fovs = [{}, None, 5, [], {"NrWorkingScale": 0.5, "NrPreset": 3, "NrPasses": 2, "NrFoveated": True},
            {"NrWorkingScale": 0.1, "NrPreset": 0, "NrPasses": 1, "NrFoveated": False},
            {"NrWorkingScale": 1, "NrPreset": 7, "NrPasses": 3, "NrFoveated": 0},
            {"NrWorkingScale": 0.09, "NrPreset": 8, "NrPasses": 4, "NrFoveated": 2},
            {"NrWorkingScale": 1.01, "NrPreset": -1, "NrPasses": 0, "NrFoveated": -1},
            {"NrWorkingScale": True, "NrPreset": True, "NrPasses": 2.0, "NrFoveated": 1.0},
            {"NrWorkingScale": "0.5", "NrPreset": "3", "NrPasses": None, "NrFoveated": None},
            {"NrWorkingScale": 0.125, "NrPreset": 10 ** 30, "NrPasses": [2], "NrFoveated": {"a": 1}},
            {"NrWorkingScale": 0.375, "NrPreset": 2}, {"NrWorkingScale": 0.625}, {"NrWorkingScale": 0.875},
            {"NrWorkingScale": 0.005 + 0.5}, {"NrWorkingScale": 0.335}, {"NrWorkingScale": 1e-320},
            {"NrWorkingScale": 0.999}, {"NrWorkingScale": 0.995}, {"NrWorkingScale": 0.105},
            {"Enabled": 0, "SchemaVersion": 9, "nrworkingscale": 0.5}]
    for api in ("DX11", "DX12", "Vulkan", "dx11", None, 5):
        yield {"op": "fov_ini", "fovs": fovs, "api": api}
    names = ["CheekyFoveatedDLSS-0.7.0-Standalone/",
             "CheekyFoveatedDLSS-0.7.0-Standalone/dxgi.dll",
             "CheekyFoveatedDLSS-0.7.0-Standalone/version.dll",
             "CheekyFoveatedDLSS-0.7.0-Standalone/CheekyVulkanLayer.dll",
             "CheekyFoveatedDLSS-0.7.0-Standalone/README.md",
             "CheekyFoveatedDLSS-0.7.0-Standalone/readme.MD",
             "CheekyFoveatedDLSS-0.7.0-Standalone/CheekyFoveatedDLSS/",
             "CheekyFoveatedDLSS-0.7.0-Standalone/CheekyFoveatedDLSS/CheekyFoveatedDLSSHost.dll",
             "CheekyFoveatedDLSS-0.7.0-Standalone/CheekyFoveatedDLSS/CheekyFoveatedDLSSRuntime.dll",
             "CheekyFoveatedDLSS-0.7.0-Standalone/cheekyfoveateddlss/Vulkan/Cheeky.json",
             "CheekyFoveatedDLSS-0.7.0-Standalone/CheekyFoveatedDLSS/VULKAN/x.json",
             "CheekyFoveatedDLSS-0.7.0-Standalone/CheekyFoveatedDLSS/../evil.dll",
             "CheekyFoveatedDLSS-0.7.0-Standalone/CheekyFoveatedDLSS//x.dll",
             "CheekyFoveatedDLSS-0.7.0-Standalone/CheekyFoveatedDLSS/c:x.dll",
             "CheekyFoveatedDLSS-0.7.0-Standalone/CheekyFoveatedDLSS/\u00f6zel.dll",
             "CheekyFoveatedDLSS-0.7.0-Standalone/licenses/Cheeky-GPLv3.txt",
             "CheekyFoveatedDLSS-0.7.0-Standalone/LICENSES/MinHook.txt",
             "CheekyFoveatedDLSS-0.7.0-Standalone/OpenXR/CheekyOpenXRSetup.exe",
             "CheekyFoveatedDLSS-0.7.0-Standalone/OpenXR/x.json",
             "dxgi.dll", "CheekyFoveatedDLSS/CheekyFoveatedDLSSHost.dll", "licenses/a.txt"]
    yield {"op": "fov_members", "names": names, "bases": ["CheekyFoveatedDLSS-0.7.0-Standalone/", "", "x/"]}

    top = base / "fovpv"
    folds = []

    def new(key, files=None):
        t = top / key
        exe = make_pe(t / "Game.exe", 64, imports=["dxgi.dll"])
        for rel, data in (files or {}).items():
            _w(t / rel, data)
        folds.append((key, t, exe))
        return t

    loader = b"MZ" + b"\0" * 64 + b"CheekyHost_Start"
    ini = "[CheekyFoveatedDLSS]\nSchemaVersion=1\nEnabled=1\nNrEnabled=1\n"
    import hashlib
    sha = hashlib.sha256(ini.encode()).hexdigest()
    rec = {"path": "foveated", "proxy": "dxgi.dll", "exe": "Game.exe", "bitness": 64, "complete": True,
           "files": ["dxgi.dll", "CheekyFoveatedDLSS\\CheekyFoveatedDLSSHost.dll",
                     "CheekyFoveatedDLSS\\CheekyFoveatedDLSS.ini", "nvngx_dlssnr.dll"],
           "fov": {"NrWorkingScale": 0.5, "NrPreset": 3}, "foveated": {"loader": "dxgi.dll", "ini": sha}}
    files_ours = {"dxgi.dll": loader, "CheekyFoveatedDLSS/CheekyFoveatedDLSSHost.dll": b"MZ",
                  "nvngx_dlssnr.dll": b"MZ", "CheekyFoveatedDLSS/CheekyFoveatedDLSS.ini": ini.encode()}
    new("fov-empty", {"nvngx_dlss.dll": b"MZ"})
    new("fov-foreign-dxgi", {"nvngx_dlss.dll": b"MZ", "dxgi.dll": b"MZ other"})
    new("fov-both-taken", {"dxgi.dll": b"MZ other", "version.dll": b"MZ other"})
    new("fov-hand", {"dxgi.dll": loader, "CheekyFoveatedDLSS/CheekyFoveatedDLSSHost.dll": b"MZ",
                     "CheekyFoveatedDLSS/CheekyFoveatedDLSS.ini": b"[CheekyFoveatedDLSS]\nNrEnabled=1\n"})
    new("fov-hand-version", {"version.dll": loader, "dxgi2.dll": b"MZ"})
    new("fov-ours", {**files_ours, ins.MANIFEST: J(rec).encode(), "CheekyFoveatedDLSS-Loader.log": b"x",
                     "CheekyFoveatedDLSS/host.LOG": b"x", "CheekyFoveatedDLSS/a.log/x": b"x"})
    new("fov-ours-saved", {**files_ours, "CheekyFoveatedDLSS/CheekyFoveatedDLSS.ini": b"[CheekyFoveatedDLSS]\nNrEnabled=0\n",
                           ins.MANIFEST: J(rec).encode()})
    new("fov-ours-version", {**{("version.dll" if k == "dxgi.dll" else k): v for k, v in files_ours.items()},
                             "dxgi.dll": b"MZ other",
                             ins.MANIFEST: J(dict(rec, proxy="version.dll", files=["version.dll"] + rec["files"][1:],
                                                  foveated={"loader": "version.dll", "ini": 5})).encode()})
    new("fov-ours-bad", {**files_ours, ins.MANIFEST: J(dict(rec, fov=[1], foveated="x")).encode()})
    new("fov-ours-noini", {"dxgi.dll": loader, ins.MANIFEST: J(dict(rec, foveated={})).encode()})
    new("fov-optiscaler", {"nvngx_dlss.dll": b"MZ", "OptiScaler.ini": b"x", "nvngx.dll": b"MZ"})
    new("fov-over-feeder", {"dxgi.dll": b"\0" * 100 + b"ReShade", "dlss5-feed.addon64": b"MZ",
                            ins.MANIFEST: J({"path": "feeder", "proxy": "dxgi.dll",
                                             "files": ["dxgi.dll", "dlss5-feed.addon64"]}).encode()})
    new("fov-mine-nr", {"nvngx_dlss.dll": b"MZ", "nvngx_dlssnr.ini": b"x", "dlssnr-companion.addon64": b"MZ"})
    pf = base / "settings.json"
    opts = [{"path": "foveated"}, {"path": "foveated", "native_dlss": True},
            {"path": "foveated", "vr": True}, {"path": "foveated", "native_dlss": True, "nr_off": True,
                                               "fov": {"NrPasses": 2}},
            {"path": "foveated", "native_dlss": True, "mfg": True, "dxvk": True, "ignore_gpu_mismatch": True},
            # gate 3.0: away from a foveated install (its own loader is no refusal)
            {"path": "feeder"}, {"path": "amd"}, {"path": "optiscaler"}, {"path": "bridge", "mfg": True}]
    n = 0
    for key, t, exe in folds:
        for api, bits in (("DX11", 64), ("DX12", 64), ("Vulkan", 64), ("DX12", 32), ("DX9", 64), (None, None),
                          ("DX12", 64.0)):
            for o in opts:
                n += 1
                g = _game(t, exe, api=api, bitness=bits)
                yield {"op": "fov", "root": str(t), "game": g, "opt": o}
                # an empty cache of its own: a feeder preview lists what a
                # cached LumeniteFX archive holds, and the cache a request
                # before left set is not the Rust side's
                fc = base / "caches" / "fov-empty"
                fc.mkdir(parents=True, exist_ok=True)
                yield {"op": "preview", "game": g, "opt": o, "prefs": str(pf), "cache": str(fc),
                       "api_cache": str(fc.parent / "fov-empty-api"),
                       "gpu": ["NVIDIA GeForce RTX 4060 Ti", 89], "running": [], "other_gpu": "",
                       "reg": {"entries": []}, "elevated": False}
                if api == "DX12" and bits == 64:
                    gs, src = _side_game(key, t, exe, t, api, bits)
                    yield {"op": "pre", "src": src, "game": gs, "opt": o, **_side_world(base, n)}
        yield {"op": "folder", "root": str(t), "game": _game(t, exe, api="DX11", bitness=64),
               "opt": {"path": "foveated"}, "pre": ["x"], "prefs": str(pf)}
        gs, src = _side_game(key, t, exe, t, "DX11", 64)
        yield {"op": "uninstall", "src": src, "game": gs, **_un_world(base, n)}


def _amd_install_requests(base: Path):
    """The amd route end to end (ignore_gpu_mismatch stands in for the
    Radeon): the package unpacked, the models, the copy, the record,
    reinstall, uninstall, Stop, and every refusal inside prepare()."""
    A = {"path": "amd", "ignore_gpu_mismatch": True}
    AO = dict(A, native_dlss=True)
    md = _amd_real_models()
    with_models = {"src": [[str(md), "c/cache/dlssnr-amd/models"]]} if md else None
    game_files = [["pv/empty/ReShade.ini", "[GAME]\nmine=1\n"], ["pv/empty/dlssnr-amd/own.txt", "mine"]]
    scen = [
        # no models and no 310.9.16 / 310.8.0 in the build list
        ("empty", "DX11", 64, [_ins(A), UN], "", {}),
        # a build named by hand: the extractor in the package cannot start
        ("empty", "DX11", 64, [_ins(dict(A, dlssnr="310.4.2")), UN], "", {}),
        ("empty", "DX11", 64, [_ins(A), UN], "amd-baddigest", {}),
        ("empty", "DX12", 64, [_ins(AO), UN], "amd-lean", {}),
        ("empty", "DX11", 64, [_ins(A), UN], "amd-apidown", {}),
        ("empty", "DX9", 32, [_ins(A), UN], "", {}),
        ("empty", "DX11", 64, [_ins(A, stop_at=0), UN], "", {}),
    ]
    if with_models:
        scen += [
            ("empty", "DX11", 64, [_ins(A), UN], "", with_models),
            ("empty", "DX11", 32, [_ins(A), _ins(A), UN], "", with_models),
            ("empty", "DX12", 64, [_ins(AO), _ins(AO), UN], "", {**with_models, "write": game_files}),
            ("empty", "Vulkan", 64, [_ins(dict(AO, upscaler="fsr")), UN], "", with_models),
            ("empty", "DX11", 64, [_ins(A), _ins({"path": "feeder"}), UN], "", with_models),
            ("empty", "DX11", 64, [_ins({"path": "feeder"}), _ins(A), UN], "", with_models),
            ("empty", "DX11", 64, [_ins(A, stop_at=1), UN], "", with_models),
            ("empty", "DX11", 64, [_ins(A), UN], "amd-apidown", {**with_models, "write": game_files}),
            ("hand-opti", "DX11", 64, [_ins(A), UN], "", with_models),
            # the package's ReShade side takes the probe, its OptiScaler side does not
            ("empty", "DX11", 64, [_ins(A), _ins(dict(A, probe=False)), UN], "",
             {**with_models, "probe_dir": _probe_dirs(base)[0]}),
            ("empty", "DX11", 32, [_ins(A), UN], "", {**with_models, "probe_dir": _probe_dirs(base)[0]}),
            ("empty", "DX12", 64, [_ins(AO), UN], "", {**with_models, "probe_dir": _probe_dirs(base)[0]}),
        ]
    for n, (key, api, bits, seq, variant, extra) in enumerate(scen):
        extra = dict(extra)
        req = _inst_req(base, 900 + n, key, None, api, bits, seq=seq, net=_amd_net(variant),
                        **{k: v for k, v in extra.items() if k != "src"})
        req["src"] = req["src"] + extra.get("src", [])
        yield req


def _pv_folders_cached(base: Path):
    if base not in _PV:
        _PV[base] = _pv_folders(base)
    return _PV[base]


def _uninstall(req):
    """uninstall() in the side folder: what it answers and logs, the tree,
    the settings file, the registry and the graphics preferences after."""
    def run(r, lines, reps):
        old_backend = gpupref.backend
        mem = gpupref.Memory()
        mem.values.update(dict(r.get("gpupref") or []))
        gpupref.backend = mem
        try:
            try:
                out = jv(ins.uninstall(game_of(r["game"]), on_log=lines.append))
            except Exception as e:
                out = {"err": type(e).__name__}
            reg = sys.modules["winreg"].dump() if "reg" in r else None
        finally:
            gpupref.backend = old_backend
        pf = Path(r["prefs"])
        return {"r": out, "log": jv(lines), "reg": reg, "gpupref": sorted([k, v] for k, v in mem.values.items()),
                "prefs": pf.read_bytes().decode("utf-8", "replace") if pf.is_file() else None}
    a = _writes(req, run)
    # the settings file holds the side's own path: compared as text above
    a["files"] = [[f[0], f[1], "" if f[0].startswith("settings.json") else f[2]] for f in a["files"]]
    return a


def _un_world(base: Path, n: int, prefs_text=None):
    from core import vulkan
    w = _side_world(base, n)
    w["prefs"] = "{side}/settings.json"
    w["write"] = [["settings.json", prefs_text if prefs_text is not None else
                   {"installs": ["{side}/pv/x", "{side}/pv/y"], "vulkan_games": ["{side}/other"]}]]
    ours = str(vulkan.layer_dir() / vulkan.MANIFEST)
    w["reg"] = [{"entries": []}, {"entries": [["u", VK_KEY, ours, 0], ["u", VK_KEY, ours + "x", 0]]},
                {"entries": [["m64", VK_KEY, ours, 0]]}][n % 3]
    w["gpupref"] = [["{side}\\pv\\x\\Game.exe", "GpuPreference=2;"]]
    return w


def _un_requests(base: Path):
    folders = _pv_folders_cached(base)
    n = 0
    # every pv shape, with the layer lists naming this install or not
    for fi, (key, root, exe, top) in enumerate(folders):
        for variant in range(3):
            n += 1
            g, src = _side_game(key, root, exe, top, "DX11", 64)
            rt = g.get("install_root", g["folder"]).replace("/", "\\")
            pt = [None, {"vulkan_games": [rt], "openxr_games": [rt, "{side}/vr"], "installs": [rt]},
                  {"vulkan_games": [rt, "{side}/b"], "openxr_games": [rt]}][variant]
            req = {"op": "uninstall", "src": src, "game": g, **_un_world(base, n, pt)}
            if variant == 2:
                req["gpupref"] = [[g.get("exe", "x").replace("/", "\\"), "GpuPreference=2;"]]
            yield req
    # every record shape a foreign writer could leave
    for i, root in enumerate(sorted((base / "folders").iterdir(), key=lambda p: p.name)):
        n += 1
        g = {"name": "G", "folder": "{side}/f/" + root.name, "exe": "{side}/f/" + root.name + "/game.exe",
             "api": "DX11", "bitness": 64}
        yield {"op": "uninstall", "src": [[str(root), "f/" + root.name]], "game": g, **_un_world(base, n)}
    # hand-made records: absolute entries the installer writes, ones that
    # escape, sidelined shapes, rtx.conf, DXVK logs, the logs folder,
    # legacy names, a read-only record, a file named only the suffix
    u = base / "un"
    B = ins.BACKUP_SUFFIX
    shapes = {}

    def new(k, files, record, sub=None):
        top = u / k
        r = top / sub if sub else top
        make_pe(r / "Game.exe", 64)
        for rel, data in files.items():
            _w(top / rel, data)
        shapes[k] = (top, r, record)

    side_top = "{side}/un/"
    new("abs", {"Plugins/DLSS/nvngx_dlss.dll": "ours", "Plugins/DLSS/nvngx_dlss.dll" + B: "game",
                "Bin/dxgi.dll": "ReShade", "Bin/dxgi.dll" + B: "orig"},
        lambda k: {"path": "feeder", "files": ["dxgi.dll", "dxgi.dll" + B,
                                               side_top + k + "\\Plugins\\DLSS\\nvngx_dlss.dll",
                                               side_top + k + "\\Plugins\\DLSS\\nvngx_dlss.dll" + B,
                                               "C:\\Windows\\win.ini", "..\\..\\escape.dll", "../Plugins/x.dll"]},
        sub="Bin")
    new("nested-unclaimed", {"Plugins/DLSS/nvngx_dlss.dll": "x", "Plugins/DLSS/nvngx_dlss.dll" + B: "g",
                             "Bin/dxgi.dll": "ReShade"}, lambda k: {"path": "feeder", "files": ["dxgi.dll"]}, sub="Bin")
    new("nested-norecord", {"Plugins/DLSS/nvngx_dlss.dll": "x", "Plugins/DLSS/nvngx_dlss.dll" + B: "g"},
        lambda k: {"path": "feeder", "files": []}, sub="Bin")
    for j, sl in enumerate((["d3dcompiler_47.dll"], "d3dcompiler_47.dll", {"d3dcompiler_47.dll": 1}, [5], None,
                            ["x.dll", "d3dcompiler_47.dll"], 7)):
        new(f"side{j}", {"d3dcompiler_47.dll.dlss5-off": "g", "D3DCOMPILER_47.DLL": "new", "x.dll.DLSS5-OFF": "x"},
            lambda k, sl=sl: {"path": "bridge", "files": ["dlss5-bridge.addon64"], "sidelined": sl})
    for j, rx in enumerate(({"conf": "rtx.conf", "key": "rtx.neuralRendering.enable", "conf_final_newline": False},
                            {"conf": "rtx.conf", "key": "rtx.neuralRendering.enable"},
                            {"conf": "..\\..\\rtx.conf", "key": "a"}, {"conf": "rtx.conf"}, "str", ["l"],
                            {"conf": "missing.conf", "key": "k"}, {"conf": 5, "key": "k"})):
        new(f"remix{j}", {"rtx.conf": "a = 1\nrtx.neuralRendering.enable = True\n"},
            lambda k, rx=rx: {"path": "remix", "files": [], "remix": rx})
    for j, dx in enumerate(({"dxvk": "2.4", "exe": "Game.exe"}, {"dxvk": "2.4"}, {"dxvk": "2.4", "exe": 5},
                            {"dxvk": "", "exe": "Game.exe"})):
        new(f"dxvk{j}", {"Game_d3d11.log": "x", "Game_dxgi.log": "x", "Game_d3d9.log": "x", "d3d11.dll": "x"},
            lambda k, dx=dx: {"path": "feeder", "files": ["d3d11.dll"], **dx})
    new("logs", {"Logs/OptiScaler.log": "x", "Logs/other.LOG": "x", "Logs/keep.txt": "x", "ReShade.log": "x",
                 "OptiScaler.log": "x"}, lambda k: {"path": "optiscaler", "files": ["OptiScaler.ini"]})
    new("logs-empty", {"Logs/OptiScaler.log": "x", "OptiScaler.ini": "x"},
        lambda k: {"path": "optiscaler", "files": ["OptiScaler.ini"]})
    new("legacy", {"dxgi.dll": "ReShade", "dxgi.dll.dlss5kur-yedek": "orig", "a.dll.dlss5-installer-backup": "o"},
        lambda k: None)
    shapes["legacy"][0].joinpath("dlss5kur-kurulum.json").write_text(json.dumps({"dosyalar": ["dxgi.dll",
                                                                                              "dxgi.dll.dlss5kur-yedek"]}))
    new("ro-record", {"dxgi.dll": "ReShade"}, lambda k: {"path": "feeder", "files": ["dxgi.dll"]})
    new("only-suffix", {B: "x", "dxgi.dll": "ReShade"}, lambda k: {"path": "feeder", "files": ["dxgi.dll"]})
    new("ro-file", {"dxgi.dll": "ReShade", "sub/deep/x.fx": "x"},
        lambda k: {"path": "feeder", "files": ["dxgi.dll", "sub\\deep\\x.fx", "host64\\a.dll"]})
    new("dir-backup", {"d.dlss5-autopilot-backup/x": "x", "h/a.dll" + B.upper(): "x", "h/a.dll": "x"},
        lambda k: {"path": "feeder", "files": ["h/a.dll"]})
    new("norecord", {"dxgi.dll": "\0" * 2000 + "ReShade", "d3d11.dll": "plain", "standalone-dlssnr.addon64": "x",
                     "nvngx.dll": "x", "reshade-shaders/Shaders/Includes/vort_a.fxh": "x",
                     "reshade-shaders/Shaders/lumenite_K.fx": "x", "reshade-shaders/Textures/lumenite_t.png": "x",
                     "nvngx_dlss.dll": "x", "nvngx_dlss.dll.dlss5-dlss-original": "x", "ReShade.ini": "x",
                     "plugins/RTX40MFG.asi": "x", "dinput8.dll": "x", "D3D9.dll": "x", "bin/d3d9.dll": "x",
                     "host64/x.dll": "x", "dlss5-autopilot-orphan.txt": "x"}, lambda k: None)
    new("norecord-remix", {".trex/d3d9.dll": "\0" * 50 + "rtx.neuralUplift", "d3d9.dll": "stub",
                           "dxgi.dll" + B: "orig"}, lambda k: None)
    new("bad-json", {"dxgi.dll": "ReShade"}, lambda k: None)
    shapes["bad-json"][0].joinpath(ins.MANIFEST).write_bytes(b"\xff\xfe{")
    for k, (top, r, record) in shapes.items():
        rec = record(k)
        n += 1
        g = {"name": "G", "folder": side_top + k, "exe": side_top + k + "/" + str((r / "Game.exe").relative_to(top)),
             "api": "DX11", "bitness": 64}
        if r != top:
            g["install_root"] = side_top + k + "/" + r.name
        req = {"op": "uninstall", "src": [[str(top), "un/" + k]], "game": g, **_un_world(base, n)}
        if rec is not None:
            req["write"].append(["un/" + k + "/" + (r.name + "/" if r != top else "") + ins.MANIFEST, rec])
        if k == "ro-record":
            req["attrs"] = [["un/ro-record/" + ins.MANIFEST, True, False]]
        if k == "ro-file":
            req["attrs"] = [["un/ro-file/dxgi.dll", True, False], ["un/ro-file/sub/deep/x.fx", True, True]]
        yield req


# ------------------------------------------- phase 3: install() end to end

class Stopped(Exception):
    """The window's Stop, raised from on_step."""


def _lock(p: Path):
    """Open p with share mode 0 (a running game's hold); None if it cannot."""
    import ctypes
    from ctypes import wintypes
    k32 = ctypes.WinDLL("kernel32", use_last_error=True)
    k32.CreateFileW.restype = wintypes.HANDLE
    k32.CreateFileW.argtypes = [wintypes.LPCWSTR, wintypes.DWORD, wintypes.DWORD, ctypes.c_void_p,
                                wintypes.DWORD, wintypes.DWORD, wintypes.HANDLE]
    h = k32.CreateFileW(str(p), 0x80000000, 0, None, 3, 0x80, None)
    if h in (None, wintypes.HANDLE(-1).value):
        return None
    return (k32, h)


def _tree_blanked(root: Path):
    out = []
    for f in _tree(root):
        n = f[0]
        if n.startswith("settings.json") or n.endswith(ins.MANIFEST) or n.startswith("c/") or n.startswith("lad/"):
            f = [f[0], f[1], ""]
        if n.endswith("worked-versions.json"):
            f = [f[0], 0, ""]       # holds the clock it was written at
        out.append(f)
    return out


def _read_value(p: Path):
    try:
        b = p.read_bytes()
    except OSError:
        return None
    t = b.decode("utf-8", "replace")
    try:
        return json.loads(t)
    except ValueError:
        return t


def _blank_stamp(d):
    """components.remix_runtime_stamp is [size, mtime_ns]: the time is the
    side's own copy time, so only the size is compared."""
    if isinstance(d, dict):
        c = d.get("components")
        st = c.get("remix_runtime_stamp") if isinstance(c, dict) else None
        if isinstance(st, list) and len(st) > 1:
            c["remix_runtime_stamp"] = [st[0], "t"] + st[2:]
    # the exe's [size, mtime]: the mtime is the side's own copy time
    if isinstance(d, dict) and isinstance(d.get("exe_stamp"), list) and len(d["exe_stamp"]) > 1:
        d["exe_stamp"] = [d["exe_stamp"][0], "t"] + d["exe_stamp"][2:]
    return d


def _blank_at(d):
    """remember_working()'s record carries the clock it was written at."""
    if isinstance(d, dict) and "at" in d:
        d = dict(d, at="t")
    if isinstance(d, dict) and isinstance(d.get("record"), dict):
        d["record"] = _blank_stamp(dict(d["record"]))
    return d


def _install(req):
    """A sequence of installs/uninstalls in one side folder (side.rs install)."""
    import os

    def run(r, lines, reps):
        root = Path(r["dir"]) / "py"
        old_lad = os.environ.get("LOCALAPPDATA")
        os.environ["LOCALAPPDATA"] = str(root / "lad")
        old_backend = gpupref.backend
        old_worked = ins.WORKED
        ins.WORKED = root / "lad" / "dlss5-autopilot" / "worked-versions.json"
        mem = gpupref.Memory()
        mem.values.update(dict(r.get("gpupref") or []))
        gpupref.backend = mem
        locks = []
        out = []
        g = game_of(r["game"])
        try:
            for st in r["seq"]:
                lines.clear()
                reps.clear()
                steps = []
                a = {}
                do = st.get("do")
                if do == "install":
                    o = opt_of(st["opt"])
                    def on_step(i, n, name, stop_at=st.get("stop_at")):
                        steps.append([i, n, name])
                        if stop_at == i:
                            raise Stopped("stopped by the person")
                    try:
                        ins.install(g, o, on_step=on_step, on_log=lines.append)
                        a["r"] = "ok"
                    except Exception as e:
                        a["r"] = {"err": type(e).__name__, "msg": mark(str(e))}
                    a["rep"] = _blank_stamp(rep_json(reps[0] if reps else None))
                    a["provider"] = jv(o.provider)
                    a["renodx_local"] = str(o.renodx_local) if o.renodx_local else None
                elif do == "uninstall":
                    try:
                        a["r"] = jv(ins.uninstall(g, on_log=lines.append))
                    except Exception as e:
                        a["r"] = {"err": type(e).__name__}
                elif do == "attrs":
                    from .prefs import set_attrs
                    for rel, ro, hidden in st["attrs"]:
                        set_attrs(root / rel, ro, hidden)
                elif do == "lock":
                    h = _lock(root / st["rel"])
                    if h:
                        locks.append(h)
                elif do == "unlock":
                    for k32, h in locks:
                        k32.CloseHandle(h)
                    locks.clear()
                elif do == "crash":
                    try:
                        ins.remember_launch_crash(g.install_dir, st.get("when", 0.0), "m.dll", "0xc0000005")
                        off = ins.crash_offer(g)
                        a["r"] = {"offer": off["offer"], "text": mark(off["text"])}
                    except Exception as e:
                        a["r"] = {"err": type(e).__name__}
                    a["launch"] = jv(ins.launch_crash(g.install_dir))
                elif do == "write":
                    for rel, text in st["write"]:
                        (root / rel).parent.mkdir(parents=True, exist_ok=True)
                        (root / rel).write_bytes(text.encode("utf-8"))
                elif do == "mtime":
                    os.utime(root / st["rel"], (st["t"], st["t"]))
                elif do == "rm":
                    (root / st["rel"]).unlink(missing_ok=True)
                elif do == "pin":
                    # the worked record's versions replaced (a build that is gone)
                    wf = ins.WORKED
                    allr = json.loads(wf.read_text(encoding="utf8"))
                    for v in allr.values():
                        v["versions"] = st["versions"]
                        for rk, rv in (st.get("record") or {}).items():
                            v["record"][rk] = rv
                    wf.write_text(json.dumps(allr), encoding="utf8")
                elif do == "updated":
                    u = ins.game_updated(g)
                    a["r"] = [u["updated"], jv(u["gone"]), u["offer"], mark(u["text"])]
                elif do == "remember":
                    a["r"] = _blank_at(jv(ins.remember_working(g.install_dir, st.get("source", ""))))
                elif do == "worked":
                    a["r"] = _blank_at(jv(ins.worked_versions(g.install_dir)))
                elif do == "check":
                    try:
                        c = ins.rollback_check(g)
                        a["r"] = [c["ok"], jv(c["versions"]), jv(c["missing"]), mark(c["text"])]
                    except Exception as e:
                        a["r"] = {"err": type(e).__name__}
                elif do == "pv":
                    try:
                        a["r"] = [mark(b) for b in ins.preview(g, opt_of(st["opt"])).blockers]
                    except Exception as e:
                        a["r"] = {"err": type(e).__name__}
                elif do == "hpdir":
                    ins.HP_DIR = (root / st["rel"]) if st.get("rel") else None
                elif do == "mm":
                    p = root / st["rel"]
                    a["r"] = [mark(ins.mod_manager_refusal(p)),
                              mark(ins.mod_manager_warning(p, st.get("names", [])))]
                elif do == "mmini":
                    gp = str(root / st["rel"]) if st.get("rel") is not None else st["raw"]
                    ini = root / "lad" / "ModOrganizer" / st["inst"] / ins.MO2_INI
                    ini.parent.mkdir(parents=True, exist_ok=True)
                    ini.write_bytes(("[General]\r\ngamePath=@ByteArray(" + gp.replace("\\", "\\\\")
                                     + ")\r\n").encode("utf-8"))
                elif do == "hookw":
                    a["r"] = mark(ins.hook_warning(g.install_dir, st["path"]))
                elif do == "ropts":
                    try:
                        o = ins.rollback_options(g.install_dir, ins.worked_versions(g.install_dir))
                        a["r"] = opts_json(o) if o else None
                    except Exception as e:
                        a["r"] = {"err": type(e).__name__}
                elif do in ("repair", "rollback"):
                    def on_step(i, n, name):
                        steps.append([i, n, name])
                    try:
                        getattr(ins, do)(g, on_step=on_step, on_log=lines.append)
                        a["r"] = "ok"
                    except Exception as e:
                        a["r"] = {"err": type(e).__name__, "msg": mark(str(e))}
                    a["rep"] = _blank_stamp(rep_json(reps[0] if reps else None))
                a["log"] = jv(list(lines))
                a["steps"] = jv(steps)
                a["files"] = _tree_blanked(root)
                a["man"] = _blank_stamp(_read_value(root / r.get("man", "") / ins.MANIFEST))
                out.append(a)
        finally:
            for k32, h in locks:
                k32.CloseHandle(h)
            gpupref.backend = old_backend
            ins.WORKED = old_worked
            ins.HP_DIR = None
            if old_lad is None:
                os.environ.pop("LOCALAPPDATA", None)
            else:
                os.environ["LOCALAPPDATA"] = old_lad
        reg = sys.modules["winreg"].dump() if "reg" in r else None
        pf = Path(r["prefs"])
        return {"seq": out, "reg": reg, "gpupref": sorted([k, v] for k, v in mem.values.items()),
                "prefs": pf.read_bytes().decode("utf-8", "replace") if pf.is_file() else None}
    a = _writes(req, run)
    a.pop("files", None)
    return a


RS_VER = "6.9.0"
FEEDER_TAGS = ("v2.0.0", "v1.18.0-beta.2", "v0.7.0")
NR_LABELS = ("310.5.0", "310.4.2")
DLSS_LABELS = ("310.4.0", "310.3.0")
RENODX_LABELS = ("4.70", "4.60", "4.55")
DLSSNR_N = "nvngx_dlssnr.dll"


def _comp(base: Path, drop: str = "") -> Path:
    """Hand-made component archives under the names download() caches them
    by, so nothing is fetched: ReShade (a zip behind an MZ stub, the two
    DLLs over 1 MB holding "ReShade"), the add-ons, dlssnr/dlss/dlssd zips."""
    import io
    import zipfile
    from . import vulkan as _vk
    c = base / ("comp-" + drop if drop else "comp") / "cache"
    if c.is_dir():
        return c
    c.mkdir(parents=True)

    def z(members):
        bio = io.BytesIO()
        with zipfile.ZipFile(bio, "w", zipfile.ZIP_DEFLATED) as zf:
            for n, data in members.items():
                zf.writestr(n, data)
        return bio.getvalue()
    big = bytes(1 << 20)
    (c / f"ReShade_Setup_{RS_VER}_Addon.exe").write_bytes(
        b"MZ" + bytes(62) + z({"ReShade64.dll": b"MZ64" + big + b"ReShade",
                               "ReShade32.dll": b"MZ32" + big + b"ReShade",
                               "ReShade64.json": _vk.GOOD64, "ReShade32.json": _vk.GOOD32,
                               "ReShade64_XR.json": _vk._xr()}))
    (c / "neural-upstream-v1.2.0.addon64").write_bytes(b"MZ upstream")
    (c / "dlss5-bridge-v1.4.12.addon64").write_bytes(b"MZ bridge")
    for lb in NR_LABELS:
        (c / f"dlssnr-{lb}.zip").write_bytes(z({"x/" + DLSSNR_N: b"MZ nr " + lb.encode()}))
    for lb in DLSS_LABELS:
        (c / f"dlss-{lb}.zip").write_bytes(z({"nvngx_dlss.dll": b"MZ dlss " + lb.encode()}))
        (c / f"dlssd-{lb}.zip").write_bytes(z({"nvngx_dlssd.dll": b"MZ dlssd " + lb.encode()}))
    for lb in RENODX_LABELS:
        (c / f"renodx-{lb}.zip").write_bytes(z({"renodx-dlss5.addon64": b"MZ renodx " + lb.encode()}))
    (c / "renodx-sf-1.0.zip").write_bytes(z({"renodx-dlss.addon64": b"MZ sf"}))
    feeder = {"dlss5-feed.addon64": b"MZ feed64", "dlss5-feed.addon32": b"MZ feed32", "DLSS5_Feed.fx": b"// feed",
              "dlss5-feed-host64.exe": b"MZ host"}
    for tag in FEEDER_TAGS:
        (c / f"{tag}-DLSS5-Feeder.zip").write_bytes(z({f"DLSS5-Feeder/{k}": v + tag.encode() for k, v in feeder.items()}))
    # The pinned pack is SHA-256 checked file by file: only the real one
    # (in this machine's cache once an install fetched it) reaches the
    # copy; the made-up one walks the refusal.
    if (REAL_CACHE / sources.LUMENITE_ZIP_NAME).is_file():
        shutil.copyfile(REAL_CACHE / sources.LUMENITE_ZIP_NAME, c / sources.LUMENITE_ZIP_NAME)
    else:
        (c / sources.LUMENITE_ZIP_NAME).write_bytes(z({
        "LumeniteFX-mainline/Shaders/lumenite_Kernel.fx": b"k", "LumeniteFX-mainline/Shaders/lumenite_QuantMotion.fx": b"q",
        "LumeniteFX-mainline/Shaders/other.fx": b"o", "LumeniteFX-mainline/Shaders/include/lumenite_Helpers.fxh": b"h",
        "LumeniteFX-mainline/Shaders/include/readme.txt": b"r", "LumeniteFX-mainline/Textures/lumenite_bluenoise256.png": b"p"}))

    (c / sources.VORT_ZIP_NAME).write_bytes(z({
        "vort_Shaders-main/Shaders/vort_Motion.fx": b"v", "vort_Shaders-main/Shaders/Includes/vort_Filters.fxh": b"f",
        "vort_Shaders-main/Shaders/Includes/vort_Defs.fxh": b"d", "vort_Shaders-main/Textures/vort_BlueNoise.png": b"n"}))
    for lb in DLSS_LABELS:
        (c / f"dlssg-{lb}.zip").write_bytes(z({"nvngx_dlssg.dll": b"MZ dlssg " + lb.encode()}))
    (c / f"remix-runtime-{REMIX_TAG}-d3d9.dll").write_bytes(b"MZ" + b"\0" * 298 + b"rtx.neuralRendering" + b"\0" * 20)
    (c / f"remix-runtime-{REMIX_TAG}-remix_nvngx.dll").write_bytes(b"MZ remix nvngx")
    fg = {"OptiScaler/amd_fidelityfx_loader_dx12.dll": b"MZ l", "OptiScaler/amd_fidelityfx_framegeneration_dx12.dll": b"MZ f"}
    opti = {"OptiScaler.dll": b"MZ opti", "OptiScaler.ini": b"[DlssNr]\r\nEnabled=false\r\n[FrameGen]\r\nEnabled=false\r\n",
            "nvngx.dll_dlssnr.dll": b"MZ fwd", "setup_windows.bat": b"x", "OptiScaler.pdb": b"x", "Licenses/x.md": b"l"}
    for tag, asset, members in _OPTI_ZIPS:
        m = {"nodll": {k: v for k, v in opti.items() if k != "OptiScaler.dll"}, "nofg": opti,
             "full": {**opti, **fg}, "wrapped": {f"Opti-{tag}/{k}": v for k, v in {**opti, **fg}.items()}}[members]
        (c / optiscaler._archive_name(tag, f"https://x/{tag}/{asset}")).write_bytes(z(m))
    sa = {"standalone-dlssnr.addon64": b"MZ sa", "nvngx.dll": b"MZ sa bridge",
          "reshade-shaders/Shaders/DLSS5_AIO_Feed.fx": b"// aio", "reshade-shaders/Shaders/StandaloneBoundary.fx": b"// b"}
    (c / f"standalone-{SA_TAG}-64-bit.zip").write_bytes(z(sa))
    (c / "standalone-v2.0.0-64-bit.zip").write_bytes(z({k: v for k, v in sa.items() if "Boundary" not in k}))
    (c / "standalone-v1.9.0-64-bit.zip").write_bytes(z({k: v for k, v in sa.items() if "AIO_Feed" not in k}))
    for name, data in (("standalone-dlssnr.addon64", b"MZ sa"), ("nvngx.dll", b"MZ sa bridge"),
                       ("DLSS5_AIO_Feed.fx", b"// aio")):
        (c / f"standalone-v1.0.0-{name}").write_bytes(data)
    for tag, members in UPLIFT_ZIPS.items():
        (c / f"GITC-Uplift-{tag}.zip").write_bytes(z(members))
    (c / f"REFramework_{REFW_TAG}.zip").write_bytes(z({"REFramework/dinput8.dll": b"MZ" + bytes(1 << 20) + b"REFramework"}))
    import tarfile
    for ver, names in ((DXVK_TAG, ("d3d9.dll", "d3d11.dll", "dxgi.dll", "d3d8.dll", "d3d10core.dll")),
                       ("v0.1", ("d3d11.dll",))):
        bio = io.BytesIO()
        with tarfile.open(fileobj=bio, mode="w:gz") as tf:
            for arch in ("x64", "x32"):
                for n_ in names:
                    data = b"MZ DXVK " + arch.encode() + n_.encode()
                    ti = tarfile.TarInfo(f"dxvk-{ver}/{arch}/{n_}")
                    ti.size = len(data)
                    tf.addfile(ti, io.BytesIO(data))
        (c / f"dxvk-{ver}.tar.gz").write_bytes(bio.getvalue())
    (c / f"RTX40MFG-Unlock-{MFG_TAG}.zip").write_bytes(z({
        "Universal/RTX40MFGCore.dll": b"MZ core", "Universal/RTX40MFG.asi": b"MZ asi",
        "Universal/RTX40MFG-UI.addon64": b"MZ ui", "Universal/global.ini": b"[GlobalSets]\nLoadPlugins=1\n"}))
    (c / "RTX40MFG-Unlock-v1.1.zip").write_bytes(z({"RTX40MFGCore.dll": b"MZ core"}))
    (c / f"Ultimate-ASI-Loader-{LOADER_TAG}_x64.zip").write_bytes(z({"dinput8.dll": b"MZ" + bytes(1 << 18) + b"Ultimate ASI Loader"}))
    for name, members in _amd_zips().items():
        (c / name).write_bytes(z(members))
    for f in list(c.iterdir()):
        if drop and f.name.startswith(drop):
            f.unlink()
    return c


AMD_REAL = REAL_CACHE / "dlssnr-amd"
AMD_TAG = "v0.1.1m1"


def _amd_asset(bits, tag=AMD_TAG):
    return f"DLSSNR-AMD-Vulkan-Windows-{tag[1:]}-preview-{'x86_64' if bits == 64 else 'i686'}.zip"


def _amd_real_models():
    """The models a real install read out of nvngx_dlssnr.dll, when this PC
    has them (only the real bytes pass the SHA-256 pins)."""
    from core import amdnr
    d = AMD_REAL / "models"
    ok = all((d / n).is_file() and amdnr._sha(d / n) == h for n, h in amdnr.MODEL_SHA.items())
    return d if ok else None


def _amd_ini(name, fallback):
    for d in sorted(AMD_REAL.glob("DLSSNR-AMD-Vulkan-Windows-*")):
        f = d / "ini" / name
        if f.is_file():
            return f.read_bytes()
    return fallback


def _amd_zips():
    import hashlib
    ini_rs = _amd_ini("dlssnr-amd-addon.ini", b"[Network]\r\nModel=CC_SILVER_AARDWOLD\r\n[RenoDX]\r\nEnabled=0\r\n")
    ini_op = _amd_ini("dlssnr-amd-optiscaler-renodx.ini", b"[Network]\r\nModel=CC_SILVER_AARDWOLD\r\n")
    md = _amd_real_models()
    small_sha = hashlib.sha256((md / "CC_SMALL_FP8.bin").read_bytes()).hexdigest() if md else "0" * 64
    full = {
        "dlssnr-amd/dlssnr_amd_runtime.dll": b"MZ runtime", "dlssnr-amd/dlssnr-amd.ini": b"[skipped]",
        "dlssnr-amd/sub/Weights.bin": b"w", "dlssnr-amd/CC_SMALL_FP8_OPTIMIZED-ultra/t.bin": b"t",
        "ini/dlssnr-amd-addon.ini": ini_rs, "ini/dlssnr-amd-optiscaler-renodx.ini": ini_op,
        "model-tools/dlssnr_extract_model.exe": b"MZ not a program",
        "model-tools/dlssnr-int4-weights.exe": b"MZ not a program",
        "model-tools/CC_SMALL_FP8_OPTIMIZED_INT4.bin.sha256": ("ab" * 32 + "  x\n").encode(),
        "optiscaler/release/OptiScaler.dll": b"MZ opti", "optiscaler/release/OptiScaler/a.txt": b"a",
        "optiscaler/release/OptiScaler.ini": b"\xef\xbb\xbf[Plugins]\r\nLoadAsiPlugins=auto\r\n[Log]\r\nLogToFile=auto\r\n",
        "optiscaler/release/Licenses/l.txt": b"l", "optiscaler/OptiScaler_LICENSE.txt": b"gpl",
        "optiscaler/OptiScaler_SOURCE.txt": b"src", "optiscaler/asi/dlssnr-amd.asi": b"MZ asi",
        "optiscaler/asi/nr_present_probe.exe": b"MZ probe",
        "reshade/ReShade64.dll": b"MZ rs64", "reshade/ReShade32.dll": b"MZ rs32",
        "reshade/dlssnr_amd.addon64": b"MZ a64", "reshade/dlssnr_amd.addon32": b"MZ a32",
        "reshade/reshade-shaders/Shaders/a.fx": b"// a", "reshade/ReShade.ini": b"[GENERAL]\r\n",
        "reshade/ReShadePreset.ini": b"x", "reshade/ReShadePreset-d3d9.ini": b"x", "reshade/vk-override/x.json": b"{}",
        "CC_SMALL_FP8_OPTIMIZED/CC_SMALL_FP8_OPTIMIZED.delta": b"NRXDIFF1" + bytes(4),
        "CC_SMALL_FP8_OPTIMIZED/CC_SMALL_FP8_OPTIMIZED.bin.sha256": (small_sha + " *x\n").encode(),
        "CC_SILVER_AARDWOLD_OPTIMIZED/CC_SILVER_AARDWOLD_OPTIMIZED.delta": b"NRXDIFF1" + bytes(3),
        "CC_SILVER_AARDWOLD_OPTIMIZED/CC_SILVER_AARDWOLD_OPTIMIZED.bin.sha256": b"c" * 64,
        "install.ps1": b"never run", "dxvk/d3d11.dll": b"MZ never",
        "dlssnr-amd/../../escaped.txt": b"x", "LICENSE": b"PolyForm",
    }
    lean = {k: v for k, v in full.items() if not k.startswith("optiscaler/asi/")}
    return {_amd_asset(64): full, _amd_asset(32): full, _amd_asset(64, "v0.1.0"): lean}


def _amd_net(variant=""):
    """DLSSNR-AMD's release list; the digests of the zips in the cache."""
    import hashlib
    import io
    import zipfile
    from core import amdnr

    def digest(members):
        bio = io.BytesIO()
        with zipfile.ZipFile(bio, "w", zipfile.ZIP_DEFLATED) as zf:
            for n, data in members.items():
                zf.writestr(n, data)
        return "sha256:" + hashlib.sha256(bio.getvalue()).hexdigest()
    zips = _amd_zips()

    def rel(tag, pub, bad=False):
        names = [_amd_asset(64, tag), _amd_asset(32, tag)] if tag == AMD_TAG else [_amd_asset(64, tag)]
        return {"tag_name": tag, "published_at": pub, "draft": False, "assets": [
            {"name": n, "browser_download_url": f"https://dl/amd/{n}",
             "digest": "sha256:" + "0" * 64 if bad else digest(zips[n])} for n in names]
            + [{"name": "DLSSNR-AMD-launcher-x.zip", "browser_download_url": "https://dl/amd/l.zip"}]}
    rels = [rel(AMD_TAG, "2026-12-01", variant == "amd-baddigest")]
    if variant == "amd-lean":
        rels = [rel("v0.1.0", "2026-12-02")] + rels
    t = {amdnr.LIST_API: {"body": json.dumps(rels)}}
    if variant == "amd-apidown":
        t[amdnr.LIST_API] = {"exc": {"cls": "HTTPError", "code": 503, "msg": "Service Unavailable"}}
    return t


REMIX_TAG = "v0.3.1"
REFW_TAG = "nightly-01200"
DXVK_TAG = "v2.7.1"
MFG_TAG = "v1.2.1"
LOADER_TAG = "v9.7.4"
SA_TAG = "v2.2.0"
# (tag, asset, members): the standard zip, one without FG libraries, one
# that is not OptiScaler (#364), one wrapped in a folder
_OPTI_ZIPS = (("v9.9", "OptiScaler_v9.9.zip", "full"), ("p1", "OptiScaler-NR-p1.zip", "nofg"),
              ("p1", "OptiScaler-NR-p1-rtx40-mfg.zip", "full"), ("f1", "OptiScaler_f1.zip", "wrapped"),
              ("j1", "OptiScaler_j1.zip", "nodll"))
_UP = {"gitc-uplift.addon64": b"MZ up64", "gitc-uplift.addon32": b"MZ up32", "gitc-uplift-helper64.exe": b"MZ help",
       "Shaders/Uplift.fx": b"// up", "Shaders/UpliftMask.fx": b"// mask"}
UPLIFT_ZIPS = {"v1.0": _UP, "v0.9": {k: v for k, v in _UP.items() if "Mask" not in k}}


def _sums(members, bad=""):
    import hashlib
    lines = []
    for k, v in members.items():
        h = hashlib.sha256(v).hexdigest()
        if k.endswith(bad) and bad:
            h = "0" * 64
        lines.append(f"{h.upper() if 'helper' in k else h}  *GITC-Uplift/{k}")
    return "\r\n".join(lines + ["garbage line", "1234 Uplift.fx"]) + "\n"


def _rel(tag, names):
    return {"tag_name": tag, "assets": [{"name": n, "browser_download_url": f"https://dl/{tag}/{n}", "size": 1}
                                        for n in names]}


def _inst_net(variant=""):
    """The API answers for the components above; variant drops or breaks one."""
    rhi = ([_rel(f"dlssnr-{lb}", ["a.zip"]) for lb in NR_LABELS]
           + [_rel(f"dlss-{lb}", ["a.zip"]) for lb in DLSS_LABELS]
           + [_rel(f"dlssd-{lb}", ["a.zip"]) for lb in DLSS_LABELS]
           + [_rel(f"renodx-dlss5-{lb}", ["a.zip"]) for lb in RENODX_LABELS]
           + [_rel("renodx-dlss-SF-1.0", ["a.zip"])])
    t = {sources.RESHADE_HOME: {"body": f'<a href="/downloads/ReShade_Setup_{RS_VER}_Addon.exe">x</a>'},
         sources.UPSTREAM_API: {"body": json.dumps(_rel("v1.2.0", ["nvngx.dll.addon64"]))},
         sources.BRIDGE_API: {"body": json.dumps(_rel("v1.4.12", ["dlss5-bridge.addon64"]))},
         sources.RHI_API: {"body": json.dumps(rhi)}}
    rels = [{"tag_name": t, "draft": False, "prerelease": "beta" in t, "published_at": "2026-01-01T00:00:00Z",
             "assets": [{"name": "DLSS5-Feeder.zip", "browser_download_url": f"https://dl/{t}/DLSS5-Feeder.zip"}]}
            for t in FEEDER_TAGS]
    t[sources.FEEDER_LIST_API] = {"body": json.dumps(rels)}
    for h in sources.RESHADE_HEADERS:
        t[sources.RESHADE_HEADERS_BASE + h] = {"body": "// " + h}
    if variant != "no-dlssg":
        t[sources.RHI_API]["body"] = json.dumps(rhi + [_rel(f"dlssg-{lb}", ["a.zip"]) for lb in DLSS_LABELS])
    t[sources.REMIX_RUNTIME_API] = {"body": json.dumps(_rel(REMIX_TAG, ["d3d9.dll", "remix_nvngx.dll", "x.txt"]))}

    def orel(tag, assets, pub="2026-01-01"):
        return {"tag_name": tag, "published_at": pub, "assets": [
            {"name": a, "browser_download_url": f"https://x/{tag}/{a}"} for a in assets]}
    t[optiscaler.API] = {"body": json.dumps(orel("v9.9", ["OptiScaler_v9.9.zip", "notes.txt"]))}
    t[optiscaler.PRESR_API] = {"body": json.dumps([orel("p1", ["OptiScaler-NR-p1.zip", "OptiScaler-NR-p1-rtx40-mfg.zip"]),
                                                   orel("nightly", ["OptiScaler-NR-n.zip"], "2027-01-01")])}
    t[optiscaler.FORK_API] = {"body": json.dumps([orel("f1", ["OptiScaler_f1.zip", "OptiScaler_f1_with_DLSS.zip"])])}
    t[optiscaler.JANBLADE_API] = {"body": json.dumps([orel("j1", ["OptiScaler_j1.zip"])])}
    t[sources.STANDALONE_API] = {"body": json.dumps(_rel(SA_TAG, ["DLSS5-ReShade-AIO-v2.2.0-64-bit.zip"]))}
    t[sources.UPLIFT_API] = {"body": json.dumps([
        {**_rel("v1.0", ["GITC-Uplift-v1.0.zip", "SHA256SUMS.txt"]), "published_at": "2026-02-01"},
        {**_rel("v0.9", ["GITC-Uplift-v0.9.zip"]), "published_at": "2026-01-01"}])}
    t["https://dl/v1.0/SHA256SUMS.txt"] = {"body": _sums(_UP)}
    if variant == "sa-loose":
        t[sources.STANDALONE_API] = {"body": json.dumps(_rel("v1.0.0", list(sources.STANDALONE_ASSETS)))}
    if variant in ("sa-noboundary", "sa-nofeed"):
        tag = {"sa-noboundary": "v2.0.0", "sa-nofeed": "v1.9.0"}[variant]
        t[sources.STANDALONE_API] = {"body": json.dumps(_rel(tag, [f"DLSS5-ReShade-AIO-{tag}-64-bit.zip"]))}
    if variant == "sa-missing":
        t[sources.STANDALONE_API] = {"body": json.dumps(_rel("v3.0.0", ["nvngx.dll", "readme.md"]))}
    if variant == "up-badsum":
        t["https://dl/v1.0/SHA256SUMS.txt"] = {"body": _sums(_UP, "UpliftMask.fx")}
    if variant == "up-nosums":
        t["https://dl/v1.0/SHA256SUMS.txt"] = {"exc": {"cls": "HTTPError", "code": 404, "msg": "Not Found"}}
    if variant == "up-old":
        t[sources.UPLIFT_API] = {"body": json.dumps([_rel("v0.9", ["GITC-Uplift-v0.9.zip"])])}
    if variant == "up-none":
        t[sources.UPLIFT_API] = {"body": json.dumps([_rel("v2", ["readme.md"])])}
    if variant == "api-down":
        for k in (sources.UPLIFT_API, sources.STANDALONE_API, sources.REMIX_RUNTIME_API, optiscaler.API,
                  optiscaler.PRESR_API):
            t[k] = {"exc": {"cls": "HTTPError", "code": 503, "msg": "Service Unavailable"}}
    from core import dxvk as _dx, mfg as _mfg, refw as _rf
    t[_rf.API] = {"body": json.dumps(_rel(REFW_TAG, ["REFramework.zip", "REFramework_TDB.zip"]))}
    t[_dx.API] = {"body": json.dumps(_rel(DXVK_TAG, [f"dxvk-native-{DXVK_TAG}.tar.gz", f"dxvk-{DXVK_TAG}.tar.gz"]))}
    t[_mfg.PIN_API] = {"body": json.dumps(_rel(MFG_TAG, [f"Universal-RTX-40-MFG-Unlock-{MFG_TAG}.zip"]))}
    t[_mfg.LOADER_API] = {"body": json.dumps(_rel(LOADER_TAG, ["Ultimate-ASI-Loader.zip", "Ultimate-ASI-Loader_x64.zip"]))}
    if variant == "refw-none":
        t[_rf.API] = {"body": json.dumps(_rel(REFW_TAG, ["REFramework_TDB.zip"]))}
    if variant == "dxvk-old":
        t[_dx.API] = {"body": json.dumps(_rel("v0.1", ["dxvk-v0.1.tar.gz"]))}
    if variant == "mfg-shape":
        t[_mfg.PIN_API] = {"exc": {"cls": "HTTPError", "code": 404, "msg": "Not Found"}}
        t[_mfg.API] = {"body": json.dumps([{**_rel("v1.3.2", ["RTXMFG-v1.3.2.zip"]), "published_at": "2026-03-01"}])}
    if variant == "mfg-list":
        t[_mfg.PIN_API] = {"exc": {"cls": "HTTPError", "code": 404, "msg": "Not Found"}}
        t[_mfg.API] = {"body": json.dumps([{**_rel("v1.1", ["Universal-RTX-40-MFG-Unlock-v1.1.zip"]),
                                            "published_at": "2026-03-01"}])}
    if variant == "mfg-noloader":
        t[_mfg.LOADER_API] = {"body": json.dumps(_rel(LOADER_TAG, ["Ultimate-ASI-Loader.zip"]))}
    if variant == "rhi-503":
        t[sources.RHI_API] = {"exc": {"cls": "HTTPError", "code": 503, "msg": "Service Unavailable"}}
    if variant == "no-rhi":
        t[sources.RHI_API] = {"status": 503, "body": "x"}
    if variant == "no-reshade":
        t[sources.RESHADE_HOME] = {"status": 503, "body": "x"}
    return t


INST_OPTS = [{"path": "feeder"}, {"path": "feeder", "provider": 2}, {"path": "feeder", "provider": 4},
             {"path": "feeder", "provider": 5}, {"path": "feeder", "provider": 0, "feed": {"work_resolution": 50}},
             {"path": "feeder", "feeder_tag": "v0.7.0"}, {"path": "feeder", "feed_helper": True},
             {"path": "feeder", "feeder_prerelease": True}, {"path": "feeder", "provider": 9},
             {"path": "upstream"}, {"path": "native"}, {"path": "bridge"}, {"path": "renodx"},
             {"path": "upstream", "dlssd": "310.3.0"}, {"path": "native", "dlss": "310.3.0", "keep_game_dlss": False},
             {"path": "bridge", "native_dlss": True, "feed": {"ofa_grid": 8}}, {"path": "native", "gpu_pref": True},
             {"path": "native", "dlssnr": "310.4.2"}, {"path": "upstream", "vr": True}]


def _inst_world(base: Path, n: int, variant="", prefs_text=None, drop=""):
    w = _side_world(base, n)
    w["prefs"] = "{side}/settings.json"
    w["net"] = _inst_net(variant)
    w["src"] = [[str(_comp(base, drop)), "c/cache"]]
    w["write"] = [["settings.json", prefs_text if prefs_text is not None else {"installs": ["{side}/other"]}]]
    w["gpupref"] = []
    w["other_gpu"] = ["", "AMD Radeon"][n % 2]
    return w


def _inst_req(base, n, key, o, api="DX11", bits=64, seq=None, variant="", prefs_text=None, drop="", net=None,
              **kw):
    k, root, exe, top = next(f for f in _pv_folders_cached(base) if f[0] == key)
    g, src = _side_game(k, root, exe, top, api, bits)
    w = _inst_world(base, n, variant, prefs_text, drop)
    w["net"].update(net or {})
    w["src"] = src + w["src"]
    man = g.get("install_root", g["folder"]).replace("{side}/", "")
    req = {"op": "install", **w, "game": g, "man": man,
           "seq": seq if seq is not None else [{"do": "install", "opt": o}, {"do": "uninstall"}]}
    for k2, v in kw.items():
        req[k2] = (req.get(k2) or []) + v if isinstance(v, list) else v
    return req


def _dalgaf_requests(base: Path):
    """3.0 Dalga F: game_updated / repair after a game update, and
    remember_working / rollback_check / rollback_options / rollback."""
    k, root, exe, top = next(f for f in _pv_folders_cached(base) if f[0] == "empty")
    g, _src = _side_game(k, root, exe, top, "DX11", 64)
    exe_rel = g["exe"].replace("{side}/", "")
    man_rel = g.get("install_root", g["folder"]).replace("{side}/", "")
    d = man_rel + "/"
    inst = {"do": "install", "opt": {"path": "feeder"}}
    upd = {"do": "updated"}
    seqs = [
        # nothing installed; then installed and untouched; the exe replaced
        # (an update) with nothing of ours gone; then our proxy overwritten
        # and a file deleted; repair; uninstall
        [upd, inst, upd, {"do": "write", "write": [[exe_rel, "MZ new build"]]}, upd,
         {"do": "write", "write": [[d + "dxgi.dll", "MZ not reshade"]]}, upd,
         {"do": "rm", "rel": d + "dlss5-feed.addon64"}, upd, {"do": "repair"}, upd, {"do": "uninstall"}, upd,
         {"do": "repair"}],
        # files gone with the exe untouched: no update, no offer
        [inst, {"do": "rm", "rel": d + "dlss5-feed.addon64"}, upd, {"do": "mtime", "rel": exe_rel, "t": 4102444800},
         upd],
        # a record from before 3.0 (no exe_stamp): the exe newer than the record
        [{"do": "write", "write": [[d + "dlss5-autopilot.json", json.dumps(
            {"path": "feeder", "complete": True, "proxy": "dxgi.dll", "files": ["dxgi.dll", "x.dll.dlss5-autopilot-backup",
                                                                             5, "", "sub/y.dll"],
             "components": {"reshade": "6.9.0"}})]]},
         {"do": "mtime", "rel": exe_rel, "t": 1000000000}, upd, {"do": "mtime", "rel": exe_rel, "t": 4102444800}, upd,
         {"do": "remember"}, {"do": "write", "write": [[d + "dlss5-autopilot.json", json.dumps(
             {"path": "feeder", "complete": True, "notes": ["x"], "exe_stamp": [1, True]})]]}, upd,
         {"do": "write", "write": [[d + "dlss5-autopilot.json", json.dumps({"path": "optiscaler", "proxy": "dxgi.dll",
                                                                             "exe_stamp": [0, 0], "files": []})]]}, upd,
         {"do": "write", "write": [[d + "dlss5-autopilot.json", json.dumps({"path": "nonsense", "files": ["a"]})]]}, upd,
         {"do": "write", "write": [[d + "dlss5-autopilot.json", "[1, 2]"]]}, upd, {"do": "remember"}],
        # the versions that worked: none yet, an incomplete record, then a
        # working install remembered from every source, read back, checked,
        # turned into options and installed again
        [{"do": "worked"}, {"do": "check"}, {"do": "ropts"}, {"do": "rollback"},
         {"do": "write", "write": [[d + "dlss5-autopilot.json", json.dumps({"path": "feeder", "complete": False})]]},
         {"do": "remember"}, inst, {"do": "remember", "source": "probe"}, {"do": "remember", "source": "bogus"},
         {"do": "worked"}, {"do": "check"}, {"do": "ropts"}, {"do": "rollback"}, {"do": "worked"},
         # a version that is gone, and every kind's way of being gone
         {"do": "pin", "versions": {"feeder": "v9.9.9", "dlssnr": "999.0", "reshade": "6.x", "dlss": "310.3.0",
                                    "renodx": "4.55", "optiscaler": "v0.0.1-nope", "bogus": "1"}},
         {"do": "worked"}, {"do": "check"}, {"do": "rollback"}, {"do": "ropts"},
         {"do": "pin", "versions": {"reshade": "6.9.0", "feeder": "v0.7.0", "dlss": 5, "dlssnr": ""}},
         {"do": "check"}, {"do": "ropts"}, {"do": "rollback"}, {"do": "uninstall"}],
        # gate 3.0: a "test without DLSS" install is never the one that
        # worked; an older record holding nr_off is rolled back with the
        # pass on; renodx_sf is pinned; unpinned components are named
        [{"do": "install", "opt": {"path": "feeder", "nr_off": True}}, {"do": "remember", "source": "probe"},
         {"do": "worked"}, {"do": "check"}, inst, {"do": "remember"},
         {"do": "pin", "versions": {"reshade": "6.9.0", "renodx": "4.55"},
          "record": {"nr_off": True, "components": {"bridge": "v1.0.30", "foveated": "v0.6.0", "dlssnr-amd": "own:ab",
                                                    "mfg": "v1", "dxvk": "", "uplift": 5, "renodx_sf": "x"}}},
         {"do": "worked"}, {"do": "check"}, {"do": "ropts"},
         {"do": "pin", "versions": {"renodx_sf": "nope-1"}, "record": {"path": "renodx"}},
         {"do": "check"}, {"do": "ropts"},
         {"do": "pin", "versions": {"renodx_sf": "nope-1", "renodx": "4.55"}, "record": {"path": "native"}},
         {"do": "check"}, {"do": "ropts"},
         {"do": "pin", "versions": {}, "record": {"path": "foveated", "components": {"foveated": "v0.7.0"}}},
         {"do": "check"}, {"do": "uninstall"}],
        # gate 3.0: the amd and foveated routes' proxies after an update
        *[[{"do": "write", "write": [[d + "dlss5-autopilot.json", json.dumps(
            {"path": path, "complete": True, "proxy": prox, "exe_stamp": [0, 0], "files": [prox]})],
            [d + prox, body]]}, upd]
          for path, prox, body in (
              ("amd", "dxgi.dll", "MZ not reshade"),
              ("amd", "dxgi.dll", "ReShade" + "x" * (1 << 20)),
              ("amd", "dxgi.dll", "OptiScaler.dll".encode("utf-16-le").decode("latin-1") + "x" * (1 << 20)),
              ("foveated", "dxgi.dll", "MZ CheekyHost_Start loader"),
              ("foveated", "dxgi.dll", "MZ other"),
              ("foveated", "version.dll", "MZ CheekyHost_Start loader"),
              ("foveated", "version.dll", "ReShade" + "x" * (1 << 20)),
              ("feeder", "dxgi.dll", "MZ CheekyHost_Start loader"))],
    ]
    for opt in ({"path": "native", "dlssnr": "310.4.2"}, {"path": "renodx"}, {"path": "upstream", "vr": True,
                                                                              "fps_cap": 60}):
        seqs.append([{"do": "install", "opt": opt}, {"do": "remember", "source": "did_it_work"}, {"do": "worked"},
                     {"do": "check"}, {"do": "ropts"}, {"do": "rollback"}, {"do": "updated"},
                     {"do": "write", "write": [[exe_rel, "MZ"]]}, {"do": "rm", "rel": d + "dxgi.dll"},
                     {"do": "updated"}, {"do": "repair"}, {"do": "uninstall"}])
    # 4a: CheekyFoveatedDLSS's loader under the name a route writes (refused
    # before the first write, and a preview blocker), its loader under a
    # name the route does not write (installs, and the hook warning names
    # it); a game with DLSS 5 built in (refused until confirmed, then
    # recorded so an update does not ask again)
    ck = "MZ CheekyHost_Start loader"
    for opt in ({"path": "feeder"}, {"path": "optiscaler", "opti_proxy": "version.dll"},
                {"path": "optiscaler", "opti_proxy": "winmm.dll"}, {"path": "amd"},
                {"path": "upstream", "mfg": True}, {"path": "feeder", "reshade_proxy": "d3d11.dll"}):
        seqs.append([{"do": "write", "write": [[d + "dxgi.dll", ck], [d + "dxgi2.dll", "MZ reshade?"],
                                               [d + "version.dll", ck],
                                               [d + "CheekyFoveatedDLSS/CheekyFoveatedDLSS.ini",
                                                "[CheekyFoveatedDLSS]\nNrEnabled=1\n"]]},
                     {"do": "pv", "opt": opt}, {"do": "hookw", "path": opt["path"]},
                     {"do": "install", "opt": opt}, {"do": "rm", "rel": d + "version.dll"},
                     {"do": "pv", "opt": opt}, {"do": "install", "opt": opt}, {"do": "uninstall"}])
    nr = [[d + "sl.dlss_nr.dll", "MZ"], [d + "nvngx_dlssnr.dll", "MZ game"], [d + "sl.interposer.dll", "MZ"]]
    seqs.append([{"do": "write", "write": nr}, {"do": "pv", "opt": {"path": "feeder"}},
                 {"do": "install", "opt": {"path": "feeder"}},
                 {"do": "pv", "opt": {"path": "feeder", "confirm_builtin_nr": True}},
                 {"do": "install", "opt": {"path": "feeder", "confirm_builtin_nr": True}},
                 {"do": "install", "opt": {"path": "feeder"}}, {"do": "repair"}, {"do": "uninstall"},
                 {"do": "install", "opt": {"path": "optiscaler"}}])
    # highlight protect: on with dials (then hostile dials), off again, on
    # the bridge route, and a build without the shader / with another copy
    hp = {"path": "feeder", "highlight_protect": True, "highlight_strength": 30, "highlight_threshold": 99}
    seqs.append([{"do": "install", "opt": hp}, {"do": "install", "opt": dict(hp, highlight_strength=True,
                                                                             highlight_threshold=-5)},
                 {"do": "install", "opt": {"path": "feeder"}}, {"do": "install", "opt": hp},
                 {"do": "install", "opt": {"path": "bridge", "highlight_protect": True}},
                 {"do": "install", "opt": {"path": "bridge"}}, {"do": "install", "opt": {"path": "native",
                                                                                         "highlight_protect": True}},
                 {"do": "uninstall"}])
    # the OptiScaler frame cap: set, then off (taken back to auto because we
    # set it), then a hand-typed cap left alone; a cap on a route without it
    oc = {"path": "optiscaler", "fps_cap": 60}
    seqs.append([{"do": "install", "opt": oc}, {"do": "install", "opt": dict(oc, fps_cap=0)},
                 {"do": "write", "write": [[d + "OptiScaler.ini", "[Framerate]\nFramerateLimit=45\n"]]},
                 {"do": "install", "opt": dict(oc, fps_cap=0)}, {"do": "install", "opt": dict(oc, fps_cap=True)},
                 {"do": "install", "opt": dict(oc, fps_cap=5000)},
                 {"do": "install", "opt": {"path": "feeder", "fps_cap": 30}}, {"do": "uninstall"}])
    # VR headset mode: the OpenXR layer and no proxy (a ReShade proxy left
    # from the install before is cleared); off again; not without vr
    vh = {"path": "upstream", "vr": True, "vr_headset": True}
    seqs.append([{"do": "pv", "opt": vh}, {"do": "install", "opt": {"path": "upstream", "vr": True}},
                 {"do": "install", "opt": vh}, {"do": "updated"}, {"do": "repair"},
                 {"do": "install", "opt": dict(vh, path="feeder")}, {"do": "install", "opt": dict(vh, vr=False)},
                 {"do": "pv", "opt": dict(vh, path="optiscaler")}, {"do": "uninstall"}])
    # mod managers: MO2's mods/ and overwrite/ folders and Vortex's staging
    # folder refused; a game a global MO2 instance or Vortex manages warned
    mm = [{"do": "write", "write": [["mo/ModOrganizer.ini", "[General]"], ["mo/mods/M1/x.txt", "x"],
                                    ["mo/overwrite/a/b/c/d/x.txt", "x"], ["mo/overwrite/a/b/c/d/e/x.txt", "x"],
                                    ["vx/__folder_managed_by_vortex", ""], ["vx/Mod1/sub/x.txt", "x"],
                                    ["vx/Mod1/sub/deeper/x.txt", "x"], ["gm/Game/Data/vortex.deployment.json", "{}"],
                                    ["gm/G2/vortex.deployment.main.JSON", "{}"], ["gm/G2/vortex.deployment.json", "{}"],
                                    ["gm/G3/Bin/x.txt", "x"]]}]
    for rel in ("mo/mods/M1", "mo/mods", "mo/overwrite/a/b/c/d", "mo/overwrite/a/b/c/d/e", "mo", "vx", "vx/Mod1/sub",
                "vx/Mod1/sub/deeper", "gm/Game", "gm/G2", "gm/G3", "gm/G3/Bin", "nope/x"):
        mm.append({"do": "mm", "rel": rel, "names": ["dxgi.dll", "version.dll"]})
    mm += [{"do": "mmini", "inst": "Skyrim", "rel": "gm/G3"}, {"do": "mmini", "inst": "Other", "raw": "D:\\Elsewhere"},
           {"do": "mmini", "inst": "Broken", "raw": "@@"}]
    for rel in ("gm/G3", "gm/G3/Bin", "gm/G2", "gm"):
        mm.append({"do": "mm", "rel": rel})
    mm += [{"do": "write", "write": [[d + "vortex.deployment.json", "{}"]]}, {"do": "pv", "opt": {"path": "feeder"}},
           {"do": "install", "opt": {"path": "feeder"}},
           {"do": "write", "write": [[d + "__folder_managed_by_vortex", ""]]}, {"do": "pv", "opt": {"path": "feeder"}},
           {"do": "install", "opt": {"path": "feeder"}}, {"do": "uninstall"}]
    seqs.append(mm)
    seqs.append([{"do": "hpdir", "rel": "nohp"}, {"do": "install", "opt": hp},
                 {"do": "write", "write": [["hp/DLSS5_HighlightProtect.fx", "// another copy"]]},
                 {"do": "hpdir", "rel": "hp"}, {"do": "install", "opt": hp}, {"do": "hpdir"}, {"do": "uninstall"}])
    for i, seq in enumerate(seqs):
        yield _inst_req(base, 700 + i, "empty", {}, seq=seq)


def _install_requests(base: Path):
    folders = _pv_folders_cached(base)
    n = 0
    picks = ("empty", "foreign-dxgi", "second-reshade", "hand-opti")
    for fi, (key, root, exe, top) in enumerate(folders):
        for oi, o in enumerate(INST_OPTS):
            if key not in picks and (fi + oi) % 7:
                continue
            for api, bits in (("DX11", 64), ("Vulkan", 64), ("DX9", 32))[: 3 if key in picks else 1]:
                n += 1
                # install, then uninstall: the folder must come back exactly
                yield _inst_req(base, n, key, o, api, bits)
    yield from _scenario_requests(base)
    yield from _route_requests(base)
    yield from _engine_requests(base)
    yield from _update_route_requests(base)
    yield from _fixround_requests(base)
    yield from _wave_b_requests(base)


def _wave_b_own(base: Path) -> dict:
    """The person's own files: real-shaped PE headers, ReShade over 1 MB,
    OptiScaler archives with and without the DLL."""
    import zipfile
    d = base / "wb" / "own"
    if d.is_dir():
        return {p.name: str(p) for p in d.iterdir()}
    d.mkdir(parents=True)
    make_pe(d / "nr64.dll", 64, pad=210_000)
    make_pe(d / "nr32.dll", 32, pad=210_000)
    make_pe(d / "nrsmall.dll", 64)
    make_pe(d / "rs64.dll", 64, blob=b"ReShade", pad=1 << 20)
    make_pe(d / "rs32.dll", 32, blob=b"ReShade", pad=1 << 20)
    make_pe(d / "notrs64.dll", 64, pad=1 << 20)
    make_pe(d / "feed64.addon64", 64)
    make_pe(d / "feed32.addon32", 32)
    for name, members in (("opti.zip", {"OptiScaler.dll": b"MZ own opti", "OptiScaler.ini": b"[DlssNr]\r\nEnabled=false\r\n"}),
                          ("opti-wrapped.zip", {"pkg/OptiScaler.dll": b"MZ w", "pkg/OptiScaler.ini": b"[DlssNr]\r\n"}),
                          ("opti-deep.zip", {"a/OptiScaler.dll": b"MZ a", "b/x.txt": b"x"}),
                          ("opti-nodll.zip", {"OptiScaler.ini": b"x"})):
        with zipfile.ZipFile(d / name, "w") as zf:
            for n_, data in members.items():
                zf.writestr(n_, data)
    (d / "opti.7z").write_bytes(b"7z junk")
    (d / "junk.zip").write_bytes(b"not a zip")
    (d / "text.txt").write_text("x")
    return {p.name: str(p) for p in d.iterdir()}


def _wave_b_requests(base: Path):
    """3.0 wave B: own files, test without DLSS, HUD, look, crash
    protection and the alternate proxy - the decisions, then installs."""
    import os
    own = _wave_b_own(base)
    gd = base / "wb" / "g"
    gd.mkdir(parents=True, exist_ok=True)
    games = [{"name": "G", "folder": str(gd), "api": api, "bitness": bits}
             for api, bits in (("DX11", 64), ("DX12", 64), ("Vulkan", 64), ("DX11", 32), ("OpenGL", 64), ("DX9", 32))]
    owns = [{}, {"dlssnr": own["nr64.dll"]}, {"dlssnr": own["nr32.dll"]}, {"dlssnr": own["nrsmall.dll"]},
            {"reshade": own["rs64.dll"]}, {"reshade": own["rs32.dll"]}, {"reshade": own["notrs64.dll"]},
            {"feeder": own["feed64.addon64"]}, {"feeder": own["feed32.addon32"]},
            {"optiscaler": own["opti.zip"]}, {"optiscaler": own["opti-nodll.zip"]}, {"optiscaler": own["opti.7z"]},
            {"optiscaler": own["junk.zip"]}, {"optiscaler": own["text.txt"]}, {"dlssnr": "  "}, {"dlssnr": ""},
            {"dlssnr": str(gd / "missing.dll")}, {"bogus": "x"}, {"dlssnr": 5}, {"dlssnr": None}, {"reshade": True},
            {"dlssnr": own["nr64.dll"], "reshade": own["rs64.dll"], "feeder": own["feed64.addon64"]},
            {"reshade": own["text.txt"]}, "notadict", [1], {"dlssnr": own["nr64.dll"], "Bogus": ""}]
    routes = ("feeder", "native", "bridge", "renodx", "upstream", "standalone", "uplift", "optiscaler", "remix", "amd", "foveated")
    n = 0
    for gi, g in enumerate(games):
        for ri, path in enumerate(routes):
            for oi, o in enumerate(owns):
                if (gi + ri + oi) % 3 and gi:
                    continue
                n += 1
                opt = {"path": path, "own_files": o, "nr_off": n % 4 == 0, "hud_untouched": n % 3 == 0,
                       "look": [{}, {"LocalToneStrength": 40}, {"AutoMask": True}, 5][n % 4],
                       "vr": n % 7 == 0, "feed_helper": n % 5 == 0, "dxvk": n % 11 == 0,
                       "opti_build": ["", "wilsjo2", "janblade"][n % 3], "native_dlss": n % 2 == 0,
                       "upscaler": ["", "fsr", "xess"][n % 3], "ignore_gpu_mismatch": n % 6 == 0}
                yield {"op": "wave_b", "game": g, "opt": opt, "route": path, "api": g["api"],
                       "gpu": ["NVIDIA GeForce RTX 4060 Ti", [89, 120, None][n % 3]],
                       "amd_ini": ["", "[RenoDX]\r\nNRHookPoint = 0\r\nNeuralUplift = 1\r\n",
                                   "[renodx]\nNRHookPoint=2\nNRHookPoint=0\n[Other]\nNeuralUplift = 1\n",
                                   "  [RenoDX] x\n NeuralUplift =1\n"][n % 4]}
    # the record: crash on launch and the sighting the alternate proxy reads
    md = base / "wb" / "m"
    crashes, sightings = base / "wb" / "crashes.json", base / "wb" / "sightings.json"
    crec, srec = {}, {}
    mans = [
        {"path": "native", "proxy": "dxgi.dll", "api": "DX11", "files": ["dxgi.dll"]},
        {"path": "native", "proxy": "dxgi.dll", "api": "DX11", "nr_off": True},
        {"path": "feeder", "proxy": "dxgi.dll", "api": "DX12", "proxies_tried": ["d3d12.dll"]},
        {"path": "feeder", "proxy": "d3d11.dll", "api": "DX11", "proxies_tried": ["DXGI.dll", 5]},
        {"path": "optiscaler", "proxy": "dxgi.dll", "api": "DX12", "files": ["dxgi.dll", "winmm.dll"]},
        {"path": "optiscaler", "proxy": "winmm.dll", "api": "DX12", "proxies_tried": "dxgi.dll"},
        {"path": "remix", "proxy": "", "api": "DX9"},
        {"path": "standalone", "proxy": "dxgi.dll", "api": "DX11"},
        {"path": "feeder", "proxy": "(vulkan layer)", "api": "Vulkan"},
        {"path": "uplift", "proxy": "dxgi.dll", "api": "OpenGL"},
        {"path": "feeder", "proxy": "dxgi.dll", "api": "DX10", "proxies_tried": 5},
        {"path": "amd", "proxy": "dxgi.dll", "api": "DX11"},
        {"path": "native", "proxy": 7, "api": None, "files": "dxgi.dll"},
    ]
    ats = [2_000_000.0, 1_000_000, 999_999.5, True, "x", None, float("nan"), 10 ** 30]
    missing = [["dxgi.dll"], ["DXGI.DLL", "x.dll"], [], ["d3d11.dll"], "dxgi.dll", None, ["winmm.dll", 3]]
    for i, m in enumerate(mans):
        f = md / f"m{i}"
        f.mkdir(parents=True, exist_ok=True)
        (f / ins.MANIFEST).write_text(json.dumps(m), encoding="utf8")
        os.utime(f / ins.MANIFEST, (1_000_000, 1_000_000))
        if i % 3 == 1:
            (f / "d3d11.dll").write_bytes(b"MZ someone's")
        if i == 4:
            (f / "winmm.dll").write_bytes(b"x")
            (f / "version.dll").write_bytes(b"MZ other")
        key = os.path.normcase(str(f))
        if i % 5 != 4:
            crec[key] = {"at": ats[i % len(ats)], "module": "m", "code": "c"}
        srec[key] = {"at": [2_000_000, 1_000_000 - 30, 1_000_000 - 120, "x"][i % 4], "missing": missing[i % len(missing)]}
    crashes.write_text(json.dumps(crec), encoding="utf8")
    sightings.write_text(json.dumps(srec), encoding="utf8")
    (base / "wb" / "crashes-bad.json").write_text("{not json", encoding="utf8")
    for i in range(len(mans) + 1):
        f = md / f"m{i}"
        g = {"name": "G", "folder": str(f), "api": "DX11", "bitness": 64}
        for cf in (crashes, base / "wb" / "crashes-bad.json"):
            yield {"op": "wave_b", "game": g, "opt": {"path": "native"}, "route": "x", "api": "", "amd_ini": "",
                   "crashes": str(cf), "sightings": str(sightings)}
    # the window's writer: prune to the newest 40, in order
    steps = [[f"C:/Games/G{i}", float(i * 7 % 45), f"m{i}.dll" * (i % 30), "0x" + "c" * (i % 25)] for i in range(45)]
    yield {"op": "remember", "dir": str(base / "wb" / "rem"), "steps": steps}
    yield {"op": "remember", "dir": str(base / "wb" / "rem"), "steps": [["C:/A", 5.0, "", ""], ["c:\\a", 1.5, "x", "y"]]}
    for name in ("nr64.dll", "nr32.dll", "opti.zip", "text.txt"):
        yield {"op": "own_zip", "dir": str(base / "wb" / "zips"), "src": own[name]}
    yield {"op": "own_zip", "dir": str(base / "wb" / "zips"), "src": str(gd / "missing.dll")}

    # installs: install -> install -> uninstall with the new modes
    lad = {"crashes": "{side}/lad/launch-crashes.json", "sightings": "{side}/lad/sightings.json"}
    both = {"dlssnr": own["nr64.dll"], "reshade": own["rs64.dll"], "feeder": own["feed64.addon64"]}
    crash = {"do": "crash", "when": 9e9}
    scen = [
        ("empty", "DX11", 64, [_ins({"path": "feeder", "own_files": both}), _ins({"path": "feeder", "own_files": both}), UN]),
        ("empty", "DX11", 64, [_ins({"path": "native", "own_files": {"reshade": own["rs64.dll"]}}), UN]),
        ("empty", "DX11", 64, [_ins({"path": "renodx", "nr_off": True, "look": {"LocalToneStrength": 35, "AutoMask": False}}),
                               _ins({"path": "renodx"}), UN]),
        ("empty", "DX11", 64, [_ins({"path": "uplift", "nr_off": True}), _ins({"path": "uplift"}), UN]),
        ("empty", "DX11", 64, [_ins({"path": "native", "nr_off": True, "hud_untouched": True, "look": {"AutoMask": 1}}),
                               _ins({"path": "native"}), UN]),
        ("empty", "DX12", 64, [_ins({"path": "optiscaler", "own_files": {"optiscaler": own["opti.zip"], "dlssnr": own["nr64.dll"]},
                                     "opti_build": "wilsjo2", "hud_untouched": True}), UN]),
        ("empty", "DX12", 64, [_ins({"path": "optiscaler", "hud_untouched": True, "nr_off": True}),
                               _ins({"path": "optiscaler", "own_files": {"optiscaler": own["opti.zip"]}}), UN]),
        ("empty", "DX12", 64, [_ins({"path": "optiscaler", "own_files": {"optiscaler": own["opti-nodll.zip"]}}), UN]),
        ("empty", "DX12", 64, [_ins({"path": "optiscaler", "own_files": {"optiscaler": own["opti-deep.zip"]}}), UN]),
        ("empty", "DX11", 64, [_ins({"path": "native"}), crash, _ins({"path": "native", "crash_guard": True}), crash,
                               _ins({"path": "native", "crash_guard": True}), UN]),
        ("empty", "DX11", 64, [_ins({"path": "standalone", "nr_off": True}), _ins({"path": "feeder", "own_files": {"optiscaler": own["opti.zip"]}}), UN]),
        ("empty", "Vulkan", 64, [_ins({"path": "feeder", "own_files": {"reshade": own["rs64.dll"]}}), UN]),
        ("empty", "DX11", 64, [_ins({"path": "feeder", "own_files": {"dlssnr": own["nr32.dll"]}}), UN]),
        ("hand-opti", "DX11", 64, [_ins({"path": "native", "nr_off": True}), UN]),
        ("empty", "DX9", 32, [_ins({"path": "feeder", "own_files": {"feeder": own["feed32.addon32"], "reshade": own["rs32.dll"]}}), UN]),
    ]
    for k, (key, api, bits, seq) in enumerate(scen):
        yield _inst_req(base, 1500 + k, key, None, api, bits, seq=seq, **lad)


def _fixround_requests(base: Path):
    """The fix round's own scenarios (PORTING.md "Fixed in the port"); what
    moved is recorded, read and labelled in rustdiff/fixed/installer.json."""
    R = {"path": "remix"}
    nat = {"path": "native", "keep_game_dlss": False}
    conf = "pv/remix-neural/rtx.conf"
    mine = "a = 1\r\nrtx.neuralRendering.enable = False\r\nb = 2\r\n"
    game_files = [["pv/empty/nvngx_dlss.dll", "GAME DLSS"], ["pv/empty/ReShade.ini", "[GAME]\nmine=1\n"]]
    scen = [
        # remix-prior: the person's own line survives install -> uninstall,
        # install -> install -> uninstall, and a last line with no newline
        ("remix-neural", "DX9", 32, [_ins(R), UN], {"write": [[conf, mine]]}),
        ("remix-neural", "DX9", 32, [_ins(R), _ins(R), UN], {"write": [[conf, mine]]}),
        ("remix-neural", "DX9", 32, [_ins(R), UN], {"write": [[conf, "a = 1\nrtx.neuralRendering.enable = 0"]]}),
        ("remix-neural", "DX9", 32, [_ins(R), UN],
         {"write": [[conf, "\ufeffrtx.neuralRendering.enable = False\nrtx.neuralRendering.enable = 1\n"]]}),
        # a hostile conf_prior in the record is not written into rtx.conf
        ("remix-neural", "DX9", 32, [_ins(R), _wr("pv/remix-neural/" + ins.MANIFEST, json.dumps(
            {"path": "remix", "files": ["dxgi.dll"], "remix": {"conf": "rtx.conf", "key": "rtx.neuralRendering.enable",
                                                              "conf_prior": ["evil = 1\n"]}})), UN], {}),
        # late-refusals: a hand-installed OptiScaler survives the DX10 refusal
        ("hand-opti", "DX10", 64, [_ins({"path": "feeder", "feeder_tag": "v0.7.0"}), UN], {}),
        ("hand-opti", "DX11", 64, [_ins({"path": "feeder", "provider": 5, "feeder_tag": "v0.7.0"}), UN], {}),
        # mfg-partial: dinput8.ini is a folder, the loader cannot be configured
        ("mfg", "DX12", 64, [_ins({"path": "native", "mfg": True}), UN], {"write": [["pv/mfg/dinput8.ini/x", "x"]]}),
        # rollback-record: a failed fresh install leaves the game's own files
        ("empty", "DX11", 64, [_lk("pv/empty/nvngx_dlss.dll"), _ins(nat), UNLK, UN], {"write": game_files}),
        ("empty", "DX11", 64, [_ins(nat), UN], {"write": game_files, "net": {sources.RHI_API: {"status": 403, "body": json.dumps(
            {"message": "API rate limit exceeded for 1.2.3.4"}), "headers": {"X-RateLimit-Remaining": "0"}}}}),
        # delete-readonly, manifest-readonly
        ("empty", "DX11", 64, [_ins(nat), _attrs_at("pv/empty/nvngx_dlssnr.dll", True), UN], {}),
        ("empty", "DX11", 64, [_ins(nat), _attrs_at("pv/empty/" + ins.MANIFEST, True), UN,
                               _attrs_at("pv/empty/" + ins.MANIFEST, False)], {}),
        # backup-bare-name
        ("empty", "DX11", 64, [_ins(nat), _wr("pv/empty/" + ins.BACKUP_SUFFIX, "x"), UN], {"write": game_files}),
        # record-shape
        ("empty", "DX11", 64, [_ins(nat), _wr("pv/empty/" + ins.MANIFEST, json.dumps(
            {"path": "native", "files": ["nvngx_dlssnr.dll", 5, None], "remix": "x", "sidelined": 7, "exe": 3,
             "dxvk": True})), UN], {}),
        ("empty", "DX11", 64, [_ins(nat), _wr("pv/empty/" + ins.MANIFEST, "[1, 2]"), UN], {}),
        ("empty", "DX11", 64, [_wr("pv/empty/" + ins.MANIFEST, json.dumps({"path": "native", "files": 5})),
                               _ins(nat), UN], {}),
    ]
    n = 5000
    for key, api, bits, seq, kw in scen:
        n += 4                       # n % 4 == 0: the RTX 40 (sm 89) world
        yield {**_inst_req(base, n, key, None, api, bits, seq=seq, **kw), "scenario": "fixround"}


def _ins(o, **kw):
    return {"do": "install", "opt": o, **kw}


UN = {"do": "uninstall"}


def _attrs(rel, ro):
    return {"do": "attrs", "attrs": [["pv/empty/" + rel, ro, False]]}


def _scenario_requests(base: Path):
    """The install-level tests: reinstall, route switch, failures injected
    per step with the rollback compared, Stop, the record that cannot be
    written, foreign keys in a file another program wrote."""
    game_files = [["pv/empty/nvngx_dlss.dll", "GAME DLSS"], ["pv/empty/d3dcompiler_47.dll", "OLD COMPILER"],
                  ["pv/empty/ReShade.ini", "[GAME]\nmine=1\n"]]
    nat = {"path": "native", "keep_game_dlss": False}
    up = {"path": "upstream"}
    scen = [
        ("reinstall", [_ins(nat), _ins(nat), UN], {}),
        ("reinstall-up", [_ins(up), _ins(up), UN], {}),
        ("switch", [_ins(up), _ins(nat), UN], {}),
        ("switch3", [_ins({"path": "bridge"}), _ins({"path": "renodx"}), _ins(up), UN], {}),
        ("ro-ini-reinstall", [_ins(nat), _attrs("ReShade.ini", True), _ins(nat), _attrs("ReShade.ini", False), UN], {}),
        ("ro-ini-fresh", [_attrs("ReShade.ini", True), _ins(nat), _attrs("ReShade.ini", False), UN], {}),
        ("ro-game-dlss", [_attrs("nvngx_dlss.dll", True), _ins(nat), _attrs("nvngx_dlss.dll", False), UN], {}),
        ("lock-game-dlss", [{"do": "lock", "rel": "pv/empty/nvngx_dlss.dll"}, _ins(nat), {"do": "unlock"}, UN], {}),
        ("lock-switch", [_ins(up), {"do": "lock", "rel": "pv/empty/dxgi.dll"}, _ins(nat), {"do": "unlock"}, UN,
                         UN], {}),
        ("lock-reinstall", [_ins(nat), {"do": "lock", "rel": "pv/empty/nvngx_dlssnr.dll"}, _ins(nat),
                            {"do": "unlock"}, UN], {}),
        ("record-ro", [_ins(nat), _attrs(ins.MANIFEST, True), _ins(nat), _attrs(ins.MANIFEST, False), UN], {}),
        ("stop-fresh", [_ins(nat, stop_at=2), UN], {}),
        ("stop-first", [_ins(nat, stop_at=0), UN], {}),
        ("stop-reinstall", [_ins(nat), _ins(nat, stop_at=1), UN], {}),
        ("stop-switch", [_ins(up), _ins(nat, stop_at=2), UN], {}),
        ("no-dlssnr", [_ins(nat), UN], {"drop": "dlssnr"}),
        ("no-dlssnr-reinstall", [_ins(up), _ins(up), UN], {"drop": "dlssnr"}),
        ("timeout-dlssnr", [_ins(nat), UN], {"drop": "dlssnr", "net": {
            f"https://dl/dlssnr-{NR_LABELS[0]}/a.zip": {"exc": {"cls": "URLError", "reason": "timed out"}}}}),
        ("html-dlss", [_ins(nat), UN], {"drop": "dlss-", "net": {
            f"https://dl/dlss-{lb}/a.zip": {"body": "<html>blocked</html>"} for lb in DLSS_LABELS}}),
        ("no-rhi", [_ins(nat), UN], {"variant": "no-rhi"}),
        ("no-reshade-site", [_ins(up), UN], {"variant": "no-reshade"}),
        ("no-upstream", [_ins(up), UN], {"drop": "neural", "net": {sources.UPSTREAM_API: {"status": 500, "body": "x"}}}),
        ("rate", [_ins(nat), UN], {"net": {sources.RHI_API: {"status": 403, "body": json.dumps(
            {"message": "API rate limit exceeded for 1.2.3.4"}), "headers": {"X-RateLimit-Remaining": "0"}}}}),
        ("bridge-cfg", [_ins({"path": "bridge", "feed": {"ofa_grid": 4, "junk": 1}}), UN],
         {"write": [["pv/empty/dlss5-bridge.cfg", "keep=1\nofa_grid=16\nstamp=old\n# c\n"]]}),
        ("bridge-legacy", [_ins({"path": "bridge"}), UN],
         {"write": [["pv/empty/dlss5-dx11-bridge.addon64", "MZ old bridge"]]}),
        ("native-legacy", [_ins(nat), UN], {"write": [["pv/empty/dlss5-dx11-bridge.addon64", "MZ old bridge"],
                                                      ["pv/empty/dlss5-feed.addon64", "MZ orphan feed"]]}),
        ("dlssd", [_ins({"path": "native", "dlssd": "310.3.0"}), UN],
         {"write": [["pv/empty/nvngx_dlssd.dll", "GAME RR"]]}),
        ("dlssd-none", [_ins({"path": "native", "dlssd": "x"}), UN], {}),
    ]
    fd = {"path": "feeder"}
    scen += [
        ("feeder-reinstall", [_ins(fd), _ins(fd), UN], {}),
        ("feeder-switch-provider", [_ins(fd), _ins({"path": "feeder", "provider": 4}), _ins({"path": "feeder", "provider": 2}),
                                    UN], {}),
        ("feeder-to-native", [_ins(fd), _ins(nat), UN], {}),
        ("native-to-feeder", [_ins(nat), _ins(fd), UN], {}),
        ("feeder-their-lumenite", [_ins(fd), UN], {"write": [["pv/empty/reshade-shaders/Shaders/Mine/lumenite_Kernel.fx", "x"]]}),
        ("feeder-their-vort", [_ins({"path": "feeder", "provider": 2}), UN],
         {"write": [["pv/empty/reshade-shaders/Shaders/vort/vort_Motion.fx", "x"]]}),
        ("feeder-headers-fail", [_ins(fd), UN], {"net": {sources.RESHADE_HEADERS_BASE + "ReShadeUI.fxh":
                                                         {"status": 404, "body": "nope"}}}),
        ("feeder-ro-preset", [_ins(fd), _attrs("ReShadePreset.ini", True), _ins(fd), _attrs("ReShadePreset.ini", False), UN],
         {}),
        ("feeder-cfg", [_ins({"path": "feeder", "feed": {"preset": 2, "bogus": "x"}}), UN],
         {"write": [["pv/empty/dlss5-feed.cfg", "work_resolution=70\nstale_key=1\n"]]}),
        ("feeder-stop", [_ins(fd), _ins(fd, stop_at=3), UN], {}),
        ("feeder-carry", [_ins(fd), UN], {"prefs_text": {"installs": ["{side}/pv/hand-opti"]},
                                          "write": [["pv/hand-opti/ReShade.ini", "[INPUT]\nKeyOverlay=45,0,0,0\n"]]}),
    ]
    for pt in (121, "F10", 36, "0x24", 99999, -3, [1], 2.9, True):
        scen.append((f"key-{pt}", [_ins(nat), UN], {"prefs_text": {"overlay_key": pt, "installs": []}}))
    n = 0
    for name, seq, kw in scen:
        for gf in (True, False):
            n += 1
            kw2 = dict(kw)
            if gf:
                kw2["write"] = game_files + kw2.get("write", [])
            yield {**_inst_req(base, n, "empty", None, seq=seq, **kw2), "scenario": name}


def _wr(rel, text):
    return {"do": "write", "write": [[rel, text]]}


def _lk(rel):
    return {"do": "lock", "rel": rel}


UNLK = {"do": "unlock"}


def _route_requests(base: Path):
    """The remix, optiscaler, standalone and uplift routes end to end:
    install then uninstall, reinstall, switches, and the injected failures
    (locked / read-only file, Stop, a download that does not arrive, an API
    down) per route."""
    R, RS = {"path": "remix"}, {"path": "remix", "remix_swap": True}
    nat = {"path": "native", "keep_game_dlss": False}
    neural_rt = "\u0000" * 40 + "rtx.neuralRendering" + "\u0000" * 5
    plain_rt = "MZ the mod's own runtime, no pass"
    pr = "pv/remix-plain/"
    scen = [
        ("remix-neural", [_ins(R), UN], {}),
        ("remix-neural", [_ins(R), _ins(R), UN], {}),
        ("remix-neural", [_ins(RS), UN], {}),
        ("remix-neural", [_ins(R), UN], {"write": [["pv/remix-neural/rtx.conf", "rtx.x = 1"]]}),
        ("remix-neural", [_ins(R), UN], {"write": [["pv/remix-neural/rtx.conf", "rtx.neuralRendering.enable = False\r\nrtx.y = 2\r\n"]]}),
        ("remix-neural", [_lk("pv/remix-neural/rtx.conf"), _ins(R), UNLK, UN], {}),
        ("remix-neural", [_ins(R), _attrs_at("pv/remix-neural/rtx.conf", True), UN, _attrs_at("pv/remix-neural/rtx.conf", False), UN], {}),
        ("remix-neural", [_attrs_at("pv/remix-neural/rtx.conf", True), _ins(R), _attrs_at("pv/remix-neural/rtx.conf", False), UN], {}),
        ("remix-neural", [_ins(R, stop_at=0), UN], {}),
        ("remix-neural", [_ins(R, stop_at=1), UN], {}),
        ("remix-neural", [_ins(R), UN], {"drop": "dlssnr", "net": {
            f"https://dl/dlssnr-{lb}/a.zip": {"exc": {"cls": "URLError", "reason": "timed out"}} for lb in NR_LABELS}}),
        ("remix-neural", [_ins(R), UN], {"variant": "no-rhi"}),
        ("remix-neural", [_ins(R), UN], {"variant": "rhi-503"}),
        ("remix-neural", [_ins({"path": "remix", "dlssnr": "310.4.2"}), UN], {}),
        ("remix-neural", [_ins(R), _ins({"path": "native", "keep_game_dlss": False}), UN], {}),
        ("remix-plain", [_ins(R), UN], {}),
        ("remix-plain", [_ins(RS), UN], {}),
        ("remix-plain", [_ins(RS), _ins(RS), UN], {}),
        ("remix-plain", [_ins(RS), _ins(R), UN], {}),
        ("remix-plain", [_ins(RS), _wr(pr + ".trex/d3d9.dll", neural_rt), _ins(R), UN], {}),
        ("remix-plain", [_ins(RS), _wr(pr + ".trex/d3d9.dll", neural_rt), _lk(pr + ".trex/d3d9.dll.dlss5-autopilot-backup"),
                         _ins(R), UNLK, UN], {}),
        ("remix-plain", [_ins(RS), _wr(pr + ".trex/d3d9.dll", plain_rt), _ins(RS), UN], {}),
        ("remix-plain", [_ins(RS), _wr(pr + ".trex/d3d9.dll", plain_rt), _lk(pr + ".trex/d3d9.dll"), _ins(RS), UNLK, UN], {}),
        ("remix-plain", [_ins(RS, stop_at=0), UN], {}),
        ("remix-plain", [_ins(RS, stop_at=1), UN], {}),
        ("remix-plain", [_ins(RS, stop_at=2), UN], {}),
        ("remix-plain", [_ins(RS), _ins(RS, stop_at=1), UN], {}),
        ("remix-plain", [_ins(RS), UN], {"variant": "api-down"}),
        ("remix-plain", [_ins(RS), UN], {"drop": "remix-runtime"}),
        ("remix-plain", [_ins(RS), UN], {"net": {sources.REMIX_RUNTIME_API: {"body": json.dumps(_rel("v9", ["d3d9.dll"]))}}}),
        ("remix-plain", [_lk(pr + ".trex/d3d9.dll"), _ins(RS), UNLK, UN], {}),
        ("remix-sub", [_ins(R), UN], {}),
        ("remix-sub", [_ins(RS), UN], {}),
    ]
    O = {"path": "optiscaler"}
    ADA = ("NVIDIA GeForce RTX 4070", 89)  # a tuple: _inst_req adds lists
    E = "pv/empty/"
    own = [["own-fg/sm86/version.dll", "MZ dlssg_sm86 proxy"], ["own-fg/sm86/dlssg_sm86.ini", "[x]\n"]]
    oscen = [
        ("empty", "DX12", [_ins(O), UN], {}),
        ("empty", "DX11", [_ins(O), UN], {}),
        ("empty", "DX12", [_ins({**O, "fg": True}), UN], {}),
        ("empty", "DX11", [_ins({**O, "fg": True}), UN], {}),
        ("empty", "DX12", [_ins({**O, "upscaler": "fsr"}), UN], {}),
        ("empty", "DX11", [_ins({**O, "upscaler": "fsr"}), UN], {}),
        ("empty", "DX12", [_ins({**O, "upscaler": "xess"}), UN], {}),
        ("empty", "DX12", [_ins({**O, "upscaler": "fsr", "native_dlss": True}), UN], {}),
        ("empty", "DX12", [_ins({**O, "upscaler": "fsr"}), UN], {"write": [[E + "nvngx_dlss.dll", "GAME DLSS"]]}),
        ("empty", "DX12", [_ins({**O, "upscaler": "fsr", "keep_game_dlss": False}), UN], {"write": [[E + "nvngx_dlss.dll", "GAME DLSS"]]}),
        ("empty", "DX12", [_ins({**O, "nr": {"WorkingScale": 0.5, "Preset": 2, "Passes": 2}}), UN], {}),
        ("empty", "DX12", [_ins({**O, "opti_build": "wilsjo2"}), UN], {}),
        ("empty", "DX12", [_ins({**O, "opti_build": "wilsjo2", "fg": True}), UN], {}),
        ("empty", "DX12", [_ins({**O, "opti_build": "wilsjo2-mfg", "fg": True}), UN], {"gpu": ADA}),
        ("empty", "DX12", [_ins({**O, "opti_build": "wilsjo2-mfg"}), UN], {"write": [[E + "nvngx_dlssg.dll", "G"]], "gpu": ADA}),
        ("empty", "DX12", [_ins({**O, "opti_build": "y4my4my4m"}), UN], {}),
        ("empty", "DX12", [_ins({**O, "opti_build": "janblade"}), UN], {}),
        ("empty", "DX12", [_ins({**O, "opti_build": "jlrouzies"}), UN], {}),
        ("empty", "DX12", [_ins({**O, "opti_proxy": "winmm.dll"}), UN], {}),
        ("empty", "DX12", [_ins({**O, "dlssnr": "310.4.2"}), UN], {}),
        ("empty", "DX12", [_ins({**O, "own_fg": "sm86"}), UN], {"write": own}),
        ("empty", "DX12", [_ins({**O, "own_fg": "sm86"}), _ins(O), UN], {"write": own}),
        ("ownfg", "DX12", [_ins(O), UN], {}),
        ("ownfg", "DX12", [_ins({**O, "own_fg": "sm86"}), UN], {"write": own}),
        ("hand-opti", "DX12", [_ins(O), UN], {}),
        ("foreign-dxgi", "DX12", [_ins(O), UN], {}),
        ("unreal", "DX12", [_ins(O), UN], {}),
        ("unreal-beside", "DX12", [_ins(O), UN], {}),
        ("empty", "DX12", [_ins(O), _ins(O), UN], {}),
        ("empty", "DX12", [_ins(O), _ins(nat), UN], {}),
        ("empty", "DX12", [_ins(nat), _ins(O), UN], {}),
        ("empty", "DX12", [_ins(O), _ins({**O, "opti_build": "wilsjo2"}), UN], {}),
        ("hand-opti", "DX12", [_lk("pv/hand-opti/dxgi.dll"), _ins(O), UNLK, UN], {}),
        ("empty", "DX12", [_ins(O), _attrs("OptiScaler.ini", True), _ins(O), _attrs("OptiScaler.ini", False), UN], {}),
        ("empty", "DX12", [_ins(O), _attrs("OptiScaler.ini", True), _ins({**O, "opti_build": "wilsjo2-mfg"}),
                           _attrs("OptiScaler.ini", False), UN], {"gpu": ADA}),
        ("empty", "DX12", [_ins(O), _lk(E + "nvngx_dlssnr.dll"), _ins(O), UNLK, UN], {}),
        ("empty", "DX12", [_ins(O, stop_at=0), UN], {}),
        ("empty", "DX12", [_ins(O, stop_at=1), UN], {}),
        ("empty", "DX12", [_ins(O, stop_at=2), UN], {}),
        ("empty", "DX12", [_ins(O), _ins(O, stop_at=1), UN], {}),
        ("empty", "DX12", [_ins(O), UN], {"drop": "OptiScaler"}),
        ("empty", "DX12", [_ins(O), UN], {"variant": "api-down"}),
        ("empty", "DX12", [_ins(O), UN], {"drop": "dlssnr", "net": {
            f"https://dl/dlssnr-{lb}/a.zip": {"exc": {"cls": "URLError", "reason": "timed out"}} for lb in NR_LABELS}}),
        ("empty", "DX12", [_ins(O), UN], {"variant": "no-rhi"}),
        ("empty", "DX12", [_ins(O), UN], {"variant": "rhi-503"}),
        ("empty", "DX11", [_ins({"path": "standalone"}), UN], {"variant": "rhi-503"}),
        ("empty", "DX12", [_ins(O), UN], {"prefs_text": {"overlay_key": 121, "installs": []}}),
        ("empty", "DX12", [_ins(O), UN], {"prefs_text": {"overlay_key": "F10", "installs": []}}),
    ]
    S, U = {"path": "standalone"}, {"path": "uplift"}
    sscen = [
        ("empty", "DX11", [_ins(S), UN], {}),
        ("empty", "DX12", [_ins(S), UN], {"variant": "sa-loose"}),
        ("empty", "DX11", [_ins(S), UN], {"variant": "sa-noboundary"}),
        ("empty", "DX11", [_ins(S), UN], {"variant": "sa-nofeed"}),
        ("empty", "DX11", [_ins(S), UN], {"variant": "sa-missing"}),
        ("empty", "DX11", [_ins(S), UN], {"variant": "api-down"}),
        ("empty", "DX11", [_ins(S), UN], {"variant": "no-dlssg"}),
        ("empty", "DX11", [_ins(S), UN], {"write": [[E + "nvngx_dlssg.dll", "GAME FG"]]}),
        ("empty", "DX11", [_ins({**S, "keep_game_dlss": False}), UN], {"write": [[E + "nvngx_dlssg.dll", "GAME FG"]]}),
        ("empty", "DX11", [_ins(S), _ins(S), UN], {}),
        ("empty", "DX11", [_ins(S), _ins(nat), UN], {}),
        ("empty", "DX11", [_ins(nat), _ins(S), UN], {}),
        ("empty", "DX11", [_ins({"path": "feeder", "provider": 2}), _ins(S), UN], {}),
        ("empty", "DX11", [_ins(S, stop_at=1), UN], {}),
        ("empty", "DX11", [_ins(S, stop_at=4), UN], {}),
        ("empty", "DX11", [_ins(S), _ins(S, stop_at=2), UN], {}),
        ("empty", "DX11", [_lk(E + "nvngx.dll"), _ins(S), UNLK, UN], {"write": [[E + "nvngx.dll", "THEIR NVNGX"]]}),
        ("empty", "DX11", [_ins(S), _attrs("ReShade.ini", True), _ins(S), _attrs("ReShade.ini", False), UN], {}),
        ("empty", "DX11", [_ins(S), UN], {"prefs_text": {"overlay_key": "F10", "installs": []}}),
        ("empty", "DX11", [_ins(S), UN], {"prefs_text": {"overlay_key": 36, "installs": []}}),
        ("empty", "DX11", [_ins(S), UN], {"write": [[E + "reshade-shaders/Shaders/vort/vort_Motion.fx", "x"]]}),
        ("empty", "Vulkan", [_ins(S), UN], {}),
        ("empty", "DX11", [_ins(U), UN], {}),
        # [Uplift] StartEnabled: written when absent, the person's own kept
        ("empty", "DX11", [_ins(U), UN], {"write": [[E + "ReShade.ini", "[Uplift]\nStartEnabled=0\nEnabled=1\n"]]}),
        ("empty", "DX11", [_ins(U), UN], {"write": [[E + "ReShade.ini", "[uplift]\nStartEnabled=\n"]]}),
        ("empty", "DX11", [_ins(U), _ins(U), UN], {}),
        ("empty", "Vulkan", [_ins(U), UN], {}),
        ("empty", "DX11", [_ins(U), UN], {"variant": "up-badsum"}),
        ("empty", "DX11", [_ins(U), UN], {"variant": "up-nosums"}),
        ("empty", "DX11", [_ins(U), UN], {"variant": "up-old"}),
        ("empty", "DX11", [_ins(U), UN], {"variant": "up-none"}),
        ("empty", "DX11", [_ins(U), UN], {"variant": "api-down"}),
        ("empty", "DX11", [_ins(U), UN], {"variant": "up-none", "drop": "GITC"}),
        ("empty", "DX11", [_ins(U), UN], {"write": [[E + "nvngx_dlssnr.dll", "THEIR RUNTIME"]]}),
        ("empty", "DX11", [_ins(U), UN], {"write": [[E + "nvngx_dlssnr.dll", "THEIR RUNTIME"],
                                                    [E + "nvngx_dlssnr.dll.dlss5-autopilot-backup", "OLDER"]]}),
        ("empty", "DX11", [_lk(E + "nvngx_dlssnr.dll"), _ins(U), UNLK, UN], {"write": [[E + "nvngx_dlssnr.dll", "THEIRS"]]}),
        ("empty", "DX11", [_ins(U), _ins(U), UN], {}),
        ("empty", "DX11", [_ins(U), _ins(nat), _ins(U), UN], {}),
        ("empty", "DX11", [_ins(U), _attrs("ReShade.ini", True), _ins(U), _attrs("ReShade.ini", False), UN], {}),
        ("empty", "DX11", [_ins(U, stop_at=1), UN], {}),
        ("empty", "DX11", [_ins(U, stop_at=2), UN], {}),
        ("empty", "DX11", [_ins(U), UN], {"drop": "dlssnr", "net": {
            f"https://dl/dlssnr-{lb}/a.zip": {"exc": {"cls": "URLError", "reason": "timed out"}} for lb in NR_LABELS}}),
        ("empty", "DX11", [_ins(U), UN], {"prefs_text": {"overlay_key": 121, "installs": []}}),
    ]
    n = 1000
    for key, seq, kw in scen:
        n += 1
        api, bits = ("DX9", 64) if key == "remix-sub" else ("DX9", 32)
        yield {**_inst_req(base, n, key, None, api, bits, seq=seq, **kw), "scenario": "remix"}
    for key, api, seq, kw in oscen + sscen:
        n += 1
        yield {**_inst_req(base, n, key, None, api, 64, seq=seq, **kw), "scenario": seq[0].get("opt", {}).get("path", "")}


def _engine_requests(base: Path):
    """The parts of install() the earlier fixtures could not reach: REFramework
    on an RE Engine folder, DXVK on DirectX 9/8/11, the RTX 40 MFG unlock."""
    nat = {"path": "native", "keep_game_dlss": False}
    fd = {"path": "feeder"}
    br = {"path": "bridge"}
    ADA = ("NVIDIA GeForce RTX 4070", 89)
    scen = [
        ("re", "DX11", 64, [_ins(nat), UN], {}),
        ("re", "DX11", 64, [_ins(nat), _ins(nat), UN], {}),
        ("re", "DX12", 64, [_ins(fd), UN], {}),
        ("re-backup", "DX11", 64, [_ins(nat), UN], {}),
        ("re", "DX11", 64, [_ins(nat), UN], {"variant": "refw-none"}),
        ("re", "DX11", 64, [_ins(nat), UN], {"drop": "REFramework"}),
        ("re", "DX11", 64, [_ins(nat, stop_at=0), UN], {}),
        ("re", "DX11", 64, [_ins(nat, stop_at=1), UN], {}),
        ("re", "DX11", 64, [_lk("pv/re/dinput8.dll"), _ins(nat), UNLK, UN], {}),
        ("re", "DX12", 64, [_ins({**br, "mfg": True}), UN], {"gpu": ADA, "write": [["pv/re/nvngx_dlssg.dll", "G"]]}),
        ("empty", "DX9", 32, [_ins(nat), UN], {}),
        ("empty", "DX9", 64, [_ins(nat), UN], {}),
        ("empty", "DX9", 32, [_ins(fd), UN], {}),
        ("empty", "DX9", 32, [_ins(br), UN], {}),
        ("empty", "DX8", 32, [_ins(nat), UN], {}),
        ("empty", "DX11", 64, [_ins({**nat, "dxvk": True}), UN], {}),
        ("empty", "Vulkan", 64, [_ins({**nat, "dxvk": True}), UN], {}),
        ("empty", "DX9", 32, [_ins(nat), _ins(nat), UN], {}),
        ("empty", "DX9", 32, [_ins(nat), _ins({"path": "upstream"}), UN], {}),
        ("empty", "DX9", 32, [_ins(nat), UN], {"write": [["pv/empty/d3d9.dll", "MZ the game's own wrapper"]]}),
        ("empty", "DX9", 32, [_ins(nat), UN], {"variant": "dxvk-old"}),
        ("empty", "DX9", 32, [_ins(nat), UN], {"drop": "dxvk"}),
        ("empty", "DX9", 32, [_ins(nat, stop_at=0), UN], {}),
        ("empty", "DX9", 32, [_ins(nat, stop_at=1), UN], {}),
        ("empty", "DX9", 32, [_lk("pv/empty/d3d9.dll"), _ins(nat), UNLK, UN], {"write": [["pv/empty/d3d9.dll", "MZ w"]]}),
        ("source", "DX9", 32, [_ins(nat), UN], {}),
        ("source64", "DX9", 64, [_ins(nat), UN], {}),
        ("mfg", "DX12", 64, [_ins({**nat, "mfg": True}), UN], {"gpu": ADA}),
        ("mfg", "DX12", 64, [_ins({**nat, "mfg": True}), _ins({**nat, "mfg": True}), UN], {"gpu": ADA}),
        ("mfg", "DX12", 64, [_ins({**nat, "mfg": True}), _ins(nat), UN], {"gpu": ADA}),
        ("mfg", "Vulkan", 64, [_ins({**br, "mfg": True}), UN], {"gpu": ADA}),
        ("mfg", "DX11", 64, [_ins({**nat, "mfg": True}), UN], {"gpu": ADA}),
        ("mfg", "DX12", 64, [_ins({**nat, "mfg": True}), UN], {"gpu": ("NVIDIA GeForce RTX 5080", 120)}),
        ("mfg", "DX12", 64, [_ins({**nat, "mfg": True}), UN], {"gpu": ADA, "variant": "mfg-shape"}),
        ("mfg", "DX12", 64, [_ins({**nat, "mfg": True}), UN], {"gpu": ADA, "variant": "mfg-list"}),
        ("mfg", "DX12", 64, [_ins({**nat, "mfg": True}), UN], {"gpu": ADA, "variant": "mfg-noloader"}),
        ("mfg", "DX12", 64, [_ins({**nat, "mfg": True}), UN], {"gpu": ADA, "drop": "Ultimate"}),
        ("mfg", "DX12", 64, [_ins({**nat, "mfg": True}, stop_at=4), UN], {"gpu": ADA}),
        ("mfg-plugins", "DX12", 64, [_ins({**nat, "mfg": True}), UN], {"gpu": ADA}),
        ("mfg-off", "DX12", 64, [_ins(nat), UN], {"gpu": ADA}),
        ("mfg-off-loader-only", "DX12", 64, [_ins(nat), UN], {"gpu": ADA}),
        ("empty", "DX12", 64, [_ins({**nat, "mfg": True}), UN], {"gpu": ADA}),
    ]
    n = 3000
    for key, api, bits, seq, kw in scen:
        n += 1
        yield {**_inst_req(base, n, key, None, api, bits, seq=seq, **kw), "scenario": "engine"}


def _attrs_at(rel, ro):
    return {"do": "attrs", "attrs": [[rel, ro, False]]}


def _update_all(req):
    """The REAL LibraryControl.update_all worker over a fake window: the
    shell says yes, the queue is a list, the thread runs in place."""
    import os
    import types
    from core.ui import ctl_library as cl

    def run(r, lines, reps):
        root = Path(r["dir"]) / "py"
        old_lad = os.environ.get("LOCALAPPDATA")
        os.environ["LOCALAPPDATA"] = str(root / "lad")
        old_backend = gpupref.backend
        gpupref.backend = gpupref.Memory()
        saved = (cl.threading, cl.log)
        try:
            gs = [game_of(x) for x in r["games"]]
            prep = []
            for gi, o in r.get("prep") or []:
                try:
                    ins.install(gs[gi], opt_of(o))
                    prep.append("ok")
                except Exception as e:
                    prep.append(type(e).__name__)
            from .prefs import set_attrs
            for rel, ro, hidden in r.get("attrs") or []:
                set_attrs(root / rel, ro, hidden)
            msgs = []

            class _T:
                def __init__(self, target, daemon=None):
                    self.target = target

                def start(self):
                    self.target()
            cl.threading = types.SimpleNamespace(Thread=_T)
            cl.log = types.SimpleNamespace(write=lines.append, exception=lambda *a, **k: None)
            fake = types.SimpleNamespace(
                busy=False, update_targets=lambda: (gs, []), q=types.SimpleNamespace(put=msgs.append),
                shell=types.SimpleNamespace(ask=lambda *a, **k: True, status=lambda *a, **k: None))
            cl.LibraryControl.update_all(fake)
            out = []
            for kind, payload in msgs:
                if kind == "updated_all":
                    n, done, sk, stopped = payload
                    payload = [n, [str(g.name) for g in done], sk, stopped]
                out.append([kind, payload])
        finally:
            cl.threading, cl.log = saved
            gpupref.backend = old_backend
            if old_lad is None:
                os.environ.pop("LOCALAPPDATA", None)
            else:
                os.environ["LOCALAPPDATA"] = old_lad
        return {"prep": prep, "msgs": jv(out), "log": jv(list(lines)), "tree": _tree_blanked(root)}
    a = _writes(req, run)
    a["files"] = a.pop("tree")
    return a


def _probe_dirs(base: Path) -> tuple[str, str]:
    """The probe add-ons both sides install: both archs, and one without
    the 32-bit build."""
    both, only64 = base / "probe-addons" / "both", base / "probe-addons" / "only64"
    for d in (both, only64):
        d.mkdir(parents=True, exist_ok=True)
        (d / "dlss5-probe.addon64").write_bytes(b"MZ" + b"probe64 " * 64)
    (both / "dlss5-probe.addon32").write_bytes(b"MZ" + b"probe32 " * 64)
    (only64 / "dlss5-probe.addon32").write_bytes(b"")      # empty: not a build
    return str(both), str(only64)


def _probe_requests(base: Path):
    """The in-game probe on every route where ReShade loads: the right
    architecture, recorded, backed up over a file of the game's own, taken
    out when switched off or on a route without ReShade, kept by a
    reinstall, removed by uninstall; its runtime files removed with the
    logs; preview names it; update all carries the choice."""
    both, only64 = _probe_dirs(base)
    nat = {"path": "native", "keep_game_dlss": False}
    n = 1300
    for o in ({"path": "feeder"}, nat, {"path": "bridge"}, {"path": "renodx"}, {"path": "upstream"},
              {"path": "standalone"}, {"path": "uplift"}, {"path": "optiscaler"},
              dict(nat, probe=False), {"path": "feeder", "feed_helper": True}):
        for api, bits in (("DX11", 64), ("DX9", 32), ("Vulkan", 64)):
            n += 1
            yield _inst_req(base, n, "empty", o, api, bits, probe_dir=both)
    runtime = [["pv/empty/" + f, "{}"] for f in ("dlss5-probe.json", "dlss5-probe.json.tmp",
                                                   "dlss5-clip-request.json", "dlss5-bench.json",
                                                   "dlss5-bench-request.json")]
    for seq, extra in (
            ([_ins(nat), _ins(dict(nat, probe=False)), UN], {}),
            ([_ins(dict(nat, probe=False)), _ins(nat), UN], {}),
            ([_ins(nat), _ins(nat), UN], {}),
            ([_ins(nat), _ins({"path": "optiscaler"}), UN], {}),
            ([_ins(nat), _ins({"path": "feeder"}), UN], {}),
            ([_ins(nat), UN], {"write": [["pv/empty/dlss5-probe.addon64", "THE GAME'S OWN"]]}),
            ([_ins(nat), _ins(nat), UN], {"write": [["pv/empty/dlss5-probe.addon32", "SOMEBODY ELSE'S"]]}),
            ([_ins(nat), UN], {"write": runtime}),
            ([_ins(nat, stop_at=2), UN], {}),
    ):
        n += 1
        yield _inst_req(base, n, "empty", None, "DX11", 64, seq=seq, probe_dir=both, **extra)
    n += 1
    yield _inst_req(base, n, "empty", nat, "DX9", 32, probe_dir=only64)
    n += 1
    yield _inst_req(base, n, "empty", nat, "DX11", 64)          # a build without the probe
    # preview: written, removed when off, absent from a build without it
    folders = {f[0]: f for f in _pv_folders_cached(base)}
    caches, regs = _caches(base), _regs(base)
    rec = base / "probe-pv" / "rec"
    rec.mkdir(parents=True, exist_ok=True)
    for f in ("dlss5-probe.addon64", "dlss5-probe.addon32", "dxgi.dll", "game.exe", "dlss5-probe.json"):
        (rec / f).write_bytes(b"MZ x")
    (rec / ins.MANIFEST).write_text(json.dumps({"path": "native", "files": [
        "dlss5-probe.addon64", "dlss5-probe.addon32", "dxgi.dll"]}), encoding="utf-8")
    roots = [(folders[k][2], folders[k][3]) for k in ("empty", "second-reshade")] + [(rec / "game.exe", rec)]
    for exe, top in roots:
        for o in (nat, dict(nat, probe=False), {"path": "feeder"}, {"path": "optiscaler"}, {"path": "amd"}):
            for api, bits in (("DX11", 64), ("DX9", 32)):
                for pd in (both, only64, None):
                    yield {"op": "preview", "game": _game(top, exe, api=api, bitness=bits), "opt": o,
                           "probe_dir": pd, "prefs": str(base / "settings.json"),
                           "gpu": ["NVIDIA GeForce RTX 4060 Ti", 89], "running": [], "other_gpu": "",
                           "reg": regs[0], "elevated": False, **caches[0]}
    # update all over records with and without the probe
    keys = ["empty", "sideline"]
    gl, src = [], []
    for kk in keys:
        k, root, exe, top = folders[kk]
        g, s1 = _side_game(k, root, exe, top, "DX11", 64)
        g["name"] = kk
        gl.append(g)
        src += s1
    for i, prep in enumerate(([[0, nat], [1, dict(nat, probe=False)]], [[0, {"path": "feeder"}], [1, nat]])):
        w = _inst_world(base, 1390 + i)
        w["src"] = src + w["src"]
        yield {"op": "update_all", **w, "games": gl, "prep": prep, "attrs": [], "probe_dir": both}


def _update_route_requests(base: Path):
    """update all over the remix / optiscaler / standalone / uplift records."""
    folders = {f[0]: f for f in _pv_folders_cached(base)}
    shapes = [("empty", "DX12", 64), ("remix-plain", "DX9", 32), ("ownfg", "DX12", 64), ("hand-opti", "DX11", 64)]
    for n, prep in enumerate((
            [[0, {"path": "optiscaler", "fg": True}], [1, {"path": "remix", "remix_swap": True}],
             [2, {"path": "optiscaler"}], [3, {"path": "standalone"}]],
            [[0, {"path": "uplift"}], [1, {"path": "remix", "remix_swap": True}],
             [3, {"path": "optiscaler", "opti_build": "wilsjo2"}]])):
        gl, src = [], []
        for k, api, bits in shapes:
            kk, root, exe, top = folders[k]
            g, s1 = _side_game(kk, root, exe, top, api, bits)
            g["name"] = k
            gl.append(g)
            src += s1
        w = _inst_world(base, n + 7)
        w["src"] = src + w["src"]
        yield {"op": "update_all", **w, "games": gl, "prep": prep, "attrs": []}


def _update_requests(base: Path):
    nat = {"path": "native", "keep_game_dlss": False}
    keys = ["empty", "sideline", "anticheat", "launcher", "second-reshade"]
    folders = {f[0]: f for f in _pv_folders_cached(base)}
    for n, (prep, attrs, drop) in enumerate((
            ([[0, nat], [1, {"path": "feeder"}], [2, {"path": "upstream"}], [4, {"path": "bridge"}]], [], ""),
            ([[0, nat], [1, nat], [4, {"path": "upstream"}]], [["pv/sideline/" + ins.MANIFEST, True, False]], ""),
            ([[0, nat], [4, nat]], [], "dlssnr"),
            ([[1, {"path": "feeder"}]], [["pv/sideline/ReShade.ini", True, False]], ""))):
        gl, src = [], []
        for k in keys:
            kk, root, exe, top = folders[k]
            g, s1 = _side_game(kk, root, exe, top, "DX11", 64)
            g["name"] = k
            gl.append(g)
            src += s1
        w = _inst_world(base, n + 1, drop=drop)
        w["src"] = src + w["src"]
        if drop:
            # prep needs every component; the update run then meets the gap
            w["src"] = src + [[str(_comp(base)), "c/cache"]]
            w["net"].update({f"https://dl/dlssnr-{lb}/a.zip": {"exc": {"cls": "URLError", "reason": "timed out"}}
                             for lb in NR_LABELS})
        yield {"op": "update_all", **w, "games": gl, "prep": prep, "attrs": attrs}


# fix round: the recorded proofs (PORTING.md "Fixed in the port")
def FIXED(base):
    from . import load_fixed
    return load_fixed("installer", base)
