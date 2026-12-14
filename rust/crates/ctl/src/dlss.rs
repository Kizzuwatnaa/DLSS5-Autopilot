//! core/ui/ctl_dlss.py: keeping games' DLSS current - the scan, the update
//! and the restore behind the dlss page. Logic only - the dlss page draws it.
//!
//! Every folder walk, download and file swap runs on a worker; the page reads
//! the last scan from %LOCALAPPDATA%\dlss5-autopilot\dlss-scan.json, so it
//! opens with its rows at once and is usable while a new scan runs.
//!
//! DlssView (on top of View): `dlss_progress` (the scan's "reading n of m"
//! moved) and `dlss_job_progress` (the running update's percent moved),
//! asked only while the dlss page is on screen.
//!
//! DlssCore (on top of Core): dlssupdate's cache (load/save), scan,
//! anti-cheat info, running, held/set_held, newest, update (with a
//! progress callback) and restore, and watch.procs().

use std::sync::{Arc, Mutex};

use dlss5_core::py::{self as py, path as pp};
use dlss5_dlssupdate::{ORIGINAL, R_RUNNING, UPDATED};

use super::*;

// A scan older than this is run again when the page opens: NVIDIA publishes
// a few builds a year, and a launcher can put an old file back any day.
pub const RESCAN_AFTER: f64 = 24.0 * 3600.0;
pub const FAMILIES: [&str; 3] = ["dlss", "dlssg", "dlssd"];

pub trait DlssView {
    fn dlss_progress(&mut self);
    fn dlss_job_progress(&mut self);
}

pub trait DlssCore {
    fn du_load_cache(&self) -> PyResult<J>;
    fn du_save_cache(&self, data: &J) -> PyResult<()>;
    fn du_scan(&self, g: &G, fresh: bool) -> PyResult<Vec<Entry>>;
    /// (anticheat, found)
    fn du_anticheat_info(&self, g: &G) -> PyResult<J>;
    fn du_running(&self, g: &G, procs: &J) -> PyResult<J>;
    fn du_held(&self, g: &G) -> PyResult<J>;
    fn du_set_held(&self, g: &G, on: bool) -> PyResult<()>;
    fn du_newest(&self, refresh: bool) -> PyResult<J>;
    fn du_update(&self, g: &G, families: &J, allow_anticheat: bool, progress: &mut dyn FnMut(i64, i64))
                 -> PyResult<UReport>;
    fn du_restore(&self, g: &G) -> PyResult<UReport>;
    fn watch_procs(&self) -> PyResult<J>;
}

#[derive(Clone, Debug, Default)]
pub struct Batch {
    pub done: i64,
    pub failed: Vec<String>,
}

/// dlss_rereads's queue and its one worker's flag, shared with that worker.
#[derive(Default)]
pub struct RereadQ {
    pub q: Vec<G>,
    pub rereading: bool,
}

pub struct Dlss {
    /// the last scan, loaded on first use
    pub data: Option<J>,
    pub scanning: bool,
    /// (games read, of, the one being read)
    pub seen: J,
    /// folder being updated or restored
    pub job: Option<String>,
    /// download progress of that job
    pub pct: i64,
    /// folders "update all" still has to do
    pub queue: Vec<String>,
    pub results: Vec<(String, (bool, String))>,
    /// a game page's update waiting for a scan to end
    pub pending: Option<String>,
    /// what "update all" did so far
    pub batch: Option<Batch>,
    pub reread: Arc<Mutex<RereadQ>>,
    /// rows re-read while a scan of every game ran
    pub late: Dict,
    /// a read waits for the library scan to end
    pub waiting: bool,
    pub wait_fresh: bool,
}

impl Default for Dlss {
    fn default() -> Self {
        Dlss {
            data: None,
            scanning: false,
            seen: J::List(vec![ji(0), ji(0), js("")]),
            job: None,
            pct: -1,
            queue: vec![],
            results: vec![],
            pending: None,
            batch: None,
            reread: Arc::new(Mutex::new(RereadQ::default())),
            late: Dict::new(),
            waiting: false,
            wait_fresh: false,
        }
    }
}

/// What the last scan said about one game, with the page's verdicts added.
#[derive(Clone)]
pub struct Row {
    pub g: G,
    pub entries: Vec<Entry>,
    pub behind: Vec<Entry>,
    pub news: J,
    pub anticheat: String,
    pub running: String,
    pub anticheat_found: String,
    pub held: J,
    pub restorable: bool,
}

/// The newest mtime of the game's folder and install folder. Worker only.
///
/// Cheap enough to take for every game, unlike the walk: a game whose
/// stamp did not move since its last read is not read again when a read
/// of the new games runs.
pub fn dlss_stamp(g: &G) -> f64 {
    let mut t = 0.0f64;
    for d in [g.folder(), g.install_dir()] {
        if let Ok(m) = py::os::mtime(&py::norm(&d)) {
            t = t.max(m);
        }
    }
    t
}

fn pstr_get(d: &J, k: &str, dflt: &str) -> String {
    match dget(d, k) {
        Some(x) => pstr(x),
        None => dflt.into(),
    }
}

pub fn dlss_entry(folder: &str, d: &J) -> PyResult<Entry> {
    let rel = pstr_get(d, "rel", "");
    // FIXED (ctl-dlss-scan): a hand-edited family that is a list/dict is no
    // family; core/ raised TypeError and the dlss page lost the game.
    let fam = dget(d, "family").cloned().unwrap_or(J::Null);
    let family = match fam.as_str() {
        Some(f) if FAMILIES.contains(&f) => f.to_string(),
        _ => "dlss".into(),
    };
    Ok(Entry {
        path: pp::pjoin(folder, &rel),
        rel,
        family,
        version: str_or_empty(dget(d, "version")),
        state: match dget(d, "state") {
            Some(x) if x.truthy() => pstr(x),
            _ => ORIGINAL.into(),
        },
        original: str_or_empty(dget(d, "original")),
        label: str_or_empty(dget(d, "label")),
        backup: if truthy(dget(d, "backup")) { Some("backup".into()) } else { None },
    })
}

pub fn entry_json(e: &Entry) -> J {
    jdict(vec![
        ("rel", js(&e.rel)),
        ("family", js(&e.family)),
        ("version", js(&e.version)),
        ("state", js(&e.state)),
        ("original", js(&e.original)),
        ("label", js(&e.label)),
        ("backup", J::Bool(e.backup.is_some())),
    ])
}

pub fn dlss_read(c: &dyn Backend, g: &G, fresh: bool, procs: &J) -> PyResult<J> {
    // No settle() here: a scan runs beside installs and other jobs, and
    // settle changes files. update() and restore() settle under busy.
    let stamp = dlss_stamp(g);
    let entries = c.du_scan(g, fresh)?;
    let (ac, found) = if !entries.is_empty() { unpack2(&c.du_anticheat_info(g)?)? } else { (js(""), js("")) };
    let at = c.time();
    let running = if !entries.is_empty() { c.du_running(g, procs)? } else { js("") };
    Ok(jdict(vec![
        ("name", js(&g.name())),
        ("at", J::Float(at)),
        ("entries", J::List(entries.iter().map(entry_json).collect())),
        ("anticheat", ac),
        ("anticheat_found", found),
        ("stamp", J::Float(stamp)),
        ("running", running),
        ("notes", J::List(vec![])),
    ]))
}

fn dict_mut<'a>(d: &'a mut J, k: &str) -> Option<&'a mut J> {
    match d {
        J::Dict(x) => x.0.iter_mut().find(|(kk, _)| matches!(kk, J::Str(s) if s == k)).map(|(_, v)| v),
        _ => None,
    }
}

fn first_line_of(text: &str) -> String {
    py::splitlines(py::strip(text)).first().map(|s| s.to_string()).unwrap_or_default()
}

fn rank(r: &Row) -> (bool, bool, String) {
    // what can be updated now first, then what is behind but needs a look
    // (anti-cheat, running), then the rest
    let now = !r.behind.is_empty() && r.anticheat.is_empty() && !r.held.truthy() && r.running.is_empty();
    (!now, r.behind.is_empty(), py::lower(&r.g.name()))
}

fn rank_cmp(a: &(bool, bool, String), b: &(bool, bool, String)) -> std::cmp::Ordering {
    a.0.cmp(&b.0).then(a.1.cmp(&b.1)).then_with(|| a.2.chars().cmp(b.2.chars()))
}

impl Ctl {
    pub fn dlss_state(&mut self, c: &dyn Backend) -> PyResult<&mut J> {
        if self.dlss.data.is_none() {
            self.dlss.data = Some(c.du_load_cache()?);
        }
        Ok(self.dlss.data.as_mut().unwrap())
    }

    pub fn dlss_games(&mut self, c: &dyn Backend) -> Vec<G> {
        // A game hidden in the library is one the person set aside: it is not
        // listed here and "update all" does not change its files.
        let hid = self.hidden(c);
        self.lib
            .all_games
            .iter()
            .filter(|g| !g.kind_is("video") && g.has_exe() && !hid.contains(&g.folder()))
            .cloned()
            .collect()
    }

    pub fn dlss_newest(&mut self, c: &dyn Backend) -> PyResult<J> {
        let data = self.dlss_state(c)?;
        let n = get_py(data, "newest")?.cloned().unwrap_or(J::Null);
        Ok(if is_dict(&n) { n } else { J::Dict(Dict::new()) })
    }

    /// What the last scan said about this game, with the page's verdicts added.
    pub fn dlss_row(&mut self, c: &dyn Backend, g: &G) -> PyResult<Option<Row>> {
        let data = self.dlss_state(c)?;
        // FIXED (ctl-dlss-scan): "games" that is not a dict, "entries" that
        // is not a list, are no scan; core/ raised AttributeError/TypeError
        // (or read a string's characters as entries).
        let gm = match get_py(data, "games")? {
            Some(x) if is_dict(x) => x.clone(),
            _ => J::Dict(Dict::new()),
        };
        let info = get_py(&gm, &g.folder())?.cloned().unwrap_or(J::Null);
        if !is_dict(&info) || !truthy(dget(&info, "entries")) || !matches!(dget(&info, "entries"), Some(J::List(_))) {
            return Ok(None);
        }
        let news = self.dlss_newest(c)?;
        let mut entries = vec![];
        for d in iter_j(dget(&info, "entries").unwrap())? {
            if is_dict(&d) {
                entries.push(dlss_entry(&g.folder(), &d)?);
            }
        }
        let mut behind = vec![];
        for e in &entries {
            if dlss5_dlssupdate::outdated(e, dget(&news, &e.family))? {
                behind.push(e.clone());
            }
        }
        let held = c.du_held(g)?;
        let restorable = entries.iter().any(|e| e.backup.is_some() || e.state == UPDATED);
        Ok(Some(Row {
            g: g.clone(),
            entries,
            behind,
            news,
            anticheat: str_or_empty(dget(&info, "anticheat")),
            running: str_or_empty(dget(&info, "running")),
            anticheat_found: str_or_empty(dget(&info, "anticheat_found")),
            held,
            restorable,
        }))
    }

    pub fn dlss_rows(&mut self, c: &dyn Backend) -> PyResult<Vec<Row>> {
        let mut rows = vec![];
        for g in self.dlss_games(c) {
            if let Some(r) = self.dlss_row(c, &g)? {
                rows.push(r);
            }
        }
        // Ordered once per scan, then kept: a row that jumps down the moment
        // its update ends (and again for every game of "update all") loses
        // the person's place. New rows go after the ordered ones.
        let data = self.dlss_state(c)?;
        let ord = match get_py(data, "order")? {
            Some(x) if x.truthy() => x.clone(),
            _ => J::List(vec![]),
        };
        let mut order = Dict::new();
        for (i, f) in iter_j(&ord)?.into_iter().enumerate() {
            if !pj::hashable(&f) {
                return Err(PyErr::new("TypeError", "unhashable type"));
            }
            order.set(f, ji(i as i64));
        }
        let n = order.len() as i64;
        let keys: Vec<(i64, (bool, bool, String))> = rows
            .iter()
            .map(|r| {
                let i = order.get(&js(&r.g.folder())).and_then(|x| if let J::Int(i) = x { i.to_i64() } else { None });
                (i.unwrap_or(n), rank(r))
            })
            .collect();
        let mut idx: Vec<usize> = (0..rows.len()).collect();
        idx.sort_by(|&a, &b| keys[a].0.cmp(&keys[b].0).then_with(|| rank_cmp(&keys[a].1, &keys[b].1)));
        Ok(idx.into_iter().map(|i| rows[i].clone()).collect())
    }

    /// What "update all" takes: behind, no anti-cheat, not kept, not running.
    pub fn dlss_todo(&mut self, c: &dyn Backend) -> PyResult<Vec<Row>> {
        Ok(self
            .dlss_rows(c)?
            .into_iter()
            .filter(|r| !r.behind.is_empty() && r.anticheat.is_empty() && !r.held.truthy() && r.running.is_empty())
            .collect())
    }

    /// "keep its own" / "allow updates" on a game's row (#856).
    pub fn dlss_toggle_hold(&mut self, v: &mut dyn Window, c: &dyn Backend, g: &G) -> PyResult<()> {
        let on = !c.du_held(g)?.truthy();
        c.du_set_held(g, on)?;
        v.status(&format!(
            "{}: update all will {}",
            g.name(),
            if on { "leave it as it is" } else { "update it again" }
        ));
        v.refresh("dlss", false);
        v.refresh("game", false);
        Ok(())
    }

    /// The game page's line, when this game's DLSS is behind: "dlss 3.7.20 -> 310.9.1".
    pub fn dlss_line(&mut self, c: &dyn Backend, g: &G) -> PyResult<String> {
        let Ok(r) = self.dlss_row(c, g) else { return Ok(String::new()) };
        let Some(r) = r else { return Ok(String::new()) };
        if r.behind.is_empty() {
            return Ok(String::new());
        }
        let e = &r.behind[0];
        let fam = match get_py(&r.news, &e.family)? {
            Some(x) => x.clone(),
            None => J::Dict(Dict::new()),
        };
        let new = get_py(&fam, "version")?.cloned().unwrap_or(js(""));
        let fams: std::collections::BTreeSet<&str> = r.behind.iter().map(|x| x.family.as_str()).collect();
        let n = fams.len() as i64 - 1;
        let more = if n > 0 { format!(" and {n} more") } else { String::new() };
        let name = match e.family.as_str() {
            "dlss" => "dlss",
            "dlssg" => "frame generation",
            _ => "ray reconstruction",
        };
        let held = if !r.anticheat.is_empty() {
            format!(" - {}", py::lower(&r.anticheat))
        } else if r.held.truthy() {
            " - kept as it is".into()
        } else {
            String::new()
        };
        Ok(format!("{name} {} -> {}{more}{held}", e.version, pstr(&new)))
    }

    /// An anti-cheat game's line is drawn without the accent: not a suggestion.
    pub fn dlss_line_quiet(&mut self, c: &dyn Backend, g: &G) -> PyResult<bool> {
        Ok(self.dlss_row(c, g)?.map(|r| !r.anticheat.is_empty() || r.held.truthy()).unwrap_or(false))
    }

    /// At start: read the games quietly when the last read is old, so a
    /// game page can point out an older DLSS without the dlss page ever
    /// having been opened.
    pub fn dlss_background(&mut self, v: &mut dyn Window, c: &dyn Backend) {
        let r = (|| -> PyResult<()> {
            if self.lib.scanning || v.job_busy() {
                // the library is still being read, or an install runs: later
                v.after(15000, Timer::DlssBackground);
            } else if self.dlss_due(c)? {
                self.dlss_scan(v, c, false)?;
            }
            Ok(())
        })();
        if r.is_err() {
            c.log_exception("starting the dlss read");
        }
    }

    /// Which listed games are running now - one process snapshot, on a worker.
    pub fn dlss_recheck_running(&mut self, v: &mut dyn Window, c: &dyn Backend) -> PyResult<()> {
        let rows = self.dlss_rows(c)?;
        if rows.is_empty() || self.dlss.scanning {
            return Ok(());
        }
        let gs: Vec<G> = rows.into_iter().map(|r| r.g).collect();
        v.spawn(Box::new(move |c, post| {
            let r = (|| -> PyResult<J> {
                let procs = c.watch_procs()?;
                let mut now = Dict::new();
                for g in &gs {
                    now.set(js(&g.folder()), c.du_running(g, &procs)?);
                }
                Ok(J::Dict(now))
            })();
            if let Ok(now) = r {
                post(Msg::DlssRunning(now));
            }
        }));
        Ok(())
    }

    pub(crate) fn on_dlssrunning(&mut self, v: &mut dyn Window, c: &dyn Backend, now: J) -> PyResult<()> {
        let data = self.dlss_state(c)?;
        let J::Dict(now) = now else { return Ok(()) };
        let truthy_games = truthy(get_py(data, "games")?);
        if truthy_games && !is_dict(get_py(data, "games")?.unwrap()) {
            // (data.get("games") or {}).get(...) on a list
            if !now.is_empty() {
                return Err(PyErr::new("AttributeError", "get"));
            }
            return Ok(());
        }
        let mut changed = false;
        if truthy_games {
            let games = dict_mut(data, "games").unwrap();
            for (folder, name) in now.0.iter() {
                let Some(info) = dict_mut(games, &pstr(folder)) else { continue };
                if !is_dict(info) {
                    continue;
                }
                let cur = match dget(info, "running") {
                    Some(x) if x.truthy() => x.clone(),
                    _ => js(""),
                };
                if !jeq(&cur, name) {
                    dset(info, "running", name.clone());
                    changed = true;
                }
            }
        }
        if changed {
            v.refresh("dlss", false);
        }
        Ok(())
    }

    /// Should opening the page start a scan by itself?
    pub fn dlss_due(&mut self, c: &dyn Backend) -> PyResult<bool> {
        if self.dlss.scanning || !self.have_library() {
            return Ok(false);
        }
        let now = c.time();
        let data = self.dlss_state(c)?.clone();
        let at = get_py(&data, "at")?.cloned().unwrap_or(J::Null);
        if !at.truthy() || now - at.to_float().map_err(|e| PyErr::new(e, "float"))? > RESCAN_AFTER {
            return Ok(true);
        }
        let seen = seen_set(&data)?;
        // A game whose bitness is not read yet (the library is enriching it)
        // cannot be read either; it becomes due once it is known.
        Ok(self
            .dlss_games(c)
            .iter()
            .filter(|g| !matches!(g.bitness(), J::Null))
            .any(|g| !seen.iter().any(|s| jeq(s, &js(&g.folder())))))
    }

    /// One game read again after something changed its files (a DLSS 5
    /// install or uninstall, autopilot, a library-wide update), so its page
    /// and row do not show the build from before.
    ///
    /// Called for many games in a row: they queue, and one worker reads them
    /// one after another instead of a thread and a walk per call at once. A
    /// game already queued is not queued twice.
    pub fn dlss_reread(&mut self, v: &mut dyn Window, c: &dyn Backend, g: Option<&G>) -> PyResult<()> {
        let Some(g) = g else { return Ok(()) };
        if !jeq(&g.bitness(), &ji(64)) {
            return Ok(());
        }
        let data = self.dlss_state(c)?;
        if !truthy(get_py(data, "games")?) {
            return Ok(());
        }
        {
            let mut q = self.dlss.reread.lock().unwrap_or_else(|e| e.into_inner());
            if q.q.iter().any(|x| x.folder() == g.folder()) {
                return Ok(());
            }
            q.q.push(g.clone());
            if q.rereading {
                return Ok(());
            }
            q.rereading = true;
        }
        let rq = self.dlss.reread.clone();
        v.spawn(Box::new(move |c, post| loop {
            // the queue and the flag change together, so a game queued
            // while the worker is finishing is never left unread
            let one = {
                let mut q = rq.lock().unwrap_or_else(|e| e.into_inner());
                if q.q.is_empty() {
                    q.rereading = false;
                    return;
                }
                q.q.remove(0)
            };
            match dlss_read(c, &one, true, &J::Null) {
                Ok(row) => post(Msg::DlssOne(one.folder(), row)),
                Err(_) => c.log_exception(&format!("reading the DLSS files of {} again", one.name())),
            }
        }));
        Ok(())
    }

    pub(crate) fn on_dlssone(&mut self, v: &mut dyn Window, c: &dyn Backend, folder: String, row: J) -> PyResult<()> {
        let scanning = self.dlss.scanning;
        let data = self.dlss_state(c)?;
        if !matches!(get_py(data, "games")?, Some(J::Dict(_))) {
            return Ok(());
        }
        if scanning {
            // the scan's answer replaces the whole table and may have read
            // this game before its files changed: this row goes on top of it
            self.dlss.late.set(js(&folder), row.clone());
        }
        let data = self.dlss.data.as_mut().unwrap();
        dset(dict_mut(data, "games").unwrap(), &folder, row);
        if c.du_save_cache(self.dlss.data.as_ref().unwrap()).is_err() {
            c.log_exception("saving the dlss read");
        }
        v.refresh("dlss", false);
        v.refresh("game", true);
        Ok(())
    }

    pub fn dlss_scan(&mut self, v: &mut dyn Window, c: &dyn Backend, fresh: bool) -> PyResult<()> {
        if self.dlss.scanning || self.dlss.job.is_some() {
            return Ok(());
        }
        if v.job_busy() {
            v.status("another job is running - the games are read when it ends");
            return Ok(());
        }
        if self.lib.scanning {
            // The library scan re-reads games while this would read them: a
            // game mid-enrich has no bitness yet, and was counted "32-bit
            // skipped" for a day. Read once the library is done.
            v.status("the library is being read - the dlss files are read when it ends");
            self.dlss_after_library(v, fresh);
            return Ok(());
        }
        let gs = self.dlss_games(c);
        if gs.is_empty() {
            return Ok(());
        }
        let data = self.dlss_state(c)?.clone();
        // Only the day-old read and "check again" read every game. A read
        // started because the library has new games reads those, and the
        // games whose folder changed since their last read.
        let partial = !fresh && {
            let at = get_py(&data, "at")?.cloned().unwrap_or(J::Null);
            at.truthy()
                && matches!(get_py(&data, "games")?, Some(J::Dict(_)))
                && c.time() - at.to_float().map_err(|e| PyErr::new(e, "float"))? <= RESCAN_AFTER
        };
        let seen_before = if partial { seen_set(&data)? } else { vec![] };
        let mut stamps: Vec<(String, J)> = vec![];
        if partial {
            if let Some(J::Dict(gd)) = dget(&data, "games") {
                for (f, x) in gd.0.iter() {
                    let s = if is_dict(x) { dget(x, "stamp").cloned().unwrap_or(J::Null) } else { J::Null };
                    stamps.push((pstr(f), s));
                }
            }
        }
        self.dlss.scanning = true;
        self.dlss.late = Dict::new();
        self.dlss.seen = J::List(vec![ji(0), ji(gs.len() as i64), js("")]);
        v.refresh("dlss", false);
        v.spawn(Box::new(move |c, post| {
            let news = (|| -> PyResult<J> {
                let nw = c.du_newest(fresh)?;
                let J::Dict(nd) = &nw else {
                    return Err(PyErr::new("AttributeError", "items"));
                };
                let mut out = Dict::new();
                for (f, e) in nd.0.iter() {
                    let label = get_py(e, "label")?.cloned().unwrap_or(js(""));
                    let version = get_py(e, "version")?.cloned().unwrap_or(js(""));
                    out.set(f.clone(), jdict(vec![("label", label), ("version", version)]));
                }
                Ok(J::Dict(out))
            })();
            let news = news.unwrap_or_else(|_| {
                c.log_exception("reading NVIDIA's newest DLSS builds");
                J::Dict(Dict::new())
            });
            let procs = c.watch_procs().unwrap_or(J::List(vec![]));
            let known: Vec<&G> = gs.iter().filter(|g| !matches!(g.bitness(), J::Null)).collect();
            let x86 = known.iter().filter(|g| !jeq(&g.bitness(), &ji(64))).count();
            let mut todo: Vec<&G> = known.iter().copied().filter(|g| jeq(&g.bitness(), &ji(64))).collect();
            if partial {
                todo.retain(|g| {
                    let f = g.folder();
                    !seen_before.iter().any(|s| jeq(s, &js(&f)))
                        || !jeq(
                            stamps.iter().rev().find(|(k, _)| *k == f).map(|(_, s)| s).unwrap_or(&J::Null),
                            &J::Float(dlss_stamp(g)),
                        )
                });
            }
            let mut out = Dict::new();
            let n = todo.len();
            for (i, g) in todo.iter().enumerate() {
                post(Msg::DlssSeen(J::List(vec![ji(i as i64), ji(n as i64), js(&g.name())])));
                match dlss_read(c, g, fresh, &procs) {
                    Ok(row) => out.set(js(&g.folder()), row),
                    Err(_) => c.log_exception(&format!("reading the DLSS files of {}", g.name())),
                }
            }
            // an unread bitness is neither checked nor skipped: not in `seen`,
            // so the game is read once the library knows it
            post(Msg::DlssScanned(jdict(vec![
                ("at", J::Float(c.time())),
                ("newest", news),
                ("games", J::Dict(out)),
                ("x86", ji(x86 as i64)),
                ("seen", J::List(known.iter().map(|g| js(&g.folder())).collect())),
                ("partial", J::Bool(partial)),
            ])));
        }));
        Ok(())
    }

    /// One read, started when the library scan ends - however often asked.
    fn dlss_after_library(&mut self, v: &mut dyn Window, fresh: bool) {
        self.dlss.wait_fresh = self.dlss.wait_fresh || fresh;
        if self.dlss.waiting {
            return;
        }
        self.dlss.waiting = true;
        v.after(2000, Timer::DlssAfterLibrary);
    }

    pub(crate) fn dlss_after_library_again(&mut self, v: &mut dyn Window, c: &dyn Backend) {
        if self.lib.scanning {
            v.after(2000, Timer::DlssAfterLibrary);
            return;
        }
        self.dlss.waiting = false;
        let f = std::mem::take(&mut self.dlss.wait_fresh);
        let r = (|| -> PyResult<()> {
            if f || self.dlss_due(c)? {
                self.dlss_scan(v, c, f)?;
            }
            Ok(())
        })();
        if r.is_err() {
            c.log_exception("reading the dlss files after the library scan");
        }
    }

    pub(crate) fn on_dlssseen(&mut self, v: &mut dyn Window, payload: J) {
        self.dlss.seen = payload;
        if v.page() == "dlss" {
            v.dlss_progress();
        }
    }

    pub(crate) fn on_dlssscanned(&mut self, v: &mut dyn Window, c: &dyn Backend, mut data: J) -> PyResult<()> {
        let old = self.dlss_state(c)?.clone();
        if !truthy(get_py(&data, "newest")?) {
            // offline: the rows are new, the newest builds are what was known
            let n = match get_py(&old, "newest")? {
                Some(x) if x.truthy() => x.clone(),
                _ => J::Dict(Dict::new()),
            };
            dset(&mut data, "newest", n);
            dset(&mut data, "offline", J::Bool(true));
        }
        let partial = match &mut data {
            J::Dict(d) => d.pop(&js("partial")).map(|x| x.truthy()).unwrap_or(false),
            _ => false,
        };
        if partial {
            // the games read now go over the last full read, which keeps its
            // time: the day-old read of every game still comes when it is due
            let og = match get_py(&old, "games")? {
                Some(x) if x.truthy() => x.clone(),
                _ => J::Dict(Dict::new()),
            };
            let mut rows = og.to_dict().map_err(|e| PyErr::new(e, "dict"))?;
            if let Some(J::Dict(new)) = dget(&data, "games") {
                for (k, x) in new.0.iter() {
                    rows.set(k.clone(), x.clone());
                }
            }
            dset(&mut data, "games", J::Dict(rows));
            let at = match get_py(&old, "at")? {
                Some(x) if x.truthy() => x.clone(),
                _ => dget(&data, "at").cloned().unwrap_or(J::Null),
            };
            dset(&mut data, "at", at);
        }
        // rows a re-read took while this ran are newer than what it read
        let late = std::mem::take(&mut self.dlss.late);
        if let Some(J::Dict(gd)) = dict_mut(&mut data, "games") {
            for (k, x) in late.0 {
                gd.set(k, x);
            }
        }
        self.dlss.data = Some(data);
        self.dlss.scanning = false;
        dset(self.dlss.data.as_mut().unwrap(), "order", J::List(vec![]));
        let mut rows = self.dlss_rows(c)?;
        let keys: Vec<_> = rows.iter().map(rank).collect();
        let mut idx: Vec<usize> = (0..rows.len()).collect();
        idx.sort_by(|&a, &b| rank_cmp(&keys[a], &keys[b]));
        rows = idx.into_iter().map(|i| rows[i].clone()).collect();
        let order = J::List(rows.iter().map(|r| js(&r.g.folder())).collect());
        dset(self.dlss.data.as_mut().unwrap(), "order", order);
        c.du_save_cache(self.dlss.data.as_ref().unwrap())?;
        let mut n = 0;
        if let Some(J::Dict(gd)) = dget(self.dlss.data.as_ref().unwrap(), "games") {
            for (_, x) in gd.0.iter() {
                if truthy(get_py(x, "entries")?) {
                    n += 1;
                }
            }
        }
        let behind = self.dlss_rows(c)?.iter().filter(|r| !r.behind.is_empty()).count();
        v.status(&(dlss5_i18n::tn!("status.dlss_ship", n)
            + &if behind > 0 { dlss5_i18n::tn!("status.dlss_behind", behind) } else { String::new() }));
        v.refresh("dlss", false);
        v.refresh("game", false);
        // a game page's "update" pressed while this read was running
        let pending = self.dlss.pending.take();
        if let Some(p) = pending {
            if let Some(g) = self.dlss_games(c).into_iter().find(|x| x.folder() == p) {
                self.dlss_update(v, c, &g, &J::Null)?;
            }
        }
        Ok(())
    }

    // ------------------------------------------------------------ update / restore
    fn dlss_can_start(&mut self, v: &mut dyn Window) -> bool {
        if self.dlss.job.is_some() || self.dlss.scanning {
            return false;
        }
        if v.job_busy() {
            v.status("another job is running - the dlss files wait for it");
            return false;
        }
        true
    }

    pub fn dlss_update(&mut self, v: &mut dyn Window, c: &dyn Backend, g: &G, families: &J) -> PyResult<()> {
        if !self.dlss_can_start(v) {
            return Ok(());
        }
        let r = self.dlss_row(c, g)?;
        let mut allow = false;
        match &r {
            Some(r) if !r.anticheat.is_empty() => {
                let found = if !r.anticheat_found.is_empty() { format!(" ({})", r.anticheat_found) } else { String::new() };
                if !v.ask(
                    &format!("{} - update anyway?", r.anticheat),
                    &format!(
                        "{} ships {}{found}. An anti-cheat can read a changed DLSS file as tampering, and online that \
                         can mean a ban. The game's own files are kept either way.",
                        g.name(),
                        r.anticheat
                    ),
                    &dlss5_i18n::t!("btn.update_anyway"),
                    &dlss5_i18n::t!("btn.cancel"),
                    true,
                ) {
                    return Ok(());
                }
                allow = true;
                // the question is modal, but timers are not: a job may have begun meanwhile
                if !self.dlss_can_start(v) {
                    return Ok(());
                }
            }
            Some(r) if r.held.truthy() => {
                if !v.ask(
                    &format!("{} is kept as it is - update anyway?", g.name()),
                    "You marked this game to keep its own DLSS files, so update all leaves it out. The game's own \
                     files are kept beside the new ones either way.",
                    &dlss5_i18n::t!("btn.update_anyway"),
                    &dlss5_i18n::t!("btn.cancel"),
                    false,
                ) {
                    return Ok(());
                }
                if !self.dlss_can_start(v) {
                    return Ok(());
                }
            }
            _ => {}
        }
        self.dlss_start(v, g, "update", families.clone(), allow);
        Ok(())
    }

    pub fn dlss_restore(&mut self, v: &mut dyn Window, g: &G) {
        if !self.dlss_can_start(v) {
            return;
        }
        self.dlss_start(v, g, "restore", J::Null, false);
    }

    /// The game page's link: the dlss page, with this game's update running on it.
    ///
    /// Opening the page can start a read of every game (a day-old read, a
    /// new game); the update then waits for it instead of being dropped.
    pub fn dlss_update_from_game(&mut self, v: &mut dyn Window, c: &dyn Backend, g: &G) -> PyResult<()> {
        v.show("dlss");
        if self.dlss.scanning {
            self.dlss.pending = Some(g.folder());
            v.status(&format!("{}: the update starts when the games are read", g.name()));
            return Ok(());
        }
        self.dlss_update(v, c, g, &J::Null)
    }

    pub fn dlss_update_all(&mut self, v: &mut dyn Window, c: &dyn Backend) -> PyResult<()> {
        if !self.dlss_can_start(v) {
            return Ok(());
        }
        let todo = self.dlss_todo(c)?;
        if todo.is_empty() {
            return Ok(());
        }
        let mut names = todo.iter().take(4).map(|r| r.g.name()).collect::<Vec<_>>().join(", ");
        if todo.len() > 4 {
            names += &format!(" and {} more", todo.len() - 4);
        }
        if !v.ask(
            &dlss5_i18n::tn!("ask.update_dlss.title", todo.len()),
            &format!("{names}.\n\n{}", dlss5_i18n::t!("ask.update_dlss.body")),
            &dlss5_i18n::t!("btn.update"),
            &dlss5_i18n::t!("btn.cancel"),
            false,
        ) {
            return Ok(());
        }
        if !self.dlss_can_start(v) {
            return Ok(());
        }
        self.dlss.queue = todo[1..].iter().map(|r| r.g.folder()).collect();
        self.dlss.batch = Some(Batch::default());
        let first = todo[0].g.clone();
        self.dlss_start(v, &first, "update", J::Null, false);
        Ok(())
    }

    fn dlss_start(&mut self, v: &mut dyn Window, g: &G, what: &str, families: J, allow: bool) {
        let folder = g.folder();
        self.dlss.job = Some(folder.clone());
        self.dlss.pct = -1;
        // The same flag install, autopilot and uninstall wait for: two writers
        // of one runtime at once is how the game's own file gets lost.
        v.set_job_busy(true);
        v.set_job_action("dlss");
        self.dlss.results.retain(|(f, _)| *f != folder);
        v.busy(&format!("{} dlss in {}...", if what == "update" { "updating" } else { "restoring" }, g.name()));
        v.refresh("dlss", false);
        let (g, what) = (g.clone(), what.to_string());
        v.spawn(Box::new(move |c, post| {
            let mut last = 0.0f64;
            let rep = {
                let mut prog = |done: i64, total: i64| {
                    let now = c.monotonic();
                    if total != 0 && (now - last > 0.15 || done >= total) {
                        last = now;
                        post(Msg::DlssProg(folder.clone(), (done as f64 * 100.0 / total as f64) as i64));
                    }
                };
                if what == "update" {
                    c.du_update(&g, &families, allow, &mut prog)
                } else {
                    c.du_restore(&g)
                }
            };
            let rep = rep.unwrap_or_else(|e| {
                c.log_exception(&format!("dlss {what} in {}", g.name()));
                let t = first_line_of(&e.msg);
                UReport { error: if t.is_empty() { e.cls.clone() } else { t }, ..Default::default() }
            });
            let row = dlss_read(c, &g, false, &J::Null).ok();
            post(Msg::DlssDone(folder, what, rep, row));
        }));
    }

    pub(crate) fn on_dlssprog(&mut self, v: &mut dyn Window, folder: &str, pct: i64) {
        if self.dlss.job.as_deref() == Some(folder) {
            self.dlss.pct = pct;
            if v.page() == "dlss" {
                v.dlss_job_progress();
            }
        }
    }

    pub(crate) fn on_dlssdone(&mut self, v: &mut dyn Window, c: &dyn Backend, folder: String, what: String,
                              rep: UReport, row: Option<J>) -> PyResult<()> {
        let r = self.dlss_done(v, c, folder, what, rep, row);
        if r.is_err() {
            // whatever went wrong drawing the answer, the job is over: a
            // "working" row and a stuck flag would block every later job
            self.dlss.job = None;
            self.dlss.pct = -1;
            self.dlss.queue = vec![];
            self.dlss.batch = None;
            v.set_job_busy(false);
            v.set_job_action("");
            v.busy("");
        }
        r
    }

    fn dlss_done(&mut self, v: &mut dyn Window, c: &dyn Backend, folder: String, what: String, rep: UReport,
                 row: Option<J>) -> PyResult<()> {
        let mut row = row;
        self.dlss_state(c)?;
        if let Some(rw) = &mut row {
            if rep.refused == R_RUNNING {
                let cur = dget(rw, "running").cloned().unwrap_or(J::Null);
                let val = if cur.truthy() { cur } else { js(rep.error.split(" is running").next().unwrap_or("")) };
                dset(rw, "running", val);
            }
            let data = self.dlss_state(c)?;
            let J::Dict(dd) = data else {
                return Err(PyErr::new("AttributeError", "setdefault"));
            };
            if dd.get_str("games").is_none() {
                dd.set(js("games"), J::Dict(Dict::new()));
            }
            match dict_mut(data, "games") {
                Some(J::Dict(gd)) => gd.set(js(&folder), rw.clone()),
                _ => return Err(PyErr::new("TypeError", "item assignment")),
            }
            c.du_save_cache(self.dlss.data.as_ref().unwrap())?;
        }
        let name = match row.as_ref().and_then(|r| dget(r, "name")) {
            Some(x) if x.truthy() => pstr(x),
            _ => pp::name(&folder),
        };
        if let Some(g_) = v.shown_game() {
            if !rep.done.is_empty() && g_.folder() == folder {
                // a runtime was swapped or put back: the last answer read the old one (#761's class)
                v.forget_diagnosis();
            }
        }
        let text;
        if rep.ok() {
            // The row's own lines already show the versions; what the row adds
            // is a note the person has to know (a launcher put its file back,
            // a backup was gone), else one word.
            let done = if !rep.done.is_empty() {
                if what == "update" { "updated" } else { "the game's own files are back" }
            } else {
                ""
            };
            text = if !done.is_empty() {
                done.to_string()
            } else if !rep.notes.is_empty() {
                rep.notes[0].clone()
            } else if !rep.skipped.is_empty() {
                rep.skipped[0].clone()
            } else {
                "nothing to change".to_string()
            };
            let all: Vec<String> = rep.done.iter().chain(&rep.notes).chain(&rep.skipped).cloned().collect();
            v.write(&format!("{name}: {}", all.join("; ")), "ok");
        } else {
            // the row names the file inside the game; the log keeps the whole path
            let mut t = rep
                .error
                .replace(&format!("{folder}\\"), "")
                .replace(&format!("{folder}/"), "")
                .replace(folder.as_str(), "the game folder");
            if !rep.done.is_empty() {
                // part of it went through: say so, above the part that did not
                let moved = rep.done.iter().map(|l| l.split("  ").next().unwrap_or("")).collect::<Vec<_>>().join(", ");
                t = format!("{moved} updated; {t}");
            }
            text = t;
            let all: Vec<String> = rep.done.iter().cloned().chain([rep.error.clone()]).collect();
            v.write(&format!("{name}: {}", all.join("; ")), "err");
        }
        let ok = rep.ok();
        if let Some(slot) = self.dlss.results.iter_mut().find(|(f, _)| *f == folder) {
            slot.1 = (ok, text.clone());
        } else {
            self.dlss.results.push((folder.clone(), (ok, text.clone())));
        }
        v.set_job_busy(false);
        v.set_job_action("");
        if let Some(b) = &mut self.dlss.batch {
            if ok && !rep.done.is_empty() {
                b.done += 1;
            } else if !ok {
                b.failed.push(name.clone());
            }
        }
        self.dlss.job = None;
        self.dlss.pct = -1;
        let mut nxt = None;
        while !self.dlss.queue.is_empty() && nxt.is_none() {
            let f = self.dlss.queue.remove(0);
            nxt = self.dlss_games(c).into_iter().find(|g| g.folder() == f);
        }
        if let Some(n) = nxt {
            self.dlss_start(v, &n, "update", J::Null, false);
            return Ok(());
        }
        v.busy("");
        match self.dlss.batch.take() {
            Some(b) => {
                let failed = if !b.failed.is_empty() {
                    format!(
                        ", {} failed - {}",
                        b.failed.len(),
                        b.failed.iter().take(3).cloned().collect::<Vec<_>>().join(", ")
                    )
                } else {
                    String::new()
                };
                v.status(&format!("dlss: {} updated{failed}", b.done));
            }
            None => v.status(&format!("{name}: {}", first_line_of(&text))),
        }
        v.refresh("dlss", false);
        v.refresh("game", false);
        Ok(())
    }
}

/// set(data.get("seen") or [])
fn seen_set(data: &J) -> PyResult<Vec<J>> {
    let s = match get_py(data, "seen")? {
        Some(x) if x.truthy() => x.clone(),
        _ => J::List(vec![]),
    };
    let items = iter_j(&s)?;
    if items.iter().any(|x| !pj::hashable(x)) {
        return Err(PyErr::new("TypeError", "unhashable type"));
    }
    Ok(items)
}
