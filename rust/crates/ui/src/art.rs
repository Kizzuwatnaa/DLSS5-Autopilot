//! A game's pictures: chosen by hand, Steam's cache, Xbox files, or looked
//! up online (core/ui/art.py).
//!
//! Steam keeps every owned game's library art in appcache/librarycache/
//! <appid>/ (sometimes one hashed folder deeper): the 600x900 cover, the
//! 1920x620 hero, a blurred hero and the transparent logo. The appid comes
//! from the library's appmanifest, matched on the install folder. Games from
//! other stores get theirs through dlss5-covers, and fall back to the
//! executable's own icon, and to a plain tile when there is none.
//!
//! Three calls, by thread:
//!   find(game)    worker only: walks folders, then queues an online lookup
//!                 on the art thread when nothing local has a cover
//!   peek(game)    the UI thread: what `find` last answered, from memory
//!   listen(fn)    fn(folder) is called from the art thread when new
//!                 pictures land; the window turns it into a redraw

use std::collections::{HashMap, HashSet, VecDeque};
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex, OnceLock};

use dlss5_core::py::json::J;
use dlss5_covers as covers;
use dlss5_net::fetch::Fetcher;

use crate::imaging;
use crate::theme::Rgb;

/// What the art layer needs of a game.
#[derive(Clone, Debug, Default)]
pub struct ArtGame {
    pub name: String,
    pub folder: String,
    pub exe: Option<PathBuf>,
    pub source: String,
    /// "game", or another kind (an emulator, a launcher) that is never looked up
    pub kind: String,
}

impl ArtGame {
    fn covers(&self) -> covers::Game {
        covers::Game { name: self.name.clone(), folder: self.folder.clone(), source: self.source.clone() }
    }
}

#[derive(Clone, Debug, Default, PartialEq)]
pub struct Art {
    pub cover: Option<PathBuf>,
    pub hero: Option<PathBuf>,
    pub blur: Option<PathBuf>,
    pub logo: Option<PathBuf>,
    pub exe: Option<PathBuf>,
    pub accent: Option<Rgb>,
    /// a picture was chosen by hand (menus offer the reset)
    pub chosen: bool,
}

type Listener = Arc<dyn Fn(&str) + Send + Sync>;

#[derive(Default)]
struct State {
    appids: Option<Arc<HashMap<String, String>>>,
    found: HashMap<String, Art>,
    jobs: VecDeque<(ArtGame, Option<String>)>,
    asked: HashSet<String>, // asked online this run - never twice (no retry loop)
    running: bool,
    listeners: Vec<Listener>,
    fetcher: Option<Arc<dyn Fetcher>>,
}

fn st() -> std::sync::MutexGuard<'static, State> {
    static S: OnceLock<Mutex<State>> = OnceLock::new();
    S.get_or_init(|| Mutex::new(State::default())).lock().unwrap_or_else(|e| e.into_inner())
}

/// The online lookups go through this fetcher; without one nothing is asked.
pub fn set_fetcher(f: Option<Arc<dyn Fetcher>>) {
    st().fetcher = f;
}

/// installdir (lower) -> appid, over every Steam library on the machine.
fn index() -> Arc<HashMap<String, String>> {
    if let Some(a) = st().appids.clone() {
        return a;
    }
    let mut out = HashMap::new();
    let re_a = regex::Regex::new(r#""appid"\s*"(\d+)""#).ok();
    let re_d = regex::Regex::new(r#""installdir"\s*"([^"]+)""#).ok();
    if let (Ok(Some(root)), Some(ra), Some(rd)) = (dlss5_games::games::steam_root(), re_a, re_d) {
        for lib in dlss5_games::games::steam_libraries(&root).unwrap_or_default() {
            let Ok(rd_) = std::fs::read_dir(Path::new(&lib).join("steamapps")) else { continue };
            for e in rd_.flatten() {
                let n = e.file_name().to_string_lossy().to_string();
                if !(n.starts_with("appmanifest_") && n.ends_with(".acf")) {
                    continue;
                }
                let Ok(b) = std::fs::read(e.path()) else { continue };
                let t = String::from_utf8_lossy(&b);
                if let (Some(a), Some(d)) = (ra.captures(&t), rd.captures(&t)) {
                    out.insert(d[1].to_lowercase(), a[1].to_string());
                }
            }
        }
    }
    let a = Arc::new(out);
    st().appids = Some(a.clone());
    a
}

fn cache_dir() -> Option<PathBuf> {
    let root = dlss5_games::games::steam_root().ok().flatten()?;
    let d = Path::new(&root).join("appcache").join("librarycache");
    d.is_dir().then_some(d)
}

fn pick(folder: &Path, names: &[&str]) -> Option<PathBuf> {
    for n in names {
        let p = folder.join(n);
        if p.is_file() {
            return Some(p);
        }
    }
    let rd = std::fs::read_dir(folder).ok()?;
    for sub in rd.flatten() {
        if sub.path().is_dir() {
            for n in names {
                let p = sub.path().join(n);
                if p.is_file() {
                    return Some(p);
                }
            }
        }
    }
    None
}

pub fn appid(game: &ArtGame) -> Option<String> {
    if game.source.to_lowercase() != "steam" {
        return None;
    }
    let name = Path::new(&game.folder).file_name()?.to_string_lossy().to_lowercase();
    index().get(&name).cloned()
}

/// Where this game's pictures are. Cached; call off the UI thread.
///
/// Per picture, the first that has it: chosen by hand, Steam's own cache,
/// the Xbox folder's files, downloaded earlier. With no cover from any of
/// them the online lookup is queued, and `listen` hears when it lands.
pub fn find(game: &ArtGame) -> Art {
    let key = game.folder.clone();
    if let Some(hit) = st().found.get(&key) {
        return hit.clone();
    }
    let mut art = Art { exe: game.exe.clone(), ..Default::default() };
    let aid = appid(game);
    let mut steam: HashMap<&str, Option<PathBuf>> = HashMap::new();
    if let (Some(a), Some(base)) = (&aid, cache_dir()) {
        let d = base.join(a);
        if d.is_dir() {
            steam.insert("cover", pick(&d, &["library_600x900.jpg", "library_capsule.jpg"]));
            steam.insert("hero", pick(&d, &["library_hero.jpg"]));
            steam.insert("blur", pick(&d, &["library_hero_blur.jpg"]));
            steam.insert("logo", pick(&d, &["logo.png"]));
        }
    }
    let cg = game.covers();
    let as_map = |v: Vec<(String, PathBuf)>| v.into_iter().collect::<HashMap<String, PathBuf>>();
    let mine = as_map(covers::user(&cg));
    let got = as_map(covers::got(&cg));
    let has = |m: &HashMap<String, PathBuf>| m.contains_key("cover");
    let mut xbox: HashMap<String, PathBuf> = HashMap::new();
    if !(has(&mine) || steam.get("cover").is_some_and(|c| c.is_some()) || has(&got)) {
        xbox = covers::xbox(&game.folder).into_iter().map(|(k, v)| (k, PathBuf::from(v))).collect();
    }
    for kind in ["cover", "hero", "logo"] {
        let v = mine
            .get(kind)
            .cloned()
            .or_else(|| steam.get(kind).cloned().flatten())
            .or_else(|| xbox.get(kind).cloned())
            .or_else(|| got.get(kind).cloned());
        match kind {
            "cover" => art.cover = v,
            "hero" => art.hero = v,
            _ => art.logo = v,
        }
    }
    art.chosen = !mine.is_empty();
    // Steam's blurred copy belongs to Steam's hero, not to one chosen by hand
    if art.hero.is_some() && art.hero == steam.get("hero").cloned().flatten() {
        art.blur = steam.get("blur").cloned().flatten();
    }
    if let Some(c) = &art.cover {
        art.accent = imaging::accent(imaging::picture(c, 24, 36, Rgb(0, 0, 0), true, 0.5, 0).as_deref());
    } else if (game.kind.is_empty() || game.kind == "game") && covers::pending(&cg, None).unwrap_or(false) {
        want(game, aid);
    }
    st().found.insert(key, art.clone());
    art
}

/// What `find` last answered for this game, or None. Memory only.
pub fn peek(game: &ArtGame) -> Option<Art> {
    st().found.get(&game.folder).cloned()
}

/// fn(folder) runs on the art thread when a game's pictures change. One
/// window per process, so the last one to listen is the one told.
pub fn listen(f: Listener) {
    st().listeners = vec![f];
}

fn tell(game: &ArtGame) {
    let ls = {
        let mut s = st();
        s.found.remove(&game.folder);
        s.listeners.clone()
    };
    for f in ls {
        f(&game.folder);
    }
}

fn want(game: &ArtGame, aid: Option<String>) {
    let k = covers::key(&game.folder);
    {
        let mut s = st();
        if s.fetcher.is_none() || s.asked.contains(&k) {
            return;
        }
        s.asked.insert(k);
        s.jobs.push_back((game.clone(), aid));
        if s.running {
            return;
        }
        s.running = true;
    }
    let _ = std::thread::Builder::new().name("art".into()).spawn(work);
}

/// One lookup at a time, so a library of fifty games is fifty polite
/// requests in a row, not fifty at once.
fn work() {
    loop {
        let (job, fetch) = {
            let mut s = st();
            match s.jobs.pop_front() {
                Some(j) => (j, s.fetcher.clone()),
                None => {
                    s.running = false;
                    return;
                }
            }
        };
        let Some(fetch) = fetch else { continue };
        let (game, aid) = job;
        let appid = aid.map(J::Str).unwrap_or(J::Null);
        match covers::lookup(&game.covers(), &appid, fetch.as_ref()) {
            Ok(true) => tell(&game),
            Ok(false) => {}
            Err(e) => dlss5_core::log::write(&format!("art: {}: {}: {}", game.name, e.cls, dlss5_core::py::err::exc_text(&e)), ""),
        }
    }
}

/// A picture chosen by hand; "" when it is in place, else what to say.
/// Worker only: it reads and copies the file.
pub fn choose(game: &ArtGame, kind: &str, path: &str) -> String {
    let readable = |p: &Path| imaging::picture(p, 4, 4, Rgb(0, 0, 0), true, 0.5, 0).is_some();
    let said = covers::set_user(&game.covers(), kind, path, Some(&readable)).unwrap_or_else(|e| dlss5_core::py::err::exc_text(&e));
    if said.is_empty() {
        tell(game);
    }
    said
}

/// Back to the automatic pictures. Worker only.
pub fn reset(game: &ArtGame) {
    covers::reset_user(&game.covers());
    tell(game);
}

/// The online setting was switched on: games asked about this run may ask again.
pub fn retry() {
    let mut s = st();
    s.asked.clear();
    s.found.clear();
}

/// Drop every cached lookup - after a rescan, Steam may have new art.
pub fn forget() {
    let mut s = st();
    s.appids = None;
    s.found.clear();
}
