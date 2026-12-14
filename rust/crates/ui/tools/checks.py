r"""The real-event checks of the egui window (rust/crates/ui/checks/*.json).

Each check is a script for ui-pages (drive.rs): real input through egui's
own event path, then assertions over what was drawn. Every check runs twice
per scale:

  normal    every assertion must hold, and the script must reach its end
  --invert  every assertion is turned around and must then FAIL

The second run is the "make it fail once" rule done every time: a check
whose assertion still holds when it is turned around cannot fail, and
proves nothing.

    python checks.py                       all checks at 100% and 350%
    python checks.py --only shell_rail --scale 1.0
    python checks.py --fixture F.json      the fake library to run over

Everything ui-pages writes goes to a temp folder; it never opens the browser.
Exit 0 when every check passed both ways.
"""
from __future__ import annotations

import argparse
import json
import os
# test and capture windows open off the screens and never take focus
# (_tools/offscreen.py, ui/src/app.rs); DLSS5_OFFSCREEN=0 shows them
os.environ.setdefault("DLSS5_OFFSCREEN", "1")
import subprocess
import sys
import tempfile
from pathlib import Path

HERE = Path(__file__).resolve().parent
CRATE = HERE.parent
# DLSS5_UI_RELEASE: another target folder's ui-pages (a second build)
EXE = Path(os.environ.get("DLSS5_UI_RELEASE") or CRATE.parents[1] / "target" / "release") / "ui-pages.exe"
SIZES = {1.0: "1400x900", 1.5: "1880x990", 2.0: "1880x990", 3.5: "1880x990"}


def plant_art(spec: dict, fixture: Path | None, scratch: Path) -> None:
    """A check's "art": {"game name": "fixtures/picture.png"} - planted as the
    game's downloaded hero (got-hero) in the run's scratch art folder, where
    the window's own art lookup finds it."""
    import hashlib
    import shutil
    import tempfile
    art = spec.get("art") if isinstance(spec, dict) else None
    if not art:
        return
    fx = fixture or (CRATE / "checks" / spec.get("fixture", "fixture_library.json"))
    games = json.loads(fx.read_text(encoding="utf8")).get("games") or []
    tmp = tempfile.gettempdir().rstrip("\\/")
    for g in games:
        src = art.get(g.get("name"))
        if not src:
            continue
        folder = str(g["folder"]).replace("%TEMP%", tmp)
        key = hashlib.sha1(os.path.normcase(folder).rstrip("\\").encode()).hexdigest()[:20]
        d = scratch / "dlss5-autopilot" / "art" / key
        d.mkdir(parents=True, exist_ok=True)
        shutil.copyfile(CRATE / "checks" / src, d / f"got-hero{Path(src).suffix}")


def run(script: Path, scale: float, invert: bool, fixture: Path | None, tmp: Path) -> dict:
    rep = tmp / f"{script.stem}-{scale}-{'inv' if invert else 'ok'}.json"
    scratch = tmp / f"scratch-{script.stem}-{scale}-{int(invert)}"
    cmd = [str(EXE), "--script", str(script), "--report", str(rep), "--scale", str(scale),
           "--size", SIZES.get(scale, "1880x990"), "--pos", "0,0", "--frozen",
           "--scratch", str(scratch)]
    if fixture:
        cmd += ["--fixture", str(fixture)]
    if invert:
        cmd.append("--invert")
    spec = json.loads(script.read_text(encoding="utf8"))
    if isinstance(spec, dict) and spec.get("page"):
        cmd += ["--page", spec["page"]]
    plant_art(spec, fixture, scratch)
    # off the screens, never taking focus; a script's "env" adds its own
    # (DLSS5_CAPTURE_ROOT, DLSS5_DECK)
    env = dict(os.environ)
    env.setdefault("DLSS5_OFFSCREEN", "1")
    if isinstance(spec, dict):
        env.update({str(k): str(v) for k, v in (spec.get("env") or {}).items()})
    # fixtures name some folders relative to src
    proc = subprocess.Popen(cmd, stdout=subprocess.DEVNULL, stderr=subprocess.PIPE, cwd=str(CRATE.parents[2]),
                            env=env)
    try:
        _, err = proc.communicate(timeout=180)
    except subprocess.TimeoutExpired:
        proc.kill()          # the one process this check started
        return {"passed": [], "failed": ["timed out"], "done": False}
    try:
        return json.loads(rep.read_text(encoding="utf8"))
    except (OSError, ValueError):
        return {"passed": [], "failed": [f"no report ({err.decode(errors='replace')[-300:]})"], "done": False}


def expects(script: Path) -> int:
    spec = json.loads(script.read_text(encoding="utf8"))
    steps = spec["steps"] if isinstance(spec, dict) else spec
    return sum(1 for s in steps if "expect" in s)


def main() -> int:
    ap = argparse.ArgumentParser()
    ap.add_argument("--only", action="append")
    ap.add_argument("--scale", type=float, action="append")
    ap.add_argument("--fixture", type=Path)
    a = ap.parse_args()
    scales = a.scale or [1.0, 3.5]
    scripts = sorted(p for p in (CRATE / "checks").glob("*.json") if not p.stem.startswith("fixture"))
    if a.only:
        scripts = [s for s in scripts if s.stem in a.only]
    # the fake game folders the fixtures name (%TEMP%\dlss5-pages-games):
    # Game.installed() reads their marker files from disk
    try:
        sys.path.insert(0, str(CRATE.parents[2]))
        sys.path.insert(0, str(HERE))
        import tk_pages
        tk_pages.make_games()
    except Exception as e:  # a check without games still runs
        print(f"(fake game folders not made: {e})")
    tmp = Path(tempfile.mkdtemp(prefix="dlss5-ui-checks-"))
    bad = 0
    total = 0
    for s in scripts:
        spec = json.loads(s.read_text(encoding="utf8"))
        for scale in (spec.get("scales") if isinstance(spec, dict) and spec.get("scales") else scales):
            n = expects(s)
            fx = a.fixture or (CRATE / "checks" / spec["fixture"] if isinstance(spec, dict) and spec.get("fixture") else None)
            ok = run(s, scale, False, fx, tmp)
            inv = run(s, scale, True, fx, tmp)
            total += n
            good = not ok["failed"] and ok["done"] and len(ok["passed"]) == n
            # turned around, every assertion must fail (the script may stop early
            # when a click finds nothing, which also counts as failing)
            inv_ok = not inv["passed"]
            mark = "ok " if good and inv_ok else "BAD"
            if not (good and inv_ok):
                bad += 1
            print(f"{mark} {s.stem} @{int(scale * 100)}%  {len(ok['passed'])}/{n} held; "
                  f"inverted: {len(inv['failed'])} failed, {len(inv['passed'])} held")
            for f in ok["failed"]:
                print(f"      {f}")
            for p in inv["passed"]:
                print(f"      held when inverted: {p}")
    print(f"{len(scripts)} checks, {total} assertions per scale run, {bad} bad; reports in {tmp}")
    return 1 if bad else 0


if __name__ == "__main__":
    sys.exit(main())
