r"""core/gpupref.py against the port.

apply() and restore() run on a dict-backed registry seeded per request -
every token shape, our own 2 from an earlier install, the person's own
choice, a value changed since, a set that raises - and a smaller set runs
on the real registry, pointed on both sides at the scratch key
HKCU\Software\dlss5-rustdiff-test, which is reset before and deleted after
every call. The machine's own UserGpuPreferences is never touched.
The vendor decision is diffed on PCI id lists and adapter names; DXGI and
the display class are asked live, read-only.
"""
from __future__ import annotations

import itertools

from core import gpupref

SCRATCH = r"Software\dlss5-rustdiff-test"

EXE = r"C:\Games\X\x.exe"
EXE2 = r"C:\Games\Y\Binaries\Win64\y-Win64-Shipping.exe"
HOST = r"C:\Users\u\AppData\Local\dlss5-feeder\dlss5-feed-host64.exe"
UNI = "C:\\Spiele\\\u00c7\u00f6\u65e5\\g.exe"

VALUES = [
    None, "", ";", ";;;", "GpuPreference=2;", "GpuPreference=1;", "GpuPreference=0;",
    "SwapEffectUpgradeEnable=1;", "SwapEffectUpgradeEnable=1;GpuPreference=2;",
    "GpuPreference=2;SwapEffectUpgradeEnable=1;", "AutoHDREnable=1;SwapEffectUpgradeEnable=0;",
    " gpupreference = 2 ; ", "GPUPREFERENCE=2", "GpuPreference=1;GpuPreference=2;",
    "GpuPreference=2;GpuPreference=1;", "GpuPreference;", "GpuPreference=;", "=2;", "a=b=c;",
    "VRROptimizeEnable=0;GpuPreference=2;AutoHDREnable=2097;", "\x1cGpuPreference=2\x1c;",
    "\u00a0GpuPreference=2\u00a0;", "GpuPreference=2 ;x", "garbage", "GpuPreference=\u0662;",
    "Gpu\u0130reference=2;", "x" * 3000 + ";GpuPreference=2;",
]
ODD = [0, 5, 1.5, 2.0, True, False, [], ["a", 1], {}, {"a": [None, True]}, "it's \"q\"\n"]


def _memory(init, fail=()):
    class Failing(gpupref.Memory):
        def set(self, name, value):
            if name in fail:
                raise OSError(5, "denied")
            super().set(name, value)
    m = Failing()
    m.values.update(init or {})
    return m


def _run(op, req):
    if op == "apply":
        return list(gpupref.apply(req["exes"], req.get("before", ())))
    if op == "restore":
        return gpupref.restore(req["records"])
    if op == "chosen":
        return gpupref.chosen(req["exe"])
    raise LookupError(op)


def _reset(key, init):
    import winreg
    try:
        winreg.DeleteKey(winreg.HKEY_CURRENT_USER, key)
    except OSError:
        pass
    if not isinstance(init, dict):
        return
    with winreg.CreateKeyEx(winreg.HKEY_CURRENT_USER, key, 0, winreg.KEY_ALL_ACCESS) as k:
        for name, v in init.items():
            if isinstance(v, int):
                winreg.SetValueEx(k, name, 0, winreg.REG_DWORD, v)
            else:
                winreg.SetValueEx(k, name, 0, winreg.REG_SZ, v if isinstance(v, str) else "")


def _read_and_drop(key):
    import winreg
    out = []
    try:
        with winreg.OpenKey(winreg.HKEY_CURRENT_USER, key) as k:
            i = 0
            while True:
                try:
                    name, data, _kind = winreg.EnumValue(k, i)
                except OSError:
                    break
                out.append([name, data if isinstance(data, (str, int)) else None])
                i += 1
    except OSError:
        pass
    for k in dict.fromkeys((key, SCRATCH)):
        try:
            winreg.DeleteKey(winreg.HKEY_CURRENT_USER, k)
        except OSError:
            pass
    return out


def py_answer(req: dict):
    op = req["op"]
    try:
        if op in ("apply", "restore", "chosen"):
            old_backend, old_key = gpupref.backend, gpupref.KEY
            key = req.get("key")
            try:
                if key is not None:
                    assert key.startswith(SCRATCH)
                    _reset(key, req.get("init"))
                    gpupref.KEY = key
                    gpupref.backend = gpupref._WinReg()
                    try:
                        r = _run(op, req)
                    finally:
                        values = _read_and_drop(key)
                else:
                    gpupref.backend = _memory(req.get("init"), req.get("fail") or ())
                    r = _run(op, req)
                    values = [list(kv) for kv in gpupref.backend.values.items()]
            finally:
                gpupref.backend, gpupref.KEY = old_backend, old_key
            return {"ok": {"result": r, "values": values}}
        if op == "chosen_real":
            # the machine's own key, read only
            return {"ok": gpupref._WinReg().get(req["exe"]) and gpupref.chosen(req["exe"])}
        if op == "tokens":
            return {"ok": gpupref._tokens(req["value"])}
        if op == "same":
            return {"ok": gpupref._same(req["a"], req["b"])}
        if op == "other_gpu_from":
            old = gpupref._dxgi_vendors
            gpupref._dxgi_vendors = lambda: list(req["vendors"])
            gpupref.other_gpu.cache_clear()
            try:
                return {"ok": gpupref.other_gpu()}
            finally:
                gpupref._dxgi_vendors = old
                gpupref.other_gpu.cache_clear()
        if op == "registry_vendors_from":
            from core import gpu
            old = gpu._adapters
            gpu._adapters = lambda: list(req["names"])
            try:
                return {"ok": gpupref._registry_vendors()}
            finally:
                gpu._adapters = old
        if op == "dxgi_vendors":
            return {"ok": gpupref._dxgi_vendors()}
        if op == "registry_vendors":
            return {"ok": gpupref._registry_vendors()}
        if op == "other_gpu":
            gpupref.other_gpu.cache_clear()
            return {"ok": gpupref.other_gpu()}
        if op == "hybrid":
            gpupref.other_gpu.cache_clear()
            return {"ok": gpupref.hybrid()}
    except Exception as e:
        return {"err": type(e).__name__}
    return {"err": f"unknown op {op}"}


def _rec(exe, was, wrote):
    return {"exe": exe, "was": was, "wrote": wrote}


def requests(base, games):
    for op in ("dxgi_vendors", "registry_vendors", "other_gpu", "hybrid"):
        yield {"op": op}
    for v in VALUES + ODD:
        yield {"op": "tokens", "value": v}
    for name in _real_names()[:200] + [EXE]:
        yield {"op": "chosen_real", "exe": name}
        yield {"op": "chosen_real", "exe": name.upper()}
    pairs = [(EXE, EXE), (EXE, EXE.lower()), (EXE, EXE.replace("\\", "/")), (EXE, EXE2), ("", ""),
             (UNI, UNI.upper()), ("\u0130.exe", "i\u0307.exe"), ("A", None), (None, "None"), (5, "5"),
             (True, "true"), ([1], "[1]"), ("\u00df", "SS")]
    for a, b in pairs:
        yield {"op": "same", "a": a, "b": b}
        yield {"op": "same", "a": b, "b": a}
    ids = [0x10DE, 0x8086, 0x1002, 0x1022, 0x1414, 0x5143, 0]
    for n in range(0, 4):
        for combo in itertools.product(ids, repeat=n):
            yield {"op": "other_gpu_from", "vendors": list(combo)}
    from . import gpu as gpu_diff
    for name in gpu_diff.NAMES:
        yield {"op": "registry_vendors_from", "names": [name]}
    for combo in itertools.product(gpu_diff.PAIR_POOL, repeat=2):
        yield {"op": "registry_vendors_from", "names": list(combo)}

    # chosen / apply / restore on the dict registry
    exes_all = [EXE, EXE2, HOST, UNI]
    for v in VALUES:
        init = {} if v is None else {EXE: v}
        yield {"op": "chosen", "init": init, "exe": EXE}
        yield {"op": "chosen", "init": init, "exe": EXE.lower()}
        yield {"op": "apply", "init": init, "exes": [EXE]}
        yield {"op": "apply", "init": init, "exes": [EXE], "before": [_rec(EXE.lower(), None, "GpuPreference=2;")]}
        yield {"op": "apply", "init": init, "exes": [EXE], "before": [_rec(EXE.replace("\\", "/"), v, "x")]}
        yield {"op": "apply", "init": init, "exes": [EXE], "before": 5}
        yield {"op": "apply", "init": init, "exes": [EXE], "before": "abc"}
        yield {"op": "apply", "init": init, "exes": [EXE], "before": {"exe": EXE}}
        yield {"op": "apply", "init": init, "exes": [EXE, EXE], "fail": [EXE]}
        for now in VALUES:
            init2 = {} if now is None else {EXE: now}
            for was in (None, "", "SwapEffectUpgradeEnable=1;", 5):
                wrote = (gpupref._join(gpupref._tokens(was if isinstance(was, str) else None)
                                       + [("GpuPreference", "2")]))
                yield {"op": "restore", "init": init2, "records": [_rec(EXE, was, wrote)]}
            yield {"op": "restore", "init": init2, "records": [_rec(EXE, v, now)]}
    for k in range(len(exes_all) + 1):
        for combo in itertools.permutations(exes_all, k):
            init = {EXE2: "GpuPreference=1;", HOST: "SwapEffectUpgradeEnable=1;", UNI: "GpuPreference=2;"}
            yield {"op": "apply", "init": init, "exes": list(combo)}
            yield {"op": "apply", "init": init, "exes": list(combo),
                   "before": [_rec(UNI, None, "GpuPreference=2;"), "junk", None, _rec(None, 1, 2)]}
    for exes in (None, 5, True, 0, "", "ab", {EXE: 1}, [None, 5, 1.5, True, ["a"], {"k": "v"}], [EXE, EXE.lower()]):
        yield {"op": "apply", "init": {"a": "GpuPreference=2;"}, "exes": exes}
    hostile_records = [
        None, [], 0, 5, True, "", "abc", {"exe": EXE}, [None, 1, "x", [], {}],
        [{"exe": ""}, {"exe": None}, {"exe": 0}, {"exe": []}, {"was": "x"}],
        [{"exe": EXE}], [{"exe": EXE, "wrote": "GpuPreference=2;"}],
        [{"exe": EXE, "wrote": "GpuPreference=2;", "was": None}],
        [{"exe": EXE, "wrote": "GpuPreference=2;", "was": ["x"]}],
        [{"exe": EXE, "wrote": 5, "was": "a=1;"}],
        [{"exe": 5, "wrote": "GpuPreference=2;", "was": "a=1;"}],
        [{"exe": True, "wrote": "GpuPreference=2;", "was": ""}],
        [{"exe": [1], "wrote": "GpuPreference=2;"}],
        [_rec(EXE, None, "GpuPreference=2;"), _rec(EXE, None, "GpuPreference=2;")],
        [_rec(EXE, "a=1;", "a=1;GpuPreference=2;"), _rec(EXE2, None, "GpuPreference=2;")],
    ]
    inits = [{EXE: "GpuPreference=2;", "5": "GpuPreference=2;", "True": "GpuPreference=2;", "[1]": "GpuPreference=2;",
              EXE2: "GpuPreference=2;"},
             {EXE: "a=1;GpuPreference=2;", EXE2: "GpuPreference=2;b=2;"}, {}]
    for recs in hostile_records:
        for init in inits:
            yield {"op": "restore", "init": init, "records": recs}
    # an earlier install's records round-tripped: apply, then restore
    for v in VALUES[:12]:
        init = {} if v is None else {EXE: v}
        recs, _ = _apply_mem(init, [EXE, HOST])
        after = dict(init)
        for r in recs:
            after[r["exe"]] = r["wrote"]
        yield {"op": "restore", "init": after, "records": recs}
        yield {"op": "apply", "init": after, "exes": [EXE, HOST], "before": recs}
        changed = dict(after)
        changed[EXE] = "AutoHDREnable=1;" + after.get(EXE, "")
        yield {"op": "restore", "init": changed, "records": recs}

    # the same on the real registry, under the scratch key only
    key = SCRATCH
    sub = SCRATCH + r"\UserGpuPreferences"
    for k in (key, sub):
        for v in ("", "GpuPreference=2;", "GpuPreference=1;", "SwapEffectUpgradeEnable=1;", 7):
            yield {"op": "chosen", "key": k, "init": {EXE: v}, "exe": EXE}
            yield {"op": "chosen", "key": k, "init": {EXE: v}, "exe": EXE.lower()}
            yield {"op": "apply", "key": k, "init": {EXE: v}, "exes": [EXE, EXE2]}
            yield {"op": "apply", "key": k, "init": {EXE: v}, "exes": [EXE],
                   "before": [_rec(EXE, None, "GpuPreference=2;")]}
            for was in (None, "", "SwapEffectUpgradeEnable=1;"):
                yield {"op": "restore", "key": k, "init": {EXE: "GpuPreference=2;", UNI: "a=1;GpuPreference=2;"},
                       "records": [_rec(EXE, was, v), _rec(UNI, was, "a=1;GpuPreference=2;")]}
        yield {"op": "chosen", "key": k, "init": None, "exe": EXE}
        yield {"op": "apply", "key": k, "init": None, "exes": [EXE, UNI]}
        yield {"op": "restore", "key": k, "init": None, "records": [_rec(EXE, None, "GpuPreference=2;")]}
        yield {"op": "restore", "key": k, "init": {}, "records": [_rec(EXE, None, "GpuPreference=2;")]}


def _real_names():
    """Value names in the machine's own UserGpuPreferences, read only."""
    import winreg
    out = []
    try:
        with winreg.OpenKey(winreg.HKEY_CURRENT_USER, gpupref.KEY) as k:
            i = 0
            while True:
                try:
                    out.append(winreg.EnumValue(k, i)[0])
                except OSError:
                    break
                i += 1
    except OSError:
        pass
    return out


def _apply_mem(init, exes):
    old = gpupref.backend
    gpupref.backend = _memory(init)
    try:
        return gpupref.apply(exes)
    finally:
        gpupref.backend = old


# --- fix round (PORTING.md "Fixed in the port") ---------------------------
def _chosen_last(exe):
    v = None
    for k, val in gpupref._tokens(gpupref.backend.get(str(exe))):
        if k.lower() == gpupref.TOKEN.lower():
            v = val
    return v


def py_fixed(req):
    """gpupref-last: chosen() reads the last token, as restore() does."""
    if req.get("op") not in ("apply", "restore", "chosen", "chosen_real"):
        return None
    old = gpupref.chosen
    gpupref.chosen = _chosen_last
    try:
        return {"id": "gpupref-last", "ans": py_answer(req)}
    finally:
        gpupref.chosen = old


FIXED = [
    {"id": "gpupref-last", "req": {"op": "chosen", "exe": EXE, "init": {EXE: "GpuPreference=2;GpuPreference=1;"}},
     "py": {"ok": {"result": "2", "values": [[EXE, "GpuPreference=2;GpuPreference=1;"]]}},
     "rs": {"ok": {"result": "1", "values": [[EXE, "GpuPreference=2;GpuPreference=1;"]]}}},
    # a reinstall over the person's later 1: core/ re-recorded it as ours
    {"id": "gpupref-last", "req": {"op": "apply", "exes": [EXE], "init": {EXE: "GpuPreference=2;GpuPreference=1;"},
                                  "before": [{"exe": EXE, "was": None, "wrote": "GpuPreference=2;"}]},
     "py": {"ok": {"result": [[{"exe": EXE, "was": None, "wrote": "GpuPreference=2;"}], []],
                   "values": [[EXE, "GpuPreference=2;GpuPreference=1;"]]}},
     "rs": {"ok": {"result": [[], [EXE]], "values": [[EXE, "GpuPreference=2;GpuPreference=1;"]]}}},
]
