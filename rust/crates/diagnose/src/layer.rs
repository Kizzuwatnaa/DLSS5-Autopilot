//! core/diagnose/layer.py: whether ReShade reaches this install as a Vulkan
//! layer, and what that says.
//!
//! On the DXVK route (and a native Vulkan game) there is no proxy DLL in the
//! folder: ReShade is a registry entry the Vulkan loader reads, and the DLLs
//! beside the exe are DXVK's. So "our DLLs are in the process and ReShade is
//! not" means the layer never reached the game, not a missing proxy (#238).

use std::collections::BTreeSet;

use dlss5_core::py::err::PyResult;
use dlss5_core::py::json::{py_eq, Dict, J};
use dlss5_core::py::int::PyInt;

use crate::{g, items_or_empty, model, pname, s, Machine};

/// Does ReShade reach this install as a Vulkan layer, not a proxy DLL?
pub fn through_layer(man: &Dict) -> bool {
    g(man, "dxvk").truthy() || crate::is_str(g(man, "proxy"), model::VULKAN_LAYER)
}

/// An add-on in the process means ReShade DID load: not a layer problem.
pub fn addon_in(names: &J) -> PyResult<bool> {
    for n in items_or_empty(names)? {
        let l = s(&n).to_lowercase();
        if l.ends_with(".addon32") || l.ends_with(".addon64") {
            return Ok(true);
        }
    }
    Ok(false)
}

/// A 32-bit install whose layer name the 64-bit one already holds (#31, #2).
pub fn layer_clash(m: &dyn Machine, man: &Dict) -> Option<String> {
    if !py_eq(g(man, "bitness"), &J::Int(PyInt::from_i64(32))) {
        return None;
    }
    m.name_clash().ok().flatten()
}

/// What was in the process, what was not, and what to do about it (#238).
pub fn layer_detail(loaded: &[String], missing: &[String], man: &Dict, tense: &str) -> PyResult<String> {
    let dxvk: BTreeSet<String> = dxvk_files(man)?.iter().map(|d| pname(d).to_lowercase()).collect();
    let names: Vec<String> = loaded.iter().map(|p| pname(p)).collect();
    let set: BTreeSet<String> = names.iter().cloned().collect();
    let mut said = set.into_iter().collect::<Vec<_>>().join(", ");
    if !dxvk.is_empty() && names.iter().all(|n| dxvk.contains(&n.to_lowercase())) {
        said.push_str(" (DXVK's, on this route - not ReShade's)");
    }
    let mut out = format!("Loaded {tense}: {said}. ");
    let gone: BTreeSet<String> = missing.iter().map(|m| pname(m)).collect();
    let gone = gone.into_iter().collect::<Vec<_>>().join(", ");
    if !gone.is_empty() {
        out.push_str(&format!("Not in the process: {gone}. "));
    }
    out.push_str(
        "ReShade reaches this game as a Vulkan layer, and the layer \
writes its log the moment it loads - so it is not reaching \
the game. Its registration is per user and per architecture: \
install again with this version to rewrite it, and start the \
game once more. A game that runs as administrator does not \
read the per-user registration at all: for that one, install \
again with this tool run as administrator. If there is still \
no log, another Vulkan \
layer on this PC (an overlay, a capture tool, another ReShade \
install) is the next thing to rule out - say so in an issue \
with this report.",
    );
    Ok(out)
}

/// The DXVK DLLs this install wrote, from the recorded file list, subfolder
/// included: a Source game takes DXVK in bin (#224). host64/dxgi.dll is
/// the 32-bit helper's ReShade, not DXVK.
pub fn dxvk_files(man: &Dict) -> PyResult<Vec<String>> {
    if !g(man, "dxvk").truthy() {
        return Ok(Vec::new());
    }
    let mut out: Vec<String> = Vec::new();
    for f in items_or_empty(g(man, "files"))? {
        let J::Str(f) = f else { continue };
        let low = f.replace('\\', "/").to_lowercase();
        let (head, base) = match low.rfind('/') {
            Some(i) => (&low[..i], &low[i + 1..]),
            None => ("", low.as_str()),
        };
        if dlss5_dxvk::ALL_FILES.contains(&base) && dlss5_dxvk::TARGET_DIRS.contains(&head) && !out.contains(&low) {
            out.push(low.clone());
        }
    }
    Ok(out)
}
