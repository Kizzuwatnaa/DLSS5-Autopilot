//! core/amdnr.py's I/O half: the package unpacked, the models read out of
//! nvngx_dlssnr.dll and checked, the made networks, the file list, and
//! prepare(), which does all of it before the first write into the game.

use std::collections::BTreeMap;
use std::path::{Path, PathBuf};

use dlss5_core::py::err::{PyErr, PyResult};
use dlss5_core::py::fs as pyfs;
use dlss5_core::py::zip::ZipFile;
use dlss5_net::net as dnet;
use dlss5_net::Net;
use serde_json::Value;

use super::*;

/// What install() copies: amdnr.prepare()'s dict.
#[derive(Debug, Clone, Default)]
pub struct Ready {
    pub tag: String,
    pub sub: String,
    pub pkg: PathBuf,
    pub ini: String,
    pub opti_ini: String,
    pub model: String,
    pub networks: Vec<String>,
    pub notes: Vec<String>,
    pub files: Vec<(PathBuf, String)>,
}

fn s(p: &Path) -> String {
    p.to_string_lossy().into_owned()
}

fn is_file(p: &Path) -> bool {
    p.is_file()
}

fn ioerr(e: std::io::Error, p: &Path) -> PyErr {
    PyErr::io(&e, Some(p))
}

/// Path(name).stem
fn stem(name: &str) -> String {
    let base = name.rsplit(['/', '\\']).next().unwrap_or(name);
    match base.rfind('.') {
        Some(i) if i > 0 => base[..i].to_string(),
        _ => base.to_string(),
    }
}

pub fn package_dir(net: &Net, zip_name: &str) -> PyResult<PathBuf> {
    Ok(net.cache_dir()?.join(DIR).join(stem(zip_name)))
}

pub fn models_dir(net: &Net) -> PyResult<PathBuf> {
    Ok(net.cache_dir()?.join(DIR).join("models"))
}

/// read_text(encoding="utf-8-sig"): the BOM dropped, newlines universal.
fn read_text(p: &Path) -> PyResult<String> {
    let b = std::fs::read(p).map_err(|e| ioerr(e, p))?;
    let b = b.strip_prefix(b"\xef\xbb\xbf".as_slice()).unwrap_or(&b);
    let t = String::from_utf8(b.to_vec()).map_err(|e| {
        PyErr::new("UnicodeDecodeError", format!("'utf-8' codec can't decode bytes: {e}"))
    })?;
    Ok(t.replace("\r\n", "\n").replace('\r', "\n"))
}

/// The member's path under `dest`, or None when it would leave it
/// (Path.resolve() and "base not in out.parents").
fn inside(dest: &Path, name: &str) -> Option<PathBuf> {
    let mut parts: Vec<&str> = vec![];
    for part in name.split('/') {
        if part.contains(':') {
            return None; // a drive: Path joins it as a new root
        }
        match part {
            "" | "." => {}
            ".." => {
                parts.pop()?;
            }
            p => parts.push(p),
        }
    }
    if parts.is_empty() || name.starts_with('/') {
        return None;
    }
    let mut out = dest.to_path_buf();
    for p in parts {
        out.push(p);
    }
    Some(out)
}

/// The package's used parts unpacked into `dest`, once per zip; the zip
/// checked against the digest GitHub lists for it first.
pub fn unpack(zpath: &Path, dest: &Path, sha: &str) -> PyResult<PathBuf> {
    let done = dest.join(".complete");
    if is_file(&done) {
        return Ok(dest.to_path_buf());
    }
    if !sha.is_empty() && dnet::sha256(zpath)?.to_lowercase() != sha.to_lowercase() {
        let _ = std::fs::remove_file(zpath);
        let name = zpath.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default();
        return Err(PyErr::new(
            "RuntimeError",
            format!("{name} does not match the SHA-256 its release lists - the download is damaged. Install again."),
        ));
    }
    if dest.exists() {
        pyfs::rmtree(dest, true)?;
    }
    std::fs::create_dir_all(dest).map_err(|e| ioerr(e, dest))?;
    let mut zf = ZipFile::open(zpath)?;
    for raw in zf.namelist() {
        let name = raw.replace('\\', "/");
        if name.ends_with('/') || !UNPACK.iter().any(|u| name.starts_with(u)) {
            continue;
        }
        let Some(out) = inside(dest, &name) else { continue };
        if let Some(parent) = out.parent() {
            std::fs::create_dir_all(parent).map_err(|e| ioerr(e, parent))?;
        }
        let data = zf.read(&raw)?;
        std::fs::write(&out, data).map_err(|e| ioerr(e, &out))?;
    }
    std::fs::write(&done, if sha.is_empty() { "unchecked" } else { sha }).map_err(|e| ioerr(e, &done))?;
    Ok(dest.to_path_buf())
}

fn sha_of(p: &Path) -> PyResult<String> {
    if is_file(p) { Ok(dnet::sha256(p)?.to_lowercase()) } else { Ok(String::new()) }
}

/// The hash a package .sha256 file names (its first word), or "".
fn pinned(p: &Path) -> PyResult<String> {
    let t = match std::fs::read(p) {
        Ok(_) => read_text(p)?,
        Err(_) => return Ok(String::new()),
    };
    let word = t.split_whitespace().next().unwrap_or("").to_lowercase();
    let ok = word.len() == 64 && word.bytes().all(|c| c.is_ascii_digit() || (b'a'..=b'f').contains(&c));
    Ok(if ok { word } else { String::new() })
}

/// The extracted models kept from an earlier install, checked.
pub fn cached_models(net: &Net) -> PyResult<BTreeMap<String, PathBuf>> {
    let mut out = BTreeMap::new();
    for (name, sha) in MODEL_SHA {
        let p = models_dir(net)?.join(name);
        if sha_of(&p)? == sha {
            out.insert(name.to_string(), p);
        }
    }
    Ok(out)
}

/// One of the package's tools, with a time limit; its output to the log.
fn run_tool(args: &[String], log: &mut dyn FnMut(&str)) -> PyResult<i64> {
    let name = Path::new(&args[0]).file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default();
    let opts = dlss5_child::Opts { creationflags: 0x0800_0000, ..Default::default() };
    let r = match dlss5_child::run(args, &opts, None, true, Some(TOOL_SECONDS as f64), false) {
        Ok(r) => r,
        Err(e) if e.isa("TimeoutExpired") => {
            log(&format!("      {name} did not finish in {TOOL_SECONDS} s"));
            return Ok(-1);
        }
        Err(e) if e.isa("OSError") => {
            log(&format!("      {name} could not start ({})", e.msg));
            return Ok(-1);
        }
        Err(e) => return Err(e),
    };
    let mut all = r.stdout.unwrap_or_default();
    all.push(b'\n');
    all.extend(r.stderr.unwrap_or_default());
    let lines = bytes_splitlines(&all);
    let start = lines.len().saturating_sub(6);
    for raw in &lines[start..] {
        let line = String::from_utf8_lossy(raw);
        let line = line.trim();
        if !line.is_empty() {
            log(&format!("      {line}"));
        }
    }
    Ok(r.returncode)
}

/// bytes.splitlines(): \n, \r and \r\n.
fn bytes_splitlines(b: &[u8]) -> Vec<Vec<u8>> {
    let mut out = vec![];
    let mut cur = vec![];
    let mut i = 0;
    while i < b.len() {
        match b[i] {
            b'\n' => out.push(std::mem::take(&mut cur)),
            b'\r' => {
                out.push(std::mem::take(&mut cur));
                if b.get(i + 1) == Some(&b'\n') {
                    i += 1;
                }
            }
            c => cur.push(c),
        }
        i += 1;
    }
    if !cur.is_empty() {
        out.push(cur);
    }
    out
}

/// CC_SILVER_AARDWOLD.bin (and from 310.9.16 CC_SMALL_FP8.bin) read out of
/// `dll` by the package's extractor, checked, kept in the cache.
pub fn extract_models(net: &Net, pkg: &Path, dll: &Path, log: &mut dyn FnMut(&str)) -> PyResult<BTreeMap<String, PathBuf>> {
    let have = cached_models(net)?;
    if have.contains_key("CC_SMALL_FP8.bin") && have.contains_key("CC_SILVER_AARDWOLD.bin") {
        log("      the models extracted earlier are used (SHA-256 checked)");
        return Ok(have);
    }
    let md = models_dir(net)?;
    let out = md.join("new");
    pyfs::rmtree(&out, true)?;
    std::fs::create_dir_all(&out).map_err(|e| ioerr(e, &out))?;
    let tool = s(&pkg.join(EXTRACTOR.replace('/', "\\")));
    let rc = run_tool(&[tool, s(dll), s(&out)], log)?;
    let mut got = BTreeMap::new();
    for (name, sha) in MODEL_SHA {
        let p = out.join(name);
        if !is_file(&p) {
            continue;
        }
        if sha_of(&p)? != sha {
            pyfs::rmtree(&out, true)?;
            return Err(PyErr::new(
                "RuntimeError",
                format!(
                    "The model DLSSNR-AMD read out of nvngx_dlssnr.dll ({name}) has the wrong SHA-256 - that DLL is \
not 310.9.16-nvidia or 310.8.0. Nothing was installed."
                ),
            ));
        }
        let keep = md.join(name);
        std::fs::rename(&p, &keep).map_err(|e| ioerr(e, &p))?;
        got.insert(name.to_string(), keep);
    }
    pyfs::rmtree(&out, true)?;
    if !got.contains_key("CC_SILVER_AARDWOLD.bin") {
        return Err(PyErr::new(
            "RuntimeError",
            format!(
                "DLSSNR-AMD could not read the model out of nvngx_dlssnr.dll (exit code {rc}): it takes 310.9.16-nvidia or \
310.8.0 only. Nothing was installed."
            ),
        ));
    }
    let mut all = have;
    all.extend(got);
    Ok(all)
}

/// The _OPTIMIZED networks and their int4 layers, made once per package
/// from the extracted models; (files by name, notes on what was left out).
pub fn made_models(
    pkg: &Path,
    models: &BTreeMap<String, PathBuf>,
    log: &mut dyn FnMut(&str),
) -> PyResult<(BTreeMap<String, PathBuf>, Vec<String>)> {
    let work = pkg.join("_made");
    if !work.is_dir() {
        std::fs::create_dir(&work).map_err(|e| ioerr(e, &work))?;
    }
    let mut made = BTreeMap::new();
    let mut notes = vec![];
    for (net_name, base_name) in [(SMALL_OPT, SMALL), (SILVER_OPT, SILVER)] {
        let dfile = pkg.join(net_name).join(format!("{net_name}.delta"));
        let want = pinned(&pkg.join(net_name).join(format!("{net_name}.bin.sha256")))?;
        let out = work.join(format!("{net_name}.bin"));
        let base_key = format!("{base_name}.bin");
        if !is_file(&dfile) || want.is_empty() || !models.contains_key(&base_key) {
            continue;
        }
        if sha_of(&out)? != want {
            let made_bytes = std::fs::read(&models[&base_key])
                .map_err(|e| ioerr(e, &models[&base_key]))
                .and_then(|b| std::fs::read(&dfile).map_err(|e| ioerr(e, &dfile)).map(|d| (b, d)))
                .and_then(|(b, d)| delta(&b, &d));
            match made_bytes {
                Ok(bytes) => std::fs::write(&out, bytes).map_err(|e| ioerr(e, &out))?,
                Err(e) if e.isa("OSError") || e.isa("ValueError") => log(&format!("      {net_name}: {}", e.msg)),
                Err(e) => return Err(e),
            }
            if sha_of(&out)? != want {
                let _ = std::fs::remove_file(&out);
                notes.push(format!(
                    "{net_name} could not be made from this package; it is greyed out in game, the other networks run."
                ));
                continue;
            }
        }
        made.insert(format!("{net_name}.bin"), out);
    }
    let tool = pkg.join(INT4_TOOL.replace('/', "\\"));
    let small_int4 = format!("{SMALL_OPT}_INT4.bin");
    let small_sink = format!("{SMALL_OPT}_INT4_SINK.bin");
    let silver_int4 = format!("{SILVER_OPT}_INT4.bin");
    let plan: [(&str, String, Vec<(String, bool)>); 2] = [
        (SILVER_OPT, format!("{SILVER_OPT}-ultra"), vec![(silver_int4, false)]),
        (SMALL_OPT, format!("{SMALL_OPT}-ultra"), vec![(small_int4, false), (small_sink, true)]),
    ];
    for (net_name, tables, outs) in plan {
        let Some(src) = made.get(&format!("{net_name}.bin")).cloned() else { continue };
        let data = pkg.join(DIR).join(&tables);
        if !data.is_dir() || !is_file(&tool) {
            continue;
        }
        for (fname, sink) in outs {
            let want = pinned(&pkg.join("model-tools").join(format!("{fname}.sha256")))?;
            let out = work.join(&fname);
            if want.is_empty() {
                continue;
            }
            if sha_of(&out)? != want {
                let mut args = vec![s(&tool), "--network".to_string(), net_name.to_string()];
                if sink {
                    args.push("--sink".into());
                }
                args.extend([s(&src), s(&data), s(&out)]);
                run_tool(&args, log)?;
                if sha_of(&out)? != want {
                    let _ = std::fs::remove_file(&out);
                    notes.push(format!(
                        "{net_name}'s int4 layers ({fname}) could not be made; its fastest levels are greyed out in game."
                    ));
                    break;
                }
            }
            made.insert(fname, out);
        }
    }
    Ok((made, notes))
}

/// sorted() of Windows paths: part by part, case folded.
fn sort_paths(v: &mut [PathBuf]) {
    v.sort_by_key(|p| p.components().map(|c| c.as_os_str().to_string_lossy().to_lowercase()).collect::<Vec<_>>());
}

fn walk(dir: &Path, out: &mut Vec<PathBuf>) {
    if let Ok(rd) = std::fs::read_dir(dir) {
        for e in rd.flatten() {
            let p = e.path();
            out.push(p.clone());
            if p.is_dir() {
                walk(&p, out);
            }
        }
    }
}

fn tree(src: &Path, rel: &str) -> Vec<(PathBuf, String)> {
    let mut all = vec![];
    walk(src, &mut all);
    sort_paths(&mut all);
    all.into_iter()
        .filter(|p| p.is_file())
        .map(|p| {
            let r = p.strip_prefix(src).map(|r| r.to_string_lossy().replace('\\', "/")).unwrap_or_default();
            (p, format!("{rel}/{r}"))
        })
        .collect()
}

/// (source, game-relative path) of every file the route copies, in the
/// order install.ps1 places them. The two ini files are written apart.
pub fn files(pkg: &Path, sub: &str, bits: i64, models: &BTreeMap<String, PathBuf>) -> Vec<(PathBuf, String)> {
    let mut out: Vec<(PathBuf, String)> = vec![];
    let skip = format!("{DIR}/{INI}").to_lowercase();
    out.extend(tree(&pkg.join(DIR), DIR).into_iter().filter(|(_, r)| r.to_lowercase() != skip));
    for (name, p) in models {
        out.push((p.clone(), format!("{DIR}/{name}")));
    }
    if sub == SUB_OPTI {
        let rel = pkg.join("optiscaler").join("release");
        out.push((rel.join("OptiScaler.dll"), "dxgi.dll".into()));
        out.extend(tree(&rel.join("OptiScaler"), "OptiScaler"));
        out.extend(tree(&rel.join("Licenses"), "OptiScaler/Licenses"));
        for n in ["OptiScaler_LICENSE.txt", "OptiScaler_SOURCE.txt"] {
            out.push((pkg.join("optiscaler").join(n), format!("OptiScaler/Licenses/{n}")));
        }
        out.push((pkg.join("optiscaler").join("asi").join(ASI), OPTI_PLUGIN.into()));
        out.push((pkg.join("optiscaler").join("asi").join(PROBE), format!("{DIR}/{PROBE}")));
        return out;
    }
    let addon = if bits == 64 { ADDON64 } else { ADDON32 };
    let rs = pkg.join("reshade");
    let mut kids = vec![];
    if rs.is_dir() {
        if let Ok(rd) = std::fs::read_dir(&rs) {
            kids = rd.flatten().map(|e| e.path()).collect();
        }
        sort_paths(&mut kids);
    }
    for p in kids {
        let n = p.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default();
        if matches!(n.as_str(), "ReShadePreset-d3d9.ini" | "vk-override" | "ReShade32.dll" | "ReShade64.dll") {
            continue;
        }
        let nl = n.to_lowercase();
        if (nl.ends_with(".addon32") || nl.ends_with(".addon64")) && n != addon {
            continue;
        }
        if p.is_dir() {
            out.extend(tree(&p, &n));
        } else {
            out.push((p, n));
        }
    }
    out.push((rs.join(format!("ReShade{bits}.dll")), "dxgi.dll".into()));
    out
}

/// Package parts this route needs that the unpacked package lacks.
pub fn missing(pkg: &Path, sub: &str, bits: i64) -> Vec<String> {
    let mut need = vec![format!("ini/{}", ini_source(sub)), EXTRACTOR.to_string(), DIR.to_string()];
    if sub == SUB_OPTI {
        need.extend(
            [
                "optiscaler/release/OptiScaler.dll".to_string(),
                "optiscaler/release/OptiScaler.ini".into(),
                "optiscaler/release/OptiScaler".into(),
                format!("optiscaler/asi/{ASI}"),
                format!("optiscaler/asi/{PROBE}"),
            ],
        );
    } else {
        let addon = if bits == 64 { ADDON64 } else { ADDON32 };
        need.extend([format!("reshade/ReShade{bits}.dll"), format!("reshade/{addon}"), "reshade/reshade-shaders".into()]);
    }
    need.into_iter().filter(|n| !pkg.join(n.replace('/', "\\")).exists()).collect()
}

pub fn ini_text(pkg: &Path, sub: &str, model: &str) -> PyResult<String> {
    ini_edit(&read_text(&pkg.join("ini").join(ini_source(sub)))?, sub, model)
}

/// Everything the install needs, fetched, made and checked before the first
/// byte goes into the game folder. Err: a sentence for the person.
#[allow(clippy::too_many_arguments)]
pub fn prepare(
    net: &Net,
    api: Option<&str>,
    bits: i64,
    native_dlss: bool,
    upscaler: &str,
    want_dlssnr: &str,
    dl: &mut dyn FnMut(&str, &str) -> PyResult<String>,
    log: &mut dyn FnMut(&str),
) -> PyResult<Ready> {
    let Some(sub) = sub_route(api, Some(bits), native_dlss, upscaler) else {
        return Err(PyErr::new("RuntimeError", why_not(api, Some(bits))));
    };
    let (tag, name, url, sha) = resolve(net, bits)?;
    log(&format!("      DLSSNR-AMD {tag} ({name})"));
    let z = PathBuf::from(dl(&url, &name)?);
    let pkg = unpack(&z, &package_dir(net, &name)?, &sha)?;
    let lack = missing(&pkg, sub, bits);
    if !lack.is_empty() {
        return Err(PyErr::new(
            "RuntimeError",
            format!("The DLSSNR-AMD {tag} package has no {} - its layout changed. Nothing was installed.", lack.join(", ")),
        ));
    }
    let mut models = cached_models(net)?;
    if !models.contains_key("CC_SMALL_FP8.bin") {
        let cat = net.rhi_catalog(false)?;
        let entries: Value = cat
            .iter()
            .find(|(f, _)| f == "dlssnr")
            .map(|(_, v)| Value::Array(v.iter().map(|e| e.to_json()).collect()))
            .unwrap_or(Value::Array(vec![]));
        match dlssnr_entry(&entries, want_dlssnr) {
            None => {
                if !models.contains_key("CC_SILVER_AARDWOLD.bin") {
                    let what = if want_dlssnr.is_empty() { DLSSNR_PICKS.join(" / ") } else { want_dlssnr.to_string() };
                    return Err(PyErr::new(
                        "RuntimeError",
                        format!(
                            "The build list has no nvngx_dlssnr.dll {what} to read DLSSNR-AMD's model from. Nothing \
was installed."
                        ),
                    ));
                }
            }
            Some(e) => {
                let label = dlss5_core::py::val::str_of(&e["label"]);
                let f = dl(&dlss5_core::py::val::str_of(&e["url"]), &format!("dlssnr-{label}.zip"))?;
                let dll = models_dir(net)?.join("dll").join("nvngx_dlssnr.dll");
                let parent = dll.parent().unwrap().to_path_buf();
                std::fs::create_dir_all(&parent).map_err(|e| ioerr(e, &parent))?;
                let mut zf = ZipFile::open(Path::new(&f))?;
                let inner: Vec<String> = zf
                    .namelist()
                    .into_iter()
                    .filter(|n| {
                        n.replace('\\', "/").rsplit('/').next().unwrap_or("").to_lowercase() == "nvngx_dlssnr.dll"
                    })
                    .collect();
                if inner.len() != 1 {
                    return Err(PyErr::new(
                        "RuntimeError",
                        format!(
                            "The {label} download holds {} nvngx_dlssnr.dll files, not one. Nothing was installed.",
                            inner.len()
                        ),
                    ));
                }
                let data = zf.read(&inner[0])?;
                drop(zf);
                std::fs::write(&dll, data).map_err(|e| ioerr(e, &dll))?;
                log(&format!("      reading the model out of nvngx_dlssnr.dll {label}"));
                let r = extract_models(net, &pkg, &dll, log);
                let _ = std::fs::remove_file(&dll);
                models = r?;
            }
        }
    }
    let (made, notes) = made_models(&pkg, &models, log)?;
    let names: Vec<String> = models.keys().cloned().collect();
    let model = start_model(&names);
    let ini = ini_text(&pkg, sub, model)?;
    let opti = if sub == SUB_OPTI {
        opti_ini(&read_text(&pkg.join("optiscaler").join("release").join("OptiScaler.ini"))?)?
    } else {
        String::new()
    };
    let networks: Vec<String> = [SMALL, SMALL_OPT, SILVER, SILVER_OPT]
        .iter()
        .filter(|n| models.contains_key(&format!("{n}.bin")) || made.contains_key(&format!("{n}.bin")))
        .map(|n| n.to_string())
        .collect();
    let mut both = models.clone();
    both.extend(made);
    let files = files(&pkg, sub, bits, &both);
    Ok(Ready {
        tag,
        sub: sub.to_string(),
        pkg,
        ini,
        opti_ini: opti,
        model: model.to_string(),
        networks,
        notes,
        files,
    })
}
