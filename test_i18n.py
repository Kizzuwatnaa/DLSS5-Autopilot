"""core/i18n.py and _tools/i18n_check.py: the loader never raises and falls
back per key; the checker catches each kind of broken language file.

    python test_i18n.py
"""
import json
import os
import shutil
import sys
import tempfile
from pathlib import Path

ROOT = Path(__file__).resolve().parent
sys.path.insert(0, str(ROOT))
sys.path.insert(0, str(ROOT / "_tools"))
os.environ.pop("DLSS5_LANG", None)
os.environ.pop("DLSS5_LANG_DIR", None)

from core import i18n, prefs  # noqa: E402
import i18n_check  # noqa: E402

FAILS = []


def check(name, ok, detail=""):
    print(("ok   " if ok else "FAIL ") + name + ("" if ok else f"  -> {detail!r}"))
    if not ok:
        FAILS.append(name)


tmp = Path(tempfile.mkdtemp(prefix="dlss5-i18n-"))
prefs.FILE = tmp / "settings.json"          # never the person's own settings
i18n.reload()

# ---- the shipped files
check("the shipped language files pass the checker", i18n_check.run(ROOT / "lang") == [],
      i18n_check.run(ROOT / "lang")[:5])
for c in i18n.LANGS:
    check(f"{c} loads", len(i18n._load(c)) > 100)

# ---- lookups
check("English", i18n.t_in("en", "btn.install") == "install")
check("a translation", i18n.t_in("es", "btn.install") == "instalar")
check("an unknown language is English", i18n.t_in("de", "btn.install") == "install")
check("an unknown key comes back as itself", i18n.t_in("ru", "no.such.key") == "no.such.key")
check("placeholders fill", i18n.t_in("en", "toast.closed", game="Doom") == "Doom closed")
check("a missing value leaves the placeholder", i18n.t_in("en", "toast.closed") == "{game} closed")
check("plural en 1", i18n.t_in("en", "status.scan_complete", 1) == "scan complete: 1 game")
check("plural en 2", i18n.t_in("en", "status.scan_complete", 2) == "scan complete: 2 games")
for n, form in ((1, "one"), (21, "one"), (3, "few"), (24, "few"), (5, "many"), (11, "many"), (12, "many"),
                (111, "many"), (0, "many")):
    check(f"ru plural {n} is {form}", i18n.plural_category("ru", n) == form, i18n.plural_category("ru", n))
for n in (1.5, "3", True, None, float("nan"), float("inf"), [1]):
    check(f"plural of {n!r} is other", i18n.plural_category("ru", n) == "other")
check("pt-BR 0 is one", i18n.plural_category("pt-BR", 0) == "one")
check("a plural read without n takes other", i18n.t_in("en", "status.scan_complete") == "scan complete: {n} games")
check("never raises on hostile input",
      all(isinstance(i18n.t_in(c, k, n), str) for c in (None, 5, "", "ru") for k in (None, 3, "", "btn.play")
          for n in (None, "x", 2.5)))

# ---- codes and the system language
for raw, want in (("pt_br", "pt-BR"), (" ZH-cn ", "zh-CN"), ("ru-RU", "ru"), ("zh-TW", "zh-CN"),
                  ("es-MX", "es"), ("de", None), ("", None), (None, None), (7, None)):
    check(f"normalise {raw!r}", i18n.normalise(raw) == want, i18n.normalise(raw))
for lid, want in ((0x0419, "ru"), (0x0804, "zh-CN"), (0x0404, "zh-CN"), (0x0416, "pt-BR"), (0x0816, "pt-BR"),
                  (0x0C0A, "es"), (0x0409, "en"), (0x0407, "en"), ("x", "en")):
    check(f"langid {lid!r}", i18n.from_langid(lid) == want, i18n.from_langid(lid))
check("the system language is a known one", i18n.system_lang() in i18n.LANGS)

# ---- where the language comes from
i18n.reload()
check("no setting: the system language", i18n.current() == i18n.system_lang())
check("a first run writes nothing", not prefs.FILE.exists())
check("set_lang stores and switches", i18n.set_lang("ru") == "ru" and prefs.get("ui_lang") == "ru"
      and i18n.t("btn.install") == i18n.t_in("ru", "btn.install"))
i18n.reload()
check("...and the next start reads it", i18n.current() == "ru")
prefs.set_("ui_lang", "klingon")
i18n.reload()
check("an unknown setting is the system language", i18n.current() == i18n.system_lang())
os.environ["DLSS5_LANG"] = "pt_BR"
i18n.reload()
check("DLSS5_LANG wins", i18n.current() == "pt-BR")
check("tn() fills n", i18n.tn("ask.update_games.title", 3) == "atualizar 3 jogos?", i18n.tn("ask.update_games.title", 3))
check("t_or: the fallback for a key English lacks",
      i18n.t_or("set.opti_build.hint", "the default {x}", x="y") == "the default y")
check("t_or: the translation when the key exists",
      i18n.t_or("set.route", "route") == i18n.t_in("pt-BR", "set.route"))
del os.environ["DLSS5_LANG"]
i18n.set_lang("auto")
check("auto is stored as auto", prefs.get("ui_lang") == "auto")
ch = i18n.choices()
check("choices: auto then the five, each in its own name",
      [c for c, _ in ch] == ["auto"] + list(i18n.LANGS) and all(name for _, name in ch), ch)

# ---- verdict headlines
v = "Not started since the install - run the game once, then check again. Extra."
check("verdict headline translated, tail kept", i18n.verdict(v, "es").startswith("No se ha iniciado")
      and i18n.verdict(v, "es").endswith(" Extra."))
check("verdict in English unchanged", i18n.verdict(v, "en") == v)
check("unknown verdict unchanged", i18n.verdict("Brand new verdict.", "ru") == "Brand new verdict.")
check("verdict never raises", i18n.verdict(None, "ru") == "" and i18n.verdict(5, "ru") == "5")

# ---- a broken language folder
bad = tmp / "bad"
bad.mkdir()
(bad / "en.json").write_text('{"btn.install": "install!", "btn.play": "  "}', encoding="utf-8")
(bad / "ru.json").write_text("{ not json", encoding="utf-8")
os.environ["DLSS5_LANG_DIR"] = str(bad)
i18n.reload()
check("a broken language falls back to English", i18n.t_in("ru", "btn.install") == "install!")
check("a blank English value is the key", i18n.t_in("en", "btn.play") == "btn.play")
check("a missing file is English", i18n.t_in("es", "btn.install") == "install!")
del os.environ["DLSS5_LANG_DIR"]
i18n.reload()

# ---- the checker, one break at a time
src = {c: json.loads((ROOT / "lang" / f"{c}.json").read_text(encoding="utf-8")) for c in i18n.LANGS}


def broken(change, expect):
    d = tmp / f"case{len(list(tmp.iterdir()))}"
    d.mkdir()
    tabs = json.loads(json.dumps(src))
    change(tabs)
    for c, t in tabs.items():
        if t is not None:
            (d / f"{c}.json").write_text(json.dumps(t, ensure_ascii=False), encoding="utf-8")
    errs = i18n_check.run(d, code_checks=False)
    return any(expect in e for e in errs), errs


cases = [
    ("a missing key", lambda t: t["ru"].pop("btn.play"), "ru: missing btn.play"),
    ("an extra key", lambda t: t["es"].update({"btn.plya": "x"}), "es: btn.plya is not an English key"),
    ("an empty string", lambda t: t["zh-CN"].update({"btn.play": " "}), "zh-CN: btn.play is empty"),
    ("a renamed placeholder", lambda t: t["pt-BR"].update({"btn.try_route": "testar {rota}"}), "placeholders"),
    ("a lost kept name", lambda t: t["ru"].update({"set.fg": "\u0433\u0435\u043d\u0435\u0440\u0430\u0446\u0438\u044f \u043a\u0430\u0434\u0440\u043e\u0432 (2x)"}), "lost 'FSR'"),
    ("a missing plural form", lambda t: t["ru"]["status.scan_complete"].pop("few"), "lacks plural forms"),
    ("a too-long button", lambda t: t["es"].update({"btn.play": "jugar a este juego ahora"}), "over 1.6x"),
    ("a too-wide CJK button", lambda t: t["zh-CN"].update({"btn.play": "\u5f00\u59cb\u6e38\u73a9\u8fd9\u4e2a\u6e38\u620f"}), "over 1.6x"),
    ("a control named by the wrong label",
     lambda t: t["ru"].update({"toast.press_did_it_work": "{game} - \u043d\u0430\u0436\u043c\u0438\u0442\u0435 '\u043f\u0440\u043e\u0432\u0435\u0440\u0438\u0442\u044c', \u043a\u043e\u0433\u0434\u0430 \u0437\u0430\u043a\u043e\u043d\u0447\u0438\u0442\u0435"}),
     "names 'did it work?'"),
    ("a language file that is not JSON", lambda t: t.update({"es": None}), "es: es.json is missing"),
]
for name, change, expect in cases:
    hit, errs = broken(change, expect)
    check(f"checker catches {name}", hit, errs[:4])

check("the checker finds a key the code asks for and English lacks",
      any("btn.nope" in e for e in i18n_check.check_uses(src["en"], [tmp / "uses.py"]))
      if (tmp / "uses.py").write_text('x = t("btn.nope")\ny = t!("btn.install")\n') else False)
check("...and not one English has",
      not any("btn.install" in e for e in i18n_check.check_uses(src["en"], [tmp / "uses.py"])))

shutil.rmtree(tmp, ignore_errors=True)
print()
print(f"{len(FAILS)} failed" if FAILS else "ALL I18N TESTS PASSED")
sys.exit(1 if FAILS else 0)
