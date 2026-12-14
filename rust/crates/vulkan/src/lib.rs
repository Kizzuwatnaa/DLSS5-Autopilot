//! core/vulkan.py: registering ReShade as an implicit Vulkan layer.
//!
//! A Vulkan game never loads dxgi.dll; ReShade reaches it as an implicit
//! layer - a JSON manifest referenced by a value under
//! HKCU\Software\Khronos\Vulkan\ImplicitLayers (DWORD 0 = active). The
//! layer is GLOBAL: once registered it loads into every Vulkan program on
//! the account, and the machine's registration into every account.
//!
//! The registry goes through dlss5-core's `winreg::store::Reg`, so the diff and the suites run on
//! a list in memory and never on the machine's own layer lists.
#![allow(clippy::result_large_err)]


use std::path::Path;

use dlss5_core::py::err::{PyErr, PyResult};
use dlss5_core::py::json::{self as pj, LoadErr, J};
use dlss5_core::py::os::{is_file, read_text_py, write_text_py};
use dlss5_core::py::path as pp;
use dlss5_core::winreg::RegVal;
pub use dlss5_core::winreg::store::{self as reg, Hive, Memory, Reg, WinReg, ALL_ACCESS, SET_VALUE, WOW64_32, WOW64_64};

pub const LAYER_KEY: &str = r"Software\Khronos\Vulkan\ImplicitLayers";
pub const LAYER_NAME: &str = "VK_LAYER_reshade";
pub const DLL: &str = "ReShade64.dll";
pub const MANIFEST: &str = "ReShade64.json";
// A 32-bit game needs the 32-bit layer; the loader picks by the manifest's
// DLL. Registered alongside the 64-bit one only when a 32-bit game asks.
pub const DLL32: &str = "ReShade32.dll";
pub const MANIFEST32: &str = "ReShade32.json";
// ...under a DIFFERENT layer name, and this is load-bearing. Both of
// ReShade's manifests call themselves VK_LAYER_reshade, and HKCU\Software is
// NOT redirected per architecture, so a 32-bit game's loader sees both of
// ours, de-duplicates implicit layers BY NAME, keeps the 64-bit one and then
// refuses it as the wrong bit-type. Nothing loads and no ReShade.log is
// written - Call of Juarez: Gunslinger (#31), Bayonetta (#2) and every other
// 32-bit game through DXVK. Its own name makes both survive.
pub const LAYER_NAME32: &str = "VK_LAYER_reshade32";

const CURRENT_VERSION: &str = r"SOFTWARE\Microsoft\Windows\CurrentVersion";

/// Where we keep our own copy of the layer files.
pub fn layer_dir() -> String {
    let base = match std::env::var_os("LOCALAPPDATA") {
        Some(v) => v.to_string_lossy().into_owned(),
        None => pp::home().to_string_lossy().into_owned(),
    };
    pp::pjoin_all(&base, &["dlss5-autopilot", "reshade-vulkan"])
}

/// The registry view a game of that architecture reads HKLM through.
///
/// HKLM\Software is redirected per architecture: a 32-bit loader reads the
/// WOW6432Node copy and never the other one, whatever this process is.
pub fn view(x64: bool) -> u32 {
    if x64 {
        WOW64_64
    } else {
        WOW64_32
    }
}

/// str(Path(s))
pub fn pstr(s: &str) -> String {
    pp::pathlib_str(s)
}

/// Path(s).name
pub fn pname(s: &str) -> String {
    pp::name(&pstr(s))
}

/// str(Path(s).parent)
pub fn pparent(s: &str) -> String {
    pp::parent(&pstr(s))
}

pub use dlss5_core::py::fs::mkdirs;

/// Path(s).is_file()
pub fn file(s: &str) -> bool {
    is_file(Path::new(&pstr(s)))
}

fn reshade_json(name: &str) -> bool {
    let l = name.to_lowercase();
    l.contains("reshade") && l.ends_with(".json")
}

/// A RegVal's truth value.
pub fn truthy(v: &RegVal) -> bool {
    match v {
        RegVal::Sz(s) => !s.is_empty(),
        RegVal::Int(n) => *n != 0,
        RegVal::Multi(m) => !m.is_empty(),
        RegVal::Bytes(b) => !b.is_empty(),
        RegVal::Null => false,
    }
}

/// json.loads(Path(p).read_text(encoding="utf8")); Err keeps the class.
pub fn load_json(p: &str) -> PyResult<J> {
    let text = read_text_py(Path::new(&pstr(p)))?;
    match pj::loads(&text) {
        Ok(v) => Ok(v),
        Err(LoadErr::Recursion) => Err(pj::recursion_err(&text)),
        Err(LoadErr::Value) => Err(PyErr::new("JSONDecodeError", "")),
    }
}

/// str(data.get(outer, {}).get(key, "")), or Err for what that raises
/// (AttributeError on a value that is not a dict).
pub fn nested_str(data: &J, outer: &str, key: &str) -> Option<String> {
    let J::Dict(d) = data else { return None };
    let inner = d.get_str(outer).cloned().unwrap_or(J::Dict(pj::Dict::new()));
    let J::Dict(i) = inner else { return None };
    Some(i.get_str(key).map(pj::py_str).unwrap_or_default())
}

/// What `except (OSError, ValueError, AttributeError, TypeError)` lets
/// through: RecursionError (a RuntimeError).
fn escapes(e: &PyErr) -> bool {
    e.cls == "RecursionError"
}

/// d.setdefault(outer, {})[key] = value (and a second key): Ok(false) for
/// AttributeError (data is no dict), Err(TypeError) for an outer value
/// that is not a dict.
pub fn set_nested(data: &mut J, outer: &str, sets: &[(&str, &str)]) -> PyResult<bool> {
    let J::Dict(d) = data else { return Ok(false) };
    if d.get_str(outer).is_none() {
        d.set(J::s(outer), J::Dict(pj::Dict::new()));
    }
    let slot = d.0.iter_mut().find(|(k, _)| matches!(k, J::Str(s) if s == outer)).map(|(_, v)| v).unwrap();
    let J::Dict(inner) = slot else {
        return Err(PyErr::new("TypeError", "object does not support item assignment"));
    };
    for (k, v) in sets {
        inner.set(J::s(k), J::s(v));
    }
    Ok(true)
}

/// Rewrite a manifest the way _place / openxr.install_layer do: catch
/// OSError, JSONDecodeError and AttributeError, let the rest escape.
///
/// FIXED (vulkan-manifest): a setup manifest that cannot be rewritten - not
/// UTF-8, nested too deep, a layer that is not an object - is left as it
/// came; core/ let UnicodeDecodeError / RecursionError / TypeError out of
/// install_layer (vulkan._place and openxr.install_layer both).
pub fn rewrite_manifest(path: &str, outer: &str, sets: &[(&str, &str)]) -> PyResult<()> {
    let Ok(mut data) = load_json(path) else { return Ok(()) };
    if !matches!(set_nested(&mut data, outer, sets), Ok(true)) {
        return Ok(());
    }
    let text = pj::dumps(&data, Some(2), true).map_err(|c| PyErr::new(c, ""))?;
    match write_text_py(Path::new(&pstr(path)), &text) {
        Err(e) if e.isa("OSError") => Ok(()),
        r => r,
    }
}

/// net.extract_one(setup_exe, member, dest)
pub fn extract(setup: &Path, member: &str, dest: &str) -> PyResult<()> {
    dlss5_net::net::extract_one(setup, member, Path::new(&pstr(dest)))
}

/// os.unlink, which refuses a read-only file (std's remove_file does not).
pub fn unlink(p: &str) -> bool {
    dlss5_core::py::fs::unlink_io(Path::new(&pstr(p))).is_ok()
}

/// os.rmdir
pub fn rmdir(p: &str) -> bool {
    dlss5_core::py::fs::rmdir_io(Path::new(&pstr(p))).is_ok()
}

/// core/vulkan.py's module state: the registry, the list's key (the diff
/// points it at a scratch key) and whether this process is elevated.
pub struct Vulkan {
    pub reg: Box<dyn Reg>,
    pub key: String,
    pub elevated: bool,
}

impl Default for Vulkan {
    fn default() -> Self {
        Vulkan { reg: Box::new(WinReg), key: LAYER_KEY.into(), elevated: dlss5_wincrash::elevated() }
    }
}

pub type Log<'a> = &'a mut dyn FnMut(String);

impl Vulkan {
    /// (hive, view) for the lists registrations() answers from.
    ///
    /// The machine's 32-bit view is left out on purpose: a foreign 32-bit
    /// ReShade layer found there would be reused instead of ours, and it
    /// calls itself VK_LAYER_reshade - the name clash above, back again.
    fn hives(&self) -> [(Hive, u32); 2] {
        [(Hive::User, 0), (Hive::Machine, view(true))]
    }

    /// Every registered ReShade layer manifest, with its registry value.
    ///
    /// 0 means active, anything else registered but DISABLED. Reusing a
    /// disabled registration is how an install could report success and
    /// still leave the game without ReShade.
    pub fn registrations(&self) -> Vec<(String, u64)> {
        let mut out = Vec::new();
        let mut seen: Vec<(String, u64)> = Vec::new();
        for (hive, v) in self.hives() {
            let Ok(values) = self.reg.read(hive, &self.key, v) else { continue };
            for (name, val) in values {
                if reshade_json(&name) {
                    let val = match val {
                        RegVal::Int(n) => n,
                        _ => 1,
                    };
                    // The same manifest may be on the per-user list and
                    // the machine's; one row per answer is enough.
                    // FIXED (vulkan-dedup): C:/a/x.json and C:\a\x.json are one
                    // file; core/ de-duplicated on the raw lower-cased name.
                    let k = (name.to_lowercase().replace('/', "\\"), val);
                    if file(&name) && !seen.contains(&k) {
                        seen.push(k);
                        out.push((pstr(&name), val));
                    }
                }
            }
        }
        out
    }

    /// An ACTIVE ReShade Vulkan layer registered by anything, if any.
    pub fn existing_registration(&self) -> Option<String> {
        self.registrations().into_iter().find(|(_, v)| *v == 0).map(|(p, _)| p)
    }

    /// An active layer this game's architecture can actually load.
    pub fn registered_for(&self, x64: bool) -> PyResult<Option<String>> {
        for (path, val) in self.registrations() {
            if val != 0 {
                continue;
            }
            let arch = manifest_x64(&path)?;
            if arch.is_none() || arch == Some(x64) {
                return Ok(Some(path));
            }
        }
        Ok(None)
    }

    pub fn is_ours(&self, path: &str) -> bool {
        let Ok(r) = pp::resolve(path) else { return false };
        let parent = pparent(&r);
        let mine = [pp::resolve(&layer_dir()), pp::resolve(&self.machine_dir())];
        let mut dirs = Vec::new();
        for m in mine {
            match m {
                Ok(d) => dirs.push(d),
                Err(_) => return false,
            }
        }
        dirs.iter().any(|d| pp::path_eq(&parent, d))
    }

    fn place(&self, setup: &Path, d: &str, dll: &str, manifest: &str) -> PyResult<String> {
        // FIXED (vulkan-in-use): a layer DLL a running Vulkan program holds
        // open is said as openxr says it; still a PermissionError, so the
        // installer's "Windows refused to write a file" path and the
        // autopilot's lock wait keep reading it (core/ raised the bare
        // error for 64-bit and "Could not register the Vulkan layer" for
        // 32-bit).
        let in_use = |e: PyErr| {
            if e.cls == "PermissionError" {
                let msg = format!(
                    "{dll} is in use by a running Vulkan or OpenXR program - close it and install again ({})",
                    e.msg
                );
                PyErr::new("PermissionError", msg).from(e)
            } else {
                e
            }
        };
        extract(setup, dll, &pp::pjoin(d, dll)).map_err(in_use)?;
        let m = pp::pjoin(d, manifest);
        extract(setup, manifest, &m).map_err(in_use)?;
        // The manifest points at the DLL relative to itself, but is
        // rewritten anyway so a moved folder cannot leave a dangling path;
        // and the 32-bit layer gets its own name (LAYER_NAME32).
        let lib = format!(".\\{dll}");
        if manifest == MANIFEST32 {
            rewrite_manifest(&m, "layer", &[("library_path", &lib), ("name", LAYER_NAME32)])?;
        } else {
            rewrite_manifest(&m, "layer", &[("library_path", &lib)])?;
        }
        Ok(m)
    }

    /// Our own 32-bit manifest, when it still shares the 64-bit one's name.
    ///
    /// Installs made before this was understood left a ReShade32.json
    /// calling itself VK_LAYER_reshade; reinstalling reused it.
    pub fn name_clash(&self) -> PyResult<Option<String>> {
        let d = layer_dir();
        let m32 = pp::pjoin(&d, MANIFEST32);
        let m64 = pp::pjoin(&d, MANIFEST);
        if !file(&m32) {
            return Ok(None);
        }
        let n32 = layer_name(&m32)?;
        if !n32.is_empty() && n32 != LAYER_NAME32 && (!file(&m64) || n32 == layer_name(&m64)?) {
            return Ok(Some(m32));
        }
        Ok(None)
    }

    fn register(&mut self, manifest: &str) -> PyResult<()> {
        let key = self.key.clone();
        self.reg.set_dword(Hive::User, &key, 0, manifest, 0)
    }

    // A program started as administrator reads NONE of the per-user
    // layers: the loader skips HKCU under a high-integrity token (#562).
    // So when this tool can write the machine's list it writes ours there
    // too - pointing at a copy under Program Files, which only an
    // administrator can replace, never the user's own folder (gate 2.0.9).

    /// Where the copy the machine's list points at is kept: Program Files
    /// as WINDOWS records it, not as the environment says (a variable of
    /// that name can be set per user).
    pub fn machine_dir(&self) -> String {
        let base = match self.reg.query(Hive::Machine, CURRENT_VERSION, view(true), "ProgramFilesDir") {
            Ok(v) if truthy(&v) => v.py_str(),
            _ => String::new(),
        };
        let base = if base.is_empty() { r"C:\Program Files".to_string() } else { base };
        pp::pjoin_all(&base, &["dlss5-autopilot", "reshade-vulkan"])
    }

    /// The machine's registry value for our manifest of that architecture.
    pub fn machine_value(&self, x64: bool) -> Option<RegVal> {
        let target = pp::pjoin(&self.machine_dir(), if x64 { MANIFEST } else { MANIFEST32 });
        self.reg.query(Hive::Machine, &self.key, view(x64), &target).ok()
    }

    fn register_machine(&mut self, manifest: &str, x64: bool) -> PyResult<()> {
        let key = self.key.clone();
        self.reg.set_dword(Hive::Machine, &key, view(x64), manifest, 0)
    }

    /// Is OUR layer for that architecture on the machine's list, active,
    /// with its files there? A value whose files are gone loads nothing.
    pub fn machine_registered(&self, x64: bool) -> bool {
        let d = self.machine_dir();
        self.machine_value(x64) == Some(RegVal::Int(0))
            && file(&pp::pjoin(&d, if x64 { MANIFEST } else { MANIFEST32 }))
            && file(&pp::pjoin(&d, if x64 { DLL } else { DLL32 }))
    }

    /// Would a game of that architecture, started as administrator, get a
    /// ReShade layer - ours or anybody's - from the machine's list?
    pub fn reaches_elevated(&self, x64: bool) -> PyResult<bool> {
        Ok(self.machine_registered(x64) || self.foreign_machine(x64)?)
    }

    /// Somebody else's active ReShade layer for that architecture on the
    /// machine's list. Where there is one, ours is NOT added beside it: the
    /// 32-bit layers carry different names, so both would load into every
    /// 32-bit Vulkan program (gate 2.0.9).
    pub fn foreign_machine(&self, x64: bool) -> PyResult<bool> {
        let Ok(values) = self.reg.read(Hive::Machine, &self.key, view(x64)) else { return Ok(false) };
        for (name, val) in values {
            if reshade_json(&name) && val == RegVal::Int(0) && file(&name) && !self.is_ours(&pstr(&name)) {
                let a = manifest_x64(&pstr(&name))?;
                if a.is_none() || a == Some(x64) {
                    return Ok(true);
                }
            }
        }
        Ok(false)
    }

    /// Extract the layer under Program Files and put THAT on the machine's
    /// list, when this process may - from ReShade's setup again, not copied
    /// out of a folder any program can write. Never the reason an install
    /// fails: without the rights it is skipped.
    pub fn for_elevated(&mut self, setup: &Path, manifest: &str, x64: bool, log: Log) -> bool {
        if !self.elevated {
            return false;
        }
        let d = self.machine_dir();
        let mname = pname(manifest);
        let r = (|| -> PyResult<()> {
            mkdirs(&d)?;
            self.place(setup, &d, if x64 { DLL } else { DLL32 }, &mname)?;
            self.register_machine(&pp::pjoin(&d, &mname), x64)
        })();
        if let Err(e) = r {
            log(format!(
                "      could not add the layer to the machine's list ({}); programs started as administrator will not get it",
                e.msg
            ));
            return false;
        }
        log(format!(
            "      also on the machine's list ({}), which is the only one a program started as administrator reads",
            pp::pjoin(&d, &mname)
        ));
        true
    }

    /// What install_layer is about to do for a game of that architecture:
    /// (the foreign layer it will reuse, or None when it registers ours;
    /// whether a copy of ours goes on the machine's list as well). The same
    /// questions in the same order as install_layer - keep the two
    /// together (gate 2.0.9).
    pub fn will_do(&self, x64: bool) -> PyResult<(Option<String>, bool)> {
        let also32 = !x64;
        let elevated = self.elevated;
        let found = self.registered_for(x64)?;
        let stale = if also32 { self.name_clash()? } else { None };
        let unreachable = !also32 && elevated && !self.reaches_elevated(true)?;
        if let Some(f) = &found {
            if !self.is_ours(f) && stale.is_none() && !unreachable {
                return Ok((found, false));
            }
        }
        let machine = elevated && (!self.foreign_machine(true)? || (also32 && !self.foreign_machine(false)?));
        Ok((None, machine))
    }

    /// Extract the layer next to our data and register it. Returns
    /// (manifest path, newly_registered); a registration from ReShade's own
    /// installer is reused untouched. `also32` adds the 32-bit layer.
    pub fn install_layer(&mut self, setup: &Path, log: Log, also32: bool) -> PyResult<(String, bool)> {
        // A 32-bit game needs a 32-bit layer (Bayonetta, GTA IV after 1.6.0
        // sent DirectX 9 through DXVK). Ours, written before the name clash
        // was understood, has to be rewritten, not reused.
        let stale = if also32 { self.name_clash()? } else { None };
        if stale.is_some() {
            log("      the 32-bit layer registered here shares the 64-bit layer's name, which is why it never loaded - rewriting it".into());
        }
        let found = self.registered_for(!also32)?;
        // A foreign layer is reused - unless this tool is elevated and that
        // layer is only on the per-user list, where an elevated game never
        // looks (gate 2.0.9). 64-bit only: a foreign 32-bit layer is called
        // VK_LAYER_reshade and ours VK_LAYER_reshade32.
        let unreachable = !also32 && self.elevated && !self.reaches_elevated(true).unwrap_or(true);
        if let Some(f) = &found {
            if !self.is_ours(f) && stale.is_none() && !unreachable {
                log(format!("      ReShade's Vulkan layer is already registered ({f}); reusing it"));
                return Ok((f.clone(), false));
            }
        }
        if found.is_none() && self.existing_registration().is_some() {
            log("      a ReShade Vulkan layer is registered, but not one this game's architecture can load - adding ours".into());
        }
        let d = layer_dir();
        mkdirs(&d)?;
        let manifest = self.place(setup, &d, DLL, MANIFEST)?;
        let mut m32: Option<String> = None;
        let r = (|| -> PyResult<()> {
            self.register(&manifest)?;
            if also32 {
                let m = self.place(setup, &d, DLL32, MANIFEST32)?;
                m32 = Some(m.clone());
                self.register(&m)?;
                log(format!("      registered the 32-bit layer as well ({})", pname(&m)));
            }
            Ok(())
        })();
        if let Err(e) = r {
            // the 32-bit DLL in use was already said in place()'s words
            let in_use = e.cls == "PermissionError" && e.msg.starts_with(&format!("{DLL32} is in use by a running"));
            if e.isa("OSError") && !in_use {
                return Err(PyErr::new("RuntimeError", format!("Could not register the Vulkan layer: {}", e.msg)).from(e));
            }
            return Err(e);
        }
        log(format!("      registered {LAYER_NAME} for this user"));
        log(format!("      {manifest}"));
        if !self.foreign_machine(true)? {
            self.for_elevated(setup, &manifest, true, log);
        }
        if let Some(m) = &m32 {
            if !self.foreign_machine(false)? {
                self.for_elevated(setup, m, false, log);
            }
        }
        Ok((manifest, true))
    }

    /// Take our layer off the machine's list and delete its copy under
    /// Program Files. True when a value was removed; needs administrator
    /// rights, and without them changes nothing.
    pub fn unregister_machine(&mut self) -> bool {
        let key = self.key.clone();
        let mut removed = false;
        for (m, dll, x64) in [(MANIFEST, DLL, true), (MANIFEST32, DLL32, false)] {
            let target = pp::pjoin(&self.machine_dir(), m);
            if self.reg.delete(Hive::Machine, &key, view(x64), SET_VALUE, &target).is_err() {
                continue;
            }
            removed = true;
            for name in [m, dll] {
                unlink(&pp::pjoin(&self.machine_dir(), name));
            }
        }
        if removed {
            let d = self.machine_dir();
            for x in [d.clone(), pparent(&d)] {
                if !rmdir(&x) {
                    break;
                }
            }
        }
        removed
    }

    /// Remove only a registration we created. True when one was removed.
    pub fn unregister(&mut self) -> bool {
        let key = self.key.clone();
        let mut removed = false;
        for m in [MANIFEST, MANIFEST32] {
            if self.reg.delete(Hive::User, &key, 0, SET_VALUE, &pp::pjoin(&layer_dir(), m)).is_ok() {
                removed = true;
            }
        }
        self.unregister_machine() || removed
    }

    /// Our manifests still on the machine's list, whether or not their
    /// files are - after unregister(), the ones this process had no right
    /// to take off.
    pub fn machine_leftover(&self) -> Vec<String> {
        [(MANIFEST, true), (MANIFEST32, false)]
            .into_iter()
            .filter(|(_, x64)| self.machine_value(*x64).is_some())
            .map(|(m, _)| m.to_string())
            .collect()
    }

    /// At start-up, as administrator, with no Vulkan install left: take
    /// off the machine's registration an earlier uninstall could not
    /// (gate 2.0.9). None ("the settings could not be read") is not "no
    /// Vulkan install left": nothing is removed on a guess.
    pub fn cleanup_machine(&mut self, vulkan_games: &J) -> bool {
        if matches!(vulkan_games, J::Null)
            || vulkan_games.truthy()
            || self.machine_leftover().is_empty()
            || !self.elevated
        {
            return false;
        }
        self.unregister_machine()
    }
}

/// True for a 64-bit layer manifest, False for 32-bit, None if unclear.
///
/// A 64-bit game cannot load ReShade32.dll and a 32-bit game cannot load
/// ReShade64.dll: "is one registered for THIS game's architecture" is the
/// question.
pub fn manifest_x64(path: &str) -> PyResult<Option<bool>> {
    let lib = match load_json(path) {
        Ok(data) => nested_str(&data, "layer", "library_path").unwrap_or_default(),
        Err(e) if escapes(&e) => return Err(e),
        Err(_) => String::new(),
    };
    let rep = lib.replace('/', "\\");
    let last = rep.rsplit('\\').next().unwrap_or("");
    let name = if last.is_empty() { pname(path) } else { last.to_string() }.to_lowercase();
    if name.contains("32") {
        return Ok(Some(false));
    }
    if name.contains("64") {
        return Ok(Some(true));
    }
    Ok(None)
}

/// The name a manifest declares - what the loader de-duplicates on.
pub fn layer_name(path: &str) -> PyResult<String> {
    match load_json(path) {
        Ok(data) => Ok(nested_str(&data, "layer", "name").unwrap_or_default()),
        Err(e) if escapes(&e) => Err(e),
        Err(_) => Ok(String::new()),
    }
}
