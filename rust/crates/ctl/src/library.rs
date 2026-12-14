//! core/ui/ctl_library.py: scanning, the saved library, hiding, sorting,
//! filtering, and what each card says. Logic only - the library page draws it.
//!
//! LibraryView (on top of View): the online-art banner and its two actions
//! (`BannerAct`, handed back to `Ctl::banner_pick`), the file and folder
//! pickers ("" is cancel), `photo` (pixels -> an image the page can draw,
//! named by a string), the game page's backdrops (dropped by key prefix or
//! all), and the game page's copy of the shared list (`_community`).
//!
//! LibraryCore (on top of Core): the store scan and quick rescan, enrich,
//! a folder picked by hand, the one-entry-per-exe merge, the saved library
//! (load/save/exists), the compatibility row's four reads, the stale counts,
//! the shared list, the pictures (art.find/peek/choose/reset/retry/forget,
//! covers.undecided, imaging), and "update all" - whose real body is
//! dlss5_installer::updateall::update_all.

use std::collections::BTreeSet;
use std::sync::{Arc, Mutex};

use dlss5_core::py::ops::{cmp, Op};
use dlss5_core::py::{self as py, path as pp};

use super::*;

pub const SORTS: [(&str, &str); 6] =
    [("", "scan order"), ("name", "name"), ("source", "store"), ("api", "graphics api"), ("route", "route"),
     ("status", "status")];
pub const FILTERS: [&str; 5] = ["all", "installed", "working", "needs a look", "update"];
pub const ARCH: [(&str, &str); 3] = [("all", "32 + 64-bit"), ("64", "64-bit only"), ("32", "32-bit only")];

// Folders picked with "add a game" (#441). The saved library is dropped on a
// new version and a full scan finds only what launchers list, so a folder
// added by hand is remembered here and put back by every full scan.
pub const MANUAL_KEY: &str = "manual_folders";

pub const VERSION: &str = "2.1.1";
pub const VULKAN_LAYER: &str = "(vulkan layer)";
pub const STABLE: &str = "stable";
pub const BETA: &str = "beta";
pub const EXPERIMENTAL: &str = "experimental";

// theme colours (core/ui/theme.py)
pub const BG: &str = "#0a0b0d";
pub const SURF: &str = "#14161a";
pub const MUTED: &str = "#8c929b";
pub const DIM: &str = "#5a6069";
pub const AMBER: &str = "#e6ac50";
pub const OK: &str = "#86d493";
pub const WARN: &str = "#ec6f5f";

pub trait LibraryView {
    fn banner(&mut self, key: &str, text: &str, actions: &[(String, BannerAct, bool)]);
    fn unbanner(&mut self, key: &str);
    /// tkinter's askopenfilename; "" when cancelled
    fn ask_open_file(&mut self, title: &str, filetypes: &[(&str, &str)]) -> String;
    /// askdirectory; "" when cancelled
    fn ask_directory(&mut self, title: &str) -> String;
    fn photo(&mut self, buf: &[u8], w: i64, h: i64) -> PyResult<String>;
    fn drop_backdrops(&mut self, prefix: &str);
    fn clear_backdrops(&mut self);
    fn game_community_unset(&self) -> bool;
    fn set_game_community(&mut self, data: &J);
}

/// library.load's answer: (games, rows, the games whose folder changed)
pub type Loaded = (Vec<G>, Rows, Vec<G>);

pub trait LibraryCore {
    fn check_supported(&self, g: &G) -> PyResult<J>;
    fn reliability(&self, g: &G, route: &J) -> PyResult<J>;
    /// {present, summary}
    fn anticheat_detect(&self, install_dir: &str, folder: &str) -> PyResult<J>;
    fn community_fetch(&self) -> PyResult<J>;
    /// {accent, cover}
    fn art_find(&self, g: &G) -> PyResult<J>;
    /// None or {chosen}
    fn art_peek(&self, g: &G) -> PyResult<J>;
    fn art_choose(&self, g: &G, kind: &str, path: &str) -> PyResult<J>;
    fn art_reset(&self, g: &G) -> PyResult<()>;
    fn art_retry(&self) -> PyResult<()>;
    fn art_forget(&self) -> PyResult<()>;
    fn covers_undecided(&self) -> PyResult<J>;
    fn picture(&self, path: &str, w: i64, h: i64) -> PyResult<Option<Vec<u8>>>;
    fn exe_icon(&self, exe: &str, size: i64) -> PyResult<Option<Vec<u8>>>;
    fn brightness(&self, buf: &[u8], k: f64) -> Vec<u8>;
    fn library_save(&self, games: &[G], rows: &Rows, sm: &J) -> PyResult<()>;
    fn library_load(&self, sm: &J) -> PyResult<Option<Loaded>>;
    fn library_file_exists(&self) -> PyResult<bool>;
    fn video_known(&self) -> PyResult<Option<G>>;
    fn games_enrich(&self, g: &G) -> PyResult<()>;
    fn quick_scan(&self, known: &[G], progress: &mut dyn FnMut(&str)) -> PyResult<(Vec<G>, Vec<G>)>;
    fn scan_all(&self, progress: &mut dyn FnMut(&str)) -> PyResult<Vec<G>>;
    fn games_manual(&self, path: &str) -> PyResult<G>;
    fn same_exe_once(&self, gs: Vec<G>) -> PyResult<Vec<G>>;
    fn stale_counts(&self, roots: &[String]) -> PyResult<J>;
    /// update all's worker: (games installed again, the game it stopped at)
    fn update_all(&self, targets: &[G], post: &mut dyn FnMut(Msg)) -> (Vec<G>, String);
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub enum BannerAct {
    OnlineArt(bool),
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub enum PictureAct {
    Choose(&'static str),
    Reset,
}

#[derive(Clone, Debug)]
pub struct Card {
    pub status: J,
    pub colour: &'static str,
    pub dot: bool,
    pub dim: bool,
    pub kind: &'static str,
    pub route: J,
    pub level: J,
    pub anticheat: Option<bool>,
}

#[derive(Clone, Debug)]
pub struct CoverEntry {
    pub accent: J,
    pub kind: String,
    pub levels: Vec<String>,
    pub dim: Option<String>,
}

pub struct Lib {
    pub all_games: Vec<G>,
    pub rows: Rows,
    pub recheck: BTreeSet<String>,
    pub recheck_id: u64,
    pub stale: J,
    pub scanning: bool,
    pub scan_note: String,
    /// why the last scan stopped, drawn under the library's title; "" when it did not
    pub scan_failed: String,
    pub board: String,
    pub query: String,
    pub filter: String,
    pub arch: String,
    pub show_hidden: bool,
    pub sort: String,
    pub sort_desc: bool,
    pub lib_job: bool,
    pub card_memo: Option<Vec<(G, Card)>>,
    pub hidden_cache: Option<BTreeSet<String>>,
    /// the names a person gave games, by name_key (prefs "game_names")
    pub names_cache: Option<Dict>,
    pub covers: Vec<(String, CoverEntry)>,
    pub cover_busy: BTreeSet<String>,
    /// gpu.detect()'s sm, shared with the workers (None until known)
    pub sm: Arc<Mutex<J>>,
    pub verdicts: J,
    /// the compatibility list, once fetched
    pub shared: J,
    pub asked_online_art: bool,
}

impl Lib {
    pub fn new(c: &dyn Backend) -> Lib {
        let v = c.prefs_get("games_arch");
        let arch = match v.as_ref() {
            Some(J::Str(s)) if ["all", "32", "64"].contains(&s.as_str()) => s.clone(),
            _ => "all".into(),
        };
        // a hand-edited settings file can hold anything: [[...]] here raised
        // TypeError (a list is not hashable) and the window never opened
        let s = c.prefs_get("games_sort");
        let (mut sort, mut sort_desc) = (String::new(), false);
        if let Some(J::List(l)) = &s {
            if let Some(J::Str(x)) = l.first() {
                if SORTS.iter().any(|(k, _)| k == x) {
                    sort = x.clone();
                }
            }
            if l.len() > 1 {
                if let J::Bool(_) | J::Int(_) = &l[1] {
                    sort_desc = l[1].truthy();
                }
            }
        }
        let v = c.prefs_get("last_verdicts");
        let verdicts = match v {
            Some(d @ J::Dict(_)) => d,
            _ => J::Dict(Dict::new()),
        };
        Lib {
            all_games: vec![],
            rows: vec![],
            recheck: BTreeSet::new(),
            recheck_id: 0,
            stale: J::Dict(Dict::new()),
            scanning: false,
            scan_note: String::new(),
            scan_failed: String::new(),
            board: String::new(),
            query: String::new(),
            filter: "all".into(),
            arch,
            show_hidden: false,
            sort,
            sort_desc,
            lib_job: false,
            card_memo: None,
            hidden_cache: None,
            names_cache: None,
            covers: vec![],
            cover_busy: BTreeSet::new(),
            sm: Arc::new(Mutex::new(J::Null)),
            verdicts,
            shared: J::Null,
            asked_online_art: false,
        }
    }
}

/// self._sm(): gpu.detect()'s sm, asked again while it is None.
pub fn sm_of(cell: &Arc<Mutex<J>>, c: &dyn Backend) -> J {
    let mut sm = cell.lock().unwrap_or_else(|e| e.into_inner());
    if matches!(*sm, J::Null) {
        *sm = match c.gpu_detect().and_then(|v| unpack2(&v)) {
            Ok((_, s)) => s,
            Err(_) => J::Null,
        };
    }
    sm.clone()
}

/// The compatibility row for a card. Walks folders: worker threads only.
pub fn inspect_row(c: &dyn Backend, g: &G, sm: &J) -> J {
    let r = (|| -> PyResult<J> {
        let (ok, _) = unpack2(&c.check_supported(g)?)?;
        if !ok.truthy() {
            return Ok(J::List(vec![J::Bool(false), js("-"), js(EXPERIMENTAL), js("-"), J::Bool(false), js("")]));
        }
        let bits = if g.bitness().truthy() { g.bitness() } else { ji(0) };
        let driver = c.driver_version()?;
        let shared = c.community_cached()?;
        let sup = c.dlss_detect(&g.install_dir(), &g.folder(), &g.api(), &bits, sm, &driver, &shared, &g.exe_str())?;
        let rec = attr(&sup, "recommended")?.clone();
        let (level, _) = unpack2(&c.reliability(g, &rec)?)?;
        let outlook = match level.as_str() {
            Some(STABLE) => "reliable",
            Some(BETA) => "beta",
            Some(EXPERIMENTAL) => "often fails",
            _ => return Err(PyErr::new("KeyError", pstr(&level))),
        };
        let ac = c.anticheat_detect(&g.install_dir(), &g.folder())?;
        Ok(J::List(vec![ok, rec, level, js(outlook), attr(&ac, "present")?.clone(), attr(&ac, "summary")?.clone()]))
    })();
    r.unwrap_or_else(|_| {
        c.log_exception(&format!("inspecting {}", g.name()));
        J::Bool(false)
    })
}

/// The search finds a game by the name it shows and by its own.
pub fn matches(g: &G, terms: &[String], shown: &str) -> bool {
    if terms.is_empty() {
        return true;
    }
    let hay = py::lower(&format!("{shown} {} {} {}", g.name(), g.folder(), pstr(&g.source())));
    terms.iter().all(|t| hay.contains(t.as_str()))
}

pub fn forget_manual(c: &dyn Backend, folder: &str) -> PyResult<()> {
    let key = py::lower(folder);
    let have: Vec<String> = match c.prefs_get(MANUAL_KEY) {
        Some(J::List(l)) => l.into_iter().filter_map(|f| if let J::Str(s) = f { Some(s) } else { None }).collect(),
        _ => vec![],
    };
    let keep: Vec<J> =
        have.iter().filter(|f| py::lower(&py::norm(f).to_string_lossy()) != key).map(|f| js(f)).collect();
    c.prefs_set(MANUAL_KEY, &J::List(keep))
}

/// The name a person gave a game, by its folder as Windows compares names.
/// Only the drawing reads it: logs, reports, the shared list and the cover
/// lookup keep the name the store or the folder gave.
pub const NAMES_KEY: &str = "game_names";

pub fn name_key(folder: &str) -> String {
    py::lower(folder)
}

/// A card's status in the window's language. card() keeps the English: the
/// status sort, the filters and the checks read that.
pub fn card_words(status: &str) -> String {
    use dlss5_i18n::t;
    let fixed = match status {
        "installed" => Some(t!("lib.st_installed")),
        "needs a look" => Some(t!("lib.st_look")),
        "beta" => Some(t!("lib.st_beta")),
        "experimental" => Some(t!("lib.st_experimental")),
        "reading..." => Some(t!("lib.st_reading")),
        "unreadable" => Some(t!("lib.st_unreadable")),
        "choose architecture / api" => Some(t!("lib.st_choose")),
        "unsupported" => Some(t!("lib.st_unsupported")),
        _ => None,
    };
    if let Some(f) = fixed {
        return f;
    }
    if status == "working" || status.starts_with("working  ") {
        return t!("lib.st_working") + &status[7..];
    }
    if let Some(n) = status.strip_prefix("update (").and_then(|x| x.strip_suffix(')')) {
        return t!("lib.st_update", n = n);
    }
    if let Some(api) = status.strip_prefix("reinstall - was ") {
        return t!("lib.st_reinstall", api = api);
    }
    if let Some(head) = status.strip_suffix(" worked for others") {
        if let Some((a, b)) = head.split_once(" of ") {
            return t!("lib.st_shared", n = a, total = b);
        }
    }
    status.to_string()
}

fn added_by_hand(g: &G) -> bool {
    g.source().as_str() == Some("Manual")
}

/// The scanned games plus the folders added by hand. Worker thread only:
/// it reads each folder's executables.
pub fn with_manual(c: &dyn Backend, gs: Vec<G>) -> Vec<G> {
    let mut have: BTreeSet<String> = gs.iter().map(|g| py::lower(&g.folder())).collect();
    let mut out = gs;
    // prefs.json is a file people edit: only a list of absolute folders counts
    let v = c.prefs_get(MANUAL_KEY).unwrap_or(J::List(vec![]));
    let items = if let J::List(l) = v { l } else { vec![] };
    for f in items {
        let J::Str(f) = f else { continue };
        if !pp::is_absolute(&f) {
            continue;
        }
        let p = py::norm(&f).to_string_lossy().into_owned();
        if have.contains(&py::lower(&p)) || !py::fs::is_dir(&p).unwrap_or(false) {
            continue;
        }
        let g = match c.games_manual(&p) {
            Ok(g) => g,
            Err(_) => {
                c.log_exception(&format!("reading the added folder {p}"));
                continue;
            }
        };
        if g.has_exe() {
            // after the scanned ones: a store's entry for the same exe wins
            // the one-entry-per-exe merge
            out.push(g);
            have.insert(py::lower(&p));
        }
    }
    out
}

fn rows_for(c: &dyn Backend, gs: &[G], sm: &J, only: Option<&[G]>, post: &mut dyn FnMut(Msg)) -> Rows {
    let mut rows = Rows::new();
    let todo: Vec<&G> = gs
        .iter()
        .filter(|g| g.has_exe() && only.map(|o| o.iter().any(|x| x.is(g) || x.r().py_eq(&g.r()))).unwrap_or(true))
        .collect();
    let n = todo.len();
    for (i, g) in todo.into_iter().enumerate() {
        post(Msg::Scan(format!("checking compatibility {}/{n}: {}", i + 1, g.name())));
        let started = c.monotonic();
        let row = inspect_row(c, g, sm);
        row_set(&mut rows, g.key(), row);
        let took = c.monotonic() - started;
        if took >= 1.0 {
            c.log_write(&format!("checked {} in {took:.1}s", g.name()));
        }
    }
    rows
}

fn contains_eq(list: &[G], g: &G) -> bool {
    list.iter().any(|x| x.is(g) || x.r().py_eq(&g.r()))
}

impl Ctl {
    pub fn sm(&self, c: &dyn Backend) -> J {
        sm_of(&self.lib.sm, c)
    }

    /// The video player alone is not a library.
    pub fn have_library(&self) -> bool {
        self.lib.all_games.iter().any(|g| !g.kind_is("video"))
    }

    /// The row, or None while a worker reads it (never read here).
    pub fn row_of(&mut self, v: &mut dyn Window, c: &dyn Backend, g: &G) -> Option<J> {
        let row = row_get(&self.lib.rows, &g.key()).cloned();
        if row.is_none() && !self.lib.recheck.contains(&g.folder()) && !self.lib.scanning {
            self.read_rows(v, c, std::slice::from_ref(g));
        }
        row
    }

    /// Rows for games that have none yet (a folder picked by hand, an
    /// install that changed), on a worker; the page redraws when they land.
    pub fn read_rows(&mut self, v: &mut dyn Window, c: &dyn Backend, gs: &[G]) {
        let todo: Vec<G> =
            gs.iter().filter(|g| g.has_exe() && !self.lib.recheck.contains(&g.folder())).cloned().collect();
        if todo.is_empty() {
            return;
        }
        for g in &todo {
            self.lib.recheck.insert(g.folder());
        }
        let sm = self.sm(c);
        let gen = self.lib.recheck_id;
        v.spawn(Box::new(move |c, post| {
            let mut rows = Rows::new();
            for g in &todo {
                let r = inspect_row(c, g, &sm);
                row_set(&mut rows, g.key(), r);
            }
            post(Msg::Rechecked(gen, rows, todo.iter().map(|g| g.folder()).collect()));
        }));
    }

    pub fn forget_row(&mut self, g: Option<&G>) {
        match g {
            Some(g) if g.has_exe() => row_pop(&mut self.lib.rows, &g.key()),
            _ => self.lib.rows.clear(),
        }
    }

    // ------------------------------------------------------------ hidden / sort / filter
    pub fn hidden(&mut self, c: &dyn Backend) -> BTreeSet<String> {
        if self.lib.hidden_cache.is_none() {
            let v = c.prefs_get("hidden_games");
            let set = match v {
                Some(J::List(l)) => l.into_iter().filter_map(|x| if let J::Str(s) = x { Some(s) } else { None }).collect(),
                _ => BTreeSet::new(),
            };
            self.lib.hidden_cache = Some(set);
        }
        self.lib.hidden_cache.clone().unwrap_or_default()
    }

    pub fn set_hidden(&mut self, v: &mut dyn Window, c: &dyn Backend, g: &G, hide: bool) -> PyResult<()> {
        let mut hid = self.hidden(c);
        if hide {
            hid.insert(g.folder());
        } else {
            hid.remove(&g.folder());
        }
        c.prefs_set("hidden_games", &J::List(hid.iter().map(|s| js(s)).collect()))?;
        self.lib.hidden_cache = Some(hid);
        v.refresh("library", false);
        Ok(())
    }

    // ------------------------------------------------------------ rename / remove
    fn names(&mut self, c: &dyn Backend) -> &Dict {
        if self.lib.names_cache.is_none() {
            let mut d = Dict::new();
            if let Some(J::Dict(v)) = c.prefs_get(NAMES_KEY) {
                for (k, n) in v.0 {
                    if let (J::Str(_), J::Str(s)) = (&k, &n) {
                        if !py::strip(s).is_empty() {
                            d.set(k, n);
                        }
                    }
                }
            }
            self.lib.names_cache = Some(d);
        }
        self.lib.names_cache.as_ref().expect("set above")
    }

    /// The name the window shows: the person's own, else the game's.
    pub fn shown_name(&mut self, c: &dyn Backend, g: &G) -> String {
        match self.names(c).get_str(&name_key(&g.folder())) {
            Some(J::Str(s)) => s.clone(),
            _ => g.name(),
        }
    }

    pub fn renamed(&mut self, c: &dyn Backend, g: &G) -> bool {
        self.names(c).get_str(&name_key(&g.folder())).is_some()
    }

    pub fn added_by_hand(&self, g: &G) -> bool {
        added_by_hand(g)
    }

    /// Show a game under another name; "" or its own name puts that back.
    pub fn rename_game(&mut self, v: &mut dyn Window, c: &dyn Backend, g: &G, name: &str) -> PyResult<()> {
        let new = py::strip(name).to_string();
        let mut names = self.names(c).clone();
        let key = js(&name_key(&g.folder()));
        if new.is_empty() || new == g.name() {
            if names.get(&key).is_none() {
                return Ok(());
            }
            names.pop(&key);
        } else if names.get(&key).and_then(|x| x.as_str()) == Some(new.as_str()) {
            return Ok(());
        } else {
            names.set(key, js(&new));
        }
        c.prefs_set(NAMES_KEY, &J::Dict(names.clone()))?;
        self.lib.names_cache = Some(names);
        v.refresh("library", false);
        v.refresh("game", true);
        Ok(())
    }

    /// Take a game out of the library; its files are never touched. A game
    /// added by hand leaves the list of added folders; a scanned game would
    /// come back with the next scan, so it is hidden (view > hidden games).
    pub fn remove_game(&mut self, v: &mut dyn Window, c: &dyn Backend, g: &G) -> PyResult<()> {
        if !added_by_hand(g) {
            return self.set_hidden(v, c, g, true);
        }
        let said = self.shown_name(c, g);
        let key = name_key(&g.folder());
        if forget_manual(c, &g.folder()).is_err() {
            c.log_exception("forgetting the added folder");
        }
        self.lib.all_games.retain(|x| !x.is(g) && !(added_by_hand(x) && name_key(&x.folder()) == key));
        let mut hid = self.hidden(c);
        if hid.remove(&g.folder()) {
            c.prefs_set("hidden_games", &J::List(hid.iter().map(|s| js(s)).collect()))?;
            self.lib.hidden_cache = Some(hid);
        }
        let mut names = self.names(c).clone();
        if names.pop(&js(&key)).is_some() {
            c.prefs_set(NAMES_KEY, &J::Dict(names.clone()))?;
            self.lib.names_cache = Some(names);
        }
        if g.has_exe() {
            self.forget_row(Some(g));
        }
        self.remember_library(c)?;
        v.status(&dlss5_i18n::t!("lib.removed", game = said));
        v.refresh("library", false);
        Ok(())
    }

    pub fn set_sort(&mut self, v: &mut dyn Window, c: &dyn Backend, col: &str) -> PyResult<()> {
        if col == self.lib.sort && !col.is_empty() {
            self.lib.sort_desc = !self.lib.sort_desc;
        } else {
            self.lib.sort = col.into();
            self.lib.sort_desc = false;
        }
        c.prefs_set("games_sort", &J::List(vec![js(&self.lib.sort), J::Bool(self.lib.sort_desc)]))?;
        v.refresh("library", false);
        Ok(())
    }

    pub fn set_arch(&mut self, v: &mut dyn Window, c: &dyn Backend, arch: &str) -> PyResult<()> {
        self.lib.arch = arch.into();
        c.prefs_set("games_arch", &js(arch))?;
        v.refresh("library", false);
        Ok(())
    }

    pub fn set_filter(&mut self, v: &mut dyn Window, f: &str) {
        self.lib.filter = f.into();
        v.refresh("library", false);
    }

    pub fn set_query(&mut self, v: &mut dyn Window, q: &str) {
        self.lib.query = q.into();
        v.refresh("library", false);
    }

    pub fn verdict_of(&self, g: &G) -> Option<J> {
        let v = dget(&self.lib.verdicts, &g.install_dir())?;
        if is_dict(v) && g.installed() {
            Some(v.clone())
        } else {
            None
        }
    }

    /// One redraw of the library: counts(), visible() and every card ask
    /// card() for the same game, and each ask checked about nine files and
    /// read the install record. Inside a pass each game is worked out once.
    pub fn card_pass<R>(&mut self, f: impl FnOnce(&mut Ctl) -> R) -> R {
        let outer = self.lib.card_memo.is_some();
        if !outer {
            self.lib.card_memo = Some(vec![]);
        }
        let r = f(self);
        if !outer {
            self.lib.card_memo = None;
        }
        r
    }

    /// What a game's card says: one short status, its colour, and whether
    /// the cover is dimmed.
    pub fn card(&mut self, v: &mut dyn Window, c: &dyn Backend, g: &G) -> PyResult<Card> {
        if let Some(memo) = &self.lib.card_memo {
            if let Some((_, hit)) = memo.iter().find(|(x, _)| x.is(g)) {
                return Ok(hit.clone());
            }
        }
        let out = self.card_(v, c, g)?;
        if let Some(memo) = &mut self.lib.card_memo {
            memo.push((g.clone(), out.clone()));
        }
        Ok(out)
    }

    fn card_(&mut self, v: &mut dyn Window, c: &dyn Backend, g: &G) -> PyResult<Card> {
        let row = self.row_of(v, c, g);
        let hid = self.hidden(c).contains(&g.folder());
        let mut out = Card {
            status: js(""),
            colour: MUTED,
            dot: false,
            dim: hid,
            kind: "ready",
            route: js(""),
            level: js(""),
            anticheat: None,
        };
        let Some(row) = row else {
            out.status = js("reading...");
            out.colour = DIM;
            out.kind = "reading";
            return Ok(out);
        };
        if matches!(row, J::Bool(false)) {
            out.status = js("unreadable");
            out.colour = WARN;
            out.kind = "unsupported";
            out.dim = true;
            return Ok(out);
        }
        // FIXED (ctl-library-row): a cached row that is not six values is
        // an unreadable row; core/ raised ValueError/TypeError out of the
        // card and the library page broke.
        let items = match &row {
            J::List(l) if l.len() == 6 => l.clone(),
            _ => {
                out.status = js("unreadable");
                out.colour = WARN;
                out.kind = "unsupported";
                out.dim = true;
                return Ok(out);
            }
        };
        let [ok, route, level, outlook, ac_present, ac_summary]: [J; 6] = items.try_into().unwrap();
        out.route = route;
        out.level = level;
        out.anticheat = Some(ac_present.truthy());
        let installed = g.installed();
        if !ok.truthy() {
            let (warn, err) = { let r = g.r(); (r.exe_warning.truthy(), r.error.truthy()) };
            let label = if warn && !err { "choose architecture / api" } else { "unsupported" };
            out.status = js(label);
            out.colour = WARN;
            out.kind = "unsupported";
            out.dim = true;
        } else if ac_present.truthy() && !installed {
            out.status = ac_summary;
            out.colour = DIM;
            out.kind = "anticheat";
            out.dim = true;
        } else if installed {
            // Installed comes before anti-cheat: an installed game with an
            // anti-cheat was dropping out of the installed, working and update
            // tabs, while update all still reinstalled it.
            let n_stale = get_py(&self.lib.stale, &g.install_dir())?.cloned().unwrap_or(ji(0));
            let man = c.manifest(&g.install_dir())?;
            let man_api = match get_py(&man, "api")? {
                Some(x) if x.truthy() => x.clone(),
                _ => js(""),
            };
            let vd = self.verdict_of(g);
            let dxvk = get_py(&man, "dxvk")?.map(|x| x.truthy()).unwrap_or(false);
            let proxy = get_py(&man, "proxy")?.cloned().unwrap_or(J::Null);
            if man_api.truthy() && !jeq(&man_api, &g.api()) && !dxvk && !jeq(&proxy, &js(VULKAN_LAYER)) {
                out.status = js(&format!("reinstall - was {}", pstr(&man_api)));
                out.colour = AMBER;
                out.kind = "update";
                out.dot = true;
            } else if n_stale.truthy() {
                out.status = js(&format!("update ({})", pstr(&n_stale)));
                out.colour = AMBER;
                out.kind = "update";
                out.dot = true;
            } else if vd.as_ref().map(|d| truthy(dget(d, "ok"))).unwrap_or(false) {
                let d = vd.unwrap();
                let fps = if truthy(dget(&d, "fps")) {
                    format!("  \u{00b7}  {} fps", pstr(dget(&d, "fps").unwrap()))
                } else {
                    String::new()
                };
                out.status = js(&format!("working{fps}"));
                out.colour = OK;
                out.kind = "working";
                out.dot = true;
            } else if vd.as_ref().map(|d| d.truthy()).unwrap_or(false) {
                out.status = js("needs a look");
                out.colour = WARN;
                out.kind = "look";
                out.dot = true;
            } else {
                out.status = js("installed");
                out.colour = MUTED;
                out.kind = "installed";
            }
        } else {
            if matches!(outlook, J::List(_) | J::Dict(_)) {
                return Err(PyErr::new("TypeError", "unhashable type"));
            }
            let st = match outlook.as_str() {
                Some("beta") => "beta",
                Some("often fails") => "experimental",
                _ => "",
            };
            out.status = js(st);
            out.colour = DIM;
            out.kind = "ready";
            let said = self.shared_line(g);
            if !said.is_empty() {
                out.status = js(&said);
                out.colour = AMBER;
            }
        }
        Ok(out)
    }

    /// '5 of 7 worked' for a game other people reported on, from the shared
    /// list - only when a route worked for somebody, never a count of failures.
    pub fn shared_line(&self, g: &G) -> String {
        let data = &self.lib.shared;
        if !data.truthy() {
            return String::new();
        }
        let best = (|| -> PyResult<(J, J)> {
            let entry = dlss5_dlss::community::for_game(data, &dlss5_dlss::community::Game { exe: g.exe(), name: Some(g.name()), api: g.api().as_str().map(String::from) })?.cloned();
            let entry = match entry {
                Some(e) if e.truthy() => e,
                _ => J::Dict(Dict::new()),
            };
            let routes = match get_py(&entry, "routes")? {
                Some(r) if r.truthy() => r.clone(),
                _ => J::Dict(Dict::new()),
            };
            let J::Dict(rd) = &routes else {
                return Err(PyErr::new("AttributeError", "values"));
            };
            let mut best: Option<J> = None;
            for (_, r) in rd.0.iter() {
                if !is_dict(r) {
                    continue;
                }
                let w = dget(r, "worked").cloned().unwrap_or(ji(0));
                let f = dget(r, "failed").cloned().unwrap_or(ji(0));
                let item = J::List(vec![w.clone(), dlss5_core::py::ops::add(&w, &f)?]);
                best = Some(match best {
                    None => item,
                    Some(b) => {
                        if cmp(&item, &b, Op::Gt)? {
                            item
                        } else {
                            b
                        }
                    }
                });
            }
            let b = best.unwrap_or(J::List(vec![ji(0), ji(0)]));
            let J::List(l) = b else { unreachable!() };
            Ok((l[0].clone(), l[1].clone()))
        })();
        let Ok(best) = best else { return String::new() };
        if !best.0.truthy() {
            return String::new();
        }
        format!("{} of {} worked for others", pstr(&best.0), pstr(&best.1))
    }

    pub fn load_shared(&mut self, v: &mut dyn Window) {
        v.spawn(Box::new(|c, post| {
            if let Ok(d) = c.community_fetch() {
                post(Msg::Shared(d));
            }
        }));
    }

    pub(crate) fn on_shared(&mut self, v: &mut dyn Window, data: J) -> PyResult<()> {
        self.lib.shared = data.clone();
        if v.game_community_unset() {
            v.set_game_community(&data);
        }
        v.refresh("library", true);
        Ok(())
    }

    pub fn visible(&mut self, v: &mut dyn Window, c: &dyn Backend) -> PyResult<Vec<G>> {
        let terms: Vec<String> =
            py::lower(py::strip(&self.lib.query)).split(py::isspace).filter(|t| !t.is_empty()).map(String::from).collect();
        let hid = self.hidden(c);
        let mut out = vec![];
        for g in self.lib.all_games.clone() {
            if !g.has_exe() {
                continue;
            }
            if self.lib.arch != "all" && !matches!(g.bitness(), J::Null) && pstr(&g.bitness()) != self.lib.arch {
                continue;
            }
            if !self.lib.show_hidden && hid.contains(&g.folder()) {
                continue;
            }
            let shown = self.shown_name(c, &g);
            if !matches(&g, &terms, &shown) {
                continue;
            }
            if self.lib.filter != "all" {
                let kind = self.card(v, c, &g)?.kind;
                let want: &[&str] = match self.lib.filter.as_str() {
                    "installed" => &["installed", "working", "look", "update"],
                    "working" => &["working"],
                    "needs a look" => &["look"],
                    "update" => &["update"],
                    f => return Err(PyErr::new("KeyError", py::repr::repr_str(f))),
                };
                if !want.contains(&kind) {
                    continue;
                }
            }
            out.push(g);
        }
        if !self.lib.sort.is_empty() {
            let mut keys = vec![];
            for g in &out {
                let sort = self.lib.sort.clone();
                let k = match sort.as_str() {
                    "name" => py::lower(&self.shown_name(c, g)),
                    "source" => py::lower(&pstr(&g.source())),
                    "api" => py::lower(&pstr(&g.api())),
                    s => {
                        let cd = self.card(v, c, g)?;
                        let x = if s == "route" { cd.route } else { cd.status };
                        match x {
                            J::Str(t) => py::lower(&t),
                            o => {
                                return Err(PyErr::new(
                                    "AttributeError",
                                    format!("'{}' object has no attribute 'lower'", o.type_name()),
                                ))
                            }
                        }
                    }
                };
                keys.push(k);
            }
            let mut idx: Vec<usize> = (0..out.len()).collect();
            let desc = self.lib.sort_desc;
            idx.sort_by(|&a, &b| {
                let o = keys[a].chars().cmp(keys[b].chars());
                if desc {
                    o.reverse()
                } else {
                    o
                }
            });
            out = idx.into_iter().map(|i| out[i].clone()).collect();
        }
        Ok(out)
    }

    pub fn counts(&mut self, v: &mut dyn Window, c: &dyn Backend) -> PyResult<Vec<(&'static str, i64)>> {
        let mut n: Vec<(&'static str, i64)> = ["all", "installed", "working", "needs a look", "update", "hidden", "noexe"]
            .iter()
            .map(|k| (*k, 0))
            .collect();
        fn inc(n: &mut [(&'static str, i64)], k: &str) {
            if let Some(x) = n.iter_mut().find(|x| x.0 == k) {
                x.1 += 1;
            }
        }
        let hid = self.hidden(c);
        for g in self.lib.all_games.clone() {
            if !g.has_exe() {
                inc(&mut n, "noexe");
                continue;
            }
            // the tabs count what the grid can show: a 32-bit game is not one
            // of "3 installed" while the view shows 64-bit only
            if self.lib.arch != "all" && !matches!(g.bitness(), J::Null) && pstr(&g.bitness()) != self.lib.arch {
                continue;
            }
            if hid.contains(&g.folder()) {
                inc(&mut n, "hidden");
                if !self.lib.show_hidden {
                    continue;
                }
            }
            inc(&mut n, "all");
            let kind = self.card(v, c, &g)?.kind;
            if ["installed", "working", "look", "update"].contains(&kind) {
                inc(&mut n, "installed");
            }
            if kind == "working" {
                inc(&mut n, "working");
            }
            if kind == "look" {
                inc(&mut n, "needs a look");
            }
            if kind == "update" {
                inc(&mut n, "update");
            }
        }
        Ok(n)
    }

    // ------------------------------------------------------------ covers
    /// The cover images for a card, or None while they are read; the page is
    /// redrawn when they land.
    pub fn cover(&mut self, v: &mut dyn Window, c: &dyn Backend, g: &G, w: i64, h: i64) -> Option<CoverEntry> {
        let key = format!("{}|{w}x{h}", g.folder());
        if let Some((_, hit)) = self.lib.covers.iter().find(|(k, _)| *k == key) {
            return Some(hit.clone());
        }
        if self.lib.cover_busy.contains(&key) {
            return None;
        }
        self.lib.cover_busy.insert(key.clone());
        let _dim = self.hidden(c).contains(&g.folder());
        let g = g.clone();
        v.spawn(Box::new(move |c, post| {
            let (mut buf, mut accent, mut kind, mut icon) = (None::<Vec<u8>>, J::Null, "none", 0);
            let r = (|| -> PyResult<()> {
                let a = c.art_find(&g)?;
                accent = attr(&a, "accent")?.clone();
                let cover = attr(&a, "cover")?.clone();
                if cover.truthy() {
                    buf = c.picture(&pstr(&cover), w, h)?;
                    kind = "cover";
                }
                if buf.is_none() && g.has_exe() {
                    let size = w.min(h).div_euclid(2);
                    if let Some(ib) = c.exe_icon(&g.exe_str(), size)? {
                        if !ib.is_empty() {
                            buf = Some(ib);
                            kind = "icon";
                            icon = size;
                        }
                    }
                }
                Ok(())
            })();
            if r.is_err() {
                c.log_exception(&format!("cover for {}", g.name()));
            }
            post(Msg::Cover(CoverDone { key, buf, w, h, accent, kind: kind.into(), icon }));
        }));
        None
    }

    pub(crate) fn on_cover(&mut self, v: &mut dyn Window, c: &dyn Backend, cd: CoverDone) -> PyResult<()> {
        self.lib.cover_busy.remove(&cd.key);
        let accent = if cd.accent.truthy() { cd.accent.clone() } else { js(AMBER) };
        let mut entry = CoverEntry { accent, kind: cd.kind.clone(), levels: vec![], dim: None };
        let full = cd.buf.as_ref().map(|b| !b.is_empty()).unwrap_or(false);
        let r = (|| -> PyResult<()> {
            if cd.kind == "cover" && full {
                // rest and hover, and the dimmed one: six images a cover held
                // about 1.1 MB a game at 100% scale, most of it never shown
                let buf = cd.buf.as_ref().unwrap();
                for k in [0.9, 1.08] {
                    let b = c.brightness(buf, k);
                    let p = v.photo(&b, cd.w, cd.h)?;
                    entry.levels.push(p);
                }
                let b = c.brightness(buf, 0.35);
                entry.dim = Some(v.photo(&b, cd.w, cd.h)?);
            } else if cd.kind == "icon" && full {
                let p = v.photo(cd.buf.as_ref().unwrap(), cd.icon, cd.icon)?;
                entry.levels.push(p.clone());
                entry.dim = Some(p);
            }
            Ok(())
        })();
        if r.is_err() {
            c.log_exception("making a cover image");
        }
        if let Some(slot) = self.lib.covers.iter_mut().find(|(k, _)| *k == cd.key) {
            slot.1 = entry;
        } else {
            self.lib.covers.push((cd.key.clone(), entry));
        }
        if cd.kind != "cover" {
            self.ask_online_art(v, c)?;
        }
        self.library_soon(v);
        Ok(())
    }

    /// One redraw of the library for everything that landed in the next
    /// 100 ms. At start every cover lands on its own, and each redrew the
    /// whole grid (with every card's file checks): quadratic in games.
    pub fn library_soon(&mut self, v: &mut dyn Window) {
        if self.lib.lib_job {
            return;
        }
        self.lib.lib_job = true;
        v.after(100, Timer::LibrarySoon);
    }

    /// New pictures for one game: its cards and backdrops are made again.
    pub(crate) fn on_art(&mut self, v: &mut dyn Window, folder: &str) -> PyResult<()> {
        let pre = format!("{folder}|");
        self.lib.covers.retain(|(k, _)| !k.starts_with(&pre));
        v.drop_backdrops(&pre);
        self.library_soon(v);
        if let Some(shown) = v.shown_game() {
            if shown.folder() == folder {
                v.refresh("game", false);
            }
        }
        Ok(())
    }

    // ------------------------------------------------------------ pictures by hand
    /// The menu entries that change a game's pictures.
    pub fn picture_items(&self, c: &dyn Backend, g: &G) -> PyResult<Vec<(String, PictureAct)>> {
        let mut items = vec![
            (dlss5_i18n::t!("lib.pic_cover"), PictureAct::Choose("cover")),
            (dlss5_i18n::t!("lib.pic_hero"), PictureAct::Choose("hero")),
            (dlss5_i18n::t!("lib.pic_logo"), PictureAct::Choose("logo")),
        ];
        let known = c.art_peek(g)?;
        if !matches!(known, J::Null) && attr(&known, "chosen")?.truthy() {
            items.push((dlss5_i18n::t!("lib.pic_auto"), PictureAct::Reset));
        }
        Ok(items)
    }

    pub fn picture_pick(&mut self, v: &mut dyn Window, g: &G, act: PictureAct) -> PyResult<()> {
        match act {
            PictureAct::Choose(k) => self.choose_picture(v, g, k),
            PictureAct::Reset => {
                self.reset_pictures(v, g);
                Ok(())
            }
        }
    }

    pub fn choose_picture(&mut self, v: &mut dyn Window, g: &G, kind: &str) -> PyResult<()> {
        let head = match kind {
            "cover" => "cover for",
            "hero" => "background for",
            "logo" => "logo for",
            k => return Err(PyErr::new("KeyError", py::repr::repr_str(k))),
        };
        // only what GDI+ draws: it has no WebP decoder on every Windows
        let p = v.ask_open_file(&format!("{head} {}", g.name()), &[("pictures", "*.jpg *.jpeg *.png *.bmp")]);
        if p.is_empty() {
            return Ok(());
        }
        let (g, kind) = (g.clone(), kind.to_string());
        v.spawn(Box::new(move |c, post| {
            let said = match c.art_choose(&g, &kind, &p) {
                Ok(s) => said_text(&s),
                Err(e) => {
                    c.log_exception("choosing a picture");
                    first_line(&e)
                }
            };
            post(Msg::Picture(g.name(), kind, said));
        }));
        Ok(())
    }

    pub fn reset_pictures(&mut self, v: &mut dyn Window, g: &G) {
        let g = g.clone();
        v.spawn(Box::new(move |c, post| {
            let said = match c.art_reset(&g) {
                Ok(()) => String::new(),
                Err(e) => first_line(&e),
            };
            post(Msg::Picture(g.name(), String::new(), said));
        }));
    }

    pub(crate) fn on_picture(&mut self, v: &mut dyn Window, name: &str, kind: &str, said: &str) -> PyResult<()> {
        if !said.is_empty() {
            v.error("picture not used", said);
        } else {
            let label = if kind == "hero" { "background" } else { kind };
            if kind.is_empty() {
                v.status(&format!("{name}: automatic pictures"));
            } else {
                v.status(&format!("{name}: {label} set"));
            }
        }
        Ok(())
    }

    /// Once, when a game has no picture on this PC: may its name go to
    /// Steam's store to find one? A banner, not a dialog - nothing waits on it.
    pub fn ask_online_art(&mut self, v: &mut dyn Window, c: &dyn Backend) -> PyResult<()> {
        if !c.covers_undecided()?.truthy() || self.lib.asked_online_art {
            return Ok(());
        }
        self.lib.asked_online_art = true;
        v.banner(
            "covers",
            "some games have no cover on this PC - look them up online? (sends their names to Steam's store)",
            &[("look them up".into(), BannerAct::OnlineArt(true), true), ("no".into(), BannerAct::OnlineArt(false), false)],
        );
        Ok(())
    }

    pub fn banner_pick(&mut self, v: &mut dyn Window, c: &dyn Backend, act: BannerAct) -> PyResult<()> {
        let BannerAct::OnlineArt(on) = act;
        v.unbanner("covers");
        self.set_online_art(v, c, on)
    }

    pub fn set_online_art(&mut self, v: &mut dyn Window, c: &dyn Backend, on: bool) -> PyResult<()> {
        c.prefs_set("online_art", &J::Bool(on))?;
        if on {
            c.art_retry()?;
            self.lib.covers.clear();
            v.clear_backdrops();
        }
        v.refresh("library", true);
        Ok(())
    }

    // ------------------------------------------------------------ the saved library
    pub fn remember_library(&mut self, c: &dyn Backend) -> PyResult<()> {
        if !self.lib.recheck.is_empty() {
            return Ok(());
        }
        if self.have_library() && (!self.lib.rows.is_empty() || !c.library_file_exists()?) {
            let sm = self.sm(c);
            c.library_save(&self.lib.all_games, &self.lib.rows, &sm)?;
        }
        Ok(())
    }

    pub fn load_cached(&mut self, v: &mut dyn Window, c: &dyn Backend) -> PyResult<bool> {
        let sm = self.sm(c);
        let got = match c.library_load(&sm) {
            Ok(g) => g,
            Err(_) => {
                c.log_exception("reading the library cache");
                None
            }
        };
        let Some((gs, rows, changed)) = got else { return Ok(false) };
        self.lib.all_games = gs.clone();
        if let Some(kp) = c.video_known()? {
            if !gs.iter().any(|x| same_path(&x.install_dir(), &kp.install_dir())) {
                self.lib.all_games.insert(0, kp);
            }
        }
        self.lib.rows.clear();
        for (k, r) in rows {
            row_set(&mut self.lib.rows, k, r);
        }
        self.lib.recheck = changed.iter().map(|g| g.folder()).collect();
        self.lib.recheck_id += 1;
        let n = self.lib.all_games.iter().filter(|g| g.has_exe()).count();
        self.lib.scan_note = format!("{n} games from the last scan")
            + &if !self.lib.recheck.is_empty() {
                format!(", reading {} that changed", self.lib.recheck.len())
            } else {
                String::new()
            };
        if !changed.is_empty() {
            self.recheck_changed(v, c, changed);
        }
        // 'update (n)' came up only after a scan, an install or an uninstall;
        // a normal start opens here and never asked. Worker thread.
        self.check_stale(v);
        Ok(true)
    }

    fn recheck_changed(&mut self, v: &mut dyn Window, c: &dyn Backend, changed: Vec<G>) {
        let sm = self.sm(c);
        let gen = self.lib.recheck_id;
        v.spawn(Box::new(move |c, post| {
            let mut rows = Rows::new();
            for g in &changed {
                if c.games_enrich(g).is_err() {
                    c.log_exception(&format!("re-reading {}", g.name()));
                }
                if g.has_exe() {
                    let r = inspect_row(c, g, &sm);
                    row_set(&mut rows, g.key(), r);
                }
            }
            post(Msg::Rechecked(gen, rows, changed.iter().map(|g| g.folder()).collect()));
        }));
    }

    pub(crate) fn on_rechecked(&mut self, v: &mut dyn Window, c: &dyn Backend, gen: u64, rows: Rows,
                               folders: Vec<String>) -> PyResult<()> {
        if gen != self.lib.recheck_id {
            return Ok(());
        }
        for (k, r) in rows {
            row_set(&mut self.lib.rows, k, r);
        }
        for f in &folders {
            self.lib.recheck.remove(f);
        }
        if self.lib.recheck.is_empty() {
            self.lib.scan_note = format!("{} games", self.lib.all_games.iter().filter(|g| g.has_exe()).count());
            self.remember_library(c)?;
        }
        self.library_soon(v);
        Ok(())
    }

    pub fn scan(&mut self, v: &mut dyn Window, full: bool) {
        if v.job_busy() || self.lib.scanning {
            return;
        }
        self.lib.scanning = true;
        self.lib.recheck = BTreeSet::new();
        self.lib.recheck_id += 1;
        self.lib.scan_note = "scanning...".into();
        self.lib.scan_failed = String::new();
        v.busy(&dlss5_i18n::t!("busy.scanning"));
        v.refresh("library", false);
        let smc = self.lib.sm.clone();
        v.spawn(Box::new(move |c, post| {
            let r = (|| -> PyResult<()> {
                let mut cached = None;
                if !full {
                    let sm = sm_of(&smc, c);
                    match c.library_load(&sm) {
                        Ok(x) => cached = x,
                        Err(_) => c.log_exception("reading the library cache"),
                    }
                }
                if let Some((known, rows, changed)) = cached {
                    let (gs, fresh) = c.quick_scan(&known, &mut |m| post(Msg::Scan(m.into())))?;
                    let sm = sm_of(&smc, c);
                    for g in &changed {
                        if c.games_enrich(g).is_err() {
                            c.log_exception(&format!("re-reading {}", g.name()));
                        }
                    }
                    let keep: Vec<(String, String)> = gs.iter().filter(|g| g.has_exe()).map(|g| g.key()).collect();
                    let mut rows: Rows = rows.into_iter().filter(|(k, _)| keep.contains(k)).collect();
                    let mut only = fresh.clone();
                    only.extend(changed.iter().filter(|x| contains_eq(&gs, x)).cloned());
                    for (k, r) in rows_for(c, &gs, &sm, Some(&only), post) {
                        row_set(&mut rows, k, r);
                    }
                    c.log_write(&format!(
                        "quick rescan: {} new, {} changed, {} in all",
                        fresh.len(),
                        changed.len(),
                        gs.len()
                    ));
                    c.library_save(&gs, &rows, &sm)?;
                    post(Msg::Scanned(gs, rows));
                } else {
                    let gs = c.scan_all(&mut |m| post(Msg::Scan(m.into())))?;
                    let gs = with_manual(c, gs);
                    let sm = sm_of(&smc, c);
                    let rows = rows_for(c, &gs, &sm, None, post);
                    c.library_save(&gs, &rows, &sm)?;
                    post(Msg::Scanned(gs, rows));
                }
                Ok(())
            })();
            if let Err(e) = r {
                if is_fetch_refusal(&e) {
                    post(Msg::ScanFail(e.msg.clone()));
                } else {
                    c.log_exception("scanning the library");
                    post(Msg::ScanFail(c.format_exc(&e)));
                }
            }
        }));
    }

    pub(crate) fn on_scanned(&mut self, v: &mut dyn Window, c: &dyn Backend, gs: Vec<G>, rows: Rows) -> PyResult<()> {
        self.lib.scanning = false;
        v.busy("");
        let kept: Vec<G> = self
            .lib
            .all_games
            .iter()
            .filter(|g| g.source().as_str() == Some("Manual") && !gs.iter().any(|x| same_path(&x.folder(), &g.folder())))
            .cloned()
            .collect();
        let mut allg: Vec<G> = kept.into_iter().chain(gs).collect();
        // it returns the list with one entry per executable; the answer
        // was dropped, and a game two stores report stayed in twice
        match c.same_exe_once(allg.clone()) {
            Ok(x) => allg = x,
            Err(_) => c.log_exception("merging games two stores report"),
        }
        if let Some(kp) = c.video_known()? {
            if !allg.iter().any(|x| same_path(&x.install_dir(), &kp.install_dir())) {
                allg.insert(0, kp);
            }
        }
        self.lib.all_games = allg;
        self.lib.rows = Rows::new();
        for (k, r) in rows {
            row_set(&mut self.lib.rows, k, r);
        }
        c.art_forget()?;
        let n = self.lib.all_games.iter().filter(|g| g.has_exe()).count();
        let noexe = self.lib.all_games.len() - n;
        self.lib.scan_note = format!("{n} games")
            + &if noexe > 0 { format!(", {noexe} folders had no executable") } else { String::new() };
        self.lib.scan_failed = String::new();
        v.status(&dlss5_i18n::tn!("status.scan_complete", n));
        self.remember_library(c)?;
        self.check_stale(v);
        self.watch_refresh(v, c)?;
        v.refresh("library", false);
        Ok(())
    }

    pub(crate) fn on_scanfail(&mut self, v: &mut dyn Window, text: &str) -> PyResult<()> {
        self.lib.scanning = false;
        v.busy("");
        self.lib.scan_note = "the scan stopped - see the log".into();
        let t = py::strip(text);
        // said under the library's title: one line in a closed log was all a
        // rate-limited scan left behind (#163)
        if text.contains("Traceback") || t.is_empty() {
            self.lib.scan_failed = "the scan stopped - details in the log".into();
        } else {
            self.lib.scan_failed = format!("the scan stopped: {}", dlss5_installer::cause_of(t, "Exception"));
        }
        let last = if t.is_empty() { "scan failed".to_string() } else { py::splitlines(t).last().unwrap_or(&"").to_string() };
        v.write(&last, "err");
        if text.contains("Traceback") {
            v.offer_crash_report();
        }
        v.refresh("library", false);
        Ok(())
    }

    pub fn check_stale(&mut self, v: &mut dyn Window) {
        // which games are installed is a few file checks each: asked on the
        // worker, since this now also runs when the window opens
        let todo: Vec<G> = self.lib.all_games.iter().filter(|g| g.has_exe()).cloned().collect();
        if todo.is_empty() {
            return;
        }
        v.spawn(Box::new(move |c, post| {
            let roots: Vec<String> = todo.iter().filter(|g| g.installed()).map(|g| g.install_dir()).collect();
            if !roots.is_empty() {
                match c.stale_counts(&roots) {
                    Ok(d) => post(Msg::Stale(d)),
                    Err(_) => c.log_exception("checking installed games for updates"),
                }
            }
        }));
    }

    pub(crate) fn on_stale(&mut self, v: &mut dyn Window, counts: J) -> PyResult<()> {
        let d = if counts.truthy() { counts } else { J::Dict(Dict::new()) };
        self.lib.stale = J::Dict(d.to_dict().map_err(|cls| PyErr::new(cls, "dict"))?);
        self.library_soon(v);
        v.refresh("game", true);
        Ok(())
    }

    /// Nothing draws the component board in 2.0; kept as a name only.
    pub fn load_board(&mut self) {}

    /// (games update all installs again, installed games with newer parts
    /// it leaves alone because of their anti-cheat). The scan menu's count
    /// and update all read this one answer, so they cannot disagree.
    pub fn update_targets(&self) -> PyResult<(Vec<G>, Vec<G>)> {
        let (mut todo, mut skipped) = (vec![], vec![]);
        for g in &self.lib.all_games {
            if !g.has_exe() || !truthy(get_py(&self.lib.stale, &g.install_dir())?) || !g.installed() {
                continue;
            }
            match row_get(&self.lib.rows, &g.key()) {
                Some(J::List(l)) if l.len() > 4 && l[4].truthy() => skipped.push(g.clone()),
                _ => todo.push(g.clone()),
            }
        }
        Ok((todo, skipped))
    }

    pub fn update_all(&mut self, v: &mut dyn Window) -> PyResult<()> {
        if v.job_busy() {
            return Ok(());
        }
        let (targets, skipped) = self.update_targets()?;
        let ns = skipped.len();
        let left = if ns > 0 {
            format!(
                " {ns} game{} with anti-cheat {} left for you to update from {} own page.",
                plural(ns),
                if ns != 1 { "are" } else { "is" },
                if ns != 1 { "their" } else { "its" }
            )
        } else {
            String::new()
        };
        if targets.is_empty() {
            if ns == 0 {
                v.status(&dlss5_i18n::t!("status.nothing_to_update"));
            } else {
                v.status(&format!("nothing updated -{left}"));
            }
            return Ok(());
        }
        let nt = targets.len();
        if !v.ask(
            &dlss5_i18n::tn!("ask.update_games.title", nt),
            &format!("{}{left}", dlss5_i18n::t!("ask.update_games.body")),
            &dlss5_i18n::t!("btn.update"),
            &dlss5_i18n::t!("btn.cancel"),
            false,
        ) {
            return Ok(());
        }
        v.set_job_busy(true);
        v.spawn(Box::new(move |c, post| {
            let (done, stopped) = c.update_all(&targets, post);
            post(Msg::UpdatedAll(done.len(), done, ns, stopped));
        }));
        Ok(())
    }

    pub(crate) fn on_updated_all(&mut self, v: &mut dyn Window, c: &dyn Backend, n: usize, done: Vec<G>,
                                 skipped: usize, stopped: String) -> PyResult<()> {
        self.watch_refresh(v, c)?;
        v.set_job_busy(false);
        self.lib.stale = J::Dict(Dict::new());
        self.lib.rows.clear();
        v.busy("");
        // what the cards and pages said came from the installs before the
        // update: the verdict, the offer of a next route, the DLSS build read
        for g in &done {
            if let J::Dict(d) = &mut self.lib.verdicts {
                d.pop(&js(&g.install_dir()));
            }
            if v.shown_game().map(|s| s.is(g)).unwrap_or(false) {
                v.forget_diagnosis(); // the page's answer was about the old install
            }
            if self.dlss_reread(v, c, Some(g)).is_err() {
                c.log_exception(&format!("reading the DLSS files of {} again", g.name()));
            }
        }
        if !done.is_empty() {
            c.prefs_set("last_verdicts", &self.lib.verdicts)?;
        }
        let mut s = format!("updated {n} game{}", plural(n));
        if !stopped.is_empty() {
            s += &format!(" - stopped at {stopped}: no record could be saved");
        }
        if skipped > 0 {
            s += &format!(" - {skipped} with anti-cheat left for you");
        }
        v.status(&s);
        self.check_stale(v);
        v.refresh("library", false);
        Ok(())
    }

    pub fn pick_folder(&mut self, v: &mut dyn Window, c: &dyn Backend) -> PyResult<()> {
        let d = v.ask_directory("select the game folder");
        if d.is_empty() {
            return Ok(());
        }
        let g = c.games_manual(&py::norm(&d).to_string_lossy())?;
        if !g.has_exe() {
            v.error("no executable here", &format!("No executable was found in:\n{d}"));
            return Ok(());
        }
        // A game the scan already found, under a name the person did not
        // search for: open that one, and bring it back if it was hidden - a
        // second card for the same executable only merged on the next start.
        let same = self
            .lib
            .all_games
            .iter()
            .find(|x| x.has_exe() && (opt_path_eq(&x.exe(), &g.exe()) || same_path(&x.folder(), &g.folder())))
            .cloned();
        if let Some(same) = same {
            if self.hidden(c).contains(&same.folder()) {
                self.set_hidden(v, c, &same, false)?;
            }
            self.lib.query = String::new();
            self.lib.filter = "all".into();
            v.status(&dlss5_i18n::t!("status.already_listed", game = same.name()));
            v.open_game(&same);
            return Ok(());
        }
        self.lib.all_games.insert(0, g.clone());
        if remember_manual(c, &g.folder()).is_err() {
            c.log_exception("remembering the added folder");
        }
        self.lib.query = String::new();
        self.lib.filter = "all".into();
        self.read_rows(v, c, std::slice::from_ref(&g));
        v.after(1, Timer::RememberLibrary);
        v.open_game(&g);
        Ok(())
    }
}

fn said_text(s: &J) -> String {
    match s {
        J::Null => String::new(),
        J::Str(x) => x.clone(),
        o => pstr(o),
    }
}

pub fn remember_manual(c: &dyn Backend, folder: &str) -> PyResult<()> {
    let v = c.prefs_get(MANUAL_KEY).unwrap_or(J::List(vec![]));
    let v = if v.truthy() { v } else { J::List(vec![]) };
    let have: Vec<String> = iter_j(&v)?.into_iter().filter_map(|f| if let J::Str(s) = f { Some(s) } else { None }).collect();
    let low = py::lower(folder);
    if !have.iter().any(|f| py::lower(f) == low) {
        let mut l: Vec<J> = have.iter().map(|s| js(s)).collect();
        l.push(js(folder));
        c.prefs_set(MANUAL_KEY, &J::List(l))?;
    }
    Ok(())
}
