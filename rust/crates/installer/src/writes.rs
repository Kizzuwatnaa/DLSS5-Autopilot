//! install() phase 2: from the first write on (installer.py 3117-).
//! install_pre = 3117-3317, the notes and warnings, the hand-OptiScaler
//! move, _clear_stale_reshade and the late refusals, plus the helpers they
//! write through (_backup).

use serde_json::Value;

use super::*;

pub(crate) fn with_name(p: &str, name: &str) -> String {
    pp::pjoin(&pp::parent(p), name)
}

fn rel_or_abs(p: &str, root: &str) -> String {
    relative_to(p, root).unwrap_or_else(|| pp::pathlib_str(p))
}

/// Preserve the game's own file before overwriting it (installer.py 681).
///
/// A file a PREVIOUS install of ours wrote is not the game's: backing one
/// up made uninstall RESTORE it instead of deleting it.
pub fn backup(dst: &str, rep: &mut Report, root: &str) -> PyResult<()> {
    if !pyfs::is_file(dst)? {
        return Ok(());
    }
    let dname = pp::name(dst);
    let bak = with_name(dst, &format!("{dname}{BACKUP_SUFFIX}"));
    let rel = rel_or_abs(&bak, root);
    // A .trex outside the install folder is recorded by absolute path.
    let key = rel_or_abs(dst, root);
    if rep.preinstalled.contains(&key.replace('\\', "/")) {
        // Ours from last time: the game's original may already sit beside it
        // from the FIRST install, and the new record has to carry it (#148).
        let relf = rel.replace('\\', "/");
        if pyfs::is_file(&bak)? && !rep.written.iter().any(|w| w.replace('\\', "/") == relf) {
            rep.written.push(rel);
        }
        return Ok(());
    }
    // A backup left by an older release sits under a different suffix.
    for old_s in LEGACY_BACKUP_SUFFIXES {
        let legacy = with_name(dst, &format!("{dname}{old_s}"));
        if pyfs::is_file(&legacy)? && !pyfs::exists(&bak)? && dlss5_ownfg::rename(&legacy, &bak).is_ok() {
            rep.notes.push(format!("adopted an older backup of {dname}"));
        }
    }
    if pyfs::exists(&bak)? {
        // Already backed up by an earlier install: never copy again, but the
        // entry must still go into this manifest.
        if !rep.written.contains(&rel) {
            rep.written.push(rel);
            rep.notes.push(format!("existing backup of {dname} kept"));
        }
        return Ok(());
    }
    match pyfs::copy2(dst, &bak) {
        Ok(()) => {
            rep.written.push(rel);
            rep.notes.push(format!("backed up the game's own {dname}"));
            Ok(())
        }
        Err(e) if e.isa("OSError") => Ok(()),
        Err(e) => Err(e),
    }
}

/// Move every ReShade proxy that is not the one being installed out of
/// ReShade's reach (installer.py 2605). keep "" takes ALL of them out (the
/// REMIX route). d3d9.dll in a Remix game IS the runtime stub: never touched.
pub fn clear_stale_reshade(root: &str, keep: &str, rep: &mut Report, log: &mut dyn FnMut(&str)) -> PyResult<()> {
    for name in RESHADE_PROXIES {
        if name == keep {
            continue;
        }
        let p = pp::pjoin(root, name);
        if !is_reshade(&p) {
            continue;
        }
        if name.to_lowercase() == "d3d9.dll" && dlss5_remix::is_remix_game(Path::new(root)) {
            continue;
        }
        let r = (|| -> PyResult<()> {
            if rep.preinstalled.iter().any(|x| x == name) {
                let aside = with_name(&p, &format!("{name}{ORPHAN_SUFFIX}"));
                if pyfs::exists(&aside)? {
                    pyfs::unlink(&p)?;
                } else {
                    dlss5_ownfg::rename(&p, &aside)?;
                    rep.written.push(pp::name(&aside));
                }
            } else {
                backup(&p, rep, root)?;
                pyfs::unlink(&p)?;
            }
            Ok(())
        })();
        match r {
            Ok(()) => {}
            Err(e) if e.isa("OSError") => {
                log(&format!(
                    "      could not move {name} aside ({}) - if the game will not start, remove it by hand",
                    e.msg
                ));
                continue;
            }
            Err(e) => return Err(e),
        }
        rep.notes.push(format!("moved aside a second ReShade copy: {name}"));
        log(&format!(
            "      moved {name} out of the way - a second ReShade under another name would stop the game from starting"
        ));
    }
    Ok(())
}

/// What install() has decided by the time the previous route comes out.
pub struct Pre {
    pub g: Game,
    pub opt: Options,
    pub root: String,
    pub x64: bool,
    pub steps: Vec<String>,
    pub dxvk_from: String,
    pub proxy: String,
    pub host: String,
    pub trex: Option<String>,
    pub flavour: &'static str,
    pub swap: bool,
    pub level: String,
    /// Python rebound `opt` to a copy (the OpenGL VORT switch): mutations
    /// after that no longer reach the caller's object.
    pub copied: bool,
    /// The amd route: everything fetched and made before the first write.
    pub amd: Option<dlss5_amdnr::Ready>,
    /// 3.0: the person's own files, and the record's "test without DLSS".
    pub own: OwnPrep,
    /// The foveated route: the checked package and what goes where.
    pub fov: Option<crate::routes::FovReady>,
}

fn tag_text(v: &Value) -> String {
    match v {
        Value::String(s) => s.clone(),
        Value::Null => "None".into(),
        other => other.to_string(),
    }
}

/// install() 3117-3317. The writes (the hand OptiScaler under the proxy
/// name, the ReShade copies under other names) come BEFORE the late
/// refusals, exactly as in Python (HANDOFF findings): those raise outside
/// the try, with no rollback and no record.
pub fn install_pre(
    g: &Game,
    caller_opt: &mut Options,
    rep: &mut Report,
    step: &mut dyn FnMut(usize, usize, &str) -> PyResult<()>,
    prog: &mut dyn FnMut(i64, &str),
    log: &mut dyn FnMut(&str),
) -> PyResult<Pre> {
    let root = g.install_dir();
    let x64 = is_n(&g.bitness, 64);
    let mut opt = caller_opt.clone();
    let mut copied = false;
    let (p2, p3, p4) = (PyInt::from_i64(2), PyInt::from_i64(3), PyInt::from_i64(4));
    if opt.path == FEEDER && is(&g.api, "OpenGL") && (opt.provider == p3 || opt.provider == p4) {
        // LumeniteFX reads 0% motion under OpenGL (perseval-BLR, six GL
        // games); VORT's optical flow is what works there.
        opt.provider = p2;
        copied = true;
        log("      OpenGL game: motion vectors from VORT (LumeniteFX gives none on GL)");
    }
    let dxvk_from = dxvk_api(g, &opt);
    let steps = plan(g, &opt)?; // counted before the switch: DXVK is a step
    let g = via_dxvk(g, &opt);
    let mut proxy = if opt.path == AMD { "dxgi.dll".to_string() } else { proxy_name(&g.api, &opt.reshade_proxy) };
    let host = pp::pjoin(&root, HOST_DIR);
    let (trex, flavour, swap) = if opt.path == ROUTE_REMIX { remix_state(&g, &opt) } else { (None, "", false) };
    if opt.path == ROUTE_REMIX || opt.path == FOVEATED {
        // d3d9.dll here belongs to Remix; nothing of ours is a proxy DLL.
        // The foveated route has no ReShade: its loader's name comes later.
        proxy = String::new();
    }
    if headset_only(&g, &opt) {
        proxy = String::new(); // VR headset mode: the OpenXR layer only
    }
    let ups = if opt.native_dlss { "" } else { opt.upscaler.as_str() };
    let (level, why_rel) = reliability(&g, &opt.path, ups, swap);
    if level != STABLE {
        rep.warnings.push(format!("{level}: {why_rel}"));
    }

    // Two executables in one folder share one install: say so.
    let other = games::recorded_exe(&root)?;
    if let (Some(other), Some(exe)) = (other.filter(|o| !o.is_empty()), &g.exe) {
        if other.to_lowercase() != pp::name(exe).to_lowercase() {
            rep.notes.push(format!(
                "this folder was already set up for {other}; both executables share these files, and uninstalling \
either removes them for both"
            ));
            log(&format!("      note: {other} in this folder uses the same files"));
        }
    }

    // Unreal and CryEngine games run from a subfolder: say so.
    if let (Ok(a), Ok(b)) = (pyfs::resolve(&root), pyfs::resolve(&g.folder)) {
        if a.to_lowercase() != b.to_lowercase() {
            if let Some(rel_dir) = relative_to(&root, &g.folder) {
                log(&format!(
                    "      installing into {rel_dir} - the game runs from there (the exe in the root is a launcher). \
Start it from the store as usual."
                ));
                rep.notes.push(format!(
                    "files are in {rel_dir}, beside the executable the game actually runs; start it from the store as usual"
                ));
            }
        }
    }

    let first = |s: &str| s.split('.').next().unwrap_or("").to_string();
    let lw = launcher_warning(&g);
    if !lw.is_empty() {
        log(&format!("      !! {}", first(&lw)));
        rep.warnings.push(lw);
    }
    let hw = hook_warning(&root, &opt.path);
    if !hw.is_empty() {
        log(&format!("      !! {}", first(&hw)));
        rep.warnings.push(hw);
    }
    let mm = crate::mod_manager_warning(&root, &crate::cheeky_names(&g, &opt)?);
    if !mm.is_empty() {
        log(&format!("      !! {}", mm.split(':').next().unwrap_or("")));
        rep.warnings.push(mm);
    }
    let ac = dlss5_anticheat::detect(Path::new(&root), Path::new(&g.folder));
    if ac.present() {
        rep.warnings.push(format!(
            "{} detected ({}). ReShade add-ons and anti-cheat do not coexist: expect the game not to start, or \
nothing to happen, or a ban. Do not use this online.",
            ac.summary(),
            ac.evidence.join(", ")
        ));
        log(&format!("      !! {} detected - see the warning above", ac.summary()));
    }
    if opt.path != ROUTE_REMIX && dlss5_reengine::detected(Path::new(&root)) {
        rep.warnings.push(dlss5_reengine::message());
        log("      !! RE Engine game detected - ReShade's add-on support is documented to crash this engine; see the \
warning above");
    }

    // The amd route: refused, fetched and made before the first write (a
    // hand OptiScaler moved aside, a second ReShade cleared) and before the
    // previous route is taken out.
    let mut amd = None;
    if opt.path == AMD {
        let why_amd = amd_refusal(&g, &opt);
        if !why_amd.is_empty() {
            return Err(install_error(why_amd));
        }
        step(0, steps.len(), AMD_STEP_PREPARE)?;
        log(&format!("[1/{}] {AMD_STEP_PREPARE}", steps.len()));
        let api = if g.api.truthy() { Some(jstr(&g.api)) } else { None };
        let bits = if is_n(&g.bitness, 64) { 64 } else { 32 };
        let n = net();
        let mut dl = |url: &str, fname: &str| crate::route::dl_with(&mut *prog, url, fname);
        match dlss5_amdnr::prepare(&n, api.as_deref(), bits, opt.native_dlss, &opt.upscaler,
                                   opt.dlssnr.as_deref().unwrap_or(""), &mut dl, &mut *log) {
            Ok(r) => {
                if let J::Dict(d) = &mut rep.components {
                    d.set(J::s("dlssnr-amd"), J::s(&r.tag));
                }
                amd = Some(r);
            }
            Err(e) => {
                // Nothing was written, so nothing is rolled back.
                if dlss5_net::net::is_disk_full(Some(&e)) {
                    let cache = n.cache.to_string_lossy().into_owned();
                    let msg = dlss5_net::net::disk_full_message(&e, Some(&root), Some(&cache));
                    return Err(install_error(format!("Nothing was written into the game folder.\n\n{msg}")).from(e));
                }
                let said = if e.msg.is_empty() { e.cls.clone() } else { e.msg.clone() };
                return Err(install_error(format!("Nothing was written into the game folder.\n\n{said}")).from(e));
            }
        }
    }

    // The foveated route: the same rule - refused, fetched and checked
    // against its pinned SHA-256 before the first write and before the
    // previous route is taken out.
    let mut fov = None;
    if opt.path == FOVEATED {
        let why_fov = crate::foveated_refusal(&g, &opt)?;
        if !why_fov.is_empty() {
            return Err(install_error(why_fov));
        }
        step(0, steps.len(), FOVEATED_STEP_PREPARE)?;
        log(&format!("[1/{}] {FOVEATED_STEP_PREPARE}", steps.len()));
        let loader = crate::foveated_loader(&root)?;
        let mut dl = |url: &str, fname: &str| crate::route::dl_with(&mut *prog, url, fname);
        match crate::routes::foveated_prepare(&g, &root, &loader, &mut dl, &mut *log) {
            Ok(r) => fov = Some(r),
            Err(e) => {
                let n = net();
                if dlss5_net::net::is_disk_full(Some(&e)) {
                    let cache = n.cache.to_string_lossy().into_owned();
                    let msg = dlss5_net::net::disk_full_message(&e, Some(&root), Some(&cache));
                    return Err(install_error(format!("Nothing was written into the game folder.\n\n{msg}")).from(e));
                }
                let said = if e.msg.is_empty() { e.cls.clone() } else { e.msg.clone() };
                return Err(install_error(format!("Nothing was written into the game folder.\n\n{said}")).from(e));
            }
        }
    }

    // Is another injector already in place? Our own file under that name
    // is not one: the previous route's uninstall takes it out (gate 2.1.0).
    // FIXED (late-refusals, HIGH): only DECIDED here; the hand-installed
    // OptiScaler is moved aside, and stale ReShade copies cleared, after
    // every refusal below. core/ did both first, so a refusal (feeder on
    // DX10 with an old tag, built-in vectors / helper mode on an old tag,
    // GITC-Uplift with an old cached ReShade) left the person's own
    // OptiScaler deleted with no record to put it back.
    let existing = if proxy.is_empty() { root.clone() } else { pp::pjoin(&root, &proxy) };
    let mut move_opti = false;
    if opt.path != OPTI
        && opt.path != ROUTE_REMIX
        && pyfs::is_file(&existing)?
        && !is_reshade(&existing)
        && !previously_ours(&root)?.contains(&proxy)
    {
        if dlss5_optiscaler::is_optiscaler(&existing) {
            move_opti = true;
        } else {
            return Err(install_error(format!(
                "{proxy} already exists but is not ReShade (DXVK, Special K or another injector?). Remove it first, \
then try again."
            )));
        }
    }

    // Read before anything is written: what is here that we put here.
    rep.preinstalled = previously_ours(&root)?;

    let n = net();
    if opt.path == FEEDER && is(&g.api, "DX10") {
        // Only feeder 0.13.1+ reaches D3D10 (review, 1.7.0).
        let (tag0, _) = n.resolve_feeder(opt.feeder_prerelease, &opt.feeder_tag)?;
        if sources::feeder_key(tag0.as_str()) < sources::feeder_key(Some(sources::FEEDER_DX10_MIN)) {
            let t = tag_text(&tag0);
            let m = sources::FEEDER_DX10_MIN;
            return Err(install_error(format!(
                "DLSS5-Feeder {t} refuses Direct3D 10 games. Pick {m} or newer in 'feeder build' - that is the first \
build with the D3D10 relay - and install again."
            )));
        }
    }
    let builtin = PyInt::from_i64(dlss5_reshade_ini::BUILTIN);
    if opt.path == FEEDER
        && is_n(&g.bitness, 64)
        && opt.provider == builtin
        && (is(&g.api, "DX10") || is(&g.api, "Vulkan"))
    {
        // Not verified there by the feeder's author: falls back. Python sets
        // it on the caller's own Options object.
        opt.provider = PyInt::from_i64(3);
        if !copied {
            caller_opt.provider = PyInt::from_i64(3);
        }
    }
    let need5 = opt.path == FEEDER && opt.provider == builtin;
    let needh = split(&g, &opt) && is_n(&g.bitness, 64);
    if need5 || needh {
        let tagf = match n.resolve_feeder(opt.feeder_prerelease, &opt.feeder_tag) {
            Ok((t, _)) => t,
            Err(_) => Value::String(String::new()),
        };
        let truthy = !matches!(&tagf, Value::Null) && tagf.as_str() != Some("");
        if truthy && need5 && sources::feeder_key(tagf.as_str()) < sources::feeder_key(Some(dlss5_reshade_ini::BUILTIN_MIN))
        {
            let (t, m) = (tag_text(&tagf), dlss5_reshade_ini::BUILTIN_MIN);
            return Err(install_error(format!(
                "DLSS5-Feeder {t} has no built-in motion vectors - they start with {m}. Pick that or newer in 'feeder \
build', or another motion-vector provider, and install again."
            )));
        }
        if truthy && needh && sources::feeder_key(tagf.as_str()) < sources::feeder_key(Some(FEEDER_HELPER_MIN)) {
            let t = tag_text(&tagf);
            return Err(install_error(format!(
                "DLSS5-Feeder {t} has no 64-bit helper mode - it starts with 1.18.0. Pick a newer 'feeder build', or \
untick 'run DLSS in a helper process', and install again."
            )));
        }
    }

    if opt.path == UPLIFT && (is(&g.api, "Vulkan") || is(&g.api, "OpenGL")) {
        // GITC-Uplift's README: Vulkan and OpenGL need 6.8 or newer (gate 2.1.0).
        let rver = reshade_release(&opt).map(|r| r.0).unwrap_or_default();
        if !rver.is_empty() && vkey(&rver)? < vkey(UPLIFT_RESHADE_MIN)? {
            let api = jstr(&g.api);
            return Err(install_error(format!(
                "GITC-Uplift needs ReShade {UPLIFT_RESHADE_MIN} or newer for {api} games, and the only ReShade this \
PC can get right now is {rver} (reshade.me and GitHub could not be reached). Connect and install again."
            )));
        }
    }

    if opt.path == OPTI {
        // Raised inside the OptiScaler step it came after the previous route
        // was taken out, so a working install was lost (gate 2.0.5).
        let sm = match gpu_detect().1 {
            Some(v) => Value::from(v),
            None => Value::Null,
        };
        let why_card = dlss5_optiscaler::card_refusal(&opt.opti_build, &sm);
        if !why_card.is_empty() {
            return Err(install_error(why_card));
        }
        let why_fg = own_fg_refusal(&root, &opt)?;
        if !why_fg.is_empty() {
            return Err(install_error(why_fg));
        }
    }
    // 3.0: crash protection, test without DLSS and the person's own files -
    // all decided, and refused, before the previous route is taken out.
    let (own, replaced) = wave_b_pre(&g, &mut opt, &root, rep, log)?;
    if replaced {
        copied = true; // Python rebinds opt to a copy
    }
    // The first writes of the install: every refusal is behind us.
    if move_opti {
        // A hand-installed OptiScaler under the name ReShade needs:
        // backed up (uninstall puts it back) and moved out of the way.
        backup(&existing, rep, &root)?;
        pyfs::unlink(&existing)?;
        for extra in [dlss5_optiscaler::FORWARDER, dlss5_optiscaler::INI] {
            let p_ = pp::pjoin(&root, extra);
            if pyfs::is_file(&p_)? {
                backup(&p_, rep, &root)?;
                pyfs::unlink(&p_)?;
            }
        }
        rep.notes.push(format!(
            "an OptiScaler installed by hand as {proxy} was backed up and moved aside - two injectors cannot \
share the name"
        ));
        log(&format!("      {proxy} was OptiScaler (not installed by this tool) - backed up and moved aside"));
    }
    // A ReShade left under ANOTHER name would be loaded as a second copy
    // (MGS V did not start). On the Remix route every one has to go.
    // The foveated route installs no ReShade and leaves one that is not
    // ours where it is: its loader then goes in as version.dll.
    if opt.path != OPTI && opt.path != FOVEATED {
        let keep = if opt.path == ROUTE_REMIX { String::new() } else { proxy.clone() };
        clear_stale_reshade(&root, &keep, rep, log)?;
    }
    Ok(Pre {
        g, opt, root, x64, steps, dxvk_from, proxy, host, trex, flavour, swap, level: level.to_string(), copied, amd,
        own, fov,
    })
}
