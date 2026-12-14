//! core/amdnr.py: the amd route (TheAutomatic's DLSSNR-AMD on a Radeon).
//!
//! Which release asset, which of the package's two layouts a game gets,
//! the refusals, the two ini edits, the model-pack difference and what
//! dlssnr-amd.log says; prepare.rs fetches, unpacks and runs the package's
//! model tools.

use std::path::Path;
use std::sync::OnceLock;

use dlss5_core::py::{self, val};
use dlss5_core::py::err::{PyErr, PyResult};
use regex::Regex;
use serde_json::Value;

mod prepare;
pub use prepare::*;

pub const ROUTE: &str = "amd";
pub const REPO: &str = "TheAutomatic/DLSSNR-AMD";
pub const LIST_API: &str = "https://api.github.com/repos/TheAutomatic/DLSSNR-AMD/releases?per_page=20";
pub const SKIP: [&str; 3] = ["-launcher-", "redotter", "lang-cjk"];
pub const DIR: &str = "dlssnr-amd";
pub const INI: &str = "dlssnr-amd.ini";
pub const LOG: &str = "dlssnr-amd.log";
pub const CRASH: &str = "dlssnr-amd-crash.dmp";
pub const ADDON64: &str = "dlssnr_amd.addon64";
pub const ADDON32: &str = "dlssnr_amd.addon32";
pub const ASI: &str = "dlssnr-amd.asi";
pub const PROBE: &str = "nr_present_probe.exe";
pub const HAND_RECORD: &str = "dlssnr-amd-install.txt";
pub const HAND_BACKUP: &str = "dlssnr-amd-backup";
pub const SUB_OPTI: &str = "optiscaler";
pub const SUB_RESHADE: &str = "reshade-feeder";
pub const OPTI_PLUGIN: &str = "OptiScaler/plugins/dlssnr-amd.asi";
pub const OPTI_KEYS: [(&str, &str, &str); 4] = [
    ("Plugins", "LoadAsiPlugins", "true"),
    ("Log", "LogToFile", "true"),
    ("Log", "LogLevel", "1"),
    ("Menu", "FGShortcutKey", "-1"),
];
pub const SMALL: &str = "CC_SMALL_FP8";
pub const SILVER: &str = "CC_SILVER_AARDWOLD";
pub const SMALL_OPT: &str = "CC_SMALL_FP8_OPTIMIZED";
pub const SILVER_OPT: &str = "CC_SILVER_AARDWOLD_OPTIMIZED";
pub const MODEL_SHA: [(&str, &str); 2] = [
    ("CC_SMALL_FP8.bin", "7e966e2639dbec6596aa0bac3b8761137d2c40ca8cb4aca30df7ca10043c6e33"),
    ("CC_SILVER_AARDWOLD.bin", "2b41c888cf4155b8958c665ba64018ab0bd25c85fc71a2b6db86d0d04d1f7fbd"),
];
pub const EXTRACTOR: &str = "model-tools/dlssnr_extract_model.exe";
pub const INT4_TOOL: &str = "model-tools/dlssnr-int4-weights.exe";
pub const TOOL_SECONDS: i64 = 600;
pub const UNPACK: [&str; 10] = [
    "reshade/", "optiscaler/", "dlssnr-amd/", "ini/", "model-tools/",
    "CC_SMALL_FP8_OPTIMIZED/", "CC_SILVER_AARDWOLD_OPTIMIZED/", "LICENSE", "NOTICE", "README.txt",
];
pub const DLSSNR_PICKS: [&str; 2] = ["310.9.16-nvidia", "310.8.0"];

fn re(cell: &'static OnceLock<Regex>, pat: &str) -> &'static Regex {
    cell.get_or_init(|| Regex::new(pat).unwrap())
}

macro_rules! rx {
    ($pat:expr) => {{
        static C: OnceLock<Regex> = OnceLock::new();
        re(&C, $pat)
    }};
}

/// ZIP_RE.match: Python's `$` also matches before one final newline.
fn zip_match(name: &str) -> Option<String> {
    rx!(r"(?i)^DLSSNR-AMD-Vulkan-Windows-[\w.\-]+?-preview-(x86_64|i686)\.zip\n?\z")
        .captures(name)
        .map(|c| c[1].to_string())
}

pub fn asset_bits(name: &str) -> Option<i64> {
    let arch = zip_match(name)?;
    let low = name.to_lowercase();
    if SKIP.iter().any(|s| low.contains(s)) {
        return None;
    }
    Some(if arch.to_lowercase() == "x86_64" { 64 } else { 32 })
}

fn get<'a>(v: &'a Value, k: &str) -> &'a Value {
    v.get(k).unwrap_or(&Value::Null)
}

fn or_str(v: &Value, dflt: &str) -> String {
    if val::truthy(v) { val::str_of(v) } else { dflt.to_string() }
}

/// (tag, asset name, url, sha256 or "") of the newest release with the
/// package for `bits`.
pub fn pick_asset(rels: &Value, bits: i64) -> PyResult<Option<(String, String, String, String)>> {
    let mut rows: Vec<&Value> = match rels {
        Value::Array(a) => a.iter().filter(|r| r.is_object() && !val::truthy(get(r, "draft"))).collect(),
        _ => vec![],
    };
    // sort(key=str(published_at or ""), reverse=True): stable
    let keys: Vec<String> = rows.iter().map(|r| or_str(get(r, "published_at"), "")).collect();
    let mut idx: Vec<usize> = (0..rows.len()).collect();
    idx.sort_by(|&a, &b| keys[b].cmp(&keys[a]));
    rows = idx.into_iter().map(|i| rows[i]).collect();
    for r in rows {
        let assets = get(r, "assets");
        let list: Vec<Value> = if val::truthy(assets) {
            match assets {
                Value::Array(a) => a.clone(),
                Value::Object(_) | Value::String(_) => vec![],
                _ => return Err(PyErr::new("TypeError", "not iterable")),
            }
        } else {
            vec![]
        };
        for a in &list {
            if !a.is_object() {
                continue;
            }
            let name = or_str(get(a, "name"), "");
            let url = or_str(get(a, "browser_download_url"), "");
            if !url.is_empty() && asset_bits(&name) == Some(bits) {
                let dig = or_str(get(a, "digest"), "");
                let sha = if dig.to_lowercase().starts_with("sha256:") {
                    dig.chars().skip(7).collect::<String>().to_lowercase()
                } else {
                    String::new()
                };
                return Ok(Some((or_str(get(r, "tag_name"), "?"), name, url, sha)));
            }
        }
    }
    Ok(None)
}

/// The package's route for this game, or None when none is offered.
pub fn sub_route(api: Option<&str>, bits: Option<i64>, native_dlss: bool, upscaler: &str) -> Option<&'static str> {
    let a = api.unwrap_or("").to_uppercase();
    if bits == Some(64) && matches!(a.as_str(), "DX11" | "DX12" | "VULKAN") && (native_dlss || !upscaler.is_empty()) {
        return Some(SUB_OPTI);
    }
    if matches!(a.as_str(), "DX10" | "DX11") && matches!(bits, Some(32) | Some(64)) {
        return Some(SUB_RESHADE);
    }
    if a == "DX12" && bits == Some(64) {
        return Some(SUB_RESHADE);
    }
    None
}

pub fn why_not(api: Option<&str>, bits: Option<i64>) -> String {
    let a = api.unwrap_or("").to_uppercase();
    if a == "DX12" && bits == Some(32) {
        return "DLSSNR-AMD does not run on 32-bit DirectX 12 games.".into();
    }
    if a == "VULKAN" {
        return "DLSSNR-AMD reaches a Vulkan game without a DLSS, FSR or XeSS option only through a Vulkan loader and layer of its own in the game folder; this tool does not install that part.".into();
    }
    if a == "DX9" {
        return "DLSSNR-AMD reaches DirectX 9 games only through DXVK and a Vulkan layer of its own in the game folder; this tool does not install that part.".into();
    }
    let shown = match api {
        Some(x) if !x.is_empty() => x,
        _ => "an unknown API",
    };
    format!(
        "DLSSNR-AMD runs on DirectX 10/11/12 games, and on 64-bit Vulkan games with a DLSS, FSR or XeSS option; this game reads as {shown}."
    )
}

/// The network a game starts with, from the model files at hand.
pub fn start_model(have: &[String]) -> &'static str {
    if have.iter().any(|n| n == "CC_SMALL_FP8.bin") { SMALL } else { SILVER }
}

pub fn ini_source(sub: &str) -> &'static str {
    if sub == SUB_OPTI { "dlssnr-amd-optiscaler-renodx.ini" } else { "dlssnr-amd-addon.ini" }
}

/// ini_text's edit: the network a game starts with and, on the ReShade
/// route, the RenoDX style switched on.
pub fn ini_edit(raw: &str, sub: &str, model: &str) -> PyResult<String> {
    let mut lines: Vec<String> = py::splitlines(raw).into_iter().map(String::from).collect();
    let mut section = String::new();
    let mut did_model = false;
    let mut did_renodx = sub == SUB_OPTI;
    for line in lines.iter_mut() {
        if let Some(c) = rx!(r"^\[([^\]]+)\]").captures(line) {
            section = c[1].to_string();
            continue;
        }
        if section == "RenoDX" && sub != SUB_OPTI && line == "Enabled = 0" {
            *line = "Enabled = 1".into();
            did_renodx = true;
        } else if section == "Network" && line.starts_with("Model = ") {
            *line = format!("Model = {model}");
            did_model = true;
        }
    }
    if !did_model || !did_renodx {
        return Err(PyErr::new(
            "RuntimeError",
            "The DLSSNR-AMD package's dlssnr-amd.ini is not as expected ([Network] Model or [RenoDX] Enabled is missing) - its layout changed. Nothing was installed.",
        ));
    }
    Ok(lines.join("\r\n") + "\r\n")
}

/// OptiScaler.ini with OPTI_KEYS set, first occurrence per section.
pub fn opti_ini(raw: &str) -> PyResult<String> {
    let nl = if raw.contains("\r\n") { "\r\n" } else { "\n" };
    let mut lines: Vec<String> = raw.split(nl).map(String::from).collect();
    let mut seen: Vec<String> = vec![];
    let mut section: Option<String> = None;
    for line in lines.iter_mut() {
        if let Some(c) = rx!(r"^[\s\x1c-\x1f]*\[([^\]]+)\]").captures(line) {
            section = Some(c[1].to_string());
            continue;
        }
        let Some(sec) = section.as_deref().filter(|s| !s.is_empty()) else { continue };
        if let Some(c) = rx!(r"^[\s\x1c-\x1f]*([A-Za-z0-9_]+)[\s\x1c-\x1f]*=").captures(line) {
            let k = c[1].to_string();
            let key = format!("{sec}|{k}");
            let want = OPTI_KEYS.iter().find(|(s, kk, _)| format!("{s}|{kk}") == key);
            if let Some((_, _, v)) = want {
                if !seen.contains(&key) {
                    *line = format!("{k}={v}");
                    seen.push(key);
                }
            }
        }
    }
    for (s, k, _) in OPTI_KEYS {
        if !seen.contains(&format!("{s}|{k}")) {
            return Err(PyErr::new(
                "RuntimeError",
                format!("OptiScaler.ini in the DLSSNR-AMD package has no [{s}] {k} - not the OptiScaler it was made with. Nothing was installed."),
            ));
        }
    }
    Ok(lines.join(nl))
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct LogRead {
    pub loaded: bool,
    pub ran: bool,
    pub why: String,
}

/// The words of the lines read_log uses, for the report's excerpt.
pub const LOG_KEEP: [&str; 10] = ["[nr] ", "[d3d12] ", "Cannot run: ", "Not running: ", "cannot run here: ",
    "ACO Mode: off", "ACO's machine code only", "no dlssnr-amd folder", "OptiScaler plugin", "dlssnr-amd.asi"];

/// What dlssnr-amd.log says about the last run. The words are the 0.1.1m1
/// binaries' own log format strings (see the Python twin): a count proves NR
/// ran when it has a non-zero digit (no integer parse, so a 30-digit count
/// reads alike in both twins), and a reason counts only after the last line
/// that proved NR ran.
pub fn read_log(text: &str) -> LogRead {
    let loaded = rx!(r"\[nr\] (?:ReShade add-on loaded from|vulkan-1\.dll is loaded)|OptiScaler plugin|dlssnr-amd\.asi")
        .is_match(text);
    let mut ran_end: Option<usize> = None;
    for c in rx!(r"\[nr\] (?:last [0-9]+ s|session): ([0-9]+) evaluations ran NR|\[d3d12\] last [0-9]+ s: ([0-9]+) frames ran NR|\[nr\] frames: ([0-9]+) enhanced|: NR on ([0-9]+), rebuilt [0-9]+")
        .captures_iter(text)
    {
        let n = (1..=4).find_map(|i| c.get(i)).map(|g| g.as_str()).unwrap_or("");
        if n.bytes().any(|b| (b'1'..=b'9').contains(&b)) {
            let end = c.get(0).unwrap().end();
            ran_end = Some(text[end..].find('\n').map(|i| end + i).unwrap_or(text.len()));
        }
    }
    let ran = ran_end.is_some();
    let from = ran_end.unwrap_or(0);
    let pats: [&'static Regex; 6] = [
        rx!(r"no dlssnr-amd folder in[^\n]*"),
        rx!(r"ACO Mode: off in this run[^\n]*"),
        rx!(r"this GPU \(RDNA3\) runs NR as ACO's machine code only[^\n]*"),
        rx!(r"Not running: [^\n]*"),
        rx!(r"Cannot run: [^\n]*"),
        rx!(r"[^\n]*cannot run here: [^\n]*"),
    ];
    let mut why = String::new();
    for p in pats {
        if let Some(m) = p.find_iter(text).filter(|m| m.start() >= from).last() {
            why = py::strip(m.as_str()).to_string();
            break;
        }
    }
    LogRead { loaded, ran, why }
}

/// The build-list entry to read the model from.
pub fn dlssnr_entry(entries: &Value, want: &str) -> Option<Value> {
    let rows: Vec<&Value> = match entries {
        Value::Array(a) => a.iter().filter(|e| e.is_object()).collect(),
        _ => vec![],
    };
    let is = |v: &Value, s: &str| v.as_str() == Some(s);
    if !want.is_empty() {
        return rows.into_iter().find(|e| is(get(e, "label"), want) || is(get(e, "tag"), want)).cloned();
    }
    for label in DLSSNR_PICKS {
        if let Some(hit) = rows.iter().find(|e| is(get(e, "label"), label)) {
            return Some((*hit).clone());
        }
    }
    None
}

/// Why this install cannot start, or "".
#[allow(clippy::too_many_arguments)]
pub fn refusal(
    api: Option<&str>,
    bits: Option<i64>,
    native_dlss: bool,
    upscaler: &str,
    root: &Path,
    card: Option<&str>,
    arch: Option<&str>,
    ignore_card: bool,
) -> String {
    if !ignore_card {
        if card.is_none_or(|c| c.is_empty()) {
            return "DLSSNR-AMD runs on a Radeon card, and this PC has none the tool can see (or it also has an NVIDIA card, which takes the other routes).".into();
        }
        if let Some(why) = dlss5_gpu::amd_refusal(card, arch) {
            return why;
        }
    }
    if sub_route(api, bits, native_dlss, upscaler).is_none() {
        return why_not(api, bits);
    }
    if root.join(HAND_RECORD).is_file() {
        return format!(
            "DLSSNR-AMD was installed into this folder by its own installer ({HAND_RECORD} is here). Remove that install with its install.bat (Uninstall) first, then install again."
        );
    }
    String::new()
}

// ------------------------------------------------------------- the delta

fn sl(b: &[u8], from: usize, len: u64) -> &[u8] {
    let s = from.min(b.len());
    let e = (from as u128 + len as u128).min(b.len() as u128) as usize;
    &b[s..e.max(s)]
}

fn le(b: &[u8]) -> u128 {
    // int.from_bytes on up to 8 bytes
    b.iter().rev().fold(0u128, |a, &x| (a << 8) | x as u128)
}

fn u32_at(b: &[u8], at: usize) -> u64 {
    le(sl(b, at, 4)) as u64
}

fn u64_at(b: &[u8], at: usize) -> u64 {
    le(sl(b, at, 8)) as u64
}

fn val_err(msg: impl Into<String>) -> PyErr {
    PyErr::new("ValueError", msg.into())
}

/// A model pack with the package's difference file applied (install.ps1's
/// New-DeltaWeights, byte for byte).
pub fn delta(base: &[u8], diff: &[u8]) -> PyResult<Vec<u8>> {
    if sl(base, 0, 8) != b"NRMODEL1" {
        return Err(val_err("not a model pack"));
    }
    let count_pack = u32_at(base, 8);
    let mut index: Vec<(String, (u64, u64))> = vec![];
    let mut at: usize = 16;
    for _ in 0..count_pack {
        let n = u32_at(base, at) as usize;
        let name = py::text::decode_utf8(sl(base, at + 4, n as u64))?;
        let entry = (u64_at(base, at + 4 + n), u64_at(base, at + 12 + n));
        match index.iter_mut().find(|(k, _)| *k == name) {
            Some(e) => e.1 = entry,
            None => index.push((name, entry)),
        }
        at += 4 + n + 16;
    }
    let index_end = at;
    let find = |k: &str| index.iter().find(|(n, _)| n == k).map(|(_, v)| *v);
    if sl(diff, 0, 8) != b"NRXDIFF1" {
        return Err(val_err("not a weights difference"));
    }
    let count = u32_at(diff, 8);
    let mut pack: Vec<u8> = base.to_vec();
    let mut added: Vec<(String, Vec<u8>)> = vec![];
    let mut at: usize = 12;
    for _ in 0..count {
        let n = u32_at(diff, at) as usize;
        let name = py::text::decode_utf8(sl(diff, at + 4, n as u64))?;
        let size = u64_at(diff, at + 4 + n);
        at += 4 + n + 8;
        let chunk = sl(diff, at, size);
        if chunk.len() as u64 != size {
            return Err(val_err(format!("{name}: the difference is cut short")));
        }
        let size = size as usize;
        match find(&name) {
            None => {
                let src = match name.find('/') {
                    Some(i) => &name[i + 1..],
                    None => "",
                };
                let hit = find(src).filter(|v| v.1 == size as u64);
                let Some((off, _)) = hit else {
                    return Err(val_err(format!("{name}: an added entry without {src} of {size} bytes")));
                };
                let orig = sl(base, off as usize, size as u64);
                let mut out = chunk.to_vec();
                for (i, x) in orig.iter().enumerate() {
                    out[i] ^= x;
                }
                added.push((name, out));
            }
            Some((off, have)) => {
                if have != size as u64 {
                    return Err(val_err(format!("{name}: not in the pack with {size} bytes")));
                }
                let off = off as usize;
                let s = off.min(pack.len());
                let e = (off + size).min(pack.len()).max(s);
                let mut out = chunk.to_vec();
                for (i, x) in pack[s..e].iter().enumerate() {
                    out[i] ^= x;
                }
                // pack[off:off+size] = out: a short slice grows the pack
                pack.splice(s..e, out);
            }
        }
        at += size;
    }
    if at != diff.len() {
        return Err(val_err(format!("{} bytes left over", diff.len() as i128 - at as i128)));
    }
    if added.is_empty() {
        return Ok(pack);
    }
    let grow: u64 = added.iter().map(|(nm, _)| 4 + nm.len() as u64 + 16).sum();
    let over = || PyErr::new("OverflowError", "int too big to convert");
    let mut out: Vec<u8> = sl(&pack, 0, 8).to_vec();
    out.extend_from_slice(&((count_pack + added.len() as u64) as u32).to_le_bytes());
    if count_pack + added.len() as u64 > u32::MAX as u64 {
        return Err(over());
    }
    out.extend_from_slice(sl(&pack, 12, 4));
    let mut at: usize = 16;
    for _ in 0..count_pack {
        let n = u32_at(&pack, at) as usize;
        out.extend_from_slice(sl(&pack, at, 4 + n as u64));
        let off = u64_at(&pack, at + 4 + n).checked_add(grow).ok_or_else(over)?;
        out.extend_from_slice(&off.to_le_bytes());
        out.extend_from_slice(sl(&pack, at + 12 + n, 8));
        at += 4 + n + 16;
    }
    let mut end = (pack.len() as u64).checked_add(grow).ok_or_else(over)?;
    for (nm, data) in &added {
        let nb = nm.as_bytes();
        out.extend_from_slice(&(nb.len() as u32).to_le_bytes());
        out.extend_from_slice(nb);
        out.extend_from_slice(&end.to_le_bytes());
        out.extend_from_slice(&(data.len() as u64).to_le_bytes());
        end = end.checked_add(data.len() as u64).ok_or_else(over)?;
    }
    out.extend_from_slice(&pack[index_end.min(pack.len())..]);
    for (_, data) in &added {
        out.extend_from_slice(data);
    }
    Ok(out)
}

// ------------------------------------------------------------- the release

/// (tag, asset name, url, sha256 or "") of the package for this bitness:
/// the API's list, then github.com's pages, then the newest copy in the
/// cache (dlss5-download-shapes-rot).
pub fn resolve(net: &dlss5_net::Net, bits: i64) -> PyResult<(String, String, String, String)> {
    let mut errors: Vec<String> = vec![];
    match net.json(LIST_API).and_then(|v| pick_asset(&v, bits)) {
        Ok(Some(hit)) => return Ok(hit),
        Ok(None) => errors.push(format!("no release carries a {bits}-bit DLSSNR-AMD-Vulkan-Windows package")),
        Err(e) => errors.push(format!("GitHub: {}", e.msg)),
    }
    for (tag, _pre) in net.release_tags_html(REPO, 1).into_iter().take(4) {
        for (name, url) in net.release_assets_html(REPO, &tag) {
            if asset_bits(&name) == Some(bits) && !url.is_empty() {
                return Ok((tag, name, url, String::new()));
            }
        }
    }
    if let Ok(dir) = net.cache_dir() {
        let mut cached: Vec<(std::time::SystemTime, std::path::PathBuf)> = std::fs::read_dir(&dir)
            .map(|rd| {
                rd.flatten()
                    .map(|e| e.path())
                    .filter(|p| {
                        let n = p.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default();
                        n.starts_with("DLSSNR-AMD-Vulkan-Windows-") && n.ends_with(".zip") && asset_bits(&n) == Some(bits)
                    })
                    .filter_map(|p| std::fs::metadata(&p).and_then(|m| m.modified()).ok().map(|t| (t, p)))
                    .collect()
            })
            .unwrap_or_default();
        cached.sort();
        if let Some((_, p)) = cached.last() {
            let n = p.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default();
            let ver = rx!(r"(?i)^DLSSNR-AMD-Vulkan-Windows-([\w.\-]+?)-preview-")
                .captures(&n)
                .map(|c| c[1].to_string())
                .unwrap_or_default();
            let uri = format!("file:///{}", p.to_string_lossy().replace('\\', "/"));
            return Ok((format!("v{ver}"), n, uri, String::new()));
        }
    }
    Err(PyErr::new("RuntimeError", format!("Could not find a DLSSNR-AMD release: {}", errors.join("; "))))
}
