//! The registry the way Python's winreg reads and writes it: a value's
//! bytes turned into the Python object winreg hands back (Reg2Py), str()
//! of that object, and the OSError class a Win32 error becomes.
//!
//! `store`: the calls the layer registrations make (vulkan, openxr) behind
//! one trait, the real registry or a list in memory for the diff.

use serde_json::Value;

pub mod store;

use crate::py::repr::{repr_bytes, repr_str};

/// A registry value as winreg.QueryValueEx / EnumValue hands it to Python.
#[derive(Debug, Clone, PartialEq)]
pub enum RegVal {
    Sz(String),
    Int(u64),
    Multi(Vec<String>),
    Bytes(Vec<u8>),
    Null,
}

pub const REG_SZ: u32 = 1;
pub const REG_EXPAND_SZ: u32 = 2;
pub const REG_DWORD: u32 = 4;
pub const REG_MULTI_SZ: u32 = 7;
pub const REG_QWORD: u32 = 11;

impl RegVal {
    /// str() of the Python value.
    pub fn py_str(&self) -> String {
        match self {
            RegVal::Sz(s) => s.clone(),
            RegVal::Int(n) => n.to_string(),
            RegVal::Multi(v) => format!("[{}]", v.iter().map(|s| repr_str(s)).collect::<Vec<_>>().join(", ")),
            RegVal::Bytes(b) => repr_bytes(b),
            RegVal::Null => "None".into(),
        }
    }

    /// A recorded value: str | int | [str] | {"bytes": [..]} | null.
    pub fn from_json(v: &Value) -> RegVal {
        match v {
            Value::String(s) => RegVal::Sz(s.clone()),
            Value::Number(n) => RegVal::Int(n.as_u64().unwrap_or(0)),
            Value::Array(a) => RegVal::Multi(a.iter().map(|x| x.as_str().unwrap_or("").to_string()).collect()),
            Value::Object(o) => RegVal::Bytes(
                o.get("bytes")
                    .and_then(Value::as_array)
                    .map(|a| a.iter().map(|x| x.as_u64().unwrap_or(0) as u8).collect())
                    .unwrap_or_default(),
            ),
            _ => RegVal::Null,
        }
    }

    /// Reg2Py: how winreg turns a value's type and bytes into a Python
    /// object. A short DWORD/QWORD reads as its bytes zero-padded.
    pub fn convert(kind: u32, data: &[u8]) -> RegVal {
        let words = || -> Vec<u16> { data.as_chunks::<2>().0.iter().map(|c| u16::from_le_bytes(*c)).collect() };
        let padded = |n: usize| -> u64 {
            let mut b = [0u8; 8];
            let k = data.len().min(n);
            b[..k].copy_from_slice(&data[..k]);
            u64::from_le_bytes(b)
        };
        match kind {
            REG_DWORD => RegVal::Int(padded(4)),
            REG_QWORD => RegVal::Int(padded(8)),
            REG_SZ | REG_EXPAND_SZ => {
                let w = words();
                let n = w.iter().position(|&c| c == 0).unwrap_or(w.len());
                RegVal::Sz(String::from_utf16_lossy(&w[..n]))
            }
            REG_MULTI_SZ => {
                let w = words();
                let mut out = Vec::new();
                for piece in w.split(|&c| c == 0) {
                    if piece.is_empty() {
                        break;
                    }
                    out.push(String::from_utf16_lossy(piece));
                }
                RegVal::Multi(out)
            }
            _ if data.is_empty() => RegVal::Null,
            _ => RegVal::Bytes(data.to_vec()),
        }
    }
}

/// The OSError subclass winreg raises for a Win32 error.
pub fn class(rc: u32) -> &'static str {
    match rc {
        2 | 3 => "FileNotFoundError",
        5 => "PermissionError",
        _ => "OSError",
    }
}

#[cfg(windows)]
pub use win::*;

#[cfg(windows)]
mod win {
    use super::RegVal;
    use windows_sys::Win32::System::Registry::*;

    pub use windows_sys::Win32::System::Registry::{HKEY, HKEY_CURRENT_USER, HKEY_LOCAL_MACHINE};

    pub fn wide(s: &str) -> Vec<u16> {
        s.encode_utf16().chain(Some(0)).collect()
    }

    /// An open key, closed on drop.
    pub struct Key(pub HKEY);
    impl Drop for Key {
        fn drop(&mut self) {
            unsafe { RegCloseKey(self.0) };
        }
    }

    /// winreg.OpenKey; Err is the Win32 error. `root` is one of the
    /// predefined keys (HKEY_CURRENT_USER, ...), never a pointer we own.
    #[allow(clippy::not_unsafe_ptr_arg_deref)]
    pub fn open(root: HKEY, path: &str, access: u32) -> Result<Key, u32> {
        let w = wide(path);
        let mut h: HKEY = std::ptr::null_mut();
        let rc = unsafe { RegOpenKeyExW(root, w.as_ptr(), 0, access, &mut h) };
        if rc == 0 {
            Ok(Key(h))
        } else {
            Err(rc)
        }
    }

    /// winreg.CreateKeyEx, on a predefined root key.
    #[allow(clippy::not_unsafe_ptr_arg_deref)]
    pub fn create(root: HKEY, path: &str, access: u32) -> Result<Key, u32> {
        let w = wide(path);
        let mut h: HKEY = std::ptr::null_mut();
        let rc = unsafe {
            RegCreateKeyExW(root, w.as_ptr(), 0, std::ptr::null(), 0, access, std::ptr::null(), &mut h, std::ptr::null_mut())
        };
        if rc == 0 {
            Ok(Key(h))
        } else {
            Err(rc)
        }
    }

    /// Every subkey name, until EnumKey raises.
    pub fn enum_keys(k: &Key) -> Vec<String> {
        let mut out = Vec::new();
        let mut i = 0u32;
        loop {
            let mut buf = [0u16; 256];
            let mut len = buf.len() as u32;
            let rc = unsafe {
                RegEnumKeyExW(k.0, i, buf.as_mut_ptr(), &mut len, std::ptr::null(), std::ptr::null_mut(), std::ptr::null_mut(), std::ptr::null_mut())
            };
            if rc != 0 {
                break;
            }
            out.push(String::from_utf16_lossy(&buf[..len as usize]));
            i += 1;
        }
        out
    }

    /// Every (name, value) EnumValue hands out, in the registry's order;
    /// the buffers grow on ERROR_MORE_DATA, as winreg does.
    pub fn enum_values(k: &Key) -> Vec<(String, RegVal)> {
        let mut out = Vec::new();
        let (mut max_name, mut max_data) = (0u32, 0u32);
        unsafe {
            RegQueryInfoKeyW(
                k.0,
                std::ptr::null_mut(),
                std::ptr::null_mut(),
                std::ptr::null(),
                std::ptr::null_mut(),
                std::ptr::null_mut(),
                std::ptr::null_mut(),
                std::ptr::null_mut(),
                &mut max_name,
                &mut max_data,
                std::ptr::null_mut(),
                std::ptr::null_mut(),
            );
        }
        let mut i = 0u32;
        loop {
            let mut nlen_cap = max_name + 1;
            let mut dlen_cap = max_data.max(1);
            let got = loop {
                let mut name = vec![0u16; nlen_cap as usize];
                let mut data = vec![0u8; dlen_cap as usize];
                let mut nlen = nlen_cap;
                let mut dlen = dlen_cap;
                let mut kind = 0u32;
                let r = unsafe {
                    RegEnumValueW(k.0, i, name.as_mut_ptr(), &mut nlen, std::ptr::null(), &mut kind, data.as_mut_ptr(), &mut dlen)
                };
                if r == 234 {
                    nlen_cap *= 2;
                    dlen_cap *= 2;
                    continue;
                }
                if r != 0 {
                    break None;
                }
                let n = String::from_utf16_lossy(&name[..nlen as usize]);
                break Some((n, RegVal::convert(kind, &data[..dlen as usize])));
            };
            match got {
                Some(v) => out.push(v),
                None => break,
            }
            i += 1;
        }
        out
    }

    /// winreg.QueryValueEx(k, name)[0], None on any OSError.
    pub fn query(k: &Key, name: &str) -> Option<RegVal> {
        let w = wide(name);
        let mut kind = 0u32;
        let mut size = 0u32;
        let rc = unsafe { RegQueryValueExW(k.0, w.as_ptr(), std::ptr::null(), &mut kind, std::ptr::null_mut(), &mut size) };
        if rc != 0 {
            return None;
        }
        loop {
            let mut buf = vec![0u8; size as usize + 2];
            let mut got = buf.len() as u32;
            let rc = unsafe { RegQueryValueExW(k.0, w.as_ptr(), std::ptr::null(), &mut kind, buf.as_mut_ptr(), &mut got) };
            if rc == 234 {
                // ERROR_MORE_DATA: it grew in between
                size = got.max(size * 2 + 2);
                continue;
            }
            if rc != 0 {
                return None;
            }
            buf.truncate(got as usize);
            return Some(RegVal::convert(kind, &buf));
        }
    }

    /// A REG_SZ / REG_EXPAND_SZ value as a str; anything else is None.
    pub fn query_str(k: &Key, name: &str) -> Option<String> {
        match query(k, name)? {
            RegVal::Sz(s) => Some(s),
            _ => None,
        }
    }

    /// winreg.SetValueEx(k, name, 0, REG_SZ, value)
    pub fn set_sz(k: &Key, name: &str, value: &str) -> Result<(), u32> {
        let w = wide(name);
        let v = wide(value);
        let rc = unsafe { RegSetValueExW(k.0, w.as_ptr(), 0, REG_SZ, v.as_ptr().cast(), (v.len() * 2) as u32) };
        if rc == 0 {
            Ok(())
        } else {
            Err(rc)
        }
    }

    /// winreg.DeleteValue
    pub fn delete_value(k: &Key, name: &str) -> Result<(), u32> {
        let w = wide(name);
        let rc = unsafe { RegDeleteValueW(k.0, w.as_ptr()) };
        if rc == 0 {
            Ok(())
        } else {
            Err(rc)
        }
    }
}
