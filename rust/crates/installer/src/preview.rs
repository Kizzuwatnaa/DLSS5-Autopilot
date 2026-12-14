//! preview(): everything install() would write, back up, remove or touch
//! outside the game folder - without a network request or a write - and the
//! helpers it shares with install() (installer.py 761-903, 1410-1427,
//! 1658-1727, 1729-2326, 2890-2918, 2963).

use std::collections::HashSet;
use std::sync::{Arc, Mutex};

use dlss5_core::winreg::store::{Hive, Memory, Reg};
use dlss5_core::winreg::RegVal;
use dlss5_net::net::Net;
use serde_json::Value;

use super::*;
pub use dlss5_core::py::fs::{access_w, lexists};

// ------------------------------------------------------------------ seams

static RUNNING: Mutex<Option<Vec<String>>> = Mutex::new(None);
static OTHER_GPU: Mutex<Option<String>> = Mutex::new(None);
static NET: Mutex<Option<Arc<Net>>> = Mutex::new(None);
static REG: Mutex<Option<(Arc<Mutex<Memory>>, bool)>> = Mutex::new(None);

/// What _running_processes() answers; None asks tasklist.
pub fn set_running(v: Option<Vec<String>>) {
    *RUNNING.lock().unwrap() = v;
}

/// What gpupref.other_gpu() answers; None asks the machine.
pub fn set_other_gpu(v: Option<String>) {
    *OTHER_GPU.lock().unwrap() = v;
}

/// net's caches and fetcher; None is Net::system().
pub fn set_net(n: Option<Net>) {
    *NET.lock().unwrap() = n.map(Arc::new);
}

pub fn net() -> Arc<Net> {
    NET.lock().unwrap().get_or_insert_with(|| Arc::new(Net::system())).clone()
}

/// The registry vulkan/openxr read and write, and whether this process is
/// elevated; None is the real registry.
pub fn set_registry(m: Option<(Memory, bool)>) {
    *REG.lock().unwrap() = m.map(|(m, e)| (Arc::new(Mutex::new(m)), e));
}

/// The in-memory registry as it stands, for the probe to read back.
pub fn registry_now() -> Option<Memory> {
    REG.lock().unwrap().as_ref().map(|(m, _)| m.lock().unwrap().clone())
}

/// One Memory shared by every Vulkan/OpenXr made for a question.
struct Shared(Arc<Mutex<Memory>>);

impl Reg for Shared {
    fn read(&self, hive: Hive, key: &str, view: u32) -> PyResult<Vec<(String, RegVal)>> {
        self.0.lock().unwrap().read(hive, key, view)
    }
    fn query(&self, hive: Hive, key: &str, view: u32, name: &str) -> PyResult<RegVal> {
        self.0.lock().unwrap().query(hive, key, view, name)
    }
    fn set_dword(&mut self, hive: Hive, key: &str, view: u32, name: &str, value: u32) -> PyResult<()> {
        self.0.lock().unwrap().set_dword(hive, key, view, name, value)
    }
    fn delete(&mut self, hive: Hive, key: &str, view: u32, access: u32, name: &str) -> PyResult<()> {
        self.0.lock().unwrap().delete(hive, key, view, access, name)
    }
}

pub fn vulkan() -> dlss5_vulkan::Vulkan {
    match REG.lock().unwrap().as_ref() {
        Some((m, e)) => dlss5_vulkan::Vulkan {
            reg: Box::new(Shared(m.clone())),
            key: dlss5_vulkan::LAYER_KEY.into(),
            elevated: *e,
        },
        None => dlss5_vulkan::Vulkan::default(),
    }
}

pub fn openxr() -> dlss5_openxr::OpenXr {
    match REG.lock().unwrap().as_ref() {
        Some((m, _)) => dlss5_openxr::OpenXr { reg: Box::new(Shared(m.clone())), key: dlss5_openxr::LAYER_KEY.into() },
        None => dlss5_openxr::OpenXr::default(),
    }
}

/// Lower-cased names of running executables, best effort.
pub fn running_processes() -> HashSet<String> {
    if let Some(v) = RUNNING.lock().unwrap().as_ref() {
        return v.iter().cloned().collect();
    }
    let mut cmd = std::process::Command::new("tasklist");
    cmd.args(["/fo", "csv", "/nh"]);
    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt;
        cmd.creation_flags(0x0800_0000);
    }
    let Ok(out) = cmd.output() else { return HashSet::new() };
    let text = String::from_utf8_lossy(&out.stdout).into_owned();
    py::splitlines(&text)
        .into_iter()
        .filter(|l| l.starts_with('"'))
        .map(|l| l.split("\",\"").next().unwrap_or("").trim_start_matches('"').to_lowercase())
        .collect()
}

pub(crate) fn other_gpu() -> String {
    if let Some(v) = OTHER_GPU.lock().unwrap().as_ref() {
        return v.clone();
    }
    dlss5_gpupref::other_gpu().to_string()
}

// ---------------------------------------------------------------- helpers


/// pathlib's relative_to: the rest of `p` when `base` is `p` or one of
/// its parents ("." for `p` itself).
pub fn relative_to(p: &str, base: &str) -> Option<String> {
    pp::relative_to(p, base).ok()
}

/// "/".join(str(p).replace("\\", "/") for p in parts if str(p))
fn rel(parts: &[&str]) -> String {
    parts.iter().filter(|p| !p.is_empty()).map(|p| p.replace('\\', "/")).collect::<Vec<_>>().join("/")
}

fn add(lst: &mut Vec<String>, item: impl Into<String>) {
    let item = item.into();
    if !lst.contains(&item) {
        lst.push(item);
    }
}


/// Every path under `d` (Path.rglob("*") in 3.13: links not entered).
fn rglob_all(d: &str, out: &mut Vec<String>) {
    let Ok(es) = dlss5_core::py::scandir::scandir(Path::new(d)) else { return };
    for e in es {
        let p = pp::pjoin(d, &e.name_str());
        let sub = e.is_dir() && !e.is_symlink();
        out.push(p.clone());
        if sub {
            rglob_all(&p, out);
        }
    }
}

/// Member names of the newest download matching `pattern` in the cache,
/// or None when nothing is cached. Read-only.
pub fn cached_zip_members(pattern: &str) -> Option<Vec<String>> {
    let cache = net().cache.to_string_lossy().into_owned();
    // A literal pattern: 3.13's glob answers its own spelling when it exists.
    let p = pp::pjoin(&cache, pattern);
    if !lexists(&p) {
        return None;
    }
    std::fs::metadata(&p).ok()?;
    let z = dlss5_core::py::zip::ZipFile::open(Path::new(&p)).ok()?;
    Some(z.namelist().into_iter().filter(|n| !n.ends_with('/')).collect())
}

/// The programs that have to draw on the NVIDIA card.
pub fn gpu_exes(root: &str, g: &Game, opt: &Options) -> Vec<String> {
    let mut out = Vec::new();
    if let Some(e) = &g.exe {
        out.push(e.clone());
    }
    if split(g, opt) {
        out.push(pp::pjoin_all(root, &[HOST_DIR, FEEDER_HOST]));
    }
    if opt.path == UPLIFT && !is_n(&g.bitness, 64) {
        out.push(join(root, "gitc-uplift-helper64.exe"));
    }
    out
}

/// The preview's line for the graphics preference, or "".
pub fn gpu_pref_line(root: &str, g: &Game, opt: &Options) -> String {
    if !opt.gpu_pref {
        return String::new();
    }
    let other = other_gpu();
    if other.is_empty() {
        return String::new();
    }
    let names: Vec<String> = gpu_exes(root, g, opt).iter().map(|p| pp::name(p)).collect();
    if names.is_empty() {
        return String::new();
    }
    format!(
        "Windows graphics setting: {} set to 'High performance' (the NVIDIA card, not the {other} one) for this \
user. A choice you already made there is kept. 'uninstall' (--remove on the command line) takes it back out",
        names.join(" and ")
    )
}

/// The name OptiScaler goes in under: the one picked, or a free one that
/// is not a name the person's own frame generation files need.
pub fn opti_proxy_for(root: &str, opt: &Options) -> PyResult<String> {
    if !opt.opti_proxy.is_empty() {
        return Ok(opt.opti_proxy.clone());
    }
    let avoid: Vec<Value> = if opt.path == OPTI {
        dlss5_ownfg::dests(&opt.own_fg).into_iter().map(Value::String).collect()
    } else {
        vec![]
    };
    dlss5_optiscaler::suggest_proxy(root, &avoid)
}

/// Why these frame generation files cannot go in here, or "".
pub fn own_fg_refusal(root: &str, opt: &Options) -> PyResult<String> {
    if opt.path != OPTI || opt.own_fg.is_empty() {
        return Ok(String::new());
    }
    let man = previous_manifest(root)?;
    let man = match man {
        Some(m) if m.truthy() => pyjson::to_serde(&m),
        _ => Value::Object(Default::default()),
    };
    let prev = previous_route(root)?;
    let changes = match &prev {
        Some(p) if p.truthy() => !is(p, OPTI),
        _ => false,
    };
    let proxy = opti_proxy_for(root, opt)?;
    let is_opti = |p: &str| dlss5_optiscaler::is_optiscaler(p);
    dlss5_ownfg::refusal(root, &opt.own_fg, &proxy, &man, changes, Some(&is_opti))
}

/// The MFG package's warnings that can be known before it is unpacked.
pub fn mfg_warnings(g: &Game, opt: &Options, root: &str, written: &[Value]) -> Vec<String> {
    if opt.path != OPTI || opt.opti_build != dlss5_optiscaler::PRESR_MFG {
        return vec![];
    }
    let gd = if g.folder.is_empty() { root.to_string() } else { g.folder.clone() };
    let fg = dlss5_mfg::has_dlssg(&gd, Some(root), written).unwrap_or_else(|_| "?".into());
    if fg.is_empty() {
        vec![MFG_NO_DLSSG.to_string()]
    } else {
        vec![]
    }
}

/// Where the game keeps this runtime, or None. The FIRST one wins.
pub fn find_runtime(root: &str, name: &str, folder: Option<&str>) -> PyResult<Option<String>> {
    for base in [Some(root), folder].into_iter().flatten() {
        let base = pp::pathlib_str(base);
        let p = join(&base, name);
        if pyfs::is_file(&p)? {
            return Ok(Some(p));
        }
        let hits = dlss5_dlss::find_dlss_files(&base, None, &[name], &[]);
        if let Some(h) = hits.first() {
            return Ok(Some(join(&base, h)));
        }
    }
    Ok(None)
}

pub fn same_path(a: &str, b: &str) -> bool {
    match (pp::realpath(a), pp::realpath(b)) {
        (Ok(x), Ok(y)) => pp::normcase(&x) == pp::normcase(&y),
        _ => pp::normcase(a) == pp::normcase(b),
    }
}

fn mine_of(ours: &[String]) -> Vec<String> {
    ours.iter().map(|o| o.replace('\\', "/")).collect()
}

/// The game's own nvngx_dlss.dll to replace, when it is not beside the exe
/// (#225: Unreal loads it from Plugins/.../ThirdParty).
pub fn nested_game_dlss(root: &str, g: &Game, opt: &Options, x64: bool, ours: &[String]) -> PyResult<Option<String>> {
    // native_dlss is what the window read when the game was picked: with no
    // DLSS anywhere there is nothing to swap (gate 1.9.1).
    if opt.keep_game_dlss || !x64 || opt.path == UPSTREAM || !opt.native_dlss {
        return Ok(None);
    }
    let mine = mine_of(ours);
    let beside = join(root, DLSS);
    if pyfs::is_file(&beside)? && !mine.iter().any(|m| m == DLSS) {
        return Ok(None);
    }
    // Our own copy beside the exe is not the game's (gate 1.9.1).
    let f_ = pp::pathlib_str(&g.folder);
    let bases: Vec<String> = if pp::eq(&f_, root) || pp::parents_str(root).iter().any(|p| pp::eq(p, &f_)) {
        vec![f_]
    } else {
        vec![root.to_string(), f_]
    };
    for base in bases {
        // The remembered walk (#8 #18 #32); the narrow question when the
        // broad answer is empty.
        let pick = |names: &[&str]| -> Vec<String> {
            dlss5_dlss::walked(&base, Some(root), names)
                .into_iter()
                .filter(|h| pp::basename(h).to_lowercase() == DLSS)
                .collect()
        };
        let mut hits = pick(&dlss5_dlss::DLSS_FILES);
        if hits.is_empty() {
            hits = pick(&[DLSS]);
        }
        for h in hits {
            let found = join(&base, &h);
            // Compared as real paths: a junction or an 8.3 name is one file.
            if same_path(&found, &beside) {
                continue;
            }
            // Never a copy an earlier install of OURS put elsewhere.
            if dlss5_dlss::ours(&pp::parent(&found), DLSS)? {
                continue;
            }
            return Ok(Some(found));
        }
    }
    Ok(None)
}

/// The game's nvngx_dlss.dll to swap on the OptiScaler route (gate 1.9.1).
pub fn opti_dlss_target(root: &str, g: &Game, opt: &Options, ours: &[String]) -> PyResult<Option<String>> {
    let mine = mine_of(ours);
    let beside = join(root, DLSS);
    // "is it 64-bit", not "is it not 32-bit" (#190)
    let x64 = is_n(&g.bitness, 64);
    let swapped_before = pyfs::is_file(&join(root, &format!("{DLSS}{BACKUP_SUFFIX}")))?;
    if x64
        && !opt.keep_game_dlss
        && pyfs::is_file(&beside)?
        && ((opt.native_dlss && !mine.iter().any(|m| m == DLSS)) || swapped_before)
    {
        return Ok(Some(beside));
    }
    nested_game_dlss(root, g, opt, x64, ours)
}

// ---------------------------------------------------------------- preview

struct Ctx {
    root: String,
    gone: HashSet<String>,
    pre: Vec<String>,
    pv: Preview,
}

impl Ctx {
    /// Will this file still be there when install() reaches it?
    fn present(&self, r: &str) -> PyResult<bool> {
        Ok(pyfs::is_file(&join(&self.root, r))? && !self.gone.contains(r))
    }
    /// _backup's decision: the game's own file is kept, ours is not.
    fn backup(&mut self, r: &str) -> PyResult<()> {
        if self.present(r)? && !self.pre.iter().any(|p| p == r) {
            add(&mut self.pv.backups, r);
        }
        Ok(())
    }
    /// dxvk keeps a copy whenever no backup exists yet.
    fn plain_backup(&mut self, r: &str) -> PyResult<()> {
        if self.present(r)? && !pyfs::exists(&join(&self.root, &format!("{r}{BACKUP_SUFFIX}")))? {
            add(&mut self.pv.backups, r);
        }
        Ok(())
    }
    fn write(&mut self, r: &str, keep: bool) -> PyResult<()> {
        if keep {
            self.backup(r)?;
        }
        add(&mut self.pv.writes, r);
        Ok(())
    }
    /// place_probe's decisions.
    fn probe(&mut self, x64: bool, opt: &Options) -> PyResult<()> {
        let want = if x64 { dlss5_probe::ADDON64 } else { dlss5_probe::ADDON32 };
        for n in dlss5_probe::ADDONS {
            if (n != want || !opt.probe) && self.pre.iter().any(|p| p == n) && self.present(n)? {
                add(&mut self.pv.removes, format!("{n} (the in-game probe, not wanted here now)"));
            }
        }
        if opt.probe && probe_source(x64).is_some() {
            self.write(want, true)?;
        }
        Ok(())
    }
    fn swap(&mut self, have: &str, name: &str) -> PyResult<()> {
        match relative_to(have, &self.root) {
            Some(r) => self.write(&r, true),
            None => {
                self.write(have, true)?;
                self.pv.outside.push(format!(
                    "replaces the game's own {name} at {have} - outside the install folder, backed up beside itself"
                ));
                Ok(())
            }
        }
    }
    fn carry_forward(&mut self) -> PyResult<()> {
        let mut pre = self.pre.clone();
        pre.sort();
        for r in pre {
            if self.present(&r)? {
                add(&mut self.pv.writes, r);
            }
        }
        self.write(MANIFEST, false)
    }
}

fn sm_value(sm: Option<i64>) -> Value {
    sm.map(Value::from).unwrap_or(Value::Null)
}

/// Everything install() would write, back up, remove or touch outside
/// the game folder - without a single network request or write.
pub fn preview(g: &Game, opt: &Options) -> PyResult<Preview> {
    let mut pv = Preview::default();
    let root = g.install_dir();
    if g.exe_warning.truthy() {
        pv.warnings.push(games::XBOX_EXE_CHOSEN.into());
    }
    let note = launcher_warning(g);
    if !note.is_empty() {
        pv.warnings.push(note);
    }
    let (ok, why) = check_supported(g);
    if !ok {
        pv.blockers.push(jstr(&why));
    }
    // The card install() refuses before the first write (#770).
    if !opt.ignore_gpu_mismatch {
        if let Some(nd) = gpu_no_dlss() {
            if !nd.is_empty() {
                pv.blockers.push(nd);
            }
        }
    }
    // The amd route's refusal, as install() raises it before the first write.
    if opt.path == AMD {
        let why_amd = amd_refusal(g, opt);
        if !why_amd.is_empty() {
            pv.blockers.push(why_amd);
        }
    }
    if opt.path == FOVEATED {
        let why_fov = crate::foveated_refusal(g, opt)?;
        if !why_fov.is_empty() {
            pv.blockers.push(why_fov);
        }
    }
    // CheekyFoveatedDLSS's files and a game with DLSS 5 built in, as
    // install() refuses them before the first write.
    let mut why_cheeky = dlss5_core::pe::cheeky_refusal(Path::new(&g.install_dir()), &crate::cheeky_names(g, opt)?);
    if why_cheeky.is_empty() {
        why_cheeky = crate::mod_manager_refusal(&g.install_dir());
    }
    if !why_cheeky.is_empty() {
        pv.blockers.push(why_cheeky);
    }
    let why_nr = crate::builtin_nr_refusal(g, opt);
    if !why_nr.is_empty() {
        pv.blockers.push(why_nr);
    }
    // A Remix game only ever takes the remix route.
    if opt.path != ROUTE_REMIX && dlss5_remix::is_remix_game(Path::new(&root)) {
        pv.blockers.push(
            "This game has an RTX Remix mod installed (its .trex runtime is in the folder). Only the remix route \
works here - every other route installs ReShade, which crashes a Remix game before it draws a frame, and on \
DirectX 9 it would write over the Remix runtime itself. Choose the remix route, or uninstall the Remix mod first."
                .into(),
        );
    }
    // The RTX 40 MFG package on another card (gate 2.0.5).
    if opt.path == OPTI {
        let why_card = dlss5_optiscaler::card_refusal(&opt.opti_build, &sm_value(gpu_detect().1));
        if !why_card.is_empty() {
            pv.blockers.push(why_card);
        }
    }
    pv.steps = plan(g, opt)?;
    let x64 = is_n(&g.bitness, 64);
    let o2;
    let mut opt = opt;
    if opt.path == FEEDER && is(&g.api, "OpenGL") && opt.provider_is(&[3, 4]) {
        // as install() does: VORT on GL
        o2 = Options { provider: PyInt::from_i64(2), ..opt.clone() };
        opt = &o2;
    }
    let dxvk_from = dxvk_api(g, opt);
    let gv = via_dxvk(g, opt);
    let g = &gv;
    let mut proxy = if opt.path == AMD { "dxgi.dll".to_string() } else { proxy_name(&g.api, &opt.reshade_proxy) };
    if headset_only(g, opt) {
        proxy = String::new();
    }
    // 3.0: what install() refuses or leaves out of the new modes, said first.
    let o3;
    if opt.crash_guard && !opt.nr_off && NR_OFF_ROUTES.contains(&opt.path.as_str()) {
        let prev = previous_manifest(&root)?.unwrap_or(J::Dict(Dict::new()));
        let was_off = matches!(&prev, J::Dict(d) if d.get_str("nr_off").is_some_and(|v| v.truthy()));
        if !was_off && launch_crash(&root).truthy() {
            o3 = Options { nr_off: true, ..opt.clone() };
            opt = &o3;
            pv.warnings.push(
                "Crash protection: the last launch crashed with DLSS 5 on, so this install switches the neural pass \
off."
                    .into(),
            );
        }
    }
    for why in [nr_off_problem(opt), own_files_problem(g, opt)] {
        if !why.is_empty() {
            pv.blockers.push(why);
        }
    }
    if opt.nr_off && NR_OFF_ROUTES.contains(&opt.path.as_str()) {
        pv.warnings.push(NR_OFF_NOTE.into());
    }
    if opt.hud_untouched && !hud_applies(g, opt) {
        pv.warnings.push(
            "'HUD untouched' is not read on this route or build: only the pre-SR OptiScaler builds and \
DLSSNR-AMD's OptiScaler plugin run the pass before the upscaler"
                .into(),
        );
    }
    if opt.look.truthy() && !look_applies(opt) {
        pv.warnings.push("the look settings are renodx-dlss SF's and are not written on this route".into());
    }

    let gp = gpu_pref_line(&root, g, opt);
    if !gp.is_empty() {
        pv.outside.push(gp);
    }

    // Blockers: preflight's checks minus the write probe.
    if !pyfs::isdir_quiet(&root) {
        pv.blockers.push(format!("{root} does not exist."));
        return Ok(pv);
    }
    if !access_w(&root) {
        pv.blockers.push(format!(
            "No permission to write into {root} - close the game if it is running, or run as administrator."
        ));
    }
    if let Some(exe) = &g.exe {
        let n = pp::name(exe);
        if running_processes().contains(&n.to_lowercase()) {
            pv.blockers.push(format!("{n} is running. Close the game first."));
        }
    }

    // Warnings, worded as install() records them.
    let (trex, flavour, swap) = if opt.path == ROUTE_REMIX { remix_state(g, opt) } else { (None, "", false) };
    let (level, why_rel) = reliability(g, &opt.path, if opt.native_dlss { "" } else { &opt.upscaler }, swap);
    if level != STABLE {
        pv.warnings.push(format!("{level}: {why_rel}"));
    }
    let hw = hook_warning(&root, &opt.path);
    if !hw.is_empty() {
        pv.warnings.push(hw);
    }
    let mm = crate::mod_manager_warning(&root, &crate::cheeky_names(g, opt)?);
    if !mm.is_empty() {
        pv.warnings.push(mm);
    }
    let ac = dlss5_anticheat::detect(Path::new(&root), Path::new(&g.folder));
    if ac.present() {
        pv.warnings.push(format!(
            "{} detected ({}). ReShade add-ons and anti-cheat do not coexist: expect the game not to start, or \
nothing to happen, or a ban. Do not use this online.",
            ac.summary(),
            ac.evidence.join(", ")
        ));
    }
    if opt.path != ROUTE_REMIX && dlss5_reengine::detected(Path::new(&root)) {
        pv.warnings.push(dlss5_reengine::message());
    }
    // #1035: a D3D12 Agility SDK the game asks for and does not ship.
    if [FEEDER, STANDALONE, ROUTE_RENODX, UPSTREAM].contains(&opt.path.as_str()) && !split(g, opt) {
        if let Some(exe) = &g.exe {
            let why = pe::agility_unmet(Path::new(exe));
            if !why.is_empty() {
                pv.warnings.push(format!(
                    "{why} Every route that makes a Direct3D 12 device inside the game fails there with \
D3D12_ERROR_INVALID_REDIST.{}",
                    if opt.path == FEEDER && is_n(&g.bitness, 64) {
                        " 'run DLSS in a helper process' runs DLSS outside the game and may get past it."
                    } else {
                        ""
                    }
                ));
            }
        }
    }

    let preinstalled = previously_ours(&root)?;
    let mut c = Ctx { root: root.clone(), gone: HashSet::new(), pre: preinstalled, pv };

    // What the previous-route uninstall takes away first.
    let previous = previous_route(&root)?;
    if let Some(prev) = previous.as_ref().filter(|p| p.truthy()) {
        if !is(prev, &opt.path) || mode_switch(&root, g, opt)? {
            let pname = jstr(prev);
            let empty = J::Dict(Dict::new());
            let man = previous_manifest(&root)?;
            let data = or(man.as_ref(), &empty);
            let files: Vec<String> = record_files(data)?.iter().map(|f| jstr(f).replace('\\', "/")).collect();
            let suffixes = backup_suffixes();
            let mut restored: HashSet<String> = HashSet::new();
            for f in &files {
                if let Some(s) = suffixes.iter().find(|s| f.ends_with(*s)) {
                    if pyfs::is_file(&join(&root, f))? {
                        let base = f[..f.len() - s.len()].to_string();
                        add(&mut c.pv.removes, format!("{base} (put back from its backup)"));
                        restored.insert(base);
                        c.gone.insert(f.clone());
                    }
                }
            }
            for f in &files {
                if ends_any(f, &suffixes) || restored.contains(f) {
                    continue;
                }
                if pyfs::is_file(&join(&root, f))? {
                    add(&mut c.pv.removes, format!("{f} (previous {pname} install)"));
                    c.gone.insert(f.clone());
                }
            }
            let host = join(&root, HOST_DIR);
            if pyfs::is_dir(&host)? {
                add(&mut c.pv.removes, format!("{HOST_DIR}/ (previous {pname} install)"));
                let mut all = Vec::new();
                rglob_all(&host, &mut all);
                for p in all {
                    if let Some(r) = relative_to(&p, &root) {
                        c.gone.insert(rel(&[&r]));
                    }
                }
            }
            for name in RUNTIME_ARTIFACTS {
                if pyfs::is_file(&join(&root, name))? {
                    add(&mut c.pv.removes, format!("{name} (log)"));
                    c.gone.insert(name.to_string());
                }
            }
        }
    }

    // --- the RTX Remix route: everything goes inside the mod's .trex
    if opt.path == ROUTE_REMIX {
        let Some(trex) = trex else {
            c.pv.blockers.push(
                "No RTX Remix runtime (a '.trex' folder) was found in this game. This route is only for a game \
that already has an RTX Remix mod installed."
                    .into(),
            );
            return Ok(c.pv);
        };
        let tdir = rel(&[&relative_to(&trex, &root).unwrap_or_else(|| trex.clone())]);
        if flavour.is_empty() && !swap {
            c.pv.blockers.push(
                "The RTX Remix runtime installed here has no DLSS 5 neural pass (NVIDIA's own runtime has none). \
Turn on 'swap the Remix runtime' to replace it with a community build that does - experimental: it also replaces \
any game-specific fixes the mod's own runtime carries."
                    .into(),
            );
            return Ok(c.pv);
        }
        // A ReShade proxy left in the folder kills a Remix game outright.
        for name in RESHADE_PROXIES {
            if !c.present(name)? || !is_reshade(&join(&root, name)) {
                continue;
            }
            if c.pre.iter().any(|p| p == name) {
                add(&mut c.pv.writes, format!("{name}{ORPHAN_SUFFIX}"));
                add(&mut c.pv.removes, format!("{name} (our ReShade - it crashes a Remix game)"));
            } else {
                c.backup(name)?;
                add(&mut c.pv.removes, format!("{name} (a ReShade proxy - it crashes a Remix game)"));
            }
        }
        if swap {
            c.write(&rel(&[&tdir, REMIX_RUNTIME]), true)?;
            c.write(&rel(&[&tdir, REMIX_NVNGX]), true)?;
            c.pv.warnings.push(
                "the mod's own Remix runtime is being replaced; it is backed up and 'uninstall' puts it back".into(),
            );
        }
        c.write(&rel(&[&tdir, DLSSNR]), true)?;
        let conf = dlss5_remix::conf_path(Path::new(&root), Path::new(&trex)).to_string_lossy().into_owned();
        let crel = rel(&[&relative_to(&conf, &root).unwrap_or(conf.clone())]);
        let key = dlss5_remix::enable_key(if flavour.is_empty() { dlss5_remix::NEURAL } else { flavour })
            .map_err(|e| PyErr::new(e.0, ""))?;
        add(&mut c.pv.writes, format!("{crel} ({key} = True - this one line, nothing else in the file is touched)"));
        c.carry_forward()?;
        return Ok(c.pv);
    }

    // Another injector already under the proxy name?
    if opt.path != OPTI && proxy != VULKAN_LAYER {
        let existing = join(&root, &proxy);
        if pyfs::is_file(&existing)? && !is_reshade(&existing) && !c.pre.contains(&proxy) {
            if dlss5_optiscaler::is_optiscaler(&existing) {
                c.backup(&proxy)?;
                add(&mut c.pv.removes, format!("{proxy} (an OptiScaler installed by hand)"));
                for extra in [dlss5_optiscaler::FORWARDER, dlss5_optiscaler::INI] {
                    if pyfs::is_file(&join(&root, extra))? {
                        c.backup(extra)?;
                        add(&mut c.pv.removes, format!("{extra} (OptiScaler, installed by hand)"));
                    }
                }
            } else {
                c.pv.blockers.push(format!(
                    "{proxy} already exists but is not ReShade (DXVK, Special K or another injector?). Remove it \
first, then try again."
                ));
            }
        }
    }

    // A ReShade under another name.
    if opt.path != OPTI {
        for name in RESHADE_PROXIES {
            if name == proxy || !c.present(name)? || !is_reshade(&join(&root, name)) {
                continue;
            }
            if c.pre.iter().any(|p| p == name) {
                add(&mut c.pv.writes, format!("{name}{ORPHAN_SUFFIX}"));
                add(&mut c.pv.removes, format!("{name} (our ReShade under another name)"));
            } else {
                c.backup(name)?;
                add(&mut c.pv.removes, format!("{name} (a second ReShade copy)"));
            }
        }
    }

    // Add-ons of another route.
    for (route, name) in foreign_addons(&opt.path) {
        if !c.present(name)? {
            continue;
        }
        if c.pre.iter().any(|p| p == name) {
            add(&mut c.pv.writes, format!("{name}{ORPHAN_SUFFIX}"));
        } else {
            c.backup(name)?;
        }
        add(&mut c.pv.removes, format!("{name} ({route} add-on)"));
    }

    // The game's too-old compiler goes aside; uninstall brings it back.
    if opt.path != OPTI {
        if let Ok(es) = dlss5_core::py::scandir::scandir(Path::new(&root)) {
            for e in es {
                let n = e.name_str();
                // inside Python's try: an OSError ends the loop quietly
                let Ok(f) = pyfs::is_file(&join(&root, &n)) else { break };
                if f && SIDELINE.contains(&n.to_lowercase().as_str()) {
                    add(&mut c.pv.backups, format!("{n} -> {n}{SIDELINE_SUFFIX}"));
                }
            }
        }
    }

    // 0) REFramework (RE Engine games only)
    if dlss5_reengine::detected(Path::new(&root)) {
        c.plain_backup(dlss5_refw::DINPUT8)?;
        c.write(dlss5_refw::DINPUT8, false)?;
    }

    // The foveated route: CheekyFoveatedDLSS's own loader.
    if opt.path == FOVEATED {
        let loader = crate::foveated_loader(&root)?;
        if loader.is_empty() {
            return Ok(c.pv);
        }
        c.write(&loader, true)?;
        add(&mut c.pv.writes, format!("{FOVEATED_DIR}/ (its host and runtime DLLs, licences and README)"));
        if is(&g.api, "Vulkan") {
            c.write(FOVEATED_LAYER, true)?;
        }
        c.write(DLSSNR, true)?;
        let ini = join(&root, FOVEATED_INI);
        let prev = match crate::foveated_record(&root)? {
            J::Dict(d) => match d.get_str("ini") {
                Some(v) if v.truthy() => jstr(v),
                _ => String::new(),
            },
            _ => String::new(),
        };
        let mine = pyfs::is_file(&ini)?
            && !prev.is_empty()
            && dlss5_net::net::sha256(Path::new(&pp::pathlib_str(&ini)))?.to_lowercase() == prev;
        if !pyfs::exists(&ini)? || mine {
            add(&mut c.pv.writes, dlss5_core::pe::CHEEKY_INI);
        }
        c.carry_forward()?;
        return Ok(c.pv);
    }

    // The amd route: the package's own ReShade or OptiScaler.
    if opt.path == AMD {
        let api = if g.api.truthy() { Some(jstr(&g.api)) } else { None };
        let bits = if is_n(&g.bitness, 64) { Some(64) } else if is_n(&g.bitness, 32) { Some(32) } else { None };
        let Some(sub) = dlss5_amdnr::sub_route(api.as_deref(), bits, opt.native_dlss, &opt.upscaler) else {
            return Ok(c.pv);
        };
        c.write("dxgi.dll", true)?;
        if sub == dlss5_amdnr::SUB_OPTI {
            c.write("OptiScaler.ini", true)?;
            add(&mut c.pv.writes, "OptiScaler/ (OptiScaler's own files, its licences and the dlssnr-amd.asi plugin)");
        } else {
            let addon = if is_n(&g.bitness, 64) { dlss5_amdnr::ADDON64 } else { dlss5_amdnr::ADDON32 };
            for r in [addon, "ReShade.ini", "ReShadePreset.ini"] {
                c.write(r, true)?;
            }
            c.probe(is_n(&g.bitness, 64), opt)?;
            add(&mut c.pv.writes, "reshade-shaders/ (DLSS5_Feed.fx and VORT, from the package)");
        }
        add(
            &mut c.pv.writes,
            format!(
                "{}/ (the runtime, about 3,000 files, and the models read out of nvngx_dlssnr.dll - about 1 GB)",
                dlss5_amdnr::DIR
            ),
        );
        c.write(dlss5_amdnr::INI, true)?;
        c.carry_forward()?;
        return Ok(c.pv);
    }

    // 0b) DXVK - a Source engine game takes it in bin (#224).
    if !dxvk_from.is_empty() {
        let dsub = dlss5_dxvk::target_dir(Path::new(&root), x64, &dxvk_from);
        let mut names = dlss5_dxvk::files_for(&dxvk_from);
        if names.is_empty() {
            names = dlss5_dxvk::FILES;
        }
        for name in names {
            let r = rel(&[&dsub, name]);
            c.plain_backup(&r)?;
            c.write(&r, false)?;
        }
    }

    // OptiScaler: the whole route in one go.
    if opt.path == OPTI {
        for w in mfg_warnings(g, opt, &root, &[]) {
            add(&mut c.pv.warnings, w);
        }
        if opt.opti_build == dlss5_optiscaler::PRESR_MFG && opt.fg && is(&g.api, "DX12") {
            add(&mut c.pv.warnings, MFG_FSR_FG);
        }
        let oproxy = opti_proxy_for(&root, opt)?;
        for other in dlss5_optiscaler::find_existing(&root, &oproxy) {
            let n = pp::name(&other);
            c.backup(&n)?;
            add(&mut c.pv.removes, format!("{n} (another OptiScaler copy)"));
        }
        for old in dlss5_optiscaler::find_legacy(&root)? {
            let n = pp::name(&old);
            c.backup(&n)?;
            add(&mut c.pv.removes, format!("{n} (pre-0.9 OptiScaler leftover)"));
        }
        // Which archive this build installs, so the preview lists that one
        // and not whichever OptiScaler zip is in the cache.
        let arch = dlss5_optiscaler::archive_name(&net(), &opt.opti_build)?;
        let members = if arch.to_lowercase().ends_with(".zip") { cached_zip_members(&arch) } else { None };
        match members.filter(|m| !m.is_empty()) {
            Some(ms) => {
                for m in ms {
                    if dlss5_optiscaler::skipped(&pp::name(&m)) {
                        continue;
                    }
                    let w = if m == dlss5_optiscaler::MAIN_DLL { oproxy.clone() } else { m };
                    c.write(&w, true)?;
                }
            }
            None => {
                c.write(&oproxy, true)?;
                c.write(dlss5_optiscaler::FORWARDER, true)?;
                c.write(dlss5_optiscaler::INI, true)?;
                add(&mut c.pv.writes, "OptiScaler/* and Licenses/* (the rest of the package)");
            }
        }
        c.write(DLSSNR, true)?;
        if opti_needs_dlss(opt) && !(c.present(DLSS)? && opt.keep_game_dlss && !c.pre.iter().any(|p| p == DLSS)) {
            c.write(DLSS, true)?;
        } else if !opti_needs_dlss(opt) {
            if let Some(nd) = opti_dlss_target(&root, g, opt, &c.pre.clone())? {
                c.swap(&nd, DLSS)?;
            }
        }
        // The person's own frame generation files, as _place_own_fg does.
        let why_fg = own_fg_refusal(&root, opt)?;
        if !why_fg.is_empty() {
            c.pv.blockers.push(why_fg);
        }
        let (_fg_key, fg_had) = dlss5_ownfg::recorded(&man_value(&previous_manifest(&root)?))?;
        let dests_low: Vec<String> = dlss5_ownfg::dests(&opt.own_fg).iter().map(|d| d.to_lowercase()).collect();
        for n in fg_had {
            if !dests_low.contains(&n.to_lowercase()) && c.present(&n)? {
                let back = pyfs::is_file(&join(&root, &format!("{n}{BACKUP_SUFFIX}")))?;
                add(
                    &mut c.pv.removes,
                    format!(
                        "{n} (frame generation files are off now{}",
                        if back { "; your own file goes back in its place)" } else { ")" }
                    ),
                );
                c.pre.retain(|p| p != &n);
            }
        }
        if !opt.own_fg.is_empty() {
            for n in dlss5_ownfg::dests(&opt.own_fg) {
                c.write(&n, true)?;
            }
            c.pv.warnings.push(format!(
                "frame generation files ({}): {}",
                dlss5_ownfg::label(&opt.own_fg),
                dlss5_ownfg::UNTRIED
            ));
        }
        c.carry_forward()?;
        return Ok(c.pv);
    }

    if let Some(emu) = g.emu {
        c.pv.outside.push(format!(
            "{}: its own config is switched to the render backend ReShade can reach (backed up beside it; \
'uninstall' restores it)",
            emu.name
        ));
    }
    // 1) ReShade
    if is(&g.api, "Vulkan") {
        // install_layer's questions, in its order (gate 2.0.9).
        let vk = vulkan();
        let (found, machine_too) = vk.will_do(x64)?;
        if let Some(f) = found {
            c.pv.outside.push(format!("reuses the existing ReShade Vulkan layer ({f})"));
        } else {
            c.pv.outside.push(format!(
                "Vulkan layer: {} registered for this user (files in {}) - it loads into EVERY Vulkan application \
until 'uninstall' removes it",
                dlss5_vulkan::LAYER_NAME,
                dlss5_vulkan::layer_dir()
            ));
            c.pv.warnings.push(if machine_too {
                "the Vulkan layer is global, and also registered for all users because this tool is running as \
administrator; 'uninstall' removes that part only while the tool runs as administrator"
                    .into()
            } else {
                "the Vulkan layer is global; 'uninstall' removes it again".into()
            });
            if machine_too {
                c.pv.outside.push(format!(
                    "this tool is running as administrator, so a copy of the layer also goes into {} and on the \
machine's list (all users) - the only one a game started as administrator reads; taking that one off again needs \
this tool run as administrator",
                    vk.machine_dir()
                ));
            }
        }
    } else if headset_only(g, opt) {
        c.pv.warnings.push(VR_HEADSET_NOTE.into());
    } else {
        c.write(&proxy, true)?;
    }
    c.probe(x64, opt)?;
    if opt.vr && x64 {
        let xr = openxr();
        let found = xr.existing_registration();
        match found {
            Some(f) if !xr.is_ours(&f) => {
                c.pv.outside.push(format!("reuses the existing ReShade OpenXR layer ({f})"));
            }
            _ => c.pv.outside.push(format!(
                "OpenXR layer (VR): {} registered for this user (files in {}) - it loads into EVERY OpenXR \
application until the last VR install is removed",
                dlss5_openxr::LAYER_NAME,
                dlss5_openxr::layer_dir()
            )),
        }
        c.pv.warnings.push(
            "VR: ReShade loads into the headset image, the DLSS 5 pass does not run there with ReShade's \
OpenXR layer; OpenXR games only (not OpenVR/SteamVR)"
                .into(),
        );
    } else if opt.vr {
        c.pv.warnings.push("VR: the OpenXR layer is 64-bit only - nothing is registered for this 32-bit game".into());
    }
    let host = HOST_DIR;
    let sp = split(g, opt);
    if sp {
        add(&mut c.pv.writes, rel(&[host, "dxgi.dll"]));
    }

    // 2) the path-specific middle
    if opt.path == BRIDGE {
        c.write(BRIDGE_ADDON, true)?;
        if c.present(LEGACY_BRIDGE_ADDON)? {
            add(&mut c.pv.removes, format!("{LEGACY_BRIDGE_ADDON} (older bridge, conflicts)"));
        }
    } else if c.present(LEGACY_BRIDGE_ADDON)? {
        add(
            &mut c.pv.removes,
            format!(
                "{LEGACY_BRIDGE_ADDON} (an older bridge add-on - ReShade would load it beside this route's; it comes \
back on uninstall)"
            ),
        );
    }
    let lum_fx = |p: &PyInt, dflt: &'static str| -> &'static str {
        LUMENITE_PROVIDER_FX
            .iter()
            .find(|(k, _)| p.cmp_i64(*k) == std::cmp::Ordering::Equal)
            .map(|(_, v)| *v)
            .unwrap_or(dflt)
    };
    if opt.path == FEEDER {
        for h in sources::RESHADE_HEADERS {
            c.write(&rel(&[SHADERS, h]), true)?;
        }
        c.write(feeder_addon(g, opt), true)?;
        c.write(&rel(&[SHADERS, FEEDER_FX]), true)?;
        if sp {
            add(&mut c.pv.writes, rel(&[host, FEEDER_HOST]));
        }
        if opt.provider_is(&[3, 4]) && foreign_lumenite(&root, &previously_ours(&root)?, LUMENITE_MARKER).is_some() {
            c.pv.warnings.push("LumeniteFX is already installed here - your copy is used, nothing duplicated".into());
        } else if opt.provider_is(&[3, 4]) {
            let mut listed = false;
            let want = lum_fx(&opt.provider, "lumenite_kernel.fx").to_lowercase();
            for m in cached_zip_members(sources::LUMENITE_ZIP_NAME).unwrap_or_default() {
                let parts: Vec<&str> = m.split('/').skip(1).collect(); // drop the archive root
                if parts.len() != 2 && parts.len() != 3 {
                    continue;
                }
                let last = parts[parts.len() - 1];
                let tail = last.to_lowercase();
                let wh = parts[..parts.len() - 1].join("/").to_lowercase();
                if wh == "shaders" && tail.ends_with(".fx") {
                    if tail != want {
                        continue;
                    }
                    add(&mut c.pv.writes, rel(&[SHADERS, last]));
                } else if wh == "shaders/include" && tail.ends_with(".fxh") {
                    add(&mut c.pv.writes, rel(&[INCLUDE, last]));
                } else if wh == "textures" && tail.ends_with(".png") {
                    add(&mut c.pv.writes, rel(&[TEXTURES, last]));
                } else {
                    continue;
                }
                listed = true;
            }
            if !listed {
                add(&mut c.pv.writes, rel(&[SHADERS, lum_fx(&opt.provider, "lumenite_Kernel.fx")]));
                add(&mut c.pv.writes, rel(&[INCLUDE, "lumenite_*.fxh"]));
                add(&mut c.pv.writes, rel(&[TEXTURES, "lumenite_*.png"]));
            }
        } else if (opt.provider_is(&[2]) || (is(&g.api, "OpenGL") && opt.provider_is(&[3, 4])))
            && foreign_lumenite(&root, &c.pre, VORT_FX).is_none()
        {
            // what install writes: VORT for 2, and for LumeniteFX on OpenGL
            add(&mut c.pv.writes, rel(&[SHADERS, VORT_FX]));
            add(&mut c.pv.writes, rel(&[VORT_INCLUDE, "vort_*.fxh"]));
            add(&mut c.pv.writes, rel(&[TEXTURES, VORT_TEXTURE]));
        }
    }

    // 5/6/7) DLSS parts: in host64/ on the 32-bit feeder path
    let dlss_dir = if sp { host } else { "" };
    if opt.path == UPSTREAM {
        c.write(UPSTREAM_ADDON, true)?;
    } else if opt.path == UPLIFT {
        for n in sources::UPLIFT_ADDONS {
            c.write(n, true)?;
        }
        for n in sources::UPLIFT_SHADERS {
            c.write(&rel(&[SHADERS, n]), true)?;
        }
        if c.present(DLSSNR)? && !c.pre.iter().any(|p| p == DLSSNR) {
            c.pv.warnings.push(format!(
                "the {DLSSNR} beside the executable is moved aside (uninstall puts it back): on RTX 50 NVIDIA's DLSS \
would load it first, and GITC-Uplift cannot use that copy"
            ));
        }
    } else if opt.path == STANDALONE {
        for h in sources::RESHADE_HEADERS {
            c.write(&rel(&[SHADERS, h]), true)?;
        }
        c.write(STANDALONE_ADDON, true)?;
        c.write(STANDALONE_BRIDGE, true)?;
        c.write(&rel(&[SHADERS, STANDALONE_FX]), true)?;
        if foreign_lumenite(&root, &c.pre, VORT_FX).is_some() {
            c.pv.warnings.push("VORT is already installed here - your copy is used, nothing duplicated".into());
        } else {
            c.write(&rel(&[SHADERS, VORT_FX]), true)?;
            let mut listed = false;
            for m in cached_zip_members(sources::VORT_ZIP_NAME).unwrap_or_default() {
                let parts: Vec<&str> = m.split('/').skip(1).collect();
                if parts.len() == 3
                    && parts[0].to_lowercase() == "shaders"
                    && parts[1].to_lowercase() == "includes"
                    && parts[2].to_lowercase().ends_with(".fxh")
                {
                    add(&mut c.pv.writes, rel(&[VORT_INCLUDE, parts[2]]));
                    listed = true;
                }
            }
            if !listed {
                add(&mut c.pv.writes, rel(&[VORT_INCLUDE, "vort_*.fxh"]));
            }
            c.write(&rel(&[TEXTURES, VORT_TEXTURE]), true)?;
        }
    } else {
        c.write(&rel(&[dlss_dir, if opt.path == ROUTE_RENODX { RENODX_SF } else { RENODX }]), true)?;
    }
    c.write(&rel(&[if opt.path == UPLIFT { UPLIFT_DIR } else { dlss_dir }, DLSSNR]), true)?;
    let game_has = c.present(DLSS)?;
    if opt.path != UPSTREAM && opt.path != UPLIFT && !(x64 && !sp && game_has && opt.keep_game_dlss) {
        c.write(&rel(&[dlss_dir, DLSS]), true)?;
        let pre = c.pre.clone();
        if let Some(nd) = nested_game_dlss(&root, g, opt, x64, &pre)? {
            if !same_path(&nd, &join(&root, &rel(&[dlss_dir, DLSS]))) {
                c.swap(&nd, DLSS)?;
            }
        }
    }
    if opt.path == STANDALONE && !(c.present(DLSSG)? && opt.keep_game_dlss) {
        c.write(DLSSG, true)?;
    }
    if !opt.dlssd.is_empty() {
        if let Some(rr) = find_runtime(&root, DLSSD, Some(&g.folder))? {
            match relative_to(&rr, &root) {
                Some(r) => c.write(&r, true)?,
                None => {
                    // The game keeps it above the install folder.
                    c.write(&rr, true)?;
                    c.pv.outside.push(format!(
                        "replaces the game's own {DLSSD} at {rr} - outside the install folder, backed up beside itself"
                    ));
                }
            }
        }
    }

    // 8b) RTX 40 multi-frame generation, when it applies here
    let api = jstr(&g.api);
    if opt.mfg && dlss5_mfg::applies(gpu_detect().1, &api, &root, Some(&g.folder))?.0 {
        let taken: Vec<String> =
            if dlss5_reengine::detected(Path::new(&root)) { vec![dlss5_refw::DINPUT8.to_string()] } else { vec![] };
        let lname = dlss5_mfg::loader_name(g.exe.as_deref(), &taken, Some(&root), &[])?;
        let plug = if lname.is_none() { dlss5_mfg::existing_plugins(&root)? } else { None };
        match (lname, plug) {
            (None, None) => c.pv.warnings.push(format!(
                "multi-frame generation will be skipped: {} imports none of {} that is free here, so the ASI loader \
has no name it would be loaded under",
                g.exe.as_ref().map(|e| pp::name(e)).unwrap_or_else(|| "the executable".into()),
                dlss5_mfg::LOADER_NAMES.join(", ")
            )),
            (None, Some(_)) => {
                // Another mod's loader is here: the unlock goes into its
                // plugins folder (#137).
                for n in dlss5_mfg::PLUGIN_FILES {
                    c.write(&format!("{}/{n}", dlss5_mfg::PLUGINS_DIR), false)?;
                }
                c.write(dlss5_mfg::UI_ADDON, false)?;
            }
            (Some(l), _) => {
                for n in dlss5_mfg::FILES {
                    c.write(n, false)?;
                }
                c.plain_backup(&l)?;
                c.write(&l, false)?;
                c.write(&format!("{}.ini", &l[..l.len() - 4]), true)?;
            }
        }
    } else if !opt.mfg {
        // remove_leftovers' list: the loader only comes out with the unlock.
        let pre_low: Vec<String> = c.pre.iter().map(|p| p.to_lowercase()).collect();
        let mut names: Vec<String> = dlss5_mfg::FILES.iter().map(|s| s.to_string()).collect();
        names.extend(dlss5_mfg::PLUGIN_FILES.iter().map(|x| format!("{}/{x}", dlss5_mfg::PLUGINS_DIR)));
        let unlock_here = names.iter().any(|n| pre_low.contains(&n.to_lowercase()));
        for n in &names {
            if c.pre.contains(n) || pre_low.contains(&n.to_lowercase()) {
                add(&mut c.pv.removes, format!("{n} (multi-frame generation is off now)"));
            }
        }
        if unlock_here {
            for n in dlss5_mfg::LOADER_NAMES {
                if !pre_low.contains(&n.to_lowercase()) {
                    continue;
                }
                let back = pyfs::is_file(&join(&root, &format!("{n}{}", dlss5_mfg::BACKUP_SUFFIX)))?;
                add(
                    &mut c.pv.removes,
                    format!(
                        "{n} (the ASI loader, multi-frame generation is off now{}",
                        if back { "; your own file goes back in its place)" } else { ")" }
                    ),
                );
                let lini = format!("{}.ini", &n[..n.len() - 4]);
                if pre_low.contains(&lini.to_lowercase()) {
                    add(&mut c.pv.removes, format!("{lini} (the loader's settings)"));
                }
            }
        }
    }
    // A pinned feeder build older than the D3D10 relay is a blocker.
    let tag = opt.feeder_tag.as_str();
    if opt.path == FEEDER
        && is(&g.api, "DX10")
        && !tag.is_empty()
        && sources::feeder_key(Some(tag)) < sources::feeder_key(Some(sources::FEEDER_DX10_MIN))
    {
        c.pv.blockers.push(format!(
            "DLSS5-Feeder {tag} refuses Direct3D 10 games - pick {} or newer in 'feeder build'",
            sources::FEEDER_DX10_MIN
        ));
    }
    if opt.path == FEEDER && !tag.is_empty() {
        let tkey = sources::feeder_key(Some(tag));
        if sp && is_n(&g.bitness, 64) && tkey < sources::feeder_key(Some(FEEDER_HELPER_MIN)) {
            c.pv.blockers.push(format!(
                "DLSS5-Feeder {tag} has no 64-bit helper mode - pick 1.18.0 or newer in 'feeder build'"
            ));
        }
        if opt.provider_is(&[dlss5_reshade_ini::BUILTIN]) && tkey < sources::feeder_key(Some(dlss5_reshade_ini::BUILTIN_MIN)) {
            c.pv.blockers.push(format!(
                "DLSS5-Feeder {tag} has no built-in motion vectors - pick {} or newer in 'feeder build'",
                dlss5_reshade_ini::BUILTIN_MIN
            ));
        }
    }

    // Highlight protect: place_highlight_protect's decisions - its shader,
    // and the technique switched on in ReShadePreset.ini (the bridge route
    // has no preset of its own until then).
    if crate::probeaddon::HP_ROUTES.contains(&opt.path.as_str()) {
        let hp = rel(&[SHADERS, dlss5_reshade_ini::HP_EFFECT]);
        if opt.highlight_protect {
            if crate::probeaddon::hp_source().is_none() {
                add(&mut c.pv.warnings, "highlight protect is not in this build - skipped");
            } else {
                c.write(&hp, true)?;
                c.write("ReShadePreset.ini", true)?;
            }
        } else if c.pre.iter().any(|p| p == &hp) && c.present(&hp)? {
            add(&mut c.pv.removes, format!("{hp} (highlight protect is off)"));
        }
    }

    // 8/9/10) host64, ReShade configuration, the cfg
    if sp {
        add(&mut c.pv.writes, rel(&[host, "ReShade.ini"]));
    }
    c.write("ReShade.ini", true)?;
    if opt.path == FEEDER {
        c.write("ReShadePreset.ini", true)?;
        c.write(dlss5_feedcfg::NAME, true)?;
    } else if opt.path == BRIDGE {
        c.write(dlss5_feedcfg::BRIDGE_NAME, true)?;
    }

    // The manifest carries forward what an earlier install left.
    c.carry_forward()?;
    Ok(c.pv)
}

