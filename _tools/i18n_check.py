r"""Do the language files carry every word the window needs, and do they fit?

    python _tools/i18n_check.py            check src/lang/*.json
    python _tools/i18n_check.py --dir D    check another folder (tests)

Hard failures (exit 1):
  - a language file that is missing, not JSON, or not an object
  - a key English has and a language lacks, or a key a language has that
    English does not (a typo in a key is a string nobody ever sees)
  - an empty or blank string, in any plural form too
  - placeholders that differ from English ({route} renamed or dropped)
  - a plural object without the categories its language needs
  - a name kept in English (DLSS 5, ReShade, OptiScaler, route names, keys)
    that the translation lost
  - a control named in quotes in English ('did it work?') whose translated
    label the translation does not carry - the texts-name-real-controls rule
    in every language
  - a key the code asks for (t("..."), tn("..."), t!("..."), tn!("...")) that
    English does not have
  - a btn.* or nav.* translation wider than 1.6x the English and wider than
    10 columns (CJK counts 2 per letter). The 10: the narrowest button in the
    window (110 px at mono 11) holds a glyph and about ten letters, so a
    short word may grow inside it.
  - a non-ASCII character in core/i18n.py or rust/crates/i18n (source stays
    ASCII; the words live in the JSON files)
"""
from __future__ import annotations

import json
import re
import sys
import unicodedata
from pathlib import Path

ROOT = Path(__file__).resolve().parent.parent
LANGS = ("en", "zh-CN", "ru", "es", "pt-BR")
PLURALS = {"en": ("one", "other"), "zh-CN": ("other",), "ru": ("one", "few", "many", "other"),
           "es": ("one", "other"), "pt-BR": ("one", "other")}
RATIO, FLOOR = 1.6, 10
SIZED = ("btn.", "nav.")
# Kept as they are in every language (case-insensitive, whole word).
KEEP = ("DLSS 5", "dlss", "ReShade", "OptiScaler", "DXVK", "Vulkan", "OpenXR", "NVIDIA", "Remix", "RTX",
        "FSR", "DLAA", "D3D12", "DX12", "DX11", "Steam", "Epic", "GOG", "Ubisoft", "Xbox", "YouTube",
        "Windows", "Linux", "lsfg-vk", "autopilot", "feeder", "nvngx_dlss", "d3d11.dll", "dxgi",
        "ctrl+f", "ctrl+o", "esc", "F6", ".exe", "zip", "Home", "Insert", "End")
PH = re.compile(r"\{([A-Za-z_][A-Za-z0-9_]*)\}")
QUOTED = re.compile(r"'([^']+)'")
USES = re.compile(r"""\b(?:t|tn|t_in)!?\(\s*(?:[^,()]*,\s*)?["']([a-z][a-z0-9_]*(?:\.[a-z0-9_]+)+)["']""")


def width(s: str) -> int:
    return sum(2 if unicodedata.east_asian_width(c) in ("W", "F") else 1 for c in s)


def forms(v) -> list:
    return list(v.values()) if isinstance(v, dict) else [v]


def placeholders(v) -> set:
    return {m for f in forms(v) if isinstance(f, str) for m in PH.findall(f)}


def load(d: Path) -> tuple[dict, list]:
    tables, errs = {}, []
    for c in LANGS:
        p = d / f"{c}.json"
        try:
            t = json.loads(p.read_text(encoding="utf-8-sig"))
        except FileNotFoundError:
            errs.append(f"{c}: {p.name} is missing")
            continue
        except Exception as e:
            errs.append(f"{c}: {p.name} is not JSON ({e})")
            continue
        if not isinstance(t, dict):
            errs.append(f"{c}: {p.name} is not an object")
            continue
        tables[c] = t
    return tables, errs


def check_tables(tables: dict) -> list:
    errs = []
    en = tables.get("en")
    if en is None:
        return ["en: English is the fallback and must load"]
    # labels a text may name in quotes: every btn./set./lib./nav. string
    labels = {v.lower(): k for k, v in en.items()
              if isinstance(v, str) and k.split(".")[0] in ("btn", "set", "lib", "nav") and "{" not in v}
    for c, tab in tables.items():
        for k in sorted(set(en) - set(tab)):
            errs.append(f"{c}: missing {k}")
        for k in sorted(set(tab) - set(en)):
            errs.append(f"{c}: {k} is not an English key")
        for k, v in tab.items():
            if not isinstance(v, (str, dict)):
                errs.append(f"{c}: {k} is neither a string nor a plural object")
                continue
            if isinstance(v, dict):
                need = PLURALS[c]
                lost = [x for x in need if x not in v]
                if lost:
                    errs.append(f"{c}: {k} lacks plural forms {lost}")
                extra = [x for x in v if x not in ("zero", "one", "two", "few", "many", "other")]
                if extra:
                    errs.append(f"{c}: {k} has unknown plural forms {extra}")
            for f in forms(v):
                if not isinstance(f, str) or not f.strip():
                    errs.append(f"{c}: {k} is empty")
            if k not in en or c == "en":
                continue
            ev = en[k]
            if placeholders(v) != placeholders(ev):
                errs.append(f"{c}: {k} placeholders {sorted(placeholders(v))} != English {sorted(placeholders(ev))}")
            etext = " ".join(f for f in forms(ev) if isinstance(f, str))
            ttext = " ".join(f for f in forms(v) if isinstance(f, str))
            for term in KEEP:
                pat = re.compile(r"(?<![A-Za-z0-9])" + re.escape(term) + r"(?![A-Za-z0-9])", re.I)
                if pat.search(etext) and not pat.search(ttext):
                    errs.append(f"{c}: {k} lost '{term}'")
            for q in QUOTED.findall(etext):
                lk = labels.get(q.lower())
                if lk and lk != k:
                    want = tab.get(lk)
                    if isinstance(want, str) and want.lower() not in ttext.lower():
                        errs.append(f"{c}: {k} names '{q}' but not its label here '{want}' ({lk})")
            if k.startswith(SIZED):
                for ef, tf in zip(_aligned(ev), _aligned(v)):
                    ew, tw = width(ef), width(tf)
                    if tw > RATIO * ew and tw > FLOOR:
                        errs.append(f"{c}: {k} is {tw} columns, English {ew} - over {RATIO}x: {tf!r}")
    return errs


def _aligned(v) -> list:
    if isinstance(v, dict):
        return [v.get("other", "")]
    return [v if isinstance(v, str) else ""]


def _rel(f: Path) -> str:
    try:
        return str(f.relative_to(ROOT))
    except ValueError:
        return str(f)


def check_uses(en: dict, files=None) -> list:
    """Every literal key the code asks for exists in English."""
    if files is None:
        files = list((ROOT / "core").rglob("*.py")) + list((ROOT / "rust" / "crates").rglob("*.rs"))
    errs = []
    for f in files:
        if "target" in f.parts:
            continue
        try:
            s = f.read_text(encoding="utf-8")
        except Exception:
            continue
        for m in USES.finditer(s):
            k = m.group(1)
            if k not in en and not k.startswith(("no.such", "x.")):
                errs.append(f"{_rel(f)}: asks for {k}, which en.json lacks")
    return errs


def check_ascii() -> list:
    errs = []
    files = [ROOT / "core" / "i18n.py", ROOT / "_tools" / "i18n_check.py", ROOT / "test_i18n.py",
             ROOT / "_tools" / "rustdiff" / "i18n.py"]
    files += list((ROOT / "rust" / "crates" / "i18n").rglob("*.rs"))
    for f in files:
        if f.exists():
            for n, line in enumerate(f.read_text(encoding="utf-8").splitlines(), 1):
                if any(ord(ch) > 127 for ch in line):
                    errs.append(f"{_rel(f)}:{n}: non-ASCII in source")
    return errs


def run(d: Path, code_checks: bool = True) -> list:
    tables, errs = load(d)
    errs += check_tables(tables)
    if code_checks:
        errs += check_uses(tables.get("en", {}))
        errs += check_ascii()
    return errs


def main(argv) -> int:
    d = ROOT / "lang"
    if "--dir" in argv:
        d = Path(argv[argv.index("--dir") + 1])
    errs = run(d, code_checks="--dir" not in argv)
    for e in errs:
        print(e)
    tables, _ = load(d)
    n = len(tables.get("en", {}))
    print(f"i18n: {len(tables)} languages, {n} keys, {len(errs)} problems")
    return 1 if errs else 0


if __name__ == "__main__":
    sys.exit(main(sys.argv[1:]))
