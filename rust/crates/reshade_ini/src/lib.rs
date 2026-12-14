//! Reading and writing ReShade .ini files. A port of core/reshade_ini.py.
//!
//! ReShade stores multi-values comma-separated and escapes a literal comma
//! as ",,". Key names match crosire/reshade's runtime.cpp:
//!   ReShade.ini [GENERAL] : EffectSearchPaths, TextureSearchPaths,
//!                           PreprocessorDefinitions, PresetPath
//!   ReShade.ini [ADDON]   : AddonPath
//!   preset root (no section): Techniques, TechniqueSorting, PreprocessorDefinitions
//! Technique entries look like "TechniqueName@File.fx".
//!
//! IMPORTANT: the motion-vector provider's technique must sit ABOVE
//! DLSS5_Feed in the technique list, otherwise the feed never receives
//! vectors. ReShade reads these files itself, so what is written is the
//! Python's bytes exactly: section and key order kept, "\r\n" endings.

use std::path::Path;
use std::sync::OnceLock;

use dlss5_core::py::int::{self as pyint, PyInt};
use dlss5_core::py::json::J;
use dlss5_core::py::os as pyos;
use dlss5_core::py::path::{self as pypath, pjoin};
use dlss5_prefs::{self as prefs, R};
use regex::Regex;

/// Provider number -> (label, technique entry or None, we install the shader)
pub const PROVIDERS: &[(i64, &str, Option<&str>, bool)] = &[
    (3, "LumeniteFX Kernel 2.0 (recommended)", Some("Lumenite_Kernel@lumenite_Kernel.fx"), true),
    (0, "Generic texMotionVectors (qUINT etc. - install it yourself)", None, false),
    (1, "iMMERSE Launchpad (install it yourself)", None, false),
    // VORT Motion (Vortigern, MIT): optical-flow motion vectors from the
    // colour buffer alone. The default on OpenGL, where LumeniteFX reads 0%
    // motion (perseval-BLR, six GL games); works on the other APIs too.
    (2, "VORT Motion (optical flow - the OpenGL default)", Some("vort_MotionEffects@vort_Motion.fx"), true),
    // DLSS5-Feeder 2.0.0's own estimator inside DLSS5_Feed.fx: nothing to
    // download and no technique to enable. Upstream has not verified it on
    // Direct3D 10 or Vulkan, so it is offered, not picked for anyone.
    (5, "Built in - DLSS5_Feed.fx's own (feeder 2.0.0 and newer)", None, false),
];
// No longer offered: the pinned LumeniteFX has no lumenite_QuantMotion.fx
// (it became lumenite_PocketMV.fx, namespace PocketMV), and DLSS5_Feed.fx
// reads QuantMotion::tFlow, which nothing provides (#101, #434). Installs
// made with it still carry its technique, so uninstall keeps owning it.
pub const RETIRED: &[(i64, &str)] = &[(4, "Lumenite_QuantMotion@lumenite_QuantMotion.fx")];
/// The feeder build that first carries provider 5.
pub const BUILTIN: i64 = 5;
pub const BUILTIN_MIN: &str = "v2.0.0";
pub const FEED_EFFECT: &str = "DLSS5_Feed.fx";
/// Techniques DLSS5_Feed.fx itself has (2.0.0 added Restore; Debug is older).
pub const FEED_EXTRA: [&str; 2] = ["DLSS5_Feed_Restore@DLSS5_Feed.fx", "DLSS5_Feed_Debug@DLSS5_Feed.fx"];
pub const FEED_TECHNIQUE: &str = "DLSS5_Feed@DLSS5_Feed.fx";

pub fn provider(n: i64) -> Option<&'static (i64, &'static str, Option<&'static str>, bool)> {
    PROVIDERS.iter().find(|p| p.0 == n)
}

fn lower(s: &str) -> String {
    s.to_lowercase()
}

/// Ordered sections; the first is always the root ("").
#[derive(Clone, Debug)]
pub struct Ini {
    pub sections: Vec<(String, Vec<(String, String)>)>,
}

impl Default for Ini {
    fn default() -> Self {
        Self::new()
    }
}

impl Ini {
    pub fn new() -> Ini {
        Ini { sections: vec![(String::new(), Vec::new())] }
    }

    pub fn parse(text: &str) -> Ini {
        let mut ini = Ini::new();
        let mut cur = 0usize;
        for line in dlss5_core::py::splitlines(text.trim_start_matches('\u{feff}')) {
            let s = dlss5_core::py::strip(line);
            if s.is_empty() || s.starts_with([';', '#']) {
                continue;
            }
            if s.starts_with('[') && s.ends_with(']') && s.chars().count() >= 2 {
                let inner: String = {
                    let cs: Vec<char> = s.chars().collect();
                    cs[1..cs.len() - 1].iter().collect()
                };
                cur = ini.index(&inner);
                continue;
            }
            if let Some((k, v)) = s.split_once('=') {
                ini.sections[cur].1.push((dlss5_core::py::strip(k).into(), dlss5_core::py::strip(v).into()));
            }
        }
        ini
    }

    pub fn load(path: &Path) -> Ini {
        match pyos::read_text_replace(path) {
            Ok(t) => Ini::parse(&t),
            Err(_) => Ini::new(),
        }
    }

    pub fn index(&mut self, name: &str) -> usize {
        let l = lower(name);
        if let Some(i) = self.sections.iter().position(|(n, _)| lower(n) == l) {
            return i;
        }
        self.sections.push((name.to_string(), Vec::new()));
        self.sections.len() - 1
    }

    pub fn get(&self, section: &str, key: &str) -> Option<&str> {
        let (ls, lk) = (lower(section), lower(key));
        for (n, kv) in &self.sections {
            if lower(n) == ls {
                for (k, v) in kv {
                    if lower(k) == lk {
                        return Some(v);
                    }
                }
            }
        }
        None
    }

    pub fn set(&mut self, section: &str, key: &str, value: &str) {
        let i = self.index(section);
        let lk = lower(key);
        let kv = &mut self.sections[i].1;
        for e in kv.iter_mut() {
            if lower(&e.0) == lk {
                e.1 = value.to_string();
                return;
            }
        }
        kv.push((key.to_string(), value.to_string()));
    }

    pub fn set_default(&mut self, section: &str, key: &str, value: &str) {
        if self.get(section, key).is_none() {
            self.set(section, key, value);
        }
    }

    pub fn dump(&self) -> String {
        let mut out: Vec<String> = Vec::new();
        for (name, kv) in &self.sections {
            if kv.is_empty() && name.is_empty() {
                continue;
            }
            if !name.is_empty() {
                if !out.is_empty() {
                    out.push(String::new());
                }
                out.push(format!("[{name}]"));
            }
            out.extend(kv.iter().map(|(k, v)| format!("{k}={v}")));
        }
        out.join("\n") + "\n"
    }

    /// Err(class) as Path.write_text raises it.
    pub fn save(&self, path: &Path) -> R<()> {
        match pyos::write_text(path, &self.dump()) {
            Ok(()) => Ok(()),
            Err(pyos::WriteErr::Os(e)) => Err(pyos::io_class(&e)),
            Err(pyos::WriteErr::Encode) => Err("UnicodeEncodeError"),
        }
    }
}

/// Split on single commas; ",," is an escaped comma.
pub fn split_list(raw: &str) -> Vec<String> {
    let cs: Vec<char> = raw.chars().collect();
    let mut items = Vec::new();
    let mut cur = String::new();
    let mut i = 0usize;
    while i < cs.len() {
        if cs[i] == ',' {
            if i + 1 < cs.len() && cs[i + 1] == ',' {
                cur.push(',');
                i += 2;
                continue;
            }
            items.push(std::mem::take(&mut cur));
        } else {
            cur.push(cs[i]);
        }
        i += 1;
    }
    if !cur.is_empty() {
        items.push(cur);
    }
    items.into_iter().filter(|s| !s.is_empty()).collect()
}

pub fn join_list<S: AsRef<str>>(items: &[S]) -> String {
    items.iter().map(|s| s.as_ref().replace(',', ",,")).collect::<Vec<_>>().join(",")
}

fn first_eq(s: &str) -> &str {
    s.split_once('=').map(|(a, _)| a).unwrap_or(s)
}

pub fn ensure_define(raw: &str, define: &str) -> String {
    let name = first_eq(define);
    let mut kept: Vec<String> = split_list(raw).into_iter().filter(|d| first_eq(d) != name).collect();
    kept.push(define.to_string());
    join_list(&kept)
}

fn file_in(dir: &Path, name: &str) -> std::path::PathBuf {
    std::path::PathBuf::from(pjoin(&dir.to_string_lossy(), name))
}

/// Create/update ReShade.ini without touching the user's own settings.
pub fn write_reshade_ini(game_dir: &Path, provider: i64) -> R<()> {
    let p = file_in(game_dir, "ReShade.ini");
    let mut ini = Ini::load(&p);
    ini.set_default("GENERAL", "EffectSearchPaths", ".\\reshade-shaders\\Shaders\\**");
    ini.set_default("GENERAL", "TextureSearchPaths", ".\\reshade-shaders\\Textures\\**");
    ini.set_default("GENERAL", "PresetPath", ".\\ReShadePreset.ini");
    let defs = ensure_define(
        ini.get("GENERAL", "PreprocessorDefinitions").unwrap_or(""),
        &format!("DLSS5_MV_PROVIDER={provider}"),
    );
    ini.set("GENERAL", "PreprocessorDefinitions", &defs);
    // Add-ons live next to the game executable; tell ReShade explicitly.
    ini.set_default("ADDON", "AddonPath", ".\\");
    ini.save(&p)
}

// The overlay key, for keyboards that do not have the default one. ReShade
// opens on Home and OptiScaler on Insert, and a laptop or a 60% keyboard
// often has neither (#88). Windows virtual-key codes, because that is what
// both of them store: ReShade as "<vk>,0,0,0" in [INPUT] KeyOverlay,
// OptiScaler as hex in [Menu] ShortcutKey.
// What "write nothing" is stored as in the table. ReShade then opens on
// Home and OptiScaler on Insert, which is why the entry is not named after
// either of them - and why it may not carry Home's own key code: with both
// on 0x24 the stored value could not say which of the two had been picked,
// so picking Home wrote Home and then told the person to press Insert.
pub const ROUTE_DEFAULT: i64 = 0;

pub const OVERLAY_KEYS: &[(&str, i64)] = &[
    // Not "Home": this entry writes nothing, and ReShade then opens on
    // Home while OptiScaler opens on Insert. Naming one was wrong on the
    // other route. It must keep the word "default" - the GUI reads it.
    ("route default", ROUTE_DEFAULT),
    // Home is ReShade's own default and OptiScaler's is Insert, so both are
    // listed: on the OptiScaler route "route default" is Insert, and someone
    // who wants Home has to be able to ask for it.
    ("Home", 0x24),
    ("Insert", 0x2D),
    ("End", 0x23),
    ("Delete", 0x2E),
    ("Page Up", 0x21),
    ("Page Down", 0x22),
    ("Backspace", 0x08),
    ("F9", 0x78),
    ("F10", 0x79),
    ("F11", 0x7A),
    ("F12", 0x7B),
    // Two more that full-size and compact boards both tend to keep, for a
    // keyboard with no Home, Insert or navigation cluster at all (#214).
    ("Pause", 0x13),
    ("Scroll Lock", 0x91),
];

/// What to tell the person to press, given what they chose.
///
/// Every "press Home" and "press Insert" in the install instructions and
/// the diagnosis goes through here. The video player's own ReShade is not
/// written with this key and keeps Home. A person who rebound the key
/// because their keyboard has neither (#88) must not then be told to press
/// one of them.
pub fn overlay_key_name(default: &str) -> R<String> {
    let v = prefs::get("overlay_key", J::Null)?;
    let v = if v.truthy() { v } else { J::Int(PyInt::zero()) };
    // FIXED (reshade-key): an overlay_key of Infinity/1e400 is no key
    // (core/ raised OverflowError out of every "press ..." text), and a
    // code outside a virtual key's 1-254 is the route's own key too:
    // set_overlay_key writes nothing for it, so "0x-5" named a key that
    // was never bound.
    let vk = match v.to_int() {
        Ok(i) if vk_ok(&i) => i,
        _ => PyInt::zero(),
    };
    // ROUTE_DEFAULT means "write nothing", and it is stored as 0. A hand
    // edited settings file can still carry the code itself, and the caller
    // knows which key its own route opens on, so it is the same answer.
    if vk.is_zero() {
        return Ok(default.to_string());
    }
    for (name, code) in OVERLAY_KEYS {
        if vk.cmp_i64(*code) == std::cmp::Ordering::Equal {
            return Ok((*name).to_string());
        }
    }
    Ok(format!("0x{}", vk.fmt_02x()))
}

/// overlay_key_name(default) with the exception as Python words it.
#[allow(clippy::result_large_err)] // PyErr is a whole Python exception
pub fn overlay_key_name_py(default: &str) -> dlss5_core::py::err::PyResult<String> {
    overlay_key_name(default).map_err(|c| {
        let msg = if c == "OverflowError" { "cannot convert float infinity to integer" } else { "" };
        dlss5_core::py::err::PyErr::new(c, msg)
    })
}

/// This module's errors carry the class only: an OSError's text (what an
/// install's message prints) is recovered by opening the file it writes
/// for append, which changes nothing.
#[allow(clippy::result_large_err)]
pub fn py_err<T>(r: R<T>, file: &str) -> dlss5_core::py::err::PyResult<T> {
    use dlss5_core::py::err::PyErr;
    r.map_err(|c| {
        if dlss5_core::py::err::subclass(c, "OSError") {
            if let Err(e) = std::fs::OpenOptions::new().append(true).open(file) {
                let pe = dlss5_core::py::fs::crt_err(&e, file);
                if pe.isa(c) || pe.cls == c {
                    return pe;
                }
            }
        }
        PyErr::new(c, "")
    })
}


/// Bind ReShade's overlay to `vk`. The three zeros are ctrl/shift/alt.
/// FIXED (reshade-key): a code a virtual key can be (1-254); anything else
/// is not bound, so the route's own key stays.
fn vk_ok(i: &PyInt) -> bool {
    i.cmp_i64(1) != std::cmp::Ordering::Less && i.cmp_i64(0xFE) != std::cmp::Ordering::Greater
}

pub fn set_overlay_key(game_dir: &Path, vk: i64) -> R<()> {
    // FIXED (reshade-key): a negative or too-large code is not written
    // (core/ wrote "-5,0,0,0", a binding ReShade cannot open on).
    if vk == 0 || !(1..=0xFE).contains(&vk) {
        return Ok(());
    }
    let p = file_in(game_dir, "ReShade.ini");
    if !pyos::is_file(&p) {
        return Ok(()); // nothing to edit; the install writes it before this
    }
    let mut ini = Ini::load(&p);
    if ini.sections.len() == 1 && ini.sections[0].1.is_empty() {
        // Load swallows an OSError and hands back an empty Ini (one root
        // section, no keys). Saving that would replace every ReShade
        // setting the person has with a single key.
        return Err("OSError");
    }
    ini.set("INPUT", "KeyOverlay", &format!("{vk},0,0,0"));
    ini.save(&p)
}

// The sections of ReShade.ini that hold what the user set up by hand in the
// overlay: key bindings, overlay behaviour (tutorial done, fps counter, font
// size), the theme. ReShade keeps them per game, so every fresh install used
// to start from scratch - Home key tutorial and all.
pub const CARRY_SECTIONS: [&str; 3] = ["INPUT", "OVERLAY", "STYLE"];

/// Seed this game's ReShade.ini with the user's settings from another.
///
/// The source is the most recently modified ReShade.ini among `others` that
/// carries any of the sections above. Only keys this file does not have yet
/// are copied - nothing the user set here is overruled. Returns the source
/// used, or None.
pub fn carry_over(game_dir: &Path, others: &[String]) -> R<Option<String>> {
    let p = file_in(game_dir, "ReShade.ini");
    let mut cands: Vec<(f64, String)> = Vec::new();
    for d in others {
        let d = pypath::pathlib_str(d);
        let (Ok(a), Ok(b)) = (pypath::resolve(&d), pypath::resolve(&game_dir.to_string_lossy())) else {
            continue;
        };
        if a.to_lowercase() == b.to_lowercase() {
            continue;
        }
        let src = pjoin(&d, "ReShade.ini");
        if pyos::is_file(Path::new(&src)) {
            match pyos::mtime(Path::new(&src)) {
                Ok(t) => cands.push((t, src)),
                Err(_) => continue,
            }
        }
    }
    // sorted(..., reverse=True): newest first, then the path, WindowsPath
    // order; equal entries keep their order
    cands.sort_by(|a, b| {
        b.0.partial_cmp(&a.0)
            .unwrap_or(std::cmp::Ordering::Equal)
            .then_with(|| pypath::path_key(&b.1).cmp(&pypath::path_key(&a.1)))
    });
    for (_, src) in cands {
        let theirs = Ini::load(Path::new(&src));
        let pairs: Vec<(String, String, String)> = theirs
            .sections
            .iter()
            .filter(|(sec, _)| CARRY_SECTIONS.contains(&sec.to_uppercase().as_str()))
            .flat_map(|(sec, kv)| kv.iter().map(move |(k, v)| (sec.clone(), k.clone(), v.clone())))
            .collect();
        if pairs.is_empty() {
            continue;
        }
        let mut mine = Ini::load(&p);
        for (sec, k, v) in &pairs {
            mine.set_default(sec, k, v);
        }
        mine.save(&p)?;
        return Ok(Some(src));
    }
    Ok(None)
}

/// For the host64\ folder: load add-ons only, no shaders.
pub fn write_addon_only_ini(dir: &Path) -> R<()> {
    let p = file_in(dir, "ReShade.ini");
    let mut ini = Ini::load(&p);
    ini.set_default("ADDON", "AddonPath", ".\\");
    ini.save(&p)
}

/// Search paths and add-on loading, but no technique in any preset.
///
/// For an add-on that schedules its own shaders (standalone-dlssnr renders
/// vort_MotionEffects and DLSS5_AIO_Feed inside its Present callback):
/// ReShade only has to be able to FIND them. Listing them in the preset as
/// well would run both a second time in the ordinary effect pass.
pub fn write_shader_paths(game_dir: &Path) -> R<()> {
    let p = file_in(game_dir, "ReShade.ini");
    let mut ini = Ini::load(&p);
    ini.set_default("GENERAL", "EffectSearchPaths", ".\\reshade-shaders\\Shaders\\**");
    ini.set_default("GENERAL", "TextureSearchPaths", ".\\reshade-shaders\\Textures\\**");
    ini.set_default("GENERAL", "PresetPath", ".\\ReShadePreset.ini");
    ini.set_default("ADDON", "AddonPath", ".\\");
    ini.save(&p)
}

// Where the DLSS 5 add-on keeps its own switches. ReShade gives an add-on
// config_get/set_config_value, and they land in ReShade.ini under a section
// of the add-on's choosing - this is the DLSS 5 one, confirmed three ways:
// a real ReShade.ini beside DEATHLOOP on the owner's machine carries
// [RenoDX.DLSS5] NeuralUplift=1, the feeder and the bridge both read that
// section out of the file themselves ("DLSS 5 add-on settings, read from
// ReShade.ini"), and the same names are in their binaries.
pub const ADDON_SECTION: &str = "RenoDX.DLSS5";
pub const ADDON_SWITCH: &str = "NeuralUplift";

/// {"switch": "1"|"0"|None, "keys": {...}, "overlay_seen": bool}
#[derive(Clone, Debug, PartialEq)]
pub struct AddonState {
    pub switch: Option<String>,
    /// dict order: first occurrence of a key, last value written to it
    pub keys: Vec<(String, String)>,
    pub overlay_seen: bool,
}

/// What the DLSS 5 add-on has written about itself, or None ({}).
///
/// The diagnosis used to end "open the overlay and read the status", which
/// is the question handed back to the person who asked it. The status is
/// in a file, on their disk, next to the game. None means there is no
/// ReShade.ini to read - not that anything is off.
pub fn addon_state(game_dir: &Path) -> Option<AddonState> {
    let p = file_in(game_dir, "ReShade.ini");
    if !pyos::is_file(&p) {
        return None;
    }
    let ini = Ini::load(&p);
    let mut keys: Vec<(String, String)> = Vec::new();
    let la = lower(ADDON_SECTION);
    if let Some((_, kv)) = ini.sections.iter().find(|(n, _)| lower(n) == la) {
        for (k, v) in kv {
            match keys.iter_mut().find(|(x, _)| x == k) {
                Some(e) => e.1 = v.clone(),
                None => keys.push((k.clone(), v.clone())),
            }
        }
    }
    let mut seen = String::new();
    if let Some((_, kv)) = ini.sections.iter().find(|(n, _)| n.to_uppercase() == "ADDON") {
        seen = kv.iter().find(|(k, _)| lower(k) == "overlaycollapsed").map(|(_, v)| v.clone()).unwrap_or_default();
    }
    let ls = lower(ADDON_SWITCH);
    let switch = keys.iter().find(|(k, _)| lower(k) == ls).map(|(_, v)| v.clone());
    Some(AddonState { switch, keys, overlay_seen: !seen.is_empty() })
}

/// Ask the DLSS 5 add-on for the neural pass, in its own section.
///
/// Its default is on, so this matters for one case and it is the silent
/// one: somebody who switched it off in the overlay once. ReShade.ini keeps
/// that per game forever, and an install that says "set up" over it is the
/// quiet failure this project keeps chasing.
///
/// Only when the key is absent - a deliberate off is not overruled, and the
/// diagnosis reads the same key back and says which it is. True when the
/// file was written.
pub fn enable_dlss5_addon(game_dir: &Path) -> R<bool> {
    let p = file_in(game_dir, "ReShade.ini");
    let mut ini = Ini::load(&p);
    let (la, ls) = (lower(ADDON_SECTION), lower(ADDON_SWITCH));
    if let Some((_, kv)) = ini.sections.iter().find(|(n, _)| lower(n) == la) {
        if kv.iter().any(|(k, _)| lower(k) == ls) {
            return Ok(false); // their choice, whichever way it went
        }
    }
    ini.set_default(ADDON_SECTION, ADDON_SWITCH, "1");
    ini.save(&p)?;
    Ok(true)
}

// Games that close themselves when the add-on hooks neural rendering at
// start, and run fine when it is switched on from the overlay afterwards
// (#808, #886: Mafia II: Definitive Edition, two launches, same fix by hand).
// The add-on's own key for "hook nothing yet" is DirectNeuralRenderingHookStage=0.
pub const START_OFF_EXES: &[&str] = &["mafia ii definitive edition.exe"];

pub fn starts_off(exe_name: &str) -> bool {
    START_OFF_EXES.contains(&lower(dlss5_core::py::strip(exe_name)).as_str())
}

/// The hook stage of ShortFuse's renodx-dlss add-on, for the games that
/// need it held.
///
/// The add-on starts neural rendering by itself: the renodx route worked
/// 40 of 49 times while the key this used to write (NeuralRenderingEnabled)
/// was read by no build at all (_research/AYAR-DENETIMI.md row 36). A stage
/// written for every game would override the add-on's own per-game default,
/// and #886 shows a non-zero stage at start closes Mafia II. So only a game
/// in START_OFF_EXES gets DirectNeuralRenderingHookStage=0 under
/// [RENODX-DLSS], and the overlay switches it on. Returns "set" when 0 was
/// written, "kept" when a stage was already there (it is left alone), ""
/// for every other game - whose ReShade.ini is not touched.
pub fn enable_renodx_dlss_nr(game_dir: &Path, exe_name: &str) -> R<String> {
    if !starts_off(exe_name) {
        return Ok(String::new());
    }
    let p = file_in(game_dir, "ReShade.ini");
    let mut ini = Ini::load(&p);
    let held = match ini.get(SF_SECTION, SF_HOOK_KEY) {
        Some(v) if !v.is_empty() => "kept",
        _ => "set",
    };
    ini.set_default(SF_SECTION, SF_HOOK_KEY, "0");
    ini.save(&p)?;
    Ok(held.to_string())
}

// renodx-dlss SF keeps its settings under this section of ReShade.ini; the
// stage key is its own "hook nothing yet" at 0.
pub const SF_SECTION: &str = "RENODX-DLSS";
pub const SF_HOOK_KEY: &str = "DirectNeuralRenderingHookStage";

// 3.0, "test without DLSS": each add-on's own off switch - the one it reads,
// so the loader and ReShade still go in and only the neural pass stays off.
// renodx-dlss5 (native, bridge, feeder): [RenoDX.DLSS5] NeuralUplift=0;
// renodx-dlss SF: the hook stage at 0; GITC-Uplift: [Uplift] StartEnabled
// with any value but 1 starts every session with NR off.
pub const NR_SWITCHES: [(&str, (&str, &str)); 3] = [
    ("renodx-dlss5", ("RenoDX.DLSS5", "NeuralUplift")),
    ("renodx-sf", (SF_SECTION, SF_HOOK_KEY)),
    ("uplift", ("Uplift", "StartEnabled")),
];

/// Force one add-on's own NR switch, whatever is there; the line for the log.
///
/// Off writes the off value. On is for the install after one that switched
/// it off: NeuralUplift=1 and StartEnabled=1 go back, and the SF stage is
/// taken out so the add-on's own default applies again - except on a game in
/// START_OFF_EXES, which keeps its 0. An unknown add-on is Err("KeyError").
pub fn set_nr_switch(game_dir: &Path, addon: &str, on: bool, exe_name: &str) -> R<String> {
    let (sec, key) = match NR_SWITCHES.iter().find(|(a, _)| *a == addon) {
        Some((_, sk)) => *sk,
        None => return Err("KeyError"),
    };
    let p = file_in(game_dir, "ReShade.ini");
    let mut ini = Ini::load(&p);
    let line;
    if addon == "renodx-sf" && on && !starts_off(exe_name) {
        let (ls, lk) = (lower(sec), lower(key));
        for (name, kv) in ini.sections.iter_mut() {
            if lower(name) == ls {
                kv.retain(|(k, _)| lower(k) != lk);
            }
        }
        line = format!("[{sec}] {key} taken out (the add-on's own default)");
    } else {
        let value = if !on || addon == "renodx-sf" { "0" } else { "1" };
        ini.set(sec, key, value);
        line = format!("[{sec}] {key}={value}");
    }
    ini.save(&p)?;
    Ok(line)
}

// 3.0, the look of the pass on renodx-dlss SF: the dials its pinned build
// (26.1025.0009) reads, by the name its overlay shows. Each slider runs 0 to 1
// there ("the normalized range 0 to 1"); a value is handed in as a whole
// percent and written as 0.00-1.00, so nothing here rounds a float. Character
// Mask is a switch. GlobalToneStrength is in SF 0.51 only - the build that
// installs reads no such key, so it is not offered.
pub const LOOK_KEYS: [(&str, &str); 3] = [
    ("LocalToneStrength", "DirectNeuralRenderingLocalToneStrength"), // Tone Intensity
    ("SkinStructureStrength", "DirectNeuralRenderingSkinStructureStrength"), // Character Intensity
    ("AutoMask", "DirectNeuralRenderingAutoMask"), // Character Mask
];
pub const LOOK_SWITCHES: [&str; 1] = ["AutoMask"];

/// The text written for one look dial, or None when it is not one.
pub fn look_value(name: &str, v: &J) -> Option<String> {
    let known = LOOK_KEYS.iter().any(|(k, _)| *k == name);
    let switch = LOOK_SWITCHES.contains(&name);
    let n = match v {
        J::Int(i) if known => i,
        J::Bool(b) if switch => return Some(if *b { "1" } else { "0" }.into()),
        _ => return None,
    };
    if switch {
        return Some(if n.cmp_i64(0) == std::cmp::Ordering::Equal { "0" } else { "1" }.into());
    }
    let c = if n.cmp_i64(0) == std::cmp::Ordering::Less {
        0
    } else if n.cmp_i64(100) == std::cmp::Ordering::Greater {
        100
    } else {
        n.to_i64().unwrap_or(0)
    };
    Some(format!("{}.{:02}", c / 100, c % 100))
}

/// Write the look dials given into [RENODX-DLSS]; "Key=value" for each.
pub fn write_look(game_dir: &Path, look: &J) -> R<Vec<String>> {
    let mut out = Vec::new();
    let d = match look {
        J::Dict(d) if !d.0.is_empty() => d,
        _ => return Ok(out),
    };
    let p = file_in(game_dir, "ReShade.ini");
    let mut ini = Ini::load(&p);
    for (name, key) in LOOK_KEYS {
        let Some(v) = d.get(&J::Str(name.to_string())) else { continue };
        let Some(text) = look_value(name, v) else { continue };
        ini.set(SF_SECTION, key, &text);
        out.push(format!("{key}={text}"));
    }
    if !out.is_empty() {
        ini.save(&p)?;
    }
    Ok(out)
}

// GITC-Uplift 2.0.0 and later switch NR off at every start ("NR starts
// disabled in every session") unless [Uplift] StartEnabled=1 is in
// ReShade.ini; the add-on then writes Enabled=0 back (src/addon/
// host_common.hpp, ApplyStartEnabled). Without the key a tick in its tab
// lasts one session.
pub const UPLIFT_SECTION: &str = "Uplift";
pub const UPLIFT_START_KEY: &str = "StartEnabled";

/// [Uplift] StartEnabled=1, only when absent: a value already there was put
/// by the person and is left. "set" when written, "kept" otherwise.
pub fn enable_uplift_start(game_dir: &Path) -> R<String> {
    let p = file_in(game_dir, "ReShade.ini");
    let mut ini = Ini::load(&p);
    let held = match ini.get(UPLIFT_SECTION, UPLIFT_START_KEY) {
        Some(v) if !v.is_empty() => "kept",
        _ => "set",
    };
    if held == "set" {
        ini.set(UPLIFT_SECTION, UPLIFT_START_KEY, "1");
    }
    ini.save(&p)?;
    Ok(held.to_string())
}

/// Put the provider technique ABOVE DLSS5_Feed in the preset.
pub fn write_preset(game_dir: &Path, provider_n: i64) -> R<()> {
    let p = file_in(game_dir, "ReShadePreset.ini");
    let mut ini = Ini::load(&p);
    let tech = provider(provider_n).and_then(|x| x.2);
    let mut ours: Vec<String> = tech.map(|t| vec![t.to_string()]).unwrap_or_default();
    ours.push(FEED_TECHNIQUE.into());
    for key in ["Techniques", "TechniqueSorting"] {
        if key == "TechniqueSorting" && ini.get("", key).is_none() {
            continue;
        }
        let rest: Vec<String> =
            split_list(ini.get("", key).unwrap_or("")).into_iter().filter(|t| !ours.contains(t)).collect();
        let all: Vec<String> = ours.iter().cloned().chain(rest).collect();
        ini.set("", key, &join_list(&all));
    }
    let define = format!("DLSS5_MV_PROVIDER={provider_n}");
    let defs = ensure_define(ini.get("", "PreprocessorDefinitions").unwrap_or(""), &define);
    ini.set("", "PreprocessorDefinitions", &defs);
    // The effect's own definition wins over the global one, and feeder
    // 2.0.0's Alt+C menu writes it there ("Use the built-in vectors"). Once
    // that section exists a provider written only globally is ignored, so it
    // is set where it is read. update keeps a choice made in the menu
    // (provider_in_preset).
    if let Some(cur) = ini.get(FEED_EFFECT, "PreprocessorDefinitions").map(str::to_string) {
        ini.set(FEED_EFFECT, "PreprocessorDefinitions", &ensure_define(&cur, &define));
    }
    ini.save(&p)
}

fn provider_re() -> &'static Regex {
    static RE: OnceLock<Regex> = OnceLock::new();
    RE.get_or_init(|| {
        let s = pyint::SPACE_CLASS;
        let d = pyint::decimal_class();
        Regex::new(&format!("DLSS5_MV_PROVIDER[{s}]*=[{s}]*([{d}]+)")).unwrap()
    })
}

/// DLSS5_MV_PROVIDER as the feeder's effect will read it, or None.
/// Err("ValueError") for a number longer than int() takes.
pub fn provider_in_preset(game_dir: &Path) -> R<Option<PyInt>> {
    let ini = Ini::load(&file_in(game_dir, "ReShadePreset.ini"));
    for sec in [FEED_EFFECT, ""] {
        let raw = ini.get(sec, "PreprocessorDefinitions").unwrap_or("");
        if let Some(m) = provider_re().captures(raw) {
            return PyInt::parse_str(&m[1]).map(Some);
        }
    }
    Ok(None)
}

/// Take our techniques out of the preset, leaving the user's alone.
///
/// Only rewrites the file when one of ours is actually in it. Parsing and
/// re-dumping an untouched preset would reformat somebody's own file for no
/// reason - and on the native, bridge and OptiScaler routes we never put
/// anything in it to begin with.
///
/// `provider` is the one the install recorded: only that provider's
/// technique is ours. VORT in particular is a shader people run for their
/// own effects; stripping it from a preset the tool never put it in broke
/// those (review, 1.7.0). With no record (an old manifest) the LumeniteFX
/// techniques are assumed, as every release before 1.7.0 did.
pub fn remove_our_techniques(game_dir: &Path, provider_n: Option<i64>) -> R<()> {
    let p = file_in(game_dir, "ReShadePreset.ini");
    if !pyos::is_file(&p) {
        return Ok(());
    }
    let mut ours: Vec<&str> = vec![FEED_TECHNIQUE, FEED_EXTRA[0], FEED_EXTRA[1]];
    match provider_n.and_then(provider) {
        // A provider with no technique (0, 1, built-in 5) owns none: LumeniteFX
        // techniques in such a preset are the person's own, and the old else
        // branch stripped them (2.1.1).
        Some(pr) => ours.extend(pr.2),
        None => match provider_n.and_then(|n| RETIRED.iter().find(|r| r.0 == n)) {
            Some(r) => ours.push(r.1),
            None => {
                ours.extend(provider(3).and_then(|x| x.2));
                ours.extend(RETIRED.iter().map(|r| r.1));
            }
        },
    }
    // the highlight-protect pass is ours on every route that wrote it (3.0)
    ours.extend([HP_TECHNIQUE, HP_BEFORE]);
    let mut ini = Ini::load(&p);
    let mut changed = false;
    for key in ["Techniques", "TechniqueSorting"] {
        let Some(raw) = ini.get("", key).map(str::to_string) else { continue };
        let all = split_list(&raw);
        let kept: Vec<String> = all.iter().filter(|t| !ours.contains(&t.as_str())).cloned().collect();
        if kept.len() != all.len() {
            ini.set("", key, &join_list(&kept));
            changed = true;
        }
    }
    if changed {
        ini.save(&p)?;
    }
    Ok(())
}

// 3.0, the Look panel's second half: our own DLSS5_HighlightProtect.fx
// (src/shaders, MIT) soft-clips the highlights the neural pass blows out.
// Off by default - its techniques are in the list only once switched on.
// On the feeder route _Before sits right above DLSS5_Feed (the frame before
// the pass) and the protect pass right below DLSS5_Feed and its own extra
// techniques: the add-on runs NR right after DLSS5_Feed, and everything
// below it is applied to the neural output. Anywhere else (the bridge runs
// NR inside the game's frame, before every effect) the protect pass goes
// last, with no _Before and HP_UseBefore=0.
pub const HP_EFFECT: &str = "DLSS5_HighlightProtect.fx";
pub const HP_TECHNIQUE: &str = "DLSS5_HighlightProtect@DLSS5_HighlightProtect.fx";
pub const HP_BEFORE: &str = "DLSS5_HighlightProtect_Before@DLSS5_HighlightProtect.fx";
pub const HP_DIALS: [(&str, &str); 2] = [("strength", "HP_Strength"), ("threshold", "HP_Threshold")];
pub const HP_USE_BEFORE: &str = "HP_UseBefore";
/// whole percents, as the shader's own slider ranges
pub const HP_RANGES: [(&str, i64, i64); 2] = [("strength", 0, 100), ("threshold", 50, 98)];

/// A dial handed in as a whole percent, written as 0.00-1.00 inside its
/// slider's range; None when it is not one.
pub fn hp_value(name: &str, v: &J) -> Option<String> {
    let (_, lo, hi) = HP_RANGES.iter().find(|r| r.0 == name)?;
    let J::Int(n) = v else { return None };
    let c = if n.cmp_i64(*lo) == std::cmp::Ordering::Less {
        *lo
    } else if n.cmp_i64(*hi) == std::cmp::Ordering::Greater {
        *hi
    } else {
        n.to_i64().unwrap_or(*lo)
    };
    Some(format!("{}.{:02}", c / 100, c % 100))
}

/// A technique list with the two highlight-protect techniques placed (on)
/// or taken out (off); every other entry keeps its order.
pub fn highlight_protect_order(items: &[String], on: bool) -> Vec<String> {
    let mut rest: Vec<String> = items.iter().filter(|t| *t != HP_TECHNIQUE && *t != HP_BEFORE).cloned().collect();
    if !on {
        return rest;
    }
    if let Some(i) = rest.iter().position(|t| t == FEED_TECHNIQUE) {
        rest.insert(i, HP_BEFORE.to_string());
        let last = rest
            .iter()
            .enumerate()
            .filter(|(_, t)| *t == FEED_TECHNIQUE || FEED_EXTRA.contains(&t.as_str()))
            .map(|(j, _)| j)
            .max()
            .unwrap_or(i);
        rest.insert(last + 1, HP_TECHNIQUE.to_string());
        return rest;
    }
    rest.push(HP_TECHNIQUE.to_string());
    rest
}

/// Switch DLSS5_HighlightProtect on or off in ReShadePreset.ini, and on
/// write the dials given (whole percents: strength 0-100, threshold 50-98)
/// and HP_UseBefore for the route the list shows. A line per change;
/// nothing written (and [] back) when there was nothing to change.
pub fn write_highlight_protect(game_dir: &Path, on: bool, dials: &J) -> R<Vec<String>> {
    let p = file_in(game_dir, "ReShadePreset.ini");
    if !on && !pyos::is_file(&p) {
        return Ok(Vec::new());
    }
    let mut ini = Ini::load(&p);
    let mut out: Vec<String> = Vec::new();
    for key in ["Techniques", "TechniqueSorting"] {
        let raw = ini.get("", key).map(str::to_string);
        if raw.is_none() && (key == "TechniqueSorting" || !on) {
            continue;
        }
        let items = split_list(raw.as_deref().unwrap_or(""));
        let new = highlight_protect_order(&items, on);
        if new != items {
            ini.set("", key, &join_list(&new));
            out.push(format!("{key}: DLSS5_HighlightProtect {}", if on { "on" } else { "off" }));
        }
    }
    if on {
        let feeder = split_list(ini.get("", "Techniques").unwrap_or("")).iter().any(|t| t == FEED_TECHNIQUE);
        let mut want: Vec<(&str, String)> = vec![(HP_USE_BEFORE, if feeder { "1" } else { "0" }.to_string())];
        if let J::Dict(d) = dials {
            for (name, key) in HP_DIALS {
                if let Some(text) = d.get(&J::Str(name.to_string())).and_then(|v| hp_value(name, v)) {
                    want.push((key, text));
                }
            }
        }
        for (key, text) in want {
            if ini.get(HP_EFFECT, key) != Some(text.as_str()) {
                ini.set(HP_EFFECT, key, &text);
                out.push(format!("{key}={text}"));
            }
        }
    }
    if !out.is_empty() {
        ini.save(&p)?;
    }
    Ok(out)
}
