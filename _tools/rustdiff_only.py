r"""Run one generator of a rustdiff module against its probe, for a quick
loop while porting: python _tools/rustdiff_only.py installer _wave_b_requests

Prints the differing questions (op, then python and rust answers trimmed)
and the count. The full run is still `python _tools/rust_diff.py <module>`.
"""
from __future__ import annotations

import importlib
import json
import sys
import tempfile
from pathlib import Path

sys.path.insert(0, str(Path(__file__).resolve().parent))
sys.path.insert(0, str(Path(__file__).resolve().parent.parent))
import rustdiff  # noqa: E402


def main() -> int:
    name, gen = sys.argv[1], sys.argv[2]
    width = int(next((a.split("=", 1)[1] for a in sys.argv[3:] if a.startswith("--width=")), "600"))
    mod = importlib.import_module(f"rustdiff.{name}")
    base = Path(tempfile.mkdtemp(prefix=f"dlss5-rustdiff-only-{name}-"))
    probe = rustdiff.Probe(name)
    asked = bad = 0
    try:
        for req in getattr(mod, gen)(base):
            want = mod.py_answer(req)
            got = probe.ask(req)
            asked += 1
            if not rustdiff.same(want, got):
                bad += 1
                if bad <= 12:
                    print("--", req.get("op"), json.dumps(req)[:width])
                    print("   py:", json.dumps(want)[:width])
                    print("   rs:", json.dumps(got)[:width])
    finally:
        probe.close()
        rustdiff.wipe(base) if hasattr(rustdiff, "wipe") else None
    print(f"{name}.{gen}: {asked} questions, {bad} differ")
    return 1 if bad else 0


if __name__ == "__main__":
    sys.exit(main())
