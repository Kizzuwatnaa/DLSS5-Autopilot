//! core/diagnose/evidence.py: what the folder, the logs and the process say.

use std::sync::LazyLock;

use dlss5_core::py::err::PyResult;
use dlss5_core::py::int::PyInt;
use dlss5_core::py::json::{self as pj, Dict, J};
use dlss5_core::py::re::{ci, Pat, Tail};

use crate::model;
use crate::{join, mtime};

macro_rules! pat {
    ($name:ident, $py:expr) => {
        pub static $name: std::sync::LazyLock<dlss5_core::py::re::Pat> = std::sync::LazyLock::new(|| {
            dlss5_core::py::re::Pat::new($py, $py, dlss5_core::py::re::Tail::None)
        });
    };
    ($name:ident, $py:expr, $rust:expr) => {
        pub static $name: std::sync::LazyLock<dlss5_core::py::re::Pat> = std::sync::LazyLock::new(|| {
            dlss5_core::py::re::Pat::new($py, &$rust, dlss5_core::py::re::Tail::None)
        });
    };
}
pub(crate) use pat;

pub use crate::evidence2::*;

// How much of each log is read - by the analyser AND by the report body. The
// report carried the last 100K of OptiScaler.log while the analyser read
// 400K; once Streamline flooded the log after a device loss (#580), the
// forwarder and dispatch lines fell out of the report and the replay said
// "never asked for". One number per log, used by both.
pub const TAIL_RESHADE: u64 = 250_000;
pub const TAIL_FEED: u64 = 400_000;
pub const TAIL_HOST: u64 = 150_000;
pub const TAIL_OPTI: u64 = 400_000;
pub const TAIL_STANDALONE: u64 = 200_000;
pub const TAIL_REMIX: u64 = 300_000;

// The block feeder 1.18.0-beta copies from NGX's own log into the feed log
// after a failure, between "===== NGX's own log of the failure above ..."
// and "end of NGX's own log". Those are NGX's lines, not the feed's, and
// they carry words ("-> 0x00000001", "feature", "frame") the rules read as
// ours. Without an end line the block stops at the feed's next own line
// (one carrying "[feed", after a clock or not), never at the end of the
// text: a session that went on after the copy must keep its frames.
static NGX_END: LazyLock<Pat> =
    LazyLock::new(|| Pat::new("(?i:end of NGX's own log)", &ci("end of ngx's own log"), Tail::None));

/// _NGX_BLOCK.sub("", text), walked by hand (the pattern's look-aheads
/// have no spelling in the regex crate).
pub fn strip_ngx(text: &str) -> String {
    const START: &str = "===== NGX's own log";
    let mut out = String::with_capacity(text.len());
    let mut pos = 0usize;
    let mut last = 0usize;
    while pos <= text.len() {
        let Some(i) = text[pos..].find(START) else { break };
        let at = pos + i;
        let ls = text[..at].rfind('\n').map_or(0, |j| j + 1);
        let Some(nl) = text[at..].find('\n') else { break };
        let mut p = at + nl + 1;
        let end;
        loop {
            let le = text[p..].find('\n').map_or(text.len(), |j| p + j);
            let line = &text[p..le];
            if NGX_END.search(line).is_some() {
                end = if le < text.len() { le + 1 } else { le };
                break;
            }
            let feed = line.contains("[feed");
            if feed {
                end = p;
                break;
            }
            if le == text.len() {
                end = le;
                break;
            }
            p = le + 1;
        }
        out.push_str(&text[last..ls]);
        last = end;
        pos = end;
        if end == text.len() {
            break;
        }
    }
    out.push_str(&text[last..]);
    out
}

pub fn upstream_named(name: &str) -> bool {
    let low = dlss5_core::py::strip(name).to_lowercase();
    low == model::UPSTREAM_ADDON_NAME.to_lowercase() || low.contains("pre-upscale") || low.contains("upstream")
}

pub fn standalone_named(name: &str) -> bool {
    let low = dlss5_core::py::strip(name).to_lowercase();
    low.contains("standalone dlss-nr") || low.contains("standalone-dlssnr")
}

/// int(w) * int(h) of "WxH", 0 when it is not one.
pub fn area(size: &str) -> PyInt {
    let parts: Vec<&str> = size.split('x').collect();
    if parts.len() != 2 {
        return PyInt::zero();
    }
    match (PyInt::parse_str(parts[0]), PyInt::parse_str(parts[1])) {
        (Ok(w), Ok(h)) => dlss5_core::py::ops::imul(&w, &h),
        _ => PyInt::zero(),
    }
}

/// The largest "WxH" in the set - the one a full-screen present uses.
/// (max() keeps the first of equal ones.)
pub fn biggest(sizes: &[String]) -> String {
    let mut best: Option<(&String, PyInt)> = None;
    for x in sizes {
        let a = area(x);
        if best.as_ref().is_none_or(|(_, b)| a > *b) {
            best = Some((x, a));
        }
    }
    best.map(|(x, _)| x.clone()).unwrap_or_default()
}

/// Is `a` within `tol` of `b` in area, without being the same size?
/// A bordered window is the display minus a title bar and a frame:
/// 1920x1071 against 1920x1080 is 0.8% smaller.
pub fn near(a: &str, b: &str, tol: f64) -> PyResult<bool> {
    let (ab, bb) = (area(a), area(b));
    if ab.is_zero() || bb.is_zero() || a == b {
        return Ok(false);
    }
    let r = dlss5_core::py::ops::idiv(&ab, &bb)?;
    Ok((1.0 - tol) <= r && r < 1.0)
}

/// The last `limit` bytes of a file, decoded with errors="replace"; "" on
/// an OSError.
pub fn tail(path: &str, limit: u64) -> String {
    use std::io::{Read, Seek, SeekFrom};
    let p = std::path::Path::new(path);
    let Ok(meta) = std::fs::metadata(p) else { return String::new() };
    let size = meta.len();
    let Ok(mut f) = std::fs::File::open(p) else { return String::new() };
    if size > limit && f.seek(SeekFrom::Start(size - limit)).is_err() {
        return String::new();
    }
    let mut buf = Vec::new();
    if f.read_to_end(&mut buf).is_err() {
        return String::new();
    }
    dlss5_core::py::text::decode_replace(&buf)
}

/// The last ReShade session in a log that may hold several. A tail can
/// cut into the middle of a session, and then there is no marker to find.
pub fn last_session(text: &str) -> &str {
    match text.rfind(model::RESHADE_SESSION) {
        Some(at) if at > 0 => &text[at..],
        _ => text,
    }
}

pub fn last_feed_session(text: &str) -> &str {
    match model::FEED_SESSION.finditer(text).into_iter().last() {
        Some(m) if m.start > 0 => &text[m.start..],
        _ => text,
    }
}

/// Did the feed add-on say it was loaded? Its own session marker, so a
/// build named something new is still recognised - and "detached" is not it.
pub fn attached(text: &str) -> bool {
    model::FEED_SESSION.search(text).is_some()
}

/// Did ReShade's last session end before it did anything at all?
pub fn reshade_died_early(rtext: &str) -> bool {
    let low = rtext.to_lowercase();
    if !low.contains(model::RESHADE_STARTED) {
        return false;
    }
    !model::RESHADE_GOT_GOING.iter().any(|k| low.contains(k))
}

// neural-upstream writes its whole run into ReShade.log under [NRPRE], and
// _analyse_upstream reads it from there - none of those lines carry WARN or
// ERROR, so the excerpt dropped every one and a posted report replayed as a
// route that said nothing. The newest line of each kind the diagnosis reads.
const NRPRE_KINDS: &[&str] = &["settings loaded", "hook ", "CreateFeature", "2b:", "HB #", "DIAG", "eval feat"];

/// The line indexes the report's excerpt keeps of neural-upstream's run.
pub fn nrpre_picks(lines: &[String]) -> Vec<usize> {
    let mut picks: Vec<usize> = Vec::new();
    let mut newest: Vec<(&str, Vec<usize>)> = Vec::new();
    let mut last = None;
    for (i, ln) in lines.iter().enumerate() {
        let Some(at) = ln.find("[NRPRE] ") else { continue };
        last = Some(i);
        let body = &ln[at + 8..];
        for kind in NRPRE_KINDS {
            if body.starts_with(kind) {
                match newest.iter_mut().find(|(k, _)| k == kind) {
                    Some((_, v)) => v.push(i),
                    None => newest.push((kind, vec![i])),
                }
                break;
            }
        }
    }
    for (kind, idx) in &newest {
        // every hook line counts (the verdict says how many entry points)
        let n = if *kind == "hook " { 4 } else { 1 };
        picks.extend(idx[idx.len().saturating_sub(n)..].iter().copied());
    }
    if let Some(l) = last {
        picks.push(l);
    }
    picks.sort();
    picks.dedup();
    picks
}

/// Were these two logs written by the same run of the game? Unreadable or
/// absent: say yes, and let the finding that reads the text decide.
pub fn same_launch(feed: &str, reshade: &str, tol: f64) -> bool {
    match (mtime(feed), mtime(reshade)) {
        (Some(a), Some(b)) => (a - b).abs() <= tol,
        _ => true,
    }
}

static FAULT_DEFAULT: LazyLock<Pat> = LazyLock::new(|| fault_pat(r"(?:crash|evaluate fault)"));

fn fault_pat(kind: &str) -> Pat {
    let py: &'static str =
        Box::leak(format!(r"{kind} stack, by module \(innermost first\):\s*([^\n]+)").into_boxed_str());
    Pat::new(py, py, Tail::None)
}

/// The modules of the last fault stack in a feeder log, innermost first.
pub fn fault_chain(text: &str, kind: Option<&str>) -> Vec<String> {
    let owned;
    let pat: &Pat = match kind {
        None => &FAULT_DEFAULT,
        Some(k) => {
            owned = fault_pat(k);
            &owned
        }
    };
    let Some(last) = pat.finditer(text).into_iter().last() else { return Vec::new() };
    let g = last.group(text, 1).unwrap_or("");
    g.split("<-").map(dlss5_core::py::strip).filter(|p| !p.is_empty()).map(str::to_string).collect()
}

pub fn in_(name: &str, group: &[&str]) -> bool {
    let l = name.to_lowercase();
    group.iter().any(|n| l == n.to_lowercase())
}

pat!(
    FAMILY_TAIL,
    r"\s+v?\d+[\d.]*(?:-[A-Za-z]+[\d.]*)?\s*$",
    r"\s+v?\d+[\d.]*(?:-[A-Za-z]+[\d.]*)?\s*\z"
);

/// 'DLSS 5 Feed 0.14.0-beta.5' -> 'dlss 5 feed': two builds of one add-on
/// in one session is two files fighting over the same frame.
pub fn family(name: &str) -> String {
    let low = dlss5_core::py::strip(name).to_lowercase();
    let cut = FAMILY_TAIL.sub("", &low);
    let t = dlss5_core::py::strip(&cut);
    if t.is_empty() {
        low
    } else {
        t.to_string()
    }
}

pub fn installed_at(install_dir: &str) -> f64 {
    mtime(&join(install_dir, model::MANIFEST)).unwrap_or(0.0)
}

/// The install record in this folder, whichever name it was written under.
pub fn manifest_file(install_dir: &str) -> Option<String> {
    std::iter::once(model::MANIFEST)
        .chain(model::LEGACY_MANIFESTS.iter().copied())
        .map(|n| join(install_dir, n))
        .find(|p| crate::is_file(p))
}

pub fn manifest(install_dir: &str) -> Dict {
    let Some(p) = manifest_file(install_dir) else { return Dict::new() };
    let Ok(text) = dlss5_core::py::os::read_text_replace(std::path::Path::new(&p)) else { return Dict::new() };
    match pj::loads(&text) {
        Ok(J::Dict(d)) => sane_record(d),
        _ => Dict::new(),
    }
}

/// FIXED (diagnose-files, #69's class): every reader of the record does
/// `man.get("files") or []`, so a "files" that is a number/true raised
/// TypeError out of analyse() (evidence.py:270, :1253, chain.py:284), and a
/// string or dict was read as a list of its characters or keys. Only the
/// installer writes the record and it always writes a list: anything else is
/// no file list. FIXED (diagnose-bitness): "bitness": "32"/"64" (text) is
/// the number it spells; core/ compared it with 32 and read "32" as 64-bit.
pub fn sane_record(mut d: Dict) -> Dict {
    if let Some(f) = d.get_str("files") {
        if !matches!(f, J::List(_)) && f.truthy() {
            d.set(J::s("files"), J::List(vec![]));
        }
    }
    if let Some(J::Str(b)) = d.get_str("bitness") {
        let b = dlss5_core::py::strip(b);
        if b == "32" || b == "64" {
            let n = if b == "32" { 32 } else { 64 };
            d.set(J::s("bitness"), J::Int(PyInt::from_i64(n)));
        }
    }
    d
}
