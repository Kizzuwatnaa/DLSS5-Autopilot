r"""Every text that names a control names one the Rust window draws (#148).

1. Reads the strings in the Rust window and its controllers
   (crates/ui/src, crates/ctl/src, crates/ctl_game/src) and pulls out the
   controls they name: "tick 'X'", "press 'Y'", "under 'Z'", "use 'W'", ...
2. Runs ui-pages through every page, a game page and its settings panel,
   the help menu and the dropdown menus, and collects every control label
   drawn (drive.rs's "dump").
3. Every named control must match a drawn label (a dropdown is
   "label=value"; the part before '=' counts).

    python ticktext.py [--fixture checks/fixture_game.json] [--scale 1.0]
Exit 0 when every name is drawn somewhere.
"""
from __future__ import annotations

import os
# test and capture windows open off the screens and never take focus
# (_tools/offscreen.py, ui/src/app.rs); DLSS5_OFFSCREEN=0 shows them
os.environ.setdefault("DLSS5_OFFSCREEN", "1")

import argparse
import json
import re
import subprocess
import sys
import tempfile
from pathlib import Path

HERE = Path(__file__).resolve().parent
CRATE = HERE.parent
RUST = CRATE.parents[1]
EXE = RUST / "target" / "release" / "ui-pages.exe"
SOURCES = [RUST / "crates" / "ui" / "src", RUST / "crates" / "ctl" / "src", RUST / "crates" / "ctl_game" / "src"]
VERBS = r"(?:tick|untick|press|click|pick|choose|select|hit|under|use|turn on|turn off|open)"
NAMED = re.compile(VERBS + r"\s+'([^'\n]{2,60})'", re.I)
# words in quotes after a verb that are not controls
NOT_CONTROLS = {"auto", "keep", "none", "(none)"}
# controls in another program's window, named on purpose
EXTERNAL = {
    "enable neural uplift (dlss-nr)": "OptiScaler's own overlay (Insert key), not this window",
}


def named() -> dict[str, list[str]]:
    out: dict[str, list[str]] = {}
    for root in SOURCES:
        for f in sorted(root.rglob("*.rs")):
            if f.parent.name == "bin":
                continue
            text = f.read_text(encoding="utf8", errors="replace")
            for n, line in enumerate(text.splitlines(), 1):
                if line.lstrip().startswith("//"):
                    continue
                for m in NAMED.finditer(line):
                    name = m.group(1).strip()
                    if name.lower() in NOT_CONTROLS or "{" in name:
                        continue
                    out.setdefault(name, []).append(f"{f.relative_to(RUST)}:{n}")
    return out


def script(dump: Path) -> list:
    s: list = [{"wait": 1200}]
    for p in ("library", "dlss", "video", "remix", "vr"):
        s += [{"page": p}, {"wait": 500}]
    s += [{"click": "nav_help"}, {"wait": 300}, {"key": "Escape"}]
    for g in range(8):
        s += [{"open": g}, {"wait": 1200}, {"click": "settings", "kind": "Button"}, {"wait": 800},
              {"key": "Escape"}, {"wait": 300}]
    # the report: its questions, then the banner with its actions
    s += [{"answer": None}, {"click": "nav_help"}, {"wait": 300}, {"click": "report a bug", "kind": "MenuRow"},
          {"wait": 800}, {"click": "it never started", "kind": "Item"},
          {"type": "crashed at the menu"}, {"click": "open the report"}, {"wait": 1200},
          {"answer": False}]
    s += [{"dump": str(dump)}, {"quit": True}]
    return s


def main() -> int:
    ap = argparse.ArgumentParser()
    ap.add_argument("--fixture", type=Path, default=CRATE / "checks" / "fixture_game.json")
    ap.add_argument("--scale", type=float, default=1.0)
    a = ap.parse_args()
    tmp = Path(tempfile.mkdtemp(prefix="dlss5-ticktext-"))
    dump = tmp / "seen.json"
    sp = tmp / "script.json"
    sp.write_text(json.dumps(script(dump)), encoding="utf8")
    cmd = [str(EXE), "--script", str(sp), "--scale", str(a.scale), "--size", "1400x900", "--frozen",
           "--scratch", str(tmp / "scratch")]
    if a.fixture.is_file():
        cmd += ["--fixture", str(a.fixture)]
    subprocess.run(cmd, timeout=400, cwd=str(RUST.parent), stdout=subprocess.DEVNULL, stderr=subprocess.DEVNULL)
    seen = json.loads(dump.read_text(encoding="utf8")) if dump.is_file() else []
    labels = {l.split("=", 1)[0].strip().lower() for l in seen} | {l.strip().lower() for l in seen}
    bad = 0
    names = named()
    for name, where in sorted(names.items()):
        low = name.lower()
        ok = low in labels or any(l.startswith(low) for l in labels)
        if not ok and low in EXTERNAL:
            print(f"external '{name}': {EXTERNAL[low]}")
            continue
        if not ok:
            bad += 1
            print(f"MISSING '{name}'  ({', '.join(where[:3])})")
    print(f"{len(names)} named controls, {len(seen)} labels drawn, {bad} missing")
    return 1 if bad else 0


if __name__ == "__main__":
    sys.exit(main())
