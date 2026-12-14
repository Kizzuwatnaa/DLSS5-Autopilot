//! Downloading and applying an update to this executable - the port of
//! core/selfupdate.py.
//!
//! A running .exe cannot overwrite itself on Windows, so the swap is done by
//! a tiny batch file that waits for this process to exit, replaces the file,
//! and starts the new one. The old executable is kept as .old.exe through
//! the new build's first run, so a bad build can be rolled back by hand, and
//! removed the next time the tool starts (settle()).
//!
//! Deliberately conservative:
//!   - the download is verified to be a real 64-bit PE of a sane size before
//!     anything is replaced;
//!   - the swap only happens after the user asks for it, never on its own;
//!   - nothing is deleted during the swap, only renamed; the old build goes
//!     only after the new one has come up once (settle()).
//!
//! Two release layouts are understood: one self-contained .exe, or the .exe
//! with an `_internal` folder beside it (a one-folder build); then the whole
//! folder is fetched and the swap replaces the folder as well as the .exe.
//! This updater has to know both BEFORE such a release exists: the copy
//! already on someone's PC is the one that will install it.
//!
//! In Rust there is no "running from source": running_exe() is always the
//! exe itself (set_running_exe() stands in for sys.frozen in the diff).
#![allow(clippy::result_large_err)] // PyErr is a whole Python exception: class, text, chain

use std::fs;
use std::io::{Read, Seek, SeekFrom};
use std::path::{Path, PathBuf};
use std::sync::Mutex;
use std::time::{SystemTime, UNIX_EPOCH};

use dlss5_core::py::err::{PyErr, PyResult};
use dlss5_core::py::json::J;
use dlss5_core::py::val::{self as pyval, truthy};
use dlss5_core::py::{self, fs as pyfs, path as pypath, subprocess, tempfile};
use dlss5_net::Net;
use serde_json::Value;

pub const MIN_BYTES: u64 = 4 * 1024 * 1024; // a real one-file build is ~11 MB
/// PyInstaller's one-folder layout keeps the runtime beside the .exe here.
pub const INTERNAL: &str = "_internal";
pub const PREFIX: &str = "dlss5-autopilot-update-";
/// The version whose window has come up at least once on this machine.
pub const SETTLED: &str = "update_settled";

fn update_error(msg: impl Into<String>) -> PyErr {
    PyErr::new("UpdateError", msg)
}

fn s(p: &Path) -> String {
    p.to_string_lossy().into_owned()
}

// ---------------------------------------------------------------- where we are

static EXE: Mutex<Option<Option<PathBuf>>> = Mutex::new(None);

/// The .exe to replace. Python answers None when running from source; a
/// Rust build is always an exe.
pub fn running_exe() -> Option<PathBuf> {
    if let Some(v) = EXE.lock().unwrap().clone() {
        return v;
    }
    std::env::current_exe().ok()
}

/// Stand in for sys.frozen / sys.executable (None: back to current_exe()).
pub fn set_running_exe(v: Option<Option<PathBuf>>) {
    *EXE.lock().unwrap() = v;
}

fn now() -> f64 {
    SystemTime::now().duration_since(UNIX_EPOCH).map(|d| d.as_secs_f64()).unwrap_or(0.0)
}

// ---------------------------------------------------------------- checking a build

pub fn is_win64_pe(p: &Path) -> bool {
    let Ok(mut f) = fs::File::open(p) else { return false };
    let mut head = Vec::new();
    if (&mut f).take(0x40).read_to_end(&mut head).is_err() || head.len() < 0x40 || &head[..2] != b"MZ" {
        return false;
    }
    let off = u32::from_le_bytes([head[0x3c], head[0x3d], head[0x3e], head[0x3f]]);
    if f.seek(SeekFrom::Start(off as u64)).is_err() {
        return false;
    }
    let mut sig = Vec::new();
    if f.take(6).read_to_end(&mut sig).is_err() {
        return false;
    }
    sig.len() == 6 && &sig[..4] == b"PE\0\0" && u16::from_le_bytes([sig[4], sig[5]]) == 0x8664
}

/// The hash for `name` from a sha256sum-style listing (paths allowed).
pub fn expected_hash(sums: &str, name: &str) -> Option<String> {
    for line in py::splitlines(sums) {
        let parts: Vec<&str> = py::strip(line).split(py::isspace).filter(|x| !x.is_empty()).collect();
        if parts.len() >= 2 && parts[1].trim_start_matches('*').replace('\\', "/").ends_with(name) {
            return Some(parts[0].to_lowercase());
        }
    }
    None
}

/// FIXED (selfupdate-hash): the Rust build's lookup. expected_hash matches
/// by endswith, so an "old-DLSS5-Autopilot-rs.exe" line listed first gave
/// its hash and a good build was refused; here the listed file's own name
/// (after any folder) must be `name`, ignoring case.
pub fn expected_hash_exact(sums: &str, name: &str) -> Option<String> {
    let want = name.to_lowercase();
    for line in py::splitlines(sums) {
        let parts: Vec<&str> = py::strip(line).split(py::isspace).filter(|x| !x.is_empty()).collect();
        if parts.len() >= 2 {
            let listed = parts[1].trim_start_matches('*').replace('\\', "/");
            if listed.rsplit('/').next().unwrap_or("").to_lowercase() == want {
                return Some(parts[0].to_lowercase());
            }
        }
    }
    None
}

// ---------------------------------------------------------------- fetching

/// Staging folders of ours older than a day: a finished or failed update.
pub fn prune_old_staging(max_age: f64) {
    let t = now();
    for d in pypath::glob(Path::new(&tempfile::gettempdir()), &format!("{PREFIX}*")) {
        let Ok(m) = fs::metadata(&d) else { continue };
        if m.is_dir() {
            if let Ok(mt) = py::os::mtime(&d) {
                if t - mt > max_age {
                    let _ = pyfs::rmtree(&d, true);
                }
            }
        }
    }
}

/// Download the latest release and return the extracted .exe.
///
/// The staging folder goes if anything fails; one from an update that
/// finished is emptied by the swap script and removed on the next fetch.
pub fn fetch(net: &Net, progress: Option<&mut dyn FnMut(i64, i64)>) -> PyResult<PathBuf> {
    fetch_build(net, progress, false)
}

/// fetch() for the Rust build: only the release asset named
/// dlss5_update::RUST_ASSET is looked at, so a Rust build never downloads
/// the Python one (deliberate divergence, PORTING.md); SHA256SUMS.txt must
/// list that name. A release without it has "no downloadable build".
pub fn fetch_rs(net: &Net, progress: Option<&mut dyn FnMut(i64, i64)>) -> PyResult<PathBuf> {
    fetch_build(net, progress, true)
}

fn fetch_build(net: &Net, progress: Option<&mut dyn FnMut(i64, i64)>, rust: bool) -> PyResult<PathBuf> {
    prune_old_staging(24.0 * 3600.0);
    let workdir = tempfile::mkdtemp(PREFIX)?;
    match fetch_into(net, &workdir, progress, rust) {
        Ok(p) => Ok(p),
        Err(e) => {
            let _ = pyfs::rmtree(&workdir, true);
            Err(e)
        }
    }
}

/// next(a["browser_download_url"] for a in assets if pred(a["name"]))
fn first_url(assets: &[Value], pred: &dyn Fn(&Value) -> PyResult<bool>) -> PyResult<Value> {
    for a in assets {
        if pred(pyval::index(a, "name")?)? {
            return Ok(pyval::index(a, "browser_download_url")?.clone());
        }
    }
    Ok(Value::Null)
}

/// urllib's Request takes str(url): a number is "unknown url type: '5'".
fn url_str(v: &Value) -> String {
    pyval::str_of(v)
}

fn write_member(arc: &mut py::zip::ZipFile, n: &str, dest: &Path) -> PyResult<()> {
    let data = arc.read(n)?;
    py::os::write_bytes(dest, &data).map_err(|e| PyErr::io(&e, Some(dest)))
}

fn tree_size(d: &Path) -> u64 {
    let mut total = 0;
    let Ok(rd) = fs::read_dir(d) else { return 0 };
    for e in rd.flatten() {
        let p = e.path();
        let lm = fs::symlink_metadata(&p);
        if lm.as_ref().map(|m| m.is_dir() && !m.file_type().is_symlink()).unwrap_or(false) {
            total += tree_size(&p);
        }
        if let Ok(m) = fs::metadata(&p) {
            if m.is_file() {
                total += m.len();
            }
        }
    }
    total
}

fn fetch_into(net: &Net, workdir: &Path, progress: Option<&mut dyn FnMut(i64, i64)>, rust: bool) -> PyResult<PathBuf> {
    let rel = net.json_get(dlss5_update::API)?;
    let empty = Value::Array(Vec::new());
    let mut assets = pyval::iter(pyval::get(&rel, "assets", &empty)?)?;
    let build = if rust { dlss5_update::RUST_ASSET } else { "dlss5-autopilot.exe" };
    if rust {
        // the Rust build and the hash list; nothing else of the release
        assets.retain(|a| matches!(a.get("name").and_then(|n| n.as_str()), Some(n) if n == build || n == "SHA256SUMS.txt"));
    }
    let zip_url = first_url(&assets, &|n| Ok(pyval::as_str(n, "lower")?.to_lowercase().ends_with(".zip")))?;
    let exe_url = first_url(&assets, &|n| Ok(pyval::as_str(n, "lower")?.to_lowercase().ends_with(".exe")))?;
    let sums_url = first_url(&assets, &|n| Ok(n.as_str() == Some("SHA256SUMS.txt")))?;
    let tag_v = pyval::get_opt(&rel, "tag_name")?;
    let tag = if truthy(tag_v) { pyval::as_str(tag_v, "lstrip")?.trim_start_matches(['v', 'V']).to_string() } else { "new".into() };
    let wd = s(workdir);

    let out: PathBuf;
    if truthy(&zip_url) {
        // fresh every time: the cache is keyed by tag, and a rebuilt tag kept
        // serving the first build, which then failed the hash
        let z = net.download(&url_str(&zip_url), &format!("update-{tag}.zip"), progress, true, 4)?;
        let mut arc = py::zip::ZipFile::open(&z)?;
        let names = arc.namelist();
        let Some(member) = names.iter().find(|n| n.to_lowercase().ends_with(".exe")).cloned() else {
            return Err(update_error("The release archive contains no executable."));
        };
        let base = match member.rfind('/') {
            Some(i) => format!("{}/", &member[..i]),
            None => String::new(),
        };
        let lead = format!("{base}{INTERNAL}/");
        let folder: Vec<String> = names.iter().filter(|n| n.starts_with(&lead) && !n.ends_with('/')).cloned().collect();
        out = PathBuf::from(pypath::pjoin(&wd, &pypath::name(&pypath::pathlib_str(&member))));
        if !folder.is_empty() {
            // One-folder build: the .exe and everything under _internal,
            // kept together - the .exe alone cannot start.
            for n in folder.iter().chain(std::iter::once(&member)) {
                // Member names come out of a downloaded archive, so they are
                // somebody else's strings: a `../` in one writes outside the
                // temporary folder, before the build checks below (#79).
                let dest = match dlss5_net::net::inside(&wd, &n[base.len()..], false) {
                    Ok(d) => d,
                    Err(e) if e.cls == "OutsideError" => {
                        return Err(update_error(format!(
                            "The release archive contains a path that writes outside the update folder - refusing it. ({})",
                            e.msg
                        )))
                    }
                    Err(e) => return Err(e),
                };
                if let Some(parent) = dest.parent() {
                    dlss5_core::py::fs::mkdirs(&parent.to_string_lossy())?;
                }
                write_member(&mut arc, n, &dest)?;
            }
        } else {
            write_member(&mut arc, &member, &out)?;
        }
    } else if truthy(&exe_url) {
        let got = net.download(&url_str(&exe_url), &format!("update-{tag}.exe"), progress, true, 4)?;
        out = workdir.join(py::name(&got));
        let data = fs::read(&got).map_err(|e| PyErr::io(&e, Some(&got)))?;
        py::os::write_bytes(&out, &data).map_err(|e| PyErr::io(&e, Some(&out)))?;
    } else {
        return Err(update_error("The release has no downloadable build."));
    }

    // A one-folder build keeps its bulk in _internal; the exe alone is the
    // bootloader plus the app, a couple of MB. Judge the whole download.
    let mut got = fs::metadata(&out).map_err(|e| PyErr::io(&e, Some(&out)))?.len();
    let int = PathBuf::from(pypath::parent(&pypath::pathlib_str(&s(&out)))).join(INTERNAL);
    if int.is_dir() {
        got += tree_size(&int);
    }
    if got < MIN_BYTES {
        return Err(update_error(format!("The downloaded build is only {got} bytes - refusing to install it.")));
    }
    if !is_win64_pe(&out) {
        return Err(update_error(
            "The downloaded file is not a 64-bit Windows executable - refusing to install it.",
        ));
    }
    // The release workflow publishes SHA256SUMS.txt next to the build. When
    // it is there, the executable must match it: a swapped or corrupted
    // download is refused rather than started. When it is missing (an older
    // release, or a hand-made one) the shape checks above still apply.
    if truthy(&sums_url) {
        let sums = match net.fetch_text(&url_str(&sums_url)) {
            Ok(b) => py::text::decode_replace(&b),
            Err(e) => {
                return Err(update_error(format!(
                    "Could not read SHA256SUMS.txt for the release ({}) - refusing to install an unverified build.",
                    e.msg
                ))
                .from(e))
            }
        };
        let found = if rust { expected_hash_exact(&sums, build) } else { expected_hash(&sums, build) };
        let Some(want) = found else {
            return Err(update_error(format!(
                "SHA256SUMS.txt does not list {build} - refusing to install an unverified build."
            )));
        };
        let have = dlss5_net::net::sha256(&out)?;
        if have != want {
            let cut = |x: &str| x.chars().take(12).collect::<String>();
            return Err(update_error(format!(
                "The downloaded build does not match the hash GitHub published ({}... vs {}...) - refusing to install it.",
                cut(&have),
                cut(&want)
            )));
        }
    }
    Ok(out)
}

// ---------------------------------------------------------------- the swap

/// Where the swap keeps the previous build: the .exe and, for a one-folder
/// build, its _internal folder.
pub fn old_build(current: &str) -> PyResult<(String, String)> {
    Ok((pypath::with_suffix(current, ".old.exe")?, pypath::pjoin(&pypath::parent(&pypath::pathlib_str(current)), &format!("{INTERNAL}.old"))))
}

/// The batch file that replaces `current` with `new_exe` once we exit.
///
/// ping is the portable way to wait a moment in a .bat; the loop retries
/// while the old process still holds the file handle. When the new build
/// brings an _internal folder, the folder is swapped the same way - the old
/// one kept as _internal.old beside the .old.exe, so the pair can be put
/// back by hand.
pub fn swap_script(current: &str, new_exe: &str) -> PyResult<String> {
    let current = pypath::pathlib_str(current);
    let new_exe = pypath::pathlib_str(new_exe);
    let (old, old_int) = old_build(&current)?;
    let new_parent = pypath::parent(&pypath::pathlib_str(&new_exe));
    let new_int = pypath::pjoin(&new_parent, INTERNAL);
    let cur_int = pypath::pjoin(&pypath::parent(&pypath::pathlib_str(&current)), INTERNAL);
    let mut lines: Vec<String> = vec![
        "@echo off".into(),
        // the script is UTF-8 and cmd reads it in the OEM code page: a path
        // with a non-ASCII letter never matched ("Yeni klasor", 2.1.1 -> 3.0.0)
        "chcp 65001 >nul".into(),
        "setlocal".into(),
        format!("set \"TARGET={current}\""),
        format!("set \"SOURCE={new_exe}\""),
        format!("set \"BACKUP={old}\""),
        "for /L %%i in (1,1,30) do (".into(),
        "  ping -n 2 127.0.0.1 >nul".into(),
        "  if exist \"%BACKUP%\" del /q \"%BACKUP%\" >nul 2>&1".into(),
        "  move /y \"%TARGET%\" \"%BACKUP%\" >nul 2>&1 && goto swap".into(),
        ")".into(),
        "echo Could not replace the executable; it is still running.".into(),
        "pause".into(),
        "exit /b 1".into(),
        ":swap".into(),
    ];
    if py::os::is_dir(Path::new(&new_int)) {
        // The download is staged under %TEMP%, which may be another drive
        // than the install: cmd's `move` cannot move a directory across
        // drives (and reports success anyway), so the folder is copied with
        // xcopy and the copy is checked before anything is committed. The
        // exe is copied too, for the same reason; the old pair stays as
        // .old.exe + _internal.old until settle() removes it.
        lines.extend([
            format!("if exist \"{old_int}\" rmdir /s /q \"{old_int}\" >nul 2>&1"),
            format!("if exist \"{cur_int}\" move /y \"{cur_int}\" \"{old_int}\" >nul 2>&1"),
            format!("xcopy \"{new_int}\" \"{cur_int}\\\" /E /I /Q /Y /H >nul 2>&1"),
            "if errorlevel 1 goto rollback".into(),
            format!("if not exist \"{cur_int}\\*\" goto rollback"),
            "copy /y \"%SOURCE%\" \"%TARGET%\" >nul 2>&1".into(),
            "if errorlevel 1 goto rollback".into(),
            format!("rmdir /s /q \"{new_int}\" >nul 2>&1"),
            "del /q \"%SOURCE%\" >nul 2>&1".into(),
            "goto done".into(),
            ":rollback".into(),
            format!("if exist \"{cur_int}\" rmdir /s /q \"{cur_int}\" >nul 2>&1"),
            format!("if exist \"{old_int}\" move /y \"{old_int}\" \"{cur_int}\" >nul 2>&1"),
            "if exist \"%TARGET%\" del /q \"%TARGET%\" >nul 2>&1".into(),
            "move /y \"%BACKUP%\" \"%TARGET%\" >nul 2>&1".into(),
            "echo The update could not be applied; the previous build was restored.".into(),
            ":done".into(),
        ]);
    } else {
        lines.extend([
            "copy /y \"%SOURCE%\" \"%TARGET%\" >nul 2>&1".into(),
            "if not exist \"%TARGET%\" move /y \"%BACKUP%\" \"%TARGET%\" >nul 2>&1".into(),
            "del /q \"%SOURCE%\" >nul 2>&1".into(),
        ]);
    }
    if pypath::name(&pypath::pathlib_str(&new_parent)).starts_with(PREFIX) {
        // Our own staging folder, now empty: rmdir without /s removes
        // nothing else, so a folder that still holds anything stays.
        lines.push(format!("rmdir \"{new_parent}\" >nul 2>&1"));
    }
    lines.extend([
        // The new build must start as a fresh top-level process, not as a
        // child of the onefile bootloader we were: without this its own
        // bootloader sees our _PYI_* variables and dies with "failed to
        // obtain executable path for parent process" (#136).
        "set \"PYINSTALLER_RESET_ENVIRONMENT=1\"".into(),
        "start \"\" \"%TARGET%\"".into(),
        "del /q \"%~f0\" >nul 2>&1".into(),
    ]);
    Ok(lines.join("\r\n") + "\r\n")
}

/// Our environment minus PyInstaller's onefile bookkeeping.
///
/// The onefile bootloader passes _PYI_* variables to the Python process it
/// unpacks. Inherited by the swap script and then by the new exe, they made
/// the new bootloader believe it was our child, and it quit with "Security
/// validation failure: failed to obtain executable path for parent process"
/// - every self-update relaunch died (#136). PYINSTALLER_RESET_ENVIRONMENT
///   is PyInstaller's own switch for "start as a new top-level instance".
///
/// A Rust build has no bootloader and sets no _PYI_*; they are still
/// dropped, since a copy started by the Python build inherits them.
pub fn clean_env() -> Vec<(String, String)> {
    let mut env: Vec<(String, String)> = subprocess::environ().into_iter().filter(|(k, _)| !k.to_uppercase().starts_with("_PYI_")).collect();
    match env.iter_mut().find(|(k, _)| k == "PYINSTALLER_RESET_ENVIRONMENT") {
        Some(slot) => slot.1 = "1".into(),
        None => env.push(("PYINSTALLER_RESET_ENVIRONMENT".into(), "1".into())),
    }
    env
}

/// Remove the previous build once this one has proved it starts (#450).
///
/// The first time a version gets here it only records that it did; the
/// next start of the same version removes the .old.exe and _internal.old
/// the swap left. A new build that dies before its window appears never
/// records itself, so the old one stays until one does.
pub fn settle(version: &str) -> PyResult<Vec<String>> {
    let Some(current) = running_exe() else { return Ok(Vec::new()) };
    let current = pypath::pathlib_str(&s(&current));
    let version = if version.is_empty() { dlss5_update::VERSION } else { version };
    let pe = |c: &'static str| PyErr::new(c, "");
    let have = dlss5_prefs::get(SETTLED, J::Null).map_err(pe)?;
    if !dlss5_core::py::json::py_eq(&have, &J::s(version)) {
        dlss5_prefs::set_(SETTLED, J::s(version)).map_err(pe)?;
        return Ok(Vec::new());
    }
    let mut removed = Vec::new();
    let (old, old_int) = old_build(&current)?;
    let oldp = Path::new(&old);
    if py::os::is_file(oldp) && !pypath::path_eq(&old, &current) && pyfs::unlink_io(oldp).is_ok() {
        removed.push(old.clone());
    }
    // Only once the .exe is gone: an old build somebody went back to and is
    // running right now needs its folder.
    let oi = Path::new(&old_int);
    if py::os::is_dir(oi) && fs::metadata(oldp).is_err() && pyfs::rmtree(oi, false).is_ok() {
        removed.push(old_int);
    }
    Ok(removed)
}

/// apply_and_restart's first way: rename, copy, start. None = not possible
/// here (running from source, a folder build, a rename Windows refused);
/// Some(Err) = the new build could not be put in or started, the old one
/// is back under its own name.
fn swap_in_place(new_exe: &str) -> Option<PyResult<()>> {
    let current = running_exe()?;
    let new = PathBuf::from(pypath::pathlib_str(new_exe));
    if !new.is_file() || new.parent().map(|p| p.join(INTERNAL).is_dir()).unwrap_or(false) {
        return None;
    }
    let cur_s = current.to_string_lossy().to_string();
    let old = PathBuf::from(old_build(&cur_s).ok()?.0);
    let _ = fs::remove_file(&old);
    if fs::rename(&current, &old).is_err() {
        return None;
    }
    if let Err(e) = fs::copy(&new, &current) {
        let _ = fs::remove_file(&current);
        let _ = fs::rename(&old, &current);
        return Some(Err(PyErr::io(&e, Some(&current))));
    }
    let mut cmd = std::process::Command::new(&current);
    cmd.env_clear().envs(clean_env()).env("DLSS5_WAIT_PID", std::process::id().to_string());
    if let Some(dir) = current.parent() {
        cmd.current_dir(dir);
    }
    cmd.stdin(std::process::Stdio::null()).stdout(std::process::Stdio::null()).stderr(std::process::Stdio::null());
    if let Err(e) = cmd.spawn() {
        let _ = fs::remove_file(&current);
        let _ = fs::rename(&old, &current);
        return Some(Err(PyErr::io(&e, Some(&current))));
    }
    let _ = fs::remove_file(&new);
    std::process::exit(0);
}

/// What apply_and_restart hands to CreateProcess.
#[derive(Debug, Clone)]
pub struct Restart {
    pub bat: PathBuf,
    pub args: Vec<String>,
    pub creationflags: u32,
    pub cwd: String,
    pub env: Vec<(String, String)>,
}

pub const DETACHED_PROCESS: u32 = 0x0000_0008;
pub const CREATE_NO_WINDOW: u32 = 0x0800_0000;

/// The checks and the batch file of apply_and_restart, without starting it.
pub fn prepare_restart(new_exe: &str) -> PyResult<Restart> {
    let Some(current) = running_exe() else {
        return Err(update_error("Running from source, not a built executable - nothing to replace."));
    };
    if !py::os::is_file(Path::new(&pypath::pathlib_str(new_exe))) {
        // Staged more than a day ago and cleared since by another copy of
        // the tool (prune_old_staging): say so, rather than restart into the
        // old build without a word.
        return Err(update_error("The downloaded update is no longer there - press update again to fetch it."));
    }
    let tmp = tempfile::gettempdir();
    let bat = PathBuf::from(pypath::pjoin(&tmp, "dlss5-autopilot-update.bat"));
    // FIXED (selfupdate-bat): core/'s write_text turned the script's own
    // "\r\n" into "\r\r\n" (cmd copes); every line ends in one "\r\n".
    let text = swap_script(&s(&current), new_exe)?;
    let text = text.replace("\r\n", "\n").replace('\n', "\r\n");
    py::os::write_bytes(&bat, text.as_bytes()).map_err(|e| PyErr::io(&e, Some(&bat)))?;
    Ok(Restart {
        args: vec!["cmd".into(), "/c".into(), s(&bat)],
        bat,
        // CREATE_NO_WINDOW alone: next to DETACHED_PROCESS Windows ignores it
        // and every ping in the wait loop opened a window (2.1.1 -> 3.0.0)
        creationflags: CREATE_NO_WINDOW,
        cwd: pypath::pathlib_str(&tmp),
        env: clean_env(),
    })
}

/// Hand the swap to a helper batch file and quit so it can run.
pub fn apply_and_restart(new_exe: &str) -> PyResult<()> {
    // The swap in this process, no script and no window: Windows lets a
    // running .exe be renamed (not deleted), so the old build moves aside
    // to .old.exe, the new one is copied in, started, and this one exits.
    // The new build waits for this process to end (DLSS5_WAIT_PID) before
    // its one-window check. Any failure puts the old name back and falls
    // through to the hidden batch file below.
    if let Some(done) = swap_in_place(new_exe) {
        return done;
    }
    let r = prepare_restart(new_exe)?;
    let mut cmd = std::process::Command::new(&r.args[0]);
    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt;
        cmd.creation_flags(r.creationflags);
        cmd.raw_arg(subprocess::list2cmdline(&r.args[1..]));
    }
    cmd.current_dir(&r.cwd).env_clear().envs(r.env.iter().map(|(k, v)| (k, v)));
    cmd.stdin(std::process::Stdio::null()).stdout(std::process::Stdio::null()).stderr(std::process::Stdio::null());
    cmd.spawn().map_err(|e| PyErr::io(&e, None))?;
    std::process::exit(0);
}
