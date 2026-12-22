//! The routes that do not go through ReShade's middle: RTX Remix (installer.py
//! 3409-3606) and OptiScaler (3608-3826, _place_own_fg 1429), and the two
//! ReShade routes with parts of their own: standalone (3968-4012, the dlssg
//! step 4254) and GITC-Uplift (_install_uplift 1331).

use serde_json::Value;

use super::*;
use dlss5_net::net as dnet;
use dlss5_reshade_ini::py_err as ini_e;
use dlss5_net::sources::Entry;

fn oserr(e: &PyErr) -> bool {
    e.isa("OSError")
}

fn sv(v: &Value) -> String {
    match v {
        Value::String(s) => s.clone(),
        Value::Null => "None".into(),
        other => other.to_string(),
    }
}

fn rel_rec(p: &str, root: &str) -> String {
    relative_to(p, root).unwrap_or_else(|| pp::pathlib_str(p))
}

/// _install_amd: copy what amdnr.prepare() made ready into the game folder,
/// each file recorded, the game's own copy of a name backed up first.
pub fn install_amd(
    root: &str,
    amd: &dlss5_amdnr::Ready,
    rep: &mut Report,
    c: &mut Ctx,
    hud: bool,
    nr_off: bool,
) -> PyResult<()> {
    use dlss5_amdnr as a;
    c.begin(AMD_STEP_FILES)?;
    let mut amd_ini = amd.ini.clone();
    if hud || nr_off {
        let (text, lost) = amd_switches(&amd.ini, hud, nr_off);
        amd_ini = text;
        for k in &lost {
            rep.warnings.push(format!(
                "{} has no [{AMD_SECTION}] {k} - its layout changed, so it was not set",
                a::INI
            ));
        }
        if hud && !lost.iter().any(|k| k == AMD_HOOK_KEY) {
            c.log(&format!("      [{AMD_SECTION}] {AMD_HOOK_KEY} = 1 - before the upscaler, the HUD untouched"));
        }
        if nr_off && !lost.iter().any(|k| k == AMD_SWITCH_KEY) {
            c.log(&format!("      [{AMD_SECTION}] {AMD_SWITCH_KEY} = 0 - test without DLSS 5"));
            rep.notes.push(NR_OFF_NOTE.into());
        }
    }
    let rows = &amd.files;
    let write_text = |dest: &str, text: &str| pyfs::write_bytes(dest, text.as_bytes());
    for (k, (src, rel)) in rows.iter().enumerate() {
        let dest = pp::pjoin(root, rel);
        backup(&dest, rep, root)?;
        pyfs::mkdirs(&pp::parent(&dest))?;
        if rel == "OptiScaler.ini" && !amd.opti_ini.is_empty() {
            write_text(&dest, &amd.opti_ini)?;
        } else {
            pyfs::copyfile(&src.to_string_lossy(), &dest)?;
        }
        rep.written.push(pp::pathlib_str(rel));
        if k % 200 == 0 {
            (c.prog)((k * 100 / rows.len().max(1)) as i64, rel);
        }
    }
    if amd.sub == a::SUB_OPTI && !rows.iter().any(|(_, r)| r == "OptiScaler.ini") {
        let dest = pp::pjoin(root, "OptiScaler.ini");
        backup(&dest, rep, root)?;
        write_text(&dest, &amd.opti_ini)?;
        rep.written.push("OptiScaler.ini".into());
    }
    c.log(&format!("      {} files of DLSSNR-AMD {} ({} route)", rows.len(), amd.tag, amd.sub));
    c.begin(a::INI)?;
    for rel in [a::INI.to_string(), format!("{}/dlssnr-amd.default.ini", a::DIR)] {
        let dest = pp::pjoin(root, &rel);
        backup(&dest, rep, root)?;
        pyfs::mkdirs(&pp::parent(&dest))?;
        pyfs::write_bytes(&dest, amd_ini.as_bytes())?;
        rep.written.push(pp::pathlib_str(&rel));
    }
    c.log(&format!("      [Network] Model = {}", amd.model));
    rep.notes.push(format!("dlssnr-amd version: {} ({})", amd.tag, amd.sub));
    rep.notes.push(format!(
        "networks installed: {}; games start with {} ([Network] Model in {}).",
        amd.networks.join(", "),
        amd.model,
        a::INI
    ));
    rep.notes.extend(amd.notes.iter().cloned());
    if amd.sub == a::SUB_OPTI {
        rep.notes.push(
            "DLSSNR-AMD runs as an OptiScaler plugin: turn DLSS, FSR or XeSS on in the game's own settings. End \
opens NR Control (every NR setting); Insert opens OptiScaler's menu (upscaling and frame generation only)."
                .into(),
        );
    } else {
        let key = dlss5_reshade_ini::overlay_key_name_py("Home")?;
        rep.notes.push(format!(
            "DLSSNR-AMD runs through ReShade: its settings are on ReShade's Add-ons page ({key} opens ReShade), \
or in {}.",
            a::INI
        ));
    }
    rep.notes.push(format!("Its log is {} in the game folder.", a::LOG));
    Ok(())
}

fn comp_set(rep: &mut Report, k: &str, v: J) {
    if let J::Dict(d) = &mut rep.components {
        d.set(J::s(k), v);
    }
}

fn discard(v: &mut Vec<String>, x: &str) {
    v.retain(|y| y != x);
}

fn want(o: &Option<String>) -> Option<&str> {
    o.as_deref().filter(|w| !w.is_empty())
}

fn rel_of(p: &str, root: &str) -> PyResult<String> {
    relative_to(p, root).ok_or_else(|| PyErr::new("ValueError", ""))
}

/// The family a catalog lists, or KeyError as `catalog[fam]` raises.
fn fam_of(cat: &sources::Catalog, fam: &str) -> PyResult<Vec<Entry>> {
    cat.iter().find(|(k, _)| k == fam).map(|(_, v)| v.clone()).ok_or_else(|| PyErr::new("KeyError", format!("'{fam}'")))
}

fn fam_or_empty(cat: &sources::Catalog, fam: &str) -> Vec<Entry> {
    cat.iter().find(|(k, _)| k == fam).map(|(_, v)| v.clone()).unwrap_or_default()
}

/// The last steps both early routes share inside the try block.
fn finish(g: &Game, opt: &Options, root: &str, rep: &mut Report, proxy: &str, level: &str, c: &mut Ctx) -> PyResult<()> {
    set_gpu_pref(root, g, opt, rep, &mut *c.log)?;
    let rec = write_manifest(root, g, opt, rep, proxy, level, true)?;
    finish_record(rec, rep, &mut *c.log);
    Ok(())
}

// ------------------------------------------------------------------ remix

#[allow(clippy::too_many_arguments)]
pub(crate) fn remix_body(
    g: &Game,
    opt: &Options,
    root: &str,
    proxy: &str,
    level: &str,
    trex: Option<&str>,
    flavour0: &str,
    swap: bool,
    rep: &mut Report,
    c: &mut Ctx,
) -> PyResult<()> {
    let n = net();
    let Some(trex) = trex else {
        return Err(install_error(
            "No RTX Remix runtime (a '.trex' folder) was found in this game. This route is only for a game that \
already has an RTX Remix mod installed.",
        ));
    };
    if flavour0.is_empty() && !swap {
        return Err(install_error(
            "The RTX Remix runtime installed here has no DLSS 5 neural pass - NVIDIA's own runtime has none, and \
only some community forks do.\n\nTurn on 'swap the Remix runtime' to replace it with a build that has the pass. \
That is experimental: a mod's runtime is often a fork carrying fixes for this exact game, and replacing it can \
break them. The old one is backed up either way.",
        ));
    }
    let conf = dlss5_remix::conf_path(Path::new(root), Path::new(trex)).to_string_lossy().into_owned();
    let rt0 = pp::pjoin(trex, dlss5_remix::RUNTIME_DLL);
    let rt0_name = pp::name(&rt0);

    let rec = remix_swap_record(g);
    if !swap && rec.truthy() {
        if remix_runtime_replaced(g, trex) {
            // The mod updated its own runtime, with the pass, since our swap:
            // it is the mod's again, and so is whatever it brought beside it.
            for name in sources::REMIX_RUNTIME_ASSETS {
                let k = rel_rec(&pp::pjoin(trex, name), root).replace('\\', "/");
                discard(&mut rep.preinstalled, &k);
            }
            let stale = with_name(&rt0, &format!("{rt0_name}{BACKUP_SUFFIX}"));
            let aside = with_name(&stale, &format!("{rt0_name}{SUPERSEDED_SUFFIX}"));
            if pyfs::is_file(&stale)? {
                match pyfs::replace(&stale, &aside) {
                    Ok(()) => rep.notes.push(format!(
                        "{} is the runtime this mod had before it updated - delete it if you do not need it",
                        rel_rec(&aside, root)
                    )),
                    // Left under the backup name, uninstall would put the
                    // older runtime back over the mod's.
                    Err(e) if oserr(&e) => match pyfs::unlink(&stale) {
                        Ok(()) => {}
                        Err(e) if oserr(&e) => rep.warnings.push(format!(
                            "{} could not be moved aside ({}) - rename or delete it before uninstalling, or \
uninstall puts an older runtime back",
                            rel_rec(&stale, root),
                            e.msg
                        )),
                        Err(e) => return Err(e),
                    },
                    Err(e) => return Err(e),
                }
            }
            c.log("      the mod has its own DLSS 5 runtime now - left as it is");
        } else {
            // Still the runtime we swapped in: the record keeps saying so,
            // or the next update would not renew it.
            let get = |k: &str| match &rec {
                J::Dict(d) => d.get_str(k).cloned(),
                _ => None,
            };
            comp_set(rep, "remix_runtime", get("remix_runtime").ok_or_else(|| PyErr::new("KeyError", "'remix_runtime'"))?);
            if let Some(st) = get("remix_runtime_stamp").filter(|v| v.truthy()) {
                comp_set(rep, "remix_runtime_stamp", st);
            }
        }
    }

    let mut flavour = flavour0.to_string();
    if swap {
        c.begin("RTX Remix runtime (DLSS 5 build)")?;
        let (rtag, rurls) = n.resolve_remix_runtime()?;
        let rt = rt0.clone();
        if remix_runtime_replaced(g, trex) && pyfs::is_file(&rt)? {
            // The mod put its own runtime there after our swap: that one is
            // now the game's own and replaces the backup of the older one -
            // written beside first, so a full drive never leaves neither.
            let old_bak = with_name(&rt, &format!("{rt0_name}{BACKUP_SUFFIX}"));
            let tmp_bak = with_name(&old_bak, &format!("{}.tmp", pp::name(&old_bak)));
            if let Err(e) = pyfs::copy2(&rt, &tmp_bak).and_then(|_| pyfs::replace(&tmp_bak, &old_bak)) {
                if !oserr(&e) {
                    return Err(e);
                }
                let _ = pyfs::unlink(&tmp_bak);
                return Err(install_error(format!(
                    "Could not back up the mod's own runtime before replacing it ({}). Nothing was replaced.",
                    e.msg
                ))
                .from(e));
            }
            c.log("      the mod updated its own runtime since the last swap - that one is kept as the backup");
        }
        let rts = sv(&rtag);
        for name in sources::REMIX_RUNTIME_ASSETS {
            let u = rurls.get(name).cloned().ok_or_else(|| PyErr::new("KeyError", format!("'{name}'")))?;
            let f = c.dl(u.as_str().unwrap_or(""), &format!("remix-runtime-{rts}-{name}"))?;
            let dst = pp::pjoin(trex, name);
            copy(&f, &dst, rep, root)?;
            c.log(&format!("      {}", rel_rec(&dst, root)));
        }
        c.log(&format!("      dxvk-remix-plus-dlssnr {rts}"));
        if rtag.as_str() == Some("latest") {
            c.log("      (GitHub's API was out of reach; took the newest release by its download redirect)");
        }
        comp_set(rep, "remix_runtime", pyjson::from_serde(&rtag));
        if let Some((size, ns)) = runtime_stamp(&rt) {
            comp_set(
                rep,
                "remix_runtime_stamp",
                J::List(vec![J::Int(PyInt::from_i64(size as i64)), J::Int(PyInt::from_i64(ns as i64))]),
            );
        }
        rep.notes.push(format!("remix runtime version: {rts}"));
        rep.notes.push(
            "the mod's own Remix runtime was replaced with a community build that has the neural pass; the original \
is backed up beside it and 'uninstall' puts it back. If the mod misbehaves after this, that swap is the reason."
                .into(),
        );
        let fl = dlss5_remix::runtime_flavour(Path::new(trex));
        flavour = if fl.is_empty() { dlss5_remix::NEURAL.into() } else { fl.into() };
    }

    c.begin(DLSSNR)?;
    let (card, sm) = gpu_detect();
    let card = card.filter(|x| !x.is_empty());
    if let Some(cd) = &card {
        c.log(&format!("      graphics card: {cd} ({})", dlss5_gpu::label(sm)));
    }
    let catalog = n.rhi_catalog(false)?;
    if let Some(fb) = n.last_fallback() {
        c.log(&format!("      {fb}"));
        if !rep.warnings.contains(&fb) {
            rep.warnings.push(fb);
        }
    }
    let candidates: Vec<Value> = if let Some(e) = &c.own.nr {
        vec![e.clone()]
    } else {
        let nr_fam = fam_of(&catalog, "dlssnr")?;
        match want(&opt.dlssnr) {
            Some(w) => vec![sources::pick(&nr_fam, Some(w))?.to_json()],
            None => dlss5_gpu::order_dlssnr(&nr_fam.iter().map(|e| e.to_json()).collect::<Vec<_>>(), sm)
                .map_err(|c| PyErr::new(c, ""))?,
        }
    };
    let your = card.clone().unwrap_or_else(|| "your card".into());
    let nr_path = pp::pjoin(trex, DLSSNR);
    let mut tried: Vec<String> = Vec::new();
    let mut chosen = None;
    for e in candidates {
        let label = sv(&e["label"]);
        let f = c.dl(e["url"].as_str().unwrap_or(""), &format!("dlssnr-{label}.zip"))?;
        extract(&f, DLSSNR, &nr_path, rep, root)?;
        let (compat, why_gpu) = dlss5_gpu::check(Path::new(&nr_path), sm);
        if compat == Some(false) && !opt.ignore_gpu_mismatch {
            if want(&opt.dlssnr).is_some() {
                return Err(install_error(format!("Build {label} will not run on {your}.\n\n{why_gpu}{}", dlss5_gpu::other_build(&label))));
            }
            tried.push(label.clone());
            c.log(&format!("      skipped {label} - {why_gpu}"));
            continue;
        }
        chosen = Some((label, compat, why_gpu));
        break;
    }
    let Some((label, compat, why_gpu)) = chosen else {
        return Err(install_error(format!(
            "No suitable nvngx_dlssnr build found for {your}.\n\nTried: {}",
            tried.join(", ")
        )));
    };
    let nr_rel = rel_rec(&nr_path, root);
    rep.written.push(nr_rel.clone());
    c.log(&format!("      {nr_rel}  (nvngx_dlssnr {label})"));
    c.log(&format!("      GPU check: {why_gpu}"));
    rep.notes.push(format!("dlssnr version: {label}"));
    comp_set(rep, "dlssnr", J::s(&label));
    if let Some(tier) = dlss5_gpu::tier_note(sm, &label) {
        c.log(&format!("      {tier}"));
        rep.notes.push(tier.into());
    }
    if compat == Some(false) {
        rep.warnings.push(format!("dlssnr {label} does not match your card - installed anyway"));
    }

    c.begin(dlss5_remix::CONF)?;
    let key = dlss5_remix::enable_key(&flavour).map_err(|e| PyErr::new(e.0, ""))?;
    // Whether it ended with a newline decides what uninstall has to put
    // back: set_option adds one when it is missing.
    let had_nl = dlss5_remix::ends_with_newline(Path::new(&conf));
    let crel = rel_rec(&conf, root);
    // FIXED (remix-prior, HIGH): the person's own lines of this key, kept
    // so uninstall puts them back; core/ rewrote such a line in place with
    // nothing recorded and uninstall deleted it. A reinstall over our own
    // record carries that record's lines: the line in the file is ours now.
    let prior = match carried_prior(root, &crel, &key) {
        Some(p) => p,
        None => dlss5_remix::prior_lines(Path::new(&conf), &key),
    };
    if !dlss5_remix::set_option(Path::new(&conf), &key, "True").map_err(|e| PyErr::new(e.0, ""))? {
        return Err(install_error(format!(
            "Could not write {conf}. Close the game and the Remix toolkit, then try again."
        )));
    }
    let mut d = Dict::new();
    d.set(J::s("conf"), J::s(&crel));
    d.set(J::s("key"), J::s(&key));
    d.set(J::s("trex"), J::s(&rel_rec(trex, root)));
    d.set(J::s("flavour"), J::s(&flavour));
    d.set(J::s("conf_final_newline"), J::Bool(had_nl));
    if !prior.is_empty() {
        d.set(J::s(REMIX_PRIOR), J::List(prior.iter().map(|l| J::Str(latin1(l))).collect()));
    }
    rep.remix = J::Dict(d);
    c.log(&format!("      {crel}: {key} = True"));
    c.log("      (that one line; every other setting in rtx.conf is left exactly as it was)");
    rep.notes.push(format!(
        "{key} = True was set in {crel}; 'uninstall' takes that line back out and touches nothing else in the file"
    ));
    rep.notes.push(
        "In game: Alt+X opens the Remix menu -> Developer Settings Menu -> Post-Processing, where the neural pass \
can be toggled. It runs inside the Remix runtime, after DLSS, so the game's own DLSS/RR settings still apply."
            .into(),
    );
    rep.notes.push(
        "No ReShade, no feeder and no add-on go into a Remix game. A ReShade proxy DLL left in this folder crashes \
it before it draws a frame."
            .into(),
    );
    clear_failure(root);
    finish(g, opt, root, rep, proxy, level, c)?;
    let warns: Vec<J> = rep.warnings.iter().map(|w| J::s(w)).collect();
    if !record_lost(&warns) {
        dlss5_prefs::add_install(root).map_err(|c| PyErr::new(c, ""))?;
    }
    (c.prog)(100, "Done");
    Ok(())
}

// ------------------------------------------------------------------ optiscaler

fn sm_json(sm: Option<i64>) -> Value {
    sm.map(Value::from).unwrap_or(Value::Null)
}

/// sources.pick over plain catalog dicts (gpu.order_dlssnr's answer).
fn pick_json(entries: &[Value], want: Option<&str>) -> PyResult<Value> {
    if entries.is_empty() {
        return Err(PyErr::new(
            "Unavailable",
            "The build list came back empty - GitHub could not be reached and nothing is cached yet. Try again in a \
few minutes.",
        ));
    }
    if let Some(w) = want {
        if let Some(e) = entries.iter().find(|e| e["label"].as_str() == Some(w) || e["tag"].as_str() == Some(w)) {
            return Ok(e.clone());
        }
    }
    Ok(entries[0].clone())
}

/// dict(opt.nr): a dict is copied, an empty list is {}.
fn nr_dict(nr: &J) -> PyResult<Dict> {
    match nr {
        J::Dict(d) => Ok(d.clone()),
        J::List(l) if l.is_empty() => Ok(Dict::new()),
        J::Null => Err(PyErr::new("TypeError", "'NoneType' object is not iterable")),
        _ => Err(PyErr::new("TypeError", "")),
    }
}

/// A RuntimeError out of optiscaler is a sentence to read, not a crash.
fn as_install_error(e: PyErr) -> PyErr {
    if e.isa("RuntimeError") {
        install_error(e.msg.clone()).from(e)
    } else {
        e
    }
}

#[allow(clippy::too_many_arguments)]
pub(crate) fn opti_body(
    g: &Game,
    opt: &Options,
    root: &str,
    level: &str,
    oproxy: &mut String,
    rep: &mut Report,
    c: &mut Ctx,
) -> PyResult<()> {
    let n = net();
    c.begin("OptiScaler (DLSS-NR build)")?;
    // A game that ships its own dxgi.dll gets a different proxy name rather
    // than having that file replaced, unless the user picked one.
    *oproxy = opti_proxy_for(root, opt)?;
    if oproxy.as_str() != dlss5_optiscaler::DEFAULT_PROXY && opt.opti_proxy.is_empty() {
        c.log(&format!(
            "      {} is already taken here, installing as {oproxy} instead",
            dlss5_optiscaler::DEFAULT_PROXY
        ));
    }
    let orel = match &c.own.opti {
        Some(o) => o.clone(),
        None => match opti_pinned(opt).map_err(as_install_error)? {
            Some(r) => r,
            None => dlss5_optiscaler::resolve(&n, &opt.opti_build).map_err(as_install_error)?,
        },
    };
    let otag = sv(&orel.0);
    let b = opt.opti_build.as_str();
    let fork_note = if b == dlss5_optiscaler::FORK {
        Some((
            format!("      y4my4my4m's fork, {otag}"),
            "OptiScaler is y4my4my4m's fork of the DLSS-NR build, with multi-frame generation on RTX 40 \
(OptiScaler.ini: [DLSSG] AdaMfgUnlock=true) and its own neural-pass changes. The rest is on the overlay. Development \
builds - if a game misbehaves, install again with the DLSS-NR build.",
        ))
    } else if b == dlss5_optiscaler::PRESR {
        Some((
            format!("      wilsjo2's fork, {otag}"),
            "OptiScaler is wilsjo2's fork of the DLSS-NR build: the neural pass runs before super resolution rather \
than after it, over one to three passes (OptiScaler.ini: Passes=). If it misbehaves, install again with the DLSS-NR \
build.",
        ))
    } else if b == dlss5_optiscaler::JANBLADE {
        Some((
            format!("      Janblade's fork, {otag}"),
            "OptiScaler is Janblade's fork of wilsjo2's build: the neural pass runs before super resolution rather \
than after it, over one to three passes (OptiScaler.ini: Passes=). If it misbehaves, install again with the DLSS-NR \
build.",
        ))
    } else if b == dlss5_optiscaler::JLROUZIES {
        Some((
            format!("      jlrouzies' fork, {otag}"),
            "OptiScaler is jlrouzies' fork of wilsjo2's build: the neural pass runs before super resolution, over one \
to three passes, and the [DlssNr] settings in OptiScaler.ini are applied while the game runs. If it misbehaves, \
install again with the DLSS-NR build.",
        ))
    } else if b == dlss5_optiscaler::PRESR_MFG {
        Some((
            format!("      wilsjo2's fork with RTX 40 MFG, {otag}"),
            "OptiScaler is wilsjo2's RTX 40 MFG package: the neural pass runs before super resolution, over one to \
three passes (OptiScaler.ini: Passes=), and its RTX 40 unlock is switched on ([DLSSG] AdaMfgUnlock=true), so a game \
with its own DLSS frame generation can offer 3x/4x on an RTX 40. If frame generation misbehaves, install again with \
\"wilsjo2's fork\" in 'optiscaler build'.",
        ))
    } else {
        None
    };
    if let Some((line, note)) = fork_note {
        c.log(&line);
        rep.notes.push(note.into());
    }
    let files = {
        let prog = &mut *c.prog;
        let lg = &mut *c.log;
        let urls = c.own.urls.clone();
        let mut dl = |url: &str, fname: &str| -> PyResult<String> { dl_own(&urls, &mut *prog, url, fname) };
        let mut bk = |p: &str| -> PyResult<()> { backup(p, &mut *rep, root) };
        let sys = dlss5_optiscaler::RealSys;
        let octx = dlss5_optiscaler::Ctx { net: &n, sys: &sys };
        dlss5_optiscaler::install(&octx, root, oproxy.as_str(), Some(&mut dl), lg, Some(&mut bk), Some(orel.clone()))
            .map_err(as_install_error)?
    };
    rep.written.extend(files);
    if c.own.opti.is_some() {
        let on = own(opt, "optiscaler").map(|p| pp::name(&p)).unwrap_or_default();
        c.log(&format!("      OptiScaler: your own package ({on})"));
        rep.notes.push(format!("OptiScaler: your own package ({on})"));
    }
    // wilsjo2's package dropped the forwarder in v0.10. One an earlier
    // install of ours put here stays otherwise; a copy with a backup beside
    // it is somebody's own file swapped by us, and is left to uninstall.
    {
        let fw = dlss5_optiscaler::FORWARDER;
        let fwp = pp::pjoin(root, fw);
        if !rep.written.iter().any(|w| w.replace('\\', "/") == fw)
            && rep.preinstalled.iter().any(|p| p.replace('\\', "/") == fw)
            && pyfs::is_file(&fwp).unwrap_or(false)
            && !pyfs::is_file(&pp::pjoin(root, &format!("{fw}{BACKUP_SUFFIX}"))).unwrap_or(false)
        {
            match pyfs::unlink(&fwp) {
                Ok(()) => {
                    c.log(&format!("      removed {fw} - left by an earlier package; this one needs none"));
                    rep.notes.push(format!("removed the old {fw} (this OptiScaler package needs none)"));
                }
                Err(e) if e.isa("OSError") => rep.warnings.push(format!(
                    "could not remove the old {fw} - delete it by hand, this package does not use it"
                )),
                Err(e) => return Err(e),
            }
        }
    }
    // After the files are down, not before (#364): a refused install would
    // otherwise leave a record naming a version this folder never had.
    comp_set(rep, "optiscaler", pyjson::from_serde(&orel.0));
    let sm_ = gpu_detect().1;
    if let Some(note) = dlss5_optiscaler::requirements_note(&sm_json(sm_))? {
        c.log(&format!("      !! {note}"));
        rep.warnings.push(note);
    }

    c.begin("nvngx_dlssnr.dll")?;
    let catalog_ = n.rhi_catalog(false)?;
    let e_ = if let Some(e) = &c.own.nr {
        e.clone()
    } else {
        let nr = fam_of(&catalog_, "dlssnr")?;
        let ordered = dlss5_gpu::order_dlssnr(&nr.iter().map(|e| e.to_json()).collect::<Vec<_>>(), sm_)
            .map_err(|c| PyErr::new(c, ""))?;
        pick_json(&ordered, want(&opt.dlssnr))?
    };
    let label = sv(&e_["label"]);
    let f_ = c.dl(e_["url"].as_str().unwrap_or(""), &format!("dlssnr-{label}.zip"))?;
    let nr_path = pp::pjoin(root, DLSSNR);
    extract(&f_, DLSSNR, &nr_path, rep, root)?;
    rep.written.push(DLSSNR.into());
    let (compat_, why_) = dlss5_gpu::check(Path::new(&nr_path), sm_);
    c.log(&format!("      nvngx_dlssnr {label}"));
    c.log(&format!("      GPU check: {why_}"));
    rep.notes.push(format!("dlssnr version: {label}"));
    comp_set(rep, "dlssnr", J::s(&label));
    if let Some(tier) = dlss5_gpu::tier_note(sm_, &label) {
        c.log(&format!("      {tier}"));
        rep.notes.push(tier.into());
    }
    if compat_ == Some(false) && !opt.ignore_gpu_mismatch {
        return Err(install_error(format!("Build {label} will not run on your card.\n\n{why_}{}", dlss5_gpu::other_build(&label))));
    }

    if opti_needs_dlss(opt) {
        // OptiScaler calls DLSS in place of the game's FSR/XeSS, so the
        // runtime has to be here; a copy put here by hand is kept.
        c.begin("nvngx_dlss.dll")?;
        let dst = pp::pjoin(root, DLSS);
        let game_has = pyfs::is_file(&dst)?
            && !rep.written.iter().any(|w| w == DLSS)
            && !rep.preinstalled.iter().any(|w| w == DLSS);
        if game_has && opt.keep_game_dlss {
            c.log("      a nvngx_dlss.dll is already here, left untouched");
            rep.skipped.push(DLSS.into());
        } else {
            let was_ = pe::file_version(Path::new(&dst));
            let fam = fam_of(&catalog_, "dlss")?;
            let e = place_family(&fam, opt.dlss.as_deref(), &dst, rep, root, c, DLSS, "dlss")?;
            c.log(&format!(
                "      nvngx_dlss {} (the game has none: OptiScaler runs DLSS in place of its {})",
                swapped(&was_, &e.label),
                if opt.upscaler == "fsr" { "FSR" } else { "XeSS" }
            ));
            rep.notes.push(format!("dlss version: {}", e.label));
            comp_set(rep, "dlss", J::s(&e.label));
        }
    } else {
        let pre = rep.preinstalled.clone();
        if let Some(nested) = opti_dlss_target(root, g, opt, &pre)? {
            c.begin("nvngx_dlss.dll")?;
            let fam = fam_of(&catalog_, "dlss")?;
            swap_nested_dlss(&nested, &fam, opt, rep, root, c)?;
        }
    }

    c.begin("OptiScaler configuration")?;
    let mut nr_settings = nr_dict(&opt.nr)?;
    if dlss5_optiscaler::is_presr(&opt.opti_build) {
        // The build is offered for this placement; the placement is a
        // setting, and its default is off (#81).
        let (k, v) = dlss5_optiscaler::PRESR_BEFORE_SR;
        if nr_settings.get_str(k).is_none() {
            nr_settings.set(J::s(k), J::Bool(v));
        }
        if opt.hud_untouched {
            // before the upscaler, so the HUD drawn after it is left alone
            nr_settings.set(J::s(k), J::Bool(v));
        }
    } else if opt.hud_untouched {
        rep.warnings.push(
            "'HUD untouched' was not set: only the pre-SR OptiScaler builds (wilsjo2, Janblade, jlrouzies) run the \
pass before the upscaler"
                .into(),
        );
    }
    if opt.nr_off {
        // OptiScaler and its files load; the pass stays off
        nr_settings.set(J::s("Enabled"), J::Bool(false));
        rep.notes.push(NR_OFF_NOTE.into());
    }
    let nr_v = pyjson::to_serde(&J::Dict(nr_settings));
    dlss5_optiscaler::enable_nr(root, &mut *c.log, &nr_v)?;
    if opt.opti_build == dlss5_optiscaler::PRESR_MFG {
        // The package ships its unlock switched off (#286).
        if !dlss5_optiscaler::enable_mfg_unlock(root, &mut *c.log)? {
            rep.warnings.push(
                "the RTX 40 MFG unlock could not be switched on - OptiScaler.ini could not be written. Close the game \
and install again, or add AdaMfgUnlock=true under [DLSSG] in OptiScaler.ini by hand"
                    .into(),
            );
        }
        let written: Vec<Value> = rep.written.iter().map(|w| Value::String(w.clone())).collect();
        let mw = mfg_warnings(g, opt, root, &written);
        rep.warnings.extend(mw);
    }
    // A keyboard without an Insert key has no way into the overlay (#88).
    let key = pyjson::to_serde(&J::Int(overlay_key_pref()?));
    dlss5_optiscaler::set_overlay_key(root, &key, &mut *c.log)?;
    // 3.0: the optional frame cap; switched off again only when an install
    // of ours set one
    let cap = crate::fps_cap_value(Some(&J::Int(PyInt::from_i64(opt.fps_cap))));
    if cap != 0 || c.own.fps_cap_was != 0 {
        dlss5_optiscaler::set_fps_cap(root, cap, &mut *c.log)?;
    }
    for line in dlss5_optiscaler::describe_nr(&nr_v)? {
        rep.notes.push(line);
    }
    if opt.fg && is(&g.api, "DX12") {
        if dlss5_optiscaler::enable_fg(root, &mut *c.log)? {
            if opt.opti_build == dlss5_optiscaler::PRESR_MFG {
                // Only once FSR frame generation is really on (gate 2.0.5).
                rep.warnings.push(MFG_FSR_FG.into());
                rep.notes.push(
                    "frame generation: FSR 3.1 through OptiScaler, one generated frame per rendered one - in place \
of the MFG unlock, see the warning"
                        .into(),
                );
            } else {
                rep.notes.push(
                    "frame generation: FSR 3.1 through OptiScaler, one generated frame per rendered one, on any RTX \
card. Turn the game's own frame generation OFF; expect added latency and check the HUD"
                        .into(),
                );
            }
            comp_set(rep, "fg", J::s("fsr31"));
        }
    } else if opt.fg {
        c.log("      frame generation needs a D3D12 game - not on this one");
        rep.warnings.push("frame generation was requested but the game is not D3D12; not enabled".into());
    }
    if opti_needs_dlss(opt) {
        let api = match &g.api {
            J::Str(s) => s.clone(),
            _ => String::new(),
        };
        dlss5_optiscaler::enable_inputs(root, &opt.upscaler, &api, &mut *c.log)?;
        rep.notes.push(format!(
            "no DLSS in this game: OptiScaler hooks its {} calls and runs DLSS in their place, then neural \
rendering. Pick the upscaler you would normally pick in the game's own menu; if nothing changes in game, the game \
probably links its upscaler statically - use the feeder route.",
            if opt.upscaler == "fsr" { "FSR 2/3" } else { "XeSS" }
        ));
    }
    if is(&g.api, "DX11") {
        // The model refuses a D3D11 device: OptiScaler runs the upscaler on
        // D3D12 underneath, so FSR is the upscaler here, not DLSS.
        dlss5_optiscaler::set_dx11_bridged_upscaler(root, &mut *c.log)?;
        rep.notes.push(
            "D3D11 game: OptiScaler's upscaler set to FSR 2.2 on D3D12 (the model does not run on D3D11 directly; \
DLSS cannot be the upscaler on this route)"
                .into(),
        );
    }
    place_own_fg(root, opt, rep, c)?;
    let okey = dlss5_reshade_ini::overlay_key_name_py(dlss5_optiscaler::OVERLAY_KEY)?;
    rep.notes.push(format!(
        "OptiScaler is installed INSTEAD of ReShade. Press {okey} in game to open its overlay, then turn on Neural \
Rendering - it is off by default. If it refuses, the overlay says why under the checkbox."
    ));
    rep.notes.push(format!("OptiScaler proxy: {oproxy}"));
    // Record the name OptiScaler actually went in under.
    finish(g, opt, root, rep, &oproxy.clone(), level, c)?;
    (c.prog)(100, "Done");
    Ok(())
}

/// The OptiScaler route's last files: the person's own frame generation
/// files when they added some, and an earlier set taken out when not.
fn place_own_fg(root: &str, opt: &Options, rep: &mut Report, c: &mut Ctx) -> PyResult<()> {
    let man = previous_manifest(root)?.filter(|m| m.truthy()).unwrap_or(J::Dict(Dict::new()));
    let manv = pyjson::to_serde(&man);
    for gone in dlss5_ownfg::remove_leftovers(root, &manv, &opt.own_fg, &mut *c.log)? {
        discard(&mut rep.preinstalled, &gone);
        discard(&mut rep.preinstalled, &gone.replace('\\', "/"));
    }
    if opt.own_fg.is_empty() {
        return Ok(());
    }
    let recipe =
        dlss5_ownfg::recipe(&opt.own_fg).ok_or_else(|| PyErr::new("KeyError", format!("'{}'", opt.own_fg)))?;
    c.begin(&format!("frame generation files ({})", recipe.label.split(" (").next().unwrap_or("")))?;
    let have = dlss5_ownfg::stored(&opt.own_fg)?;
    if !have.is_empty() {
        for (dst, src) in &have {
            copy(src, &pp::pjoin(root, dst), rep, root)?;
            c.log(&format!("      {dst} (your file)"));
        }
    } else {
        // Checked at the top of install(): the store is gone, and last
        // time's copies are still in place - they stay, and stay recorded.
        c.log(&format!(
            "      {} kept from the last install (the copies in the tool's folder are gone)",
            dlss5_ownfg::dests(&opt.own_fg).join(", ")
        ));
    }
    comp_set(rep, "own_fg", J::s(&opt.own_fg));
    rep.warnings.push(format!("frame generation files ({}): {}", recipe.label, dlss5_ownfg::UNTRIED));
    rep.notes.push(format!(
        "frame generation: {}, from files you downloaded; {}. 'uninstall' takes them out and puts back anything they \
replaced",
        recipe.label, recipe.tip
    ));
    Ok(())
}

// ------------------------------------------------------------------ standalone / uplift

/// ReShade's own shader headers, fetched into reshade-shaders\Shaders.
pub(crate) fn shader_headers(root: &str, rep: &mut Report, c: &mut Ctx) -> PyResult<()> {
    let n = net();
    c.begin("ReShade shader headers")?;
    for h in sources::RESHADE_HEADERS {
        let rel = format!("{SHADERS}\\{h}");
        let dest = pp::pjoin(root, &rel);
        pyfs::mkdirs(&pp::parent(&dest))?;
        backup(&dest, rep, root)?;
        let body = n.fetch_text(&format!("{}{h}", sources::RESHADE_HEADERS_BASE))?;
        pyfs::write_bytes(&dest, &body)?;
        rep.written.push(rel);
    }
    c.log(&format!("      {}", sources::RESHADE_HEADERS.join(", ")));
    Ok(())
}

fn fx_dest(root: &str, name: &str) -> String {
    if name.ends_with(".fx") {
        pp::pjoin(&pp::pjoin(root, SHADERS), name)
    } else {
        pp::pjoin(root, name)
    }
}

/// install() 3968-4012: the headers, the add-on, its bridge and shader, VORT.
pub(crate) fn standalone_parts(root: &str, rep: &mut Report, c: &mut Ctx) -> PyResult<()> {
    let n = net();
    // VORT and the companion shader include ReShade.fxh.
    shader_headers(root, rep, c)?;
    c.begin("standalone-dlssnr")?;
    let (stag, surls) = n.resolve_standalone()?;
    let st = sv(&stag);
    if let Some(z) = surls.get(sources::STANDALONE_ZIP) {
        // 2.1.0 and later: one 64-bit archive laid out like a game folder.
        let zf = c.dl(z.as_str().unwrap_or(""), &format!("standalone-{st}-64-bit.zip"))?;
        for name in sources::STANDALONE_ASSETS.iter().chain(sources::STANDALONE_ZIP_EXTRA.iter()) {
            let dest = fx_dest(root, name);
            match extract(&zf, name, &dest, rep, root) {
                Ok(()) => {}
                Err(e) if e.isa("RuntimeError") => {
                    if sources::STANDALONE_ASSETS.contains(name) {
                        return Err(PyErr::new("RuntimeError", format!("The DLSS5-Reshade-AIO archive has no {name}.")));
                    }
                    continue;
                }
                Err(e) => return Err(e),
            }
            let r = rel_of(&dest, root)?;
            rep.written.push(r.clone());
            c.log(&format!("      {r}"));
        }
    } else {
        for name in sources::STANDALONE_ASSETS {
            let u = surls.get(name).cloned().ok_or_else(|| PyErr::new("KeyError", format!("'{name}'")))?;
            let f = c.dl(u.as_str().unwrap_or(""), &format!("standalone-{st}-{name}"))?;
            let dest = fx_dest(root, name);
            copy(&f, &dest, rep, root)?;
            c.log(&format!("      {}", rel_of(&dest, root)?));
        }
    }
    c.log(&format!("      standalone-dlssnr {st}"));
    if stag.as_str() == Some("latest") {
        c.log("      (GitHub's API was out of reach; took the newest release by its download redirect)");
    }
    rep.notes.push(format!("standalone version: {st}"));
    comp_set(rep, "standalone", pyjson::from_serde(&stag));
    rep.notes.push(
        "standalone-dlssnr runs its own feed and the network itself: no renodx add-on on this route. The nvngx.dll \
beside it is the add-on's caller bridge, not a driver file - uninstall removes it"
            .into(),
    );
    install_vort(root, rep, c)
}

/// The standalone route's nvngx_dlssg.dll (4254): frame generation is
/// optional to the add-on, which runs NR + DLAA/SR without it.
pub(crate) fn dlssg_step(
    opt: &Options,
    root: &str,
    catalog: &sources::Catalog,
    sm: Option<i64>,
    rep: &mut Report,
    c: &mut Ctx,
) -> PyResult<()> {
    c.begin("nvngx_dlssg.dll")?;
    let fam = fam_or_empty(catalog, "dlssg");
    let dst = pp::pjoin(root, DLSSG);
    let game_has_g = pyfs::is_file(&dst)? && !rep.written.iter().any(|w| w == DLSSG);
    if game_has_g && opt.keep_game_dlss {
        c.log("      a nvngx_dlssg.dll is already here, left untouched");
        rep.skipped.push(DLSSG.into());
    } else if fam.is_empty() {
        c.log("      no nvngx_dlssg build could be listed - frame generation stays off");
        rep.notes.push(
            "frame generation needs nvngx_dlssg.dll, not fetched (no source listed one); neural rendering and \
DLAA/DLSS SR still run"
                .into(),
        );
        rep.skipped.push(DLSSG.into());
    } else {
        let g_was = pe::file_version(Path::new(&dst));
        let e = place_family(&fam, None, &dst, rep, root, c, DLSSG, "dlssg")?;
        c.log(&format!("      nvngx_dlssg {} (frame generation)", swapped(&g_was, &e.label)));
        rep.notes.push(format!("dlssg version: {}", e.label));
        comp_set(rep, "dlssg", J::s(&e.label));
        if let Some(s) = sm {
            if s < 89 {
                let fg = "frame generation needs an RTX 40 or 50 card; on this one the add-on falls back to real frames";
                c.log(&format!("      {fg}"));
                rep.notes.push(fg.into());
            }
        }
    }
    Ok(())
}

/// GITC-Uplift's add-ons, helper and shaders, each checked against the
/// release's SHA256SUMS.txt. A runtime of somebody else's beside the
/// executable is moved aside (RTX 50 loads it first).
pub(crate) fn install_uplift(root: &str, rep: &mut Report, c: &mut Ctx) -> PyResult<()> {
    let n = net();
    c.begin("GITC-Uplift")?;
    let (tag, zurl, surl) = n.resolve_uplift()?;
    let zs = sv(&zurl);
    let zf = c.dl(zurl.as_str().unwrap_or(""), zs.rsplit('/').next().unwrap_or(""))?;
    let mut sums = String::new();
    if surl.as_str().is_some_and(|s| !s.is_empty()) {
        match n.fetch_text(surl.as_str().unwrap_or("")) {
            Ok(b) => sums = String::from_utf8_lossy(&b).into_owned(),
            Err(e) => c.log(&format!("      SHA256SUMS.txt could not be read ({}) - not checked", e.msg)),
        }
    }
    let mut checked = 0;
    for name in sources::UPLIFT_ADDONS.iter().chain(sources::UPLIFT_SHADERS.iter()) {
        let dest = fx_dest(root, name);
        match extract(&zf, name, &dest, rep, root) {
            Ok(()) => {}
            Err(e) if e.isa("RuntimeError") => {
                return Err(install_error(format!("The GITC-Uplift {tag} archive has no {name}.")));
            }
            Err(e) => return Err(e),
        }
        let want = sources::uplift_sum(Some(&sums), name);
        if !sums.is_empty() && !want.is_empty() && dnet::sha256(Path::new(&dest))?.to_lowercase() != want {
            // the cached zip goes too, or every retry reads the same one
            for bad in [&dest, &zf] {
                let _ = pyfs::unlink(bad);
            }
            return Err(install_error(format!(
                "{name} from GITC-Uplift {tag} does not match the SHA-256 its release publishes - the download is \
damaged or not the release's. Install again."
            )));
        }
        if !sums.is_empty() && !want.is_empty() {
            checked += 1;
        }
        let r = rel_of(&dest, root)?;
        rep.written.push(r.clone());
        c.log(&format!("      {r}"));
    }
    let total = sources::UPLIFT_ADDONS.len() + sources::UPLIFT_SHADERS.len();
    c.log(&format!("      GITC-Uplift {tag} ({checked} of {total} files checked against its SHA-256 list)"));
    if surl.as_str().is_some_and(|s| !s.is_empty()) && checked == 0 {
        rep.warnings.push(format!(
            "GITC-Uplift {tag}: its SHA256SUMS.txt could not be read or names none of the files, so they went in \
unchecked"
        ));
    }
    rep.notes.push(format!("uplift version: {tag}"));
    comp_set(rep, "uplift", J::s(&tag));
    let stray = pp::pjoin(root, DLSSNR);
    if pyfs::is_file(&stray)? && !rep.preinstalled.iter().any(|p| p == DLSSNR) {
        let bak = pp::pjoin(root, &format!("{DLSSNR}{BACKUP_SUFFIX}"));
        let had_backup = pyfs::is_file(&bak)?;
        backup(&stray, rep, root)?;
        let r = (|| -> PyResult<()> {
            if had_backup {
                // a backup from an earlier install is there: this one is
                // another file, kept beside it rather than deleted
                pyfs::replace(&stray, &pp::pjoin(root, &format!("{DLSSNR}{SUPERSEDED_SUFFIX}")))?;
            } else if pyfs::is_file(&bak)? {
                pyfs::unlink(&stray)?;
                c.log(&format!(
                    "      moved the {DLSSNR} beside the executable aside (RTX 50 would load it before GITC-Uplift can)"
                ));
            }
            Ok(())
        })();
        match r {
            Ok(()) => {}
            Err(e) if oserr(&e) => rep.warnings.push(format!(
                "could not move the {DLSSNR} beside the executable aside - on RTX 50 GITC-Uplift cannot run while it \
is there"
            )),
            Err(e) => return Err(e),
        }
    }
    Ok(())
}

/// install() 4398-4432: the shader search paths and the notes of the two
/// routes that compile shaders of their own.
pub(crate) fn shader_route_config(path: &str, root: &str, rep: &mut Report, c: &mut Ctx, nr_off: bool) -> PyResult<bool> {
    let ini = pp::pjoin(root, "ReShade.ini");
    if path == UPLIFT {
        // Uplift.fx has to compile for the add-on's technique and its
        // motion-vector links; nothing is enabled in a preset.
        ini_e(dlss5_reshade_ini::write_shader_paths(Path::new(root)), &ini)?;
        c.log("      shader search paths set for Uplift.fx");
        // 2.0.0+ switches NR off at every start without this key.
        if nr_off || c.own.nr_was_off {
            // the NR switch below decides it
        } else if ini_e(dlss5_reshade_ini::enable_uplift_start(Path::new(root)), &ini)? == "kept" {
            rep.notes.push(
                "StartEnabled is already set under [Uplift] in ReShade.ini and was left as it is - with any value \
but 1, GITC-Uplift starts every session with NR off."
                    .into(),
            );
        } else {
            c.log("      [Uplift] StartEnabled=1");
        }
        rep.notes.push(format!(
            "GITC-Uplift starts switched off: start the game, open ReShade ({}), go to the GITC Uplift tab and tick \
Enable. The card at the top of that tab says whether it is working and what to do if not; its lines in ReShade.log \
start with [Uplift].",
            dlss5_reshade_ini::overlay_key_name_py("Home")?
        ));
        return Ok(true);
    }
    if path == STANDALONE {
        // No technique in any preset - the add-on schedules them itself.
        ini_e(dlss5_reshade_ini::write_shader_paths(Path::new(root)), &ini)?;
        c.log("      shader search paths set, no technique enabled - the add-on runs DLSS5_AIO_Feed and VORT itself");
        // One key with two jobs is worth a sentence (gate 1.9.1).
        let ovl = dlss5_reshade_ini::overlay_key_name_py("Home")?;
        let keys = if ovl == "F10" {
            "F10 compares and also opens ReShade - you picked it for the overlay, so one of the two will win".to_string()
        } else {
            format!("F10 compares, {ovl} opens ReShade")
        };
        rep.notes.push(format!(
            "standalone-dlssnr: turn the game's own DLSS, frame generation and anti-aliasing OFF. Game resolution = \
the monitor's gives DLAA, a lower one gives DLSS Super Resolution. {keys}; leave DLSS5_AIO_Feed and vort_MotionEffects \
unticked, the add-on runs them. Its log is outside the game folder: %LOCALAPPDATA%\\RHI\\Logs\\standalone-dlssnr.log"
        ));
        return Ok(true);
    }
    Ok(false)
}

/// The install record's key for the person's own lines of the Remix key
/// (remix-prior). Each entry is one line, bytes as latin-1 code points.
pub const REMIX_PRIOR: &str = "conf_prior";

pub fn latin1(b: &[u8]) -> String {
    b.iter().map(|&c| c as char).collect()
}

/// An entry of conf_prior back as bytes, None when it is not a string of
/// latin-1 code points holding one line of `key` (the record is a file
/// another program could write).
pub fn prior_of(v: &J, key: &str) -> Option<Vec<Vec<u8>>> {
    let J::List(items) = v else { return None };
    let mut out = Vec::new();
    for it in items {
        let J::Str(s) = it else { return None };
        let b: Option<Vec<u8>> = s.chars().map(|c| u8::try_from(c as u32).ok()).collect();
        let b = b?;
        if !dlss5_remix::prior_ok(&b, key) {
            return None;
        }
        out.push(b);
    }
    (!out.is_empty()).then_some(out)
}

/// The previous record's own lines when it is a Remix install of the same
/// conf and key (then the line in the file is ours): Some(lines), maybe
/// empty. None when there is no such record.
fn carried_prior(root: &str, crel: &str, key: &str) -> Option<Vec<Vec<u8>>> {
    let prev = previous_manifest(root).ok()??;
    let rx = get(&prev, "remix").ok()??;
    let same = |k: &str, want: &str| matches!(get(rx, k), Ok(Some(J::Str(s))) if s.replace('\\', "/").to_lowercase() == want.replace('\\', "/").to_lowercase());
    if !same("key", key) || !same("conf", crel) {
        return None;
    }
    Some(get(rx, REMIX_PRIOR).ok().flatten().and_then(|v| prior_of(v, key)).unwrap_or_default())
}

// --------------------------------------------------- CheekyFoveatedDLSS

/// What foveated_prepare() made ready before the first write.
#[derive(Clone, Debug)]
pub struct FovReady {
    pub tag: String,
    pub zip: String,
    /// (member, relative destination)
    pub members: Vec<(String, String)>,
    pub loader: String,
    /// the ini's SHA-256 on the previous foveated record, or ""
    pub prev_ini: String,
}

/// The pinned package fetched, checked against its SHA-256 and read,
/// before anything is written: what goes where, or RuntimeError.
pub fn foveated_prepare(
    g: &Game,
    root: &str,
    loader: &str,
    dl: &mut dyn FnMut(&str, &str) -> PyResult<String>,
    log: &mut dyn FnMut(&str),
) -> PyResult<FovReady> {
    let n = net();
    let (tag, name, url) = n.resolve_foveated()?;
    let z = dl(&url, &name)?;
    if dnet::sha256(Path::new(&z))?.to_lowercase() != sources::FOVEATED_SHA256 {
        let _ = pyfs::unlink(&z);
        return Err(PyErr::new(
            "RuntimeError",
            format!(
                "{name} does not match the SHA-256 CheekyFoveatedDLSS {tag} was vetted with - the download is \
damaged or not the release's. Install again."
            ),
        ));
    }
    let names = dlss5_core::py::zip::ZipFile::open(Path::new(&z))?.namelist();
    let suffix = FOVEATED_HOST.to_lowercase();
    let Some(host) = names.iter().find(|m| m.to_lowercase().ends_with(&suffix)) else {
        return Err(PyErr::new(
            "RuntimeError",
            format!("{name} holds no {FOVEATED_HOST} - not the package this route installs."),
        ));
    };
    let keep = host.chars().count().saturating_sub(FOVEATED_HOST.chars().count());
    let base: String = host.chars().take(keep).collect();
    let vulkan = is(&g.api, "Vulkan");
    let members = crate::foveated_members(&names, &base, loader, vulkan);
    let mut need = vec![loader.to_string()];
    if vulkan {
        need.push(FOVEATED_LAYER.into());
        need.push(FOVEATED_LAYER_JSON.into());
    }
    let have: Vec<String> = members.iter().map(|(_, r)| r.to_lowercase()).collect();
    if let Some(miss) = need.iter().find(|r| !have.contains(&r.to_lowercase())) {
        return Err(PyErr::new(
            "RuntimeError",
            format!("{name} holds no {miss} - not the package this route installs."),
        ));
    }
    log(&format!("      CheekyFoveatedDLSS {tag}: {name}, SHA-256 checked"));
    let prev_ini = match crate::foveated_record(root)? {
        J::Dict(d) => match d.get_str("ini") {
            Some(v) if v.truthy() => pyjson::py_str(v),
            _ => String::new(),
        },
        _ => String::new(),
    };
    Ok(FovReady { tag, zip: z, members, loader: loader.to_string(), prev_ini })
}

/// CheekyFoveatedDLSS's files, nvngx_dlssnr.dll beside the executable,
/// and its ini when its F8 menu never saved one.
pub fn install_foveated(
    root: &str,
    g: &Game,
    opt: &Options,
    fv: &FovReady,
    rep: &mut Report,
    c: &mut Ctx,
) -> PyResult<()> {
    let n = net();
    c.begin(FOVEATED_STEP_FILES)?;
    let mut zf = dlss5_core::py::zip::ZipFile::open(Path::new(&fv.zip))?;
    for (member, rel) in &fv.members {
        let dest = pp::pathlib_str(&pp::pjoin(root, rel));
        pyfs::mkdirs(&pp::parent(&dest))?;
        backup(&dest, rep, root)?;
        let data = zf.read(member)?;
        pyfs::write_bytes(&dest, &data)?;
        rep.written.push(pp::pathlib_str(rel));
    }
    let loader = fv.loader.clone();
    c.log(&format!("      {} files of CheekyFoveatedDLSS {}; its loader as {loader}", fv.members.len(), fv.tag));
    comp_set(rep, "foveated", J::s(&fv.tag));
    rep.notes.push(format!("foveated version: {}", fv.tag));
    if loader != dlss5_core::pe::CHEEKY_LOADERS[0] {
        rep.notes.push(format!(
            "CheekyFoveatedDLSS loads as {loader}: dxgi.dll in this folder is another program's, and stays as it is"
        ));
    }

    c.begin(DLSSNR)?;
    let (card, sm) = gpu_detect();
    let card = card.filter(|x| !x.is_empty());
    if let Some(cd) = &card {
        c.log(&format!("      graphics card: {cd} ({})", dlss5_gpu::label(sm)));
    }
    let catalog = n.rhi_catalog(false)?;
    if let Some(fb) = n.last_fallback() {
        c.log(&format!("      {fb}"));
        if !rep.warnings.contains(&fb) {
            rep.warnings.push(fb);
        }
    }
    let candidates: Vec<Value> = if let Some(e) = &c.own.nr {
        vec![e.clone()]
    } else {
        let nr_fam = fam_of(&catalog, "dlssnr")?;
        match want(&opt.dlssnr) {
            Some(w) => vec![sources::pick(&nr_fam, Some(w))?.to_json()],
            None => dlss5_gpu::order_dlssnr(&nr_fam.iter().map(|e| e.to_json()).collect::<Vec<_>>(), sm)
                .map_err(|c| PyErr::new(c, ""))?,
        }
    };
    let your = card.clone().unwrap_or_else(|| "your card".into());
    let nr_path = pp::pjoin(root, DLSSNR);
    let mut tried: Vec<String> = Vec::new();
    let mut chosen = None;
    for e in candidates {
        let label = sv(&e["label"]);
        let f = c.dl(e["url"].as_str().unwrap_or(""), &format!("dlssnr-{label}.zip"))?;
        extract(&f, DLSSNR, &nr_path, rep, root)?;
        let (compat, why_gpu) = dlss5_gpu::check(Path::new(&nr_path), sm);
        if compat == Some(false) && !opt.ignore_gpu_mismatch {
            if want(&opt.dlssnr).is_some() {
                return Err(install_error(format!("Build {label} will not run on {your}.\n\n{why_gpu}{}", dlss5_gpu::other_build(&label))));
            }
            tried.push(label.clone());
            c.log(&format!("      skipped {label} - {why_gpu}"));
            continue;
        }
        chosen = Some((label, compat, why_gpu));
        break;
    }
    let Some((label, compat, why_gpu)) = chosen else {
        return Err(install_error(format!(
            "No suitable nvngx_dlssnr build found for {your}.\n\nTried: {}",
            tried.join(", ")
        )));
    };
    rep.written.push(DLSSNR.into());
    c.log(&format!("      nvngx_dlssnr {label}"));
    c.log(&format!("      GPU check: {why_gpu}"));
    rep.notes.push(format!("dlssnr version: {label}"));
    comp_set(rep, "dlssnr", J::s(&label));
    if let Some(tier) = dlss5_gpu::tier_note(sm, &label) {
        c.log(&format!("      {tier}"));
        rep.notes.push(tier.into());
    }
    if compat == Some(false) {
        rep.warnings.push(format!("dlssnr {label} does not match your card - installed anyway"));
    }

    c.begin("CheekyFoveatedDLSS.ini")?;
    let ini = pp::pathlib_str(&pp::pjoin(root, FOVEATED_INI));
    let prev = fv.prev_ini.clone();
    // Written when no ini is there, or when the one there is still exactly
    // what the last install wrote: once its F8 menu has saved it, the
    // person's settings win.
    let mine = pyfs::is_file(&ini)? && !prev.is_empty() && dnet::sha256(Path::new(&ini))?.to_lowercase() == prev;
    let sha;
    if !pyfs::exists(&ini)? || mine {
        let text = crate::foveated_ini(&opt.fov, &g.api, opt.nr_off);
        pyfs::mkdirs(&pp::parent(&ini))?;
        pyfs::write_bytes(&ini, text.as_bytes())?;
        rep.written.push(dlss5_core::pe::CHEEKY_INI.into());
        sha = dnet::sha256(Path::new(&ini))?.to_lowercase();
        let rows: Vec<&str> = text.lines().skip(1).collect();
        c.log(&format!("      {}: {}", dlss5_core::pe::CHEEKY_INI, rows.join(", ")));
    } else {
        sha = prev;
        c.log(&format!("      {} was saved by its F8 menu - left as it is", dlss5_core::pe::CHEEKY_INI));
        rep.notes.push(format!(
            "{} was saved by CheekyFoveatedDLSS's F8 menu, so it was left as it is: the settings chosen here were \
not written into it",
            dlss5_core::pe::CHEEKY_INI
        ));
    }
    let mut fd = Dict::new();
    fd.set(J::s("loader"), J::s(&loader));
    fd.set(J::s("ini"), J::s(&sha));
    rep.foveated = J::Dict(fd);
    if opt.nr_off {
        rep.notes.push(NR_OFF_NOTE.into());
    }
    rep.notes.push(
        "In game: the game's own DLSS must be on. F8 opens CheekyFoveatedDLSS's menu, where its NR is switched on \
and off; Alt+Shift+/ toggles the foveation."
            .into(),
    );
    if opt.vr {
        rep.notes.push(
            "VR: CheekyFoveatedDLSS reaches an OpenXR headset only through its own OpenXR layer, which its \
installer (OpenXR\\CheekyOpenXRSetup.exe in the release zip) adds for the whole machine. This tool does not run it."
                .into(),
        );
    }
    rep.notes.push(FOVEATED_CREDIT.into());
    Ok(())
}
