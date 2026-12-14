"""The Rust exe's install -> check -> remove in game folders named in other
scripts. Every step must exit 0 and the folder must end as it started."""
import shutil
import subprocess
import sys
import tempfile
from pathlib import Path

EXE = Path(r"C:/Users/Mustafa/Desktop/dlss 5/src/rust/target/release/dlss5-autopilot.exe")
GAME = Path(r"C:/Users/Mustafa/Downloads/dlss5-feed-host64.exe")
NAMES = ["Oyunlar\u0131m \u015e\u00f6\u011f\u00fc\u00e7 (2)", "\u0418\u0433\u0440\u044b \u041c\u043e\u0438",
         "\u6e38\u620f \u6d4b\u8bd5", "\u30b2\u30fc\u30e0 \u30c6\u30b9\u30c8", "Jeux \u00e9t\u00e9 na\u00efve"]
routes = sys.argv[1:] or ["auto"]
root = Path(tempfile.gettempdir()) / "dlss5-intl"
shutil.rmtree(root, ignore_errors=True)
bad = 0
for name in NAMES:
    for route in routes:
        d = root / name / "Bin \u00f6"
        d.mkdir(parents=True, exist_ok=True)
        shutil.copyfile(GAME, d / "Game.exe")
        before = sorted(p.name for p in d.iterdir())
        res = []
        for args in ([] if route == "auto" else ["--route", route]), ["--check"], ["--remove"]:
            r = subprocess.run([str(EXE), str(d), *args], capture_output=True, timeout=600,
                               stdin=subprocess.DEVNULL)
            out = (r.stdout + r.stderr).decode("utf-8", "replace")
            res.append((args[:2] or ["install"], r.returncode, out))
        after = sorted(p.name for p in d.iterdir())
        ok = all(c == 0 for _, c, _ in res) and after == before
        bad += not ok
        print(("ok  " if ok else "BAD ") + f"{name} [{route}] " + " ".join(f"{a[0]}={c}" for a, c, _ in res)
              + ("" if after == before else f" left: {sorted(set(after) - set(before))}"))
        if not ok:
            for a, c, out in res:
                if c:
                    print("   ", a, "->", out.strip().splitlines()[-4:])
        shutil.rmtree(root / name, ignore_errors=True)
print("BAD" if bad else "ALL OK", bad)
