//! core/openxr.py: registering ReShade as an implicit OpenXR API layer.
//!
//! A VR game on OpenXR draws the headset's image through it; the desktop
//! window is only a mirror, so a proxy DLL or the Vulkan layer puts
//! ReShade on the mirror and the headset never sees it (#33). ReShade 6
//! ships an OpenXR layer (ReShade64_XR.json, the same ReShade64.dll) that
//! hooks the OpenXR swapchain:
//!
//! ```text
//! HKCU\Software\Khronos\OpenXR\1\ApiLayers\Implicit
//!     <full path to ReShade64_XR.json>  =  (DWORD) 0
//! ```
//!
//! Global for the user, like the Vulkan layer; uninstalling the last VR
//! install removes the value.
#![allow(clippy::result_large_err)]

use std::path::Path;

use dlss5_core::py::err::{PyErr, PyResult};
use dlss5_core::py::path as pp;
use dlss5_core::winreg::RegVal;
use dlss5_vulkan as vk;
use vk::{Hive, Reg, WinReg, ALL_ACCESS};

pub const LAYER_KEY: &str = r"Software\Khronos\OpenXR\1\ApiLayers\Implicit";
pub const LAYER_NAME: &str = "XR_APILAYER_reshade";
/// ReShade64.dll, shared with the Vulkan layer
pub const DLL: &str = vk::DLL;
pub const MANIFEST: &str = "ReShade64_XR.json";
/// CheekyFoveatedDLSS's CheekyOpenXRSetup.exe registers a second implicit
/// layer for the whole machine (HKLM, ...\CheekyFoveatedDLSS\OpenXR\
/// XR_APILAYER_CHEEKY_foveated_dlss.json). Beside ours it is two layers on
/// one OpenXR swapchain, and with its NR on, two NR passes. Named, never
/// touched: this tool never runs its installer either.
pub const CHEEKY_LAYER: &str = "XR_APILAYER_CHEEKY_foveated_dlss";

pub fn layer_dir() -> String {
    vk::layer_dir()
}

/// core/openxr.py's module state: the registry and the list's key.
pub struct OpenXr {
    pub reg: Box<dyn Reg>,
    pub key: String,
}

impl Default for OpenXr {
    fn default() -> Self {
        OpenXr { reg: Box::new(WinReg), key: LAYER_KEY.into() }
    }
}

pub type Log<'a> = &'a mut dyn FnMut(String);

impl OpenXr {
    /// Every registered ReShade OpenXR manifest with its registry value
    /// (0 = active).
    pub fn registrations(&self) -> Vec<(String, u64)> {
        self.registered("reshade")
    }

    /// Every registered CheekyFoveatedDLSS OpenXR manifest, as registrations().
    pub fn cheeky_layers(&self) -> Vec<(String, u64)> {
        self.registered("cheeky")
    }

    fn registered(&self, word: &str) -> Vec<(String, u64)> {
        let mut out = Vec::new();
        for hive in [Hive::User, Hive::Machine] {
            let Ok(values) = self.reg.read(hive, &self.key, 0) else { continue };
            for (name, value) in values {
                if pp::split(&name).1.to_lowercase().contains(word) && name.to_lowercase().ends_with(".json") {
                    let v = match value {
                        RegVal::Int(n) => n,
                        _ => 1,
                    };
                    out.push((vk::pstr(&name), v));
                }
            }
        }
        out
    }

    pub fn existing_registration(&self) -> Option<String> {
        self.registrations().into_iter().find(|(p, v)| *v == 0 && vk::file(p)).map(|(p, _)| p)
    }

    pub fn is_ours(&self, path: &str) -> bool {
        let Ok(a) = pp::resolve(&vk::pparent(path)) else { return false };
        let Ok(b) = pp::resolve(&layer_dir()) else { return false };
        pp::path_eq(&a, &b)
    }

    fn register(&mut self, manifest: &str) -> PyResult<()> {
        let key = self.key.clone();
        self.reg.set_dword(Hive::User, &key, 0, manifest, 0)
    }

    /// Extract ReShade's OpenXR layer beside our Vulkan layer files and
    /// register it for this user. Returns (manifest, newly_registered); a
    /// registration from ReShade's own installer is reused untouched.
    pub fn install_layer(&mut self, setup: &Path, log: Log) -> PyResult<(String, bool)> {
        let found = self.existing_registration();
        if let Some(f) = &found {
            if !self.is_ours(f) {
                log(format!("      ReShade's OpenXR layer is already registered ({f}); reusing it"));
                return Ok((f.clone(), false));
            }
        }
        let d = layer_dir();
        vk::mkdirs(&d)?;
        let r = vk::extract(setup, DLL, &pp::pjoin(&d, DLL)).and_then(|_| vk::extract(setup, MANIFEST, &pp::pjoin(&d, MANIFEST)));
        if let Err(e) = r {
            if e.isa("OSError") {
                // The DLL is shared with the Vulkan layer: a running Vulkan
                // or OpenXR program holds it open and the write is refused.
                return Err(PyErr::new(
                    "RuntimeError",
                    format!("{DLL} is in use by a running Vulkan or OpenXR program - close it and install again ({})", e.msg),
                )
                .from(e));
            }
            return Err(e);
        }
        let manifest = pp::pjoin(&d, MANIFEST);
        vk::rewrite_manifest(&manifest, "api_layer", &[("library_path", &format!(".\\{DLL}"))])?;
        if found.is_some() {
            // Ours already: the files are refreshed, the registration stands.
            log(format!("      ReShade's OpenXR layer is registered for this user ({manifest})"));
            return Ok((manifest, false));
        }
        if let Err(e) = self.register(&manifest) {
            return Err(PyErr::new("RuntimeError", format!("Could not register the OpenXR layer: {}", e.msg)).from(e));
        }
        log(format!("      registered {LAYER_NAME} for this user"));
        log(format!("      {manifest}"));
        Ok((manifest, true))
    }

    /// Remove only a registration we created. True when one was removed.
    pub fn unregister(&mut self) -> bool {
        let key = self.key.clone();
        let target = pp::pjoin(&layer_dir(), MANIFEST);
        self.reg.delete(Hive::User, &key, 0, ALL_ACCESS, &target).is_ok()
    }
}
