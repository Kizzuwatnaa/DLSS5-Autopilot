r"""Put the same questions to core/ and to the Rust port, and compare.

A module of the port is done when every answer is equal, on hand-built
fixtures that walk its branches and on every game folder on this machine.

    python _tools/rust_diff.py               every module that has a probe
    python _tools/rust_diff.py pe prefs      just these
    python _tools/rust_diff.py --fixtures    no game folders
    python _tools/rust_diff.py --keep        leave the fixture folders behind

Each module's questions live in _tools/rustdiff/<module>.py. Exit code 0
when nothing differs, 1 when something does, 2 when a probe is missing.

Deliberate fixes (PORTING.md "Fixed in the port") are declared by the
module, never inferred:

    FIXED = [{"id": finding, "req": {...}, "py": answer, "rs": answer}, ...]
        proof fixtures: core/'s answer (the bug) and the port's answer (the
        fix) are both asserted literally, and must not be equal;
    py_fixed(req) -> {"id": finding, "ans": answer} | None
        the Python twin of the fix, applied in the diff only (core/ stays
        as it is). Where the twin's answer differs from core/'s, the port
        must give the twin's: that is "fixed-as-expected". The port still
        giving core/'s answer is a regressed fix; anything else a differ.

Everywhere else the port must equal core/, so a fix cannot spread.
"""
from __future__ import annotations

import importlib
import json
import os
import shutil
import sys
import tempfile
import time
from pathlib import Path

os.environ["DLSS5_LANG"] = "en"  # the suites and baselines read English labels

sys.path.insert(0, str(Path(__file__).resolve().parent))
import rustdiff  # noqa: E402

SHOW = 25


def wipe(folder: Path) -> None:
    """rmtree that also takes read-only and hidden fixtures with it."""
    import stat

    def again(func, path, _exc):
        try:
            os.chmod(path, stat.S_IWRITE)
            func(path)
        except OSError:
            pass
    if sys.version_info >= (3, 12):
        shutil.rmtree(folder, onexc=again)
    else:
        shutil.rmtree(folder, onerror=again)


def modules() -> list[str]:
    here = Path(rustdiff.__file__).parent
    return sorted(p.stem for p in here.glob("*.py") if p.stem != "__init__")


def _key(req: dict) -> str:
    # as the probe sees it: a tuple is a list (a recorded proof read back
    # from JSON must find the question it was recorded from)
    return json.dumps(req, sort_keys=True, default=repr)


def check(name: str, games: list[Path], keep: bool) -> tuple[int, list, dict]:
    mod = importlib.import_module(f"rustdiff.{name}")
    if not rustdiff.probe_exe(name).is_file():
        print(f"{name}: no probe at {rustdiff.probe_exe(name)}")
        return 0, [("missing probe", name, None, None)], {}
    base = Path(tempfile.mkdtemp(prefix=f"dlss5-rustdiff-{name}-"))
    probe = rustdiff.Probe(name)
    asked, bad, seen, fixed = 0, [], set(), {}
    t_py = t_rs = 0.0
    twin = getattr(mod, "py_fixed", None)

    def every():
        yield from mod.requests(base, games)
        for pr in proof_list():
            yield pr["req"]

    cache = []

    def proof_list():
        # FIXED may be a list or a function of the scratch folder
        if not cache:
            f = getattr(mod, "FIXED", ())
            cache.append(list(f(base) if callable(f) else f))
        return cache[0]

    try:
        proofs = None
        # --first=N: the first N questions only, a quick look before the full run
        first = next((int(a.split("=", 1)[1]) for a in sys.argv[1:] if a.startswith("--first=")), 0)
        for req in every():
            if first and asked >= first:
                break
            if proofs is None:
                proofs = {}
                for pr in proof_list():
                    proofs.setdefault(_key(pr["req"]), []).append(pr)
            key = _key(req)
            if key in seen:
                continue
            seen.add(key)
            t0 = time.perf_counter()
            want = mod.py_answer(req)
            t1 = time.perf_counter()
            got = probe.ask(req)
            t2 = time.perf_counter()
            t_py += t1 - t0
            t_rs += t2 - t1
            asked += 1
            if key in proofs:
                for pr in proofs[key]:
                    ok = (rustdiff.same(want, pr["py"]) and rustdiff.same(got, pr["rs"])
                          and not rustdiff.same(pr["py"], pr["rs"]))
                    if ok:
                        fixed[pr["id"]] = fixed.get(pr["id"], 0) + 1
                    else:
                        bad.append((req.get("op"), dict(req, _proof=pr["id"]),
                                    {"python": want, "expected": pr["py"]},
                                    {"rust": got, "expected": pr["rs"]}))
                continue
            fx = twin(req) if twin else None
            if fx is not None and not rustdiff.same(fx["ans"], want):
                if rustdiff.same(got, fx["ans"]):
                    fixed[fx["id"]] = fixed.get(fx["id"], 0) + 1
                else:
                    tag = "_regressed" if rustdiff.same(got, want) else "_fix"
                    bad.append((req.get("op"), dict(req, **{tag: fx["id"]}),
                                {"python": want, "fixed": fx["ans"]}, got))
            elif not rustdiff.same(want, got):
                bad.append((req.get("op"), req, want, got))
    finally:
        probe.close()
        if keep:
            print(f"  fixtures kept at {base}")
        else:
            wipe(base)
    dump = next((a.split("=", 1)[1] for a in sys.argv[1:] if a.startswith("--dump=")), None)
    if dump and bad:
        # every differing question with both answers, the scratch folder as
        # {base}: what a module's recorded proofs (rustdiff.load_fixed) are
        # made from, once each one is read and labelled by hand
        import json
        rows = [{"id": "?", "req": req, "py": want, "rs": got} for _op, req, want, got in bad]
        Path(dump).write_text(json.dumps(rustdiff.unbase(rows, base), indent=1), encoding="utf-8")
        print(f"  {len(rows)} differing questions written to {dump}")
    nfix = sum(fixed.values())
    extra = f", {nfix} fixed-as-expected" if nfix else ""
    print(f"{name}: {asked} questions, {len(bad)} differ{extra} "
          f"(python {t_py:.2f}s, rust {t_rs:.2f}s)")
    for fid in sorted(fixed):
        print(f"    fixed {fid}: {fixed[fid]}")
    return asked, bad, fixed


def main() -> int:
    args = [a for a in sys.argv[1:] if not a.startswith("--")]
    flags = {a for a in sys.argv[1:] if a.startswith("--")}
    names = args or [m for m in modules() if rustdiff.probe_exe(m).is_file()]
    logs = rustdiff.log_dir()       # both sides log there, never the real file
    games =[] if "--fixtures" in flags else rustdiff.game_dirs()
    if games:
        print(f"{len(games)} game folders on this machine")
    total, bad_all, fixed_all = 0, [], {}
    for name in names:
        asked, bad, fixed = check(name, games, "--keep" in flags)
        total += asked
        bad_all += [(name,) + b for b in bad]
        for fid, n in fixed.items():
            fixed_all[f"{name}:{fid}"] = n
    for name, op, req, want, got in bad_all[:SHOW]:
        print(f"\n  [{name}] {req}\n    python: {want}\n    rust  : {got}")
    if len(bad_all) > SHOW:
        print(f"\n  ... and {len(bad_all) - SHOW} more")
    print(f"\n{total} questions, {len(bad_all)} differ, "
          f"{sum(fixed_all.values())} fixed-as-expected ({len(fixed_all)} findings)")
    if "--keep" in flags:
        print(f"  logs kept at {logs}")
    else:
        wipe(logs)
    if any(b[1] == "missing probe" for b in bad_all):
        return 2
    return 1 if bad_all else 0


if __name__ == "__main__":
    os.environ.setdefault("PYTHONIOENCODING", "utf-8")
    # the variable is read at start-up, too late for this process's own
    # stdout: a differ holding U+FFFD crashed the printout on cp1254
    sys.stdout.reconfigure(encoding="utf-8", errors="replace")
    raise SystemExit(main())
