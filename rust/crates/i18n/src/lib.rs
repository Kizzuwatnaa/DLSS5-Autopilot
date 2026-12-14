//! The window's words in the person's language. A port of core/i18n.py.
//!
//! ```ignore
//! use dlss5_i18n::{t, tn};
//! t!("btn.install");
//! t!("toast.closed", game = g.name);
//! tn!("status.scan_complete", 3);
//! ```
//!
//! The words live in src/lang/<code>.json (UTF-8) and are built into the exe;
//! DLSS5_LANG_DIR reads them from a folder instead (a translator's, or a
//! test's). A key missing or empty in a language falls back to English, a
//! key missing in English comes back as the key itself. Nothing here
//! panics: a broken language file is an English window.
//!
//! Which language: DLSS5_LANG, then "ui_lang" in settings.json, then the
//! Windows UI language (GetUserDefaultUILanguage). "auto" or anything
//! unknown in settings means the system language.
//!
//! Only what the person reads goes through here: verdicts, findings, logs
//! and reports stay English (dlss5-verdicts matches the printed words).
//! `verdict()` translates a verdict's headline for display only.

use std::collections::HashMap;
use std::fmt::Display;
use std::sync::{Mutex, OnceLock};

use dlss5_core::py::{lower, strip};
use regex::Regex;
use serde_json::{Map, Value};

pub const LANGS: [&str; 5] = ["en", "zh-CN", "ru", "es", "pt-BR"];
pub const DEFAULT: &str = "en";
pub const PREF_KEY: &str = "ui_lang";

/// CLDR cardinal categories each language's plural objects must carry.
pub const PLURALS: [(&str, &[&str]); 5] = [
    ("en", &["one", "other"]),
    ("zh-CN", &["other"]),
    ("ru", &["one", "few", "many", "other"]),
    ("es", &["one", "other"]),
    ("pt-BR", &["one", "other"]),
];

const EMBEDDED: [(&str, &str); 5] = [
    ("en", include_str!("../../../../lang/en.json")),
    ("zh-CN", include_str!("../../../../lang/zh-CN.json")),
    ("ru", include_str!("../../../../lang/ru.json")),
    ("es", include_str!("../../../../lang/es.json")),
    ("pt-BR", include_str!("../../../../lang/pt-BR.json")),
];

type Table = Map<String, Value>;

static TABLES: Mutex<Option<HashMap<String, Table>>> = Mutex::new(None);
static CURRENT: Mutex<Option<String>> = Mutex::new(None);

fn ph() -> &'static Regex {
    static R: OnceLock<Regex> = OnceLock::new();
    R.get_or_init(|| Regex::new(r"\{([A-Za-z_][A-Za-z0-9_]*)\}").unwrap())
}

fn parse(text: &str) -> Table {
    let text = text.strip_prefix('\u{feff}').unwrap_or(text);
    match serde_json::from_str::<Value>(text) {
        Ok(Value::Object(m)) => m,
        _ => Table::new(),
    }
}

fn read_table(code: &str) -> Table {
    if let Some(dir) = std::env::var_os("DLSS5_LANG_DIR").filter(|d| !d.is_empty()) {
        let p = std::path::Path::new(&dir).join(format!("{code}.json"));
        return match std::fs::read(&p) {
            Ok(b) => parse(&String::from_utf8_lossy(&b)),
            Err(_) => Table::new(),
        };
    }
    EMBEDDED.iter().find(|(c, _)| *c == code).map(|(_, s)| parse(s)).unwrap_or_default()
}

/// One language's table (cached); empty when the file is missing or broken.
fn with_table<T>(code: &str, f: impl FnOnce(&Table) -> T) -> T {
    let mut g = TABLES.lock().unwrap_or_else(|e| e.into_inner());
    let map = g.get_or_insert_with(HashMap::new);
    if !map.contains_key(code) {
        map.insert(code.to_string(), read_table(code));
    }
    f(&map[code])
}

/// A known code from any spelling ("pt_br", "ZH-cn", "ru-RU"), else None.
pub fn normalise(code: &str) -> Option<&'static str> {
    let c = lower(&strip(code).replace('_', "-"));
    if c.is_empty() {
        return None;
    }
    if let Some(k) = LANGS.iter().find(|k| lower(k) == c) {
        return Some(k);
    }
    match c.split('-').next().unwrap_or("") {
        "zh" => Some("zh-CN"),
        "ru" => Some("ru"),
        "es" => Some("es"),
        "pt" => Some("pt-BR"),
        "en" => Some("en"),
        _ => None,
    }
}

/// The language for a Windows LANGID; English for anything else.
pub fn from_langid(langid: i64) -> &'static str {
    match langid & 0x3ff {
        0x04 => "zh-CN",
        0x19 => "ru",
        0x0a => "es",
        0x16 => "pt-BR",
        _ => DEFAULT,
    }
}

#[cfg(windows)]
fn os_langid() -> Option<i64> {
    #[link(name = "kernel32")]
    extern "system" {
        fn GetUserDefaultUILanguage() -> u16;
    }
    // SAFETY: no arguments, returns a LANGID
    Some(unsafe { GetUserDefaultUILanguage() } as i64)
}

#[cfg(not(windows))]
fn os_langid() -> Option<i64> {
    None
}

/// The Windows display language, or LC_ALL/LC_MESSAGES/LANG elsewhere.
pub fn system_lang() -> &'static str {
    if cfg!(windows) {
        return os_langid().map(from_langid).unwrap_or(DEFAULT);
    }
    for var in ["LC_ALL", "LC_MESSAGES", "LANG"] {
        if let Ok(v) = std::env::var(var) {
            if !v.is_empty() {
                return normalise(v.split('.').next().unwrap_or("")).unwrap_or(DEFAULT);
            }
        }
    }
    DEFAULT
}

/// What settings.json asks for: a code, or "auto".
pub fn setting() -> &'static str {
    match dlss5_prefs::get(PREF_KEY, dlss5_core::py::json::J::Null) {
        Ok(dlss5_core::py::json::J::Str(s)) => normalise(&s).unwrap_or("auto"),
        _ => "auto",
    }
}

pub fn resolve() -> &'static str {
    if let Some(c) = std::env::var("DLSS5_LANG").ok().as_deref().and_then(normalise) {
        return c;
    }
    match setting() {
        "auto" => system_lang(),
        s => s,
    }
}

pub fn current() -> String {
    let mut g = CURRENT.lock().unwrap_or_else(|e| e.into_inner());
    g.get_or_insert_with(|| resolve().to_string()).clone()
}

/// Switch the running window's language (no write); returns the one in use.
pub fn use_lang(code: &str) -> String {
    let c = normalise(code).unwrap_or(if code == "auto" { system_lang() } else { DEFAULT });
    *CURRENT.lock().unwrap_or_else(|e| e.into_inner()) = Some(c.to_string());
    c.to_string()
}

/// The settings control: store code (or "auto") and switch to it.
pub fn set_lang(code: &str) -> String {
    let c = normalise(code).unwrap_or("auto");
    let _ = dlss5_prefs::set_(PREF_KEY, dlss5_core::py::json::J::Str(c.to_string()));
    use_lang(c)
}

/// (code, label) for the dropdown: auto first, each language in its own name.
pub fn choices() -> Vec<(String, String)> {
    let mut out = vec![("auto".to_string(), t("lang.auto", &[]))];
    for c in LANGS {
        let name = with_table(c, |m| match m.get("lang.name") {
            Some(Value::String(s)) if !strip(s).is_empty() => s.clone(),
            _ => c.to_string(),
        });
        out.push((c.to_string(), name));
    }
    out
}

/// CLDR cardinal category for a whole number; anything else is "other".
/// Takes a JSON value so the probe can ask what Python is asked.
pub fn plural_category(code: &str, n: &Value) -> &'static str {
    // (n % 10, n % 100, n) of |n|, exact for whole numbers
    let (m10, m100, abs) = match n {
        Value::Number(x) => {
            if let Some(i) = x.as_i64() {
                let a = i.unsigned_abs();
                ((a % 10) as f64, (a % 100) as f64, a as f64)
            } else if let Some(u) = x.as_u64() {
                ((u % 10) as f64, (u % 100) as f64, u as f64)
            } else {
                let f = x.as_f64().unwrap_or(f64::NAN);
                if !f.is_finite() || f.fract() != 0.0 {
                    return "other";
                }
                let a = f.abs();
                (a % 10.0, a % 100.0, a)
            }
        }
        _ => return "other",
    };
    match code {
        "ru" => {
            if m10 == 1.0 && m100 != 11.0 {
                "one"
            } else if (2.0..=4.0).contains(&m10) && !(12.0..=14.0).contains(&m100) {
                "few"
            } else {
                "many"
            }
        }
        "pt-BR" if abs == 0.0 || abs == 1.0 => "one",
        "en" | "es" if abs == 1.0 => "one",
        _ => "other",
    }
}

fn nonblank(v: Option<&Value>) -> Option<String> {
    match v {
        Some(Value::String(s)) if !strip(s).is_empty() => Some(s.clone()),
        _ => None,
    }
}

/// The raw string for key in code: a plain string, or the plural form for n
/// (falling back to "other") when the value is an object.
fn pick(code: &str, key: &str, n: Option<&Value>) -> Option<String> {
    with_table(code, |m| match m.get(key) {
        Some(Value::Object(o)) => {
            let first = n.and_then(|n| nonblank(o.get(plural_category(code, n))));
            first.or_else(|| nonblank(o.get("other")))
        }
        v => nonblank(v),
    })
}

/// {name} -> value for every name given (first wins); unknown names stay.
fn fill(s: &str, fmt: &[(String, String)]) -> String {
    ph().replace_all(s, |c: &regex::Captures| match fmt.iter().find(|(k, _)| k == &c[1]) {
        Some((_, v)) => v.clone(),
        None => c[0].to_string(),
    })
    .into_owned()
}

/// The whole lookup: code None is the current language, a code nobody knows
/// is English. Used by t/tn/t_in and by the probe.
pub fn get(code: Option<&str>, key: &str, n: Option<&Value>, fmt: &[(String, String)]) -> String {
    let c = match code {
        Some(c) => normalise(c).unwrap_or(DEFAULT).to_string(),
        None => current(),
    };
    let s = pick(&c, key, n).or_else(|| if c != DEFAULT { pick(DEFAULT, key, n) } else { None });
    match s {
        Some(s) => fill(&s, fmt),
        None => key.to_string(),
    }
}

fn owned(args: &[(&str, &dyn Display)]) -> Vec<(String, String)> {
    args.iter().map(|(k, v)| (k.to_string(), v.to_string())).collect()
}

/// The text for key in the current language, {placeholders} filled.
pub fn t(key: &str, args: &[(&str, &dyn Display)]) -> String {
    let fmt = owned(args);
    let n = fmt.iter().find(|(k, _)| k == "n").and_then(|(_, v)| v.parse::<i64>().ok()).map(Value::from);
    get(None, key, n.as_ref(), &fmt)
}

/// t() for a plural key: the form for n, with {n} filled too.
pub fn tn(key: &str, n: i64, args: &[(&str, &dyn Display)]) -> String {
    let mut fmt = owned(args);
    fmt.push(("n".to_string(), n.to_string()));
    get(None, key, Some(&Value::from(n)), &fmt)
}

/// t(), but the fallback (filled the same way) for a key English lacks -
/// for tables whose rows only partly have keys (setpanel's SPEC hints).
pub fn t_or(key: &str, fallback: &str, args: &[(&str, &dyn Display)]) -> String {
    let fmt = owned(args);
    let n = fmt.iter().find(|(k, _)| k == "n").and_then(|(_, v)| v.parse::<i64>().ok()).map(Value::from);
    if pick(DEFAULT, key, n.as_ref()).is_none() && pick(&current(), key, n.as_ref()).is_none() {
        return fill(fallback, &fmt);
    }
    get(None, key, n.as_ref(), &fmt)
}

/// t()/tn() in a given language, whatever the window uses.
pub fn t_in(code: &str, key: &str, n: Option<i64>, args: &[(&str, &dyn Display)]) -> String {
    let mut fmt = owned(args);
    if let Some(n) = n {
        fmt.push(("n".to_string(), n.to_string()));
    }
    get(Some(code), key, n.map(Value::from).as_ref(), &fmt)
}

/// A printed verdict with its headline in `code` (None: the current
/// language): the longest English "verdict.*" text it starts with is
/// swapped for its translation, the rest is left as printed. Display only.
pub fn verdict(text: &str, code: Option<&str>) -> String {
    let c = match code {
        Some(c) => match normalise(c) {
            Some(c) => c.to_string(),
            None => return text.to_string(),
        },
        None => current(),
    };
    if c == DEFAULT {
        return text.to_string();
    }
    let best = with_table(DEFAULT, |m| {
        let mut best: Option<(String, String)> = None;
        for (k, v) in m {
            let Value::String(v) = v else { continue };
            let longer = match &best {
                Some((b, _)) => v.chars().count() > b.chars().count(),
                None => true,
            };
            if k.starts_with("verdict.") && !v.is_empty() && text.starts_with(v.as_str()) && longer {
                best = Some((v.clone(), k.clone()));
            }
        }
        best
    });
    match best {
        Some((head, key)) => match pick(&c, &key, None) {
            Some(tr) => tr + &text[head.len()..],
            None => text.to_string(),
        },
        None => text.to_string(),
    }
}

/// Forget the cached tables and language (after a settings change, in tests).
pub fn reload() {
    *TABLES.lock().unwrap_or_else(|e| e.into_inner()) = None;
    *CURRENT.lock().unwrap_or_else(|e| e.into_inner()) = None;
}

/// `t!("key")`, `t!("key", game = name, n = 3)`.
#[macro_export]
macro_rules! t {
    ($key:expr) => { $crate::t($key, &[]) };
    ($key:expr, $($name:ident = $val:expr),+ $(,)?) => {
        $crate::t($key, &[$((stringify!($name), &$val as &dyn ::std::fmt::Display)),+])
    };
}

/// `tn!("key", n)`, `tn!("key", n, game = name)`.
#[macro_export]
macro_rules! tn {
    ($key:expr, $n:expr) => { $crate::tn($key, ($n) as i64, &[]) };
    ($key:expr, $n:expr, $($name:ident = $val:expr),+ $(,)?) => {
        $crate::tn($key, ($n) as i64, &[$((stringify!($name), &$val as &dyn ::std::fmt::Display)),+])
    };
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    // DLSS5_LANG / DLSS5_LANG_DIR and the table cache are process-wide:
    // every test runs alone
    static ENV: Mutex<()> = Mutex::new(());

    #[test]
    fn every_language_is_embedded_and_parses() {
        let _g = ENV.lock().unwrap_or_else(|e| e.into_inner());
        for c in LANGS {
            assert!(with_table(c, |m| m.len()) > 100, "{c}");
        }
    }

    #[test]
    fn english_and_fallback() {
        let _g = ENV.lock().unwrap_or_else(|e| e.into_inner());
        assert_eq!(get(Some("en"), "btn.install", None, &[]), "install");
        assert_eq!(get(Some("ru"), "btn.install", None, &[]), "\u{443}\u{441}\u{442}\u{430}\u{43d}\u{43e}\u{432}\u{438}\u{442}\u{44c}");
        assert_eq!(get(Some("xx"), "btn.install", None, &[]), "install");
        assert_eq!(get(Some("ru"), "no.such.key", None, &[]), "no.such.key");
        assert_eq!(get(Some("es"), "", None, &[]), "");
    }

    #[test]
    fn placeholders() {
        let _g = ENV.lock().unwrap_or_else(|e| e.into_inner());
        let f = vec![("game".to_string(), "Doom".to_string())];
        assert_eq!(get(Some("en"), "toast.closed", None, &f), "Doom closed");
        assert_eq!(get(Some("en"), "toast.closed", None, &[]), "{game} closed");
        assert_eq!(t_in("es", "btn.try_route", None, &[("route", &"feeder")]), "probar feeder");
    }

    #[test]
    fn plurals() {
        let _g = ENV.lock().unwrap_or_else(|e| e.into_inner());
        assert_eq!(t_in("en", "status.scan_complete", Some(1), &[]), "scan complete: 1 game");
        assert_eq!(t_in("en", "status.scan_complete", Some(5), &[]), "scan complete: 5 games");
        assert_eq!(t_in("ru", "status.scan_complete", Some(21), &[]), "\u{43f}\u{43e}\u{438}\u{441}\u{43a} \u{437}\u{430}\u{432}\u{435}\u{440}\u{448}\u{451}\u{43d}: 21 \u{438}\u{433}\u{440}\u{430}");
        assert_eq!(t_in("ru", "status.scan_complete", Some(3), &[]), "\u{43f}\u{43e}\u{438}\u{441}\u{43a} \u{437}\u{430}\u{432}\u{435}\u{440}\u{448}\u{451}\u{43d}: 3 \u{438}\u{433}\u{440}\u{44b}");
        assert_eq!(t_in("ru", "status.scan_complete", Some(11), &[]), "\u{43f}\u{43e}\u{438}\u{441}\u{43a} \u{437}\u{430}\u{432}\u{435}\u{440}\u{448}\u{451}\u{43d}: 11 \u{438}\u{433}\u{440}");
        assert_eq!(t_in("pt-BR", "status.scan_complete", Some(0), &[]), "escaneamento conclu\u{ed}do: 0 jogo");
        assert_eq!(plural_category("ru", &json!(1.5)), "other");
        assert_eq!(plural_category("ru", &json!("3")), "other");
        assert_eq!(plural_category("ru", &json!(true)), "other");
        assert_eq!(plural_category("en", &json!(-1)), "one");
        // a plural key read with no n takes "other"
        assert_eq!(get(Some("en"), "status.scan_complete", None, &[]), "scan complete: {n} games");
    }

    #[test]
    fn fallback_text_for_keys_english_lacks() {
        let _g = ENV.lock().unwrap_or_else(|e| e.into_inner());
        std::env::set_var("DLSS5_LANG", "ru");
        reload();
        assert_eq!(t_or("set.opti_build.hint", "the default {x}", &[("x", &"y")]), "the default y");
        assert_eq!(t_or("set.route", "route", &[]), t_in("ru", "set.route", None, &[]));
        std::env::remove_var("DLSS5_LANG");
        reload();
    }

    #[test]
    fn codes() {
        let _g = ENV.lock().unwrap_or_else(|e| e.into_inner());
        assert_eq!(normalise("pt_br"), Some("pt-BR"));
        assert_eq!(normalise(" ZH-cn "), Some("zh-CN"));
        assert_eq!(normalise("ru-RU"), Some("ru"));
        assert_eq!(normalise("zh-TW"), Some("zh-CN"));
        assert_eq!(normalise("de"), None);
        assert_eq!(normalise(""), None);
        assert_eq!(from_langid(0x0419), "ru");
        assert_eq!(from_langid(0x0804), "zh-CN");
        assert_eq!(from_langid(0x0416), "pt-BR");
        assert_eq!(from_langid(0x0c0a), "es");
        assert_eq!(from_langid(0x0407), "en");
    }

    #[test]
    fn verdict_headline() {
        let _g = ENV.lock().unwrap_or_else(|e| e.into_inner());
        let v = "Not started since the install - run the game once, then check again. More here.";
        assert!(verdict(v, Some("ru")).starts_with("\u{418}\u{433}\u{440}\u{430} \u{43d}\u{435} \u{437}\u{430}\u{43f}\u{443}\u{441}\u{43a}\u{430}\u{43b}\u{430}\u{441}\u{44c}"));
        assert!(verdict(v, Some("ru")).ends_with(" More here."));
        assert_eq!(verdict(v, Some("en")), v);
        assert_eq!(verdict("Something new.", Some("es")), "Something new.");
        let c = "It ran, and then the game crashed - Windows recorded the fault in x.exe.";
        assert_eq!(verdict(c, Some("es")), "Funcion\u{f3} y luego el juego se cerr\u{f3} con un error - Windows recorded the fault in x.exe.");
    }

    #[test]
    fn env_language_and_broken_dir() {
        let _g = ENV.lock().unwrap_or_else(|e| e.into_inner());
        std::env::set_var("DLSS5_LANG", "es");
        reload();
        assert_eq!(current(), "es");
        assert_eq!(t!("btn.install"), "instalar");
        assert_eq!(tn!("ask.update_games.title", 2), "\u{bf}actualizar 2 juegos?");
        assert_eq!(t!("toast.closed", game = "Doom"), "Doom se cerr\u{f3}");
        let dir = std::env::temp_dir().join(format!("dlss5-i18n-test-{}", std::process::id()));
        let _ = std::fs::create_dir_all(&dir);
        std::fs::write(dir.join("es.json"), "{ not json").unwrap();
        std::fs::write(dir.join("en.json"), r#"{"btn.install": "install!"}"#).unwrap();
        std::env::set_var("DLSS5_LANG_DIR", &dir);
        reload();
        assert_eq!(t!("btn.install"), "install!");
        assert_eq!(t!("btn.play"), "btn.play");
        std::env::remove_var("DLSS5_LANG_DIR");
        std::env::remove_var("DLSS5_LANG");
        let _ = std::fs::remove_dir_all(&dir);
        reload();
    }
}
