//! core/remix.py: what an RTX Remix install looks like, and how DLSS 5 gets
//! into it. The bridge d3d9.dll beside the game, the real runtime in a
//! `.trex` folder, and the rtx.conf key the runtime's fork reads.
//!
//! The option name is read out of the runtime binary: the two community
//! forks name their DLSS-NR options differently (rtx.neuralUplift for
//! Kim2091's gta4-atmos-dlss5, rtx.neuralRendering for lunks'
//! dxvk-remix-plus-dlssnr) and a guessed key is one the runtime never reads.

use std::fs;
use std::io::Read;
use std::path::{Path, PathBuf};
use std::sync::OnceLock;

use dlss5_core::py::chars::{SPACE_CLASS, WORD_CLASS};
use dlss5_core::py::scandir::dir_names;
pub use dlss5_core::py::text::split_keepends;
use regex::Regex;

pub const TREX: &str = ".trex";
pub const RUNTIME_DLL: &str = "d3d9.dll";
/// The caller-identity bridge. Its NAME is load-bearing: the DLSS-NR snippet
/// checks the calling module's path contains "nvngx.dll" (0xbad00002).
pub const REMIX_NVNGX: &str = "remix_nvngx.dll";
pub const DLSSNR: &str = "nvngx_dlssnr.dll";
pub const CONF: &str = "rtx.conf";
pub const LOG: &str = "rtx-remix\\logs\\remix-dxvk.log";

pub const UPLIFT: &str = "uplift";
pub const NEURAL: &str = "neural";
/// The two forks and the option prefix each registers, in PREFIX order.
pub const PREFIX: [(&str, &str); 2] = [(UPLIFT, "rtx.neuralUplift"), (NEURAL, "rtx.neuralRendering")];

/// Folders that never hold a .trex and can hold hundreds of thousands of
/// files. Kept separate from dlss's list so this module imports nothing.
const SKIP_DIRS: [&str; 27] = [
    "content", "paks", "saved", "logs", "movies", "sounds", "music", "videos", "localization",
    "shadercache", "derivedcache", "cache", "textures", "maps", "levels", "audio", "data",
    "assets", "mods", "screenshots", "steamapps", "redist", "_commonredist", "rtx-remix",
    "rtx_comp", "common", "update",
];
const SKIP_PC: &str = "pc";
/// `.trex` sits beside the exe (GTA IV) or one folder down (Portal RTX's
/// bin\); three levels is generous and this runs once per game per scan.
const WALK_DEPTH: usize = 3;

/// A Python exception the port raises where core/remix.py raises.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PyErr(pub &'static str);

fn skipped(name: &str) -> bool {
    let l = name.to_lowercase();
    l == SKIP_PC || SKIP_DIRS.contains(&l.as_str())
}

/// The `.trex` runtime folder under `folder`, or None. Directories only,
/// breadth first, shallow; only a `.trex` holding the runtime DLL counts.
pub fn find_runtime(folder: &Path) -> Option<PathBuf> {
    let mut level = vec![folder.to_path_buf()];
    for _ in 0..WALK_DEPTH {
        let mut nxt = Vec::new();
        for d in &level {
            let cand = d.join(TREX);
            if cand.join(RUNTIME_DLL).is_file() {
                return Some(cand);
            }
            let Ok(names) = dir_names(d) else { continue };
            for n in names {
                // unlike the DLSS walk a dot-folder is what we are after,
                // but only the one we want
                let s = n.to_string_lossy();
                if !skipped(&s) && !s.starts_with('.') {
                    nxt.push(d.join(&n));
                }
            }
        }
        if nxt.is_empty() {
            break;
        }
        level = nxt;
    }
    None
}

pub fn is_remix_game(folder: &Path) -> bool {
    find_runtime(folder).is_some()
}

/// "uplift", "neural" or "": which DLSS 5 fork this runtime is, read out of
/// the 150-230 MB binary in chunks with an overlap for a straddling marker.
pub fn runtime_flavour(trex: &Path) -> &'static str {
    let dll = trex.join(RUNTIME_DLL);
    let marks: Vec<(&str, &[u8])> = PREFIX.iter().map(|(k, v)| (*k, v.as_bytes())).collect();
    let longest = marks.iter().map(|m| m.1.len()).max().unwrap_or(0);
    let mut found = [false; 2];
    let Ok(mut f) = fs::File::open(&dll) else { return "" };
    let mut prev: Vec<u8> = Vec::new();
    let mut chunk = vec![0u8; 1 << 22];
    loop {
        let mut n = 0;
        // f.read(size) on a file returns size bytes unless at the end
        while n < chunk.len() {
            match f.read(&mut chunk[n..]) {
                Ok(0) => break,
                Ok(k) => n += k,
                Err(e) if e.kind() == std::io::ErrorKind::Interrupted => {}
                Err(_) => return "",
            }
        }
        if n == 0 {
            break;
        }
        let mut buf = std::mem::take(&mut prev);
        buf.extend_from_slice(&chunk[..n]);
        for (i, (_, m)) in marks.iter().enumerate() {
            if memfind(&buf, m) {
                found[i] = true;
            }
        }
        if found.iter().all(|x| *x) {
            break;
        }
        prev = buf[buf.len().saturating_sub(longest)..].to_vec();
    }
    // a runtime carrying both (a future merge) is the newer fork's:
    // neuralRendering is the name the drop-in release ships under
    if found[1] {
        NEURAL
    } else if found[0] {
        UPLIFT
    } else {
        ""
    }
}

fn memfind(hay: &[u8], needle: &[u8]) -> bool {
    needle.is_empty() || hay.windows(needle.len()).any(|w| w == needle)
}

/// The rtx.conf key that switches the neural pass on for this fork.
/// Err is Python's ValueError ("not a DLSS 5 Remix runtime: ...").
pub fn enable_key(flavour: &str) -> Result<String, PyErr> {
    match PREFIX.iter().find(|(k, _)| *k == flavour) {
        Some((_, p)) => Ok(format!("{p}.enable")),
        None => Err(PyErr("ValueError")),
    }
}

fn py_parent(p: &Path) -> PathBuf {
    match p.parent() {
        Some(x) => x.to_path_buf(),
        None => p.to_path_buf(),
    }
}

/// The rtx.conf the runtime reads: the game's working directory (one level
/// above `.trex`). An existing file wins so a mod's own conf is edited
/// rather than shadowed by a second copy.
pub fn conf_path(game_folder: &Path, trex: &Path) -> PathBuf {
    let tp = py_parent(trex);
    for base in [tp.as_path(), game_folder] {
        let p = base.join(CONF);
        if p.is_file() {
            return p;
        }
    }
    tp.join(CONF)
}

pub fn log_path(game_folder: &Path) -> PathBuf {
    game_folder.join(LOG)
}

/// The key as _line_re compiles it: key.encode("ascii").
/// None stands for a key that is not a str at all: no .encode, so
/// AttributeError, raised only once the file has been read.
fn key_bytes(key: Option<&str>) -> Result<&[u8], PyErr> {
    let key = key.ok_or(PyErr("AttributeError"))?;
    if key.is_ascii() {
        Ok(key.as_bytes())
    } else {
        Err(PyErr("UnicodeEncodeError"))
    }
}

const BOM: &[u8] = b"\xef\xbb\xbf";

/// re.match(rb"^[ \t]*KEY[ \t]*=", line). FIXED (remix-bom): a line that
/// starts with a UTF-8 BOM is matched after it; core/ never saw a key on
/// the first line of a BOM file, so set_option appended a second copy and
/// option_set said missing.
fn line_match(line: &[u8], key: &[u8]) -> bool {
    let line = line.strip_prefix(BOM).unwrap_or(line);
    let ws = line.iter().take_while(|b| **b == b' ' || **b == b'\t').count();
    for i in 0..=ws {
        let rest = &line[i..];
        if rest.starts_with(key) {
            let after = &rest[key.len()..];
            let w2 = after.iter().take_while(|b| **b == b' ' || **b == b'\t').count();
            if after.get(w2) == Some(&b'=') {
                return true;
            }
        }
    }
    false
}

fn strip_nl(line: &[u8]) -> &[u8] {
    let mut n = line.len();
    while n > 0 && (line[n - 1] == b'\r' || line[n - 1] == b'\n') {
        n -= 1;
    }
    &line[..n]
}

fn read_conf(conf: &Path) -> Result<Vec<u8>, ()> {
    if conf.is_file() {
        fs::read(conf).map_err(|_| ())
    } else {
        Ok(Vec::new())
    }
}

/// Set `key` in rtx.conf, replacing it in place or appending it. Byte-safe:
/// every other line passes through and the file's own line ending is reused.
/// GTA IV's rtx.conf has no final newline, so a plain append glued
/// "...Scale = 3rtx.neuralUplift.enable = True" - one corrupt line and two
/// options lost; a missing final newline is added first.
pub fn set_option(conf: &Path, key: &str, value: &str) -> Result<bool, PyErr> {
    set_option_k(conf, Some(key), value)
}

pub fn set_option_k(conf: &Path, key: Option<&str>, value: &str) -> Result<bool, PyErr> {
    let Ok(data) = read_conf(conf) else { return Ok(false) };
    let nl: &[u8] = if memfind(&data, b"\r\n") { b"\r\n" } else { b"\n" };
    let k = key_bytes(key)?;
    let line = format!("{} = {value}", key.unwrap_or_default());
    if !line.is_ascii() {
        return Err(PyErr("UnicodeEncodeError"));
    }
    let new = line.as_bytes();
    let mut out: Vec<Vec<u8>> = Vec::new();
    let mut replaced = false;
    for ln in split_keepends(&data) {
        if line_match(ln, k) {
            if replaced {
                continue; // a duplicate of a key we just set
            }
            // FIXED (remix-newline): the line keeps its own ending, none
            // when it had none; core/ added one the file did not have.
            let body = strip_nl(ln).len();
            let ending = &ln[body..];
            // FIXED (remix-bom): a replaced first line keeps its BOM
            let mut v = if ln.starts_with(BOM) { BOM.to_vec() } else { Vec::new() };
            v.extend_from_slice(new);
            v.extend_from_slice(ending);
            out.push(v);
            replaced = true;
        } else {
            out.push(ln.to_vec());
        }
    }
    if !replaced {
        if let Some(last) = out.last_mut() {
            if !last.ends_with(b"\n") && !last.ends_with(b"\r") {
                last.extend_from_slice(nl); // the no-trailing-newline case
            }
        }
        let mut v = new.to_vec();
        v.extend_from_slice(nl);
        out.push(v);
    }
    if let Some(parent) = conf.parent() {
        if !parent.as_os_str().is_empty() && fs::create_dir_all(parent).is_err() {
            return Ok(false);
        }
    }
    Ok(fs::write(conf, out.concat()).is_ok())
}

/// Did this file end with a line terminator? Asked before the install so
/// uninstall can hand the file back in the shape it arrived in.
pub fn ends_with_newline(conf: &Path) -> bool {
    match fs::read(conf) {
        Ok(d) => d.is_empty() || d.ends_with(b"\n") || d.ends_with(b"\r"),
        Err(_) => true,
    }
}

/// Take `key` back out of rtx.conf, leaving every other line alone; when
/// the file had no final newline before the install, take that away too.
pub fn remove_option(conf: &Path, key: &str, had_final_newline: bool) -> Result<bool, PyErr> {
    remove_option_k(conf, Some(key), had_final_newline)
}

pub fn remove_option_k(conf: &Path, key: Option<&str>, had_final_newline: bool) -> Result<bool, PyErr> {
    let Ok(data) = read_conf(conf) else { return Ok(false) };
    if data.is_empty() {
        return Ok(false);
    }
    let k = key_bytes(key)?;
    let lines = split_keepends(&data);
    let kept: Vec<&[u8]> = lines.iter().copied().filter(|l| !line_match(l, k)).collect();
    if kept.len() == lines.len() {
        return Ok(false);
    }
    let mut out = kept.concat();
    if !had_final_newline {
        let n = strip_nl(&out).len();
        out.truncate(n);
    }
    // FIXED (remix-bom): taking out a first line that carried the BOM
    // leaves the BOM where it was
    if lines.first().is_some_and(|l| l.starts_with(BOM) && line_match(l, k)) && !out.starts_with(BOM) {
        out.splice(0..0, BOM.iter().copied());
    }
    Ok(fs::write(conf, out).is_ok())
}

/// FIXED (remix-prior): every line of `key` the file holds now, endings
/// kept, byte for byte - what the person had before our line went in, so
/// uninstall can put it back instead of deleting their setting.
pub fn prior_lines(conf: &Path, key: &str) -> Vec<Vec<u8>> {
    let Ok(data) = read_conf(conf) else { return Vec::new() };
    let k = key.as_bytes();
    split_keepends(&data).into_iter().filter(|l| line_match(l, k)).map(|l| l.to_vec()).collect()
}

/// A prior line from an install record is untrusted: it is accepted only
/// when it is one line of `key` (a line break only at its end).
pub fn prior_ok(line: &[u8], key: &str) -> bool {
    let body = strip_nl(line);
    line_match(body, key.as_bytes()) && !body.iter().any(|b| *b == b'\n' || *b == b'\r')
}

/// FIXED (remix-prior): uninstall with the person's own lines of `key`
/// known. The first line of `key` is replaced by `prior` (all of them, in
/// order), any other line of `key` goes, every other line is left alone.
/// Ok(false) when the file holds no line of `key`.
pub fn restore_option(conf: &Path, key: &str, prior: &[Vec<u8>]) -> Result<bool, PyErr> {
    let Ok(data) = read_conf(conf) else { return Ok(false) };
    let k = key_bytes(Some(key))?;
    let mut out: Vec<u8> = Vec::with_capacity(data.len());
    let mut done = false;
    for ln in split_keepends(&data) {
        if line_match(ln, k) {
            if !done {
                let mut put: Vec<u8> = prior.concat();
                // our line sat mid-file with an ending: so must the last
                // restored one, or it would glue onto the next line
                if !ln.is_empty() && strip_nl(ln).len() < ln.len() && strip_nl(&put).len() == put.len() {
                    put.extend_from_slice(&ln[strip_nl(ln).len()..]);
                }
                out.extend_from_slice(&put);
                done = true;
            }
        } else {
            out.extend_from_slice(ln);
        }
    }
    if !done {
        return Ok(false);
    }
    Ok(fs::write(conf, out).is_ok())
}

/// Is `key` present in rtx.conf at all? (The diagnosis asks this.)
pub fn option_set(conf: &Path, key: &str) -> Result<bool, PyErr> {
    option_set_k(conf, Some(key))
}

pub fn option_set_k(conf: &Path, key: Option<&str>) -> Result<bool, PyErr> {
    let Ok(data) = fs::read(conf) else { return Ok(false) };
    let k = key_bytes(key)?;
    Ok(split_keepends(&data).iter().any(|l| line_match(strip_one_end(l), k)))
}

/// bytes.splitlines() without keepends: the one terminator goes.
fn strip_one_end(l: &[u8]) -> &[u8] {
    if l.ends_with(b"\r\n") {
        &l[..l.len() - 2]
    } else if l.ends_with(b"\n") || l.ends_with(b"\r") {
        &l[..l.len() - 1]
    } else {
        l
    }
}

// Everything the runtime says about the neural pass, quoted from the fork's
// own source (Kim2091/dxvk-remix gta4-atmos-dlss5, rtx_neural_uplift.cpp and
// rtx_ngx_wrapper.cpp) and checked against the strings in the runtime.
pub const LOADED: &str = "[DLSS-NR] Loaded ";
pub const INITIALISED: &str = "[DLSS-NR] Snippet initialized";

// Python's \w is str.isalnum() or "_", its \S is "not str.isspace()".
const PY_W: &str = WORD_CLASS;
const PY_S: &str = SPACE_CLASS;

/// "[DLSS-NR] Created the Neural Uplift feature (id 18, preset 0) at 1920x1080"
pub fn created_re() -> &'static Regex {
    static R: OnceLock<Regex> = OnceLock::new();
    R.get_or_init(|| {
        Regex::new(&format!(
            r"\[DLSS-NR\] Created the ([{PY_W} ]+) feature \(id (\d+), preset (\d+)\)(?: at ([^{PY_S}]+))?"
        ))
        .unwrap()
    })
}

/// (phrase in the log, what to do about it). The forks' own wording.
pub const FAILURES: [(&str, &str); 13] = [
    ("nvngx_dlssnr.dll could not be loaded",
     "The runtime found nvngx_dlssnr.dll but Windows refused to load it - usually a build for another card, or antivirus quarantine. Install again; the tool picks a build that matches your card."),
    ("nvngx_dlssnr.dll was not found",
     "nvngx_dlssnr.dll has to sit INSIDE the .trex folder, beside the runtime. Install again to put it back."),
    ("nvngx_dlssnr.dll not found",
     "nvngx_dlssnr.dll has to sit INSIDE the .trex folder, beside the runtime. Install again to put it back."),
    ("nvngx_dlssnr.dll does not export the Vulkan NGX entry points",
     "That nvngx_dlssnr build has no Vulkan entry points, and Remix renders on Vulkan. Install again and let the tool pick the build."),
    ("snippet failed to load",
     "The snippet did not initialise. Check nvngx_dlssnr.dll is in the .trex folder and that your driver is 570 or newer."),
    ("the caller check could not be bypassed",
     "The snippet only answers a caller whose module path contains 'nvngx.dll'. remix_nvngx.dll must keep exactly that name in the .trex folder - it is what satisfies the check."),
    ("[DLSS-NR] Failed to create the Neural Uplift feature",
     "NGX refused the feature. Almost always the nvngx_dlssnr build does not match the card; install again and let the tool choose."),
    // lunks/dxvk-remix-plus-dlssnr, read out of its dlssnr-v1 d3d9.dll; each
    // is followed by NGX's reason
    ("NVIDIA DLSS-NR not available:",
     "The runtime could not use nvngx_dlssnr.dll - the reason is on the same line. It can be a file missing from the .trex folder or a build for another card; install again, and if it repeats, press 'report a bug'."),
    ("NVSDK_NGX_VULKAN_Init_Ext failed for DLSS-NR:",
     "NGX would not start on Vulkan - the reason is on the same line. Install again; if it repeats, press 'report a bug'."),
    ("AllocateParameters failed for DLSS-NR:",
     "NGX would not hand out its parameter block. Install again; if it repeats, the nvngx_dlssnr build does not fit this runtime."),
    ("Failed to create DLSS-NR feature:",
     "NGX refused the feature. Almost always the nvngx_dlssnr build does not match the card; install again and let the tool choose."),
    ("NVSDK_NGX_VULKAN_EvaluateFeature failed for DLSS-NR:",
     "The feature was created and failed on its first frames. The reason is on the same line; if it repeats, press 'report a bug'."),
    ("does not export the full NVSDK_NGX_VULKAN_* surface",
     "That nvngx_dlssnr build has no Vulkan entry points, and Remix renders on Vulkan. Install again and let the tool pick the build."),
];

// lunks' runtime: its own words for loaded / working / off / skipped, with
// no "[DLSS-NR]" prefix, so none of the lines above catch these.
pub const NR_LOADED: &str = "NVIDIA DLSS-NR snippet loaded from ";
pub const NR_INACTIVE: &str = "NVIDIA DLSS-NR inactive:";

pub fn nr_evaluated_re() -> &'static Regex {
    static R: OnceLock<Regex> = OnceLock::new();
    R.get_or_init(|| Regex::new(r"NVIDIA DLSS-NR evaluated \(count=(\d+)").unwrap())
}

pub fn nr_skipped_re() -> &'static Regex {
    static R: OnceLock<Regex> = OnceLock::new();
    R.get_or_init(|| Regex::new(r"NVIDIA DLSS-NR skipped: ([^\r\n]*)").unwrap())
}

/// re.findall with groups: one Vec of group texts per match, "" for a
/// group that did not take part.
pub fn findall(re: &Regex, text: &str) -> Vec<Vec<String>> {
    re.captures_iter(text)
        .map(|c| (1..c.len()).map(|i| c.get(i).map(|m| m.as_str().to_string()).unwrap_or_default()).collect())
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn line_regex() {
        assert!(line_match(b"  rtx.a = 1\r\n", b"rtx.a"));
        assert!(line_match(b"\trtx.a\t=", b"rtx.a"));
        assert!(!line_match(b"#rtx.a = 1", b"rtx.a"));
        assert!(!line_match(b"rtx.ab = 1", b"rtx.a"));
        assert!(line_match(b"   x=", b" x"));
    }

    #[test]
    fn split() {
        assert_eq!(split_keepends(b"a\r\nb\rc\nd"), vec![&b"a\r\n"[..], b"b\r", b"c\n", b"d"]);
    }
}
