//! The display class in HKLM, read the way winreg reads it, behind a trait
//! so the decisions can be fed a recorded registry.

use serde_json::Value;

pub use dlss5_core::winreg::RegVal;

pub const DISPLAY_CLASS: &str =
    r"SYSTEM\CurrentControlSet\Control\Class\{4d36e968-e325-11ce-bfc1-08002be10318}";

/// The display class key: its subkey names (None when it cannot be opened)
/// and one value of one subkey (None on any OSError).
pub trait Hive {
    fn subkeys(&self) -> Option<Vec<String>>;
    fn query(&self, sub: &str, name: &str) -> Option<RegVal>;
}

/// A recorded display class: {"missing": bool, "keys": [{"name", "deny",
/// "values": {name: str | int | [str] | {"bytes": [..]} | null}}]}.
pub struct Recorded<'a>(pub &'a Value);

impl Hive for Recorded<'_> {
    fn subkeys(&self) -> Option<Vec<String>> {
        if self.0["missing"].as_bool() == Some(true) {
            return None;
        }
        Some(
            self.0["keys"]
                .as_array()
                .map(|a| a.iter().map(|k| k["name"].as_str().unwrap_or("").to_string()).collect())
                .unwrap_or_default(),
        )
    }

    fn query(&self, sub: &str, name: &str) -> Option<RegVal> {
        let key = self.0["keys"].as_array()?.iter().find(|k| k["name"].as_str() == Some(sub))?;
        if key["deny"].as_bool() == Some(true) {
            return None;
        }
        key["values"].as_object()?.get(name).map(RegVal::from_json)
    }
}

/// The machine's own display class.
pub struct DisplayClass;

#[cfg(windows)]
impl Hive for DisplayClass {
    fn subkeys(&self) -> Option<Vec<String>> {
        use dlss5_core::winreg as win;
        use windows_sys::Win32::System::Registry::KEY_READ;
        let root = win::open(win::HKEY_LOCAL_MACHINE, DISPLAY_CLASS, KEY_READ).ok()?;
        Some(win::enum_keys(&root))
    }

    fn query(&self, sub: &str, name: &str) -> Option<RegVal> {
        use dlss5_core::winreg as win;
        use windows_sys::Win32::System::Registry::KEY_READ;
        let k = win::open(win::HKEY_LOCAL_MACHINE, &format!("{DISPLAY_CLASS}\\{sub}"), KEY_READ).ok()?;
        win::query(&k, name)
    }
}

#[cfg(not(windows))]
impl Hive for DisplayClass {
    fn subkeys(&self) -> Option<Vec<String>> {
        None
    }
    fn query(&self, _sub: &str, _name: &str) -> Option<RegVal> {
        None
    }
}
