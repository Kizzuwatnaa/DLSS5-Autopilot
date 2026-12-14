//! Fetching an RTX Remix mod from its own GitHub release and putting it in.
//! A port of core/remixdl.py.
//!
//! Only a mod published as a plain .zip on the author's own GitHub releases
//! is fetched, and nothing is extracted blind: `remix_root()` finds the
//! directory inside the archive that IS the Remix install (the renderer
//! `.trex/d3d9.dll` beside its configuration) and only that directory's
//! contents go into the game folder. Anything else is refused and the
//! person is sent to the mod's own page.
#![allow(clippy::result_large_err)] // PyErr is a whole Python exception

use std::io::Write;
use std::path::Path;

use dlss5_core::py::err::{PyErr, PyResult};
use dlss5_core::py::json as pyjson;
use dlss5_core::py::val::{self, str_of, truthy};
use dlss5_core::py::zip::ZipFile;
use dlss5_core::py::{fs as pyfs, os as pyos, path as pp};
use dlss5_net::Net;

pub use dlss5_core::py::url::urlparse;
use serde_json::{json, Value};

// What this tool wrote, so it can take it back out again. Separate from
// dlss5-autopilot.json on purpose: removing DLSS 5 must never remove
// somebody's Remix mod with it.
pub const RECORD: &str = "dlss5-remix-mod.json";
pub const BACKUP_SUFFIX: &str = ".dlss5-autopilot-backup";

// A directory inside the archive is the Remix install when it carries the
// runtime the game loads and the configuration beside it.
pub const RUNTIME: [&str; 3] = ["d3d9.dll", "dinput8.dll", "ddraw.dll"];
pub const CONF: [&str; 2] = ["rtx.conf", "dxvk.conf"];

/// NotAModError: the release exists but nothing in it is a Remix install.
fn not_a_mod(msg: impl Into<String>) -> PyErr {
    PyErr::new("NotAModError", msg)
}

/// A release asset that holds a Remix install.
#[derive(Clone, Debug)]
pub struct Fetch {
    pub tag: Value,
    pub name: String,
    pub url: Value,
    pub size: Value,
}

impl Fetch {
    pub fn to_json(&self) -> Value {
        json!({"tag": self.tag, "name": self.name, "url": self.url, "size": self.size, "root": "", "lands": []})
    }
}

/// "owner/name" for a github.com project URL, else "".
pub fn repo_of(url: &str) -> PyResult<String> {
    let (_, netloc, path) = urlparse(url)?;
    if !netloc.contains("github.com") {
        return Ok(String::new());
    }
    let parts: Vec<&str> = path.split('/').filter(|s| !s.is_empty()).collect();
    Ok(if parts.len() >= 2 { format!("{}/{}", parts[0], parts[1]) } else { String::new() })
}

// ---------------------------------------------------------------- the archive

fn chars_drop_end(s: &str, n: usize) -> String {
    let c: Vec<char> = s.chars().collect();
    c[..c.len().saturating_sub(n)].iter().collect()
}

fn chars_from(s: &str, n: usize) -> String {
    s.chars().skip(n).collect()
}

/// The directory inside the archive whose contents belong in the game: ""
/// is the archive root, None means it is not a COMPLETE Remix install.
/// "Complete" is strict: the renderer itself, `.trex/d3d9.dll`, has to be
/// there - a bare proxy (Thief Gold, Saints Row 2, Prince of Persia) leaves
/// a game loading a d3d9.dll with nothing behind it.
pub fn remix_root(names: &[String]) -> Option<String> {
    let mut roots: Vec<String> = Vec::new();
    for n in names {
        let l = n.to_lowercase();
        if !l.ends_with(".trex/d3d9.dll") {
            continue;
        }
        // The mod root is the directory holding .trex, whichever level:
        // GTA IV buries it, NFSU2 has it at the root. Shallowest wins.
        let r = if l.contains("/.trex/") { chars_drop_end(n, "/.trex/d3d9.dll".len()) } else { String::new() };
        if !roots.contains(&r) {
            roots.push(r);
        }
    }
    // FIXED (remixdl-root): between two roots of one length the first in
    // the archive wins. core/ sorted a set, so the pick was the set's hash
    // order and could change from one run to the next.
    roots.into_iter().min_by_key(|a| a.chars().count())
}

/// (root inside the zip, the top-level names it would write).
pub fn inspect(zip_path: &Path) -> PyResult<(String, Vec<String>)> {
    let names: Vec<String> =
        ZipFile::open(zip_path)?.filelist.iter().filter(|i| !i.is_dir()).map(|i| i.filename.clone()).collect();
    let Some(root) = remix_root(&names) else {
        return Err(not_a_mod(
            "This release does not carry the Remix renderer itself (no '.trex/d3d9.dll' in it), so it is not a complete install - most \
of these are a small proxy that expects you to download NVIDIA's RTX Remix runtime separately and rename a file by hand first. \
Putting only this in would leave the game loading a d3d9.dll with nothing behind it, so use the mod's own page and follow its \
instructions.",
        ));
    };
    let pre = if root.is_empty() { String::new() } else { format!("{root}/") };
    let mut lands: Vec<String> = Vec::new();
    for n in &names {
        if n.starts_with(&pre) && *n != pre {
            let first = chars_from(n, pre.chars().count()).split('/').next().unwrap_or("").to_string();
            if !lands.contains(&first) {
                lands.push(first);
            }
        }
    }
    lands.sort();
    Ok((root, lands))
}

// ---------------------------------------------------------------- the release

static EMPTY_STR: Value = Value::String(String::new());

/// The newest release asset of this mod that is a .zip. Releases newest
/// first, every .zip considered.
pub fn resolve(net: &Net, mod_url: &str) -> PyResult<Fetch> {
    let repo = repo_of(mod_url)?;
    if repo.is_empty() {
        return Err(not_a_mod("This mod is not published on GitHub, so it cannot be fetched automatically. Use its own page."));
    }
    let rels = net.json_get(&format!("https://api.github.com/repos/{repo}/releases?per_page=10"))?;
    let rels = if rels.is_object() { Value::Array(vec![rels]) } else { rels };
    let list = if truthy(&rels) { val::iter(&rels)? } else { Vec::new() };
    for rel in list {
        let assets = val::get_opt(&rel, "assets")?;
        let assets = if truthy(assets) { val::iter(assets)? } else { Vec::new() };
        for a in assets {
            let name = val::get(&a, "name", &EMPTY_STR)?;
            if !val::as_str(name, "lower")?.to_lowercase().ends_with(".zip") {
                continue;
            }
            let tag = val::get(&rel, "tag_name", &Value::String("?".into()))?.clone();
            let name = val::index(&a, "name")?.as_str().unwrap_or("").to_string();
            let url = val::index(&a, "browser_download_url")?.clone();
            let size = val::get_opt(&a, "size")?;
            let size = if truthy(size) { size.clone() } else { json!(0) };
            return Ok(Fetch { tag, name, url, size });
        }
    }
    Err(not_a_mod("This project publishes no .zip release, so there is nothing to fetch. Use its own page."))
}

/// net.human() of a JSON value, with Python's TypeError for a non-number.
pub fn human(v: &Value) -> PyResult<String> {
    let n = match v {
        Value::Bool(b) => *b as i64 as f64,
        Value::Number(n) => n.as_f64().unwrap_or(0.0),
        _ => {
            return Err(PyErr::new(
                "TypeError",
                format!("'<' not supported between instances of '{}' and 'int'", val::type_name(v)),
            ))
        }
    };
    Ok(dlss5_net::net::human(n))
}

/// Resolve an archive entry inside root_dir, refusing to escape it.
fn safe_target(root_dir: &str, rel: &str) -> PyResult<String> {
    match dlss5_net::net::inside(root_dir, rel, false) {
        Ok(p) => Ok(p.to_string_lossy().into_owned()),
        Err(e) if e.isa("OutsideError") => {
            Err(not_a_mod(format!("The archive tries to write outside the game folder ({rel}) - refused.")))
        }
        Err(e) => Err(e),
    }
}

pub type Progress<'a> = &'a mut dyn FnMut(Value, Value);

/// Download the mod and copy it into the game folder. Returns what it
/// wrote. Refuses when a Remix runtime is already there: that is somebody's
/// working mod, and overwriting it is not this tool's call.
pub fn install(
    net: &Net,
    mod_url: &str,
    game_dir: &str,
    log: &mut dyn FnMut(&str),
    mut progress: Option<Progress>,
) -> PyResult<Vec<String>> {
    let game_dir = pp::pathlib_str(game_dir);
    if dlss5_remix::is_remix_game(Path::new(&game_dir)) {
        return Err(not_a_mod(
            "An RTX Remix mod is already installed in this folder (its .trex runtime is there). Remove it yourself first if you want to \
replace it - overwriting somebody's working mod is not something this tool will do on its own.",
        ));
    }
    let f = resolve(net, mod_url)?;
    log(&format!("      {} ({}, {})", f.name, str_of(&f.tag), human(&f.size)?));
    let url = val::as_str(&f.url, "strip")?;
    let name = format!("remixmod-{}-{}-{}", repo_of(mod_url)?.replace('/', "-"), str_of(&f.tag), f.name);
    let z = match progress.as_mut() {
        Some(p) => {
            let mut dl = |a: i64, b: i64| p(json!(a), json!(b));
            net.download(url, &name, Some(&mut dl), false, 4)?
        }
        None => net.download(url, &name, None, false, 4)?,
    };
    let (root, lands) = inspect(&z)?;
    if !root.is_empty() {
        log(&format!("      the mod sits under {root}/ inside the archive"));
    }
    log(&format!(
        "      into the game folder: {}{}",
        lands.iter().take(6).cloned().collect::<Vec<_>>().join(", "),
        if lands.len() > 6 { " ..." } else { "" }
    ));

    let pre = if root.is_empty() { String::new() } else { format!("{root}/") };
    let plen = pre.chars().count();
    let mut written: Vec<String> = Vec::new();
    let mut backups: Vec<String> = Vec::new();
    let mut complete = false;
    let r = (|| -> PyResult<()> {
        let mut zf = ZipFile::open(&z)?;
        let members: Vec<_> =
            zf.filelist.iter().filter(|i| !i.is_dir() && i.filename.starts_with(&pre) && i.filename != pre).cloned().collect();
        for (i, item) in members.iter().enumerate() {
            let rel = chars_from(&item.filename, plen);
            if rel.is_empty() {
                continue;
            }
            let target = safe_target(&game_dir, &rel)?;
            pyfs::mkdirs(&pp::parent(&target))?;
            let bak = format!("{target}{BACKUP_SUFFIX}");
            if pyfs::is_file(&target)? && !pyfs::exists(&bak)? {
                match pyfs::read_bytes(&target).and_then(|b| pyfs::write_bytes(&bak, &b)) {
                    // from the member's own name: `target` is resolved, and
                    // relative_to raises for a folder behind a junction (#306)
                    Ok(()) => backups.push(format!("{rel}{BACKUP_SUFFIX}").replace('\\', "/")),
                    Err(e) if e.isa("OSError") => log(&format!("      WARNING: could not back up {rel}")),
                    Err(e) => return Err(e),
                }
            }
            // on the record before the first byte: a copy that fails half
            // way still left a file that remove() has to take out
            written.push(rel.replace('\\', "/"));
            let raw = zf.open_member(item, &val::repr_str(&item.filename))?;
            let mut out = pyfs::open_wb(Path::new(&target)).map_err(|e| pyfs::crt_err(&e, &target))?;
            ZipFile::inflate(item, &raw, &mut out)?;
            out.flush().map_err(|e| PyErr::io(&e, Some(Path::new(&target))))?;
            if let Some(p) = progress.as_mut() {
                if members.len() > 50 && i % 25 == 0 {
                    // (percent, text): the download's calls are (bytes, bytes)
                    p(json!((i as f64 * 100.0 / members.len() as f64).trunc() as i64), json!(format!("unpacking {i}/{}", members.len())));
                }
            }
        }
        complete = true;
        Ok(())
    })();
    // Written whatever happened above: a failure part way used to leave
    // every file already copied in the game folder with no record.
    if !written.is_empty() || !backups.is_empty() {
        let rec = pyjson::J::Dict(pyjson::Dict(vec![
            (pyjson::J::s("mod_url"), pyjson::J::s(mod_url)),
            (pyjson::J::s("tag"), pyjson::from_serde(&f.tag)),
            (pyjson::J::s("asset"), pyjson::J::s(&f.name)),
            (pyjson::J::s("files"), pyjson::J::List(written.iter().map(|s| pyjson::J::s(s)).collect())),
            (pyjson::J::s("backups"), pyjson::J::List(backups.iter().map(|s| pyjson::J::s(s)).collect())),
            (pyjson::J::s("complete"), pyjson::J::Bool(complete)),
        ]));
        let text = pyjson::dumps(&rec, Some(2), true).unwrap_or_default();
        let p = pp::pjoin(&game_dir, RECORD);
        match pyos::write_text(Path::new(&p), &text) {
            Ok(()) => {}
            Err(pyos::WriteErr::Os(e)) => log(&format!("      could not write '{RECORD}': {}", pyfs::crt_err(&e, &p).msg)),
            Err(pyos::WriteErr::Encode) => return Err(PyErr::new("UnicodeEncodeError", "surrogates not allowed")),
        }
    }
    r?;
    log(&format!("      {} files written; '{RECORD}' records them so the mod can be taken back out", written.len()));
    Ok(written)
}

/// The record of a mod this tool installed here, or None.
pub fn installed(game_dir: &str) -> PyResult<Option<Value>> {
    let p = pp::pjoin(&pp::pathlib_str(game_dir), RECORD);
    let text = match pyos::read_text_py(Path::new(&p)) {
        Ok(t) => t,
        // FIXED (remixdl-installed): a record that is not UTF-8 is no
        // record; core/ let UnicodeDecodeError out of installed()/remove()
        Err(e) if e.isa("OSError") || e.isa("UnicodeDecodeError") => return Ok(None),
        Err(e) => return Err(e),
    };
    // loads_py, not loads_value: Python reads NaN/Infinity in a record,
    // which loads_value refuses; to_serde recurses as deep as the record
    // nests, so it runs on a thread with room.
    match pyjson::loads_py(&text) {
        Ok(j @ pyjson::J::Dict(_)) => {
            let v = std::thread::Builder::new()
                .stack_size(256 << 20)
                .spawn(move || pyjson::to_serde(&j))
                .ok()
                .and_then(|h| h.join().ok())
                .unwrap_or(Value::Null);
            Ok(Some(v))
        }
        Ok(_) => Ok(None),
        // FIXED (remixdl-installed): ...and so is one nested too deep
        Err(e) if e.isa("JSONDecodeError") || e.isa("RecursionError") => Ok(None),
        Err(e) => Err(e),
    }
}

/// The record's list under `key`; anything that is not a list is no
/// entries (remixdl-remove).
fn listed(rec: &Value, key: &str) -> Vec<Value> {
    match rec.get(key) {
        Some(Value::Array(a)) => a.clone(),
        _ => Vec::new(),
    }
}

/// `rel` resolves inside the game folder (remixdl-remove).
fn within(game_dir: &str, rel: &str) -> bool {
    dlss5_net::net::inside(game_dir, rel, true).is_ok()
}

/// Take out a mod this tool installed, restoring anything it replaced.
pub fn remove(game_dir: &str, log: &mut dyn FnMut(&str)) -> PyResult<Vec<String>> {
    let game_dir = pp::pathlib_str(game_dir);
    let rec = match installed(&game_dir)? {
        Some(r) if truthy(&r) => r,
        _ => {
            return Err(not_a_mod(
                "No record of a Remix mod installed by this tool in this folder, so there is nothing safe to remove.",
            ))
        }
    };
    let mut gone: Vec<String> = Vec::new();
    // FIXED (remixdl-remove): the record is a file another program could
    // write, so every entry is checked before anything is touched: a string,
    // inside the game folder once resolved (an absolute entry is kept when
    // it resolves inside - install() only writes relative member names),
    // and a backup entry must be "<name>.dlss5-autopilot-backup" with a real
    // name in front. core/ deleted "../x" or an absolute "files" entry,
    // restored a "backups" entry over any path, and raised part way (with
    // half the mod already gone) on a short entry, a non-string, or files /
    // backups that were not lists.
    let slen = BACKUP_SUFFIX.chars().count();
    let mut restored: Vec<String> = Vec::new();
    for rel in listed(&rec, "backups") {
        let Some(s) = rel.as_str() else { continue };
        let bak = pp::pjoin(&game_dir, s);
        let oname = chars_drop_end(&pp::name(&bak), slen);
        if !s.ends_with(BACKUP_SUFFIX) || matches!(oname.as_str(), "" | "." | "..") {
            log(&format!("      skipped {s}: not a backup this tool writes"));
            continue;
        }
        if !within(&game_dir, s) {
            log(&format!("      skipped {s}: it is not inside the game folder"));
            continue;
        }
        restored.push(chars_drop_end(s, slen));
        let orig = pp::with_name(&bak, &oname);
        let r = (|| -> PyResult<bool> {
            if pyfs::is_file(&bak)? {
                let b = pyfs::read_bytes(&bak)?;
                pyfs::write_bytes(&orig, &b)?;
                pyfs::unlink(&bak)?;
                return Ok(true);
            }
            Ok(false)
        })();
        match r {
            Ok(true) => gone.push(s.to_string()),
            Ok(false) => {}
            Err(e) if e.isa("OSError") => log(&format!("      could not restore {}: {}", pp::name(&orig), e.msg)),
            Err(e) => return Err(e),
        }
    }
    let mut files: Vec<String> = Vec::new();
    for rel in listed(&rec, "files") {
        let Some(s) = rel.as_str() else { continue };
        if restored.iter().any(|r| r == s) {
            continue;
        }
        if !within(&game_dir, s) {
            log(&format!("      skipped {s}: it is not inside the game folder"));
            continue;
        }
        files.push(s.to_string());
        let p = pp::pjoin(&game_dir, s);
        let r = (|| -> PyResult<bool> {
            if pyfs::is_file(&p)? {
                pyfs::unlink(&p)?;
                return Ok(true);
            }
            Ok(false)
        })();
        match r {
            Ok(true) => gone.push(s.to_string()),
            Ok(false) => {}
            Err(e) if e.isa("OSError") => log(&format!("      could not remove {s}: {}", e.msg)),
            Err(e) => return Err(e),
        }
    }
    // Empty directories the mod created, deepest first.
    let mut dirs: Vec<String> = Vec::new();
    for rel in &files {
        let d = pp::parent(&pp::pathlib_str(rel));
        if !dirs.contains(&d) {
            dirs.push(d);
        }
    }
    dirs.sort_by(|a, b| b.chars().count().cmp(&a.chars().count()).then_with(|| a.cmp(b)));
    for rel in dirs {
        if rel == "." || rel.is_empty() {
            continue;
        }
        let _ = pyfs::rmdir_io(Path::new(&pp::pjoin(&game_dir, &rel)));
    }
    let _ = pyfs::unlink_io(Path::new(&pp::pjoin(&game_dir, RECORD)));
    log(&format!("      removed {} files", gone.len()));
    Ok(gone)
}
