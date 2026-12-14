//! The in-game probe add-on (dlss5-probe.addon64/32) on the routes where
//! ReShade loads: installer._place_probe and probe_source.

use std::sync::Mutex;

use super::*;
use dlss5_reshade_ini::py_err as ini_e;

static PROBE64: &[u8] = include_bytes!(concat!(env!("OUT_DIR"), "/dlss5-probe.addon64"));
static PROBE32: &[u8] = include_bytes!(concat!(env!("OUT_DIR"), "/dlss5-probe.addon32"));

static HP_FX: &[u8] = include_bytes!("../../../../shaders/DLSS5_HighlightProtect.fx");

/// The routes highlight protect goes in on.
pub const HP_ROUTES: [&str; 2] = [FEEDER, BRIDGE];

/// Where DLSS5_HighlightProtect.fx is read from: None is the copy this build
/// carries (embedded from src/shaders). A test points it at a folder.
pub static HP_DIR: Mutex<Option<String>> = Mutex::new(None);

/// DLSS5_HighlightProtect.fx as this build carries it, or None.
pub fn hp_source() -> Option<ProbeSrc> {
    match HP_DIR.lock().unwrap().clone() {
        Some(d) => {
            let p = pp::pjoin(&pp::pathlib_str(&d), dlss5_reshade_ini::HP_EFFECT);
            match std::fs::metadata(&p) {
                Ok(m) if m.is_file() && m.len() > 0 => Some(ProbeSrc::File(p)),
                _ => None,
            }
        }
        None => (!HP_FX.is_empty()).then_some(ProbeSrc::Bytes(HP_FX)),
    }
}

/// installer._place_highlight_protect: the shader under reshade-shaders
/// (recorded) and its technique on or off in ReShadePreset.ini.
pub fn place_highlight_protect(root: &str, opt: &Options, rep: &mut Report, c: &mut Ctx) -> PyResult<()> {
    let rel = format!("reshade-shaders\\Shaders\\{}", dlss5_reshade_ini::HP_EFFECT);
    let fx = pp::pjoin(root, &rel);
    let rootp = Path::new(root);
    let preset = pp::pjoin(root, "ReShadePreset.ini");
    if !opt.highlight_protect {
        let mine = rep.preinstalled.iter().any(|x| x.replace('/', "\\").to_lowercase() == rel.to_lowercase());
        if mine && pyfs::is_file(&fx)? {
            match pyfs::unlink(&fx) {
                Ok(()) => c.log(&format!("      removed {} (highlight protect is off)", dlss5_reshade_ini::HP_EFFECT)),
                Err(e) if e.isa("OSError") => {
                    c.log(&format!("      could not remove {} ({})", dlss5_reshade_ini::HP_EFFECT, e.msg))
                }
                Err(e) => return Err(e),
            }
        }
        if pyfs::is_file(&preset)? {
            ini_e(dlss5_reshade_ini::write_highlight_protect(rootp, false, &J::Null), &preset)?;
        }
        return Ok(());
    }
    let Some(src) = hp_source() else {
        c.log(&format!(
            "      {}: this build carries no highlight protect shader - skipped",
            dlss5_reshade_ini::HP_EFFECT
        ));
        rep.warnings.push("highlight protect is not in this build - skipped".into());
        return Ok(());
    };
    match src {
        ProbeSrc::File(f) => copy(&f, &fx, rep, root)?,
        ProbeSrc::Bytes(b) => {
            pyfs::mkdirs(&pp::parent(&fx))?;
            backup(&fx, rep, root)?;
            pyfs::write_bytes(&fx, b)?;
            rep.written.push(rel.clone());
        }
    }
    if opt.path != FEEDER {
        ini_e(dlss5_reshade_ini::write_shader_paths(rootp), &pp::pjoin(root, "ReShade.ini"))?;
        if !rep.written.iter().any(|x| x == "ReShadePreset.ini") {
            backup(&preset, rep, root)?;
            rep.written.push("ReShadePreset.ini".into());
        }
    }
    let mut dials = Dict::new();
    for (k, v) in [("strength", opt.highlight_strength), ("threshold", opt.highlight_threshold)] {
        let d = hp_dial(Some(&J::Int(PyInt::from_i64(v))));
        if d >= 0 {
            dials.set(J::s(k), J::Int(PyInt::from_i64(d)));
        }
    }
    for line in ini_e(dlss5_reshade_ini::write_highlight_protect(rootp, true, &J::Dict(dials)), &preset)? {
        c.log(&format!("      {line}"));
    }
    Ok(())
}

/// Where the built probe add-ons are read from: None is the copy this build
/// carries (embedded from src/probe/out). A test points it at a folder.
pub static PROBE_DIR: Mutex<Option<String>> = Mutex::new(None);

pub enum ProbeSrc {
    File(String),
    Bytes(&'static [u8]),
}

/// The probe add-on for this architecture, or None when this build has none.
pub fn probe_source(x64: bool) -> Option<ProbeSrc> {
    let name = if x64 { dlss5_probe::ADDON64 } else { dlss5_probe::ADDON32 };
    let dir = PROBE_DIR.lock().unwrap().clone();
    match dir {
        Some(d) => {
            let p = pp::pjoin(&pp::pathlib_str(&d), name);
            match std::fs::metadata(&p) {
                Ok(m) if m.is_file() && m.len() > 0 => Some(ProbeSrc::File(p)),
                _ => None,
            }
        }
        None => {
            let b = if x64 { PROBE64 } else { PROBE32 };
            (!b.is_empty()).then_some(ProbeSrc::Bytes(b))
        }
    }
}

/// The in-game probe beside ReShade, the game's architecture; an earlier
/// copy of ours that is not wanted any more (switched off, the other
/// architecture) is taken out, so the record does not carry it forward.
pub fn place_probe(root: &str, x64: bool, opt: &Options, rep: &mut Report, c: &mut Ctx) -> PyResult<()> {
    let want = if x64 { dlss5_probe::ADDON64 } else { dlss5_probe::ADDON32 };
    for n in dlss5_probe::ADDONS {
        let p = pp::pjoin(root, n);
        if (n != want || !opt.probe) && rep.preinstalled.iter().any(|x| x == n) && pyfs::is_file(&p)? {
            match pyfs::unlink(&p) {
                Ok(()) => c.log(&format!("      removed {n} (the in-game probe, not wanted here now)")),
                Err(e) if e.isa("OSError") => c.log(&format!("      could not remove {n} ({})", e.msg)),
                Err(e) => return Err(e),
            }
        }
    }
    if !opt.probe {
        return Ok(());
    }
    let Some(src) = probe_source(x64) else {
        c.log(&format!("      {want}: this build carries no probe add-on - skipped"));
        return Ok(());
    };
    let dst = pp::pjoin(root, want);
    match src {
        ProbeSrc::File(f) => copy(&f, &dst, rep, root)?,
        ProbeSrc::Bytes(b) => {
            pyfs::mkdirs(&pp::parent(&dst))?;
            backup(&dst, rep, root)?;
            pyfs::write_bytes(&dst, b)?;
            rep.written.push(want.to_string());
        }
    }
    c.log(&format!("      {want} (in-game probe: the 'DLSS 5 Autopilot' tab in ReShade's overlay)"));
    let key = dlss5_reshade_ini::overlay_key_name_py("Home")?;
    rep.notes.push(format!(
        "In the game, ReShade's overlay ({key}) has a 'DLSS 5 Autopilot' tab: frames drawn, works / does not \
work, an on/off screenshot and a 60 s benchmark."
    ));
    Ok(())
}
