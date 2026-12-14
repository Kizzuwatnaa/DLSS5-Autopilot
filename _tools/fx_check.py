r"""Compile the ReShade effects this project writes itself with fxc.

    python _tools\fx_check.py                 every shaders\*.fx
    python _tools\fx_check.py path\to\X.fx    that one

ReShade FX is HLSL plus its own declarations (annotated uniforms, texture /
sampler / technique blocks). This strips those down to plain HLSL and hands
the entry points every technique names to fxc, so a type error or a bad
intrinsic shows up here and not as a red line in somebody's overlay. It
does not run ReShade's own parser: the declarations it strips are exactly
the part it cannot vouch for (_research/retro/check_compile.py did the same
for the retro shader).

Exit 0 when every entry point compiles on every profile, 1 when one does
not, 2 when fxc is not on this PC (Windows SDK).
"""
from __future__ import annotations

import glob
import re
import subprocess
import sys
import tempfile
from pathlib import Path

SRC = Path(__file__).resolve().parent.parent
SHADERS = SRC / "shaders"
# vs_3_0 has no SV_VertexID; D3D9 games get ReShade's own translation of
# the vertex shader, so only the pixel shaders are tried on ps_3_0.
PROFILES = (("vs", "vs_5_0"), ("vs", "vs_4_0"), ("ps", "ps_5_0"), ("ps", "ps_4_0"), ("ps", "ps_3_0"))


def plain_hlsl(src: str) -> str:
    src = re.sub(r"//[^\n]*", "", src)          # comments name techniques too
    src = re.sub(r"^technique\s+\w+\s*(<.*?>)?\s*\{.*?\n\}", "", src, flags=re.S | re.M)
    src = re.sub(r"^texture\s+\w+\s*:\s*\w+\s*;\s*$", "", src, flags=re.M)
    src = re.sub(r"^texture\s+\w+\s*\{.*?\};", "", src, flags=re.S | re.M)
    src = re.sub(r"^sampler\s+(\w+)\s*\{.*?\};", r"sampler2D \1;", src, flags=re.S | re.M)
    # uniform <type> <name> < annotations > = value;
    src = re.sub(r"^(uniform\s+\w+\s+\w+)\s*<.*?>\s*=", r"\1 =", src, flags=re.S | re.M)
    return "#define BUFFER_WIDTH 1920\n#define BUFFER_HEIGHT 1080\n" + src


def entries(src: str) -> list[tuple[str, str]]:
    """(stage, entry) for every VertexShader/PixelShader a technique names."""
    got = re.findall(r"\b(VertexShader|PixelShader)\s*=\s*(\w+)\s*;", src)
    return list(dict.fromkeys(("vs" if k == "VertexShader" else "ps", e) for k, e in got))


def fxc() -> str | None:
    found = sorted(glob.glob(r"C:\Program Files (x86)\Windows Kits\10\bin\*\x64\fxc.exe"))
    return found[-1] if found else None


def check(fx: Path, exe: str) -> int:
    text = fx.read_text(encoding="ascii")
    hlsl = plain_hlsl(text)
    for left in ("ui_type", "technique", "RenderTarget"):
        if left in hlsl:
            print(f"FAIL  {fx.name}: the strip left '{left}' behind - the patterns no longer match the file")
            return 1
    bad = 0
    with tempfile.TemporaryDirectory() as tmp:
        p = Path(tmp) / (fx.stem + ".hlsl")
        p.write_text(hlsl, encoding="ascii")
        for stage, entry in entries(text):
            for st, profile in PROFILES:
                if st != stage:
                    continue
                # /Gec: fxc refuses tex2D on a 4_0/5_0 profile without it;
                # ReShade translates the intrinsic itself.
                r = subprocess.run([exe, "/nologo", "/Gec", "/T", profile, "/E", entry,
                                    "/Fo", str(Path(tmp) / f"{entry}.{profile}.bin"), str(p)],
                                   capture_output=True, text=True)
                ok = r.returncode == 0
                bad += not ok
                print(("ok    " if ok else "FAIL  ") + f"{fx.name}: {entry} as {profile}")
                out = (r.stdout + r.stderr).strip()
                if out and (not ok or "warning" in out.lower()):
                    print("      " + out.replace("\n", "\n      "))
    return 1 if bad else 0


def main() -> int:
    exe = fxc()
    if not exe:
        print("fxc.exe not found (Windows SDK) - nothing compiled")
        return 2
    files = [Path(a) for a in sys.argv[1:]] or sorted(SHADERS.glob("*.fx"))
    bad = sum(check(f, exe) for f in files)
    print(f"{len(files)} effect(s), {'all compile' if not bad else f'{bad} failed'}")
    return 1 if bad else 0


if __name__ == "__main__":
    sys.exit(main())
