//! The registry calls core/vulkan.py and core/openxr.py make, behind one
//! trait: the real registry (WinReg) or a list in memory (Memory) for the
//! diff and the suites, which must never write the machine's own layer
//! lists. Every error is the OSError winreg raises.

use crate::py::err::{PyErr, PyResult};
use super::RegVal;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Hive {
    User,
    Machine,
}

/// KEY_WOW64_64KEY / KEY_WOW64_32KEY
pub const WOW64_64: u32 = 0x0100;
pub const WOW64_32: u32 = 0x0200;
/// KEY_SET_VALUE / KEY_ALL_ACCESS: the access a delete opens the key with.
pub const SET_VALUE: u32 = 0x0002;
pub const ALL_ACCESS: u32 = 0xF003F;

pub trait Reg {
    /// OpenKey(hive, key, 0, KEY_READ | view), then EnumValue until it raises.
    fn read(&self, hive: Hive, key: &str, view: u32) -> PyResult<Vec<(String, RegVal)>>;
    /// QueryValueEx(OpenKey(hive, key, 0, KEY_READ | view), name)[0]
    fn query(&self, hive: Hive, key: &str, view: u32, name: &str) -> PyResult<RegVal>;
    /// CreateKeyEx(hive, key, 0, KEY_SET_VALUE | view) and
    /// SetValueEx(name, REG_DWORD, value)
    fn set_dword(&mut self, hive: Hive, key: &str, view: u32, name: &str, value: u32) -> PyResult<()>;
    /// OpenKey(hive, key, 0, access | view) and DeleteValue(name)
    fn delete(&mut self, hive: Hive, key: &str, view: u32, access: u32, name: &str) -> PyResult<()>;
    /// The list behind a Memory registry, for the probes to read back.
    fn as_memory(&self) -> Option<&Memory> {
        None
    }
}

pub fn not_found() -> PyErr {
    PyErr::os("FileNotFoundError", Some(2), Some(2), "The system cannot find the file specified")
}

pub fn denied() -> PyErr {
    PyErr::os("PermissionError", Some(13), Some(5), "Access is denied")
}

/// (store, key lower-cased, values in creation order)
pub type KeyRow = (u8, String, Vec<(String, RegVal)>);

/// A registry that is a list. HKCU\Software is one list whatever the view
/// (it is not redirected); HKLM has a 64-bit and a 32-bit one. Key paths
/// and value names compare without case, as the registry's do.
#[derive(Default, Debug, Clone)]
pub struct Memory {
    /// (store, key lower-cased, values in creation order)
    pub keys: Vec<KeyRow>,
    /// hives whose keys cannot be opened for writing (no administrator)
    pub deny: Vec<Hive>,
    /// value names whose SetValueEx raises PermissionError
    pub fail: Vec<String>,
}

pub fn store(hive: Hive, view: u32) -> u8 {
    match hive {
        Hive::User => 0,
        Hive::Machine if view & WOW64_32 != 0 => 2,
        Hive::Machine => 1,
    }
}

fn same_name(a: &str, b: &str) -> bool {
    a.to_lowercase() == b.to_lowercase()
}

impl Memory {
    fn key(&self, hive: Hive, key: &str, view: u32) -> Option<usize> {
        let s = store(hive, view);
        let k = key.to_lowercase();
        self.keys.iter().position(|(x, y, _)| *x == s && *y == k)
    }

    /// Seed a value as the diff's "init" names it.
    pub fn put(&mut self, hive: Hive, key: &str, view: u32, name: &str, value: RegVal) {
        let i = match self.key(hive, key, view) {
            Some(i) => i,
            None => {
                self.keys.push((store(hive, view), key.to_lowercase(), Vec::new()));
                self.keys.len() - 1
            }
        };
        let vals = &mut self.keys[i].2;
        match vals.iter_mut().find(|(n, _)| same_name(n, name)) {
            Some(slot) => slot.1 = value,
            None => vals.push((name.to_string(), value)),
        }
    }

    /// An empty key, as CreateKeyEx leaves it.
    pub fn put_key(&mut self, hive: Hive, key: &str, view: u32) {
        if self.key(hive, key, view).is_none() {
            self.keys.push((store(hive, view), key.to_lowercase(), Vec::new()));
        }
    }
}

impl Reg for Memory {
    fn read(&self, hive: Hive, key: &str, view: u32) -> PyResult<Vec<(String, RegVal)>> {
        self.key(hive, key, view).map(|i| self.keys[i].2.clone()).ok_or_else(not_found)
    }
    fn query(&self, hive: Hive, key: &str, view: u32, name: &str) -> PyResult<RegVal> {
        let i = self.key(hive, key, view).ok_or_else(not_found)?;
        self.keys[i].2.iter().find(|(n, _)| same_name(n, name)).map(|(_, v)| v.clone()).ok_or_else(not_found)
    }
    fn set_dword(&mut self, hive: Hive, key: &str, view: u32, name: &str, value: u32) -> PyResult<()> {
        if self.deny.contains(&hive) {
            return Err(denied());
        }
        self.put_key(hive, key, view);
        if self.fail.iter().any(|f| same_name(f, name)) {
            return Err(denied());
        }
        self.put(hive, key, view, name, RegVal::Int(value as u64));
        Ok(())
    }
    fn delete(&mut self, hive: Hive, key: &str, view: u32, _access: u32, name: &str) -> PyResult<()> {
        let i = self.key(hive, key, view).ok_or_else(not_found)?;
        if self.deny.contains(&hive) {
            return Err(denied());
        }
        let vals = &mut self.keys[i].2;
        let at = vals.iter().position(|(n, _)| same_name(n, name)).ok_or_else(not_found)?;
        vals.remove(at);
        Ok(())
    }
    fn as_memory(&self) -> Option<&Memory> {
        Some(self)
    }
}

/// The machine's registry.
#[derive(Default)]
pub struct WinReg;

#[cfg(windows)]
mod win {
    use super::*;
    use crate::winreg as reg;
    use windows_sys::Win32::System::Registry::{RegSetValueExW, KEY_READ, KEY_SET_VALUE, REG_DWORD};

    fn root(h: Hive) -> reg::HKEY {
        match h {
            Hive::User => reg::HKEY_CURRENT_USER,
            Hive::Machine => reg::HKEY_LOCAL_MACHINE,
        }
    }

    pub fn oserr(rc: u32) -> PyErr {
        PyErr::io(&std::io::Error::from_raw_os_error(rc as i32), None)
    }

    impl Reg for WinReg {
        fn read(&self, hive: Hive, key: &str, view: u32) -> PyResult<Vec<(String, RegVal)>> {
            let k = reg::open(root(hive), key, KEY_READ | view).map_err(oserr)?;
            Ok(reg::enum_values(&k))
        }
        fn query(&self, hive: Hive, key: &str, view: u32, name: &str) -> PyResult<RegVal> {
            let k = reg::open(root(hive), key, KEY_READ | view).map_err(oserr)?;
            reg::query(&k, name).ok_or_else(not_found)
        }
        fn set_dword(&mut self, hive: Hive, key: &str, view: u32, name: &str, value: u32) -> PyResult<()> {
            let k = reg::create(root(hive), key, KEY_SET_VALUE | view).map_err(oserr)?;
            let w = reg::wide(name);
            let data = value.to_le_bytes();
            let rc = unsafe { RegSetValueExW(k.0, w.as_ptr(), 0, REG_DWORD, data.as_ptr(), 4) };
            if rc == 0 {
                Ok(())
            } else {
                Err(oserr(rc))
            }
        }
        fn delete(&mut self, hive: Hive, key: &str, view: u32, access: u32, name: &str) -> PyResult<()> {
            let k = reg::open(root(hive), key, access | view).map_err(oserr)?;
            reg::delete_value(&k, name).map_err(oserr)
        }
    }
}

#[cfg(not(windows))]
impl Reg for WinReg {
    fn read(&self, _h: Hive, _k: &str, _v: u32) -> PyResult<Vec<(String, RegVal)>> {
        Err(not_found())
    }
    fn query(&self, _h: Hive, _k: &str, _v: u32, _n: &str) -> PyResult<RegVal> {
        Err(not_found())
    }
    fn set_dword(&mut self, _h: Hive, _k: &str, _v: u32, _n: &str, _x: u32) -> PyResult<()> {
        Err(not_found())
    }
    fn delete(&mut self, _h: Hive, _k: &str, _v: u32, _a: u32, _n: &str) -> PyResult<()> {
        Err(not_found())
    }
}
