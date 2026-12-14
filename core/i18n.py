"""The window's words in the person's language.

    from core.i18n import t, tn
    t("btn.install")                       -> "install" / "ustanovit'" ...
    t("toast.closed", game=g.name)         -> "{game} closed" filled in
    tn("status.scan_complete", 3)          -> the plural form for 3, {n} filled

The words live in lang/<code>.json (UTF-8); this file stays ASCII. A key
missing or empty in a language falls back to English, a key missing in
English comes back as the key itself. Nothing here raises: a broken
language file is an English window, not a dead one.

Which language: DLSS5_LANG in the environment (tests, rust_diff), then
"ui_lang" in settings.json, then the Windows UI language
(GetUserDefaultUILanguage). "auto" or anything unknown in settings means
the system language, so a first run needs no write.

Only what the person reads goes through here. Verdicts, findings, logs and
reports stay English: core/verdicts.py matches the printed words, and a
report a maintainer reads must be in one language. verdict() translates the
headline of a verdict for display only.

The Rust twin is rust/crates/i18n; _tools/rustdiff/i18n.py holds them equal.
"""
from __future__ import annotations

import json
import os
import re
import sys
import threading
from pathlib import Path

LANGS = ("en", "zh-CN", "ru", "es", "pt-BR")
DEFAULT = "en"
PREF_KEY = "ui_lang"

# CLDR cardinal categories each language's plural objects must carry
PLURALS = {"en": ("one", "other"), "zh-CN": ("other",), "ru": ("one", "few", "many", "other"),
           "es": ("one", "other"), "pt-BR": ("one", "other")}

_PH = re.compile(r"\{([A-Za-z_][A-Za-z0-9_]*)\}")
_lock = threading.Lock()
_tables: dict = {}
_current: str | None = None


def lang_dir() -> Path:
    """DLSS5_LANG_DIR (a translator's or a test's folder), else lang/ beside
    core/ from source, or inside the PyInstaller bundle."""
    over = os.environ.get("DLSS5_LANG_DIR")
    if over:
        return Path(over)
    base = getattr(sys, "_MEIPASS", None) if getattr(sys, "frozen", False) else None
    if base:
        return Path(base) / "lang"
    return Path(__file__).resolve().parent.parent / "lang"


def _load(code: str) -> dict:
    """One language's table; {} when the file is missing or not a JSON object."""
    with _lock:
        if code in _tables:
            return _tables[code]
        try:
            d = json.loads((lang_dir() / f"{code}.json").read_text(encoding="utf-8-sig"))
            d = d if isinstance(d, dict) else {}
        except Exception:
            d = {}
        _tables[code] = d
        return d


def normalise(code) -> str | None:
    """A known code from any spelling ("pt_br", "ZH-cn", "ru-RU"), else None."""
    if not isinstance(code, str):
        return None
    c = code.strip().replace("_", "-").lower()
    if not c:
        return None
    for k in LANGS:
        if c == k.lower():
            return k
    head = c.split("-")[0]
    return {"zh": "zh-CN", "ru": "ru", "es": "es", "pt": "pt-BR", "en": "en"}.get(head)


# Windows primary language ids (LANGID & 0x3ff) the tool has words for
_PRIMARY = {0x04: "zh-CN", 0x19: "ru", 0x0A: "es", 0x16: "pt-BR", 0x09: "en"}


def from_langid(langid) -> str:
    """The language for a Windows LANGID; English for anything else."""
    try:
        return _PRIMARY.get(int(langid) & 0x3FF, DEFAULT)
    except Exception:
        return DEFAULT


def system_lang() -> str:
    """The Windows display language, or LANG/LC_ALL elsewhere; English when unread."""
    try:
        if os.name == "nt":
            import ctypes
            return from_langid(ctypes.windll.kernel32.GetUserDefaultUILanguage())
        for var in ("LC_ALL", "LC_MESSAGES", "LANG"):
            v = os.environ.get(var, "")
            if v:
                return normalise(v.split(".")[0]) or DEFAULT
    except Exception:
        pass
    return DEFAULT


def setting() -> str:
    """What settings.json asks for: a code, or "auto"."""
    try:
        from . import prefs
        return normalise(prefs.get(PREF_KEY)) or "auto"
    except Exception:
        return "auto"


def resolve() -> str:
    env = normalise(os.environ.get("DLSS5_LANG"))
    if env:
        return env
    s = setting()
    return s if s != "auto" else system_lang()


def current() -> str:
    global _current
    if _current is None:
        try:
            _current = resolve()
        except Exception:
            _current = DEFAULT
    return _current


def use(code) -> str:
    """Switch the running window's language (no write); returns the one in use."""
    global _current
    _current = normalise(code) or (system_lang() if code == "auto" else DEFAULT)
    return _current


def set_lang(code) -> str:
    """The settings control: store code (or "auto") and switch to it."""
    c = normalise(code) or "auto"
    try:
        from . import prefs
        prefs.set_(PREF_KEY, c)
    except Exception:
        pass
    return use(c)


def choices() -> list:
    """[(code, label)] for the dropdown: auto first, each language in its own name."""
    out = [("auto", t("lang.auto"))]
    for c in LANGS:
        name = _load(c).get("lang.name")
        out.append((c, name if isinstance(name, str) and name.strip() else c))
    return out


def plural_category(code: str, n) -> str:
    """CLDR cardinal category for a whole number (others count as "other")."""
    try:
        if isinstance(n, bool) or int(n) != n:
            return "other"
        n = abs(int(n))
    except Exception:
        return "other"
    if code == "ru":
        if n % 10 == 1 and n % 100 != 11:
            return "one"
        if 2 <= n % 10 <= 4 and not 12 <= n % 100 <= 14:
            return "few"
        return "many"
    if code == "pt-BR":
        return "one" if n in (0, 1) else "other"
    if code in ("en", "es"):
        return "one" if n == 1 else "other"
    return "other"


def _pick(code: str, key: str, n):
    """The raw string for key in code, or None: a plain string, or the plural
    form for n (falling back to "other") when the value is an object."""
    v = _load(code).get(key)
    if isinstance(v, dict):
        v = v.get(plural_category(code, n)) if n is not None else None
        if not (isinstance(v, str) and v.strip()):
            v = _load(code).get(key, {}).get("other")
    return v if isinstance(v, str) and v.strip() else None


def _fill(s: str, fmt: dict) -> str:
    """{name} -> str(value) for every name given; unknown names stay as written."""
    def rep(m):
        k = m.group(1)
        if k not in fmt:
            return m.group(0)
        return str(fmt[k])
    return _PH.sub(rep, s)


def _get(key, n, fmt: dict, code=None) -> str:
    try:
        key = key if isinstance(key, str) else str(key)
        c = normalise(code) if code is not None else current()
        c = c or DEFAULT
        s = _pick(c, key, n)
        if s is None and c != DEFAULT:
            s = _pick(DEFAULT, key, n)
        if s is None:
            return key
        return _fill(s, fmt)
    except Exception:
        return key if isinstance(key, str) else ""


def t(key, **fmt) -> str:
    """The text for key in the current language, {placeholders} filled."""
    return _get(key, fmt.get("n"), fmt)


def tn(key, n, **fmt) -> str:
    """t() for a plural key: the form for n, with {n} filled too."""
    fmt = dict(fmt)
    fmt.setdefault("n", n)
    return _get(key, n, fmt)


def t_or(key, fallback, **fmt) -> str:
    """t(), but the fallback (filled the same way) for a key English lacks -
    for tables whose rows only partly have keys (setpanel's SPEC hints)."""
    try:
        n = fmt.get("n")
        if _pick(DEFAULT, key, n) is None and _pick(current(), key, n) is None:
            return _fill(fallback if isinstance(fallback, str) else str(fallback), fmt)
    except Exception:
        return fallback if isinstance(fallback, str) else ""
    return _get(key, fmt.get("n"), fmt)


def t_in(code, key, n=None, **fmt) -> str:
    """t()/tn() in a given language, whatever the window uses (tests, previews)."""
    if n is not None:
        fmt = dict(fmt)
        fmt.setdefault("n", n)
    return _get(key, n, fmt, code=code if code is not None else DEFAULT)


def verdict(text, code=None) -> str:
    """A printed verdict with its headline in the current language: the
    longest English "verdict.*" text the verdict starts with is swapped for
    its translation, the rest is left as printed. Display only - store,
    match and report the English verdict."""
    try:
        if not isinstance(text, str):
            return "" if text is None else str(text)
        c = normalise(code) if code is not None else current()
        if not c or c == DEFAULT:
            return text
        best, bkey = "", None
        for k, v in _load(DEFAULT).items():
            if k.startswith("verdict.") and isinstance(v, str) and v and text.startswith(v) and len(v) > len(best):
                best, bkey = v, k
        if bkey is None:
            return text
        tr = _pick(c, bkey, None)
        return text if tr is None else tr + text[len(best):]
    except Exception:
        return text if isinstance(text, str) else ""


def reload() -> None:
    """Forget the cached tables and language (after a settings change or in tests)."""
    global _current
    with _lock:
        _tables.clear()
    _current = None
