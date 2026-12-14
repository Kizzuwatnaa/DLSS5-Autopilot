//! DXVK - run a D3D8/9/10/11 game on Vulkan so ReShade can stay out of it.
//! The port of core/dxvk.py.
//!
//! Some games quit, without a word, the moment a ReShade proxy DLL hooks
//! Direct3D (Metal Gear Solid V). DXVK replaces dxgi.dll and d3d11.dll with
//! a translation layer that renders through Vulkan, and ReShade then reaches
//! the game as a Vulkan layer - nothing hooked inside the game.
#![allow(clippy::result_large_err)] // PyErr is a whole Python exception

pub mod tar;

use std::fs;
use std::path::{Path, PathBuf};

use dlss5_core::pe;
use dlss5_core::py::err::{PyErr, PyResult};
use dlss5_core::py::{fs as pyfs, path as pypath};
use dlss5_core::py::val;
use dlss5_net::Net;
use serde_json::Value;

pub const API: &str = "https://api.github.com/repos/doitsujin/dxvk/releases/latest";

/// What DXVK drops beside the game, per API. DXVK translates D3D9 as well,
/// and since 1.6.0 that is the ONLY DirectX 9 translation here - dgVoodoo2
/// was dropped. DXVK's d3d8.dll is a front end on its own d3d9.dll - its
/// import table names d3d9.dll - so both go beside the game, or d3d8 would
/// load Windows' d3d9 and never reach Vulkan. Direct3D 8 is 32-bit only.
pub const FILES_BY_API: &[(&str, &[&str])] = &[
    ("DX11", &["dxgi.dll", "d3d11.dll"]),
    ("DX9", &["d3d9.dll"]),
    ("DX8", &["d3d8.dll", "d3d9.dll"]),
];
pub const FILES: &[&str] = &["dxgi.dll", "d3d11.dll"];
pub const ALL_FILES: &[&str] = &["d3d11.dll", "d3d8.dll", "d3d9.dll", "dxgi.dll"];

/// Executables known to close themselves when ReShade hooks D3D11. MGS V's
/// two executables share one build; Ground Zeroes is the same engine and
/// the same reports.
pub const NEEDS_DXVK: &[(&str, &str)] = &[
    ("mgsvtpp.exe", "Metal Gear Solid V: The Phantom Pain"),
    ("mgsvmgo.exe", "Metal Gear Online (MGS V)"),
    ("mgsgzs.exe", "Metal Gear Solid V: Ground Zeroes"),
];

pub const APIS: &[&str] = &["DX11", "DX9", "DX8"];

/// Source 1 games load their renderer as bin\shaderapidx9.dll with an
/// altered search path, so its d3d9.dll import is looked for in bin and
/// then System32 - never beside hl2.exe (#224). The 64-bit branch of the
/// 2024 update keeps the same DLL in bin\win64.
pub const SOURCE_RENDERER: &str = "shaderapidx9.dll";
pub const TARGET_DIRS: &[&str] = &["", "bin/win64", "bin"];

pub const BACKUP_SUFFIX: &str = ".dlss5-autopilot-backup";

pub fn files_for(api: &str) -> &'static [&'static str] {
    FILES_BY_API.iter().find(|(a, _)| *a == api).map(|(_, f)| *f).unwrap_or(&[])
}

/// The folder (relative, "/"-separated) this API's DXVK files go into.
pub fn target_dir(exe_dir: &Path, x64: bool, api: &str) -> String {
    if api != "DX9" {
        return String::new();
    }
    let subs: &[&str] = if x64 { &["bin/win64", "bin"] } else { &["bin"] };
    let base = exe_dir.to_string_lossy();
    for sub in subs {
        let dll = PathBuf::from(pypath::pjoin_all(&base, &[sub, SOURCE_RENDERER]));
        if !dll.is_file() {
            continue;
        }
        match pe::exe_bitness(&dll) {
            Ok(b) if b == if x64 { 64 } else { 32 } => return sub.to_string(),
            _ => continue,
        }
    }
    String::new()
}

/// The game's name when it is one that needs DXVK, else None.
pub fn wanted(exe: Option<&Path>) -> Option<&'static str> {
    let n = dlss5_core::py::name(exe?).to_lowercase();
    NEEDS_DXVK.iter().find(|(e, _)| *e == n).map(|(_, g)| *g)
}

/// The log files DXVK writes beside the game while it runs.
pub fn logs_for(exe: Option<&Path>) -> Vec<String> {
    let Some(exe) = exe else { return Vec::new() };
    let stem = dlss5_core::py::stem(exe);
    ["dxgi", "d3d11", "d3d9", "d3d8"].iter().map(|k| format!("{stem}_{k}.log")).collect()
}

/// (version, download_url) of the latest DXVK release archive, as the
/// release JSON holds them (either may be a non-string there).
pub fn resolve(net: &Net) -> PyResult<(Value, Value)> {
    let rel = net.json_or_html(API)?;
    let empty = Value::Array(Vec::new());
    for a in val::iter(val::get(&rel, "assets", &empty)?)? {
        let n = val::as_str(val::index(&a, "name")?, "lower")?.to_lowercase();
        if n.starts_with("dxvk-") && n.ends_with(".tar.gz") && !n.contains("native") {
            let q = Value::String("?".into());
            let tag = val::get(&rel, "tag_name", &q)?.clone();
            return Ok((tag, val::index(&a, "browser_download_url")?.clone()));
        }
    }
    Err(PyErr::new("RuntimeError", "Could not find a DXVK release archive."))
}

/// The first regular member whose name ends with member_suffix, written
/// to dest.
pub fn extract(tgz: &Path, member_suffix: &str, dest: &Path) -> PyResult<()> {
    let raw = fs::read(tgz).map_err(|e| PyErr::io(&e, Some(tgz)))?;
    let gz = tar::gunzip(&raw);
    let (mut t, members) = tar::Tar::members(&gz)?;
    let want = member_suffix.to_lowercase();
    let Some(hit) = members.into_iter().find(|m| m.isreg() && m.name.to_lowercase().ends_with(&want)) else {
        return Err(PyErr::new("RuntimeError", format!("{} does not contain {member_suffix}.", dlss5_core::py::name(tgz))));
    };
    let ds = pypath::pathlib_str(&dest.to_string_lossy());
    let parent = pypath::split(&ds).0;
    if !parent.is_empty() {
        pyfs::mkdirs(&parent)?;
    }
    // open(dest, "wb"): a hidden or system file is refused, as in Python
    let mut out = pyfs::open_wb(Path::new(&ds)).map_err(|e| pyfs::crt_err(&e, &ds))?;
    t.copy_out(&hit, &mut out, dest)
}

/// Is this file DXVK? Its DLLs carry the literal string "DXVK".
///
/// "Back up whatever is already there" must not fire on a DXVK we put there
/// ourselves on an earlier install: the backup then looked like the game's
/// own file, uninstall restored it, and the game was left rendering through
/// DXVK forever. Seen on Bayonetta after a reinstall.
pub fn is_dxvk(path: &Path) -> bool {
    if !path.is_file() {
        return false;
    }
    match fs::metadata(path) {
        Ok(m) if m.len() >= 1 << 20 => {}
        _ => return false,
    }
    match fs::read(path) {
        Ok(b) => memchr::memmem::find(&b, b"DXVK").is_some(),
        Err(_) => false,
    }
}

/// Put DXVK beside the game. Returns (version, files written).
///
/// Anything already under one of DXVK's names - an ENB, a game's own
/// wrapper - is kept as a backup so uninstall puts it back. An earlier DXVK
/// of ours is not: backing that up would hand it to uninstall as "the
/// game's own file" and leave the game on DXVK after removal.
pub fn install(net: &Net, exe_dir: &Path, x64: bool, log: &mut dyn FnMut(&str), api: &str) -> PyResult<(Value, Vec<String>)> {
    let (ver, url) = resolve(net)?;
    let vs = val::str_of(&ver);
    log(&format!("      DXVK {vs}"));
    let tgz = net.download(&val::str_of(&url), &format!("dxvk-{vs}.tar.gz"), None, false, 4)?;
    let arch = if x64 { "x64" } else { "x32" };
    let mut written: Vec<String> = Vec::new();
    let names = {
        let f = files_for(api);
        if f.is_empty() { FILES } else { f }
    };
    let sub = target_dir(exe_dir, x64, api);
    let pre = if sub.is_empty() { String::new() } else { format!("{sub}/") };
    let base = exe_dir.to_string_lossy().into_owned();
    for name in names {
        let dest_s = if sub.is_empty() { pypath::pjoin(&base, name) } else { pypath::pjoin_all(&base, &[&pre, name]) };
        let dest = PathBuf::from(&dest_s);
        let bak_name = format!("{name}{BACKUP_SUFFIX}");
        let bak = PathBuf::from(pypath::pjoin(&pypath::split(&dest_s).0, &bak_name));
        if dest.is_file() && !bak.exists() && !is_dxvk(&dest) {
            match pyfs::copy2(&dest_s, &pypath::pathlib_str(&bak.to_string_lossy())) {
                Ok(()) => {
                    written.push(format!("{pre}{bak_name}"));
                    log(&format!("      kept your existing {pre}{name} as {bak_name}"));
                }
                Err(_) => log(&format!("      WARNING: could not back up the existing {pre}{name}")),
            }
        }
        extract(&tgz, &format!("{arch}/{name}"), &dest)?;
        written.push(format!("{pre}{name}"));
    }
    if !sub.is_empty() {
        log(&format!(
            "      into {sub}\\ - a Source engine game loads its d3d9.dll from there ({SOURCE_RENDERER}), never from beside the exe"
        ));
    }
    log(&format!(
        "      {} ({arch} build) - the game now renders through Vulkan; ReShade loads as a Vulkan layer, nothing hooks the game",
        names.join(", ")
    ));
    Ok((ver, written))
}
