//! Cover art for games outside Steam - the port of core/covers.py.
//!
//! Steam's library cache only has pictures for games Steam installed, so a
//! game from Epic, Ubisoft, EA or a plain folder was an icon on an empty
//! tile. This finds the rest, in this order:
//!
//!   - pictures the person chose themselves (always win);
//!   - an Xbox / Game Pass folder's own logo and splash files (local);
//!   - Epic: the launcher's catalog cache names the images for the game its
//!     manifest installed in this folder; they are downloaded from Epic's CDN;
//!   - everything else: Steam's store search by the game's name, accepted
//!     only on a close name match, then the images from Steam's CDN.
//!
//! Anything that goes online is gated by the `online_art` preference and
//! degrades to "nothing found" on any failure. A game with no match is
//! remembered for a week, a failed connection for a day.
//!
//! Everything lands in %LOCALAPPDATA%\dlss5-autopilot\art\<key>\, one
//! folder per game folder, so two games never share an image.
#![allow(clippy::result_large_err)] // PyErr is a whole Python exception: class, text, chain

mod normtab;

use std::fs;
use std::io::Read;
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex, OnceLock};
use std::time::{SystemTime, UNIX_EPOCH};

use dlss5_core::py::err::{PyErr, PyResult};
use dlss5_core::py::int::PyInt;
use dlss5_core::py::json::{self as pyjson, Dict, LoadErr, J};
use dlss5_core::py::{self, fs as pyfs, path as pypath, text as pytext};
use dlss5_net::fetch::{Fetcher, Request};
use regex::Regex;

pub const KINDS: [&str; 3] = ["cover", "hero", "logo"];
pub const MAX_BYTES: usize = 8 * 1024 * 1024;
pub const MISS_TTL: i64 = 7 * 24 * 3600; // no match: ask again in a week
pub const FAIL_TTL: i64 = 24 * 3600; // no connection: ask again tomorrow
pub const TIMEOUT: f64 = 15.0;
pub const PREF: &str = "online_art";

pub const STEAM_SEARCH: &str = "https://store.steampowered.com/api/storesearch/?term={term}&l=english&cc=US";
const FASTLY: &str = "https://shared.fastly.steamstatic.com/store_item_assets/steam/apps/{appid}/";
const CLOUDFLARE: &str = "https://cdn.cloudflare.steamstatic.com/steam/apps/{appid}/";
pub const STEAM_ITEMS: &str = "https://api.steampowered.com/IStoreBrowseService/GetItems/v1/?input_json={q}";

/// Epic's keyImages type -> what it is here. DieselGameBoxTall is the
/// 1200x1600 library cover, DieselGameBox the 2560x1440 key art.
pub const EPIC_TYPES: [(&str, &[&str]); 3] = [
    ("cover", &["DieselGameBoxTall", "OfferImageTall", "DieselStoreFrontTall"]),
    ("hero", &["DieselGameBox", "DieselGameBoxWide", "OfferImageWide"]),
    ("logo", &["DieselGameBoxLogo"]),
];

/// A game as the library hands it over: name, str(folder), source.
#[derive(Clone, Debug, Default)]
pub struct Game {
    pub name: String,
    pub folder: String,
    pub source: String,
}

// ---------------------------------------------------------------- settings

static ROOT: Mutex<Option<PathBuf>> = Mutex::new(None);
static EPIC: Mutex<Option<PathBuf>> = Mutex::new(None);

/// ROOT: prefs.FILE.parent / "art"
pub fn root() -> PathBuf {
    if let Some(p) = ROOT.lock().unwrap().clone() {
        return p;
    }
    dlss5_prefs::default_file().parent().map(Path::to_path_buf).unwrap_or_default().join("art")
}

pub fn set_root(p: Option<PathBuf>) {
    *ROOT.lock().unwrap() = p;
}

/// EPIC_DATA: %PROGRAMDATA%\Epic\EpicGamesLauncher\Data
pub fn epic_data() -> PathBuf {
    if let Some(p) = EPIC.lock().unwrap().clone() {
        return p;
    }
    let base = std::env::var("PROGRAMDATA").unwrap_or_else(|_| r"C:\ProgramData".into());
    PathBuf::from(pypath::pjoin_all(&base, &["Epic", "EpicGamesLauncher", "Data"]))
}

pub fn set_epic_data(p: Option<PathBuf>) {
    *EPIC.lock().unwrap() = p;
}

/// log.write(text) (the diff captures it with dlss5-core's log::capture)
fn log(text: &str) {
    dlss5_core::log::write(text, "info");
}

fn now() -> f64 {
    SystemTime::now().duration_since(UNIX_EPOCH).map(|d| d.as_secs_f64()).unwrap_or(0.0)
}

fn pref() -> PyResult<J> {
    dlss5_prefs::get(PREF, J::Null).map_err(|c| PyErr::new(c, ""))
}

/// Only after the person said yes. The privacy policy under which the exe
/// is signed promises nothing leaves the PC unless asked for, and a store
/// search carries the game's name - so there is no default of on.
pub fn online() -> PyResult<bool> {
    Ok(matches!(pref()?, J::Bool(true)))
}

/// Never asked (or a settings file from before the question existed).
/// `not in (True, False)` is ==, so 1 and 0.0 count as answered.
pub fn undecided() -> PyResult<bool> {
    let v = pref()?;
    Ok(!(pyjson::py_eq(&v, &J::Bool(true)) || pyjson::py_eq(&v, &J::Bool(false))))
}

// ---------------------------------------------------------------- Python pieces

// ---------------------------------------------------------------- the cache

pub use dlss5_core::py::json::int_of;
pub use dlss5_core::py::path::{normcase, splitext};

pub fn norm_path(folder: &str) -> String {
    pypath::normcase(&folder.replace('/', "\\")).trim_end_matches('\\').to_string()
}

/// One folder name per game folder; case and slash direction do not matter.
pub fn key(folder: &str) -> String {
    dlss5_core::py::hashlib::sha1_hexdigest(norm_path(folder).as_bytes())[..20].to_string()
}

pub fn dir_of(game: &Game) -> PathBuf {
    root().join(key(&game.folder))
}

/// The suffix the bytes really are, or None: a captive portal's HTML page
/// answered with 200 must never be kept as a cover.
pub fn image_ext(data: &[u8]) -> Option<&'static str> {
    if data.starts_with(b"\xff\xd8\xff") {
        return Some(".jpg");
    }
    if data.starts_with(b"\x89PNG\r\n\x1a\n") {
        return Some(".png");
    }
    if data.starts_with(b"BM") && data.len() > 26 {
        return Some(".bmp");
    }
    None
}

/// kind -> file, in the order a dict built from os.listdir has them.
pub fn files(d: &Path, prefix: &str) -> Vec<(String, PathBuf)> {
    let mut out: Vec<(String, PathBuf)> = Vec::new();
    let Ok(names) = py::os::listdir(d) else { return out };
    for p in names {
        let n = py::name(&p);
        let (stem, ext) = pypath::splitext(&n);
        if [".jpg", ".png", ".bmp"].contains(&ext.to_lowercase().as_str()) && stem.starts_with(prefix) {
            let kind = &stem[prefix.len()..];
            if KINDS.contains(&kind) {
                let v = d.join(&n);
                match out.iter_mut().find(|(k, _)| k == kind) {
                    Some(slot) => slot.1 = v,
                    None => out.push((kind.to_string(), v)),
                }
            }
        }
    }
    out
}

fn has(v: &[(String, PathBuf)], kind: &str) -> bool {
    v.iter().any(|(k, _)| k == kind)
}

/// Pictures the person chose for this game.
pub fn user(game: &Game) -> Vec<(String, PathBuf)> {
    files(&dir_of(game), "user-")
}

/// Pictures downloaded for this game.
pub fn got(game: &Game) -> Vec<(String, PathBuf)> {
    files(&dir_of(game), "got-")
}

pub fn meta(game: &Game) -> PyResult<Dict> {
    let p = dir_of(game).join("meta.json");
    let text = match py::os::read_text_py(&p) {
        Ok(t) => t,
        Err(e) if e.isa("OSError") || e.isa("ValueError") => return Ok(Dict::new()),
        Err(e) => return Err(e),
    };
    // FIXED (covers-deep): a meta.json nested too deep is unreadable like
    // any JSON error; core/ let RecursionError out of pending() and lookup().
    match pyjson::loads(&text) {
        Ok(J::Dict(d)) => Ok(d),
        Ok(_) | Err(LoadErr::Value) | Err(LoadErr::Recursion) => Ok(Dict::new()),
    }
}

pub fn write_meta(game: &Game, data: Vec<(&str, J)>) {
    let d = dir_of(game);
    if pyfs::mkdirs(&d.to_string_lossy()).is_err() {
        return;
    }
    let mut m = Dict::new();
    for (k, v) in data {
        m.set(J::s(k), v);
    }
    m.set(J::s("name"), J::s(&game.name));
    m.set(J::s("folder"), J::s(&game.folder));
    if let Ok(text) = pyjson::dumps(&J::Dict(m), None, true) {
        let _ = py::os::write_text_py(&d.join("meta.json"), &text);
    }
}

pub fn store(game: &Game, prefix: &str, kind: &str, data: &[u8]) -> PyResult<Option<PathBuf>> {
    let Some(ext) = image_ext(data) else { return Ok(None) };
    if data.is_empty() || data.len() > MAX_BYTES {
        return Ok(None);
    }
    if prefix == "got-" && !online()? {
        // a download that finished after the switch went off is not kept
        return Ok(None);
    }
    let d = dir_of(game);
    let r = (|| -> PyResult<PathBuf> {
        pyfs::mkdirs(&d.to_string_lossy())?;
        let tmp = d.join(format!("{prefix}{kind}.part"));
        py::os::write_bytes(&tmp, data).map_err(|e| PyErr::io(&e, Some(&tmp)))?;
        for (_, old) in files(&d, prefix) {
            if py::stem(&old) == format!("{prefix}{kind}") {
                pyfs::unlink_missing_ok(&old).map_err(|e| PyErr::io(&e, Some(&old)))?;
            }
        }
        let dest = d.join(format!("{prefix}{kind}{ext}"));
        pyfs::replace_io(&tmp, &dest).map_err(|e| PyErr::io(&e, Some(&tmp)))?;
        Ok(dest)
    })();
    match r {
        Ok(p) => Ok(Some(p)),
        Err(e) if e.isa("OSError") => Ok(None),
        Err(e) => Err(e),
    }
}

/// `now - miss < ttl` with Python's int/float arithmetic.
fn fresh(now: f64, miss: &J, ttl: &J) -> PyResult<bool> {
    let m = match miss {
        J::Bool(b) => *b as i64 as f64,
        // FIXED (covers-overflow): a miss too large for a float is no
        // usable record (the lookup runs); core/ raised OverflowError out of
        // pending() and lookup(), whose docstring says it never raises.
        J::Int(i) => match i.to_f64() {
            Some(f) => f,
            None => return Ok(false),
        },
        J::Float(f) => *f,
        _ => return Ok(false),
    };
    let d = now - m;
    Ok(match ttl {
        J::Bool(b) => d < *b as i64 as f64,
        J::Int(i) => pyjson::cmp_int_float(i, d) == Some(std::cmp::Ordering::Greater),
        J::Float(f) => d < *f,
        _ => false,
    })
}

/// Should an online lookup run for this game? Never when the setting is
/// off, when a cover is already here, or while a recorded miss is fresh -
/// unless the game has been renamed since, which is a different question.
pub fn pending(game: &Game, at: Option<f64>) -> PyResult<bool> {
    if !online()? {
        return Ok(false);
    }
    if has(&user(game), "cover") || has(&got(game), "cover") {
        return Ok(false);
    }
    let m = meta(game)?;
    let isnum = |v: Option<&J>| matches!(v, Some(J::Int(_) | J::Float(_) | J::Bool(_)));
    let miss = m.get_str("miss");
    let same_name = m.get_str("name").map(|v| pyjson::py_eq(v, &J::s(&game.name))).unwrap_or(false);
    if isnum(miss) && same_name {
        let ttl = match m.get_str("ttl") {
            t @ Some(_) if isnum(t) => t.unwrap().clone(),
            _ => J::Int(PyInt::from_i64(MISS_TTL)),
        };
        if fresh(at.unwrap_or_else(now), miss.unwrap(), &ttl)? {
            return Ok(false);
        }
    }
    Ok(true)
}

// ---------------------------------------------------------------- choosing by hand

/// Copy a chosen picture into the cache. "" on success, else what to say.
///
/// The file is copied, never referenced: the original is in Downloads or
/// on a stick and moves. `readable(path)` is the decoder's own verdict
/// (GDI+), so a file with a JPEG header Windows cannot draw is refused too.
pub fn set_user(game: &Game, kind: &str, src: &str, readable: Option<&dyn Fn(&Path) -> bool>) -> PyResult<String> {
    if !KINDS.contains(&kind) {
        return Ok(format!("unknown picture kind: {kind}"));
    }
    let size = match fs::metadata(src) {
        Ok(m) => m.len(),
        Err(_) => return Ok("That file could not be read.".into()),
    };
    if size > MAX_BYTES as u64 {
        return Ok(format!("That picture is larger than {} MB.", MAX_BYTES / (1024 * 1024)));
    }
    let mut data = Vec::new();
    let read = fs::File::open(src).and_then(|f| f.take(MAX_BYTES as u64 + 1).read_to_end(&mut data));
    if read.is_err() {
        return Ok("That file could not be read.".into());
    }
    if image_ext(&data).is_none() {
        return Ok("That is not a JPEG, PNG or BMP picture.".into());
    }
    let Some(dest) = store(game, "user-", kind, &data)? else {
        return Ok("The picture could not be saved in the tool's cache.".into());
    };
    if let Some(f) = readable {
        if !f(&dest) {
            pyfs::unlink_missing_ok(&dest).map_err(|e| PyErr::io(&e, Some(&dest)))?;
            return Ok("Windows could not read that picture.".into());
        }
    }
    Ok(String::new())
}

pub fn reset_user(game: &Game) {
    for (_, p) in user(game) {
        let _ = pyfs::unlink_io(&p);
    }
}

// ---------------------------------------------------------------- Xbox, local only

/// A manifest's image path, or its largest scale-qualified variant
/// (StoreLogo.png is shipped as StoreLogo.scale-100.png and friends).
pub fn xbox_file(folder: &str, rel: &str) -> Option<String> {
    let rel = rel.replace('/', "\\");
    let rel = rel.trim_start_matches('\\');
    if rel.is_empty() || rel.split('\\').any(|x| x == "..") {
        return None;
    }
    // FIXED (covers-drive): a manifest path with a drive (C:\Windows\x.png,
    // or drive-relative C:x.png) resolved outside the game folder; core/
    // refused only "..". ntpath.splitdrive takes any character before ':'.
    if rel.chars().nth(1) == Some(':') {
        return None;
    }
    let p = pypath::pjoin(folder, rel);
    if py::os::is_file(Path::new(&p)) {
        return Some(p);
    }
    let (stem, ext) = pypath::splitext(&pypath::name(&p));
    let parent = pypath::parent(&pypath::pathlib_str(&p));
    let names = py::os::listdir(Path::new(&parent)).ok()?;
    let (mut best, mut size): (Option<String>, i64) = (None, -1);
    let want = stem.to_lowercase() + ".";
    for n in names {
        let n = py::name(&n);
        let (s, e) = pypath::splitext(&n);
        if e.to_lowercase() == ext.to_lowercase() && s.to_lowercase().starts_with(&want) {
            let q = pypath::pjoin(&parent, &n);
            let z = fs::metadata(&q).ok()?.len() as i64;
            if z > size {
                best = Some(q);
                size = z;
            }
        }
    }
    best
}

fn re_attr() -> &'static Regex {
    static R: OnceLock<Regex> = OnceLock::new();
    R.get_or_init(|| {
        let s = py::chars::SPACE_CLASS;
        Regex::new(&format!(r#"([A-Za-z0-9]+)[{s}]*=[{s}]*"([^"]*)""#)).unwrap()
    })
}

fn re_logo() -> &'static Regex {
    static R: OnceLock<Regex> = OnceLock::new();
    R.get_or_init(|| {
        let s = py::chars::SPACE_CLASS;
        Regex::new(&format!(r"<Logo>[{s}]*([^<]+?)[{s}]*</Logo>")).unwrap()
    })
}

/// Cover and hero from MicrosoftGame.config / AppxManifest.xml, if any.
pub fn xbox(folder: &str) -> Vec<(String, String)> {
    let folder = pypath::pathlib_str(folder);
    let mut out: Vec<(String, String)> = Vec::new();
    for name in ["MicrosoftGame.config", "appxmanifest.xml"] {
        let f = pypath::pjoin(&folder, name);
        let fp = Path::new(&f);
        let Ok(md) = fs::metadata(fp) else { continue };
        if !md.is_file() || md.len() > 2 * 1024 * 1024 {
            continue;
        }
        let Ok(text) = py::os::read_text_replace(fp) else { continue };
        let mut attrs: Vec<(String, String)> = Vec::new();
        for c in re_attr().captures_iter(&text) {
            let k = c[1].to_lowercase();
            let v = c[2].to_string();
            match attrs.iter_mut().find(|(a, _)| *a == k) {
                Some(slot) => slot.1 = v,
                None => attrs.push((k, v)),
            }
        }
        let a = |k: &str| attrs.iter().find(|(x, _)| x == k).map(|(_, v)| v.clone());
        let logo = re_logo().captures(&text).map(|c| c[1].to_string());
        let cover = [a("square480x480logo"), a("square310x310logo"), a("square150x150logo"), a("storelogo"), logo];
        let hero = [a("splashscreenimage"), a("image")];
        for (kind, names) in [("cover", &cover[..]), ("hero", &hero[..])] {
            for rel in names {
                let p = match rel {
                    Some(r) if !r.is_empty() => xbox_file(&folder, r),
                    _ => None,
                };
                if let Some(p) = p {
                    if !out.iter().any(|(k, _)| k == kind) {
                        out.push((kind.to_string(), p));
                    }
                }
            }
        }
        if !out.is_empty() {
            break;
        }
    }
    out
}

// ---------------------------------------------------------------- Epic

/// catcache.bin is base64 of a JSON list of catalog items; id -> item.
pub fn parse_catcache(raw: &[u8]) -> PyResult<Dict> {
    let ws = |c: &u8| b" \t\n\r\x0b\x0c".contains(c);
    let start = raw.iter().position(|c| !ws(c)).unwrap_or(raw.len());
    let end = raw.iter().rposition(|c| !ws(c)).map(|i| i + 1).unwrap_or(start);
    let Some(dec) = pytext::a2b_base64(&raw[start..end.max(start)]) else { return Ok(Dict::new()) };
    let items = match pyjson::loads_bytes(&dec) {
        Ok(J::List(l)) => l,
        // FIXED (covers-deep): nested too deep is no catalog, like bad JSON
        Ok(_) | Err(LoadErr::Value) | Err(LoadErr::Recursion) => return Ok(Dict::new()),
    };
    let mut out = Dict::new();
    for it in items {
        if let J::Dict(d) = &it {
            if let Some(J::Str(id)) = d.get_str("id") {
                out.set(J::s(id), it.clone());
            }
        }
    }
    Ok(out)
}

type CatCache = Option<(f64, u64, Arc<Dict>)>;
static CATALOG: Mutex<CatCache> = Mutex::new(None);

/// Forget the cached catalog (the diff starts every question afresh).
pub fn reset_catalog() {
    *CATALOG.lock().unwrap() = None;
}

pub fn catalog_items() -> PyResult<Arc<Dict>> {
    let f = epic_data().join("Catalog").join("catcache.bin");
    let Ok(md) = fs::metadata(&f) else { return Ok(Arc::new(Dict::new())) };
    let size = md.len();
    if size > 64 * 1024 * 1024 {
        return Ok(Arc::new(Dict::new()));
    }
    let Ok(mt) = py::os::mtime(&f) else { return Ok(Arc::new(Dict::new())) };
    if let Some((m, s, items)) = &*CATALOG.lock().unwrap() {
        if *m == mt && *s == size {
            return Ok(items.clone());
        }
    }
    let Ok(raw) = fs::read(&f) else { return Ok(Arc::new(Dict::new())) };
    let items = Arc::new(parse_catcache(&raw)?);
    *CATALOG.lock().unwrap() = Some((mt, size, items.clone()));
    Ok(items)
}

/// The Epic manifest that installed this folder.
pub fn epic_manifest(folder: &str, manifests: Option<&Path>) -> PyResult<Option<J>> {
    let want = norm_path(folder);
    let man = manifests.map(Path::to_path_buf).unwrap_or_else(|| epic_data().join("Manifests"));
    for it in pypath::glob(&man, "*.item") {
        let Ok(text) = py::os::read_text_replace(&it) else { continue };
        let d = match pyjson::loads(&text) {
            Ok(d) => d,
            // FIXED (covers-deep): a .item nested too deep is skipped
            Err(LoadErr::Value) | Err(LoadErr::Recursion) => continue,
        };
        if let J::Dict(m) = &d {
            if let Some(loc) = m.get_str("InstallLocation") {
                if loc.truthy() && norm_path(&pyjson::py_str(loc)) == want {
                    return Ok(Some(d));
                }
            }
        }
    }
    Ok(None)
}

/// kind -> image URL for the manifest's catalog item (main game second).
pub fn epic_urls(manifest: &J, catalog: &Dict) -> PyResult<Vec<(String, String)>> {
    let mut out: Vec<(String, String)> = Vec::new();
    for (id_key, ns_key) in [("CatalogItemId", "CatalogNamespace"), ("MainGameCatalogItemId", "MainGameCatalogNamespace")] {
        let id = match pyjson::jget(manifest, id_key)? {
            Some(v) if v.truthy() => v.clone(),
            _ => J::s(""),
        };
        if !pyjson::hashable(&id) {
            return Err(PyErr::new("TypeError", format!("unhashable type: '{}'", J::type_name(&id))));
        }
        let Some(item) = catalog.get(&id) else { continue };
        if !item.truthy() {
            continue;
        }
        let ns = pyjson::jget(manifest, ns_key)?;
        if let Some(ns) = ns.filter(|v| v.truthy()) {
            if let Some(n) = pyjson::jget(item, "namespace")?.filter(|v| v.truthy()) {
                if !pyjson::py_eq(n, ns) {
                    continue;
                }
            }
        }
        let images: Vec<J> = match pyjson::jget(item, "keyImages")? {
            Some(v) if v.truthy() => pyjson::iter_j(v)?.into_iter().filter(|k| matches!(k, J::Dict(_))).collect(),
            _ => Vec::new(),
        };
        for (kind, types) in EPIC_TYPES {
            if out.iter().any(|(k, _)| k == kind) {
                continue;
            }
            for t in types {
                let hit = images.iter().find_map(|k| {
                    let J::Dict(d) = k else { return None };
                    let ty = d.get_str("type").cloned().unwrap_or(J::Null);
                    let url = d.get_str("url").cloned().unwrap_or(J::s(""));
                    (pyjson::py_eq(&ty, &J::s(t)) && pyjson::py_str(&url).starts_with("https://"))
                        .then(|| d.get_str("url").cloned().unwrap_or(J::Null))
                });
                if let Some(h) = hit.filter(|h| h.truthy()) {
                    out.push((kind.to_string(), pyjson::py_str(&h)));
                    break;
                }
            }
        }
    }
    Ok(out)
}

// ---------------------------------------------------------------- Steam store, by name

const SYMBOLS: [char; 4] = ['\u{2122}', '\u{00ae}', '\u{00a9}', '\u{2120}'];
const APOSTROPHES: [char; 6] = ['\'', '`', '\u{2018}', '\u{2019}', '\u{02bc}', '\u{00b4}'];

fn re_nonword() -> &'static Regex {
    static R: OnceLock<Regex> = OnceLock::new();
    R.get_or_init(|| Regex::new(r"[^0-9a-z]+").unwrap())
}

fn re_edition() -> &'static Regex {
    static R: OnceLock<Regex> = OnceLock::new();
    R.get_or_init(|| {
        Regex::new(
            r"(?:\s+the)?\s+(?:(?:complete|definitive|enhanced|deluxe|digital deluxe|standard|ultimate|gold|premium|special|anniversary|collectors|legendary|game of the year|goty)\s+edition|directors cut|goty)$",
        )
        .unwrap()
    })
}

/// Words that make a store result something other than the game itself.
fn re_addon() -> &'static Regex {
    static R: OnceLock<Regex> = OnceLock::new();
    R.get_or_init(|| {
        Regex::new(
            r"\b(?:dlc|soundtrack|ost|pack|bundle|upgrade|demo|season pass|expansion|skin|skins|costume|artbook|art book|supply drop|episode|chapter|trial|benchmark|playtest|dedicated server|sdk|wallpapers?|prelude|mask|cosmetic)\b",
        )
        .unwrap()
    })
}

/// Lower-case words: no trademark signs, accents, apostrophes or punctuation.
pub fn norm(name: &str) -> String {
    let mut s = String::with_capacity(name.len());
    for c in name.chars() {
        if SYMBOLS.contains(&c) || APOSTROPHES.contains(&c) {
            continue;
        }
        if c.is_ascii() {
            s.push(c.to_ascii_lowercase());
            continue;
        }
        match normtab::NORM.binary_search_by_key(&(c as u32), |r| r.0) {
            Ok(i) => s.push_str(normtab::NORM[i].1),
            Err(_) => s.push(' '),
        }
    }
    let s = s.replace('&', " and ");
    let s = re_nonword().replace_all(&s, " ");
    s.split_whitespace().collect::<Vec<_>>().join(" ")
}

/// 'grand theft auto iv the complete edition' -> 'grand theft auto iv'.
pub fn strip_edition(n: &str) -> String {
    py::strip(&re_edition().replace_all(n, "")).to_string()
}

/// The store result that IS this game, or None. A wrong cover is worse
/// than none, so only three shapes are accepted:
///   1. the same name, once symbols and punctuation are gone;
///   2. the same name once an edition suffix is dropped from either side;
///   3. the name plus a ':' subtitle ('DEATH STRANDING 2: ON THE BEACH'), for
///      a name of two words or more, when exactly one such result exists
///      and its subtitle is not a DLC, a soundtrack or a pack.
///
/// A sequel ('The Division 2' for 'The Division') matches none of them.
pub fn match_(name: &str, items: &J) -> PyResult<Option<PyInt>> {
    let g = norm(name);
    let gs = strip_edition(&g);
    if gs.is_empty() {
        return Ok(None);
    }
    let mut apps: Vec<(PyInt, String)> = Vec::new();
    let list = if items.truthy() { pyjson::iter_j(items)? } else { Vec::new() };
    for it in &list {
        let J::Dict(d) = it else { continue };
        let ty = d.get_str("type").cloned().unwrap_or(J::s("app"));
        if !pyjson::py_eq(&ty, &J::s("app")) {
            continue;
        }
        let aid = match pyjson::int_of(d.get_str("id").unwrap_or(&J::Null)) {
            Ok(a) => a,
            // FIXED (covers-overflow): an id of 1e400 (inf) is skipped like
            // any id that is not a number; core/ raised OverflowError.
            Err(e) if e.cls == "TypeError" || e.cls == "ValueError" || e.cls == "OverflowError" => continue,
            Err(e) => return Err(e),
        };
        let raw = match d.get_str("name") {
            Some(v) if v.truthy() => pyjson::py_str(v),
            _ => String::new(),
        };
        if aid.cmp_i64(0) == std::cmp::Ordering::Greater && !raw.is_empty() {
            apps.push((aid, raw));
        }
    }
    for (aid, raw) in &apps {
        if norm(raw) == g {
            return Ok(Some(aid.clone()));
        }
    }
    for (aid, raw) in &apps {
        let n = norm(raw);
        if strip_edition(&n) == gs && !re_addon().is_match(&n) {
            return Ok(Some(aid.clone()));
        }
    }
    let mut subs = Vec::new();
    if gs.split_whitespace().count() >= 2 {
        for (aid, raw) in &apps {
            let Some((head, tail)) = raw.split_once(':') else { continue };
            let t = norm(tail);
            if strip_edition(&norm(head)) == gs && !t.is_empty() && !re_addon().is_match(&t) {
                subs.push(aid.clone());
            }
        }
    }
    Ok(if subs.len() == 1 { subs.pop() } else { None })
}

fn re_asset() -> &'static Regex {
    static R: OnceLock<Regex> = OnceLock::new();
    R.get_or_init(|| Regex::new(r"^(?:[0-9a-f]{40}/)?[A-Za-z0-9_.-]+\.(?:jpg|png)$").unwrap())
}

/// re.match with a `$` that also matches before one trailing newline.
fn asset_name(v: &str) -> bool {
    re_asset().is_match(v) || v.strip_suffix('\n').is_some_and(|w| re_asset().is_match(w))
}

/// Where Steam's CDN keeps an app's library pictures, best first.
///
/// Apps published since 2024 keep them under a hash folder
/// (.../3280350/9b52.../library_capsule_2x.jpg) and the plain path is a 404
/// - DEATH STRANDING 2 was - so the store's own asset list comes first when
///   there is one, and the plain paths older apps use after it.
pub fn steam_urls(appid: &J, assets: Option<&J>) -> PyResult<Vec<(&'static str, Vec<String>)>> {
    let a = pyjson::int_of(appid)?.to_string();
    let mut cover = Vec::new();
    let mut hero = Vec::new();
    let mut logo = Vec::new();
    let assets = assets.filter(|v| v.truthy());
    let fmt = match assets {
        None => String::new(),
        Some(v) => match pyjson::jget(v, "asset_url_format")? {
            Some(f) if f.truthy() => pyjson::py_str(f),
            _ => String::new(),
        },
    };
    if fmt.starts_with(&format!("steam/apps/{a}/${{FILENAME}}")) {
        let assets = assets.unwrap();
        for (kind, names) in [("cover", &["library_capsule_2x", "library_capsule"][..]), ("hero", &["library_hero"][..]), ("logo", &["library_logo"][..])] {
            for n in names {
                let v = match pyjson::jget(assets, n)? {
                    Some(x) if x.truthy() => pyjson::py_str(x),
                    _ => String::new(),
                };
                if asset_name(&v) {
                    let u = format!("https://shared.fastly.steamstatic.com/store_item_assets/{}", fmt.replace("${FILENAME}", &v));
                    match kind {
                        "cover" => cover.push(u),
                        "hero" => hero.push(u),
                        _ => logo.push(u),
                    }
                }
            }
        }
    }
    let fastly = FASTLY.replace("{appid}", &a);
    let cf = CLOUDFLARE.replace("{appid}", &a);
    cover.extend([format!("{fastly}library_600x900_2x.jpg"), format!("{fastly}library_600x900.jpg"), format!("{cf}library_600x900.jpg")]);
    hero.extend([format!("{fastly}library_hero.jpg"), format!("{cf}library_hero.jpg")]);
    logo.extend([format!("{fastly}logo.png"), format!("{cf}logo.png")]);
    Ok(vec![("cover", cover), ("hero", hero), ("logo", logo)])
}

/// json.loads(...)[k] / v[k] for a str key, Python's errors.
fn subscript<'a>(v: &'a J, k: &str) -> PyResult<&'a J> {
    match v {
        J::Dict(d) => d.get_str(k).ok_or_else(|| PyErr::new("KeyError", pyjson::str_repr(k))),
        J::Str(_) => Err(PyErr::new("TypeError", "string indices must be integers, not 'str'")),
        J::List(_) => Err(PyErr::new("TypeError", "list indices must be integers or slices, not str")),
        _ => Err(PyErr::new("TypeError", format!("'{}' object is not subscriptable", J::type_name(v)))),
    }
}

/// The store's asset list for an app, or None. Not having it is fine:
/// the plain CDN paths are tried anyway.
pub fn steam_assets(appid: &J, fetch: &dyn Fetcher) -> Result<Option<J>, LErr> {
    let a = pyjson::int_of(appid)?;
    let q = format!(
        r#"{{"ids":[{{"appid":{a}}}],"context":{{"language":"english","country_code":"US"}},"data_request":{{"include_assets":true}}}}"#
    );
    let url = STEAM_ITEMS.replace("{q}", &py::text::quote_from_bytes(q.as_bytes()));
    let caught = |e: &PyErr| ["ValueError", "KeyError", "TypeError", "AttributeError", "IndexError"].iter().any(|c| e.isa(c));
    let body = match get(&url, 2 * 1024 * 1024, fetch) {
        Ok(b) => b,
        Err(LErr::Offline(_)) => return Ok(None),
        Err(LErr::Py(e)) if caught(&e) => return Ok(None),
        Err(e) => return Err(e),
    };
    let r = (|| -> PyResult<Option<J>> {
        let Some(body) = body.filter(|b| !b.is_empty()) else { return Ok(None) };
        let text = py::text::decode_utf8(&body)?;
        let v = match pyjson::loads(&text) {
            Ok(v) => v,
            Err(LoadErr::Value) => return Err(PyErr::new("JSONDecodeError", "")),
            Err(LoadErr::Recursion) => return Err(pyjson::recursion_err(&text)),
        };
        let items = subscript(subscript(&v, "response")?, "store_items")?;
        if !items.truthy() {
            return Ok(None);
        }
        let first = match items {
            J::List(l) => l[0].clone(),
            J::Dict(_) => return Err(PyErr::new("KeyError", "0")),
            J::Str(s) => J::s(&s.chars().next().unwrap().to_string()),
            _ => return Err(PyErr::new("TypeError", format!("'{}' object is not subscriptable", J::type_name(items)))),
        };
        let J::Dict(d) = &first else { return Ok(None) };
        Ok(match d.get_str("assets") {
            Some(x @ J::Dict(_)) => Some(x.clone()),
            _ => None,
        })
    })();
    match r {
        Ok(v) => Ok(v),
        Err(e) if caught(&e) => Ok(None),
        Err(e) => Err(LErr::Py(e)),
    }
}

// ---------------------------------------------------------------- the network

/// What a request can end in besides an answer.
#[derive(Debug)]
pub enum LErr {
    /// The online setting was switched off while a lookup was running.
    Off,
    /// The request did not get an answer (as opposed to a 404); str(e).
    Offline(String),
    /// Anything else Python would raise.
    Py(PyErr),
}

impl From<PyErr> for LErr {
    fn from(e: PyErr) -> Self {
        LErr::Py(e)
    }
}

fn ua() -> Vec<(String, String)> {
    dlss5_net::sources::UA.iter().map(|(k, v)| (k.to_string(), v.to_string())).collect()
}

/// The body, None for a clean 'not there' or an oversized answer; Offline
/// when the connection itself failed. One try, a short timeout.
pub fn get(url: &str, limit: usize, fetch: &dyn Fetcher) -> Result<Option<Vec<u8>>, LErr> {
    // Asked before every request, not once per lookup: a lookup takes
    // several (search, asset list, three pictures), and "off" means off
    // from the moment it is switched, not after the one already running.
    if !online()? {
        return Err(LErr::Off);
    }
    let req = Request::new("GET", url, &ua(), TIMEOUT)?;
    let mut r = match fetch.urlopen(&req) {
        Ok(r) => r,
        Err(e) if e.isa("HTTPError") => {
            let c = e.code.unwrap_or(0);
            if dlss5_net::net::RETRY_CODES.contains(&c) || c == 403 || c == 429 {
                return Err(LErr::Offline(e.msg));
            }
            return Ok(None);
        }
        Err(e) => return Err(LErr::Offline(e.msg)),
    };
    let cl = r.header("Content-Length").filter(|h| !h.is_empty());
    let n = match cl {
        None => PyInt::zero(),
        Some(h) => PyInt::parse_str(&h).map_err(|_| {
            LErr::Offline(format!("invalid literal for int() with base 10: {}", pyjson::str_repr(&h)))
        })?,
    };
    if n.cmp_i64(limit as i64) == std::cmp::Ordering::Greater {
        return Ok(None);
    }
    let data = r.read(limit + 1).map_err(|e| LErr::Offline(e.msg))?;
    Ok(if data.len() > limit { None } else { Some(data) })
}

fn image(game: &Game, kind: &str, urls: &[String], fetch: &dyn Fetcher) -> Result<bool, LErr> {
    for u in urls {
        if let Some(data) = get(u, MAX_BYTES, fetch)? {
            if !data.is_empty() && image_ext(&data).is_some() && store(game, "got-", kind, &data)?.is_some() {
                return Ok(true);
            }
        }
    }
    Ok(false)
}

fn cut(s: &str, n: usize) -> String {
    s.chars().take(n).collect()
}

/// Go online for this game's pictures. True when anything new was saved.
///
/// Every failure is a recorded miss the UI does not hear about. Callers
/// run this on a worker; `pending` decides whether to call at all, and it
/// is checked again here so a setting switched off in between holds.
/// `appid` J::Null is Python's None.
pub fn lookup(game: &Game, appid: &J, fetch: &dyn Fetcher) -> PyResult<bool> {
    if !pending(game, None)? {
        return Ok(false);
    }
    let mut have: Vec<String> = got(game).into_iter().map(|(k, _)| k).collect();
    let before = have.clone();
    let mut source = String::new();
    let r = (|| -> Result<(), LErr> {
        if game.source.to_lowercase() == "epic" {
            let m = epic_manifest(&game.folder, None)?;
            let urls = match &m {
                Some(m) => epic_urls(m, &*catalog_items()?)?,
                None => Vec::new(),
            };
            for (kind, u) in urls {
                if !have.contains(&kind) && image(game, &kind, &[u], fetch)? {
                    have.push(kind);
                }
            }
            if have.iter().any(|k| k == "cover") {
                source = "epic".into();
            }
        }
        if !have.iter().any(|k| k == "cover") {
            let mut aid = appid.clone();
            if matches!(aid, J::Null) {
                let cleaned: String = game.name.chars().filter(|c| !SYMBOLS.contains(c)).collect();
                let words: Vec<&str> = cleaned.split(py::isspace).filter(|w| !w.is_empty()).collect();
                let term = py::text::quote_from_bytes(words.join(" ").as_bytes());
                let body = if term.is_empty() {
                    None
                } else {
                    get(&STEAM_SEARCH.replace("{term}", &term), 2 * 1024 * 1024, fetch)?
                };
                let items = match body.filter(|b| !b.is_empty()) {
                    None => J::List(Vec::new()),
                    Some(b) => match py::text::decode_utf8(&b).ok().map(|t| (pyjson::loads(&t), t)) {
                        None | Some((Err(LoadErr::Value), _)) => J::List(Vec::new()),
                        Some((Err(LoadErr::Recursion), t)) => return Err(LErr::Py(pyjson::recursion_err(&t))),
                        Some((Ok(J::Dict(d)), _)) => d.get_str("items").cloned().unwrap_or(J::Null),
                        Some((Ok(_), _)) => J::List(Vec::new()),
                    },
                };
                aid = match match_(&game.name, &items)? {
                    Some(a) => J::Int(a),
                    None => J::Null,
                };
            }
            if aid.truthy() {
                let assets = steam_assets(&aid, fetch)?;
                for (kind, urls) in steam_urls(&aid, assets.as_ref())? {
                    if !have.iter().any(|k| k == kind) && image(game, kind, &urls, fetch)? {
                        have.push(kind.to_string());
                    }
                }
                if have.iter().any(|k| k == "cover") {
                    source = format!("steam {}", pyjson::py_str(&aid));
                }
            }
        }
        Ok(())
    })();
    let changed = |have: &Vec<String>| {
        let mut a = have.clone();
        let mut b = before.clone();
        a.sort();
        b.sort();
        a != b
    };
    match r {
        Ok(()) => {}
        Err(LErr::Off) => {
            // not a miss: nothing is recorded, so switching it back on asks again
            log(&format!("art: {}: online lookup switched off part way; stopped", game.name));
            return Ok(changed(&have));
        }
        Err(LErr::Offline(m)) => {
            log(&format!("art: {}: no answer ({}); asking again tomorrow", game.name, cut(&m, 120)));
            write_meta(game, vec![("miss", J::Float(now())), ("ttl", J::Int(PyInt::from_i64(FAIL_TTL)))]);
            return Ok(changed(&have));
        }
        Err(LErr::Py(e)) => {
            log(&format!("art: {}: lookup failed ({}: {})", game.name, e.cls, cut(&e.msg, 120)));
            write_meta(game, vec![("miss", J::Float(now())), ("ttl", J::Int(PyInt::from_i64(FAIL_TTL)))]);
            return Ok(false);
        }
    }
    if !online()? {
        // switched off after the last request: no record written either
        return Ok(changed(&have));
    }
    if !source.is_empty() {
        log(&format!("art: {}: pictures from {}", game.name, source));
        write_meta(game, vec![("source", J::s(&source)), ("when", J::Float(now()))]);
    } else {
        log(&format!("art: {}: no match online; asking again in a week", game.name));
        write_meta(game, vec![("miss", J::Float(now())), ("ttl", J::Int(PyInt::from_i64(MISS_TTL)))]);
    }
    Ok(changed(&have))
}
