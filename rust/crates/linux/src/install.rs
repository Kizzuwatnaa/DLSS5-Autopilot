//! The two routes with a Linux success report somewhere upstream (see
//! _research/LINUX-DECK.md), both UNTESTED with this tool:
//!
//! - renodx: ReShade as dxgi.dll + the generic renodx-dlss5 add-on
//!   (clshortfuse/renodx#732, Proton, RTX 5070 Ti).
//! - feeder in helper mode, 64-bit, D3D11: in-process D3D12 crashes under
//!   vkd3d-proton (jp7677/dxvk-nvapi#393); the out-of-process helper ran
//!   300/300 (DLSS5-Swapper-Linux-Support#4) with a dxvk.conf setting and
//!   Feeder PR #162, which is not in a release yet.
//!
//! Same files, same places and the same record as the Windows installer's
//! routes; the steps are written again here with Linux paths (see the
//! crate's Cargo.toml for why install() itself is not called).

use std::fs;
use std::path::{Path, PathBuf};

use serde_json::{json, Value};

use dlss5_installer::{DLSS, DLSSNR, FEEDER, FEEDER_FX, FEEDER_HELPER64, FEEDER_HOST, HOST_DIR, RENODX, ROUTE_RENODX};
use dlss5_net::sources::{self, Entry};

use crate::detect::{self, Detected};
use crate::download::{member, Dl};
use crate::hw::{self, Hw};
use crate::launch;
use crate::record::{self, Rec};
use crate::scan::Found;

pub const SHADERS: &str = "reshade-shaders/Shaders";
/// What DXVK needs for the feeder's helper under Wine (Swapper-Linux #4).
pub const DXVK_CONF_LINE: &str = "dxvk.enableDescriptorHeap = False";
pub const UNTESTED: &str = "UNTESTED with this tool: nobody has reported a result from dlss5-autopilot-linux. \
Please open an issue with what happened, working or not.";
pub const FEEDER_PR: &str = "The feeder's helper needs the CPU-sync fence fallback from DLSS5-Feeder PR #162, which \
is not in a release yet; without it cross-process fences fail under Wine (Feeder #121) and nothing is drawn.";

#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Route {
    Renodx,
    Feeder,
}

impl Route {
    pub fn parse(s: &str) -> Option<Route> {
        match s {
            "renodx" => Some(Route::Renodx),
            "feeder" => Some(Route::Feeder),
            _ => None,
        }
    }
    pub fn name(self) -> &'static str {
        match self {
            Route::Renodx => ROUTE_RENODX,
            Route::Feeder => FEEDER,
        }
    }
}

pub struct Target {
    pub game: Found,
    pub det: Detected,
}

impl Target {
    /// The folder the files go into: the exe's own.
    pub fn root(&self) -> Option<PathBuf> {
        self.det.exe.as_ref().and_then(|e| e.parent().map(Path::to_path_buf))
    }
}

/// Why this game / machine / route cannot be installed, before anything is
/// written (refuse before the first write).
pub fn refusal(t: &Target, route: Route, hw: &Hw) -> Option<String> {
    if let Some(r) = hw::refusal(hw) {
        return Some(r);
    }
    if t.det.exe.is_none() {
        return Some(format!("{}: {}.", t.game.name, t.det.why));
    }
    if t.det.bits != Some(64) {
        return Some(format!(
            "{} is not a 64-bit game ({}). Both Linux routes use 64-bit add-ons only.",
            t.game.name,
            t.det.bits.map(|b| format!("{b}-bit")).unwrap_or_else(|| "bitness unknown".into())
        ));
    }
    if !detect::dxgi_api(&t.det.api) {
        return Some(format!(
            "{} draws with {} ({}). The Linux routes put ReShade in as dxgi.dll, which reaches Direct3D 10, 11 and 12 \
games only.",
            t.game.name, t.det.api, t.det.why
        ));
    }
    if route == Route::Feeder && t.det.api != "DX11" {
        return Some(format!(
            "{} is {}. The feeder's helper mode has a Linux report on Direct3D 11 only, and in-process Direct3D 12 \
crashes under vkd3d-proton. Use --route renodx.",
            t.game.name, t.det.api
        ));
    }
    None
}

pub struct Done {
    pub root: PathBuf,
    pub lines: Vec<String>,
}

fn s(v: &Value) -> String {
    v.as_str().map(str::to_string).unwrap_or_else(|| v.to_string())
}

fn family(cat: &sources::Catalog, fam: &str) -> Vec<Entry> {
    cat.iter().find(|(k, _)| k == fam).map(|(_, v)| v.clone()).unwrap_or_default()
}

/// The renodx-dlss5 build to ask for: the driver pin first (4.6/4.7 fault in
/// the NGX runtime on 616.64+), then the feeder's own limit.
pub fn renodx_want(driver: Option<&str>, feeder_tag: Option<&str>) -> Option<String> {
    if dlss5_gpu::driver_at_least_known(sources::DRIVER_FAULT_MIN, driver.unwrap_or("")) == Some(true) {
        return Some(sources::DRIVER_FAULT_RENODX_PIN.into());
    }
    feeder_tag.and_then(|t| sources::renodx_for_feeder(Some(t))).map(String::from)
}

/// dxvk.conf with the feeder's line, keeping whatever the game's file had.
pub fn dxvk_conf(existing: Option<&str>) -> Option<String> {
    match existing {
        Some(t) if t.lines().any(|l| l.trim_start().starts_with("dxvk.enableDescriptorHeap")) => None,
        Some(t) if !t.is_empty() => Some(format!("{}{}{DXVK_CONF_LINE}\n", t, if t.ends_with('\n') { "" } else { "\n" })),
        _ => Some(format!("{DXVK_CONF_LINE}\n")),
    }
}

/// The reshade_ini writers, on a folder (see crate::in_dir).
fn ini<T, E: std::fmt::Display>(dir: &Path, f: impl FnOnce(&Path) -> Result<T, E>) -> Result<T, String> {
    crate::in_dir(dir, || f(Path::new("")))?.map_err(|e| format!("{}: {e}", dir.join("ReShade.ini").display()))
}

pub fn install(t: &Target, route: Route, hw: &Hw, dl: &Dl, log: &mut dyn FnMut(&str)) -> Result<Done, String> {
    if let Some(r) = refusal(t, route, hw) {
        return Err(r);
    }
    let root = t.root().ok_or("no exe")?;
    // Every download and every choice first: a reinstall that fails offline,
    // on a 5xx or on an empty build list leaves the working install as it
    // was. The previous install used to be taken out before any of them.
    let got = fetch(route, hw, dl, &root, log)?;
    if record::load(&root).is_some() {
        log("[0] taking the previous install out first");
        for l in record::uninstall(&root)? {
            log(&format!("      {l}"));
        }
    }
    let mut rec = Rec::default();
    let launch_text = launch::instructions(&t.game).join("\n");
    match write(t, route, dl, &root, &got, &mut rec, log) {
        Ok(()) => {
            let exe = t.det.exe.as_ref().and_then(|e| e.file_name()).map(|n| n.to_string_lossy().into_owned()).unwrap_or_default();
            rec.warnings.push(UNTESTED.into());
            if route == Route::Feeder {
                rec.warnings.push(FEEDER_PR.into());
            }
            let v = rec.to_json(&exe, 64, &t.det.api, route.name(), true, &launch_text);
            rec.save(&root, &v)?;
            lines_of(&rec, root)
        }
        Err(e) => {
            let v = rec.to_json("", 64, &t.det.api, route.name(), false, "");
            let back = rec.save(&root, &v).and_then(|_| record::uninstall(&root));
            Err(match back {
                Ok(_) => format!("{e}\n\nEverything this install wrote was taken out again."),
                Err(b) => format!("{e}\n\nTaking the install back out failed too ({b}); run uninstall for this game."),
            })
        }
    }
}

fn lines_of(rec: &Rec, root: PathBuf) -> Result<Done, String> {
    let mut lines = Vec::new();
    lines.extend(rec.notes.iter().map(|n| format!("note: {n}")));
    lines.extend(rec.warnings.iter().map(|w| format!("warning: {w}")));
    Ok(Done { root, lines })
}

/// The feeder's files, fetched: its tag, then (relative path, bytes) for the
/// shader headers, its three files and LumeniteFX's shaders.
struct FeederGot {
    tag: Value,
    files: Vec<(String, Vec<u8>)>,
}

/// Everything an install writes, downloaded and chosen before the folder is
/// touched.
struct Got {
    reshade: (String, Vec<u8>),
    feeder: Option<FeederGot>,
    fallback: Option<String>,
    want: Option<String>,
    renodx: (String, Vec<u8>),
    dlssnr: (String, String, Vec<u8>),
    /// None: the game's own nvngx_dlss.dll stays (decided again after the
    /// previous install is out)
    dlss: Option<(String, Vec<u8>)>,
}

/// The game's own nvngx_dlss.dll, as the folder will be once the previous
/// install is out: there now and not one of the previous install's files.
fn games_own_dlss(root: &Path) -> bool {
    if !root.join(DLSS).is_file() {
        return false;
    }
    let ours = record::load(root)
        .and_then(|(_, v)| v.get("files").and_then(|f| f.as_array()).cloned())
        .map(|a| a.iter().any(|f| f.as_str().map(|s| s.replace('\\', "/").eq_ignore_ascii_case(DLSS)).unwrap_or(false)))
        .unwrap_or(false);
    !ours
}

fn dlss_bytes(dl: &Dl, catalog: &sources::Catalog) -> Result<(String, Vec<u8>), String> {
    let fam = family(catalog, "dlss");
    let e = sources::pick(&fam, None).map_err(|e| e.to_string())?.clone();
    let data = match &e.raw {
        Some(_) => fs::read(dl.file(&s(&e.url), &format!("dlss-{}.dll", e.label))?).map_err(|x| x.to_string())?,
        None => member(&dl.file(&s(&e.url), &format!("dlss-{}.zip", e.label))?, DLSS)?.1,
    };
    Ok((e.label.clone(), data))
}

fn fetch(route: Route, hw: &Hw, dl: &Dl, root: &Path, log: &mut dyn FnMut(&str)) -> Result<Got, String> {
    let feeder = route == Route::Feeder;
    log("[0] downloads (nothing in the game folder changes until all of them are in)");
    let (ver, url) = dl.resolve(|n| n.resolve_reshade())?;
    let setup = dl.file(&url, &format!("ReShade_Setup_{ver}_Addon.exe"))?;
    let (_, dll) = member(&setup, "ReShade64.dll")?;
    log(&format!("      ReShade {ver}"));

    let feeder_got = if feeder { Some(fetch_feeder(dl, log)?) } else { None };
    let feeder_tag = feeder_got.as_ref().map(|f| s(&f.tag));

    let catalog = dl.resolve(|n| n.rhi_catalog(false))?;
    let fallback = dl.fallback_note();

    let want = renodx_want(hw.driver.as_deref(), feeder_tag.as_deref());
    let fam = family(&catalog, "renodx");
    if fam.is_empty() {
        return Err("The build list has no renodx-dlss5 build.".into());
    }
    let e = sources::pick(&fam, want.as_deref()).map_err(|e| e.to_string())?.clone();
    let z = dl.file(&s(&e.url), &format!("renodx-{}.zip", e.label))?;
    let renodx = (e.label.clone(), member(&z, ".addon64")?.1);
    log(&format!("      renodx-dlss5 {}", e.label));

    let (card, sm) = hw.card();
    let nr = family(&catalog, "dlssnr");
    let order = dlss5_gpu::order_dlssnr(&nr.iter().map(|e| e.to_json()).collect::<Vec<_>>(), sm).map_err(String::from)?;
    let mut chosen = None;
    let mut tried = Vec::new();
    for e in order {
        let label = s(&e["label"]);
        let z = dl.file(&s(&e["url"]), &format!("dlssnr-{label}.zip"))?;
        let data = member(&z, DLSSNR)?.1;
        // read where the cache keeps it, not in the game folder
        let probe = dl.cache.join("files").join(crate::download::safe_name(&format!("dlssnr-{label}-{DLSSNR}")));
        fs::write(&probe, &data).map_err(|x| format!("{}: {x}", probe.display()))?;
        let (ok, why) = dlss5_gpu::check(&probe, sm);
        let _ = fs::remove_file(&probe);
        if ok == Some(false) {
            log(&format!("      skipped nvngx_dlssnr {label} - {why}"));
            tried.push(label);
            continue;
        }
        chosen = Some((label, why, data));
        break;
    }
    let Some(dlssnr) = chosen else {
        return Err(format!(
            "No suitable nvngx_dlssnr build found for {}.\n\nTried: {}",
            card.unwrap_or_else(|| "your card".into()),
            tried.join(", ")
        ));
    };
    log(&format!("      nvngx_dlssnr {}", dlssnr.0));

    let dlss = if feeder || !games_own_dlss(root) { Some(dlss_bytes(dl, &catalog)?) } else { None };
    if let Some((l, _)) = &dlss {
        log(&format!("      nvngx_dlss {l}"));
    }
    Ok(Got { reshade: (ver, dll), feeder: feeder_got, fallback, want, renodx, dlssnr, dlss })
}

fn write(t: &Target, route: Route, dl: &Dl, root: &Path, got: &Got, rec: &mut Rec, log: &mut dyn FnMut(&str)) -> Result<(), String> {
    let feeder = route == Route::Feeder;
    let dlss_dir = if feeder { HOST_DIR.to_string() } else { String::new() };
    let at = |name: &str| if dlss_dir.is_empty() { name.to_string() } else { format!("{dlss_dir}/{name}") };
    rec.sideline(root)?;
    for n in &rec.sidelined {
        log(&format!("      moved the game's {n} aside (it breaks the feed; uninstall puts it back)"));
    }

    log("[1] ReShade");
    let (ver, dll) = &got.reshade;
    rec.put(root, "dxgi.dll", dll)?;
    rec.components.insert("reshade".into(), json!(ver));
    log(&format!("      dxgi.dll <- ReShade64.dll {ver}"));
    if feeder {
        rec.put(root, &format!("{HOST_DIR}/dxgi.dll"), dll)?;
        log(&format!("      {HOST_DIR}/dxgi.dll <- ReShade64.dll (for the helper process)"));
    }

    if let Some(f) = &got.feeder {
        log("[1b] DLSS5-Feeder, its shader headers and LumeniteFX (motion vectors)");
        rec.components.insert("feeder".into(), f.tag.clone());
        for (rel, data) in &f.files {
            rec.put(root, rel, data)?;
        }
        log(&format!("      DLSS5-Feeder {}: {} files", s(&f.tag), f.files.len()));
    }

    if let Some(fb) = &got.fallback {
        log(&format!("      {fb}"));
        rec.warnings.push(fb.clone());
    }

    log("[2] DLSS 5 add-on (renodx-dlss5)");
    let (label, data) = &got.renodx;
    if let Some(w) = &got.want {
        rec.notes.push(format!("renodx-dlss5 pinned to {w}"));
        if label != w {
            rec.warnings.push(format!("renodx-dlss5 {w} is not on the build list - installed {label} instead"));
        }
    }
    rec.put(root, &at(RENODX), data)?;
    rec.components.insert("renodx".into(), json!(label));
    log(&format!("      {} {label}", at(RENODX)));

    log("[3] nvngx_dlssnr.dll");
    let (label, why, data) = &got.dlssnr;
    rec.put(root, &at(DLSSNR), data)?;
    rec.components.insert("dlssnr".into(), json!(label));
    log(&format!("      nvngx_dlssnr {label} ({why})"));

    log("[4] nvngx_dlss.dll");
    if !feeder && root.join(DLSS).is_file() && !rec.files.iter().any(|f| f == DLSS) {
        log("      the game ships its own nvngx_dlss.dll, left untouched");
    } else {
        // fetched beforehand unless the folder had the game's own copy that
        // the previous install's removal then took away (never seen; fetched
        // here rather than leaving the game without one)
        let (label, data) = match &got.dlss {
            Some(d) => d.clone(),
            None => dlss_bytes(dl, &dl.resolve(|n| n.rhi_catalog(false))?)?,
        };
        rec.put(root, &at(DLSS), &data)?;
        rec.components.insert("dlss".into(), json!(label));
        log(&format!("      {} {label}", at(DLSS)));
    }

    log("[5] ReShade.ini");
    rec.backup(root, "ReShade.ini")?;
    if feeder {
        rec.backup(root, "ReShadePreset.ini")?;
        ini(root, |d| dlss5_reshade_ini::write_reshade_ini(d, 3))?;
        ini(root, dlss5_reshade_ini::enable_dlss5_addon)?;
        ini(root, |d| dlss5_reshade_ini::write_preset(d, 3))?;
        rec.note_file("ReShadePreset.ini");
        let host = root.join(HOST_DIR);
        rec.backup(root, &format!("{HOST_DIR}/ReShade.ini"))?;
        ini(&host, dlss5_reshade_ini::write_addon_only_ini)?;
        rec.note_file(&format!("{HOST_DIR}/ReShade.ini"));
    } else {
        let exe = t.det.exe.as_ref().and_then(|e| e.file_name()).map(|n| n.to_string_lossy().into_owned()).unwrap_or_default();
        ini(root, dlss5_reshade_ini::write_addon_only_ini)?;
        ini(root, |d| dlss5_reshade_ini::enable_renodx_dlss_nr(d, &exe))?;
    }
    rec.note_file("ReShade.ini");

    if feeder {
        log("[6] dlss5-feed.cfg (helper mode) and dxvk.conf");
        rec.backup(root, dlss5_feedcfg::NAME)?;
        dlss5_feedcfg::write(root, Some(&json!({})), Some(&json!(true))).map_err(|e| format!("{}: {e:?}", dlss5_feedcfg::NAME))?;
        rec.note_file(dlss5_feedcfg::NAME);
        let had = fs::read_to_string(root.join("dxvk.conf")).ok();
        if let Some(text) = dxvk_conf(had.as_deref()) {
            rec.put(root, "dxvk.conf", text.as_bytes())?;
            log(&format!("      dxvk.conf: {DXVK_CONF_LINE}"));
        }
    }
    Ok(())
}

/// The feeder's files, the shader headers and LumeniteFX (provider 3, the
/// default), downloaded and checked; nothing is written.
fn fetch_feeder(dl: &Dl, log: &mut dyn FnMut(&str)) -> Result<FeederGot, String> {
    let mut files = Vec::new();
    for h in sources::RESHADE_HEADERS {
        let body = dl.get(&format!("{}{h}", sources::RESHADE_HEADERS_BASE))?;
        files.push((format!("{SHADERS}/{h}"), body));
    }
    let (tag, assets) = dl.resolve(|n| n.resolve_feeder(false, ""))?;
    let ts = s(&tag);
    log(&format!("      DLSS5-Feeder {ts}"));
    let asset = |name: &str| assets.0.iter().find(|(k, _)| k.as_str() == Some(name)).map(|(_, v)| s(v));
    let zurl = assets.0.iter().find_map(|(k, u)| {
        let l = k.as_str().unwrap_or("").to_lowercase();
        (l.ends_with(".zip") && l.contains("feeder")).then(|| s(u))
    });
    for name in [FEEDER_HOST, FEEDER_HELPER64, FEEDER_FX] {
        let rel = if name == FEEDER_FX {
            format!("{SHADERS}/{name}")
        } else if name == FEEDER_HOST {
            format!("{HOST_DIR}/{name}")
        } else {
            name.to_string()
        };
        let data = if let Some(u) = asset(name) {
            fs::read(dl.file(&u, &format!("{ts}-{name}"))?).map_err(|e| e.to_string())?
        } else if let Some(z) = &zurl {
            let tail = z.rsplit('/').next().unwrap_or("feeder.zip");
            member(&dl.file(z, &format!("{ts}-{tail}"))?, name)?.1
        } else {
            return Err(format!("The DLSS5-Feeder release {ts} has no {name}."));
        };
        files.push((rel, data));
    }
    let z = dl.file(sources::LUMENITE_ZIP, sources::LUMENITE_ZIP_NAME)?;
    let mut zf = dlss5_core::py::zip::ZipFile::open(&z).map_err(|e| e.to_string())?;
    let names = zf.namelist();
    for (key, pin) in sources::LUMENITE_SHA256 {
        // members sit under one top folder: "<repo>-<sha>/Shaders/..."
        let hit = names.iter().find_map(|n| {
            let rel = n.split_once('/').map(|x| x.1).unwrap_or(n);
            (rel.to_lowercase() == key).then(|| (n.clone(), rel.to_string()))
        });
        let Some((n, rel)) = hit else {
            return Err(format!("LumeniteFX has no {key}."));
        };
        let data = zf.read(&n).map_err(|e| e.to_string())?;
        if dlss5_net::net::sha256_bytes(&data) != pin {
            return Err(format!("LumeniteFX {rel} does not match its pinned SHA-256; nothing from it was used."));
        }
        files.push((format!("reshade-shaders/{rel}"), data));
    }
    log("      LumeniteFX (motion vectors)");
    Ok(FeederGot { tag, files })
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::scan::Store;
    use crate::testdir::TestDir;

    fn target(api: &str, bits: Option<u32>) -> Target {
        Target {
            game: Found { name: "G".into(), id: "1".into(), folder: PathBuf::from("/g"), store: Store::Steam, prefix: None, flatpak: false },
            det: Detected { exe: Some(PathBuf::from("/g/g.exe")), api: api.into(), why: "test".into(), bits },
        }
    }

    #[test]
    fn refusals() {
        let nv = Hw { nvidia: vec!["NVIDIA GeForce RTX 4060 Ti".into()], ..Hw::default() };
        assert!(refusal(&target("DX11", Some(64)), Route::Feeder, &nv).is_none());
        assert!(refusal(&target("DX12", Some(64)), Route::Renodx, &nv).is_none());
        assert!(refusal(&target("DX12", Some(64)), Route::Feeder, &nv).unwrap().contains("--route renodx"));
        assert!(refusal(&target("DX11", Some(32)), Route::Renodx, &nv).unwrap().contains("32-bit"));
        assert!(refusal(&target("Vulkan", Some(64)), Route::Renodx, &nv).unwrap().contains("dxgi.dll"));
        let amd = Hw { amd: true, ..Hw::default() };
        assert!(refusal(&target("DX11", Some(64)), Route::Renodx, &amd).unwrap().contains("AMD-NR"));
        let mut t = target("DX11", Some(64));
        t.det.exe = None;
        assert!(refusal(&t, Route::Renodx, &nv).is_some());
    }

    /// 3.0 gate: the previous install was taken out before the first
    /// download, so a reinstall offline or on a 5xx left the game with none.
    #[test]
    fn a_failed_reinstall_keeps_the_old_install() {
        let t = TestDir::new("reinstall");
        let root = t.path("game");
        t.mkdir(&root);
        fs::write(root.join("g.exe"), b"MZ").unwrap();
        let mut old = Rec::default();
        old.put(&root, "dxgi.dll", b"OLD RESHADE").unwrap();
        old.save(&root, &old.to_json("g.exe", 64, "DX11", "renodx", true, "")).unwrap();
        let mut tg = target("DX11", Some(64));
        tg.det.exe = Some(root.join("g.exe"));
        let nv = Hw { nvidia: vec!["NVIDIA GeForce RTX 4060 Ti".into()], ..Hw::default() };
        for spec in [json!({"exc": {"cls": "HTTPError", "code": 503, "msg": "Service Unavailable"}}),
                     json!({"exc": {"cls": "URLError", "reason": "getaddrinfo failed"}})] {
            let fake = dlss5_net::fetch::Fake::new(json!({}), spec);
            let dl = Dl::with_fetcher(t.path("cache"), Box::new(fake)).unwrap();
            let r = install(&tg, Route::Renodx, &nv, &dl, &mut |_| {});
            assert!(r.is_err());
            assert_eq!(fs::read(root.join("dxgi.dll")).unwrap(), b"OLD RESHADE");
            assert!(record::load(&root).is_some(), "the old record is still there");
        }
    }

    #[test]
    fn renodx_pins() {
        assert_eq!(renodx_want(Some("620.70.06"), None).as_deref(), Some(sources::DRIVER_FAULT_RENODX_PIN));
        assert_eq!(renodx_want(Some("580.10"), None), None);
        assert_eq!(renodx_want(None, None), None);
    }

    #[test]
    fn dxvk_conf_keeps_the_games_lines() {
        assert_eq!(dxvk_conf(None).unwrap(), format!("{DXVK_CONF_LINE}\n"));
        assert_eq!(dxvk_conf(Some("a = 1")).unwrap(), format!("a = 1\n{DXVK_CONF_LINE}\n"));
        assert!(dxvk_conf(Some("dxvk.enableDescriptorHeap = True\n")).is_none());
    }

    #[test]
    fn reshade_ini_lands_in_the_folder() {
        let t = TestDir::new("ini");
        let root = t.path("game dir");
        t.mkdir(&root);
        ini(&root, dlss5_reshade_ini::write_addon_only_ini).unwrap();
        ini(&root, |d| dlss5_reshade_ini::enable_renodx_dlss_nr(d, "g.exe")).unwrap();
        let text = fs::read_to_string(root.join("ReShade.ini")).unwrap();
        assert!(text.contains("AddonPath"));
        assert!(!text.contains("NeuralRenderingEnabled"));
        ini(&root, |d| dlss5_reshade_ini::write_preset(d, 3)).unwrap();
        assert!(fs::read_to_string(root.join("ReShadePreset.ini")).unwrap().contains("DLSS5_Feed@DLSS5_Feed.fx"));
        assert_eq!(fs::read_dir(&root).unwrap().count(), 2);
    }
}
