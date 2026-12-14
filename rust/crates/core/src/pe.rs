//! Windows PE (executable) inspection: bitness, import table, graphics API,
//! and which executable in a folder is the game. A port of core/pe.py; the
//! comments there carry the issue history behind every rule, and the two
//! are kept answer-for-answer equal by _tools/rust_diff.py.

use std::collections::{HashMap, HashSet};
use std::fs::{self, File};
use std::io::{Read, Seek, SeekFrom};
use std::path::{Path, PathBuf};
use std::sync::OnceLock;
use std::time::{Duration, Instant};

use regex::Regex;

use crate::py::scandir::scandir;
use crate::{log, py};

pub const PE_X64: u16 = 0x8664;
pub const PE_X86: u16 = 0x014C;

const SKIP_PARTS: &[&str] = &[
    "srcds", "unins", "setup", "vcredist", "dxsetup", "dotnet", "prereq", "redist",
    "crashhandler", "crashreport", "crashpad", "easyanticheat", "battleye",
    "touchup", "installer", "activation", "cleanup", "helper", "webhelper",
    "unitycrashhandler", "ue4prereqsetup", "ue5prereqsetup", "epicwebhelper",
    "dlss5-feed-host", "nr_present_probe", "digitalextras", "extrasapp", "artbook", "soundtrack",
    "lightmass", "shadercompileworker", "unrealfrontend", "unrealpak",
    "unrealinsights", "swarmagent", "unrealversionselector", "unrealcefsubprocess",
];

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum PeError {
    /// What core.pe raises as PEError.
    Pe(String),
    /// A manifest whose "files" is a number: Python's loop over it raises
    /// TypeError, which nothing in the chain catches. Never built since the
    /// fix round (pe-files); kept so the callers' arms still say what it was.
    #[allow(dead_code)]
    BadManifest,
}

impl std::fmt::Display for PeError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            PeError::Pe(m) => f.write_str(m),
            PeError::BadManifest => f.write_str("dlss5-autopilot.json: 'files' is not a list"),
        }
    }
}

type R<T> = Result<T, PeError>;

fn u16_at(b: &[u8], o: usize) -> Option<u16> {
    b.get(o..o.checked_add(2)?).map(|s| u16::from_le_bytes([s[0], s[1]]))
}

fn u32_at(b: &[u8], o: usize) -> Option<u32> {
    b.get(o..o.checked_add(4)?).map(|s| u32::from_le_bytes([s[0], s[1], s[2], s[3]]))
}

/// "310.8.0" - the version stamped in a file, or "" if it has none.
#[cfg(windows)]
pub fn file_version(path: &Path) -> String {
    use std::os::windows::ffi::OsStrExt;
    use windows_sys::Win32::Storage::FileSystem::{
        GetFileVersionInfoSizeW, GetFileVersionInfoW, VerQueryValueW,
    };
    let wide: Vec<u16> = path.as_os_str().encode_wide().chain(Some(0)).collect();
    unsafe {
        let size = GetFileVersionInfoSizeW(wide.as_ptr(), std::ptr::null_mut());
        if size == 0 {
            return String::new();
        }
        let mut buf = vec![0u8; size as usize];
        if GetFileVersionInfoW(wide.as_ptr(), 0, size, buf.as_mut_ptr().cast()) == 0 {
            return String::new();
        }
        let root: [u16; 2] = [b'\\' as u16, 0];
        let mut block: *mut core::ffi::c_void = std::ptr::null_mut();
        let mut len: u32 = 0;
        if VerQueryValueW(buf.as_ptr().cast(), root.as_ptr(), &mut block, &mut len) == 0 {
            return String::new();
        }
        if len < 52 || block.is_null() {
            return String::new();
        }
        let data = std::slice::from_raw_parts(block as *const u8, 16);
        let sig = u32_at(data, 0).unwrap_or(0);
        if sig != 0xFEEF04BD {
            return String::new();
        }
        let ms = u32_at(data, 8).unwrap_or(0);
        let ls = u32_at(data, 12).unwrap_or(0);
        let mut parts = vec![ms >> 16, ms & 0xFFFF, ls >> 16, ls & 0xFFFF];
        while parts.len() > 3 && *parts.last().unwrap() == 0 {
            parts.pop();
        }
        parts.iter().map(u32::to_string).collect::<Vec<_>>().join(".")
    }
}

#[cfg(not(windows))]
pub fn file_version(_path: &Path) -> String {
    String::new()
}

/// 32 or 64, from the COFF header's Machine field.
pub fn exe_bitness(path: &Path) -> R<u32> {
    let cant = |e: std::io::Error| PeError::Pe(format!("Cannot read {}: {e}", py::name(path)));
    let mut f = File::open(path).map_err(cant)?;
    let mut head = Vec::with_capacity(0x40);
    (&mut f).take(0x40).read_to_end(&mut head).map_err(cant)?;
    if head.len() < 0x40 || &head[..2] != b"MZ" {
        return Err(PeError::Pe("Not a Windows executable (no MZ signature).".into()));
    }
    let off = u32_at(&head, 0x3C).unwrap_or(0);
    f.seek(SeekFrom::Start(off as u64)).map_err(cant)?;
    let mut sig = Vec::with_capacity(6);
    (&mut f).take(6).read_to_end(&mut sig).map_err(cant)?;
    if sig.len() < 6 || &sig[..4] != b"PE\0\0" {
        return Err(PeError::Pe("No PE header found.".into()));
    }
    match u16_at(&sig, 4).unwrap_or(0) {
        PE_X64 => Ok(64),
        PE_X86 => Ok(32),
        m => Err(PeError::Pe(format!("Unsupported machine type: 0x{m:04x}"))),
    }
}

fn bits_of(path: &Path) -> Option<u32> {
    exe_bitness(path).ok()
}

/// Reads small regions of a file by offset, the way pe_imports' at() does.
struct At {
    f: File,
    size: u64,
}

impl At {
    fn open(path: &Path) -> Option<At> {
        let size = fs::metadata(path).ok()?.len();
        Some(At { f: File::open(path).ok()?, size })
    }

    fn at(&mut self, off: u64, n: u64) -> Vec<u8> {
        if off >= self.size {
            return Vec::new();
        }
        let mut out = Vec::new();
        if self.f.seek(SeekFrom::Start(off)).is_err() {
            return out;
        }
        let _ = (&mut self.f).take(n).read_to_end(&mut out);
        out
    }
}

/// Lower-cased DLL names from the static (or, with `delay`, the
/// delay-load) import table. Empty when anything cannot be parsed.
pub fn pe_imports(path: &Path, delay: bool) -> Vec<String> {
    pe_imports_opt(path, delay).unwrap_or_default()
}

fn pe_imports_opt(path: &Path, delay: bool) -> Option<Vec<String>> {
    let mut r = At::open(path)?;
    let head = r.at(0, 0x40);
    if head.len() < 0x40 || &head[..2] != b"MZ" {
        return None;
    }
    let pe = u32_at(&head, 0x3C)? as u64;
    if r.at(pe, 4) != b"PE\0\0" {
        return None;
    }
    let coff = r.at(pe + 4, 20);
    if coff.len() < 20 {
        return None;
    }
    let n_sections = u16_at(&coff, 2)? as u64;
    let opt_size = u16_at(&coff, 16)? as u64;
    let opt = pe + 24;
    let magic_b = r.at(opt, 2);
    let magic = u16_at(&magic_b, 0)?;
    let dd: u64 = match magic {
        0x20B => 112,
        0x10B => 96,
        _ => return None,
    };
    let want: u64 = if delay { 13 } else { 1 };
    let nd = r.at(opt + dd - 4, 4);
    let n_dirs = if nd.is_empty() { 0 } else { u32_at(&nd, 0)? as u64 };
    if n_dirs <= want {
        return None;
    }
    let imp = r.at(opt + dd + want * 8, 4);
    let import_rva = u32_at(&imp, 0)? as u64;
    if import_rva == 0 {
        return None;
    }
    let sec_raw = r.at(opt + opt_size, n_sections * 40);
    let mut sections: Vec<(u64, u64, u64)> = Vec::new();
    for i in 0..(n_sections as usize).min(sec_raw.len() / 40) {
        let b = i * 40 + 8;
        let vsize = u32_at(&sec_raw, b)? as u64;
        let vaddr = u32_at(&sec_raw, b + 4)? as u64;
        let rawsize = u32_at(&sec_raw, b + 8)? as u64;
        let rawptr = u32_at(&sec_raw, b + 12)? as u64;
        sections.push((vaddr, vsize.max(rawsize), rawptr));
    }
    let to_off = |rva: u64| -> Option<u64> {
        sections
            .iter()
            .find(|(va, len, _)| *va <= rva && rva < va + len)
            .map(|(va, _, raw)| raw + (rva - va))
    };
    let desc = to_off(import_rva)?;
    let (step, name_at) = if delay { (32usize, 4usize) } else { (20, 12) };
    let table = r.at(desc, step as u64 * 1024);
    let mut names = Vec::new();
    for i in 0..table.len() / step {
        let (name_rva, first_thunk);
        if delay {
            let attrs = u32_at(&table, i * step)?;
            name_rva = u32_at(&table, i * step + 4)?;
            first_thunk = name_rva;
            if name_rva != 0 && attrs & 1 == 0 {
                continue;
            }
        } else {
            name_rva = u32_at(&table, i * step + name_at)?;
            first_thunk = u32_at(&table, i * step + name_at + 4)?;
        }
        if name_rva == 0 && first_thunk == 0 {
            break;
        }
        let Some(n_off) = to_off(name_rva as u64) else { continue };
        let blob = r.at(n_off, 256);
        if let Some(end) = memchr::memchr(0, &blob) {
            if end > 0 {
                let s: String = blob[..end].iter().filter(|c| c.is_ascii()).map(|&c| c as char).collect();
                names.push(s.to_ascii_lowercase());
            }
        }
    }
    Some(names)
}

/// API label -> the proxy DLL ReShade is installed as.
pub fn api_proxy(api: &str) -> Option<&'static str> {
    match api {
        "DX10" | "DX11" | "DX12" => Some("dxgi.dll"),
        "OpenGL" => Some("opengl32.dll"),
        _ => None,
    }
}

fn fits(p: &Path, bits: Option<u32>) -> bool {
    if bits != Some(32) {
        return true;
    }
    exe_bitness(p) == Ok(32)
}

/// Names of the regular files in a folder, lower-cased, with their paths.
fn files_in(folder: &Path) -> std::io::Result<HashMap<String, PathBuf>> {
    let mut out = HashMap::new();
    for e in fs::read_dir(folder)? {
        let e = e?;
        let p = e.path();
        if p.is_file() {
            out.insert(py::lname(&p), p);
        }
    }
    Ok(out)
}

/// The file names a manifest's "files" value lists: a list's strings.
///
/// FIXED (pe-files): anything that is not a list is no file list. core/
/// iterated it as Python does - a string's characters, a dict's keys - and
/// a number raised TypeError out of detect_api (the record is a file a
/// hand edit or another program can leave in any shape, #69's class).
fn manifest_names(files: Option<&serde_json::Value>) -> R<HashSet<String>> {
    use serde_json::Value as V;
    let base = |s: &str| -> String {
        let s = s.replace('\\', "/");
        py::lower(s.rsplit('/').next().unwrap_or(""))
    };
    let mut out = HashSet::new();
    if let Some(V::Array(a)) = files {
        for f in a {
            if let V::String(s) = f {
                out.insert(base(s));
            }
        }
    }
    Ok(out)
}

fn read_manifest(folder: &Path) -> Option<serde_json::Value> {
    let raw = fs::read(folder.join("dlss5-autopilot.json")).ok()?;
    let text = String::from_utf8(raw).ok()?;
    serde_json::from_str(&text).ok()
}

/// Names the tool's own manifest in this folder says it wrote.
fn ours_in(folder: &Path) -> R<HashSet<String>> {
    match read_manifest(folder) {
        Some(serde_json::Value::Object(m)) => manifest_names(m.get("files")),
        _ => Ok(HashSet::new()),
    }
}

fn has_d3d12_agility_sdk(folder: &Path, bits: Option<u32>) -> R<bool> {
    let core = folder.join("D3D12").join("D3D12Core.dll");
    if core.is_file() && fits(&core, bits) {
        return Ok(true);
    }
    let Ok(files) = files_in(folder) else { return Ok(false) };
    let ours: HashSet<String> = ours_in(folder)?
        .into_iter()
        .filter(|n| !files.contains_key(&format!("{n}.dlss5-autopilot-backup")))
        .collect();
    Ok(["nvngx_dlssg.dll", "nvngx_dlssd.dll"]
        .iter()
        .any(|n| files.get(*n).is_some_and(|p| !ours.contains(*n) && fits(p, bits))))
}

const OUR_ADDONS: &[&str] = &[
    "dlss5-feed.addon64", "dlss5-feed.addon32", "dlss5-bridge.addon64",
    "renodx-dlss5.addon64", "renodx-dlss.addon64", "nvngx.dll.addon64",
    "standalone-dlssnr.addon64", "rtx40mfg-ui.addon64", "dlss5-feed-helper.addon64",
    "dlss5-dx11-bridge.addon64", "dlssnr_amd.addon64", "dlssnr_amd.addon32",
    // the in-game probe every ReShade route installs (3.0)
    "dlss5-probe.addon64", "dlss5-probe.addon32",
];
const NGX_ADDON_WORDS: &[&str] = &["dlss", "ngx", "swapper"];
const FOREIGN_NGX_FILES: &[&str] = &[
    "optiscaler.ini", "nvngx.ini", "fakenvapi.ini", "dlss-enabler.dll",
    "dlss-enabler-upscaler.dll", "nvngx-wrapper.dll", "dlssg_to_fsr3_amd_is_better.dll",
    "dlssg_to_fsr3.ini", "nvngx.dll_dlssnr.dll", "dlssg_sm86.ini", "nvngx_dlssnr.ini",
    "gitc-uplift-helper64.exe", "uplift-helper64.exe",
];

/// The first file (lower-case) of another DLSS tool among `names`, or "".
pub fn foreign_ngx<'a, I: IntoIterator<Item = &'a String>>(names: I) -> String {
    let mut v: Vec<&String> = names.into_iter().collect();
    v.sort();
    for n in v {
        if FOREIGN_NGX_FILES.contains(&n.as_str()) {
            return n.clone();
        }
        if (n.ends_with(".addon64") || n.ends_with(".addon32"))
            && !OUR_ADDONS.contains(&n.as_str())
            && NGX_ADDON_WORDS.iter().any(|w| n.contains(w))
        {
            return n.clone();
        }
    }
    String::new()
}

// ClarkCheekyKent/CheekyFoveatedDLSS (GPL-3.0, vetted CLEAN 2026-12-13,
// _research/FOVEATED-VETTING.md): foveated DLSS SR, and optionally its own
// DLSS-NR, hooked into the game's DLSS calls. Its default loader is a
// dxgi.dll with no version resource and no "ReShade" string, so nothing else
// here recognises it; the two strings below sit in both of its loaders
// (dxgi.dll and the alternative version.dll). Its dxgi.dll forwards through a
// dxgi2.dll beside it - the documented way to run another dxgi mod with it -
// so a ReShade dxgi2.dll there is a deliberate chain, not leftovers.
// Never taken as the game, never deleted or overwritten: named, and the
// install stops before its first write (refuse before the first write).
pub const CHEEKY: &str = "CheekyFoveatedDLSS";
pub const CHEEKY_HOST: &str = "CheekyFoveatedDLSS\\CheekyFoveatedDLSSHost.dll";
pub const CHEEKY_INI: &str = "CheekyFoveatedDLSS\\CheekyFoveatedDLSS.ini";
pub const CHEEKY_MARKS: [&[u8]; 2] = [b"CheekyHost_Start", b"CheekyBootstrap_Status"];
pub const CHEEKY_LOADERS: [&str; 2] = ["dxgi.dll", "version.dll"];
pub const CHEEKY_CHAIN: &str = "dxgi2.dll";
/// Its loaders are about 500 KB; anything far larger is not one.
pub const CHEEKY_LOADER_MAX: u64 = 8 * 1024 * 1024;
/// The rest of its marks, in order of certainty: the loader's log, the
/// Vulkan layer beside the exe, the pre-0.7.0 ReShade add-on, and the
/// OptiScaler ASI package (OptiScaler's default plugins folder, inside our
/// OptiScaler folder or beside a user's).
pub const CHEEKY_OTHER: [&str; 5] = [
    "CheekyFoveatedDLSS-Loader.log", "CheekyVulkanLayer.dll", "CheekyFoveatedDLSS.addon64",
    "OptiScaler\\plugins\\CheekyFoveatedDLSS.asi", "plugins\\CheekyFoveatedDLSS.asi",
];
const CHEEKY_INI_MAX: u64 = 1024 * 1024;

fn small_file(p: &Path, max: u64) -> Option<Vec<u8>> {
    let m = fs::metadata(p).ok()?;
    if !m.is_file() || m.len() > max {
        return None;
    }
    fs::read(p).ok()
}

fn has_bytes(data: &[u8], m: &[u8]) -> bool {
    data.windows(m.len()).any(|w| w == m)
}

/// Is this dxgi.dll / version.dll CheekyFoveatedDLSS's loader?
fn cheeky_loader(p: &Path) -> bool {
    match small_file(p, CHEEKY_LOADER_MAX) {
        Some(data) => CHEEKY_MARKS.iter().any(|m| has_bytes(&data, m)),
        None => false,
    }
}

/// CheekyFoveatedDLSS's files in a game folder, most certain first, or [].
pub fn cheeky_files(folder: &Path) -> Vec<String> {
    let mut out = Vec::new();
    for rel in [CHEEKY_HOST, CHEEKY_INI] {
        if folder.join(rel).is_file() {
            out.push(rel.to_string());
        }
    }
    for n in CHEEKY_LOADERS {
        if cheeky_loader(&folder.join(n)) {
            out.push(n.to_string());
        }
    }
    for rel in CHEEKY_OTHER {
        if folder.join(rel).is_file() {
            out.push(rel.to_string());
        }
    }
    out
}

/// Files an install must neither overwrite nor delete: Cheeky's loaders,
/// and the dxgi2.dll its dxgi.dll chains to.
pub fn cheeky_keep(folder: &Path) -> Vec<String> {
    let mut keep: Vec<String> = CHEEKY_LOADERS.iter().filter(|n| cheeky_loader(&folder.join(n))).map(|n| n.to_string()).collect();
    if keep.iter().any(|k| k == "dxgi.dll") && folder.join(CHEEKY_CHAIN).is_file() {
        keep.push(CHEEKY_CHAIN.to_string());
    }
    keep
}

/// "on" / "off" from its own ini's NrEnabled, "" when it does not say. The
/// F8 overlay writes this file while the game runs (a foreign writer), so
/// it is read as text, line by line, and anything odd is "".
pub fn cheeky_nr(folder: &Path) -> String {
    let Some(raw) = small_file(&folder.join(CHEEKY_INI), CHEEKY_INI_MAX) else { return String::new() };
    let body = raw.strip_prefix(b"\xef\xbb\xbf".as_slice()).unwrap_or(&raw);
    let text = String::from_utf8_lossy(body);
    let want = py::lower(CHEEKY);
    let (mut sect, mut val) = (String::new(), String::new());
    for line in py::splitlines(&text) {
        let t = py::strip(line);
        if t.starts_with('[') && t.ends_with(']') && t.len() >= 2 {
            sect = py::lower(py::strip(&t[1..t.len() - 1]));
            continue;
        }
        if sect != want || !t.contains('=') {
            continue;
        }
        let (k, v) = t.split_once('=').unwrap_or((t, ""));
        if py::lower(py::strip(k)) == "nrenabled" {
            let v = py::lower(py::strip(v));
            val = if ["1", "true", "yes", "on"].contains(&v.as_str()) { "on" } else { "off" }.into();
        }
    }
    val
}

/// One sentence for the folder-conflict list, or "" when it is not here.
pub fn cheeky_warning(folder: &Path) -> String {
    let files = cheeky_files(folder);
    if files.is_empty() {
        return String::new();
    }
    let nr = cheeky_nr(folder);
    let keep = cheeky_keep(folder);
    let mut s = format!(
        "CheekyFoveatedDLSS shares this folder ({}): it hooks the game's own DLSS calls",
        files.iter().take(3).cloned().collect::<Vec<_>>().join(", ")
    );
    if nr == "on" {
        s += &format!(
            ", and its own NR is on (NrEnabled=1) - with a DLSS 5 route as well the frame gets two NR passes; switch one off (F8 in the game, or NrEnabled=0 in {CHEEKY_INI})"
        );
    } else if nr.is_empty() {
        s += "; if its NR is switched on, a DLSS 5 route as well gives two NR passes";
    }
    if !keep.is_empty() {
        s += &format!(". Its {} stay as they are", keep.join(" and "));
    }
    s + "."
}

/// Why an install that writes or removes any of `names` (file names in the
/// folder) must stop before its first write, or "".
pub fn cheeky_refusal(folder: &Path, names: &[String]) -> String {
    let keep: Vec<String> = cheeky_keep(folder).iter().map(|k| py::lower(k)).collect();
    let Some(hit) = names.iter().find(|n| keep.contains(&py::lower(n))) else { return String::new() };
    format!(
        "{hit} in this folder belongs to CheekyFoveatedDLSS{} - nothing was changed. Pick another proxy name for this route, or remove CheekyFoveatedDLSS first.",
        if py::lower(hit) == CHEEKY_CHAIN { " (chained behind its dxgi.dll)" } else { " (its loader)" }
    )
}

/// The name of a DLSS runtime the GAME shipped, or "".
fn ships_dlss(folder: &Path, bits: Option<u32>) -> R<String> {
    let Ok(files) = files_in(folder) else { return Ok(String::new()) };
    let mut ours = HashSet::new();
    if files.contains_key("dlss5-autopilot.json") {
        if let Some(serde_json::Value::Object(m)) = read_manifest(folder) {
            ours = manifest_names(m.get("files"))?;
        }
    }
    let ours: HashSet<String> = ours
        .into_iter()
        .filter(|n| !files.contains_key(&format!("{n}.dlss5-autopilot-backup")))
        .collect();
    let rest: Vec<&String> = files.keys().filter(|n| !ours.contains(*n)).collect();
    if foreign_ngx(rest).is_empty() {
        for n in ["nvngx_dlss.dll", "nvngx_dlssg.dll", "nvngx_dlssd.dll"] {
            if files.contains_key(n) && !ours.contains(n) && fits(&folder.join(n), bits) {
                return Ok(n.to_string());
            }
        }
    }
    let core = folder.join("D3D12").join("D3D12Core.dll");
    if core.is_file() && fits(&core, bits) {
        return Ok("a D3D12 Agility SDK".into());
    }
    Ok(String::new())
}

/// The order every renderer ranking below follows.
const RUNTIME_API: &[(&str, &str)] = &[
    ("d3d12.dll", "DX12"), ("d3d11.dll", "DX11"), ("d3d10.dll", "DX10"),
    ("dxgi.dll", "DX12"), ("vulkan-1.dll", "Vulkan"), ("opengl32.dll", "OpenGL"),
    ("d3d9.dll", "DX9"), ("d3d8.dll", "DX8"),
];

fn runtime_api(name: &str) -> Option<&'static str> {
    RUNTIME_API.iter().find(|(n, _)| *n == name).map(|(_, a)| *a)
}

const RUNTIME_SCAN_MAX: u64 = 512 * 1024 * 1024;

const NOT_THE_GAME_EXTRA: &[&str] = &[
    "reshade32.dll", "reshade64.dll", "reshade.dll", "d3d8.dll", "ddraw.dll",
    "dinput8.dll", "winmm.dll", "version.dll", "dbghelp.dll", "winhttp.dll",
    "wininet.dll", "d3dcompiler_47.dll",
    "nvngx_dlssnr.dll", "nvngx_dlss.dll", "nvngx_dlssd.dll", "nvngx_dlssg.dll",
    "_nvngx.dll", "nvngx-wrapper.dll", "remix_nvngx.dll",
    "optiscaler.dll", "dlss5-bridge.dll", "dlss-enabler.dll",
    "dlss-enabler-headless.dll", "rtx40mfgcore.dll",
    "sl.interposer.dll", "sl.common.dll", "sl.reflex.dll", "sl.dlss.dll",
    "sl.dlss_g.dll", "sl.dlss_d.dll", "sl.pcl.dll",
    "libxess.dll", "libxess_dx11.dll", "libxess_fg.dll", "libxell.dll",
    "amd_fidelityfx_dx12.dll", "amd_fidelityfx_vk.dll",
    "amd_fidelityfx_upscaler_dx12.dll", "amd_fidelityfx_framegeneration_dx12.dll",
    "amd_fidelityfx_loader_dx12.dll",
    "ffx_fsr2_api_x64.dll", "ffx_fsr2_api_dx12_x64.dll", "ffx_fsr2_api_vk_x64.dll",
    "ffx_fsr3upscaler_x64.dll", "ffx_backend_dx12_x64.dll", "ffx_backend_vk_x64.dll",
    // CheekyFoveatedDLSS (a foreign mod's files are never game evidence either)
    "cheekyvulkanlayer.dll", "cheekyfoveateddlsshost.dll", "cheekyfoveateddlssruntime.dll",
];
const NAMES_EVERY_API: &[&str] = &[
    "gfsdk_aftermath_lib.x64.dll", "gfsdk_aftermath_lib.dll",
    "amd_ags_x64.dll", "amd_ags_x86.dll", "eossdk-win64-shipping.dll",
    "eossdk-win32-shipping.dll",
];

/// Files our routes or other tools drop beside a game, plus middleware
/// that names every API: their records say nothing about the game.
pub fn not_the_game(name: &str) -> bool {
    runtime_api(name).is_some() || NOT_THE_GAME_EXTRA.contains(&name) || NAMES_EVERY_API.contains(&name)
}

/// Which graphics DLL names the file mentions (ANSI or UTF-16), as a
/// list in RUNTIME_API order.
fn names_in(path: &Path) -> Vec<&'static str> {
    let mut found = [false; 8];
    let needles: Vec<(Vec<u8>, Vec<u8>)> = RUNTIME_API
        .iter()
        .map(|(n, _)| {
            let a = n.as_bytes().to_vec();
            let u: Vec<u8> = n.encode_utf16().flat_map(|c| c.to_le_bytes()).collect();
            (a, u)
        })
        .collect();
    let mut scan = || -> std::io::Result<()> {
        let size = fs::metadata(path)?.len();
        if size > RUNTIME_SCAN_MAX {
            return Ok(());
        }
        let mut f = File::open(path)?;
        let mut tail: Vec<u8> = Vec::new();
        let mut chunk = vec![0u8; 4 * 1024 * 1024];
        loop {
            let mut got = 0;
            while got < chunk.len() {
                let n = f.read(&mut chunk[got..])?;
                if n == 0 {
                    break;
                }
                got += n;
            }
            if got == 0 {
                break;
            }
            let mut low = Vec::with_capacity(tail.len() + got);
            low.extend_from_slice(&tail);
            low.extend_from_slice(&chunk[..got]);
            low.make_ascii_lowercase();
            for (i, (a, u)) in needles.iter().enumerate() {
                if !found[i] && (memchr::memmem::find(&low, a).is_some() || memchr::memmem::find(&low, u).is_some()) {
                    found[i] = true;
                }
            }
            tail = chunk[got.saturating_sub(64)..got].to_vec();
            if got < chunk.len() {
                break;
            }
        }
        Ok(())
    };
    let _ = scan();
    RUNTIME_API.iter().enumerate().filter(|(i, _)| found[*i]).map(|(_, (n, _))| *n).collect()
}

pub const UNREAL_BIN: &[&str] = &["win64", "wingdk", "winarm64"];

/// Why no Direct3D 12 device can be made in this game's process, or "".
pub fn agility_unmet(exe: &Path) -> String {
    if fs::metadata(exe).is_err() {
        return String::new();
    }
    let (Some(ver), sdk) = agility_export(exe) else { return String::new() };
    if ver == 0 {
        return String::new();
    }
    let sdk_s = sdk.clone().unwrap_or_default();
    let rel = py::strip(&sdk_s).trim_matches(|c| c == '\\' || c == '/');
    let rel = if rel.is_empty() { "." } else { rel };
    let parent = exe.parent().unwrap_or(Path::new(""));
    if parent.join(rel).join("D3D12Core.dll").is_file() {
        return String::new();
    }
    let sysroot = std::env::var_os("SystemRoot").map(PathBuf::from).unwrap_or_else(|| PathBuf::from(r"C:\Windows"));
    let (have, _) = agility_export(&sysroot.join("System32").join("D3D12Core.dll"));
    match have {
        Some(h) if h < ver => format!(
            "{} asks Windows for the Direct3D 12 Agility SDK version {ver} at '{}', which it does not ship, and this Windows has version {h}.",
            py::name(exe),
            sdk.as_deref().unwrap_or("None")
        ),
        _ => String::new(),
    }
}

fn unreal_dx12_plugin(exe: &Path, bits: Option<u32>) -> String {
    if !is_unreal(exe) {
        return String::new();
    }
    let parents = py::parents(exe);
    let base = parents[3].join("Engine").join("Plugins").join("Runtime").join("Nvidia");
    for plugin in ["Streamline", "DLSS", "StreamlineCore", "StreamlineDLSSG"] {
        let d = base.join(plugin).join("Binaries").join("ThirdParty").join("Win64");
        for n in ["nvngx_dlssg.dll", "nvngx_dlssd.dll"] {
            let f = d.join(n);
            if f.is_file() && fits(&f, bits) {
                return n.to_string();
            }
        }
    }
    String::new()
}

/// The Unreal layout around this executable, by shape rather than name.
pub fn is_unreal(exe: &Path) -> bool {
    let parents = py::parents(exe);
    if parents.len() < 4 {
        return false;
    }
    if !UNREAL_BIN.contains(&py::lname(&parents[0]).as_str()) {
        return false;
    }
    if py::lname(&parents[1]) != "binaries" {
        return false;
    }
    parents[3].join("Engine").is_dir()
}

const CLASSIC_DEVICES: &[(&str, &str)] = &[
    ("d3d9drv", "DX9"), ("d3d10drv", "DX10"), ("d3d11drv", "DX11"),
    ("opengldrv", "OpenGL"), ("xopengldrv", "OpenGL"), ("vulkandrv", "Vulkan"),
];
const CLASSIC_INI_MAX: u64 = 4 * 1024 * 1024;

/// Decode an ini the game rewrites and players edit: UTF-16 by BOM or
/// NULs, UTF-8 with a BOM, latin-1 otherwise.
fn decode_ini(raw: &[u8]) -> String {
    let utf16 = raw.len() >= 2 && (raw[..2] == [0xff, 0xfe] || raw[..2] == [0xfe, 0xff]);
    if utf16 || raw[..raw.len().min(256)].contains(&0) {
        let (big, body) = if raw.len() >= 2 && raw[..2] == [0xfe, 0xff] {
            (true, &raw[2..])
        } else if raw.len() >= 2 && raw[..2] == [0xff, 0xfe] {
            (false, &raw[2..])
        } else {
            (false, raw)
        };
        let units: Vec<u16> = body
            .as_chunks::<2>()
            .0
            .iter()
            .map(|c| if big { u16::from_be_bytes(*c) } else { u16::from_le_bytes(*c) })
            .collect();
        return char::decode_utf16(units).filter_map(Result::ok).collect();
    }
    if raw.len() >= 3 && raw[..3] == [0xef, 0xbb, 0xbf] {
        return raw[3..].utf8_chunks().map(|c| c.valid()).collect();
    }
    raw.iter().map(|&b| b as char).collect()
}

/// (render device module stem, "Key in ini") from the game's ini, or ("", "").
fn classic_ini_device(folder: &Path, stem: &str) -> (String, String) {
    for name in [format!("{stem}.ini"), "Default.ini".to_string()] {
        let p = folder.join(&name);
        let ok = fs::metadata(&p).map(|m| m.is_file() && m.len() <= CLASSIC_INI_MAX).unwrap_or(false);
        if !ok {
            continue;
        }
        let Ok(raw) = fs::read(&p) else { continue };
        let text = decode_ini(&raw);
        let mut section = String::new();
        let mut keys: HashMap<String, String> = HashMap::new();
        for line in py::splitlines(&text) {
            let s = py::strip(line);
            if s.starts_with('[') && s.contains(']') {
                section = py::lower(py::strip(&s[1..s.find(']').unwrap()]));
                continue;
            }
            if section != "engine.engine" || !s.contains('=') || s.starts_with(';') {
                continue;
            }
            let (k, v) = s.split_once('=').unwrap();
            let v = v.split(';').next().unwrap_or("");
            let v = py::strip(py::strip(v).trim_matches('"'));
            keys.entry(py::lower(py::strip(k))).or_insert_with(|| v.to_string());
        }
        for key in ["GameRenderDevice", "RenderDevice"] {
            let v = keys.get(&key.to_lowercase()).cloned().unwrap_or_default();
            let dev = py::strip(v.split('.').next().unwrap_or("")).to_string();
            if !dev.is_empty() {
                return (dev, format!("{key} in {name}"));
            }
        }
    }
    (String::new(), String::new())
}

fn classic_device_api(dev: &str, names: &HashMap<String, PathBuf>) -> (String, String) {
    if let Some(dll) = names.get(&format!("{}.dll", py::lower(dev))) {
        if dll.is_file() {
            let imps: HashSet<String> = pe_imports(dll, false)
                .into_iter()
                .map(|i| i.rsplit('/').next().unwrap_or("").to_string())
                .collect();
            for (n, api) in RUNTIME_API {
                if imps.contains(*n) {
                    return (api.to_string(), format!("{} imports {n}", py::name(dll)));
                }
            }
            if imps.contains("ddraw.dll") {
                return ("DX7".into(), format!("{} imports ddraw.dll", py::name(dll)));
            }
        }
    }
    let low = py::lower(dev);
    match CLASSIC_DEVICES.iter().find(|(d, _)| *d == low) {
        Some((_, api)) => (api.to_string(), format!("{dev} is the {api} renderer")),
        None => (String::new(), String::new()),
    }
}

fn unreal_classic(exe: &Path, names: &HashMap<String, PathBuf>) -> Option<(String, String)> {
    let folder = exe.parent()?;
    if py::lname(folder) != "system" || !names.contains_key("core.dll") || !names.contains_key("engine.dll") {
        return None;
    }
    let (dev, ini) = classic_ini_device(folder, &py::stem(exe));
    let mut tried: Vec<(String, String)> = Vec::new();
    if !dev.is_empty() {
        tried.push((dev.clone(), format!("{dev} as the {ini}")));
    }
    for d in ["D3D9Drv", "D3DDrv"] {
        if names.contains_key(&format!("{}.dll", d.to_lowercase())) {
            tried.push((d.to_string(), format!("{d}.dll beside the exe, no ini naming a renderer")));
        }
    }
    for (dev, where_) in tried {
        let (api, how) = classic_device_api(&dev, names);
        if api == "DX7" {
            return Some((
                "Unknown".into(),
                format!(
                    "an Unreal Engine 1 game on its Direct3D 7 renderer ({where_}; {how}) - nothing here reaches Direct3D 7. Switch the game to its OpenGL or Direct3D 9 renderer, if it has one, and scan again"
                ),
            ));
        }
        if !api.is_empty() {
            return Some((api, format!("an Unreal Engine 1/2 game ({where_}; {how})")));
        }
    }
    None
}

fn dll_names(folder: &Path) -> Option<HashMap<String, PathBuf>> {
    let mut out = HashMap::new();
    for e in fs::read_dir(folder).ok()? {
        let Ok(e) = e else { return None };
        let p = e.path();
        if py::lsuffix(&p) == ".dll" {
            out.insert(py::lname(&p), p);
        }
    }
    Some(out)
}

const UNITY: (&str, &str) = (
    "DX11",
    "Unity player beside the exe - Direct3D 11 on Windows unless the game is started with -force-d3d12, -force-vulkan or -force-glcore",
);

/// (api, reason) when an engine module beside the exe settles it.
pub fn engine_default(exe: &Path, names: Option<&HashMap<String, PathBuf>>) -> Option<(String, String)> {
    let own;
    let names = match names {
        Some(n) => n,
        None => {
            own = dll_names(exe.parent()?)?;
            &own
        }
    };
    if names.get("unityplayer.dll").is_some_and(|p| p.is_file()) {
        return Some((UNITY.0.into(), UNITY.1.into()));
    }
    if let Some(c) = unreal_classic(exe, names) {
        return Some(c);
    }
    if let Some(u) = unreal3_win32(exe) {
        return Some(u);
    }
    if is_unreal(exe) {
        return Some((
            "DX12".into(),
            "an Unreal Engine game (Binaries/Win64 beside the engine's own folder) - Direct3D 12 or 11, and ReShade goes in as dxgi.dll either way. The opengl32 name such an executable carries is Unreal's OpenGL RHI, which its Windows builds do not use".into(),
        ));
    }
    None
}

fn alnum(s: &str) -> String {
    py::lower(s).chars().filter(|c| c.is_ascii_lowercase() || c.is_ascii_digit()).collect()
}

fn sorted_dir(p: &Path) -> std::io::Result<Vec<PathBuf>> {
    let mut v = Vec::new();
    for e in fs::read_dir(p)? {
        v.push(e?.path());
    }
    py::sort_paths(&mut v);
    Ok(v)
}

/// Files in `dir` whose name ends in "engine.ini", case-insensitively.
fn engine_inis(dir: &Path) -> Vec<PathBuf> {
    let Ok(rd) = fs::read_dir(dir) else { return Vec::new() };
    rd.flatten()
        .map(|e| e.path())
        .filter(|p| py::lname(p).ends_with("engine.ini"))
        .collect()
}

/// A child of `dir` whose name matches `want` case-insensitively.
fn child_ci(dir: &Path, want: &str) -> Option<PathBuf> {
    let direct = dir.join(want);
    if direct.exists() {
        return Some(direct);
    }
    let low = py::lower(want);
    fs::read_dir(dir).ok()?.flatten().map(|e| e.path()).find(|p| py::lname(p) == low)
}

fn allow_d3d11() -> &'static Regex {
    static RE: OnceLock<Regex> = OnceLock::new();
    RE.get_or_init(|| Regex::new(r"(?im)^\s*AllowD3D11\s*=\s*(true|false)\b").unwrap())
}

/// A 32-bit Unreal Engine 3 game: Direct3D 9 unless its config says 11.
fn unreal3_win32(exe: &Path) -> Option<(String, String)> {
    let parts: Vec<String> = py::parts(exe).iter().map(|p| py::lower(p)).collect();
    let n = parts.len();
    if n < 4 || parts[n - 2] != "win32" || parts[n - 3] != "binaries" {
        return None;
    }
    let root = exe.parent()?.parent()?.parent()?;
    let dirs: Vec<PathBuf> = sorted_dir(root).ok()?.into_iter().take(60).filter(|d| d.is_dir()).collect();
    let mut cooked = Vec::new();
    for d in dirs {
        let kids = sorted_dir(&d).ok()?;
        if kids.iter().take(60).any(|c| c.is_dir() && py::lname(c).starts_with("cookedpc")) {
            cooked.push(d);
        }
    }
    if cooked.is_empty() {
        return None;
    }
    if exe_bitness(exe).ok()? != 32 {
        return None;
    }
    let home = std::env::var_os("USERPROFILE").map(PathBuf::from).unwrap_or_default();
    let docs = [home.join("Documents"), home.join("OneDrive").join("Documents")];
    let key = alnum(&py::name(root));
    let named_like_us = |ini: &Path| -> bool {
        let owner = ini.parent().and_then(Path::parent).and_then(Path::parent).map(|p| alnum(&py::name(p))).unwrap_or_default();
        !key.is_empty() && !owner.is_empty() && (key.contains(&owner) || owner.contains(&key))
    };
    for d in &cooked {
        let dname = py::name(d);
        let mut player: Vec<PathBuf> = Vec::new();
        for doc in &docs {
            let mut hits = Vec::new();
            if let Ok(rd) = fs::read_dir(doc.join("My Games")) {
                for studio in rd.flatten() {
                    let s = studio.path();
                    let Some(g) = child_ci(&s, &dname) else { continue };
                    let Some(cfg) = child_ci(&g, "Config") else { continue };
                    for ini in engine_inis(&cfg) {
                        if named_like_us(&ini) {
                            hits.push(ini);
                        }
                    }
                }
            }
            player.extend(hits.into_iter().take(10));
        }
        let shipped: Vec<PathBuf> = child_ci(d, "Config").map(|c| engine_inis(&c)).unwrap_or_default().into_iter().take(10).collect();
        for ini in player.iter().chain(shipped.iter()) {
            let Ok(raw) = fs::read(ini) else { continue };
            let text = String::from_utf8_lossy(&raw).replace("\r\n", "\n").replace('\r', "\n");
            let text: String = text.chars().take(400_000).collect();
            if let Some(c) = allow_d3d11().captures(&text) {
                if c[1].eq_ignore_ascii_case("true") {
                    return Some(("DX11".into(), format!("an Unreal Engine 3 game whose {} sets AllowD3D11=True", py::name(ini))));
                }
                break;
            }
        }
    }
    Some((
        "DX9".into(),
        "a 32-bit Unreal Engine 3 game (Binaries\\Win32 beside a CookedPC folder) - it draws with Direct3D 9 unless its own settings switch it to 11; the d3d11.dll its exe names is that option".into(),
    ))
}

const RUNTIME_SIBLING_STRINGS: usize = 6;
const RUNTIME_SIBLING_MIN: u64 = 512 * 1024;
const RUNTIME_SIBLING_MAX: u64 = 64 * 1024 * 1024;

/// (dll name, where it was seen) for a renderer loaded at run time. An
/// engine rule answers (api, reason) in the same two slots.
fn runtime_graphics(exe: &Path) -> R<(String, String)> {
    let names = exe.parent().and_then(dll_names).unwrap_or_default();
    if let Some(e) = engine_default(exe, Some(&names)) {
        return Ok(e);
    }
    let found = names_in(exe);
    let own = found.first().copied().unwrap_or("");
    if !own.is_empty() && own != "opengl32.dll" && own != "vulkan-1.dll" {
        return Ok((own.into(), "named in the exe".into()));
    }
    let mut seen: HashMap<&'static str, String> = HashMap::new();
    if !own.is_empty() {
        seen.insert(own, "named in the exe".into());
    }
    let ours = exe.parent().map(ours_in).transpose()?.unwrap_or_default();
    let mut sibs: Vec<&PathBuf> = names
        .iter()
        .filter(|(n, p)| !not_the_game(n) && !ours.contains(*n) && p.is_file())
        .map(|(_, p)| p)
        .collect();
    sibs.sort_by_cached_key(|p| py::lname(p));
    sibs.truncate(60);
    for dll in &sibs {
        for imp in pe_imports(dll, false) {
            let base = imp.rsplit('/').next().unwrap_or("");
            if let Some((n, _)) = RUNTIME_API.iter().find(|(n, _)| *n == base) {
                seen.entry(n).or_insert_with(|| format!("{} beside the exe imports it", py::name(dll)));
            }
        }
    }
    let size = |p: &PathBuf| fs::metadata(p).map(|m| m.len()).unwrap_or(0);
    let mut big: Vec<(&PathBuf, u64)> = sibs
        .iter()
        .map(|p| (*p, size(p)))
        .filter(|(_, s)| (RUNTIME_SIBLING_MIN..=RUNTIME_SIBLING_MAX).contains(s))
        .collect();
    big.sort_by_key(|x| std::cmp::Reverse(x.1));
    for (dll, _) in big.into_iter().take(RUNTIME_SIBLING_STRINGS) {
        for n in names_in(dll) {
            seen.entry(n).or_insert_with(|| format!("named in {} beside the exe", py::name(dll)));
        }
    }
    for (n, _) in RUNTIME_API {
        if let Some(w) = seen.get(n) {
            return Ok((n.to_string(), w.clone()));
        }
    }
    Ok((String::new(), String::new()))
}

/// (api label, reason) for the renderer an executable draws with.
pub fn detect_api(path: &Path) -> R<(String, String)> {
    let (api, why) = detect_api_inner(path)?;
    if api == "DX8" && bits_of(path) == Some(64) {
        return Ok(("Unknown".into(), format!("{why} - but DirectX 8 is 32-bit only, and this exe is 64-bit")));
    }
    Ok((api, why))
}

fn s2(a: &str, b: impl Into<String>) -> R<(String, String)> {
    Ok((a.to_string(), b.into()))
}

fn detect_api_inner(path: &Path) -> R<(String, String)> {
    let imports = pe_imports(path, false);
    let has = |d: &str| imports.iter().any(|i| i.contains(d));
    let bits = bits_of(path);
    let parent = path.parent().unwrap_or(Path::new(""));

    if has("d3d12.dll") {
        return s2("DX12", "imports d3d12.dll statically");
    }
    if has("d3d11.dll") {
        if has_d3d12_agility_sdk(parent, bits)? {
            return s2("DX12", "imports d3d11.dll, but ships a D3D12 Agility SDK or DLSS Frame Generation/Ray Reconstruction - the real renderer is D3D12");
        }
        let plug = unreal_dx12_plugin(path, bits);
        if !plug.is_empty() {
            return s2("DX12", format!("imports d3d11.dll, but its Unreal plugins ship {plug} (DLSS Frame Generation/Ray Reconstruction run on D3D12 only) - the real renderer is D3D12"));
        }
        return s2("DX11", "imports d3d11.dll statically");
    }
    if has("d3d10.dll") || has("d3d10_1.dll") || has("d3d10core.dll") {
        return s2("DX10", "imports d3d10.dll statically");
    }
    if has("dxgi.dll") {
        return s2("DX12", "imports dxgi.dll (DX11/DX12; proxy is dxgi.dll either way)");
    }
    if has("vulkan-1.dll") {
        return s2("Vulkan", "imports vulkan-1.dll, no DXGI");
    }
    if has("opengl32.dll") {
        if let Some(e) = engine_default(path, None) {
            return Ok(e);
        }
        return s2("OpenGL", "imports opengl32.dll, no DXGI");
    }
    if has("d3d9.dll") {
        let modern = ships_dlss(parent, bits)?;
        if !modern.is_empty() {
            return s2("DX12", format!("imports d3d9.dll, but ships {modern} - the renderer is D3D12 or Vulkan, not DirectX 9. If the game is set to Vulkan, pick that in the settings before installing"));
        }
        if has_d3d12_agility_sdk(parent, bits)? {
            return s2("DX12", "imports d3d9.dll, but ships a D3D12 Agility SDK - the renderer is D3D12, not DirectX 9");
        }
        let delayed: HashSet<String> = pe_imports(path, true).into_iter().collect();
        for (dll, api, label) in [("d3d12.dll", "DX12", "Direct3D 12"), ("d3d11.dll", "DX11", "Direct3D 11")] {
            if delayed.contains(dll) {
                return s2(api, format!("imports d3d9.dll, but delay-loads {dll} - the renderer is {label} and the d3d9 import is a leftover"));
            }
        }
        if bits == Some(64) {
            let (name, where_) = runtime_graphics(path)?;
            let label = |a: &str| match a {
                "DX12" => Some("Direct3D 12"),
                "DX11" => Some("Direct3D 11"),
                _ => None,
            };
            let strong = where_ != "named in the exe";
            if strong && (name == "d3d12.dll" || name == "d3d11.dll") {
                let api = runtime_api(&name).unwrap();
                return s2(api, format!("imports d3d9.dll, but {name} is the one it loads at run time ({where_}) - the renderer is {}, not DirectX 9", label(api).unwrap()));
            }
            if strong {
                if let Some(l) = label(&name) {
                    return s2(&name, format!("imports d3d9.dll, but {where_} - the renderer is {l}, not DirectX 9"));
                }
            }
        }
        return s2("DX9", "imports d3d9.dll, no DXGI");
    }
    if has("d3d8.dll") {
        return s2("DX8", "imports d3d8.dll, no DXGI");
    }
    if has_d3d12_agility_sdk(parent, bits)? {
        return s2("DX12", "no graphics DLL imported statically, but ships a D3D12 Agility SDK or DLSS Frame Generation/Ray Reconstruction - the real renderer is D3D12");
    }
    let (name, where_) = runtime_graphics(path)?;
    if !name.is_empty() {
        let Some(mut api) = runtime_api(&name).map(str::to_string) else {
            return Ok((name, where_));
        };
        if api == "DX9" && !ships_dlss(parent, bits)?.is_empty() {
            api = "DX12".into();
        }
        return Ok((api, format!("loads {name} at run time ({where_}); no static graphics import")));
    }
    s2("Unknown", "graphics DLL loaded at runtime; assuming DX11/DX12 via dxgi.dll")
}

pub fn looks_like_game(exe: &Path) -> bool {
    let low = py::lname(exe);
    !SKIP_PARTS.iter().any(|p| low.contains(p))
}

const PRUNE_DIRS: &[&str] = &[
    "_commonredist", "commonredist", "redist", "redistributable", "redistributables",
    "directx", "dotnet", "vcredist", "vc_redist", "easyanticheat", "easyanticheat_eos",
    "battleye", "punkbuster", "installers", "installer", "prerequisites", "prereq",
    "support", "docs", "manual", "soundtrack", "artbook", "extras", "dxsetup",
    "crashreportclient", "epicwebhelper", "thirdparty", "steamvr", "openvr",
    "__installer", "dotnetfx", "movies", "content", "data", "assets", "textures",
    "host64", "dlssnr-amd", "cheekyfoveateddlss",
];
pub const MAX_DEPTH: usize = 5;
const WALK_DIRS: usize = 6000;
const WALK_SECONDS: f64 = 6.0;

/// Walk the folder to a bounded depth collecting .exe files, in os.walk's
/// top-down order, with the same caps.
pub fn walk_exes(folder: &Path, max_depth: usize) -> Vec<PathBuf> {
    let mut found = Vec::new();
    let mut seen = 0usize;
    let deadline = Instant::now() + Duration::from_secs_f64(WALK_SECONDS);
    let mut stack: Vec<(PathBuf, usize)> = vec![(folder.to_path_buf(), 0)];
    while let Some((root, depth)) = stack.pop() {
        // os.walk drops a directory whose listing fails, also part way
        let Ok(entries) = scandir(&root) else { continue };
        let mut dirs: Vec<(String, bool)> = Vec::new();
        let mut files: Vec<String> = Vec::new();
        for e in &entries {
            // os.walk sorts by is_dir() (symlinks followed) and descends
            // into everything but a true symlink: a junction is walked
            if e.is_dir() {
                dirs.push((e.name_str(), e.is_symlink()))
            } else {
                files.push(e.name_str())
            }
        }
        if depth >= max_depth {
            dirs.clear();
        } else {
            dirs.retain(|(d, _)| !PRUNE_DIRS.contains(&py::lower(d).as_str()) && !d.starts_with('.'));
        }
        for f in &files {
            if py::lower(f).ends_with(".exe") {
                found.push(root.join(f));
            }
        }
        seen += 1;
        if found.len() > 400 {
            break;
        }
        if seen >= WALK_DIRS || (seen.is_multiple_of(64) && Instant::now() > deadline) {
            log::write(
                &format!("stopped looking for executables under {} after {seen} folders - too big to search", folder.display()),
                "warn",
            );
            break;
        }
        for (d, link) in dirs.iter().rev() {
            if !link {
                stack.push((root.join(d), depth + 1));
            }
        }
    }
    found
}

/// Higher score = more likely to be the real game executable.
fn score(exe: &Path, folder: &Path) -> f64 {
    let rel = exe.strip_prefix(folder).map(|r| r.to_string_lossy().into_owned()).unwrap_or_default();
    let rel = py::lower(&rel).replace('\\', "/");
    let stem = py::lower(&py::stem(exe));
    let mut s = 0.0f64;
    if stem.ends_with("-shipping") || stem.contains("shipping") {
        s += 1000.0;
    }
    if rel.contains("/binaries/win64/") || rel.contains("/bin/win64/") || rel.starts_with("binaries/win64/") {
        s += 400.0;
    } else if rel.contains("/binaries/win32/") || rel.contains("/bin/win32/") {
        s += 300.0;
    } else if rel.contains("/bin/") || rel.starts_with("bin/") {
        s += 200.0;
    }
    if rel.contains("/engine/binaries/") || rel.starts_with("engine/binaries/") {
        s -= 900.0;
    }
    let fname = alnum(&py::name(folder));
    let sn = alnum(&stem);
    if !fname.is_empty() && !sn.is_empty() && (fname.contains(&sn) || sn.contains(&fname)) {
        s += 350.0;
    }
    if exe.parent() == Some(folder) {
        s += 120.0;
    }
    if !looks_like_game(exe) {
        s -= 1500.0;
    }
    if let Ok(m) = fs::metadata(exe) {
        let mb = m.len() as f64 / (1024.0 * 1024.0);
        s += mb.min(300.0) * 1.2;
    }
    s -= rel.matches('/').count() as f64 * 15.0;
    if exe.parent().unwrap_or(Path::new("")).join(format!("{}_Data", py::stem(exe))).is_dir() {
        s += 300.0;
    }
    s
}

struct Res {
    trial: Regex,
    launcher: Regex,
    bits_mark: Regex,
    launcher_name: Regex,
}

fn res() -> &'static Res {
    static R: OnceLock<Res> = OnceLock::new();
    R.get_or_init(|| Res {
        trial: Regex::new(r"[\s._-]*(trial|demo)$").unwrap(),
        launcher: Regex::new(r"[\s._-]*launcher$").unwrap(),
        bits_mark: Regex::new(r"[\s._-]*(x86|x64|win32|win64|32|64)(bit)?$").unwrap(),
        launcher_name: Regex::new(
            r"(?i)launcher([\s._-]|$)|^launch([\s._-]|$)|^start_protected_game$|^(eos|epic|ea|origin|uplay|ubisoft)[\s._-]?(launch|start)",
        )
        .unwrap(),
    })
}

/// re.sub(pattern, "", s) for these end-anchored patterns: Python takes
/// the leftmost match and then an empty one at the very end, which
/// removes nothing more.
fn strip_end(re: &Regex, s: &str) -> String {
    re.replace_all(s, "").into_owned()
}

/// Is this executable a launcher rather than the thing that draws?
pub fn launcher_like(exe: &Path) -> bool {
    res().launcher_name.is_match(&py::stem(exe))
}

/// The executable that actually renders, when `exe` is a launcher.
pub fn real_exe_for(exe: &Path, candidates: Option<&[PathBuf]>) -> Option<PathBuf> {
    if !launcher_like(exe) {
        return None;
    }
    let own;
    let cands = match candidates {
        Some(c) => c,
        None => {
            own = find_game_exes(exe.parent().unwrap_or(Path::new("")));
            &own
        }
    };
    // WindowsPath equality ignores case
    let me = py::lower(&exe.to_string_lossy());
    cands
        .iter()
        .find(|p| py::lower(&p.to_string_lossy()) != me && !launcher_like(p) && looks_like_game(p))
        .cloned()
}

fn source_layout(folder: &Path) -> bool {
    let bin = folder.join("bin");
    if !["", "x64", "win64"].iter().any(|s| {
        let d = if s.is_empty() { bin.clone() } else { bin.join(s) };
        d.join("engine.dll").is_file()
    }) {
        return false;
    }
    let Ok(rd) = fs::read_dir(folder) else { return false };
    for e in rd {
        let Ok(e) = e else { return false };
        let p = e.path();
        if p.is_dir() && p.join("gameinfo.txt").is_file() {
            return true;
        }
    }
    false
}

/// Candidate game executables, most likely first.
pub fn find_game_exes(folder: &Path) -> Vec<PathBuf> {
    if !folder.is_dir() {
        return Vec::new();
    }
    let cands = walk_exes(folder, MAX_DEPTH);
    if cands.is_empty() {
        return Vec::new();
    }
    let mut sc: Vec<f64> = cands.iter().map(|p| score(p, folder)).collect();
    let r = res();
    let parent = |p: &PathBuf| p.parent().map(Path::to_path_buf).unwrap_or_default();
    let stems: HashSet<(PathBuf, String)> = cands.iter().map(|p| (parent(p), py::lower(&py::stem(p)))).collect();
    for (i, p) in cands.iter().enumerate() {
        let low = py::lower(&py::stem(p));
        for pat in [&r.trial, &r.launcher] {
            let base = strip_end(pat, &low);
            if base != low && stems.contains(&(parent(p), base)) {
                sc[i] -= 600.0;
            }
        }
    }
    if cands.iter().any(|p| !launcher_like(p)) {
        for (i, p) in cands.iter().enumerate() {
            if launcher_like(p) {
                sc[i] -= 600.0;
            }
        }
    }
    if source_layout(folder) {
        for (i, p) in cands.iter().enumerate() {
            if p.parent() == Some(folder) && looks_like_game(p) && !launcher_like(p) {
                sc[i] += 500.0;
            }
        }
    }
    let mut groups: Vec<((PathBuf, String), Vec<usize>)> = Vec::new();
    for (i, p) in cands.iter().enumerate() {
        let k = (parent(p), strip_end(&r.bits_mark, &py::lower(&py::stem(p))));
        match groups.iter_mut().find(|(g, _)| *g == k) {
            Some((_, v)) => v.push(i),
            None => groups.push((k, vec![i])),
        }
    }
    for (_, grp) in &groups {
        if grp.len() < 2 {
            continue;
        }
        let bits: Vec<(usize, u32)> = grp.iter().filter_map(|&i| bits_of(&cands[i]).map(|b| (i, b))).collect();
        if bits.iter().any(|(_, b)| *b == 32) && bits.iter().any(|(_, b)| *b == 64) {
            for (i, b) in bits {
                if b == 32 {
                    sc[i] -= 400.0;
                }
            }
        }
    }
    let mut order: Vec<usize> = (0..cands.len()).collect();
    order.sort_by(|&a, &b| sc[b].partial_cmp(&sc[a]).unwrap_or(std::cmp::Ordering::Equal));
    let good: Vec<PathBuf> = order.iter().filter(|&&i| sc[i] > -500.0).map(|&i| cands[i].clone()).collect();
    if good.is_empty() {
        order.into_iter().map(|i| cands[i].clone()).collect()
    } else {
        good
    }
}

/// The user may pass an .exe or a folder. Returns (chosen, all candidates).
pub fn resolve_target(target: &Path) -> R<(PathBuf, Vec<PathBuf>)> {
    if target.is_file() && py::lsuffix(target) == ".exe" {
        return Ok((target.to_path_buf(), vec![target.to_path_buf()]));
    }
    if target.is_dir() {
        let c = find_game_exes(target);
        if c.is_empty() {
            return Err(PeError::Pe(format!("No .exe found in {}.", target.display())));
        }
        return Ok((c[0].clone(), c));
    }
    Err(PeError::Pe(format!("{} not found.", target.display())))
}

/// (D3D12SDKVersion, D3D12SDKPath) an exe exports, or (None, None).
pub fn agility_export(path: &Path) -> (Option<u32>, Option<String>) {
    let Ok(f) = File::open(path) else { return (None, None) };
    let mut b = Vec::new();
    if f.take(64 << 20).read_to_end(&mut b).is_err() {
        return (None, None);
    }
    agility_export_bytes(&b).unwrap_or((None, None))
}

fn agility_export_bytes(b: &[u8]) -> Option<(Option<u32>, Option<String>)> {
    let pe = u32_at(b, 0x3C)? as usize;
    if b.get(pe..pe + 4) != Some(b"PE\0\0") {
        return Some((None, None));
    }
    let nsec = u16_at(b, pe + 6)? as usize;
    let optsz = u16_at(b, pe + 20)? as usize;
    let opt = pe + 24;
    let magic = u16_at(b, opt)?;
    let dd = opt + if magic == 0x20B { 112 } else { 96 };
    let erva = u32_at(b, dd)? as u64;
    u32_at(b, dd + 4)?;
    if erva == 0 {
        return Some((None, None));
    }
    let mut secs = Vec::with_capacity(nsec);
    for i in 0..nsec {
        let o = opt + optsz + i * 40 + 8;
        secs.push((u32_at(b, o)? as u64, u32_at(b, o + 4)? as u64, u32_at(b, o + 8)? as u64, u32_at(b, o + 12)? as u64));
    }
    let off = |rva: u64| -> Option<usize> {
        secs.iter()
            .find(|(vs, va, rs, _)| *va <= rva && rva < va + (*vs).max(*rs))
            .map(|(_, va, _, rp)| (rva - va + rp) as usize)
    };
    let cstr = |start: usize| -> Option<&[u8]> {
        let rest = b.get(start..)?;
        let end = memchr::memchr(0, rest)?;
        Some(&rest[..end])
    };
    let e = off(erva)?;
    let n = u32_at(b, e + 24)?;
    let funcs = u32_at(b, e + 28)? as u64;
    let names = u32_at(b, e + 32)? as u64;
    let ords = u32_at(b, e + 36)? as u64;
    let (mut ver, mut sdk) = (None, None);
    for i in 0..n as usize {
        let nm_rva = u32_at(b, off(names)? + 4 * i)? as u64;
        // Python slices from None - the file's start - when the name's RVA
        // maps nowhere; that never spells one of the two names below.
        let Some(nm_off) = off(nm_rva) else {
            cstr(0)?;
            continue;
        };
        let nm = cstr(nm_off)?;
        if nm != b"D3D12SDKVersion" && nm != b"D3D12SDKPath" {
            continue;
        }
        let o = u16_at(b, off(ords)? + 2 * i)? as usize;
        let rva = u32_at(b, off(funcs)? + 4 * o)? as u64;
        let p = off(rva);
        if nm == b"D3D12SDKVersion" {
            ver = Some(u32_at(b, p?)?);
        } else {
            let raw = cstr(p.unwrap_or(0))?;
            sdk = Some(raw.iter().map(|&c| if c.is_ascii() { c as char } else { '\u{fffd}' }).collect());
        }
    }
    Some((ver, sdk))
}
