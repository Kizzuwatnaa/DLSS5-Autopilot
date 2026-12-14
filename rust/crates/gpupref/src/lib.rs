//! Windows' per-program graphics preference, for laptops with two GPUs
//! (#427). A port of core/gpupref.py.
//!
//! NGX - and with it every DLSS 5 route - exists only on the NVIDIA card,
//! so a game or the feeder's 64-bit helper put on the other GPU runs
//! without it. Settings > System > Display > Graphics lands here:
//!
//! ```text
//! HKCU\Software\Microsoft\DirectX\UserGpuPreferences
//!     <full path to the exe>  =  (REG_SZ) "GpuPreference=2;"
//! ```
//!
//! The value is shared with other per-program switches
//! ("SwapEffectUpgradeEnable=1;", Auto HDR), so only the one token is added
//! or removed. Rules, because this is written outside the game folder:
//!   - only on a machine with an NVIDIA card AND another GPU;
//!   - a GpuPreference the person already chose is left alone and never
//!     recorded as ours;
//!   - uninstall takes the token back out only while it still says 2.

use std::sync::OnceLock;

use dlss5_core::py::val::truthy;
use serde_json::{json, Value};

pub const KEY: &str = r"Software\Microsoft\DirectX\UserGpuPreferences";
pub const TOKEN: &str = "GpuPreference";
pub const HIGH: &str = "2";

const NVIDIA: u32 = 0x10DE;

/// The processor's own graphics, the other half of a hybrid machine.
fn other_gpu_name(v: u32) -> Option<&'static str> {
    match v {
        0x8086 => Some("Intel"),
        0x1002 | 0x1022 => Some("AMD"),
        _ => None,
    }
}

/// Where the preference strings live. Err is the Python OSError class.
pub trait Backend {
    fn get(&self, name: &str) -> Option<String>;
    fn set(&mut self, name: &str, value: &str) -> Result<(), &'static str>;
    fn delete(&mut self, name: &str) -> Result<(), &'static str>;
}

/// HKCU\<key> through the registry. `key` is KEY outside the tests.
pub struct WinReg {
    pub key: String,
}

impl Default for WinReg {
    fn default() -> Self {
        WinReg { key: KEY.into() }
    }
}

/// A registry that is a list - for the test suites, which must never leave
/// a value in the machine's own HKCU. `fail` names values whose set raises
/// OSError, to walk apply()'s not-written branch.
#[derive(Default)]
pub struct Memory {
    pub values: Vec<(String, String)>,
    pub fail: Vec<String>,
}

impl Backend for Memory {
    fn get(&self, name: &str) -> Option<String> {
        self.values.iter().find(|(k, _)| k == name).map(|(_, v)| v.clone())
    }
    fn set(&mut self, name: &str, value: &str) -> Result<(), &'static str> {
        if self.fail.iter().any(|f| f == name) {
            return Err("OSError");
        }
        match self.values.iter_mut().find(|(k, _)| k == name) {
            Some(slot) => slot.1 = value.to_string(),
            None => self.values.push((name.to_string(), value.to_string())),
        }
        Ok(())
    }
    fn delete(&mut self, name: &str) -> Result<(), &'static str> {
        self.values.retain(|(k, _)| k != name);
        Ok(())
    }
}

/// The registry calls, on HKEY_CURRENT_USER.
#[cfg(windows)]
pub mod win {
    use dlss5_core::winreg as reg;
    pub use reg::{class, delete_value, query_str as get_str, set_sz, wide, Key};

    pub fn open(path: &str, access: u32) -> Result<Key, u32> {
        reg::open(reg::HKEY_CURRENT_USER, path, access)
    }

    pub fn create(path: &str, access: u32) -> Result<Key, u32> {
        reg::create(reg::HKEY_CURRENT_USER, path, access)
    }
}

#[cfg(windows)]
impl Backend for WinReg {
    fn get(&self, name: &str) -> Option<String> {
        use windows_sys::Win32::System::Registry::KEY_READ;
        let k = win::open(&self.key, KEY_READ).ok()?;
        win::get_str(&k, name)
    }
    fn set(&mut self, name: &str, value: &str) -> Result<(), &'static str> {
        use windows_sys::Win32::System::Registry::KEY_SET_VALUE;
        let k = win::create(&self.key, KEY_SET_VALUE).map_err(win::class)?;
        win::set_sz(&k, name, value).map_err(win::class)
    }
    fn delete(&mut self, name: &str) -> Result<(), &'static str> {
        use windows_sys::Win32::System::Registry::KEY_SET_VALUE;
        let r = win::open(&self.key, KEY_SET_VALUE).and_then(|k| win::delete_value(&k, name));
        match r {
            Ok(()) => Ok(()),
            Err(rc) if win::class(rc) == "FileNotFoundError" => Ok(()),
            Err(rc) => Err(win::class(rc)),
        }
    }
}

#[cfg(not(windows))]
impl Backend for WinReg {
    fn get(&self, _name: &str) -> Option<String> {
        None
    }
    fn set(&mut self, _name: &str, _value: &str) -> Result<(), &'static str> {
        Err("OSError")
    }
    fn delete(&mut self, _name: &str) -> Result<(), &'static str> {
        Ok(())
    }
}

// ------------------------------------------------------------ the machine

/// PCI vendor ids of the hardware adapters DXGI lists, or None.
///
/// DXGI lists only adapters that are present and enabled; the registry's
/// display class also keeps cards that were taken out years ago.
#[cfg(windows)]
pub fn dxgi_vendors() -> Option<Vec<u32>> {
    use std::ffi::c_void;
    use windows_sys::Win32::System::LibraryLoader::{GetProcAddress, LoadLibraryA};

    #[repr(C)]
    struct Desc1 {
        description: [u16; 128],
        vendor_id: u32,
        device_id: u32,
        sub_sys_id: u32,
        revision: u32,
        dedicated_video: usize,
        dedicated_system: usize,
        shared_system: usize,
        luid_low: u32,
        luid_high: i32,
        flags: u32,
    }
    #[repr(C)]
    struct Guid(u32, u16, u16, [u8; 8]);
    // IID_IDXGIFactory1 {770aae78-f26f-4dba-a829-253c83d1b387}
    let iid = Guid(0x770AAE78, 0xF26F, 0x4DBA, [0xA8, 0x29, 0x25, 0x3C, 0x83, 0xD1, 0xB3, 0x87]);
    type Create = unsafe extern "system" fn(*const Guid, *mut *mut c_void) -> i32;
    type Release = unsafe extern "system" fn(*mut c_void) -> u32;
    type Enum1 = unsafe extern "system" fn(*mut c_void, u32, *mut *mut c_void) -> i32;
    type GetDesc1 = unsafe extern "system" fn(*mut c_void, *mut Desc1) -> i32;
    unsafe fn slot(obj: *mut c_void, index: usize) -> *const c_void {
        let vtbl = *(obj as *const *const *const c_void);
        *vtbl.add(index)
    }
    unsafe {
        let dxgi = LoadLibraryA(c"dxgi".as_ptr().cast());
        if dxgi.is_null() {
            return None;
        }
        let create: Create = std::mem::transmute(GetProcAddress(dxgi, c"CreateDXGIFactory1".as_ptr().cast())?);
        let mut factory: *mut c_void = std::ptr::null_mut();
        if create(&iid, &mut factory) != 0 || factory.is_null() {
            return None;
        }
        let enum1: Enum1 = std::mem::transmute(slot(factory, 12));
        let mut vendors = Vec::new();
        for i in 0..16 {
            let mut adapter: *mut c_void = std::ptr::null_mut();
            if enum1(factory, i, &mut adapter) != 0 {
                break; // DXGI_ERROR_NOT_FOUND: the end
            }
            let get: GetDesc1 = std::mem::transmute(slot(adapter, 10));
            let mut desc: Desc1 = std::mem::zeroed();
            if get(adapter, &mut desc) == 0 && desc.flags & 2 == 0 {
                // not DXGI_ADAPTER_FLAG_SOFTWARE
                vendors.push(desc.vendor_id);
            }
            let rel: Release = std::mem::transmute(slot(adapter, 2));
            rel(adapter);
        }
        let rel: Release = std::mem::transmute(slot(factory, 2));
        rel(factory);
        Some(vendors)
    }
}

#[cfg(not(windows))]
pub fn dxgi_vendors() -> Option<Vec<u32>> {
    None
}

/// The same answer from adapter names, when DXGI cannot be asked.
pub fn registry_vendors_from(names: &[String]) -> Vec<u32> {
    let mut out = Vec::new();
    for name in names {
        let low = name.to_lowercase();
        if dlss5_gpu::sm_for_name(name).is_some() || low.contains("nvidia") {
            out.push(NVIDIA);
        } else if low.contains("intel") {
            out.push(0x8086);
        } else if ["radeon", "amd ", "advanced micro"].iter().any(|k| low.contains(k)) {
            out.push(0x1002);
        }
    }
    out
}

pub fn registry_vendors() -> Vec<u32> {
    registry_vendors_from(&dlss5_gpu::adapters())
}

pub fn other_gpu_from(vendors: &[u32]) -> &'static str {
    if !vendors.contains(&NVIDIA) {
        return "";
    }
    vendors.iter().find_map(|v| other_gpu_name(*v)).unwrap_or("")
}

/// "Intel" / "AMD" when an NVIDIA card shares this machine with another
/// GPU (a laptop, or a desktop with the processor's graphics on), else "".
pub fn other_gpu() -> &'static str {
    static G: OnceLock<&'static str> = OnceLock::new();
    G.get_or_init(|| other_gpu_from(&dxgi_vendors().unwrap_or_else(registry_vendors)))
}

pub fn hybrid() -> bool {
    !other_gpu().is_empty()
}

// ------------------------------------------------------------ the value

pub fn tokens(value: &str) -> Vec<(String, String)> {
    let mut out = Vec::new();
    for part in value.split(';') {
        let part = dlss5_core::py::strip(part);
        if part.is_empty() {
            continue;
        }
        let (k, v) = part.split_once('=').unwrap_or((part, ""));
        out.push((dlss5_core::py::strip(k).to_string(), dlss5_core::py::strip(v).to_string()));
    }
    out
}

pub fn join(tokens: &[(String, String)]) -> String {
    tokens.iter().map(|(k, v)| format!("{k}={v};")).collect()
}

fn is_token(k: &str) -> bool {
    k.to_lowercase() == TOKEN.to_lowercase()
}

/// The GpuPreference set for this exe, or None when there is none.
/// FIXED (gpupref-last): the LAST GpuPreference token, the one restore()
/// tests. core/ read the first here and the last there, so on
/// "GpuPreference=2;GpuPreference=1;" a reinstall kept our record while
/// uninstall never took our value out.
pub fn chosen(b: &dyn Backend, exe: &str) -> Option<String> {
    tokens(&b.get(exe).unwrap_or_default()).into_iter().rfind(|(k, _)| is_token(k)).map(|(_, v)| v)
}

pub fn same(a: &str, b: &str) -> bool {
    a.replace('/', "\\").to_lowercase() == b.replace('/', "\\").to_lowercase()
}

/// A record's "exe" the way str(r.get("exe", "")) reads it.
pub fn record_exe(r: &serde_json::Map<String, Value>) -> String {
    r.get("exe").map(py_str).unwrap_or_default()
}

/// Set High performance for each exe. Returns (records, theirs).
///
/// A record is {"exe", "was", "wrote"}: the string before this tool touched
/// it (None when there was no value) and the string it wrote, so uninstall
/// can put the value back byte for byte while nobody has changed it since.
/// `before` holds the records of an earlier install; our own 2 found again
/// on a reinstall keeps its first record instead of being read as the
/// person's choice. `theirs` names the exes where the person had already
/// chosen, which are left exactly as they were. `before` None stands for a
/// value Python cannot iterate: TypeError, raised only once it is looked at.
pub fn apply_py(
    b: &mut dyn Backend,
    exes: &[String],
    before: Option<&[Value]>,
) -> Result<(Vec<Value>, Vec<String>), &'static str> {
    let mut records = Vec::new();
    let mut theirs = Vec::new();
    for path in exes {
        if let Some(have) = chosen(b, path) {
            let before = before.ok_or("TypeError")?;
            let old = before.iter().find(|r| match r {
                Value::Object(m) => same(&record_exe(m), path),
                _ => false,
            });
            match old {
                Some(o) if have == HIGH => records.push(o.clone()), // our own 2 from the last install
                _ => theirs.push(path.clone()),                    // chosen by the person, or changed since
            }
            continue;
        }
        let was = b.get(path);
        let mut t = tokens(was.as_deref().unwrap_or(""));
        t.push((TOKEN.into(), HIGH.into()));
        let wrote = join(&t);
        if b.set(path, &wrote).is_err() {
            continue; // not written, so not recorded
        }
        records.push(json!({"exe": path, "was": was, "wrote": wrote}));
    }
    Ok((records, theirs))
}

pub fn apply(b: &mut dyn Backend, exes: &[String], before: &[Value]) -> (Vec<Value>, Vec<String>) {
    apply_py(b, exes, Some(before)).unwrap_or_default()
}

/// Take our preference back out. Returns the exes that were changed. Err is
/// the class of an OSError the registry raised.
///
/// Untouched since the install: the old string goes back exactly (or the
/// value goes, when there was none). Something else in the string changed
/// since - Windows toggling Auto HDR, say: only our token comes out. Our
/// token changed or gone: the person's now, left alone.
pub fn restore(b: &mut dyn Backend, records: &[Value]) -> Result<Vec<String>, &'static str> {
    let mut done = Vec::new();
    for rec in records {
        let Value::Object(m) = rec else { continue };
        if !m.get("exe").is_some_and(truthy) {
            continue;
        }
        let path = record_exe(m);
        let now = b.get(&path);
        let t = tokens(now.as_deref().unwrap_or(""));
        let mine: Vec<&(String, String)> = t.iter().filter(|(k, _)| is_token(k)).collect();
        if mine.last().is_none_or(|x| x.1 != HIGH) {
            continue;
        }
        let was = m.get("was");
        let wrote = m.get("wrote");
        if now.as_deref().is_some_and(|n| wrote.and_then(Value::as_str) == Some(n)) {
            match was.and_then(Value::as_str) {
                Some(w) if !w.is_empty() => b.set(&path, w)?,
                _ => b.delete(&path)?,
            }
        } else {
            let rest: Vec<(String, String)> = t.iter().filter(|(k, _)| !is_token(k)).cloned().collect();
            if rest.is_empty() {
                b.delete(&path)?;
            } else {
                b.set(&path, &join(&rest))?;
            }
        }
        done.push(path);
    }
    Ok(done)
}

/// str() of a JSON value as Python would print the object json.loads gave.
pub use dlss5_core::py::val::str_of as py_str;
