//! The OptiScaler route: DLSS 5 neural rendering without ReShade at all.
//! A port of core/optiscaler.py.
//!
//! Dagherbou's OptiScaler fork runs the neural-rendering model as an extra
//! pass over OptiScaler's upscaler output, reading the depth and motion
//! vectors the game already hands to DLSS. OptiScaler is GPL-3.0; it is
//! fetched at run time from its own release page and never bundled here.
//!
//! What the Python reaches through module globals is passed in: the network
//! and its caches (`dlss5_net::Net`), and the outside programs, PATH lookup
//! and free disk space (`Sys`), so the decisions can be diffed offline.
#![allow(clippy::result_large_err)] // PyErr is a whole Python exception

use std::path::Path;

use dlss5_core::log;
use dlss5_core::py::err::{PyErr, PyResult};
use dlss5_core::py::int::PyInt;
use dlss5_core::py::val::{self, str_of, truthy};
use dlss5_core::py::fs::{copyfile, rename};
pub use dlss5_core::py::fs::disk_free;
pub use dlss5_core::py::subprocess::which;
use dlss5_core::py::{self, fs as pyfs, os as pyos, path as pp};
use dlss5_net::Net;
use serde_json::Value;

pub const API: &str = "https://api.github.com/repos/Dagherbou/OptiScaler_DLSSNR/releases/latest";
// The same page as a list. The default build reads /latest, which has one
// answer and no second chance: if that release carries something other than
// an OptiScaler package - which is exactly what happened on the fork's page
// (#364) - the whole route would refuse to install rather than take the
// release before it.
pub const LIST_API: &str = "https://api.github.com/repos/Dagherbou/OptiScaler_DLSSNR/releases?per_page=10";

// y4my4my4m's fork: multi-frame generation on RTX 40, development builds in
// .7z archives (issue #21).
pub const FORK_API: &str = "https://api.github.com/repos/y4my4my4m/OptiScaler_DLSSNR_Multipass_MFG/releases?per_page=10";
pub const FORK: &str = "y4my4my4m";

// wilsjo2's fork runs the neural pass BEFORE super resolution, over one to
// three passes (issue #76). Offered and labelled, never chosen automatically.
pub const PRESR_API: &str = "https://api.github.com/repos/wilsjo2/OptiScaler-DLSSNR-PreSR-Multipass/releases?per_page=10";
pub const PRESR: &str = "wilsjo2";
// The same fork's rtx40-mfg zip: the pre-SR pass AND RTX 40 multi-frame
// generation (#286). Never a default: #196 and #231 were that zip landing on
// cards that had not asked for it.
pub const PRESR_MFG: &str = "wilsjo2-mfg";
// The key that fork's "before the upscaler" placement lives behind; off by
// default there, so choosing the build is not choosing the behaviour (#81).
pub const PRESR_BEFORE_SR: (&str, bool) = ("RunBeforeSR", true);

// Janblade's fork of wilsjo2's fork (#561). Offered, never chosen automatically.
pub const JANBLADE_API: &str = "https://api.github.com/repos/Janblade/OptiScaler-F5-DLSSNR-Multipass/releases?per_page=10";
pub const JANBLADE: &str = "janblade";

// The DLSS5-Feeder author's fork of wilsjo2's (CLEAN: GPL-3.0, SHA256SUMS per
// release, 2026-11-17): [DlssNr] keys re-read while the game runs.
pub const JLROUZIES_API: &str = "https://api.github.com/repos/jlrouzies-fr/OptiScaler-DLSSNR-PreSR-Multipass/releases?per_page=10";
pub const JLROUZIES: &str = "jlrouzies";

/// build -> (release list, archive words to pass over). Every fork: the
/// newest release that carries an OptiScaler PACKAGE (#364).
pub const FORKS: &[(&str, &str, &[&str])] = &[
    // "_with_DLSS" carries DLSS 310 and Streamline as well
    (FORK, FORK_API, &["with_dlss"]),
    // from v0.8.3 the optional RTX 40 MFG unlock sorts first; with no skip
    // list it went to every card and broke frame generation (#196, #231)
    (PRESR, PRESR_API, &["rtx40-mfg"]),
    (PRESR_MFG, PRESR_API, &[]),
    // 0.1.28 carries a -test- zip for DXVK and REFramework setups
    (JANBLADE, JANBLADE_API, &["-test-"]),
    (JLROUZIES, JLROUZIES_API, &["rtx40-mfg"]),
];

/// A build that exists FOR one variant takes only an archive carrying one
/// of these words.
pub const WANT: &[(&str, &[&str])] = &[(PRESR_MFG, &["rtx40-mfg"])];

// The one card the MFG variant is for (Ada, sm_89); #196 and #231.
pub const MFG_SM: i64 = 89;

/// Key -> dropdown label. "" is the build the route installs by default.
pub const BUILDS: &[(&str, &str)] = &[
    ("", "Dagherbou's DLSS-NR build  -  the newest package on its release page"),
    (FORK, "y4my4my4m's fork  -  multi-frame generation on RTX 40, development builds"),
    (PRESR, "wilsjo2's fork  -  neural rendering before the upscaler, 1-3 passes"),
    (PRESR_MFG, "wilsjo2's fork + RTX 40 MFG  -  the same pass with multi-frame generation, RTX 40 cards only"),
    (JANBLADE, "Janblade's fork  -  a fork of wilsjo2's, neural rendering before the upscaler"),
    (JLROUZIES, "jlrouzies' fork  -  wilsjo2's, with neural-rendering settings applied while the game runs"),
];

pub fn build_label(build: &str) -> Option<&'static str> {
    BUILDS.iter().find(|(k, _)| *k == build).map(|(_, v)| *v)
}

pub fn fork(build: &str) -> Option<(&'static str, &'static [&'static str])> {
    FORKS.iter().find(|(k, _, _)| *k == build).map(|(_, a, s)| (*a, *s))
}

pub fn want_of(build: &str) -> &'static [&'static str] {
    WANT.iter().find(|(k, _)| *k == build).map(|(_, w)| *w).unwrap_or(&[])
}

/// wilsjo2's packages and Janblade's/jlrouzies' forks of them: all run the
/// pass before the upscaler.
pub fn is_presr(build: &str) -> bool {
    [PRESR, PRESR_MFG, JANBLADE, JLROUZIES].contains(&build)
}

/// Why this build must not go onto this card, or "". Only the MFG variant
/// has a card (#196, #231); an unknown card is not refused.
pub fn card_refusal(build: &str, sm: &Value) -> String {
    if build != PRESR_MFG || sm.is_null() || val::eq(sm, &Value::from(MFG_SM)) {
        return String::new();
    }
    "The RTX 40 MFG package unlocks multi-frame generation on RTX 40 \
cards only. On an RTX 50 it broke frame generation (#196, #231); \
on other cards it has not been tried. \
Choose \"wilsjo2's fork\" in 'optiscaler build' for the same \
neural pass without it."
        .into()
}

// Insert opens OptiScaler's own overlay (0x2D / VK_INSERT).
pub const OVERLAY_KEY: &str = "Insert";

pub const MAIN_DLL: &str = "OptiScaler.dll";
pub const FORWARDER: &str = "nvngx.dll_dlssnr.dll";
pub const INI: &str = "OptiScaler.ini";
pub const BACKUP_SUFFIX: &str = ".dlss5-autopilot-backup";

// Names a game's loader will pick up. OptiScaler's setup offers exactly these.
pub const PROXY_NAMES: [&str; 7] =
    ["dxgi.dll", "winmm.dll", "version.dll", "dbghelp.dll", "d3d12.dll", "wininet.dll", "winhttp.dll"];
pub const DEFAULT_PROXY: &str = "dxgi.dll";

pub const PROXY_HELP: [(&str, &str); 7] = [
    ("dxgi.dll", "default - works for most D3D12 and D3D11 games"),
    ("winmm.dll", "when the game ships its own dxgi.dll, or dxgi does nothing"),
    ("version.dll", "another loader hook; try after winmm"),
    ("dbghelp.dll", "loads very early - some Unreal Engine titles need this"),
    ("d3d12.dll", "D3D12 only, and only if dxgi is already taken"),
    ("wininet.dll", "last resort for games that load none of the above"),
    ("winhttp.dll", "last resort for games that load none of the above"),
];

// Left behind by OptiScaler releases before 0.9; its setup flags them.
pub const LEGACY_FILES: [&str; 5] =
    ["nvapi64.dll", "nvngx.dll", "OptiScaler.asi", "Remove OptiScaler.bat", "Remove_OptiScaler.bat"];

// Debug symbols and import libraries the fork's archive carries.
pub const SKIP_SUFFIXES: [&str; 3] = [".pdb", ".exp", ".lib"];
// The setup scripts do by hand what this tool does itself. From v0.10.3.3
// wilsjo2's package also carries SHA256SUMS.txt (a list of its own files)
// and a 0-byte "!! EXTRACT ALL FILES TO GAME FOLDER !!" - instructions for
// people unpacking by hand, which a game folder has no use for.
pub const SKIP: [&str; 3] = ["setup_windows.bat", "setup_linux.sh", "SHA256SUMS.txt"];

/// Is this package file left out of the game folder? The install's copy
/// loop and the preview's list both ask here.
pub fn skipped(name: &str) -> bool {
    SKIP.contains(&name) || name.starts_with('!') || SKIP_SUFFIXES.contains(&py::lsuffix(Path::new(name)).as_str())
}

// What a drive keeps free beyond a package's own files - the line
// raise_if_full already calls a full drive.
pub const ROOM_MARGIN: u64 = 64 << 20;

/// Refuse before the first write when `where_`'s drive cannot take `need`
/// bytes. wilsjo2's v0.10.3.3 package unpacks to 1.95 GB (the
/// OptiScaler/nvfp4 models alone are 1.1 GB): once in the cache, beside its
/// 1.13 GB zip, and again in every game folder it goes into. A copy that
/// dies half-way has already moved the game's own files aside.
fn need_room(ctx: &Ctx, where_: &str, need: u64) -> PyResult<()> {
    let Ok(free) = ctx.sys.disk_free(where_) else { return Ok(()) };
    if free < need.saturating_add(ROOM_MARGIN) {
        let mut e = PyErr::os("OSError", Some(28), None, "No space left on device");
        e.msg = format!("{}: {}", e.msg, val::repr_str(where_));
        e.filename = Some(where_.to_string());
        return Err(e);
    }
    Ok(())
}

// What an OptiScaler package's archive is called on every release page. A
// fork's page is not only for this package: wilsjo2's display-filter tool
// was installed into game folders instead (#364).
pub const PACKAGE_WORD: &str = "optiscaler";

/// Does a RECORDED version look like an OptiScaler release of ours? A
/// version, "nightly", "?" or an unrecorded tag is not judged; this only
/// ever ADDS a sentence to a verdict already decided from the folder (#364).
pub fn is_package_tag(tag: &Value) -> bool {
    let s = if truthy(tag) { str_of(tag) } else { String::new() };
    let t = py::strip(&s).to_lowercase();
    if t.is_empty() || t == "nightly" || t == "?" {
        return true;
    }
    let rest = t.strip_prefix('v').unwrap_or(&t);
    rest.chars().next().is_some_and(dlss5_core::py::chars::is_decimal)
}

static EMPTY_STR: Value = Value::String(String::new());
static EMPTY_LIST: Value = Value::Array(Vec::new());

/// str(a.get("name", ""))
fn name_str(a: &Value) -> PyResult<String> {
    Ok(str_of(val::get(a, "name", &EMPTY_STR)?))
}

fn plen(s: &str) -> usize {
    s.chars().count()
}

fn by_len_name(v: &mut [(Value, String)]) {
    v.sort_by(|a, b| (plen(&a.1), &a.1).cmp(&(plen(&b.1), &b.1)));
}

fn carries(arcs: &[(Value, String)]) -> String {
    arcs.iter().map(|(_, n)| n.as_str()).collect::<Vec<_>>().join(", ")
}

/// The one package to install out of a release's assets: the skip list and
/// the shape (a variant is the standard name with something added) decide,
/// and what the release carried goes into the log (#196, #231, #364).
pub fn pick_archive(assets: &Value, skip: &[&str], want: &[&str]) -> PyResult<Option<Value>> {
    let src = if truthy(assets) { assets } else { &EMPTY_LIST };
    let mut arcs: Vec<(Value, String)> = Vec::new();
    for a in val::iter(src)? {
        let n = name_str(&a)?;
        let l = n.to_lowercase();
        if l.ends_with(".7z") || l.ends_with(".zip") {
            arcs.push((a, n));
        }
    }
    if arcs.is_empty() {
        return Ok(None);
    }
    // a name that ends in .zip/.7z is a str, so str() is the name itself
    let package: Vec<(Value, String)> =
        arcs.iter().filter(|(_, n)| n.to_lowercase().contains(PACKAGE_WORD)).cloned().collect();
    if package.is_empty() {
        // Something else published on the same release page (#364).
        log::write(
            &format!("OptiScaler: this release carries {} - no OptiScaler package among them, skipping it", carries(&arcs)),
            "warn",
        );
        return Ok(None);
    }
    let arcs = package;
    if !want.is_empty() {
        // A build that exists for one variant: that archive or nothing.
        let mut wanted: Vec<(Value, String)> =
            arcs.iter().filter(|(_, n)| want.iter().any(|w| n.to_lowercase().contains(w))).cloned().collect();
        by_len_name(&mut wanted);
        if wanted.is_empty() {
            log::write(
                &format!(
                    "OptiScaler: this release carries {} - none of them is the {} package, skipping it",
                    carries(&arcs),
                    want.join("/")
                ),
                "warn",
            );
            return Ok(None);
        }
        log::write(&format!("OptiScaler: this release carries {} - installing {}", carries(&arcs), wanted[0].1), "info");
        return Ok(Some(wanted[0].0.clone()));
    }
    let mut kept: Vec<(Value, String)> =
        arcs.iter().filter(|(_, n)| !skip.iter().any(|x| n.to_lowercase().contains(x))).cloned().collect();
    if kept.is_empty() {
        // Every archive matched the skip list - the names moved under us.
        log::write(
            &format!(
                "OptiScaler: every archive in this release looks like a variant ({}) - the names upstream have changed",
                carries(&arcs)
            ),
            "warn",
        );
        kept = arcs.clone();
    }
    if kept.len() > 1 {
        // The shape rule holds only between names that are the same package
        // with something added; against an unrelated archive the release's
        // own order wins.
        let mut order = kept.clone();
        by_len_name(&mut order);
        let first = &order[0].1;
        let stem = match first.rfind('.') {
            Some(i) => first[..i].to_lowercase(),
            None => first.to_lowercase(),
        };
        if !stem.is_empty() && order[1..].iter().all(|(_, n)| n.to_lowercase().starts_with(&stem)) {
            kept = order;
        }
        log::write(&format!("OptiScaler: this release carries {} - installing {}", carries(&arcs), kept[0].1), "info");
    }
    Ok(Some(kept[0].0.clone()))
}

/// [r for r in rels if dict-ish filter], sorted newest first by published_at.
fn newest_first(rels: Vec<Value>) -> PyResult<Vec<Value>> {
    let mut keys = Vec::with_capacity(rels.len());
    for r in &rels {
        let k = val::get_opt(r, "published_at")?;
        keys.push(if truthy(k) { k.clone() } else { EMPTY_STR.clone() });
    }
    val::sort_by_keys(rels, keys, true)
}

fn tag_of(rel: &Value) -> PyResult<Value> {
    Ok(val::get(rel, "tag_name", &Value::String("?".into()))?.clone())
}

fn assets_of(rel: &Value) -> PyResult<Value> {
    Ok(val::get(rel, "assets", &EMPTY_LIST)?.clone())
}

/// (tag, archive url) of the newest OptiScaler + DLSS-NR build. `build` is
/// a key of BUILDS. Through the shared cached fetcher: a stale cached
/// answer beats refusing to install.
pub fn resolve(net: &Net, build: &str) -> PyResult<(Value, Value)> {
    if let Some((api, skip)) = fork(build) {
        let want = want_of(build);
        let rels = net.json_or_html(api)?;
        let mut kept = Vec::new();
        if let Value::Array(a) = &rels {
            for r in a {
                if !truthy(val::get_opt(r, "draft")?) && !val::eq(val::get_opt(r, "tag_name")?, &Value::from("nightly")) {
                    kept.push(r.clone());
                }
            }
        }
        // GitHub orders by creation time and a fork's releases share one;
        // the "nightly" tag never changes, so its archive would be cached
        // once under that name and never refreshed.
        for rel in newest_first(kept)? {
            if let Some(a) = pick_archive(&assets_of(&rel)?, skip, want)? {
                return Ok((tag_of(&rel)?, val::index(&a, "browser_download_url")?.clone()));
            }
        }
        if !want.is_empty() {
            return Err(PyErr::new(
                "RuntimeError",
                format!(
                    "No release on wilsjo2's page carries the {} package any more. Choose \"{}\" in 'optiscaler build' for the standard one.",
                    want.join("/"),
                    build_label(PRESR).unwrap_or("").split("  -  ").next().unwrap_or("")
                ),
            ));
        }
        return Err(PyErr::new(
            "RuntimeError",
            format!("{build}'s OptiScaler fork has no release carrying an OptiScaler package (.7z or .zip)."),
        ));
    }
    if !build.is_empty() {
        return Err(PyErr::new("ValueError", format!("unknown OptiScaler build {}", val::repr_str(build))));
    }
    let rel = net.json_or_html(API)?;
    // The same rule the forks go through, so resolve() and archive_name()
    // cannot pick different packages out of one release.
    if let Some(a) = pick_archive(&assets_of(&rel)?, &[], &[])? {
        return Ok((tag_of(&rel)?, val::index(&a, "browser_download_url")?.clone()));
    }
    for older in older_releases(net)? {
        if val::eq(val::get_opt(&older, "tag_name")?, val::get_opt(&rel, "tag_name")?) {
            continue; // the one /latest just answered with
        }
        if let Some(a) = pick_archive(&assets_of(&older)?, &[], &[])? {
            return Ok((tag_of(&older)?, val::index(&a, "browser_download_url")?.clone()));
        }
    }
    Err(PyErr::new("RuntimeError", "No release on the OptiScaler DLSS-NR page carries an OptiScaler package (.zip)."))
}

/// The release page as a list, newest first, or [] - never raises from
/// the fetch (only the sort of a hostile answer can).
pub fn older_releases(net: &Net) -> PyResult<Vec<Value>> {
    let rels = match net.json_or_html(LIST_API) {
        Ok(r) => r,
        Err(_) => return Ok(Vec::new()),
    };
    let mut kept = Vec::new();
    if let Value::Array(a) = &rels {
        for r in a {
            if r.is_object() && !truthy(val::get_opt(r, "draft")?) {
                kept.push(r.clone());
            }
        }
    }
    newest_first(kept)
}

/// The archive this build would install, from the cache alone, or "".
pub fn archive_name(net: &Net, build: &str) -> PyResult<String> {
    let f = fork(build);
    let api = f.map(|x| x.0).unwrap_or(API);
    let data = net.cached_json(api)?;
    let rels: Vec<Value> = match data {
        Some(Value::Array(a)) => a,
        Some(d) if truthy(&d) => vec![d],
        _ => Vec::new(),
    };
    let mut kept = Vec::new();
    for r in rels {
        if r.is_object() && !truthy(val::get_opt(&r, "draft")?) && !val::eq(val::get_opt(&r, "tag_name")?, &Value::from("nightly")) {
            kept.push(r);
        }
    }
    let skip: &[&str] = f.map(|x| x.1).unwrap_or(&[]);
    let want = want_of(build);
    for rel in newest_first(kept)? {
        // The same choice resolve() makes, so the preview names the package
        // the install will actually fetch.
        if let Some(a) = pick_archive(&assets_of(&rel)?, skip, want)? {
            return archive_cache_name(&tag_of(&rel)?, val::index(&a, "browser_download_url")?);
        }
    }
    Ok(String::new())
}

/// The cache name of one release archive. The asset's own name is part of
/// it: by the tag alone two archives of one release shared a cache entry,
/// and the RTX 40 MFG zip was served again after the pick moved (#196).
pub fn archive_cache_name(tag: &Value, url: &Value) -> PyResult<String> {
    let url = val::as_str(url, "lower")?;
    let ext = if url.to_lowercase().ends_with(".7z") { ".7z" } else { ".zip" };
    let mut stem: String = match url.rfind('/') {
        Some(i) => url[i + 1..].to_string(),
        None => url.to_string(),
    };
    if stem.to_lowercase().ends_with(ext) {
        let n = plen(&stem) - plen(ext);
        stem = stem.chars().take(n).collect();
    }
    let mut out = String::new();
    let mut in_run = false;
    for c in stem.chars() {
        if c.is_ascii_alphanumeric() || c == '.' || c == '_' || c == '-' {
            out.push(c);
            in_run = false;
        } else if !in_run {
            out.push('_');
            in_run = true;
        }
    }
    let mut stem: String = out.chars().take(80).collect();
    if stem.is_empty() {
        stem = "archive".into();
    }
    Ok(format!("OptiScaler-DLSSNR-{}-{stem}{ext}", str_of(tag)))
}

// ---------------------------------------------------------------- outside programs

/// What subprocess.run(..., capture_output=True, text=True) returned.
#[derive(Clone, Debug, Default)]
pub struct RunOut {
    pub returncode: i64,
    pub stdout: String,
    pub stderr: String,
}

/// The parts of the machine the .7z path reaches: the programs it runs,
/// shutil.which, shutil.disk_usage().free and the 7zr.exe pin.
pub trait Sys {
    fn run(&self, args: &[String]) -> PyResult<RunOut>;
    fn which(&self, cmd: &str) -> Option<String>;
    fn disk_free(&self, path: &str) -> PyResult<u64>;
    fn seven_zr(&self) -> (Vec<String>, String) {
        let (urls, want) = dlss5_net::sources::SEVEN_ZR;
        (urls.iter().map(|s| s.to_string()).collect(), want.to_string())
    }
}

/// The real machine.
pub struct RealSys;

impl Sys for RealSys {
    fn run(&self, args: &[String]) -> PyResult<RunOut> {
        let mut c = std::process::Command::new(&args[0]);
        c.args(&args[1..]);
        #[cfg(windows)]
        {
            use std::os::windows::process::CommandExt;
            c.creation_flags(0x0800_0000); // CREATE_NO_WINDOW
        }
        let o = c.output().map_err(|e| PyErr::io(&e, None))?;
        Ok(RunOut {
            returncode: o.status.code().unwrap_or(-1) as i64,
            stdout: String::from_utf8_lossy(&o.stdout).into_owned(),
            stderr: String::from_utf8_lossy(&o.stderr).into_owned(),
        })
    }
    fn which(&self, cmd: &str) -> Option<String> {
        which(cmd)
    }
    fn disk_free(&self, path: &str) -> PyResult<u64> {
        disk_free(path)
    }
}

pub struct Ctx<'a> {
    pub net: &'a Net,
    pub sys: &'a dyn Sys,
}

/// SystemRoot\System32\tar.exe
pub fn tar_exe() -> String {
    let root = std::env::var("SystemRoot").unwrap_or_else(|_| r"C:\Windows".into());
    pp::pjoin_all(&pp::pathlib_str(&root), &["System32", "tar.exe"])
}

/// Unpack with 7-Zip's one-file 7zr.exe, fetched for this. True if it did.
/// The last resort after an installed 7-Zip and tar.exe: "install 7-Zip"
/// was the answer to #93 and #87 alike.
fn seven_zr_extract(ctx: &Ctx, archive: &str, dest: &str) -> PyResult<bool> {
    let (urls, want) = ctx.sys.seven_zr();
    for url in urls {
        let r = (|| -> PyResult<Option<bool>> {
            let exe = ctx.net.download(&url, "7zr.exe", None, false, 4)?;
            if dlss5_net::net::sha256(&exe)? != want {
                // Not the build that was pinned: never run it, and do not
                // keep it for next time either.
                pyfs::unlink_missing_ok(&exe).map_err(|e| PyErr::io(&e, Some(&exe)))?;
                return Ok(None);
            }
            let r = ctx.sys.run(&[
                exe.to_string_lossy().into_owned(),
                "x".into(),
                archive.into(),
                format!("-o{dest}"),
                "-y".into(),
            ])?;
            raise_if_full(ctx, &r, dest)?;
            Ok(Some(r.returncode == 0))
        })();
        match r {
            Ok(Some(b)) => return Ok(b),
            Ok(None) => continue,
            Err(e) => {
                if dlss5_net::net::is_disk_full(Some(&e)) {
                    return Err(e);
                }
                continue;
            }
        }
    }
    Ok(false)
}

// What 7-Zip and bsdtar print when the drive is full. They report it in a
// return code, so the advice given was "install 7-Zip" to someone out of space.
const FULL_WORDS: [&str; 2] = ["not enough space on the disk", "no space left on device"];

fn raise_if_full(ctx: &Ctx, r: &RunOut, dest: &str) -> PyResult<()> {
    if r.returncode == 0 {
        return Ok(());
    }
    let text = format!("{}{}", r.stdout, r.stderr).to_lowercase();
    // 7-Zip prints Windows' own message, in the language Windows is in, so
    // the words alone miss most of the world: a nearly empty drive says it.
    let low = (|| -> PyResult<bool> {
        let at = if pyfs::exists(dest)? { dest.to_string() } else { pp::parent(dest) };
        Ok(ctx.sys.disk_free(&at)? < (64 << 20))
    })()
    .unwrap_or(false);
    if low || FULL_WORDS.iter().any(|w| text.contains(w)) {
        let mut e = PyErr::os("OSError", Some(28), None, "No space left on device");
        e.msg = format!("{}: {}", e.msg, val::repr_str(dest));
        e.filename = Some(dest.to_string());
        return Err(e);
    }
    Ok(())
}

/// 7-Zip, if this machine has it (#93: Windows' tar.exe has no LZMA on
/// some builds, so the real thing is tried first where it exists).
pub fn seven_zip(sys: &dyn Sys) -> PyResult<Option<String>> {
    let found = [sys.which("7z"), sys.which("7za"), sys.which("7zr")];
    let fixed = [r"C:\Program Files\7-Zip\7z.exe", r"C:\Program Files (x86)\7-Zip\7z.exe"];
    for c in found.into_iter().flatten().chain(fixed.iter().map(|s| s.to_string())) {
        if !c.is_empty() {
            let p = pp::pathlib_str(&c);
            if pyfs::is_file(&p)? {
                return Ok(Some(p));
            }
        }
    }
    Ok(None)
}

fn last_chars(s: &str, n: usize) -> String {
    let c: Vec<char> = s.chars().collect();
    c[c.len().saturating_sub(n)..].iter().collect()
}

fn err_text(r: &RunOut) -> String {
    let s = if r.stderr.is_empty() { &r.stdout } else { &r.stderr };
    last_chars(py::strip(s), 300)
}

/// Unpack a .7z into dest: 7-Zip if it is here, else Windows' tar.exe,
/// else a pinned 7zr.exe.
pub fn extract_7z(ctx: &Ctx, archive: &str, dest: &str) -> PyResult<()> {
    pyfs::mkdirs(dest)?;
    let seven_err = match seven_zip(ctx.sys)? {
        Some(sz) => {
            let r = ctx.sys.run(&[sz, "x".into(), archive.into(), format!("-o{dest}"), "-y".into()])?;
            raise_if_full(ctx, &r, dest)?;
            if r.returncode == 0 {
                return Ok(());
            }
            err_text(&r)
        }
        None => String::new(),
    };
    let aname = pp::name(archive);
    let tar = tar_exe();
    if !pyfs::is_file(&tar)? {
        if seven_zr_extract(ctx, archive, dest)? {
            return Ok(());
        }
        return Err(PyErr::new(
            "RuntimeError",
            format!(
                "{aname} is a .7z archive and there is nothing here to open it: no 7-Zip, and this Windows has no tar.exe either \
(Windows 10 1803 and later ship one at {tar}). Install 7-Zip and run the install again.{}",
                if seven_err.is_empty() { String::new() } else { format!("\n\n7-Zip said: {seven_err}") }
            ),
        ));
    }
    let r = ctx.sys.run(&[tar.clone(), "-xf".into(), archive.into(), "-C".into(), dest.into()])?;
    raise_if_full(ctx, &r, dest)?;
    if r.returncode != 0 && seven_zr_extract(ctx, archive, dest)? {
        return Ok(());
    }
    if r.returncode != 0 {
        let err = err_text(&r);
        let el = err.to_lowercase();
        let mut hint = String::new();
        if el.contains("lzma") || el.contains("unsupported") {
            // The exact failure #93 reported.
            hint = "\n\nWindows' own tar.exe is built without LZMA, so it cannot open a .7z on this machine, and 7-Zip's own small \
unpacker could not be fetched either. Install 7-Zip (7-zip.org) and run the install again - it is used first when it is there."
                .into();
        }
        return Err(PyErr::new("RuntimeError", format!("tar.exe could not unpack {aname}: {err}{hint}")));
    }
    Ok(())
}

/// The archive's files in a folder under the cache, unpacked once.
pub fn unpacked(ctx: &Ctx, archive: &str) -> PyResult<String> {
    let cache = ctx.net.cache_dir()?.to_string_lossy().into_owned();
    let out = pp::pjoin_all(&cache, &["unpacked", &pp::stem_of(&pp::name(archive))]);
    if pyfs::is_dir(&out)? && !pyfs::iterdir(&out)?.is_empty() {
        return top(&out);
    }
    // Into a side folder first: an extraction that dies half-way must not
    // be taken for a complete one on the next install.
    let tmp = format!("{out}.part");
    let _ = pyfs::rmtree(Path::new(&tmp), true);
    let _ = pyfs::rmtree(Path::new(&out), true);
    // FIXED (optiscaler-unpacked): a FILE where either folder goes is our
    // cache's leftover, not something to stop at; core/'s rmtree skipped
    // it and every install of that archive failed with FileExistsError.
    for p in [&tmp, &out] {
        if pyfs::is_file(p).unwrap_or(false) {
            let _ = std::fs::remove_file(p);
        }
    }
    if py::lsuffix(Path::new(archive)) != ".7z" {
        // A .7z cannot be listed without unpacking it; raise_if_full reads
        // the failure afterwards instead.
        let need = match dlss5_core::py::zip::ZipFile::open(Path::new(archive)) {
            Ok(zf) => zf.filelist.iter().map(|i| i.file_size).sum(),
            Err(_) => 0,
        };
        need_room(ctx, &cache, need)?;
    }
    let r = if py::lsuffix(Path::new(archive)) == ".7z" {
        extract_7z(ctx, archive, &tmp).and_then(|_| dlss5_net::net::refuse_links(Path::new(&tmp)))
    } else {
        dlss5_net::net::unzip_inside(Path::new(archive), Path::new(&tmp))
    };
    if let Err(e) = r {
        if e.isa("OutsideError") {
            let _ = pyfs::rmtree(Path::new(&tmp), true);
        }
        return Err(e);
    }
    rename(&tmp, &out)?;
    top(&out)
}

/// The folder holding the files: an archive wrapped in one directory is
/// unwrapped, so OptiScaler.dll is found where the proxy rename looks.
pub fn top(root: &str) -> PyResult<String> {
    let entries = pyfs::iterdir(root)?;
    if entries.len() == 1 && pyfs::is_dir(&entries[0])? {
        return Ok(entries[0].clone());
    }
    Ok(root.to_string())
}

// ---------------------------------------------------------------- the folder

/// Is this DLL OptiScaler wearing a different name? The version resource's
/// OriginalFilename stays "OptiScaler.dll" (UTF-16) whatever the file is
/// called; two copies under two proxy names fight.
pub fn is_optiscaler(path: &str) -> bool {
    let go = || -> PyResult<bool> {
        if !pyfs::is_file(path)? {
            return Ok(false);
        }
        let n = std::fs::metadata(path).map_err(|e| PyErr::io(&e, Some(Path::new(path))))?.len();
        if n < (1 << 20) {
            return Ok(false);
        }
        let data = pyfs::read_bytes(path)?;
        let needle: Vec<u8> = MAIN_DLL.encode_utf16().flat_map(|u| u.to_le_bytes()).collect();
        Ok(memchr::memmem::find(&data, &needle).is_some())
    };
    go().unwrap_or(false)
}

/// Any OptiScaler already installed here, under whatever proxy name.
pub fn find_existing(exe_dir: &str, ignore: &str) -> Vec<String> {
    let ig = ignore.to_lowercase();
    PROXY_NAMES
        .iter()
        .filter(|n| n.to_lowercase() != ig)
        .map(|n| pp::pjoin(exe_dir, n))
        .filter(|p| is_optiscaler(p))
        .collect()
}

/// Pre-0.9 OptiScaler leftovers its setup warns about.
pub fn find_legacy(exe_dir: &str) -> PyResult<Vec<String>> {
    let mut out = Vec::new();
    for n in LEGACY_FILES {
        let p = pp::pjoin(exe_dir, n);
        if pyfs::exists(&p)? {
            out.push(p);
        }
    }
    Ok(out)
}

/// A proxy name not already taken by something else; `avoid` holds names
/// something else of this install needs (#370).
pub fn suggest_proxy(exe_dir: &str, avoid: &[Value]) -> PyResult<String> {
    let skip: Vec<String> = avoid.iter().map(|n| str_of(n).to_lowercase()).collect();
    for name in PROXY_NAMES {
        if skip.contains(&name.to_lowercase()) {
            continue;
        }
        let p = pp::pjoin(exe_dir, name);
        if !pyfs::exists(&p)? || is_optiscaler(&p) {
            return Ok(name.into());
        }
    }
    Ok(DEFAULT_PROXY.into())
}

/// Path.rglob("*") files, sorted the way WindowsPath sorts.
fn files_under(root: &str) -> PyResult<Vec<String>> {
    fn walk(d: &str, out: &mut Vec<String>) {
        let Ok(es) = dlss5_core::py::scandir::scandir(Path::new(d)) else { return };
        for e in es {
            let p = pp::pjoin(d, &e.name_str());
            if e.is_dir() && !e.is_symlink() {
                walk(&p, out);
            }
            out.push(p);
        }
    }
    let mut all = Vec::new();
    walk(root, &mut all);
    let mut out = Vec::new();
    for p in all {
        if pyfs::is_file(&p)? {
            out.push(p);
        }
    }
    out.sort_by_cached_key(|p| pp::path_key(p));
    Ok(out)
}

/// str(p.relative_to(root)) with "/" - p was built by joining onto root.
fn rel_posix(p: &str, root: &str) -> String {
    let n = if root.ends_with('\\') { root.len() } else { root.len() + 1 };
    p.get(n..).unwrap_or("").replace('\\', "/")
}

pub type Dl<'a> = &'a mut dyn FnMut(&str, &str) -> PyResult<String>;
pub type Backup<'a> = &'a mut dyn FnMut(&str) -> PyResult<()>;

/// _keep(target): preserve an existing file, through the caller's manifest
/// if given, else a .dlss5-autopilot-backup copy beside it.
fn keep(exe_dir: &str, target: &str, written: &mut Vec<String>, backup: &mut Option<Backup>) -> PyResult<()> {
    if !pyfs::is_file(target)? {
        return Ok(());
    }
    if let Some(b) = backup.as_mut() {
        return b(target);
    }
    let bak = format!("{target}{BACKUP_SUFFIX}");
    if !pyfs::exists(&bak)? && pyfs::copy2(target, &bak).is_ok() {
        written.push(rel_posix(&bak, exe_dir));
    }
    Ok(())
}

/// Extract OptiScaler into the game folder under the chosen proxy name.
/// `backup(path)` is called before anything existing is overwritten;
/// `release` is an already-resolved (tag, url). Returns the relative
/// paths written.
pub fn install(
    ctx: &Ctx,
    exe_dir: &str,
    proxy: &str,
    dl: Option<Dl>,
    log: &mut dyn FnMut(&str),
    mut backup: Option<Backup>,
    release: Option<(Value, Value)>,
) -> PyResult<Vec<String>> {
    if !PROXY_NAMES.contains(&proxy) {
        return Err(PyErr::new("ValueError", format!("{proxy} is not a proxy name OptiScaler supports.")));
    }
    let mut written: Vec<String> = Vec::new();

    let (tag, url) = match release {
        Some(r) => r,
        None => resolve(ctx.net, "")?,
    };
    log(&format!("      OptiScaler DLSS-NR {}", str_of(&tag)));
    let name = archive_cache_name(&tag, &url)?;
    let url = url.as_str().unwrap_or("").to_string();
    let z = match dl {
        Some(d) => d(&url, &name)?,
        None => ctx.net.download(&url, &name, None, false, 4)?.to_string_lossy().into_owned(),
    };

    let src_root = unpacked(ctx, &z)?;
    let members = files_under(&src_root)?;
    // only a root-level OptiScaler.dll is the one renamed to the proxy
    if !members.iter().any(|p| rel_posix(p, &src_root) == MAIN_DLL) {
        // Nothing is moved aside and nothing is written unless the archive
        // really is OptiScaler (#364). Programs first, then the rest.
        let mut names: Vec<String> = Vec::new();
        for p in &members {
            let n = pp::name(p);
            if !names.contains(&n) {
                names.push(n);
            }
        }
        names.sort_by_cached_key(|n| {
            let s = py::lsuffix(Path::new(n));
            (s != ".exe" && s != ".dll", n.to_lowercase(), n.clone())
        });
        let held = names.iter().take(6).cloned().collect::<Vec<_>>().join(", ");
        let held = if held.is_empty() { "nothing".to_string() } else { held };
        return Err(PyErr::new(
            "RuntimeError",
            format!(
                "The release {} carries no {MAIN_DLL} - it holds {held}, so it is not an OptiScaler build. \
Pick another 'optiscaler build' under settings, or try again later.",
                str_of(&tag)
            ),
        ));
    }

    // Room for the whole package before anything is moved aside: files it
    // overwrites give their space back.
    let mut need: i128 = 0;
    for src in &members {
        let member = rel_posix(src, &src_root);
        if skipped(&pp::name(src)) {
            continue;
        }
        let rel = if member == MAIN_DLL { proxy.to_string() } else { member };
        let target = pp::pjoin(exe_dir, &pp::pathlib_str(&rel));
        if let Ok(m) = std::fs::metadata(src) {
            let old = if pyfs::is_file(&target).unwrap_or(false) {
                std::fs::metadata(&target).map(|t| t.len()).ok()
            } else {
                Some(0)
            };
            if let Some(o) = old {
                need += m.len() as i128 - o as i128;
            }
        }
    }
    need_room(ctx, exe_dir, need.max(0) as u64)?;

    // A copy under a different name would load alongside this one; since
    // we can undo it, move it aside properly.
    for other in find_existing(exe_dir, proxy) {
        keep(exe_dir, &other, &mut written, &mut backup)?;
        let n = pp::name(&other);
        match pyfs::unlink(&other) {
            Ok(()) => log(&format!("      moved aside {n} - it is also OptiScaler, and two copies conflict")),
            Err(_) => log(&format!(
                "      WARNING: {n} is also OptiScaler but is locked; remove it by hand or the two will fight"
            )),
        }
    }

    for old in find_legacy(exe_dir)? {
        keep(exe_dir, &old, &mut written, &mut backup)?;
        if pyfs::unlink(&old).is_ok() {
            log(&format!("      moved aside {} (pre-0.9 OptiScaler leftover)", pp::name(&old)));
        }
    }

    for src in &members {
        let member = rel_posix(src, &src_root);
        let sname = pp::name(src);
        if skipped(&sname) {
            continue;
        }
        // OptiScaler.dll has to carry whatever name the game will load.
        let rel = if member == MAIN_DLL { proxy.to_string() } else { member };
        let target = pp::pjoin(exe_dir, &pp::pathlib_str(&rel));
        pyfs::mkdirs(&pp::parent(&target))?;
        keep(exe_dir, &target, &mut written, &mut backup)?; // someone may have a tuned OptiScaler.ini
        copyfile(src, &target)?;
        written.push(rel);
    }

    log(&format!("      OptiScaler.dll installed as {proxy}"));
    // wilsjo2's package dropped the forwarder in v0.10 ("No NR helper DLL is
    // required"), so the line is said only when one went in.
    if written.iter().any(|w| w == FORWARDER) {
        log(&format!(
            "      {FORWARDER} placed - the model refuses calls from a module whose path does not contain 'nvngx.dll'"
        ));
    }
    Ok(written)
}

// ---------------------------------------------------------------- OptiScaler.ini

// The fork's [DlssNr] section (Config.cpp reads it case-insensitively).
pub const NR_SECTION: &str = "DlssNr";
// y4my4my4m ships LogToFile=auto, which is false, so a working install had
// no evidence and was answered "it never loaded" (#110). Level 2 is Info.
pub const LOG_SECTION: &str = "Log";
pub const LOG_VALUES: [(&str, &str); 2] = [("LogToFile", "true"), ("LogLevel", "2")];
// OptiScaler's own update check compares with mainline releases, which have
// no neural rendering, and following it removes this route (#51).
pub const HOTFIX_SECTION: &str = "Hotfix";
pub const HOTFIX_VALUES: [(&str, &str); 1] = [("CheckForUpdate", "false")];
// [DlssNr] Preset, as wilsjo2's v0.10.3.3 OptiScaler.ini documents it. 0-2
// pick the model inside nvngx_dlssnr.dll: 0 its default, 1 Original, 2
// Optimized (the smaller FP8 model of NR 310.9.16.0). 3 is documented
// nowhere since and is no longer offered. The rest exist in wilsjo2's
// package only (NR_PRESET_SM): INT8 and NVFP4 run on the kernels and weights
// in its OptiScaler/nvfp4 folder, without nvngx_dlssnr.dll; FP8 2x/3x
// pass-in-one go through NVIDIA's runtime with packaged weights, so they
// need nvngx_dlssnr.dll like 1 and 2.
pub const NR_PRESETS: [(i64, &str); 12] = [
    (0, "Default"),
    (1, "Original"),
    (2, "Optimized"),
    (25, "INT8"),
    (27, "INT8 alternate training"),
    (26, "INT8 2 passes in one"),
    (28, "INT8 2 passes in one, alternate training"),
    (23, "FP8 2 passes in one"),
    (24, "FP8 3 passes in one"),
    (4, "NVFP4"),
    (21, "NVFP4 2 passes in one"),
    (22, "NVFP4 3 passes in one"),
];
// The lowest card each of those runs on: INT8 RTX 30 (sm_86), FP8 RTX 40
// (sm_89), NVFP4 RTX 50 (sm_120). Not listed: any card the runtime takes.
pub const NR_PRESET_SM: [(i64, i64); 9] =
    [(25, 86), (26, 86), (27, 86), (28, 86), (23, 89), (24, 89), (4, 120), (21, 120), (22, 120)];

/// The presets worth offering for this build on this card. An unknown card
/// gets only the runtime's own: nothing says the rest would run.
pub fn nr_presets(build: &str, sm: Option<i64>) -> Vec<(i64, &'static str)> {
    let own = build == PRESR || build == PRESR_MFG;
    NR_PRESETS
        .iter()
        .filter(|(k, _)| match NR_PRESET_SM.iter().find(|(p, _)| p == k) {
            None => true,
            Some((_, need)) => own && sm.is_some_and(|s| s >= *need),
        })
        .copied()
        .collect()
}
pub const NR_STYLES: [(i64, &str); 3] = [(0, "Standard"), (1, "Natural"), (2, "Cinematic")];
// The pre-SR forks run the model again on its own output: [DlssNr] Passes,
// clamped 1-3 there (#957). 0 is "auto": 1 is written on those builds.
pub const NR_PASSES: [(i64, &str); 3] = [(0, "auto"), (2, "2x"), (3, "3x")];
pub const NR_SCALE_MIN: i64 = 25;
pub const NR_SCALE_MAX: i64 = 100;
// Cost falls with the square: 75% is roughly half, 50% a quarter.
pub const NR_SCALE_DEFAULT: i64 = 75;

pub type Kv = Vec<(String, String)>;

fn kv(items: &[(&str, &str)]) -> Kv {
    items.iter().map(|(k, v)| (k.to_string(), v.to_string())).collect()
}

/// Set keys inside one ini section, creating the section if needed. Lines
/// outside the section are untouched, comments included.
///
/// FIXED (optiscaler-ini-dup, MEDIUM): every copy of the section and every
/// line of a key is set; a key in none of them goes at the end of the
/// first copy. core/ put start past end on a repeated header
/// ([DlssNr]...[Other]...[DlssNr]) and replaced nothing, so the second
/// copy's Enabled=false stayed; a repeated key line kept its old value.
/// FIXED (optiscaler-newline): a value is written as one line.
pub fn ini_set(text: &str, section: &str, values: &[(String, String)]) -> String {
    let mut lines: Vec<String> = py::splitlines(text).into_iter().map(String::from).collect();
    let sec = section.to_lowercase();
    let values: Vec<(String, String)> =
        values.iter().map(|(k, v)| (k.clone(), dlss5_core::fixes::one_line(v))).collect();
    // every [section] copy as (header line, end)
    let mut spans: Vec<(usize, usize)> = Vec::new();
    for (i, line) in lines.iter().enumerate() {
        let s = py::strip(line);
        if s.starts_with('[') && s.ends_with(']') {
            if let Some(last) = spans.last_mut() {
                if last.1 == usize::MAX {
                    last.1 = i;
                }
            }
            if s[1..s.len() - 1].to_lowercase() == sec {
                spans.push((i, usize::MAX));
            }
        }
    }
    if spans.is_empty() {
        if lines.last().is_some_and(|l| !py::strip(l).is_empty()) {
            lines.push(String::new());
        }
        lines.push(format!("[{section}]"));
        lines.extend(values.iter().map(|(k, v)| format!("{k}={v}")));
        return lines.join("\n") + "\n";
    }
    let n = lines.len();
    for sp in spans.iter_mut() {
        if sp.1 == usize::MAX {
            sp.1 = n;
        }
    }
    let mut seen = vec![false; values.len()];
    for &(start, end) in &spans {
        for line in lines.iter_mut().take(end).skip(start + 1) {
            let s = py::strip(line).to_string();
            if s.is_empty() || s.starts_with(';') || s.starts_with('#') || !s.contains('=') {
                continue;
            }
            let k = py::strip(s.split('=').next().unwrap_or("")).to_lowercase();
            if let Some(j) = values.iter().position(|(w, _)| w.to_lowercase() == k) {
                *line = format!("{}={}", values[j].0, values[j].1);
                seen[j] = true;
            }
        }
    }
    let (start, end) = spans[0];
    let mut insert_at = end;
    while insert_at > start + 1 && py::strip(&lines[insert_at - 1]).is_empty() {
        insert_at -= 1;
    }
    for (j, (k, v)) in values.iter().enumerate() {
        if !seen[j] {
            lines.insert(insert_at, format!("{k}={v}"));
            insert_at += 1;
        }
    }
    lines.join("\n") + "\n"
}

/// The value of `key` in `section`, or None; case-insensitive on both.
pub fn ini_get(text: &str, section: &str, key: &str) -> Option<String> {
    let mut inside = false;
    let (sec, key) = (section.to_lowercase(), key.to_lowercase());
    for line in py::splitlines(text) {
        let s = py::strip(line);
        if s.starts_with('[') && s.ends_with(']') {
            inside = s[1..s.len() - 1].to_lowercase() == sec;
            continue;
        }
        if !inside || s.is_empty() || s.starts_with(';') || s.starts_with('#') || !s.contains('=') {
            continue;
        }
        let (k, v) = s.split_once('=').unwrap_or((s, ""));
        if py::strip(k).to_lowercase() == key {
            return Some(py::strip(v).to_string());
        }
    }
    None
}

/// The [Log] keys to write: only what is needed to get a log at all.
/// LogToFile has to end up true (#110); LogLevel is only given a value
/// where there is none or the build left it on auto, so a person's own
/// level (0 to save frames, a trace level for a bug report) stays.
pub fn log_values(text: &str) -> Kv {
    let mut out = Kv::new();
    if ini_get(text, LOG_SECTION, "LogToFile").unwrap_or_default().to_lowercase() != "true" {
        out.push(("LogToFile".into(), LOG_VALUES[0].1.into()));
    }
    if ini_get(text, LOG_SECTION, "LogLevel").unwrap_or_else(|| "auto".into()).to_lowercase() == "auto" {
        out.push(("LogLevel".into(), LOG_VALUES[1].1.into()));
    }
    out
}

/// _fmt(v): bools as true/false, floats short, the rest str().
pub fn fmt(v: &Value) -> PyResult<String> {
    match v {
        Value::Bool(b) => Ok(if *b { "true" } else { "false" }.into()),
        Value::Number(n) if n.is_f64() => {
            let f = n.as_f64().unwrap_or(0.0);
            if f.is_infinite() {
                return Err(PyErr::new("OverflowError", "cannot convert float infinity to integer"));
            }
            if f.is_nan() {
                return Err(PyErr::new("ValueError", "cannot convert float NaN to integer"));
            }
            if f != f.trunc() {
                let s = val::fixed(f, 2);
                Ok(s.trim_end_matches('0').trim_end_matches('.').to_string())
            } else {
                Ok(val::fixed(f, 1))
            }
        }
        _ => Ok(str_of(v)),
    }
}

fn set_kv(v: &mut Kv, k: &str, val: String) {
    match v.iter_mut().find(|(x, _)| x == k) {
        Some(slot) => slot.1 = val,
        None => v.push((k.to_string(), val)),
    }
}

fn items(settings: &Value) -> PyResult<Vec<(String, Value)>> {
    if !truthy(settings) {
        return Ok(Vec::new());
    }
    match settings {
        Value::Object(o) => Ok(o.iter().map(|(k, v)| (k.clone(), v.clone())).collect()),
        _ => Err(PyErr::new("AttributeError", format!("'{}' object has no attribute 'items'", val::type_name(settings)))),
    }
}

/// p.read_text(encoding="utf8", errors="replace") if p.is_file() else ""
/// [Framerate] FramerateLimit: frames per second, or "auto" (no cap) for 0.
pub fn set_fps_cap(exe_dir: &str, cap: i64, log: &mut dyn FnMut(&str)) -> PyResult<()> {
    let v = if cap > 0 { cap.to_string() } else { "auto".to_string() };
    let p = pp::pjoin(exe_dir, INI);
    let r = (|| -> PyResult<()> {
        let text = read_ini(&p)?;
        write_ini(&p, &ini_set(&text, "Framerate", &[("FramerateLimit".into(), v.clone())]))?;
        log(&format!("      OptiScaler.ini: [Framerate] FramerateLimit={v}"));
        Ok(())
    })();
    match r {
        Err(e) if e.isa("OSError") => {
            log("      could not write the frame cap into OptiScaler.ini");
            Ok(())
        }
        r => r,
    }
}

fn read_ini(p: &str) -> PyResult<String> {
    if !pyfs::is_file(p)? {
        return Ok(String::new());
    }
    pyos::read_text_replace(Path::new(p)).map_err(|e| PyErr::io(&e, Some(Path::new(p))))
}

/// p.write_text(text, encoding="utf8")
fn write_ini(p: &str, text: &str) -> PyResult<()> {
    match pyos::write_text(Path::new(p), text) {
        Ok(()) => Ok(()),
        Err(pyos::WriteErr::Os(e)) => Err(pyfs::crt_err(&e, p)),
        Err(pyos::WriteErr::Encode) => Err(PyErr::new("UnicodeEncodeError", "surrogates not allowed")),
    }
}

fn pairs_text(v: &Kv) -> String {
    v.iter().map(|(k, x)| format!("{k}={x}")).collect::<Vec<_>>().join(", ")
}

/// The overlay key's name for the log line, through reshade_ini.
pub type KeyName<'a> = &'a dyn Fn() -> PyResult<String>;

pub fn overlay_key_name() -> PyResult<String> {
    dlss5_reshade_ini::overlay_key_name_py(OVERLAY_KEY)
}

/// Turn neural rendering on in OptiScaler.ini and apply the chosen dials.
/// Only the keys given are written; everything else stays as it was.
pub fn enable_nr(exe_dir: &str, log: &mut dyn FnMut(&str), settings: &Value) -> PyResult<()> {
    let p = pp::pjoin(exe_dir, INI);
    let mut values: Kv = vec![("Enabled".into(), "true".into())];
    for (k, v) in items(settings)? {
        let f = fmt(&v)?;
        set_kv(&mut values, &k, f);
    }
    let r = (|| -> PyResult<()> {
        let text = read_ini(&p)?;
        // An older release of this tool wrote the section in capitals.
        let text = text.replace("[DLSSNR]", &format!("[{NR_SECTION}]"));
        let text = ini_set(&text, NR_SECTION, &values);
        // Without this the diagnosis has nothing to read on the builds that
        // default it off, and says the install never loaded (#110).
        let logv = log_values(&text);
        let text = if logv.is_empty() { text } else { ini_set(&text, LOG_SECTION, &logv) };
        let text = ini_set(&text, HOTFIX_SECTION, &kv(&HOTFIX_VALUES));
        write_ini(&p, &text)?;
        log(&format!("      OptiScaler.ini: [{NR_SECTION}] {}", pairs_text(&values)));
        if !logv.is_empty() {
            log(&format!("      OptiScaler.ini: [{LOG_SECTION}] {} - 'did it work?' reads that log", pairs_text(&logv)));
        }
        log(&format!(
            "      OptiScaler.ini: [{HOTFIX_SECTION}] CheckForUpdate=false - its update notice compares with mainline OptiScaler, which has no neural rendering"
        ));
        let key = overlay_key_name()?;
        log(&format!("      if it does not come on, press {key} in game and tick it under DLSS Neural Rendering"));
        Ok(())
    })();
    match r {
        Err(e) if e.isa("OSError") => {
            log("      could not write OptiScaler.ini");
            Ok(())
        }
        r => r,
    }
}

/// int(v) for a JSON value, with Python's exception text.
pub fn py_int(v: &Value) -> PyResult<PyInt> {
    match v {
        Value::Bool(b) => Ok(PyInt::from_i64(*b as i64)),
        Value::Number(n) if n.is_f64() => PyInt::from_f64(n.as_f64().unwrap_or(0.0)).map_err(|c| {
            PyErr::new(
                c,
                if c == "OverflowError" { "cannot convert float infinity to integer" } else { "cannot convert float NaN to integer" },
            )
        }),
        Value::Number(n) => Ok(PyInt::parse_str(&n.to_string()).unwrap_or_else(|_| PyInt::zero())),
        Value::String(s) => PyInt::parse_str(s).map_err(|_| dlss5_core::py::int::invalid_literal(s)),
        _ => Err(PyErr::new(
            "TypeError",
            format!(
                "int() argument must be a string, a bytes-like object or a real number, not '{}'",
                val::type_name(v)
            ),
        )),
    }
}

/// Bind OptiScaler's overlay to a virtual-key code ([Menu] ShortcutKey).
/// Its default is Insert, and a keyboard without one has no way in (#88).
pub fn set_overlay_key(exe_dir: &str, vk: &Value, log: &mut dyn FnMut(&str)) -> PyResult<()> {
    if !truthy(vk) {
        return Ok(());
    }
    // FIXED (optiscaler-key): a code that is not a virtual key (1-254) is
    // "auto"; core/ wrote 0x-2D for a negative one.
    match py_int(vk) {
        Ok(i) if i.cmp_i64(1) != std::cmp::Ordering::Less && i.cmp_i64(254) != std::cmp::Ordering::Greater => {}
        _ => return Ok(()),
    }
    let p = pp::pjoin(exe_dir, INI);
    let r = (|| -> PyResult<()> {
        let text = read_ini(&p)?;
        let code = format!("0x{}", py_int(vk)?.fmt_02x());
        write_ini(&p, &ini_set(&text, "Menu", &[("ShortcutKey".into(), code)]))?;
        let code = format!("0x{}", py_int(vk)?.fmt_02x());
        log(&format!("      OptiScaler.ini: [Menu] ShortcutKey={code}"));
        Ok(())
    })();
    match r {
        Err(e) if e.isa("OSError") => {
            log("      could not write the overlay key into OptiScaler.ini");
            Ok(())
        }
        r => r,
    }
}

// wilsjo2's RTX 40 MFG package ships the unlock switched off; choosing the
// package is choosing the unlock (#286), as with the pre-SR placement (#81).
pub const MFG_SECTION: &str = "DLSSG";
pub const MFG_VALUES: [(&str, &str); 1] = [("AdaMfgUnlock", "true")];

/// Switch the RTX 40 MFG unlock on in OptiScaler.ini. False when unwritable.
pub fn enable_mfg_unlock(exe_dir: &str, log: &mut dyn FnMut(&str)) -> PyResult<bool> {
    let p = pp::pjoin(exe_dir, INI);
    let r = read_ini(&p).and_then(|text| write_ini(&p, &ini_set(&text, MFG_SECTION, &kv(&MFG_VALUES))));
    match r {
        Ok(()) => {
            log(&format!(
                "      OptiScaler.ini: [{MFG_SECTION}] AdaMfgUnlock=true - the RTX 40 multi-frame generation unlock, read when the game starts"
            ));
            Ok(true)
        }
        Err(e) if e.isa("OSError") => {
            log("      could not write OptiScaler.ini");
            Ok(false)
        }
        Err(e) => Err(e),
    }
}

// Frame generation, on any card: OptiScaler's zip ships AMD's FSR 3.1 frame
// generation libraries, so three keys turn it on (2x, RTX 20 and up).
// HUDFix keeps the HUD out of the generated frame.
pub const FG_SECTION: &str = "FrameGen";
pub const FG_VALUES: [(&str, &str); 3] = [("Enabled", "true"), ("FGInput", "upscaler"), ("FGOutput", "fsrfg")];
pub const FG_HUD: [(&str, &str); 1] = [("HUDFix", "true")];
pub const FG_LIBS: [&str; 2] =
    ["OptiScaler/amd_fidelityfx_loader_dx12.dll", "OptiScaler/amd_fidelityfx_framegeneration_dx12.dll"];

/// Turn FSR 3.1 frame generation on in OptiScaler.ini (D3D12 only). False,
/// and nothing written, when the libraries are not beside OptiScaler.
pub fn enable_fg(exe_dir: &str, log: &mut dyn FnMut(&str)) -> PyResult<bool> {
    let mut missing = Vec::new();
    for n in FG_LIBS {
        if !pyfs::is_file(&pp::pjoin(exe_dir, &pp::pathlib_str(n)))? {
            missing.push(n);
        }
    }
    if let Some(m) = missing.first() {
        log(&format!(
            "      frame generation skipped: OptiScaler build without {}",
            m.rsplit('/').next().unwrap_or("")
        ));
        return Ok(false);
    }
    let p = pp::pjoin(exe_dir, INI);
    let r = read_ini(&p).and_then(|text| {
        let text = ini_set(&text, FG_SECTION, &kv(&FG_VALUES));
        let text = ini_set(&text, "OptiFG", &kv(&FG_HUD));
        write_ini(&p, &text)
    });
    match r {
        Ok(()) => {
            log(&format!(
                "      OptiScaler.ini: [{FG_SECTION}] Enabled=true, FGInput=upscaler, FGOutput=fsrfg; [OptiFG] HUDFix=true - FSR 3.1 frame generation, 2x, any RTX card"
            ));
            Ok(true)
        }
        Err(e) if e.isa("OSError") => {
            log("      could not write OptiScaler.ini");
            Ok(false)
        }
        Err(e) => Err(e),
    }
}

/// On D3D11 the model only runs on OptiScaler's D3D12 bridge, and DLSS
/// cannot be the bridged upscaler; fsr22_12 is built into OptiScaler.
pub fn set_dx11_bridged_upscaler(exe_dir: &str, log: &mut dyn FnMut(&str)) -> PyResult<()> {
    let p = pp::pjoin(exe_dir, INI);
    let r = read_ini(&p).and_then(|text| {
        write_ini(&p, &ini_set(&text, "Upscalers", &[("Dx11Upscaler".into(), "fsr22_12".into())]))
    });
    match r {
        Ok(()) => {
            log("      OptiScaler.ini: [Upscalers] Dx11Upscaler=fsr22_12 (the model does not run on D3D11 itself; FSR 2.2 on D3D12 carries it)");
            Ok(())
        }
        Err(e) if e.isa("OSError") => {
            log("      could not write OptiScaler.ini");
            Ok(())
        }
        Err(e) => Err(e),
    }
}

// The fork's [Inputs] section: every default is already "auto" = true, but a
// hand-tuned or older ini may say otherwise, so they are written out.
// Fsr2Pattern / Fsr3Pattern stay at their default (slow loading).
pub const INPUT_KEYS: [(&str, &[(&str, &str)]); 2] = [
    (
        "fsr",
        &[
            ("EnableFsr2Inputs", "true"),
            ("UseFsr2Inputs", "true"),
            ("EnableFsr3Inputs", "true"),
            ("UseFsr3Inputs", "true"),
            ("EnableFfxInputs", "true"),
            ("UseFfxInputs", "true"),
        ],
    ),
    ("xess", &[("EnableXeSSInputs", "true")]),
];

// "auto" already lands on DLSS on an RTX card, but the point of this route
// is DLSS, so it is pinned on D3D12 (D3D11: see set_dx11_bridged_upscaler).
pub const DX12_UPSCALER: &str = "dlss";

/// Make OptiScaler take the game's FSR/XeSS calls as input and run DLSS.
/// Only the keys for the upscaler actually seen are touched.
pub fn enable_inputs(exe_dir: &str, upscaler: &str, api: &str, log: &mut dyn FnMut(&str)) -> PyResult<()> {
    let Some(keys) = INPUT_KEYS.iter().find(|(k, _)| *k == upscaler).map(|(_, v)| kv(v)) else {
        return Ok(());
    };
    let mut keys = keys;
    if upscaler == "fsr" && api == "DX11" {
        // A D3D11 game calls the D3D11 FSR2 entry points, which OptiScaler
        // hooks "instead of Dx12 one" only when told to.
        keys.push(("UseFsr2Dx11Inputs".into(), "true".into()));
    }
    let p = pp::pjoin(exe_dir, INI);
    let r = read_ini(&p).and_then(|text| {
        let mut text = ini_set(&text, "Inputs", &keys);
        if api != "DX11" {
            text = ini_set(&text, "Upscalers", &[("Dx12Upscaler".into(), DX12_UPSCALER.into())]);
        }
        write_ini(&p, &text)
    });
    match r {
        Ok(()) => {
            let tail = if api != "DX11" { format!("; [Upscalers] Dx12Upscaler={DX12_UPSCALER}") } else { String::new() };
            log(&format!("      OptiScaler.ini: [Inputs] {}{tail}", pairs_text(&keys)));
            log(&format!(
                "      the game's {} calls go into OptiScaler, which runs DLSS in their place",
                if upscaler == "fsr" { "FSR" } else { "XeSS" }
            ));
            Ok(())
        }
        Err(e) if e.isa("OSError") => {
            log("      could not write OptiScaler.ini");
            Ok(())
        }
        Err(e) => Err(e),
    }
}

/// float(v) for a JSON value, with Python's exception text.
pub fn py_float(v: &Value) -> PyResult<f64> {
    match v {
        Value::Bool(b) => Ok(*b as i64 as f64),
        Value::Number(n) => Ok(n.as_f64().unwrap_or(0.0)),
        Value::String(s) => dlss5_core::py::int::parse_float_str(s).map_err(|_| {
            PyErr::new("ValueError", format!("could not convert string to float: {}", val::repr_str(s)))
        }),
        _ => Err(PyErr::new(
            "TypeError",
            format!("float() argument must be a string or a real number, not '{}'", val::type_name(v)),
        )),
    }
}

/// int(round(x)) for a float: half to even, Python's errors.
fn round_int(x: f64) -> PyResult<PyInt> {
    if x.is_infinite() {
        return Err(PyErr::new("OverflowError", "cannot convert float infinity to integer"));
    }
    if x.is_nan() {
        return Err(PyErr::new("ValueError", "cannot convert float NaN to integer"));
    }
    PyInt::from_f64(x.round_ties_even()).map_err(|c| PyErr::new(c, ""))
}

/// FIXED (optiscaler-describe): a value int() cannot read is printed as it
/// is (NR_PRESETS.get(int(pr), pr) without the raise).
fn label_of(table: &[(i64, &str)], v: &Value) -> PyResult<String> {
    let Ok(i) = py_int(v) else { return Ok(str_of(v)) };
    for (k, l) in table {
        if i.cmp_i64(*k) == std::cmp::Ordering::Equal {
            return Ok(l.to_string());
        }
    }
    Ok(str_of(v))
}

/// Human-readable summary of the dials chosen, for the notes.
pub fn describe_nr(settings: &Value) -> PyResult<Vec<String>> {
    let mut out = Vec::new();
    if !truthy(settings) {
        return Ok(out);
    }
    let ws = val::get_opt(settings, "WorkingScale")?;
    // FIXED (optiscaler-describe): a WorkingScale that is not a finite
    // number (inf, 1e200, text) prints no line; core/ raised.
    if !ws.is_null() {
        if let Ok(f) = py_float(ws) {
            if (f * f * 100.0).is_finite() {
                let pct = round_int(f * 100.0)?;
                let cost = round_int(100.0 * (f * f))?;
                out.push(format!(
                    "model resolution {pct}% - about {cost}% of the full-size cost; the frame itself stays full detail"
                ));
            }
        }
    }
    let pr = val::get_opt(settings, "Preset")?;
    if truthy(pr) {
        out.push(format!("model preset: {}", label_of(&NR_PRESETS, pr)?));
    }
    let pv = val::get_opt(settings, "Passes")?;
    let ps = (|| -> PyResult<PyInt> {
        let f = if truthy(pv) { py_float(pv)? } else { 0.0 };
        PyInt::from_f64(f).map_err(|c| PyErr::new(c, ""))
    })()
    .unwrap_or_else(|_| PyInt::zero());
    if ps.cmp_i64(1) == std::cmp::Ordering::Greater {
        out.push(format!("model passes: {ps}x - each pass runs the whole model again, so about {ps} times its cost"));
    }
    let st = val::get_opt(settings, "Style")?;
    if truthy(st) {
        out.push(format!("style: {}", label_of(&NR_STYLES, st)?));
    }
    if truthy(val::get_opt(settings, "RunBeforeSR")?) {
        out.push(format!(
            "the neural pass runs before super resolution, at render resolution - which is what this build is for. \
OptiScaler.ini: [{NR_SECTION}] RunBeforeSR=true; turn it off there to put the pass back after the upscaler."
        ));
    }
    Ok(out)
}

pub const DRIVER_MIN: &str = "616.56";

/// A warning when this card or driver is outside what the author supports.
/// `driver` is gpu.driver_version()'s answer.
pub fn requirements_note_with(sm: &Value, driver: Option<&str>) -> PyResult<Option<String>> {
    if sm.is_null() {
        return Ok(Some(
            "The OptiScaler author states an RTX 50 series card is required. Your card could not be detected.".into(),
        ));
    }
    if val::lt(sm, &Value::from(120))? {
        return Ok(Some(
            "The OptiScaler author tested RTX 50 only. This tool installs the community nvngx_dlssnr build compiled for your card, \
which is what makes it run here; if the overlay ever says the model refused, the native route is one click away."
                .into(),
        ));
    }
    let ok = dlss5_gpu::driver_at_least_known(DRIVER_MIN, driver.unwrap_or(""));
    if ok == Some(false) {
        return Ok(Some(format!(
            "OptiScaler's DLSS-NR needs NVIDIA driver {DRIVER_MIN} or newer; you have {}. Update the driver first \
(the 3 September Game Ready driver qualifies).",
            driver.unwrap_or("None")
        )));
    }
    Ok(None)
}

pub fn requirements_note(sm: &Value) -> PyResult<Option<String>> {
    requirements_note_with(sm, dlss5_gpu::driver_version().as_deref())
}
