//! The port of core/ui/ctl_media.py: the deck and captures pages' decisions
//! without the window - which files in the capture folders are what, whose
//! game they belong to, which games a streaming server lists for us, and
//! whether this machine is a Steam Deck. Pure; the pages list the folders
//! and read apps.json on a worker and hand the result here.
//!
//! The names come from the writers: the probe add-on's on/off screenshot is
//! `<exe stem>-<UTC yyyymmddThhmmssZ>.png` (`-2` .. `-9` for a second shot in
//! the same second) in %USERPROFILE%\Pictures\DLSS5-Autopilot, clip.py's clip
//! `<safe name>-<UTC yyyymmdd-hhmmss>Z.mp4` in Videos\DLSS5-Autopilot, and a
//! benchmark card `<exe stem>-benchmark-<UTC yyyymmddThhmmssZ>.png` and a
//! share card (core/sharecard.py) `<safe exe stem>-card-<UTC yyyymmddThhmmssZ>.png`
//! beside the screenshots, with the same `-2` .. `-9` rule.

use dlss5_core::py;
use dlss5_core::py::json::{self as pj, J};
use serde_json::{json, Value};

pub const FOLDER: &str = "DLSS5-Autopilot";
/// the folders under the person's profile that hold captures, in this order
pub const PLACES: [&str; 2] = ["Pictures", "Videos"];
/// stream.MARK
pub const MARK: &str = "x-dlss5-autopilot";
/// Steam Deck boards: LCD "Jupiter", OLED "Galileo" (linux crate hw.rs)
pub const DECK_BOARDS: [&str; 2] = ["jupiter", "galileo"];

pub fn kind_label(kind: &str) -> &'static str {
    match kind {
        "onoff" => "on / off",
        "clip" => "clip",
        "card" => "share card",
        _ => "benchmark",
    }
}

/// ASCII-only lower case (ctl_media.low)
pub fn low(s: &str) -> String {
    s.to_ascii_lowercase()
}

/// A Steam Deck by its DMI/SMBIOS names (either one is enough).
pub fn is_deck(product: &str, board: &str) -> bool {
    let names = [py::strip(&low(product)).to_string(), py::strip(&low(board)).to_string()];
    DECK_BOARDS.iter().any(|b| names.iter().any(|n| n == b))
}

fn digits(s: &[char]) -> bool {
    !s.is_empty() && s.iter().all(|c| c.is_ascii_digit())
}

fn lc(c: char) -> char {
    c.to_ascii_lowercase()
}

/// (stem, day, time) when base ends with '-' day sep time 'Z'
fn stamp(base: &[char], sep: char) -> Option<(Vec<char>, String, String)> {
    if base.len() < 18 {
        return None;
    }
    let tail = &base[base.len() - 17..];
    if tail[0] != '-' || lc(tail[9]) != sep || lc(tail[16]) != 'z' {
        return None;
    }
    let (day, tod) = (&tail[1..9], &tail[10..16]);
    if !(digits(day) && digits(tod)) {
        return None;
    }
    Some((base[..base.len() - 17].to_vec(), day.iter().collect(), tod.iter().collect()))
}

/// A capture file name read: kind, game stem, sort stamp, shown stamp.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Parsed {
    pub kind: &'static str,
    pub stem: String,
    pub stamp: String,
    pub shown: String,
}

pub fn parse(name: &str) -> Option<Parsed> {
    let n: Vec<char> = name.chars().collect();
    let cut = n.len().saturating_sub(4);
    let ext: String = n[cut..].iter().map(|c| lc(*c)).collect();
    let base = &n[..cut];
    let (kind, stem, day, tod, nth);
    if ext == ".png" {
        let mut hit = None;
        let mut th = '1';
        if base.len() > 2 && base[base.len() - 2] == '-' && ('2'..='9').contains(&base[base.len() - 1]) {
            hit = stamp(&base[..base.len() - 2], 't');
            th = base[base.len() - 1];
        }
        if hit.is_none() {
            hit = stamp(base, 't');
            th = '1';
        }
        let (s, d, t) = hit?;
        let ls: String = s.iter().map(|c| lc(*c)).collect();
        if ls.ends_with("-benchmark") {
            kind = "bench";
            stem = s[..s.len() - 10].iter().collect::<String>();
        } else if ls.ends_with("-card") {
            kind = "card";
            stem = s[..s.len() - 5].iter().collect::<String>();
        } else {
            kind = "onoff";
            stem = s.iter().collect::<String>();
        }
        day = d;
        tod = t;
        nth = th;
    } else if ext == ".mp4" {
        let (s, d, t) = stamp(base, '-')?;
        kind = "clip";
        stem = s.iter().collect();
        day = d;
        tod = t;
        nth = '1';
    } else {
        return None;
    }
    if py::strip(&stem).is_empty() {
        return None;
    }
    let shown = format!("{}-{}-{} {}:{}", &day[..4], &day[4..6], &day[6..], &tod[..2], &tod[2..4]);
    Some(Parsed { kind, stem, stamp: format!("{day}{tod}{nth}"), shown })
}

fn safe_char(c: char) -> bool {
    c.is_ascii_alphanumeric() || c == '.' || c == '_' || c == '-'
}

/// clip.safe_name: the name a clip is saved under.
pub fn safe_name(name: &str) -> String {
    let mut s = String::new();
    let mut run = false;
    for c in name.chars() {
        if safe_char(c) {
            s.push(c);
            run = false;
        } else if !run {
            s.push('_');
            run = true;
        }
    }
    let strip = ['.', '_', ' '];
    let a: String = py::text::strip_chars(&s, &strip).chars().take(60).collect();
    let b = py::text::strip_chars(&a, &strip).to_string();
    if b.is_empty() {
        "clip".into()
    } else {
        b
    }
}

/// Every stem a capture of this game can carry, lower case.
pub fn game_keys(exe_stem: &str, dir_name: &str) -> Vec<String> {
    let mut out: Vec<String> = vec![];
    let cands = [
        exe_stem.to_string(),
        if exe_stem.is_empty() { String::new() } else { safe_name(exe_stem) },
        dir_name.to_string(),
        if dir_name.is_empty() { String::new() } else { safe_name(dir_name) },
    ];
    for k in cands {
        let k = low(&k);
        if !k.is_empty() && !out.contains(&k) {
            out.push(k);
        }
    }
    out
}

/// A file size as the cards show it (tenths rounded half up).
pub fn size_text(n: u64) -> String {
    let mb: u128 = 1024 * 1024;
    let n = n as u128;
    if n >= mb {
        let t = (n * 10 + mb / 2) / mb;
        return format!("{}.{} MB", t / 10, t % 10);
    }
    if n >= 1024 {
        return format!("{} KB", n / 1024);
    }
    format!("{n} B")
}

/// One capture on the page.
#[derive(Clone, Debug)]
pub struct Item {
    pub path: String,
    pub name: String,
    pub kind: &'static str,
    pub stamp: String,
    pub shown: String,
    pub size: String,
}

#[derive(Clone, Debug)]
pub struct Group {
    pub game: String,
    pub known: bool,
    pub items: Vec<Item>,
    pub newest: String,
}

/// The captures, one group per game, newest group first. files: (path,
/// name, size) as listed; games: (name, exe stem, folder name).
pub fn group(files: &[(String, String, u64)], games: &[(String, String, String)]) -> Vec<Group> {
    let mut owner: Vec<(String, String)> = vec![];
    for (name, exe_stem, dir_name) in games {
        for k in game_keys(exe_stem, dir_name) {
            if !owner.iter().any(|(o, _)| *o == k) {
                owner.push((k, name.clone()));
            }
        }
    }
    let mut groups: Vec<(String, Group)> = vec![];
    for (path, name, size) in files {
        let Some(p) = parse(name) else { continue };
        let game = owner.iter().find(|(k, _)| *k == low(&p.stem)).map(|(_, g)| g.clone());
        let key = low(game.as_deref().unwrap_or(&p.stem));
        let idx = match groups.iter().position(|(k, _)| *k == key) {
            Some(i) => i,
            None => {
                groups.push((key, Group { game: game.clone().unwrap_or_else(|| p.stem.clone()), known: game.is_some(), items: vec![], newest: String::new() }));
                groups.len() - 1
            }
        };
        let gr = &mut groups[idx].1;
        if p.stamp > gr.newest {
            gr.newest = p.stamp.clone();
        }
        gr.items.push(Item { path: path.clone(), name: name.clone(), kind: p.kind, stamp: p.stamp, shown: p.shown, size: size_text(*size) });
    }
    let mut out: Vec<Group> = groups.into_iter().map(|(_, g)| g).collect();
    // sorted(..., reverse=True) is stable: equal keys keep their order
    for gr in out.iter_mut() {
        gr.items.sort_by(|a, b| (&b.stamp, low(&b.name)).cmp(&(&a.stamp, low(&a.name))));
    }
    out.sort_by(|a, b| (&b.newest, low(&b.game)).cmp(&(&a.newest, low(&a.game))));
    out
}

/// The game folders a server's apps.json holds entries of ours for (MARK),
/// in file order, once each. Anything unreadable is none.
pub fn stream_listed(text: &str) -> Vec<String> {
    let Ok(doc) = pj::loads(text) else { return vec![] };
    let mut out: Vec<String> = vec![];
    let J::Dict(d) = &doc else { return out };
    let Some(J::List(apps)) = d.get(&J::Str("apps".into())) else { return out };
    for a in apps {
        if let J::Dict(a) = a {
            if let Some(J::Str(k)) = a.get(&J::Str(MARK.into())) {
                if !k.is_empty() && !out.contains(k) {
                    out.push(k.clone());
                }
            }
        }
    }
    out
}

// ------------------------------------------------------------------ the diff's door

fn group_json(gs: &[Group]) -> Value {
    Value::Array(
        gs.iter()
            .map(|g| {
                json!({
                    "game": g.game, "known": g.known, "newest": g.newest,
                    "items": g.items.iter().map(|i| json!({
                        "path": i.path, "name": i.name, "kind": i.kind, "label": kind_label(i.kind),
                        "stamp": i.stamp, "shown": i.shown, "size": i.size,
                    })).collect::<Vec<_>>(),
                })
            })
            .collect(),
    )
}

/// rows of the right shape only (ctl_media.group's own filter)
pub fn files_of(v: &Value) -> Vec<(String, String, u64)> {
    let mut out = vec![];
    for f in v.as_array().map(|x| x.as_slice()).unwrap_or(&[]) {
        let Some(a) = f.as_array().filter(|a| a.len() == 3) else { continue };
        let (Some(p), Some(n)) = (a[0].as_str(), a[1].as_str()) else { continue };
        // an int 0 <= n < 2**63 (a float or a bool is not one)
        let Some(s) = a[2].as_u64().filter(|s| *s < (1u64 << 63) && !a[2].is_f64()) else { continue };
        out.push((p.to_string(), n.to_string(), s));
    }
    out
}

pub fn games_of(v: &Value) -> Vec<(String, String, String)> {
    let mut out = vec![];
    for g in v.as_array().map(|x| x.as_slice()).unwrap_or(&[]) {
        let Some(a) = g.as_array().filter(|a| a.len() == 3) else { continue };
        let (Some(x), Some(y), Some(z)) = (a[0].as_str(), a[1].as_str(), a[2].as_str()) else { continue };
        out.push((x.to_string(), y.to_string(), z.to_string()));
    }
    out
}

/// probe-ctl's "media" op: {"fn": name, "args": [...]} -> the answer
pub fn answer(f: &str, args: &[Value]) -> Option<Value> {
    let s = |i: usize| args.get(i).and_then(|v| v.as_str()).unwrap_or("").to_string();
    Some(match f {
        "is_deck" => json!(is_deck(&s(0), &s(1))),
        "parse" => match parse(&s(0)) {
            Some(p) => json!([p.kind, p.stem, p.stamp, p.shown]),
            None => Value::Null,
        },
        "safe_name" => json!(safe_name(&s(0))),
        "game_keys" => json!(game_keys(&s(0), &s(1))),
        "size_text" => json!(size_text(args.first().and_then(|v| v.as_u64()).unwrap_or(0))),
        "group" => {
            let empty = Value::Null;
            group_json(&group(&files_of(args.first().unwrap_or(&empty)), &games_of(args.get(1).unwrap_or(&empty))))
        }
        "stream_listed" => json!(stream_listed(&s(0))),
        _ => return None,
    })
}
