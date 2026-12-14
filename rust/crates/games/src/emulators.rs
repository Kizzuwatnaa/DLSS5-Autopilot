//! Emulator support: a port of core/emulators.py.
//!
//! Emulators do not appear in Steam/Epic/GOG libraries, so they are searched
//! for separately. Once ReShade is loaded an emulator is just another
//! D3D11/D3D12/Vulkan/OpenGL application. The backend edits below switch an
//! emulator to Direct3D straight in its config file, one line, never
//! re-serialised: the person's other settings come back byte for byte.

use std::collections::HashSet;
use std::sync::OnceLock;

use dlss5_core::py::chars::{decimal_class, SPACE_CLASS};
use dlss5_core::winreg::RegVal;
use regex::Regex;

use crate::hooks::{self, Hive};
use dlss5_core::py::err::PyResult as Res;
use dlss5_core::py::{fs as pyfs, path as pp, text as pytext};

#[derive(Debug, PartialEq, Eq)]
pub struct Profile {
    pub key: &'static str,
    pub name: &'static str,
    pub system: &'static str,
    pub exes: &'static [&'static str],
    /// Can this emulator present through D3D11/D3D12?
    pub d3d: bool,
    pub renderer_hint: &'static str,
    pub note: &'static str,
}

const fn pr(
    key: &'static str,
    name: &'static str,
    system: &'static str,
    exes: &'static [&'static str],
    d3d: bool,
    renderer_hint: &'static str,
    note: &'static str,
) -> Profile {
    Profile { key, name, system, exes, d3d, renderer_hint, note }
}

pub static PROFILES: &[Profile] = &[
    pr("duckstation", "DuckStation", "PlayStation 1",
       &["duckstation-qt-x64.exe", "duckstation-nogui-x64.exe", "duckstation.exe"], true,
       "Settings -> Graphics -> Renderer = Direct3D 11 (or 12)",
       "Raise the internal resolution scale to 2x-4x so DLAA has detail to work with."),
    pr("pcsx2", "PCSX2", "PlayStation 2",
       &["pcsx2-qt.exe", "pcsx2x64.exe", "pcsx2x64-avx2.exe", "pcsx2.exe"], true,
       "Settings -> Graphics -> Renderer = Direct3D 11 (or 12)",
       "An upscale multiplier of 2x or more is recommended."),
    pr("dolphin", "Dolphin", "GameCube / Wii", &["Dolphin.exe", "DolphinQt.exe"], true,
       "Graphics -> Backend = Direct3D 11 (or 12)", ""),
    pr("ppsspp", "PPSSPP", "PSP", &["PPSSPPWindows64.exe", "PPSSPPWindows.exe"], true,
       "Settings -> Graphics -> Backend = Direct3D 11", ""),
    pr("xenia", "Xenia", "Xbox 360", &["xenia.exe", "xenia_canary.exe"], true,
       "D3D12 is the default backend", ""),
    pr("cemu", "Cemu", "Wii U", &["Cemu.exe"], false,
       "Cemu offers Vulkan/OpenGL - set Vulkan (beta path)",
       "Vulkan goes through ReShade's layer registration; OpenGL installs as opengl32.dll and is the least reliable."),
    pr("rpcs3", "RPCS3", "PlayStation 3", &["rpcs3.exe"], false,
       "RPCS3 offers Vulkan/OpenGL - set Vulkan (beta path)", ""),
    pr("ryujinx", "Ryujinx", "Switch", &["Ryujinx.exe", "Ryujinx.Ava.exe", "Ryujinx.Headless.SDL2.exe"], false,
       "Vulkan/OpenGL only - set Vulkan (beta path)", ""),
    pr("yuzu", "yuzu / suyu / Eden / Citron", "Switch",
       &["yuzu.exe", "suyu.exe", "eden.exe", "citron.exe", "sudachi.exe"], false,
       "Vulkan/OpenGL only - set Vulkan (beta path)", ""),
    pr("shadps4", "shadPS4", "PlayStation 4", &["shadPS4.exe", "shadps4.exe"], false,
       "Vulkan only (beta path)", ""),
    pr("azahar", "Azahar / Citra / Lime3DS", "3DS", &["azahar.exe", "citra.exe", "citra-qt.exe", "lime3ds.exe"], false,
       "Vulkan/OpenGL - set Vulkan (beta path)", ""),
    pr("melonds", "melonDS", "DS", &["melonDS.exe"], false, "OpenGL only - the least reliable path", ""),
    pr("flycast", "Flycast", "Dreamcast", &["flycast.exe"], true, "Set the renderer to DirectX 11", ""),
    pr("xemu", "xemu", "Xbox", &["xemu.exe"], false, "Vulkan/OpenGL - set Vulkan (beta path)", ""),
    pr("vita3k", "Vita3K", "PS Vita", &["Vita3K.exe"], false, "Vulkan/OpenGL - set Vulkan (beta path)", ""),
    pr("retroarch", "RetroArch", "multi-system", &["retroarch.exe"], true, "Set the video driver to d3d11 or d3d12", ""),
    pr("mgba", "mGBA", "Game Boy Advance", &["mGBA.exe"], false, "OpenGL only - the least reliable path", ""),
    pr("snes9x", "Snes9x", "SNES", &["snes9x-x64.exe", "snes9x.exe"], true, "Set the output method to Direct3D", ""),
    pr("play", "Play!", "PlayStation 2", &["Play.exe"], false, "Vulkan/OpenGL - set Vulkan (beta path)", ""),
];

/// _BY_EXE.get(name.lower()); a later profile naming the same exe wins, as
/// the dict comprehension lets it.
fn by_exe(name: &str) -> Option<&'static Profile> {
    let low = name.to_lowercase();
    PROFILES.iter().rev().find(|p| p.exes.iter().any(|e| e.to_lowercase() == low))
}

pub fn by_key(key: &str) -> Option<&'static Profile> {
    PROFILES.iter().find(|p| p.key == key)
}

pub fn profile_for(exe: &str) -> Option<&'static Profile> {
    by_exe(&pp::name(exe))
}

fn env(v: &str) -> Option<String> {
    std::env::var(v).ok()
}

pub fn search_roots() -> Vec<String> {
    let mut roots: Vec<String> = Vec::new();
    for v in ["ProgramFiles", "ProgramFiles(x86)", "LOCALAPPDATA", "APPDATA"] {
        if let Some(d) = env(v) {
            if !d.is_empty() && pyfs::isdir_quiet(&pp::pathlib_str(&d)) {
                roots.push(pp::pathlib_str(&d));
            }
        }
    }
    let home = dlss5_core::py::path::home().to_string_lossy().into_owned();
    for n in ["Desktop", "Downloads", "Documents"] {
        roots.push(pp::pjoin(&home, n));
    }
    for drive in "CDEFGH".chars() {
        let base = hooks::fixed(&format!("{drive}:/"));
        if !pyfs::isdir_quiet(&base) {
            continue;
        }
        for name in ["Emulators", "Emulator", "Games", "Emu", "RetroArch", "PS2", "PS1", "Emulation", "Roms",
                     "Apps", "Programs", "Oyunlar", "Tools", "Portable", "EmuDeck", "Emulators_Portable", "LaunchBox"] {
            let d = pp::pjoin(&base, name);
            if pyfs::isdir_quiet(&d) {
                roots.push(d);
            }
        }
        // People also unpack an emulator straight to D:\PCSX2. Searching the
        // drive root itself catches that; the walk below is depth-limited.
        if drive != 'C' {
            roots.push(base);
        }
    }
    // Several emulators ship on Steam (RetroArch, DuckStation, Dolphin), and
    // a Steam library is rarely in any of the folders above.
    let steam = (|| -> Res<()> {
        if let Some(st) = crate::games::steam_root()? {
            for lib in crate::games::steam_libraries(&st)? {
                let common = pp::pjoin(&pp::pjoin(&lib, "steamapps"), "common");
                if pyfs::is_dir(&common)? {
                    roots.push(common);
                }
            }
        }
        Ok(())
    })();
    let _ = steam;
    let mut seen: HashSet<String> = HashSet::new();
    let mut out = Vec::new();
    for r in roots {
        if !pyfs::isdir_quiet(&r) {
            continue;
        }
        let Ok(rp) = pyfs::resolve(&r) else { continue };
        if seen.insert(pp::key(&rp)) {
            out.push(r);
        }
    }
    out
}

/// Emulator install paths from the Add/Remove Programs entries.
#[cfg(windows)]
pub fn registry_locations() -> Res<Vec<String>> {
    let mut out = Vec::new();
    let names: Vec<String> = PROFILES.iter().map(|p| p.name.to_lowercase()).collect();
    for (h, key) in [
        (Hive::Lm, r"SOFTWARE\Microsoft\Windows\CurrentVersion\Uninstall"),
        (Hive::Lm, r"SOFTWARE\WOW6432Node\Microsoft\Windows\CurrentVersion\Uninstall"),
        (Hive::Cu, r"SOFTWARE\Microsoft\Windows\CurrentVersion\Uninstall"),
    ] {
        let Ok(root) = hooks::open_root(h, key) else { continue };
        for sub in hooks::subkeys(&root) {
            let Ok(k) = hooks::open_sub(&root, &sub) else { continue };
            let Some(dn) = hooks::value(&k, "DisplayName") else { continue };
            let dn = dn.py_str().to_lowercase();
            if !names.iter().any(|n| dn.contains(n.as_str())) {
                continue;
            }
            let Some(loc) = hooks::value(&k, "InstallLocation") else { continue };
            // FIXED (games-path): an InstallLocation that is not an absolute
            // str is skipped; core/ raised TypeError on a non-str and lost
            // every location, and read a relative one against the cwd.
            let loc = match loc {
                RegVal::Sz(s) if pp::isabs(&s) => s,
                _ => continue,
            };
            match pyfs::is_dir(&pp::pathlib_str(&loc)) {
                Ok(true) => out.push(pp::pathlib_str(&loc)),
                Ok(false) | Err(_) => continue,
            }
        }
    }
    Ok(out)
}

#[cfg(not(windows))]
pub fn registry_locations() -> Res<Vec<String>> {
    Ok(Vec::new())
}

/// (profile, exe) pairs for known emulator executables.
pub fn scan(progress: Option<&dyn Fn(&str)>) -> Res<Vec<(&'static Profile, String)>> {
    let mut found: Vec<(String, &'static Profile, String)> = Vec::new();
    let mut consider = |f: &str| {
        if let Some(p) = by_exe(&pp::name(f)) {
            if let Ok(r) = pyfs::resolve(f) {
                let k = pp::key(&r);
                if !found.iter().any(|(x, _, _)| *x == k) {
                    found.push((k, p, f.to_string()));
                }
            }
        }
    };
    let mut roots = registry_locations()?;
    roots.extend(search_roots());
    for r in &roots {
        if let Some(cb) = progress {
            cb(&format!("Looking for emulators: {r}"));
        }
        // Search the root and two levels below it
        for f in pyfs::glob(r, "*.exe") {
            consider(&f);
        }
        let Ok(subs) = pyfs::iterdir(r) else { continue };
        for sub in subs {
            match pyfs::is_dir(&sub) {
                Err(_) => break,
                Ok(false) => continue,
                Ok(true) => {}
            }
            if pp::name(&sub).starts_with('.') {
                continue;
            }
            for f in pyfs::glob(&sub, "*.exe") {
                consider(&f);
            }
            let Ok(subs2) = pyfs::iterdir(&sub) else { continue };
            for sub2 in subs2 {
                match pyfs::is_dir(&sub2) {
                    Err(_) => break,
                    Ok(false) => continue,
                    Ok(true) => {}
                }
                if pp::name(&sub2).starts_with('.') {
                    continue;
                }
                for f in pyfs::glob(&sub2, "*.exe") {
                    consider(&f);
                }
            }
        }
    }
    Ok(found.into_iter().map(|(_, p, f)| (p, f)).collect())
}

// ------------------------------------------------------------------ backends

pub const BACKUP_SUFFIX: &str = ".dlss5-autopilot-backup";
// Marker for a hand-written value we do not understand
const UNKNOWN: &str = "unknown";
const BOM: char = '\u{feff}';

#[derive(Clone, Copy, PartialEq, Eq)]
pub enum Fmt {
    Ini,
    Kv,
}

/// How one emulator stores its render backend.
pub struct Backend {
    pub fmt: Fmt,
    pub section: &'static str,
    pub key: &'static str,
    pub target: &'static str,
    pub target_name: &'static str,
    pub names: &'static [(&'static str, &'static str)],
    pub dxgi: &'static [&'static str],
    pub quoted: bool,
}

impl Backend {
    fn name_of(&self, raw: &str) -> Option<&'static str> {
        self.names.iter().find(|(k, _)| *k == raw).map(|(_, v)| *v)
    }
}

fn documents() -> String {
    // USERPROFILE\Documents is where every emulator here puts its user folder
    // when it is not portable; Path.home() follows the same variable.
    let base = match env("USERPROFILE") {
        Some(u) if !u.is_empty() => u,
        _ => dlss5_core::py::path::home().to_string_lossy().into_owned(),
    };
    pp::pjoin(&pp::pathlib_str(&base), "Documents")
}

fn env_dir(v: &str) -> Option<String> {
    env(v).filter(|x| !x.is_empty()).map(|x| pp::pathlib_str(&x))
}

fn j(base: &str, parts: &[&str]) -> String {
    parts.iter().fold(base.to_string(), |a, b| pp::pjoin(&a, b))
}

fn isf_raise(p: &str) -> Res<bool> {
    pyfs::is_file(p)
}

// The locate functions call is_file() on marker files the way the Python
// does; one that raises propagates, so each returns Res inside a wrapper.
fn loc_duckstation(exe: &str) -> Res<Vec<String>> {
    // core.cpp: portable.txt or settings.ini next to the exe -> the exe folder;
    // else Documents\DuckStation if it exists; else LocalAppData\DuckStation.
    let d = pp::parent(exe);
    let mut out = Vec::new();
    if isf_raise(&pp::pjoin(&d, "portable.txt"))? || isf_raise(&pp::pjoin(&d, "settings.ini"))? {
        out.push(pp::pjoin(&d, "settings.ini"));
    }
    out.push(j(&documents(), &["DuckStation", "settings.ini"]));
    if let Some(la) = env_dir("LOCALAPPDATA") {
        out.push(j(&la, &["DuckStation", "settings.ini"]));
    }
    Ok(out)
}

fn loc_pcsx2(exe: &str) -> Res<Vec<String>> {
    // Pcsx2Config.cpp: portable.ini or portable.txt next to the exe -> the
    // exe folder; else Documents\PCSX2. Settings live in "inis".
    let d = pp::parent(exe);
    let mut out = Vec::new();
    if isf_raise(&pp::pjoin(&d, "portable.ini"))? || isf_raise(&pp::pjoin(&d, "portable.txt"))? {
        out.push(j(&d, &["inis", "PCSX2.ini"]));
    }
    out.push(j(&documents(), &["PCSX2", "inis", "PCSX2.ini"]));
    Ok(out)
}

fn loc_dolphin(exe: &str) -> Res<Vec<String>> {
    // UICommon.cpp: portable.txt -> <exe>\User; else Documents\Dolphin
    // Emulator, then AppData\Roaming\Dolphin Emulator. Config\Dolphin.ini.
    let d = pp::parent(exe);
    let mut out = Vec::new();
    if isf_raise(&pp::pjoin(&d, "portable.txt"))? {
        out.push(j(&d, &["User", "Config", "Dolphin.ini"]));
    }
    out.push(j(&documents(), &["Dolphin Emulator", "Config", "Dolphin.ini"]));
    if let Some(ad) = env_dir("APPDATA") {
        out.push(j(&ad, &["Dolphin Emulator", "Config", "Dolphin.ini"]));
    }
    Ok(out)
}

fn loc_ppsspp(exe: &str) -> Res<Vec<String>> {
    // Windows/main.cpp: installed.txt next to the exe means the memstick is
    // the path written in it, or Documents\PPSSPP when empty; otherwise the
    // memstick folder sits next to the exe. ppsspp.ini is in PSP\SYSTEM.
    let d = pp::parent(exe);
    let mut roots = Vec::new();
    let inst = pp::pjoin(&d, "installed.txt");
    if isf_raise(&inst)? {
        let text = match dlss5_core::py::os::read_text_replace(std::path::Path::new(&inst)) {
            Ok(t) => dlss5_core::py::strip(&t).trim_start_matches(BOM).to_string(),
            Err(_) => String::new(),
        };
        if !text.is_empty() && pyfs::is_dir(&pp::pathlib_str(&text))? {
            roots.push(pp::pathlib_str(&text));
        }
        roots.push(pp::pjoin(&documents(), "PPSSPP"));
        roots.push(pp::pjoin(&d, "memstick"));
    } else {
        roots.push(pp::pjoin(&d, "memstick"));
        roots.push(pp::pjoin(&documents(), "PPSSPP"));
    }
    Ok(roots.iter().map(|r| j(r, &["PSP", "SYSTEM", "ppsspp.ini"])).collect())
}

fn loc_xenia(exe: &str) -> Res<Vec<String>> {
    // xenia_main.cc: portable.txt next to the exe -> the exe folder, else
    // Documents\Xenia. Canary names its file xenia-canary.config.toml.
    let mut names = ["xenia-canary.config.toml", "xenia.config.toml"];
    if !pp::name(exe).to_lowercase().contains("canary") {
        names.reverse();
    }
    let d = pp::parent(exe);
    let mut dirs = Vec::new();
    if isf_raise(&pp::pjoin(&d, "portable.txt"))? {
        dirs.push(d.clone());
    }
    dirs.push(pp::pjoin(&documents(), "Xenia"));
    Ok(dirs.iter().flat_map(|dd| names.iter().map(move |n| pp::pjoin(dd, n))).collect())
}

fn loc_retroarch(exe: &str) -> Res<Vec<String>> {
    // retroarch.cfg next to the exe (the Windows zip), else %APPDATA%\RetroArch.
    let mut out = vec![pp::pjoin(&pp::parent(exe), "retroarch.cfg")];
    if let Some(ad) = env_dir("APPDATA") {
        out.push(j(&ad, &["RetroArch", "retroarch.cfg"]));
    }
    Ok(out)
}

fn loc_rpcs3(exe: &str) -> Res<Vec<String>> {
    // RPCS3 on Windows keeps config.yml next to the exe.
    Ok(vec![pp::pjoin(&pp::parent(exe), "config.yml")])
}

fn loc_cemu(exe: &str) -> Res<Vec<String>> {
    let mut out = vec![pp::pjoin(&pp::parent(exe), "settings.xml")];
    if let Some(ad) = env_dir("APPDATA") {
        out.push(j(&ad, &["Cemu", "settings.xml"]));
    }
    Ok(out)
}

const PCSX2_NAMES: &[(&str, &str)] = &[("-1", "Automatic"), ("3", "D3D11"), ("15", "D3D12"), ("12", "OpenGL"),
                                       ("14", "Vulkan"), ("13", "Software"), ("11", "Null")];
const PPSSPP_NAMES: &[(&str, &str)] = &[("0", "OpenGL"), ("2", "D3D11"), ("3", "Vulkan")];

type Locate = fn(&str) -> Res<Vec<String>>;

struct Spec {
    b: Backend,
    loc: Locate,
}

fn backends() -> &'static [(&'static str, Spec)] {
    static B: OnceLock<Vec<(&'static str, Spec)>> = OnceLock::new();
    B.get_or_init(|| {
        let mk = |fmt, section, key, target, target_name, names, dxgi, loc: Locate, quoted| Spec {
            b: Backend { fmt, section, key, target, target_name, names, dxgi, quoted },
            loc,
        };
        vec![
            // settings.cpp: [GPU] Renderer = Automatic|D3D11|D3D12|Vulkan|OpenGL|Software
            ("duckstation", mk(Fmt::Ini, "GPU", "Renderer", "D3D12", "D3D12",
                &[("D3D11", "D3D11"), ("D3D12", "D3D12"), ("Vulkan", "Vulkan"), ("OpenGL", "OpenGL"),
                  ("Automatic", "Automatic"), ("Software", "Software")],
                &["D3D11", "D3D12"], loc_duckstation as Locate, false)),
            // Config.h GSRendererType: DX11 = 3, DX12 = 15, OGL = 12, VK = 14, Auto = -1
            ("pcsx2", mk(Fmt::Ini, "EmuCore/GS", "Renderer", "15", "D3D12", PCSX2_NAMES, &["3", "15"],
                loc_pcsx2 as Locate, false)),
            // MainSettings.cpp: [Core] GFXBackend; CONFIG_NAME "D3D" (11) / "D3D12"
            ("dolphin", mk(Fmt::Ini, "Core", "GFXBackend", "D3D12", "D3D12",
                &[("D3D", "D3D11"), ("D3D12", "D3D12"), ("Vulkan", "Vulkan"), ("OGL", "OpenGL"),
                  ("Software Renderer", "Software"), ("Null", "Null")],
                &["D3D", "D3D12"], loc_dolphin as Locate, false)),
            // Config.cpp: [Graphics] GraphicsBackend = "<n> (<NAME>)"; DIRECT3D11 = 2
            ("ppsspp", mk(Fmt::Ini, "Graphics", "GraphicsBackend", "2 (DIRECT3D11)", "D3D11", PPSSPP_NAMES,
                &["2", "2 (DIRECT3D11)", "DIRECT3D11"], loc_ppsspp as Locate, false)),
            // xenia_main.cc: DEFINE_string(gpu, "any", ..., "GPU") -> [GPU] gpu = "d3d12"
            ("xenia", mk(Fmt::Ini, "GPU", "gpu", "d3d12", "D3D12",
                &[("d3d12", "D3D12"), ("vulkan", "Vulkan"), ("any", "Automatic"), ("null", "Null")],
                &["d3d12"], loc_xenia as Locate, true)),
            // retroarch.cfg: video_driver = "d3d11". d3d11 rather than d3d12: the
            // d3d12 driver still lacks features some cores rely on.
            ("retroarch", mk(Fmt::Kv, "", "video_driver", "d3d11", "D3D11",
                &[("d3d11", "D3D11"), ("d3d12", "D3D12"), ("gl", "OpenGL"), ("glcore", "OpenGL"),
                  ("vulkan", "Vulkan"), ("d3d9", "D3D9"), ("sdl2", "SDL"), ("gdi", "GDI")],
                &["d3d11", "d3d12"], loc_retroarch as Locate, true)),
        ]
    })
}

fn spec_for(key: &str) -> Option<&'static Spec> {
    backends().iter().find(|(k, _)| *k == key).map(|(_, s)| s)
}

/// The Backend of an emulator, for callers that edit lines by hand.
pub fn backend(key: &str) -> Option<&'static Backend> {
    spec_for(key).map(|s| &s.b)
}

/// The candidate config files of an emulator, best first.
pub fn locate(key: &str, exe: &str) -> Res<Vec<String>> {
    if let Some(s) = spec_for(key) {
        return (s.loc)(exe);
    }
    match key {
        "rpcs3" => loc_rpcs3(exe),
        "cemu" => loc_cemu(exe),
        _ => Ok(Vec::new()),
    }
}

/// Make the ASCII letters Python's re.IGNORECASE folds further than Rust
/// does (i: U+0130/U+0131, k: U+212A, s: U+017F) explicit.
fn ci(lit: &str) -> String {
    let mut out = String::new();
    for c in regex::escape(lit).chars() {
        match c.to_ascii_lowercase() {
            'i' => out.push_str("[iI\\x{130}\\x{131}]"),
            'k' => out.push_str("[kK\\x{212A}]"),
            's' => out.push_str("[sS\\x{17F}]"),
            _ => out.push(c),
        }
    }
    out
}

fn key_re(key: &str) -> Regex {
    // value group stops before a trailing comment or the line ending;
    // Python's `$` also matches before a final newline, hence `\n?\z`
    let s = SPACE_CLASS;
    Regex::new(&format!(
        "(?i)^([{s}]*{k}[{s}]*=[{s}]*)(\"[^\"\\r\\n]*\"|[^\\r\\n#;]*?)([{s}]*(?:[#;][^\\r\\n]*)?)(\\r?\\n?)\\n?\\z",
        k = ci(key)
    ))
    .unwrap()
}

fn bom_strip(s: &str) -> &str {
    s.trim_start_matches(BOM)
}

pub fn is_header(line: &str, section: &str) -> bool {
    let s = dlss5_core::py::strip(bom_strip(line));
    if !(s.starts_with('[') && s.ends_with(']')) {
        return false;
    }
    let inner = if s.len() >= 2 { &s[1..s.len() - 1] } else { "" };
    dlss5_core::py::strip(inner).to_lowercase() == section.to_lowercase()
}

/// Index of the line holding the key, inside its section for INI files.
pub fn find_line(lines: &[String], spec: &Backend) -> Option<usize> {
    let rx = key_re(spec.key);
    let mut inside = spec.fmt == Fmt::Kv;
    for (i, line) in lines.iter().enumerate() {
        let stripped = dlss5_core::py::strip(bom_strip(line));
        if spec.fmt == Fmt::Ini && stripped.starts_with('[') {
            inside = is_header(line, spec.section);
            continue;
        }
        if inside && rx.is_match(line) {
            return Some(i);
        }
    }
    None
}

pub fn raw_value(lines: &[String], spec: &Backend) -> Option<String> {
    let i = find_line(lines, spec)?;
    let v = match key_re(spec.key).captures(&lines[i]) {
        Some(m) => dlss5_core::py::strip(m.get(2).map(|x| x.as_str()).unwrap_or("")).to_string(),
        None => String::new(),
    };
    Some(pytext::strip_chars(&v, &['"']).to_string())
}

fn ends_nl(s: &str) -> bool {
    s.ends_with('\n') || s.ends_with('\r')
}

/// Return new lines with the key set; the rest untouched.
pub fn set_value(lines: &[String], spec: &Backend, value: &str) -> Vec<String> {
    let nl = if lines.iter().any(|l| l.ends_with("\r\n")) { "\r\n" } else { "\n" };
    let written = if spec.quoted { format!("\"{value}\"") } else { value.to_string() };
    let mut out: Vec<String> = lines.to_vec();
    if let Some(i) = find_line(lines, spec) {
        let m = key_re(spec.key).captures(&out[i]).expect("matched once");
        let g = |n: usize| m.get(n).map(|x| x.as_str()).unwrap_or("");
        out[i] = format!("{}{}{}{}", g(1), written, g(3), g(4));
        return out;
    }
    let new_line = format!("{} = {}{}", spec.key, written, nl);
    if spec.fmt == Fmt::Kv {
        if let Some(last) = out.last_mut() {
            if !ends_nl(last) {
                last.push_str(nl);
            }
        }
        out.push(new_line);
        return out;
    }
    for jx in 0..out.len() {
        if is_header(&out[jx], spec.section) {
            if !ends_nl(&out[jx]) {
                out[jx].push_str(nl);
            }
            out.insert(jx + 1, new_line);
            return out;
        }
    }
    if let Some(last) = out.last_mut() {
        if !ends_nl(last) {
            last.push_str(nl);
        }
    }
    out.push(format!("[{}]{}", spec.section, nl));
    out.push(new_line);
    out
}

pub fn human(spec: &Backend, raw: Option<&str>) -> String {
    let Some(raw) = raw else { return UNKNOWN.into() };
    let raw = if spec.key == "GraphicsBackend" {
        // PPSSPP writes "3 (VULKAN)"; the number is what it reads back.
        raw.split(' ').next().unwrap_or("")
    } else {
        raw
    };
    if let Some(n) = spec.name_of(raw) {
        return n.into();
    }
    if let Some(n) = spec.name_of(&raw.to_lowercase()) {
        return n.into();
    }
    if raw.is_empty() {
        UNKNOWN.into()
    } else {
        raw.into()
    }
}

fn first_existing(paths: &[String]) -> Option<String> {
    paths.iter().find(|p| pyfs::is_file(p).unwrap_or(false)).cloned()
}

fn read(path: &str) -> Res<String> {
    // surrogateescape keeps any non-UTF-8 byte alive so the write-back is
    // byte-exact everywhere but the one line we change.
    Ok(pytext::decode_escape(&pyfs::read_bytes(path)?))
}

fn write(path: &str, text: &str) -> Res<()> {
    pyfs::write_bytes(path, &pytext::encode_escape(text))
}

fn ro_rx(key: &str) -> Option<(Regex, &'static [(&'static str, &'static str)])> {
    let s = SPACE_CLASS;
    match key {
        // rpcs3: system_config_types.h video_renderer = null|opengl|vulkan.
        "rpcs3" => Some((
            Regex::new(&format!("(?mi)^[{s}]*Renderer:[{s}]*([^{s}]+)")).unwrap(),
            &[("vulkan", "Vulkan"), ("opengl", "OpenGL"), ("null", "Null")],
        )),
        // cemu: CemuConfig.h GraphicAPI kOpenGL = 0, kVulkan = 1, stored as <Graphic><api>.
        "cemu" => Some((
            Regex::new(&format!("(?i)<{a}>[{s}]*([{d}]+)[{s}]*</{a}>", a = ci("api"), d = decimal_class())).unwrap(),
            &[("0", "OpenGL"), ("1", "Vulkan"), ("2", "Metal")],
        )),
        _ => None,
    }
}

/// Current render backend name (or "unknown") and the config file it came from.
pub fn backend_status(profile: &Profile, exe: &str) -> Res<(String, Option<String>)> {
    if let Some(spec) = spec_for(profile.key) {
        let Some(cfg) = first_existing(&(spec.loc)(exe)?) else { return Ok((UNKNOWN.into(), None)) };
        let lines = match read(&cfg) {
            Ok(t) => pytext::splitlines_keep(&t),
            Err(e) if e.isa("OSError") => return Ok((UNKNOWN.into(), Some(cfg))),
            Err(e) => return Err(e),
        };
        return Ok((human(&spec.b, raw_value(&lines, &spec.b).as_deref()), Some(cfg)));
    }
    if let Some((rx, names)) = ro_rx(profile.key) {
        let Some(cfg) = first_existing(&locate(profile.key, exe)?) else { return Ok((UNKNOWN.into(), None)) };
        let text = match read(&cfg) {
            Ok(t) => t,
            Err(e) if e.isa("OSError") => return Ok((UNKNOWN.into(), Some(cfg))),
            Err(e) => return Err(e),
        };
        let Some(m) = rx.captures(&text) else { return Ok((UNKNOWN.into(), Some(cfg))) };
        let v = m.get(1).unwrap().as_str();
        let low = v.to_lowercase();
        let n = names.iter().find(|(k, _)| *k == low).map(|(_, n)| n.to_string()).unwrap_or_else(|| v.to_string());
        return Ok((n, Some(cfg)));
    }
    Ok((UNKNOWN.into(), None))
}

/// Switch the emulator to its best DXGI backend and say what changed.
///
/// Safe to call again: a second run finds the DXGI value and does nothing.
/// The first real edit backs the config file up next to itself so
/// restore_backend() can put it back byte for byte.
pub fn set_backend(profile: &Profile, exe: &str) -> Res<Vec<String>> {
    let Some(spec) = spec_for(profile.key) else {
        if !profile.d3d {
            return Ok(vec![format!("{}: no DXGI backend, leave Vulkan/OpenGL ({})", profile.name, profile.renderer_hint)]);
        }
        return Ok(vec![format!("{}: set the backend by hand: {}", profile.name, profile.renderer_hint)]);
    };
    let Some(cfg) = first_existing(&(spec.loc)(exe)?) else {
        return Ok(vec![format!(
            "{}: config file not found (run the emulator once first). Set the backend by hand: {}",
            profile.name, profile.renderer_hint
        )]);
    };
    let text = match read(&cfg) {
        Ok(t) => t,
        Err(e) if e.isa("OSError") => {
            return Ok(vec![format!(
                "{}: could not read {} ({}). Set the backend by hand: {}",
                profile.name, cfg, e.msg, profile.renderer_hint
            )])
        }
        Err(e) => return Err(e),
    };
    let b = &spec.b;
    let lines = pytext::splitlines_keep(&text);
    let raw = raw_value(&lines, b);
    if let Some(r) = &raw {
        if b.dxgi.contains(&r.as_str()) || b.dxgi.contains(&r.to_lowercase().as_str()) {
            return Ok(vec![format!("{}: backend already {} in {}", profile.name, human(b, Some(r)), cfg)]);
        }
    }
    let backup = pp::with_name(&cfg, &format!("{}{}", pp::name(&cfg), BACKUP_SUFFIX));
    // FIXED (emulators-readonly): a config Windows will not let us replace
    // (read-only, hidden or system: open "wb" is refused) gets no backup
    // first. core/ copied it - attributes and all - and then the write
    // raised, so a read-only backup stayed and every later restore said
    // "could not restore". The write below still raises the same error.
    let refused = dlss5_core::fixes::attrs(std::path::Path::new(&cfg))
        .is_some_and(|a| a & (0x1 | dlss5_core::fixes::HIDDEN | dlss5_core::fixes::SYSTEM) != 0);
    if !refused && !pyfs::exists(&backup)? {
        pyfs::copy2(&cfg, &backup)?;
    }
    write(&cfg, &set_value(&lines, b, b.target).concat())?;
    let old = match &raw {
        Some(r) => human(b, Some(r)),
        None => "(not set)".into(),
    };
    let where_ = if b.section.is_empty() { b.key.to_string() } else { format!("[{}] {}", b.section, b.key) };
    Ok(vec![
        format!("{}: {}: {}: {} -> {}", profile.name, cfg, where_, old, b.target_name),
        format!("backup: {backup}"),
    ])
}

/// Undo set_backend(): the backed-up config comes back, the backup goes.
pub fn restore_backend(profile: &Profile, exe: &str) -> Res<Vec<String>> {
    let Some(spec) = spec_for(profile.key) else { return Ok(Vec::new()) };
    let mut notes = Vec::new();
    for cfg in (spec.loc)(exe)? {
        let backup = pp::with_name(&cfg, &format!("{}{}", pp::name(&cfg), BACKUP_SUFFIX));
        let r = (|| -> Res<bool> {
            if !pyfs::is_file(&backup)? {
                return Ok(false);
            }
            pyfs::copy2(&backup, &cfg)?;
            pyfs::unlink(&backup)?;
            Ok(true)
        })();
        match r {
            Ok(false) => continue,
            Ok(true) => notes.push(format!("{}: restored {} from its backup", profile.name, cfg)),
            Err(e) if e.isa("OSError") => notes.push(format!("{}: could not restore {} ({})", profile.name, cfg, e.msg)),
            Err(e) => return Err(e),
        }
    }
    if notes.is_empty() {
        notes.push(format!("{}: no backend backup to restore", profile.name));
    }
    Ok(notes)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn lines_keep_their_ends() {
        assert_eq!(pytext::splitlines_keep("a\r\nb\rc\x0bd"), vec!["a\r\n", "b\r", "c\x0b", "d"]);
        let spec = backend("retroarch").unwrap();
        let lines = pytext::splitlines_keep("video_driver = \"gl\"  # x\r\n");
        assert_eq!(raw_value(&lines, spec).as_deref(), Some("gl"));
        assert_eq!(set_value(&lines, spec, "d3d11").concat(), "video_driver = \"d3d11\"  # x\r\n");
        assert!(is_header("[GPU]", "gpu"));
    }
}
