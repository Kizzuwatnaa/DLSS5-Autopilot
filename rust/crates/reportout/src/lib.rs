//! core/reportout.py: getting a bug report out of the tool without it ever
//! arriving empty.
//!
//! Two of the four reports sent over GitHub's link-length cap arrived
//! holding only the line that asked for a paste (#751 #770). So delivery is
//! not one call that hopes: the whole report is saved to a file first, put
//! on the clipboard (and read back, so "it is on your clipboard" is a fact),
//! the link carries the longest start of it that fits, and the person is
//! told in one plain line which of those happened.
//!
//! Nothing is sent. The browser shows the text and the person submits it.
#![allow(clippy::result_large_err, clippy::type_complexity)]

use std::path::{Path, PathBuf};

use dlss5_core::py::err::{PyErr, PyResult};
use dlss5_core::py::path as pp;
use dlss5_diagnose::{evidence as ev, model, Machine};

/// the end of any one log that goes into the zip
pub const MAX_LOG: u64 = 4 << 20;

#[derive(Clone, Debug, PartialEq)]
pub struct Delivery {
    /// the link carries only the start of the report
    pub cut: bool,
    /// the browser was started
    pub opened: bool,
    /// the whole report is on the clipboard (read back)
    pub clip_ok: bool,
    /// the whole report as a file, or None
    pub saved: Option<PathBuf>,
    /// the one line the person reads
    pub text: String,
}

pub fn reports_dir() -> PathBuf {
    let p = dlss5_core::log::path();
    p.parent().map(|x| x.join("reports")).unwrap_or_else(|| PathBuf::from("reports"))
}

/// re.sub(r"[^A-Za-z0-9]+", "-", name).strip("-")[:40], or "game"
pub fn slug(name: &str) -> String {
    let mut out = String::new();
    let mut run = false;
    for c in name.chars() {
        if c.is_ascii_alphanumeric() {
            out.push(c);
            run = false;
        } else if !run {
            out.push('-');
            run = true;
        }
    }
    let t = out.trim_matches('-');
    let t: String = t.chars().take(40).collect();
    if t.is_empty() {
        "game".into()
    } else {
        t
    }
}

/// time.strftime("%Y%m%d-%H%M%S")
pub fn stamp() -> String {
    match dlss5_core::py::time::fromtimestamp(dlss5_core::py::time::time().floor()) {
        Ok((y, mo, d, h, mi, s, _)) => format!("{y:04}{mo:02}{d:02}-{h:02}{mi:02}{s:02}"),
        Err(_) => "00000000-000000".into(),
    }
}

/// The whole report as a file. None when nothing can be written.
pub fn save_text(body: &str, name: &str) -> PyResult<Option<PathBuf>> {
    let d = reports_dir();
    if let Err(e) = dlss5_core::py::fs::mkdirs(&d.to_string_lossy()) {
        if e.isa("OSError") {
            return Ok(None);
        }
        return Err(e);
    }
    let p = d.join(format!("report-{}-{}.md", slug(name), stamp()));
    match dlss5_core::py::os::write_text_py(&p, body) {
        Ok(()) => Ok(Some(p)),
        Err(e) if e.isa("OSError") => Ok(None),
        Err(e) => Err(e),
    }
}

fn tail_bytes(p: &Path, limit: u64) -> std::io::Result<Vec<u8>> {
    use std::io::{Read, Seek, SeekFrom};
    let mut f = std::fs::File::open(p)?;
    let size = f.seek(SeekFrom::End(0))?;
    f.seek(SeekFrom::Start(size.saturating_sub(limit)))?;
    let mut buf = Vec::new();
    f.read_to_end(&mut buf)?;
    Ok(buf)
}

/// The in-game probe's dlss5-probe.json as the report carries it: its
/// whitelisted fields only (probe::report_lines - no exe path, pid or typed
/// note), one 'key: value' a line. "" when there is no heartbeat.
pub fn probe_excerpt(install_dir: Option<&str>) -> String {
    let Some(dir) = install_dir.filter(|x| !x.is_empty()) else { return String::new() };
    let lines = dlss5_probe::report_lines(dlss5_probe::read(dir, None, None).as_ref());
    if lines.is_empty() {
        return String::new();
    }
    format!(
        "dlss5-probe.json, the in-game probe's last launch (whitelisted fields only)\n{}\n",
        lines.join("\n")
    )
}

/// The report and the logs it was read from, in one zip on this PC. Goes
/// nowhere until the person attaches it. None when it cannot be made.
pub fn save_zip(m: &dyn Machine, body: &str, install_dir: Option<&str>, name: &str) -> PyResult<Option<PathBuf>> {
    let d = reports_dir();
    if let Err(e) = dlss5_core::py::fs::mkdirs(&d.to_string_lossy()) {
        if e.isa("OSError") {
            return Ok(None);
        }
        return Err(e);
    }
    let p = d.join(format!("report-{}-{}.zip", slug(name), stamp()));
    let mut logs: Vec<(String, String)> = Vec::new();
    if let Some(dir) = install_dir.filter(|x| !x.is_empty()) {
        let folder = pp::pathlib_str(dir);
        for n in [model::RESHADE_LOG, model::FEED_LOG, model::BRIDGE_LOG] {
            logs.push((n.to_string(), pp::pjoin(&folder, n)));
        }
        if let Some(opti) = ev::opti_log(&folder) {
            logs.push((pp::name(&opti), opti));
        }
        // the 32-bit helper's log names the fault #917 needed
        logs.push(("dlss5-feed-host.log".into(), pp::pjoin(&folder, model::HOST_LOG)));
        // the amd route's own log, which the report lists and quotes
        logs.push((dlss5_amdnr::LOG.into(), pp::pjoin(&folder, dlss5_amdnr::LOG)));
    }
    // the standalone add-on keeps its log outside the game folder
    if let Ok(sa) = m.standalone_log() {
        logs.push(("standalone-dlssnr.log".into(), sa));
    }
    logs.push(("autopilot.log".into(), dlss5_core::log::path().to_string_lossy().into_owned()));
    let excerpt = probe_excerpt(install_dir);
    let r = (|| -> std::io::Result<()> {
        let mut z = dlss5_core::py::zip::ZipOut::create(&p)?;
        z.writestr("report.md", body.as_bytes())?;
        if !excerpt.is_empty() {
            z.writestr(dlss5_probe::EXCERPT, excerpt.as_bytes())?;
        }
        for (n, src) in &logs {
            if !dlss5_core::py::os::is_file(Path::new(src)) {
                continue;
            }
            let Ok(data) = tail_bytes(Path::new(src), MAX_LOG) else { continue };
            z.writestr(n, &data)?;
        }
        z.close()
    })();
    match r {
        Ok(()) => Ok(Some(p)),
        Err(_) => Ok(None),
    }
}

/// The one line that says what happened. Only what is true: a paste is
/// asked for only when the clipboard really holds the report.
pub fn line_for(cut: bool, opened: bool, clip_ok: bool, _saved: Option<&Path>) -> &'static str {
    if opened && !cut {
        return "the report is open on github with everything in it - read it, then submit";
    }
    if opened && cut {
        if clip_ok {
            return "report open on github with its start - the whole report is on your \
clipboard: click the box, Ctrl+A, Ctrl+V";
        }
        return "github has only the start of the report and the clipboard did not take it - \
use 'save zip' and attach it to the issue";
    }
    if clip_ok {
        return "no browser opened - the report is on your clipboard, paste it into a new issue on github";
    }
    "no browser opened and the clipboard did not take it - use 'save zip' \
and attach it to a new issue on github"
}

/// Save, copy, open - in that order - and say which of them worked.
/// `clip(text)` puts the text on the clipboard and reports whether it reads
/// back identical (Err: it raised); `opener(url)` starts the browser;
/// `link(clip_ok)`, when given, builds the link once the clipboard is known.
pub fn deliver(
    body: &str,
    url: &str,
    cut: bool,
    clip: &dyn Fn(&str) -> Result<bool, PyErr>,
    opener: &dyn Fn(&str) -> Result<bool, PyErr>,
    name: &str,
    link: Option<&dyn Fn(bool) -> Result<(String, bool), PyErr>>,
) -> PyResult<Delivery> {
    let saved = save_text(body, name)?;
    let clip_ok = clip(body).unwrap_or(false);
    let (mut url, mut cut) = (url.to_string(), cut);
    if let Some(l) = link {
        if let Ok((u, c)) = l(clip_ok) {
            url = u;
            cut = c;
        }
    }
    let opened = opener(&url).unwrap_or(false);
    let text = line_for(cut, opened, clip_ok, saved.as_deref()).to_string();
    Ok(Delivery { cut, opened, clip_ok, saved, text })
}
