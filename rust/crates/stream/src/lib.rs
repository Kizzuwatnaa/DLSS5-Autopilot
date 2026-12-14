//! Play it on a Steam Deck by streaming: the game runs on this PC with
//! DLSS 5 and Sunshine or Apollo streams it to Moonlight on the Deck.
//! The port of core/stream.py.
//!
//! apps.json is written by another program (Sunshine's web UI rewrites it
//! with nlohmann::json, Apollo migrates it and adds a "uuid" to every app),
//! so it is foreign input: parsed defensively, unknown fields and order
//! kept, entries we did not create never touched (#69). Ours carry MARK.
//! Both servers read an app by named keys only - Sunshine through boost
//! property_tree get_optional, Apollo through nlohmann value()/contains() -
//! so an unknown key is ignored, and the web UI's save moves every other
//! app over whole. If someone edits our entry in the web UI and the mark is
//! lost, the entry is theirs from then on and remove_game() leaves it alone.
#![allow(clippy::result_large_err)] // PyErr is a whole Python exception: class, text, chain

use std::collections::HashSet;
use std::sync::LazyLock;

use dlss5_core::py::fs as pyfs;
use dlss5_core::py::json::{dumps, is_surrogate_char, loads, py_eq, Dict, J};
use dlss5_core::py::path as pp;
use dlss5_core::py::re::{Pat, Tail};
use dlss5_core::py::{lower, strip};

pub const MARK: &str = "x-dlss5-autopilot";
pub const WEB_UI: &str = "https://localhost:47990";
/// (kind, Windows service name): the services install-service.bat creates
pub const SERVERS: [(&str, &str); 2] = [("Sunshine", "SunshineService"), ("Apollo", "ApolloService")];
/// Apollo kept Sunshine's binary name
pub const EXES: [&str; 2] = ["sunshine.exe", "apollo.exe"];
pub const BACKUP: &str = ".dlss5-backup-";
const BOM: &[u8] = b"\xef\xbb\xbf";
/// deeper than any real apps.json; json.dumps(indent=4) recurses in Python
const MAX_DEPTH: usize = 64;

#[derive(Clone, Debug, PartialEq)]
pub struct Server {
    pub kind: String,
    pub folder: String,
    pub exe: String,
    pub config: String,
    pub apps: String,
    pub conf: String,
    pub version: String,
    pub service: bool,
    pub running: bool,
}

impl Server {
    pub fn apps_ok(&self) -> bool {
        isfile(&self.apps)
    }
}

#[derive(Clone, Debug, PartialEq)]
pub struct Change {
    pub ok: bool,
    /// added updated removed unchanged exists absent refused admin
    pub action: String,
    pub message: String,
    pub backup: String,
    pub steps: Vec<String>,
}

fn change(ok: bool, action: &str, message: String) -> Change {
    Change { ok, action: action.into(), message, backup: String::new(), steps: Vec::new() }
}

/// What the module needs of a game: str(game.name), str(game.folder),
/// str(game.exe) or None.
#[derive(Clone, Debug)]
pub struct GameRef {
    pub name: String,
    pub folder: String,
    pub exe: Option<String>,
}

fn isfile(p: &str) -> bool {
    !p.contains('\0') && std::fs::metadata(p).map(|m| m.is_file()).unwrap_or(false)
}

fn isdir(p: &str) -> bool {
    !p.contains('\0') && std::fs::metadata(p).map(|m| m.is_dir()).unwrap_or(false)
}

fn dirname(p: &str) -> String {
    pp::split(p).0
}

// ---------------------------------------------------------------- detect

const WS: [char; 5] = [' ', '\t', '\r', '\x0b', '\x0c'];

/// A sunshine.conf value as Sunshine's parse_config reads it: "name =
/// value", '#' starts a comment, the FIRST occurrence wins (try_emplace).
pub fn conf_value(text: &str, key: &str) -> String {
    for line in text.split('\n') {
        let line = line.trim_end_matches('\r').trim_start_matches(WS);
        let line = line.split('#').next().unwrap_or("").trim_end_matches(WS);
        let Some(eq) = line.find('=') else { continue };
        if eq == 0 {
            continue;
        }
        let name = line[..eq].trim_end_matches([' ', '\t']);
        let val = line[eq + 1..].trim_start_matches([' ', '\t']);
        if !val.is_empty() && name == key {
            return val.to_string();
        }
    }
    String::new()
}

/// Install folder from the service's ImagePath (<folder>\tools\sunshinesvc.exe).
#[cfg(windows)]
fn service_dir(svc: &str) -> String {
    use dlss5_core::winreg;
    use windows_sys::Win32::System::Registry::KEY_READ;
    let Ok(k) = winreg::open(winreg::HKEY_LOCAL_MACHINE, &format!(r"SYSTEM\CurrentControlSet\Services\{svc}"), KEY_READ)
    else {
        return String::new();
    };
    match winreg::query(&k, "ImagePath") {
        Some(v) => service_folder(&v.py_str()),
        None => String::new(),
    }
}

#[cfg(not(windows))]
fn service_dir(_svc: &str) -> String {
    String::new()
}

pub fn service_folder(image_path: &str) -> String {
    let mut img: String = strip(image_path).to_string();
    if let Some(rest) = img.strip_prefix('"') {
        img = rest.split('"').next().unwrap_or("").to_string();
    } else {
        // the index is found in the lowered text and cut from the original,
        // character for character, as Python does
        let low: Vec<char> = lower(&img).chars().collect();
        let pat: Vec<char> = ".exe".chars().collect();
        let cut = low.windows(4).position(|w| w == pat.as_slice());
        if let Some(c) = cut {
            img = img.chars().take(c + 4).collect();
        }
    }
    let mut d = dirname(&img);
    if lower(&pp::basename(&d)) == "tools" {
        d = dirname(&d);
    }
    d
}

fn running_now() -> Vec<String> {
    dlss5_watch::procs().into_iter().filter(|p| !p.path.is_empty()).map(|p| lower(&p.path)).collect()
}

/// Every Sunshine/Apollo install: the service's folder first, then
/// %ProgramFiles%\<kind>. `services` maps kind -> folder ("" for none).
pub fn detect(services: Option<&[(String, String)]>, running: Option<&[String]>) -> Vec<Server> {
    let services: Vec<(String, String)> = match services {
        Some(s) => s.to_vec(),
        None => SERVERS.iter().map(|(k, svc)| (k.to_string(), service_dir(svc))).collect(),
    };
    let running: Vec<String> = match running {
        Some(r) => r.to_vec(),
        None => running_now(),
    };
    let run: HashSet<String> = running.iter().map(|p| lower(p)).collect();
    let pf = std::env::var("ProgramFiles").unwrap_or_default();
    let svc_of = |k: &str| services.iter().rev().find(|(x, _)| x == k).map(|(_, v)| v.clone()).unwrap_or_default();
    let mut cands: Vec<(String, String, bool)> = SERVERS.iter().map(|(k, _)| (k.to_string(), svc_of(k), true)).collect();
    cands.extend(
        SERVERS.iter().map(|(k, _)| (k.to_string(), if pf.is_empty() { String::new() } else { pp::join(&pf, k) }, false)),
    );
    let mut seen: HashSet<String> = HashSet::new();
    let mut out = Vec::new();
    for (kind, folder, svc) in cands {
        if folder.is_empty() || seen.contains(&lower(&folder)) {
            continue;
        }
        let exe = EXES.iter().map(|e| pp::join(&folder, e)).find(|p| isfile(p)).unwrap_or_default();
        let config = pp::join(&folder, "config");
        if exe.is_empty() && !isdir(&config) {
            continue;
        }
        seen.insert(lower(&folder));
        let mut conf = pp::join(&config, "sunshine.conf");
        let mut apps = pp::join(&config, "apps.json");
        if isfile(&conf) {
            let fa = match std::fs::read(&conf) {
                Ok(b) => conf_value(&String::from_utf8_lossy(&b), "file_apps"),
                Err(_) => String::new(),
            };
            if !fa.is_empty() {
                apps = pp::join(&config, &fa);
            }
        } else {
            conf = String::new();
        }
        let version = if exe.is_empty() { String::new() } else { dlss5_core::pe::file_version(std::path::Path::new(&exe)) };
        let running = !exe.is_empty() && run.contains(&lower(&exe));
        out.push(Server { kind, folder, exe, config, apps, conf, version, service: svc, running });
    }
    out
}

// ------------------------------------------------------------- the entry

static INSTALLDIR: LazyLock<Pat> =
    LazyLock::new(|| Pat::new(r#""installdir"\s*"([^"]+)""#, r#""installdir"\s*"([^"]+)""#, Tail::None));
static APPID: LazyLock<Pat> = LazyLock::new(|| Pat::new(r#""appid"\s*"([0-9]+)""#, r#""appid"\s*"([0-9]+)""#, Tail::None));

/// The Steam appid of a game in <library>\steamapps\common\<dir>, "" otherwise.
pub fn steam_appid(game: &GameRef) -> String {
    let folder = &game.folder;
    let common = dirname(folder);
    let apps = dirname(&common);
    if lower(&pp::basename(&common)) != "common" || lower(&pp::basename(&apps)) != "steamapps" {
        return String::new();
    }
    let want = lower(&pp::basename(folder));
    let Ok(rd) = std::fs::read_dir(&apps) else { return String::new() };
    let mut names: Vec<String> = rd.flatten().map(|e| e.file_name().to_string_lossy().into_owned()).collect();
    names.sort_by_key(|n| lower(n));
    for n in names {
        let low = lower(&n);
        if !(low.starts_with("appmanifest_") && low.ends_with(".acf")) {
            continue;
        }
        let Ok(b) = pyfs::read_bytes(&pp::join(&apps, &n)) else { continue };
        let t = String::from_utf8_lossy(&b);
        let d = INSTALLDIR.search(&t);
        let a = APPID.search(&t);
        if let (Some(d), Some(a)) = (d, a) {
            if lower(d.group(&t, 1).unwrap_or("")) == want {
                return a.group(&t, 1).unwrap_or("").to_string();
            }
        }
    }
    String::new()
}

pub fn game_key(game: &GameRef) -> String {
    game.folder.clone()
}

/// The apps.json entry for this game, or None when there is nothing to
/// start (no exe, no appid). Pure: reads nothing. `args` are the game's
/// launch arguments (prefs.launch_args), on the command line it starts.
pub fn plan_add_game(game: &GameRef, appid: &str, uuid: &str, args: &str) -> Option<J> {
    let exe = game.exe.clone().unwrap_or_default();
    let mut e = Dict::new();
    e.set(J::s("name"), J::s(&game.name));
    if !appid.is_empty() {
        // Steam starts the game, so its own launch options and overlay apply
        e.set(J::s("detached"), J::List(vec![J::Str(format!("steam://rungameid/{appid}"))]));
    } else if !exe.is_empty() {
        let tail = if args.is_empty() { String::new() } else { format!(" {args}") };
        e.set(J::s("cmd"), J::Str(format!("\"{exe}\"{tail}")));
        e.set(J::s("working-dir"), J::Str(dirname(&exe)));
    } else {
        return None;
    }
    e.set(J::s(MARK), J::Str(game_key(game)));
    if !uuid.is_empty() {
        e.set(J::s("uuid"), J::s(uuid));
    }
    Some(J::Dict(e))
}

fn sget<'a>(d: &'a Dict, k: &str) -> Option<&'a J> {
    d.get(&J::s(k))
}

fn hand_steps(entry: &Dict) -> Vec<String> {
    let s = |k: &str| sget(entry, k).and_then(|v| v.as_str()).unwrap_or("").to_string();
    let mut steps =
        vec![format!("Open {WEB_UI}, then Applications, then Add New."), format!("Application Name: {}", s("name"))];
    if let Some(J::List(l)) = sget(entry, "detached") {
        steps.push(format!("Detached Commands: {}", l[0].as_str().unwrap_or("")));
    } else {
        steps.push(format!("Command: {}", s("cmd")));
        steps.push(format!("Working Directory: {}", s("working-dir")));
    }
    steps.push("Save. Moonlight shows it the next time it loads the app list.".into());
    steps
}

// ------------------------------------------------------------- apps.json

/// A key written twice in any object: json.loads would keep the last one,
/// so object_pairs_hook refuses it. Runs on text loads() already accepted;
/// keys compared as decoded code points (escapes, surrogate pairs joined).
fn has_dup_key(text: &str) -> bool {
    let c: Vec<char> = text.chars().collect();
    let mut i = 0usize;
    // a stack of key sets, one per open object; None for an array
    let mut stack: Vec<Option<HashSet<Vec<u32>>>> = Vec::new();
    let mut expect_key = false;
    while i < c.len() {
        match c[i] {
            '{' => {
                stack.push(Some(HashSet::new()));
                expect_key = true;
                i += 1;
            }
            '[' => {
                stack.push(None);
                expect_key = false;
                i += 1;
            }
            '}' | ']' => {
                stack.pop();
                expect_key = false;
                i += 1;
            }
            ',' => {
                expect_key = matches!(stack.last(), Some(Some(_)));
                i += 1;
            }
            '"' => {
                let (s, next) = read_str(&c, i + 1);
                i = next;
                if expect_key {
                    if let Some(Some(set)) = stack.last_mut() {
                        if !set.insert(s) {
                            return true;
                        }
                    }
                    expect_key = false;
                }
            }
            _ => i += 1,
        }
    }
    false
}

fn read_str(c: &[char], mut i: usize) -> (Vec<u32>, usize) {
    let mut out: Vec<u32> = Vec::new();
    let hex4 = |i: usize| -> u32 {
        let s: String = c.get(i..i + 4).map(|x| x.iter().collect()).unwrap_or_default();
        u32::from_str_radix(&s, 16).unwrap_or(0)
    };
    while i < c.len() {
        match c[i] {
            '"' => return (out, i + 1),
            '\\' => {
                let e = c.get(i + 1).copied().unwrap_or('\\');
                i += 2;
                let u = match e {
                    'b' => 8,
                    'f' => 12,
                    'n' => 10,
                    'r' => 13,
                    't' => 9,
                    'u' => {
                        let mut u = hex4(i);
                        i += 4;
                        if (0xD800..0xDC00).contains(&u) && c.get(i) == Some(&'\\') && c.get(i + 1) == Some(&'u') {
                            let lo = hex4(i + 2);
                            if (0xDC00..0xE000).contains(&lo) {
                                u = 0x10000 + ((u - 0xD800) << 10) + (lo - 0xDC00);
                                i += 6;
                            }
                        }
                        u
                    }
                    other => other as u32,
                };
                out.push(u);
            }
            ch => {
                out.push(ch as u32);
                i += 1;
            }
        }
    }
    (out, i)
}

fn depth(v: &J) -> usize {
    let mut best = 0;
    let mut stack: Vec<(&J, usize)> = vec![(v, 1)];
    while let Some((x, d)) = stack.pop() {
        match x {
            J::Dict(m) => {
                best = best.max(d);
                stack.extend(m.0.iter().map(|(_, y)| (y, d + 1)));
            }
            J::List(l) => {
                best = best.max(d);
                stack.extend(l.iter().map(|y| (y, d + 1)));
            }
            _ => {}
        }
    }
    best
}

fn name_of(path: &str) -> String {
    pp::basename(path)
}

fn load(path: &str, kind: &str) -> Result<(Vec<u8>, Dict), Change> {
    if !isfile(path) {
        return Err(change(
            false,
            "refused",
            format!(
                "{} was not found at {path}. Start {kind} once; it writes the file on its first start.",
                name_of(path)
            ),
        ));
    }
    let raw = match pyfs::read_bytes(path) {
        Ok(b) => b,
        Err(_) => return Err(change(false, "refused", format!("Could not read {path}."))),
    };
    let body = raw.strip_prefix(BOM).unwrap_or(&raw);
    let bad = || {
        change(
            false,
            "refused",
            format!(
                "{path} is not JSON this tool can read safely (broken, not UTF-8, or a key written twice). Left as it is."
            ),
        )
    };
    let Ok(text) = std::str::from_utf8(body) else { return Err(bad()) };
    let Ok(doc) = loads(text) else { return Err(bad()) };
    if has_dup_key(text) {
        return Err(bad());
    }
    let ok = match &doc {
        J::Dict(d) => matches!(sget(d, "apps"), Some(J::List(_))) && depth(&doc) <= MAX_DEPTH,
        _ => false,
    };
    match doc {
        J::Dict(d) if ok => Ok((raw, d)),
        _ => Err(change(false, "refused", format!("{path} has no \"apps\" list where Sunshine keeps it. Left as it is."))),
    }
}

fn dump(raw: &[u8], doc: &Dict) -> Option<Vec<u8>> {
    let mut text = dumps(&J::Dict(doc.clone()), Some(4), false).ok()?;
    if raw.windows(2).any(|w| w == b"\r\n") {
        text = text.replace('\n', "\r\n");
    }
    if text.chars().any(is_surrogate_char) {
        return None; // str.encode("utf-8") refuses a lone surrogate
    }
    let mut out = Vec::new();
    if raw.starts_with(BOM) {
        out.extend_from_slice(BOM);
    }
    out.extend_from_slice(text.as_bytes());
    Some(out)
}

/// "" when this account can replace path; "admin" / "other" when not.
/// Runs before any write.
fn writable(path: &str) -> &'static str {
    let class = |e: &std::io::Error, p: &str| -> &'static str {
        if pyfs::crt_err(e, p).cls == "PermissionError" {
            "admin"
        } else {
            "other"
        }
    };
    if let Err(e) = std::fs::OpenOptions::new().read(true).write(true).open(path) {
        return class(&e, path);
    }
    // not tempfile: on a write-denied folder it retries 10000 names
    // (over 120 s, measured for the installer) and then says "exists"
    let probe = pp::join(&dirname(path), ".dlss5-autopilot-write-test");
    match pyfs::open_wb(std::path::Path::new(&probe)) {
        Ok(mut f) => {
            use std::io::Write;
            if let Err(e) = f.write_all(b"x") {
                return class(&e, &probe);
            }
        }
        Err(e) => return class(&e, &probe),
    }
    let _ = pyfs::unlink(&probe);
    ""
}

/// time.strftime("%Y%m%d-%H%M%S")
fn stamp() -> String {
    match dlss5_core::py::time::now_local() {
        Some((y, mo, d, h, mi, s)) => format!("{y:04}{mo:02}{d:02}-{h:02}{mi:02}{s:02}"),
        None => "0".into(),
    }
}

fn commit(server: &Server, new: &[u8], action: &str, what: &str, entry: Option<&Dict>, now: &str) -> Change {
    let path = &server.apps;
    let w = writable(path);
    if w == "admin" {
        let mut steps = vec!["Run DLSS5-Autopilot as administrator once and try again, or:".to_string()];
        match entry {
            Some(e) => steps.extend(hand_steps(e)),
            None => steps.push(format!("Open {WEB_UI}, then Applications, and delete the entry by hand.")),
        }
        let mut c = change(false, "admin", format!("Windows lets only an administrator change {path}."));
        c.steps = steps;
        return c;
    }
    if !w.is_empty() {
        return change(false, "refused", format!("{path} cannot be written now. Nothing was changed."));
    }
    // One backup, the first: the list as it was before this tool ever
    // changed it (a copy per add/remove piled up without limit).
    let kept = first_backup(path);
    let mut backup = if kept.is_empty() { format!("{path}{BACKUP}{now}") } else { kept.clone() };
    let mut n = 1;
    while kept.is_empty() && pyfs::lexists(&backup) {
        n += 1;
        backup = format!("{path}{BACKUP}{now}-{n}");
    }
    let tmp = format!("{path}.dlss5-tmp");
    let r = (if kept.is_empty() { pyfs::copy2(path, &backup).map(|_| ()) } else { Ok(()) }).and_then(|_| pyfs::write_bytes(&tmp, new)).and_then(|_| pyfs::replace(&tmp, path));
    if r.is_err() {
        let _ = pyfs::unlink(&tmp);
        let mut c = change(false, "refused", format!("Could not write {path}. It was not changed."));
        if isfile(&backup) {
            c.backup = backup;
        }
        return c;
    }
    let msg = if kept.is_empty() {
        format!("{what} {}'s app list. The old list is saved as {}.", server.kind, pp::basename(&backup))
    } else {
        format!(
            "{what} {}'s app list. The list from before this tool first changed it is kept as {}.",
            server.kind,
            pp::basename(&backup)
        )
    };
    let mut c = change(true, action, msg);
    c.backup = backup;
    c
}

/// The backup an earlier change made of this apps.json, "" for none.
fn first_backup(path: &str) -> String {
    let folder = dirname(path);
    let want = format!("{}{BACKUP}", pp::basename(path));
    let Ok(rd) = std::fs::read_dir(if folder.is_empty() { "." } else { folder.as_str() }) else {
        return String::new();
    };
    let mut names: Vec<String> =
        rd.flatten().map(|e| e.file_name().to_string_lossy().to_string()).filter(|n| n.starts_with(&want)).collect();
    names.sort();
    for n in names {
        let p = pp::pjoin(&folder, &n);
        if isfile(&p) {
            return p;
        }
    }
    String::new()
}

fn ours(app: &J, key: &str) -> bool {
    match app {
        J::Dict(d) => sget(d, MARK).is_some_and(|v| py_eq(v, &J::s(key))),
        _ => false,
    }
}

fn apps_of(doc: &mut Dict) -> &mut Vec<J> {
    for (k, v) in doc.0.iter_mut() {
        if matches!(k, J::Str(s) if s == "apps") {
            if let J::List(l) = v {
                return l;
            }
        }
    }
    unreachable!("load() checked \"apps\"")
}

/// A random uuid4, upper case: str(uuid.uuid4()).upper()
fn uuid4() -> String {
    let mut h = String::new();
    while h.len() < 32 {
        h.push_str(&dlss5_core::py::tempfile::rand_name());
    }
    // rand_name's letters are not hex: fold each to a nibble
    let mut b: Vec<u8> = h.bytes().take(32).map(|c| c % 16).collect();
    b[12] = 4;
    b[16] = 8 | (b[16] & 3);
    let s: String = b.iter().map(|n| format!("{n:X}")).collect();
    format!("{}-{}-{}-{}-{}", &s[..8], &s[8..12], &s[12..16], &s[16..20], &s[20..])
}

fn refuse_unwritable(server: &Server) -> Change {
    change(false, "refused", format!("{} holds text that cannot be written back unchanged. Left as it is.", server.apps))
}

/// Add (or refresh) this game's entry in server's apps.json, with the
/// game's launch arguments (prefs.launch_args of its install folder: next
/// to the exe, else the game folder - GameRef carries no install_root).
pub fn add_game(game: &GameRef, server: &Server, now: &str, uuid: &str) -> Change {
    add_game_args(game, server, now, uuid, None)
}

/// add_game with the launch arguments given; None reads them from prefs.
pub fn add_game_args(game: &GameRef, server: &Server, now: &str, uuid: &str, args: Option<&str>) -> Change {
    let args = match args {
        Some(a) => a.to_string(),
        None => {
            let dir = match game.exe.as_deref().filter(|e| !e.is_empty()) {
                Some(e) => pp::parent(&pp::pathlib_str(e)),
                None => pp::pathlib_str(&game.folder),
            };
            dlss5_prefs::launch_args(&dir).unwrap_or_default()
        }
    };
    let (raw, mut doc) = match load(&server.apps, &server.kind) {
        Ok(x) => x,
        Err(c) => return c,
    };
    // Apollo refuses an app without "uuid" and re-migrates the whole list
    let v2 = match sget(&doc, "version") {
        Some(v @ J::Int(_)) => v.num_cmp(&J::Int(dlss5_core::py::int::PyInt::from_i64(2))).is_some_and(|o| o.is_ge()),
        _ => false,
    };
    let apollo = server.kind == "Apollo" || v2;
    let key = game_key(game);
    let apps = apps_of(&mut doc);
    let mine: Vec<usize> = apps.iter().enumerate().filter(|(_, a)| ours(a, &key)).map(|(i, _)| i).collect();
    let uuid = if apollo {
        let old = mine.first().and_then(|i| match &apps[*i] {
            J::Dict(d) => sget(d, "uuid").and_then(|u| u.as_str()).filter(|u| !u.is_empty()).map(str::to_string),
            _ => None,
        });
        old.unwrap_or_else(|| if uuid.is_empty() { uuid4() } else { uuid.to_string() })
    } else {
        String::new()
    };
    let Some(J::Dict(entry)) = plan_add_game(game, &steam_appid(game), &uuid, &args) else {
        return change(false, "refused", "This game has no executable to start.".into());
    };
    let ename = sget(&entry, "name").cloned().unwrap_or(J::Null);
    if mine.is_empty() {
        for a in apps.iter() {
            if let J::Dict(d) = a {
                if sget(d, "name").is_some_and(|n| py_eq(n, &ename)) {
                    return change(
                        true,
                        "exists",
                        format!(
                            "{} already has an app named \"{}\". Left as it is.",
                            server.kind,
                            ename.as_str().unwrap_or("")
                        ),
                    );
                }
            }
        }
    }
    let (action, what) = if let Some(&first) = mine.first() {
        let J::Dict(mut merged) = apps[first].clone() else { unreachable!() };
        for k in ["cmd", "working-dir", "detached"] {
            if sget(&entry, k).is_none() {
                merged.pop(&J::s(k));
            }
        }
        for (k, v) in entry.0.iter() {
            merged.set(k.clone(), v.clone());
        }
        apps[first] = J::Dict(merged);
        for &i in mine[1..].iter().rev() {
            apps.remove(i);
        }
        ("updated", "Updated the entry in")
    } else {
        apps.push(J::Dict(entry.clone()));
        ("added", "Added the game to")
    };
    let Some(new) = dump(&raw, &doc) else { return refuse_unwritable(server) };
    if new == raw {
        return change(true, "unchanged", "The entry is already there.".into());
    }
    let now = if now.is_empty() { stamp() } else { now.to_string() };
    commit(server, &new, action, what, Some(&entry), &now)
}

/// Take out the entries this tool made for this game; nothing else.
pub fn remove_game(game: &GameRef, server: &Server, now: &str) -> Change {
    let (raw, mut doc) = match load(&server.apps, &server.kind) {
        Ok(x) => x,
        Err(c) => return c,
    };
    let key = game_key(game);
    let apps = apps_of(&mut doc);
    let before = apps.len();
    apps.retain(|a| !ours(a, &key));
    if apps.len() == before {
        return change(true, "absent", "There is no entry from this tool to remove.".into());
    }
    let Some(new) = dump(&raw, &doc) else { return refuse_unwritable(server) };
    let now = if now.is_empty() { stamp() } else { now.to_string() };
    commit(server, &new, "removed", "Removed the game from", None, &now)
}

// ----------------------------------------------------------------- notes

/// The Deck-side steps, in order.
pub fn notes(server: Option<&Server>) -> Vec<String> {
    let kind = server.map(|s| s.kind.as_str()).unwrap_or("Sunshine");
    let mut out = Vec::new();
    match server {
        None => out.push(
            "Install Sunshine (LizardByte) or Apollo on this PC. Apollo can make a virtual screen the size of the Deck's."
                .to_string(),
        ),
        Some(s) if !s.running => out.push(format!("Start {kind}.")),
        _ => {}
    }
    out.push("On the Deck: Desktop Mode, Discover, install Moonlight.".into());
    out.push(format!("Open Moonlight and pick this PC. Type the PIN Moonlight shows into {WEB_UI}, PIN page."));
    out.push("In Moonlight's settings: 1280x800 at 60 or 90 FPS, HEVC.".into());
    if kind == "Apollo" {
        out.push(
            "Apollo makes a virtual screen at exactly 1280x800, which DLSS 5 needs: the routes use the exact screen size."
                .into(),
        );
    } else {
        out.push(
            "The game runs at this PC's screen size. DLSS 5 needs the exact screen size; an odd or bordered size can stop the feed. Apollo's virtual screen gives a true 1280x800."
                .into(),
        );
    }
    out.push("Not tested with DLSS 5 yet.".into());
    out
}
