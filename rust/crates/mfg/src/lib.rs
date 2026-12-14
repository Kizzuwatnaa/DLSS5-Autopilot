//! Multi-frame generation on RTX 40: dashdogy's RTX40MFG-Unlock - the port
//! of core/mfg.py.
//!
//! NVIDIA sells DLSS Multi Frame Generation (3x/4x, up to 6x) as an RTX 50
//! feature; RTX 40 gets plain 2x. The unlock hooks the Streamline and NGX
//! calls inside the game before the frame-generation feature is created and
//! asks for the higher multiplier; nothing on disk of NVIDIA's is changed.
//!
//! It needs: a game that already has working DLSS Frame Generation (it adds
//! multipliers to a feature the game has); Ultimate ASI Loader under a proxy
//! name the executable imports early (ReShade holds dxgi.dll, so dinput8.dll
//! or version.dll - an executable importing none of them cannot take it, and
//! the tool says so instead of guessing); a ReShade with add-on support for
//! the DLSS MFG tab. Research software: off by default, RTX 40 only, only
//! offered when the game itself ships a DLSS Frame Generation runtime.
#![allow(clippy::result_large_err)] // PyErr is a whole Python exception

use std::collections::HashSet;
use std::path::Path;

use serde_json::{json, Value};

use dlss5_core::py::err::{PyErr, PyResult};
use dlss5_core::py::fs as pyfs;
use dlss5_core::py::json::J;
use dlss5_core::py::path as pp;
use dlss5_core::py::val;
use dlss5_core::{pe, py};
use dlss5_net::{net as netmod, Net};

// The release LIST, not /releases/latest: v1.3.2 turned the three files into
// a single RTXMFG.dll in RTXMFG-v1.3.2.zip, and "latest" plus an any-zip
// fallback picked that zip and failed on its first missing file (#141).
pub const API: &str = "https://api.github.com/repos/dashdogy/MFG-Unlocker/releases?per_page=20";
// The asset name of the releases this module knows how to place
// (Universal-RTX-40-MFG-Unlock-v1.2.1.zip, the last of them so far).
pub const ASSET_PREFIX: &str = "universal-rtx-40-mfg-unlock";
// ...and that release asked for by its tag. It is the 15th entry of the list
// today and github.com's pages (the fallback when the API is rate limited)
// show 12, so the list alone lost it (2.1.1).
pub const PIN_TAG: &str = "v1.2.1";
pub const PIN_API: &str = "https://api.github.com/repos/dashdogy/MFG-Unlocker/releases/tags/v1.2.1";
// Pinned to the release this route was last run against. v10.0.0 (2026-10-21)
// is a major step nobody has run it with; move the pin once someone has.
pub const LOADER_API: &str = "https://api.github.com/repos/ThirteenAG/Ultimate-ASI-Loader/releases/tags/v9.7.4";
pub const LOADER_ASSET: &str = "Ultimate-ASI-Loader_x64.zip";
/// What the release zip carries and where it goes: beside the executable.
pub const FILES: [&str; 3] = ["RTX40MFGCore.dll", "RTX40MFG.asi", "RTX40MFG-UI.addon64"];
pub const UI_ADDON: &str = "RTX40MFG-UI.addon64";
// The loader's own file inside its zip, and the names it can be loaded as.
// dinput8.dll first (the author's example); version.dll for games that do
// not import DirectInput, and for RE Engine games where dinput8.dll is
// already REFramework.
pub const LOADER_DLL: &str = "dinput8.dll";
pub const LOADER_NAMES: [&str; 3] = ["dinput8.dll", "version.dll", "winmm.dll"];
/// The values the release's global.ini asks for, merged into the loader's
/// own <proxy>.ini rather than overwriting it.
pub const GLOBAL_SETS: [(&str, &str); 5] = [
    ("LoadPlugins", "1"),
    ("LoadFromScriptsOnly", "1"),
    ("LoadExtraPlugins", "RTX40MFG.asi"),
    ("DontLoadFromDllMain", "0"),
    ("ForceEntryPointHook", "0"),
];
pub const BACKUP_SUFFIX: &str = ".dlss5-autopilot-backup";
pub const MANIFEST: &str = "dlss5-autopilot.json";
/// sm_89, the RTX 40 architecture
pub const ADA: i64 = 89;
/// Files a game ships when it has DLSS Frame Generation: the NGX runtime and
/// Streamline's frame-generation plugin. Either one is enough evidence.
pub const DLSSG_FILES: [&str; 2] = ["nvngx_dlssg.dll", "sl.dlss_g.dll"];
// Where a loader that is already there keeps its .asi plugins. Cyber Engine
// Tweaks is the one this came from (#137): its version.dll IS an ASI loader,
// it loads plugins out of this folder, and the tool used to put Ultimate ASI
// Loader in its place - which takes CET, and every mod that depends on it,
// out of the game.
pub const PLUGINS_DIR: &str = "plugins";
/// What goes into that folder rather than beside the executable: the
/// backend and the .asi the loader picks up. The ReShade add-on stays
/// beside the exe, where ReShade looks for it.
pub const PLUGIN_FILES: [&str; 2] = ["RTX40MFGCore.dll", "RTX40MFG.asi"];

/// str(f).replace("\\", "/").rsplit("/", 1)[-1].lower()
fn base_lower(f: &str) -> String {
    let s = f.replace('\\', "/");
    s.rsplit('/').next().unwrap_or("").to_lowercase()
}

/// File names our own manifest in this folder says an install wrote.
///
/// The standalone route puts an nvngx_dlssg.dll beside a game that never
/// had frame generation; counting that as the game's own would offer an
/// unlock with nothing to unlock.
pub fn ours(install_dir: &str) -> PyResult<HashSet<String>> {
    let p = pp::pjoin(install_dir, MANIFEST);
    let text = match py::os::read_text_py(Path::new(&p)) {
        Ok(t) => t,
        Err(_) => return Ok(HashSet::new()),
    };
    // json.loads over Python's own value model: NaN/Infinity read as
    // Python reads them, RecursionError worded the way the scanner does
    let man = match py::json::loads_py(&text) {
        Ok(m) => m,
        Err(_) => return Ok(HashSet::new()),
    };
    let files = match py::json::jget(&man, "files") {
        Ok(f) => f.cloned().unwrap_or(J::Null),
        Err(_) => return Ok(HashSet::new()), // AttributeError
    };
    // FIXED (mfg-shapes): a "files" that is not a list is no file list;
    // core/ raised TypeError out of has_dlssg on "files": 5. Likewise a
    // record core/ could not decode or nest (UnicodeDecodeError,
    // RecursionError) is no record.
    let J::List(files) = files else { return Ok(HashSet::new()) };
    let out = files
        .iter()
        .filter_map(|f| match f {
            J::Str(s) => Some(base_lower(s)),
            _ => None,
        })
        .collect();
    Ok(out)
}

/// The frame-generation file the GAME ships, relative to game_dir, or "".
///
/// Searched the way the DLSS files are: Unreal keeps them under
/// Engine/Plugins/Runtime/Nvidia/DLSS/..., nine levels down from the game
/// folder and nowhere near the executable.
///
/// `written` is what an install in progress has put down so far: the
/// record on disk is still the previous one then, and a file this install
/// wrote is not the game's (gate 2.0.5).
pub fn has_dlssg(game_dir: &str, install_dir: Option<&str>, written: &[Value]) -> PyResult<String> {
    let game_dir = pp::pathlib_str(game_dir);
    let mut ours_set = match install_dir {
        Some(d) => ours(&pp::pathlib_str(d))?,
        None => HashSet::new(),
    };
    for f in written {
        if let Some(s) = f.as_str() {
            ours_set.insert(base_lower(s));
        }
    }
    let hits = dlss5_dlss::find_dlss_files(&game_dir, None, &DLSSG_FILES, &[]);
    for rel in hits {
        // An install of ours that replaced the game's own copy kept it
        // beside ours as a backup: the game does ship frame generation
        // (gate 2.0.6, the exception dlss._ours already makes).
        if !ours_set.contains(&base_lower(&rel))
            || pyfs::is_file(&pp::pjoin(&game_dir, &format!("{rel}{}", dlss5_installbase::BACKUP_SUFFIX)))?
        {
            return Ok(rel);
        }
    }
    Ok(String::new())
}

/// (offer it?, why not) for this card, API and game.
pub fn applies(sm: Option<i64>, api: &str, install_dir: &str, game_dir: Option<&str>) -> PyResult<(bool, String)> {
    if sm != Some(ADA) {
        return Ok((false, "RTX 40 only - RTX 50 has multi-frame generation natively".into()));
    }
    if api != "DX12" && api != "Vulkan" {
        return Ok((false, "D3D12 and Vulkan games only".into()));
    }
    if has_dlssg(game_dir.unwrap_or(install_dir), Some(install_dir), &[])?.is_empty() {
        return Ok((false, "the game has no DLSS Frame Generation to unlock".into()));
    }
    Ok((true, String::new()))
}

/// May the loader be written under this name here?
///
/// Yes when nothing has that name, when an earlier install of ours wrote
/// it, or when what is there is Ultimate ASI Loader itself - its ini is
/// merged rather than replaced, so its own plugins keep loading. Anything
/// else under that name belongs to another mod and is left alone.
pub fn free_for_loader(exe_dir: &str, name: &str, ours: &[String]) -> PyResult<bool> {
    let p = pp::pjoin(&pp::pathlib_str(exe_dir), name);
    if !pyfs::is_file(&p)? || ours.iter().any(|o| o.to_lowercase() == name.to_lowercase()) {
        return Ok(true);
    }
    Ok(is_loader(&p))
}

/// The proxy name the loader goes in as: one the executable really imports
/// and nothing else in the folder already uses - or None when the import
/// table names none of them (a guessed name would never load).
///
/// With `exe_dir`, a name another mod's DLL already occupies is skipped
/// too. Without it the old answer stands.
pub fn loader_name(exe: Option<&str>, taken: &[String], exe_dir: Option<&str>, ours: &[String]) -> PyResult<Option<String>> {
    let imports: HashSet<String> = match exe {
        Some(e) => pe::pe_imports(Path::new(&pp::pathlib_str(e)), false).iter().map(|i| i.to_lowercase()).collect(),
        None => HashSet::new(),
    };
    for n in LOADER_NAMES {
        if !imports.contains(n) || taken.iter().any(|t| t == n) {
            continue;
        }
        if let Some(d) = exe_dir {
            if !free_for_loader(d, n, ours)? {
                continue;
            }
        }
        return Ok(Some(n.to_string()));
    }
    Ok(None)
}

/// A loader that is already here, with its plugins folder, or None.
///
/// Only when both halves are there: a plugins folder AND a DLL under one
/// of the names a loader is loaded as. A plugins folder on its own is some
/// other program's.
pub fn existing_plugins(exe_dir: &str) -> PyResult<Option<String>> {
    let exe_dir = pp::pathlib_str(exe_dir);
    let plug = pp::pjoin(&exe_dir, PLUGINS_DIR);
    if !pyfs::is_dir(&plug)? {
        return Ok(None);
    }
    // ...and the folder has to be a loader's, not just called "plugins". A
    // game that ships its own winmm.dll next to an unrelated plugins/ folder
    // would otherwise get the unlock written where nothing reads it. An .asi
    // already in there is the evidence: that extension exists for ASI
    // loaders and for nothing else (Cyber Engine Tweaks ships
    // cyber_engine_tweaks.asi in its own). is_loader() cannot be used here -
    // it recognises Ultimate ASI Loader by name, and CET's version.dll is not
    // that.
    let mut any = false;
    for n in LOADER_NAMES {
        if pyfs::is_file(&pp::pjoin(&exe_dir, n))? {
            any = true;
            break;
        }
    }
    if !any {
        return Ok(None);
    }
    let inside = match pyfs::iterdir(&plug) {
        Ok(v) => v,
        Err(e) if e.isa("OSError") => return Ok(None),
        Err(e) => return Err(e),
    };
    // An EMPTY plugins folder does not count: it is equally some other
    // program's, and writing into it would leave the unlock somewhere nothing
    // loads while the log said it was placed. Skipping with a reason is the
    // honest failure for an opt-in extra.
    for p in &inside {
        if py::lsuffix(Path::new(p)) == ".asi" && pyfs::is_file(p)? {
            return Ok(Some(plug));
        }
    }
    Ok(None)
}

/// ShapeChanged: the release no longer carries the files this module
/// places. Raised instead of guessing; the installer turns it into a
/// warning rather than failing the install.
fn shape_changed(msg: String) -> PyErr {
    PyErr::new("ShapeChanged", msg)
}

/// a.get("name", "") is a universal zip with a download url
fn universal(a: &Value) -> PyResult<bool> {
    // FIXED (mfg-shapes): an asset that is not a dict is not the zip
    if !a.is_object() {
        return Ok(false);
    }
    let empty = json!("");
    let n = val::str_of(val::get(a, "name", &empty)?).to_lowercase();
    Ok(n.starts_with(ASSET_PREFIX) && n.ends_with(".zip") && val::truthy(val::get_opt(a, "browser_download_url")?))
}

/// `v or []`, iterated. FIXED (mfg-shapes): "assets" that is not a list is
/// no assets (core/ raised out of resolve on a pinned release of odd shape).
fn items(v: &Value) -> PyResult<Vec<Value>> {
    match v {
        Value::Array(a) => Ok(a.clone()),
        _ => Ok(vec![]),
    }
}

/// FIXED (mfg-tag-name): a release tag as it goes into a cache file name;
/// a ':' made an NTFS stream and then WinError 87, and the other
/// characters Windows refuses in a name fail the same way.
fn file_tag(t: &str) -> String {
    t.chars().map(|c| if "<>:\"/\\|?*".contains(c) || (c as u32) < 32 { '_' } else { c }).collect()
}

/// (tag, download url) of the newest release with the universal zip.
///
/// Newest first through the list, skipping releases of another shape - a
/// newer layout is not taken on trust (#141); the installer places FILES
/// and nothing else.
pub fn resolve(net: &Net) -> PyResult<(Value, Value)> {
    if let Ok(pin) = net.json_get(PIN_API) {
        if pin.is_object() {
            for a in items(val::get_opt(&pin, "assets")?)? {
                if universal(&a)? {
                    let dflt = json!(PIN_TAG);
                    return Ok((val::get(&pin, "tag_name", &dflt)?.clone(), val::index(&a, "browser_download_url")?.clone()));
                }
            }
        }
    }
    let rels = net.json_get(API)?;
    let rels: Vec<Value> = match rels {
        Value::Array(a) => a,
        v @ Value::Object(_) => vec![v],
        _ => vec![],
    };
    let mut keep = Vec::new();
    for r in rels {
        if r.is_object() && !val::truthy(val::get_opt(&r, "draft")?) && !val::truthy(val::get_opt(&r, "prerelease")?) {
            keep.push(r);
        }
    }
    let empty = json!("");
    let keys: Vec<Value> = keep
        .iter()
        .map(|r| {
            let p = val::get_opt(r, "published_at").unwrap_or(&Value::Null);
            if val::truthy(p) { p.clone() } else { empty.clone() }
        })
        .collect();
    let rels = val::sort_by_keys(keep, keys, true)?;
    let q = json!("?");
    for r in &rels {
        for a in items(val::get_opt(r, "assets")?)? {
            if universal(&a)? {
                return Ok((val::get(r, "tag_name", &q)?.clone(), val::index(&a, "browser_download_url")?.clone()));
            }
        }
    }
    let newest = match rels.first() {
        Some(r) => val::str_of(val::get(r, "tag_name", &q)?),
        None => "none".into(),
    };
    Err(shape_changed(format!(
        "no RTX40MFG-Unlock release carries the Universal-RTX-40-MFG-Unlock zip this tool knows how to place (newest: {newest}) - the project changed its layout; the rest of the install is unaffected"
    )))
}

/// (tag, download url) of Ultimate ASI Loader's 64-bit zip.
pub fn resolve_loader(net: &Net) -> PyResult<(Value, Value)> {
    let r = net.json_get(LOADER_API)?;
    let q = json!("?");
    let tag = val::get(&r, "tag_name", &q)?.clone();
    let nothing = json!([]);
    let empty = json!("");
    for a in val::iter(val::get(&r, "assets", &nothing)?)? {
        if val::eq(val::get(&a, "name", &empty)?, &json!(LOADER_ASSET)) {
            return Ok((tag, val::index(&a, "browser_download_url")?.clone()));
        }
    }
    Err(PyErr::new("RuntimeError", format!("Could not find {LOADER_ASSET} in Ultimate ASI Loader's release.")))
}

/// Is this file Ultimate ASI Loader? It carries its own name.
pub fn is_loader(path: &str) -> bool {
    let run = || -> PyResult<bool> {
        if !pyfs::is_file(path)? || pyfs::stat_raw(path)?.1 < (1 << 18) {
            return Ok(false);
        }
        Ok(memchr::memmem::find(&pyfs::read_bytes(path)?, b"Ultimate ASI Loader").is_some())
    };
    run().unwrap_or(false)
}

/// Put GLOBAL_SETS into [GlobalSets] of the loader's ini, keeping the rest.
fn merge_ini(path: &str) -> PyResult<()> {
    let text = if pyfs::is_file(path)? {
        py::os::read_text_replace(Path::new(path)).map_err(|e| pyfs::crt_err(&e, path))?
    } else {
        String::new()
    };
    let sets: Vec<(String, String)> = GLOBAL_SETS.iter().map(|(k, v)| (k.to_string(), v.to_string())).collect();
    let out = dlss5_optiscaler::ini_set(&text, "GlobalSets", &sets);
    // write_text: open(path, "w") - "\n" goes out as "\r\n"
    pyfs::write_bytes(path, out.replace('\n', "\r\n").as_bytes())
}

/// Raise ShapeChanged unless the zip holds every one of `names`.
///
/// Matched the way net.extract_one finds them: a file member whose name
/// ends with the wanted one, case-insensitive.
pub fn check_zip(zpath: &str, names: &[&str], what: &str) -> PyResult<()> {
    let listed = netmod::zip_members(Path::new(zpath));
    let members: Vec<String> = match listed {
        Ok(m) => m.into_iter().filter(|m| !m.ends_with('/')).map(|m| m.to_lowercase()).collect(),
        Err(e) if e.isa("OSError") || e.isa("BadZipFile") => {
            return Err(shape_changed(format!(
                "{what}: {} is not a readable zip ({}) - nothing was placed",
                pp::name(zpath),
                e.msg
            ))
            .from(e));
        }
        Err(e) => return Err(e),
    };
    let missing: Vec<&str> =
        names.iter().copied().filter(|n| !members.iter().any(|m| m.ends_with(&n.to_lowercase()))).collect();
    if !missing.is_empty() {
        return Err(shape_changed(format!(
            "{what} does not carry {} - the release changed its layout; nothing was placed",
            missing.join(", ")
        )));
    }
    Ok(())
}

fn download(net: &Net, url: &Value, name: &str) -> PyResult<String> {
    let p = net.download(&val::str_of(url), name, None, false, 4)?;
    Ok(p.to_string_lossy().into_owned())
}

fn extract_one(z: &str, member: &str, dest: &str) -> PyResult<()> {
    netmod::extract_one(Path::new(z), member, Path::new(dest))
}

/// Put the unlock and its loader beside the game. Returns (tag, files).
///
/// A file already under the loader's name is backed up once so uninstall
/// puts it back - unless an earlier install of OURS wrote it (it is in
/// `preinstalled`, the previous manifest's file list). A loader the person
/// installed by hand for other .asi mods is theirs and is backed up like
/// any other file, whatever it contains.
pub fn install(
    net: &Net,
    exe_dir: &str,
    exe: Option<&str>,
    log: &mut dyn FnMut(&str),
    taken: &[String],
    preinstalled: &[String],
) -> PyResult<(Value, Vec<String>)> {
    let exe_dir = pp::pathlib_str(exe_dir);
    let ours_now: Vec<String> = preinstalled.iter().map(|p| base_lower(p)).collect();
    let name = loader_name(exe, taken, Some(&exe_dir), &ours_now)?;
    let mut plug = None;
    if name.is_none() {
        // Every name is either not imported or occupied by another mod. If
        // one of those mods is itself a loader, its plugins folder is the
        // way in - no second loader, no name taken off anyone (#137).
        plug = existing_plugins(&exe_dir)?;
        if plug.is_none() {
            let mut taken_here = Vec::new();
            for n in LOADER_NAMES {
                if pyfs::is_file(&pp::pjoin(&exe_dir, n))? && !free_for_loader(&exe_dir, n, &ours_now)? {
                    taken_here.push(n);
                }
            }
            let why = if !taken_here.is_empty() {
                format!(
                    "{} beside the executable belongs to the game or another mod, and this does not overwrite it",
                    taken_here.join(", ")
                )
            } else {
                let en = match exe {
                    Some(e) => pp::name(&pp::pathlib_str(e)),
                    None => "the executable".into(),
                };
                format!("{en} imports none of {}", LOADER_NAMES.join(", "))
            };
            return Err(PyErr::new(
                "NoLoaderName",
                format!(
                    "{why}, so Ultimate ASI Loader has no name it would be loaded under - the unlock cannot be placed here. Everything else in the install is unaffected."
                ),
            ));
        }
    }
    let (tag, url) = resolve(net)?;
    let t = val::str_of(&tag);
    log(&format!("      RTX40MFG-Unlock {t}"));
    let z = download(net, &url, &format!("RTX40MFG-Unlock-{}.zip", file_tag(&t)))?;
    if let Some(plug) = plug {
        check_zip(&z, &FILES, &format!("RTX40MFG-Unlock {t}"))?;
        let mut written = Vec::new();
        let mut undo = Undo::default();
        let mut placed = || -> PyResult<()> {
            for n in PLUGIN_FILES {
                undo.put(&z, n, &pp::pjoin(&plug, n))?;
                written.push(format!("{PLUGINS_DIR}/{n}"));
            }
            undo.put(&z, UI_ADDON, &pp::pjoin(&exe_dir, UI_ADDON))?;
            written.push(UI_ADDON.to_string());
            Ok(())
        };
        if let Err(e) = placed() {
            undo.run();
            return Err(e);
        }
        log(&format!(
            "      a loader is already here: {} into {PLUGINS_DIR}/, {UI_ADDON} beside the game - its own loader picks the .asi up, and nothing of anyone else's is replaced",
            PLUGIN_FILES.join(", ")
        ));
        log("      in game: ReShade overlay -> DLSS MFG tab -> Follow game, a fixed multiplier, or Dynamic");
        return Ok((tag, written));
    }
    let name = name.unwrap_or_default();
    let (ltag, lurl) = resolve_loader(net)?;
    let lt = val::str_of(&ltag);
    let lz = download(net, &lurl, &format!("Ultimate-ASI-Loader-{}_x64.zip", file_tag(&lt)))?;
    // Both archives are downloaded and checked before the first file lands:
    // a zip missing one file used to fail half way, after the others were
    // already beside the game and before any of them was recorded, so an
    // uninstall could not take them back out (#141).
    check_zip(&z, &FILES, &format!("RTX40MFG-Unlock {t}"))?;
    check_zip(&lz, &[LOADER_DLL], &format!("Ultimate ASI Loader {lt}"))?;

    let ours: Vec<String> = preinstalled.iter().map(|p| p.replace('\\', "/").to_lowercase()).collect();
    let mut written: Vec<String> = Vec::new();
    let mut undo = Undo::default();
    let r = place(&z, &lz, &exe_dir, &name, &lt, &ours, &mut written, &mut undo, log);
    if r.is_err() {
        undo.run();
    }
    r?;
    Ok((tag, written))
}

/// FIXED (mfg-partial, HIGH): what this install placed, so a failure part
/// way takes it back out. core/ left RTX40MFGCore.dll, RTX40MFG.asi, the UI
/// add-on and the dinput8 backup beside the game with no record when the
/// loader or its .ini could not be written, and uninstall could not remove
/// them. Only files this call created are removed; a loader it backed up
/// is put back from that backup.
#[derive(Default)]
struct Undo {
    created: Vec<String>,
    backup: Option<(String, String)>,
}

impl Undo {
    /// extract_one, remembering `dest` when it did not exist before (also
    /// when the extraction fails half way: its leftover goes too).
    fn put(&mut self, z: &str, member: &str, dest: &str) -> PyResult<()> {
        if !pyfs::exists(dest).unwrap_or(true) {
            self.created.push(dest.to_string());
        }
        extract_one(z, member, dest)
    }

    fn run(&self) {
        for p in self.created.iter().rev() {
            let _ = std::fs::remove_file(p);
        }
        if let Some((dest, bak)) = &self.backup {
            // the loader never landed: the game's file is as it was
            let same = matches!((std::fs::read(bak), std::fs::read(dest)), (Ok(a), Ok(b)) if a == b);
            if same || std::fs::copy(bak, dest).is_ok() {
                let _ = std::fs::remove_file(bak);
            }
        }
    }
}

#[allow(clippy::too_many_arguments)]
fn place(
    z: &str,
    lz: &str,
    exe_dir: &str,
    name: &str,
    lt: &str,
    ours: &[String],
    written: &mut Vec<String>,
    undo: &mut Undo,
    log: &mut dyn FnMut(&str),
) -> PyResult<()> {
    for n in FILES {
        undo.put(z, n, &pp::pjoin(exe_dir, n))?;
        written.push(n.to_string());
    }
    log(&format!("      {}", FILES.join(", ")));

    let dest = pp::pjoin(exe_dir, name);
    let bak = pp::with_name(&dest, &format!("{name}{BACKUP_SUFFIX}"));
    if pyfs::is_file(&dest)? && !pyfs::exists(&bak)? && !ours.contains(&name.to_lowercase()) {
        match pyfs::copy2(&dest, &bak) {
            Ok(()) => {
                undo.backup = Some((dest.clone(), bak.clone()));
                let bn = pp::name(&bak);
                log(&format!("      kept your existing {name} as {bn}"));
                written.push(bn);
            }
            Err(e) if e.isa("OSError") => log(&format!("      WARNING: could not back up the existing {name}")),
            Err(e) => return Err(e),
        }
    }
    undo.put(lz, LOADER_DLL, &dest)?;
    written.push(name.to_string());
    let ini = pp::with_suffix(&dest, ".ini")?;
    let iname = pp::name(&ini);
    let existed = pyfs::is_file(&ini)? && !ours.contains(&iname.to_lowercase());
    if !pyfs::exists(&ini).unwrap_or(true) {
        undo.created.push(ini.clone());
    }
    merge_ini(&ini)?;
    if !existed {
        written.push(iname.clone());
    }
    log(&format!("      Ultimate ASI Loader {lt} as {name} + {iname} ([GlobalSets] LoadExtraPlugins=RTX40MFG.asi)"));
    log("      in game: ReShade overlay -> DLSS MFG tab -> Follow game, a fixed multiplier, or Dynamic");
    Ok(())
}

/// Take out an earlier install's unlock when this one does not want it.
///
/// A reinstall on the same route skips the full uninstall, so without this
/// the three files and the loader stayed - hooking Streamline while the new
/// manifest said the option was off. Returns the relative names removed
/// (the caller drops them from `preinstalled`).
pub fn remove_leftovers(exe_dir: &str, preinstalled: &[String], log: &mut dyn FnMut(&str)) -> PyResult<Vec<String>> {
    let exe_dir = pp::pathlib_str(exe_dir);
    let lowers: HashSet<String> = preinstalled.iter().map(|p| p.replace('\\', "/").to_lowercase()).collect();
    let mut all: Vec<String> = FILES.iter().map(|s| s.to_string()).collect();
    all.extend(PLUGIN_FILES.iter().map(|x| format!("{PLUGINS_DIR}/{x}")));
    if !all.iter().any(|f| lowers.contains(&f.to_lowercase())) {
        return Ok(vec![]);
    }
    let mut gone: Vec<String> = Vec::new();
    for n in &all {
        let p = pp::pjoin(&exe_dir, n);
        if lowers.contains(&n.to_lowercase()) && pyfs::is_file(&p)? {
            match pyfs::unlink(&p) {
                Ok(()) => gone.push(n.clone()),
                Err(e) if e.isa("OSError") => log(&format!("      WARNING: could not remove {n}")),
                Err(e) => return Err(e),
            }
        }
    }
    for n in LOADER_NAMES {
        if !lowers.contains(&n.to_lowercase()) {
            continue;
        }
        let p = pp::pjoin(&exe_dir, n);
        let bak = pp::with_name(&p, &format!("{n}{BACKUP_SUFFIX}"));
        let step = |gone: &mut Vec<String>, log: &mut dyn FnMut(&str)| -> PyResult<()> {
            if pyfs::is_file(&p)? {
                pyfs::unlink(&p)?;
                gone.push(n.to_string());
            }
            if pyfs::is_file(&bak)? {
                pyfs::replace(&bak, &p)?;
                gone.push(pp::name(&bak));
                log(&format!("      put your own {n} back"));
            }
            let ini = pp::with_suffix(&p, ".ini")?;
            let iname = pp::name(&ini);
            if lowers.contains(&iname.to_lowercase()) && pyfs::is_file(&ini)? {
                pyfs::unlink(&ini)?;
                gone.push(iname);
            }
            Ok(())
        };
        if let Err(e) = step(&mut gone, log) {
            if !e.isa("OSError") {
                return Err(e);
            }
            log(&format!("      WARNING: could not remove {n}"));
        }
    }
    if !gone.is_empty() {
        log(&format!("      multi-frame generation off: removed {}", gone.join(", ")));
    }
    Ok(gone)
}
