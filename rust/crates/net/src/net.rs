//! Downloading, caching and zip extraction - the port of core/net.py.
//!
//! nvngx_dlssnr.dll alone is 165 MB. Without a cache every game would pull
//! ~150 MB again, so downloads are kept under
//! %LOCALAPPDATA%\dlss5-autopilot\cache and later installs finish instantly.

use std::fs;
use std::io::{Read, Write};
use std::path::{Path, PathBuf};
use std::sync::Mutex;

use serde_json::Value;

pub use dlss5_core::py::path::suffix;

use crate::fetch::{Fetcher, Request};
use dlss5_core::py::err::{PyErr, PyResult};
use dlss5_core::py::{fs as pyfs, path as pypath};
use dlss5_core::py::val::{repr_bytes, PyDict};
use dlss5_core::py::zip::ZipFile;
use crate::sources::{self, UA};

/// The module state core/net.py and core/sources.py keep in globals: where
/// the caches live, how requests go out, and what the last fallback said.
pub struct Net {
    pub fetch: Box<dyn Fetcher>,
    /// net.CACHE
    pub cache: PathBuf,
    /// sources._API_CACHE
    pub api_cache: PathBuf,
    pub state: Mutex<State>,
}

#[derive(Default)]
pub struct State {
    /// sources.last_fallback
    pub last_fallback: Option<String>,
    /// sources._CATALOG_CACHE
    pub catalog: Option<sources::Catalog>,
    /// sources._NVIDIA_CACHE
    pub nvidia: Option<sources::Catalog>,
}

fn local_app_data() -> PathBuf {
    match std::env::var_os("LOCALAPPDATA") {
        Some(v) => PathBuf::from(v),
        None => std::env::var_os("USERPROFILE").map(PathBuf::from).unwrap_or_default(),
    }
}

impl Net {
    pub fn new(fetch: Box<dyn Fetcher>, cache: PathBuf, api_cache: PathBuf) -> Net {
        Net { fetch, cache, api_cache, state: Mutex::new(State::default()) }
    }

    /// The real thing: urlopen over rustls, the caches under %LOCALAPPDATA%.
    pub fn system() -> Net {
        let base = local_app_data().join("dlss5-autopilot");
        Net::new(Box::<crate::fetch::Http>::default(), base.join("cache"), base.join("api-cache"))
    }

    pub fn last_fallback(&self) -> Option<String> {
        self.state.lock().unwrap().last_fallback.clone()
    }

    pub fn set_fallback(&self, s: Option<String>) {
        self.state.lock().unwrap().last_fallback = s;
    }

    pub fn cache_dir(&self) -> PyResult<PathBuf> {
        pyfs::mkdirs(&self.cache.to_string_lossy())?;
        Ok(self.cache.clone())
    }

    pub fn cache_size(&self) -> u64 {
        if !self.cache.is_dir() {
            return 0;
        }
        fn walk(d: &Path, n: &mut u64) {
            let Ok(rd) = fs::read_dir(d) else { return };
            for e in rd.flatten() {
                let p = e.path();
                let Ok(ft) = e.file_type() else { continue };
                if p.is_file() {
                    *n += fs::metadata(&p).map(|m| m.len()).unwrap_or(0);
                } else if ft.is_dir() && !ft.is_symlink() {
                    walk(&p, n);
                }
            }
        }
        let mut n = 0;
        walk(&self.cache, &mut n);
        n
    }

    pub fn clear_cache(&self) {
        if self.cache.is_dir() {
            let _ = fs::remove_dir_all(&self.cache);
        }
    }
}

// errno 28 is what Python says; ERROR_DISK_FULL (112) and
// ERROR_HANDLE_DISK_FULL (39) are what Windows says underneath it.
const FULL_ERRNO: i64 = 28;
const FULL_WINERROR: [i64; 2] = [112, 39];
/// The note an install that stopped on a full drive leaves in its record,
/// for the diagnosis to read.
pub const STOP_NOTE: &str = "install stopped: ";
pub const DISK_FULL_NOTE: &str = "install stopped: the drive ran out of space";
/// ...and the note beside it when the files that install wrote were taken
/// back out again (installer._roll_back).
pub const ROLLED_BACK_NOTE: &str = "rolled back: nothing of this install was left in the folder";

/// Did this fail because a drive ran out of space - here or underneath?
/// The OSError is often wrapped, so the chain it was raised from is
/// followed too.
pub fn is_disk_full(e: Option<&PyErr>) -> bool {
    let mut cur = e;
    let mut seen = 0;
    while let Some(x) = cur {
        if seen >= 8 {
            break;
        }
        if x.isa("OSError") && (x.errno == Some(FULL_ERRNO) || x.winerror.map(|w| FULL_WINERROR.contains(&w)).unwrap_or(false)) {
            return true;
        }
        cur = x.cause.as_deref();
        seen += 1;
    }
    false
}

fn drive_of(p: &str) -> String {
    let (d, _, _) = pypath::splitroot(&pypath::pathlib_str(p));
    if !d.is_empty() {
        return d;
    }
    pypath::splitroot(&pypath::abspath(p)).0
}

#[cfg(windows)]
fn free_bytes(root: &str) -> Option<u64> {
    use windows_sys::Win32::Storage::FileSystem::GetDiskFreeSpaceExW;
    let w: Vec<u16> = root.encode_utf16().chain(Some(0)).collect();
    let mut free = 0u64;
    let mut total = 0u64;
    let mut tfree = 0u64;
    let ok = unsafe { GetDiskFreeSpaceExW(w.as_ptr(), &mut free, &mut total, &mut tfree) };
    (ok != 0).then_some(free)
}

#[cfg(not(windows))]
fn free_bytes(_: &str) -> Option<u64> {
    None
}

fn free_on(drive: &str) -> String {
    match free_bytes(&format!("{drive}\\")) {
        Some(n) => format!("{} free", human(n as f64)),
        None => "free space unknown".into(),
    }
}

/// What to tell someone whose drive is full: which drive, how much is free.
///
/// #148's drive was full, and the report carried a Python traceback where
/// "free up space" belonged. The drive named as full is the one the failed
/// write was on; the game's drive and the cache's are listed for what they
/// are, not as full as well.
pub fn disk_full_message(e: &PyErr, game_dir: Option<&str>, cache_dir: Option<&str>) -> String {
    let mut full = String::new();
    let mut cur = Some(e);
    while let Some(x) = cur {
        if !full.is_empty() {
            break;
        }
        if let Some(name) = x.filename.as_deref().filter(|n| !n.is_empty()) {
            full = drive_of(name);
        }
        cur = x.cause.as_deref();
    }
    let head = if !full.is_empty() {
        format!("Out of disk space on {full} ({}).", free_on(&full))
    } else {
        "A drive ran out of space.".to_string()
    };
    let g = game_dir.filter(|s| !s.is_empty()).map(drive_of).unwrap_or_default();
    let c = cache_dir.filter(|s| !s.is_empty()).map(drive_of).unwrap_or_default();
    let mut where_ = Vec::new();
    if !g.is_empty() {
        where_.push(format!("beside the game ({g}, {})", free_on(&g)));
    }
    if !c.is_empty() {
        where_.push(format!(
            "in the tool's download cache (%LOCALAPPDATA%\\dlss5-autopilot, {c}, {})",
            free_on(&c)
        ));
    }
    let need = if where_.is_empty() {
        "beside the game and in the tool's cache".to_string()
    } else {
        where_.join(" and ")
    };
    // wilsjo2's OptiScaler package unpacks to 1.95 GB per game folder and
    // sits in the cache as a 1.13 GB zip plus the same 1.95 GB (v0.10.3.3).
    format!(
        "{head} Most installs need a few hundred MB {need}; wilsjo2's OptiScaler build needs about 2 GB \
beside the game and 3 GB in the cache. Free some up, then install again."
    )
}

/// The host out of a URL, for a message that names what to go and check.
pub fn host(url: &str) -> PyResult<String> {
    if url.contains("//") {
        nth_slash(url, 2)
    } else {
        Ok(url.to_string())
    }
}

/// url.split("/")[n] - FIXED (net-host): the whole URL when it has no
/// such piece. core/ raised IndexError there ("x:y", "x:/y"), out of the
/// very branch that words the network error for the person.
pub fn nth_slash(url: &str, n: usize) -> PyResult<String> {
    Ok(url.split('/').nth(n).map(String::from).unwrap_or_else(|| url.to_string()))
}

/// url.split("/")[2] if "/" in url else url
fn host_slash(url: &str) -> PyResult<String> {
    if url.contains('/') {
        nth_slash(url, 2)
    } else {
        Ok(url.to_string())
    }
}

/// The error to raise when TLS verification failed, else None.
///
/// One OpenSSL error code, four different faults - and the instruction for
/// one is useless for the others. #175 arrived as "Hostname mismatch,
/// certificate is not valid for 'api.github.com'" and was answered with
/// "open github.com in Edge so Windows fetches the missing root", which
/// could not have helped: the chain verified, the name on it did not
/// match. The reason text decides the answer.
pub fn untrusted(name: &str, e: &str) -> Option<PyErr> {
    if !e.contains("CERTIFICATE_VERIFY_FAILED") {
        return None;
    }
    let first = name.split('/').next().unwrap_or("");
    let host = if first.is_empty() { name } else { first };
    let low = e.to_lowercase();
    let msg = if low.contains("hostname mismatch") || low.contains("certificate is not valid for") {
        format!(
            "{host}: something on this network answered for {host} with a \
certificate issued to a different name ({e}). The certificate \
was trusted - it is the name on it that is wrong, so this is \
not a missing Windows root and opening the site in Edge does \
not fix it: the connection did not reach {host} at all. The \
usual causes, in order - a DNS or family-filter service, an \
ISP or router block page, a hotel/campus wifi login page, or a \
VPN. Try a phone hotspot or set this PC's DNS to 1.1.1.1, then \
install again."
        )
    } else if low.contains("certificate has expired") || low.contains("not yet valid") {
        format!(
            "{host}: the certificate is outside its dates as far as this PC \
is concerned ({e}). That is almost always the PC's own clock: \
check the date and time in Windows settings (turn 'Set time \
automatically' on), then install again. A wrong date makes \
every HTTPS site untrusted, not only this one."
        )
    } else if low.contains("self signed") || low.contains("self-signed") {
        format!(
            "{host}: the certificate offered for {host} was signed by \
something on this PC rather than by a public authority ({e}). \
That is an antivirus, a VPN or a company proxy inspecting \
HTTPS, and its root is not one Windows trusts here. Exclude \
this tool from the HTTPS/SSL scanning (or turn it off), then \
install again."
        )
    } else {
        format!(
            "{host}: Windows does not trust the certificate for {host} ({e}). \
Open https://{host} once in Edge (Windows fetches a missing root \
certificate the first time a Microsoft program needs it), then \
try again. An antivirus that inspects HTTPS causes this too - \
exclude this tool or turn that off."
        )
    };
    Some(PyErr::new("RuntimeError", msg))
}

// Connection failures that are not about the certificate, by the reason
// text, not the class: urllib wraps the socket error in a URLError and the
// class name is often gone by the time anybody reads the line, and the
// WinError text is in the PC's own language (#26 German, a Chinese one) -
// so the codes are matched, and the English words only where there is no
// code. One family, several faults: #434's 10013 is Windows refusing the
// socket and installing again gets the same refusal; #438's EOF in the
// handshake is the connection being cut, four attempts in a row.
const NET_KINDS: &[(&str, &[&str])] = &[
    ("blocked", &["winerror 10013", "errno 10013"]),
    (
        "dns",
        &["getaddrinfo", "gaierror", "winerror 11001", "winerror 11004", "errno 11001", "errno 11004", "name or service not known"],
    ),
    ("refused", &["winerror 10061", "connectionrefused", "connection refused"]),
    ("timeout", &["winerror 10060", "timed out", "timeouterror"]),
    (
        "cut",
        &[
            "unexpected_eof", "eof occurred in violation", "winerror 10054", "winerror 10053", "connectionreset",
            "connectionaborted", "remotedisconnected", "remote end closed", "incompleteread", "connection reset",
            "connection aborted",
        ],
    ),
];

/// What net_kind() is asked about: an exception, or its text (a traceback
/// line from a report).
pub enum Failure<'a> {
    Err(&'a PyErr),
    Text(&'a str),
}

/// "blocked" / "dns" / "refused" / "timeout" / "cut", or "".
///
/// A certificate failure is not one of these: untrusted() has its own four
/// answers for it, and an HTTP status is an answer, not a failed connection.
pub fn net_kind(e: Failure) -> &'static str {
    let text = match &e {
        Failure::Err(x) => x.msg.clone(),
        Failure::Text(t) => t.to_string(),
    };
    let low = text.to_lowercase();
    if low.contains("certificate_verify_failed") {
        return "";
    }
    if let Failure::Err(x) = &e {
        if x.isa("HTTPError") {
            return "";
        }
        if x.any_winerror() == Some(10013) {
            return "blocked";
        }
    }
    for (kind, keys) in NET_KINDS {
        if keys.iter().any(|k| low.contains(k)) {
            return kind;
        }
    }
    ""
}

/// (what happened, what to do) for a net_kind(), in words. `host` is the
/// server that was being reached, "" when nobody knows it.
pub fn net_explain(kind: &str, host: &str) -> (String, String) {
    let h = if host.is_empty() { "the download server" } else { host };
    match kind {
        "blocked" => (
            format!(
                "Windows would not let this tool open a connection to {h} \
(WinError 10013) - a firewall or security program is \
blocking dlss5-autopilot.exe"
            ),
            "Installing again gets the same refusal. Allow \
dlss5-autopilot.exe in Windows Firewall, and in the \
antivirus's own firewall if it has one, then install again."
                .into(),
        ),
        "cut" => (
            format!("the connection to {h} was cut off before the download finished"),
            format!(
                "Something between this PC and {h} keeps closing it - a VPN \
or proxy, an antivirus that scans HTTPS, or a network or \
provider that filters the site. Try another network (a \
phone hotspot is the quickest test) or turn the VPN/proxy \
off, then install again; what already downloaded is kept."
            ),
        ),
        "dns" => (
            format!("this PC could not look up {h}"),
            "The internet connection or its DNS is not answering. Check \
that the PC is online, or set its DNS to 1.1.1.1, then \
install again."
                .into(),
        ),
        "refused" => (
            format!("{h} refused the connection"),
            "That is usually a proxy or VPN in the way rather than the \
server. Turn it off or try another network, then install \
again."
                .into(),
        ),
        "timeout" => (
            format!("{h} did not answer in time"),
            "A slow or filtered connection. Try again in a few minutes \
or from another network; what already downloaded is kept."
                .into(),
        ),
        _ => (String::new(), String::new()),
    }
}

/// Unreachable(host, kind, original): a URLError whose text names the host
/// and the fault, so the line at the bottom of a traceback says what
/// happened instead of "[WinError 10013] An attempt was made...".
pub fn make_unreachable(host: &str, kind: &str, original: &PyErr) -> PyErr {
    let (what, todo) = net_explain(kind, host);
    let reason = original.reason.as_deref().cloned().unwrap_or_else(|| original.clone());
    PyErr {
        cls: "Unreachable".into(),
        msg: format!("{host}: {what} ({}). {todo}", original.msg),
        reason: Some(Box::new(reason)),
        ..Default::default()
    }
}

/// The error to raise for a connection net_kind() names, else None.
pub fn unreachable(host: &str, e: &PyErr) -> Option<PyErr> {
    if e.cls == "Unreachable" {
        return Some(e.clone());
    }
    let kind = net_kind(Failure::Err(e));
    if kind.is_empty() {
        None
    } else {
        Some(make_unreachable(host, kind, e))
    }
}

// A server that is overloaded for a second is the commonest failure of
// all, and it used to end the install with a traceback (#103).
pub const RETRY_CODES: [u16; 5] = [500, 502, 503, 504, 408];
pub const RETRIES: u32 = 3;
pub const RETRY_WAIT: f64 = 2.0;

/// What a file saved under these suffixes starts with. Deliberately a small
/// set where the answer is certain: every other suffix passes unchecked.
fn magic(suffix: &str) -> Option<&'static [&'static [u8]]> {
    match suffix {
        ".zip" => Some(&[b"PK\x03\x04", b"PK\x05\x06"]),
        ".7z" => Some(&[b"7z\xbc\xaf\x27\x1c"]),
        ".exe" | ".dll" | ".addon64" | ".addon32" => Some(&[b"MZ"]),
        // FIXED (net-gz): core/ has no entry for .gz, so a cut or HTML
        // dxvk tar.gz was cached and every install died on EOFError
        ".gz" => Some(&[b"\x1f\x8b"]),
        _ => None,
    }
}

/// Does the file start the way a `suffix` file must?
///
/// A captive portal, a DNS filter or an antivirus answers 200 with an HTML
/// page, and a cut connection can leave a zip without its directory. Either
/// one used to be cached and served again on every retry, so the install
/// failed with "File is not a zip file" however often it was run (#140).
pub fn looks_right(path: &Path, suffix: &str) -> PyResult<bool> {
    let low = suffix.to_lowercase();
    let Some(m) = magic(&low) else { return Ok(true) };
    let head = match fs::File::open(path) {
        Ok(mut f) => {
            let mut b = Vec::new();
            if (&mut f).take(8).read_to_end(&mut b).is_err() {
                return Ok(false);
            }
            b
        }
        Err(_) => return Ok(false),
    };
    if !m.iter().any(|x| head.starts_with(x)) {
        return Ok(false);
    }
    if low == ".zip" {
        return dlss5_core::py::zip::is_zipfile(path);
    }
    if low == ".gz" {
        return Ok(gzip_complete(path));
    }
    Ok(true)
}

/// FIXED (net-gz): the whole gzip stream decodes to its end (every member,
/// CRC and length checked). A server that sends no Content-Length and
/// closes early leaves a .gz that starts right and ends nowhere.
fn gzip_complete(path: &Path) -> bool {
    let Ok(f) = fs::File::open(path) else { return false };
    let mut d = flate2::read::MultiGzDecoder::new(std::io::BufReader::new(f));
    std::io::copy(&mut d, &mut std::io::sink()).is_ok()
}

fn head(path: &Path, n: u64) -> Vec<u8> {
    match fs::File::open(path) {
        Ok(f) => {
            let mut b = Vec::new();
            let _ = f.take(n).read_to_end(&mut b);
            b
        }
        Err(_) => Vec::new(),
    }
}


fn file_size(p: &Path) -> PyResult<u64> {
    fs::metadata(p).map(|m| m.len()).map_err(|e| PyErr::io(&e, Some(p)))
}

fn unlink_missing_ok(p: &Path) {
    let _ = pyfs::unlink_missing_ok(p);
}

fn ua() -> Vec<(String, String)> {
    UA.iter().map(|(k, v)| (k.to_string(), v.to_string())).collect()
}

impl Net {
    /// Download to the cache and return the path. progress(done, total).
    ///
    /// Retries on failure and resumes from a partial file with an HTTP Range
    /// request - dropping 150 MB and starting over because a connection
    /// blipped is miserable on a slow line.
    pub fn download(
        &self,
        url: &str,
        name: &str,
        mut progress: Option<&mut dyn FnMut(i64, i64)>,
        force: bool,
        attempts: i64,
    ) -> PyResult<PathBuf> {
        let dest_s = pypath::pjoin_all(&self.cache_dir()?.to_string_lossy(), &[name]);
        let dest = PathBuf::from(&dest_s);
        let dest_name = dlss5_core::py::name(&dest);
        let dsuffix = suffix(&dest_name);
        if dest.is_file() && file_size(&dest)? > 0 && !force {
            if looks_right(&dest, &dsuffix)? {
                if let Some(p) = progress.as_mut() {
                    let n = file_size(&dest)? as i64;
                    p(n, n);
                }
                return Ok(dest);
            }
            // A bad file in the cache is fetched again, not served forever (#140).
            let _ = pyfs::unlink_io(&dest);
        }
        if dest_name.is_empty() {
            return Err(PyErr::new("ValueError", format!("WindowsPath({}) has an empty name", dlss5_core::py::val::repr_str(&dest_s))));
        }
        let tmp = dest.with_file_name(format!("{}{}.part", &dest_name[..dest_name.len() - dsuffix.len()], dsuffix));
        let mut last: Option<PyErr> = None;

        for attempt in 0..attempts.max(0) {
            let mut have = if tmp.is_file() { file_size(&tmp)? } else { 0 };
            let mut headers = ua();
            if have > 0 && attempt > 0 {
                // only resume on a retry
                headers.push(("Range".into(), format!("bytes={have}-")));
            }
            let req = Request::new("GET", url, &headers, 120.0)?;
            let mut once = || -> PyResult<PathBuf> {
                let mut r = self.fetch.urlopen(&req)?;
                let resuming = r.status() == 206;
                if !resuming {
                    have = 0;
                }
                let cl = r.header("Content-Length").unwrap_or_default();
                let total = if cl.is_empty() { 0 } else { dlss5_core::py::val::int_i64(&cl)? } + have as i64;
                let mut done = have as i64;
                {
                    // open(tmp, "ab" if resuming else "wb"): "wb" is refused on
                    // a hidden or system .part, "ab" is not
                    let tmp_s = tmp.to_string_lossy();
                    let opened = if resuming { pyfs::open_ab(&tmp) } else { pyfs::open_wb(&tmp) };
                    let mut f = opened.map_err(|e| pyfs::crt_err(&e, &tmp_s))?;
                    loop {
                        let chunk = r.read(256 * 1024)?;
                        if chunk.is_empty() {
                            break;
                        }
                        f.write_all(&chunk).map_err(|e| PyErr::io(&e, Some(&tmp)))?;
                        done += chunk.len() as i64;
                        if let Some(p) = progress.as_mut() {
                            p(done, total);
                        }
                    }
                }
                // If the server declared a size, catch truncated downloads here.
                let got = file_size(&tmp)?;
                if total != 0 && got as i64 != total {
                    return Err(PyErr::new("RuntimeError", format!("{name}: incomplete download ({got}/{total} bytes).")));
                }
                if !looks_right(&tmp, &dsuffix)? {
                    let h = head(&tmp, 24);
                    unlink_missing_ok(&tmp);
                    let host = host(url)?;
                    return Err(PyErr::new(
                        "WrongContent",
                        format!(
                            "{name}: {host} answered with something that is not a \
{dsuffix} file (it starts with {}). That is \
usually a proxy, DNS filter or antivirus page standing \
in for the download. Nothing was written; try again \
or from another network.",
                            repr_bytes(&h)
                        ),
                    ));
                }
                pyfs::replace(&tmp.to_string_lossy(), &dest.to_string_lossy())?;
                Ok(dest.clone())
            };
            let e = match once() {
                Ok(p) => return Ok(p),
                Err(e) => e,
            };
            if e.isa("WrongContent") {
                return Err(e); // the same page comes back
            }
            if e.isa("HTTPError") {
                unlink_missing_ok(&tmp); // 4xx/5xx: resuming won't help
                // ...but a 5xx is the server having a bad second, not a
                // wrong URL. The big files come through here, and an
                // overloaded host used to end the install with a traceback
                // (#103).
                let code = e.code.unwrap_or(0);
                if RETRY_CODES.contains(&code) && attempt < attempts - 1 {
                    last = Some(e);
                    self.fetch.sleep(RETRY_WAIT * (attempt + 1) as f64);
                    continue;
                }
                if RETRY_CODES.contains(&code) {
                    let host = host_slash(url)?;
                    return Err(PyErr::new(
                        "Unavailable",
                        format!(
                            "{host} is not answering right now (HTTP {code}). \
That is the server this file is published on, not your \
connection and not this tool - it was asked \
{attempts} times. Wait a few minutes and install \
again: anything already downloaded is cached and will \
not be fetched twice."
                        ),
                    )
                    .from(e));
                }
                return Err(e);
            }
            if e.isa("SSLError") {
                // "decryption failed or bad record mac" is not a hiccup: it
                // is almost always an antivirus or a VPN sitting in the
                // middle of the TLS connection. Back off - and if it
                // survives that, say what it means instead of showing a raw
                // ssl.c traceback (issue #7).
                last = Some(e.clone());
                if attempt == attempts - 1 {
                    unlink_missing_ok(&tmp);
                    // The host, not the file name: untrusted() names what to
                    // open in a browser and what answered for it.
                    let h = host(url)?;
                    if let Some(u) = untrusted(&h, &e.msg) {
                        return Err(u.from(e));
                    }
                    // An EOF is the connection being closed on us, not a
                    // scrambled one: its own answer, with the host in it.
                    if let Some(u) = unreachable(&h, &e) {
                        return Err(u.from(e));
                    }
                    return Err(PyErr::new(
                        "RuntimeError",
                        format!(
                            "{name}: the secure connection kept breaking ({}). \
Something is sitting between this PC and {h} - an \
antivirus with HTTPS/SSL scanning, a VPN or a proxy. \
Turn that off (or exclude this tool) and try again; the \
download resumes where it stopped.",
                            e.msg
                        ),
                    )
                    .from(e));
                }
                self.fetch.sleep(1.5 * (attempt + 1) as f64);
                continue;
            }
            // network hiccup - retry
            if is_disk_full(Some(&e)) {
                // Asking again fills the same drive again; the partial file
                // goes, so the space it took comes back (#148).
                unlink_missing_ok(&tmp);
                return Err(e);
            }
            last = Some(e.clone());
            if attempt == attempts - 1 {
                unlink_missing_ok(&tmp);
                let h = host(url)?;
                if let Some(u) = untrusted(&h, &e.msg) {
                    return Err(u.from(e));
                }
                // #434/#438: "[WinError 10013]" and an EOF in the handshake
                // came out as the bare socket error, with no host and no
                // hint that installing again would change nothing.
                if let Some(u) = unreachable(&h, &e) {
                    return Err(u.from(e));
                }
                return Err(e);
            }
            self.fetch.sleep((attempt + 1) as f64);
        }
        Err(last.unwrap_or_else(|| PyErr::new("RuntimeError", format!("{name}: download failed"))))
    }

    pub fn fetch_text(&self, url: &str) -> PyResult<Vec<u8>> {
        self.fetch_text_try(url, 0)
    }

    fn fetch_text_try(&self, url: &str, try_: u32) -> PyResult<Vec<u8>> {
        let req = Request::new("GET", url, &ua(), 60.0)?;
        let e = match self.fetch.urlopen(&req).and_then(|mut r| r.read_all()) {
            Ok(b) => return Ok(b),
            Err(e) => e,
        };
        if !e.isa("URLError") {
            return Err(e);
        }
        let is_http = e.isa("HTTPError");
        let code = e.code.unwrap_or(0);
        if is_http && RETRY_CODES.contains(&code) && try_ < RETRIES {
            self.fetch.sleep(RETRY_WAIT * (try_ + 1) as f64);
            return self.fetch_text_try(url, try_ + 1);
        }
        if !is_http {
            if let Some(u) = untrusted(&nth_slash(url, 2)?, &e.msg) {
                return Err(u.from(e));
            }
            if let Some(u) = unreachable(&host(url)?, &e) {
                return Err(u.from(e));
            }
            return Err(e);
        }
        // Same anonymous API allowance as sources._get; keep the message
        // identical so the user sees one clear explanation either way.
        if (code == 403 || code == 429) && url.contains("api.github.com") {
            return Err(PyErr::new("RateLimited", sources::RATE_LIMITED).from(e));
        }
        if RETRY_CODES.contains(&code) {
            let host = host_slash(url)?;
            return Err(PyErr::new(
                "Unavailable",
                format!(
                    "{host} is not answering right now (HTTP {code}). That is \
the server this file is published on, not your connection \
and not this tool - it was asked {} times. \
Wait a few minutes and install again: anything already \
downloaded is cached and will not be fetched twice.",
                    RETRIES + 1
                ),
            )
            .from(e));
        }
        Err(e)
    }

    /// Read JSON from a URL, with github.com behind api.github.com.
    ///
    /// Every component that is not in sources.py reaches GitHub through
    /// here, and the API is the one host that fails on its own - 60
    /// anonymous calls an hour, and the name a filter or an inspecting
    /// antivirus catches (#175). A 404 or a 401 IS the answer and is raised.
    pub fn json_get(&self, url: &str) -> PyResult<Value> {
        let e = match self
            .fetch_text(url)
            .and_then(|b| dlss5_core::py::text::decode_utf8(&b))
            .and_then(|s| dlss5_core::py::json::loads_value(&s))
        {
            Ok(v) => return Ok(v),
            Err(e) => e,
        };
        if e.isa("HTTPError") && matches!(e.code, Some(401) | Some(404) | Some(410)) {
            return Err(e);
        }
        match self.release_json_html(url)? {
            None => Err(e),
            Some(data) => {
                self.set_fallback(Some(HTML_FALLBACK.into()));
                Ok(data)
            }
        }
    }
}

// Said once, wherever the answer came off github.com's pages instead of
// the API - sources.json_or_html sets the same line for the components it
// resolves, and the installer prints whichever is set.
pub const HTML_FALLBACK: &str =
    "GitHub's API could not be reached; this release was read from github.com's release pages instead.";

/// hashlib.sha256(data).hexdigest()
pub fn sha256_bytes(data: &[u8]) -> String {
    use sha2::Digest;
    sha2::Sha256::digest(data).iter().map(|b| format!("{b:02x}")).collect()
}

pub fn sha256(path: &Path) -> PyResult<String> {
    use sha2::Digest;
    let mut f = fs::File::open(path).map_err(|e| PyErr::io(&e, Some(path)))?;
    let mut h = sha2::Sha256::new();
    let mut buf = vec![0u8; 1 << 20];
    loop {
        let n = f.read(&mut buf).map_err(|e| PyErr::io(&e, Some(path)))?;
        if n == 0 {
            break;
        }
        h.update(&buf[..n]);
    }
    Ok(h.finalize().iter().map(|b| format!("{b:02x}")).collect())
}

/// Resolve `rel` under `root`, refusing anything that leaves it.
///
/// Every path this tool writes to comes out of something somebody else
/// wrote: an archive's member names, or the install manifest sitting in the
/// game folder. `..` in either of those walks out of the folder, and a
/// string prefix test is not enough to catch it - "C:/Games/game-other"
/// starts with "C:/Games/game" (#79). Compare whole path parts instead.
///
/// An archive member is never absolute, so `absolute_ok` is off by default.
/// The install manifest is the exception: this tool writes an absolute
/// entry itself when a backup or a Remix runtime lands outside the install
/// folder. Even then the path has to resolve under `root`.
pub fn inside(root: &str, rel: &str, absolute_ok: bool) -> PyResult<PathBuf> {
    let resolve = |s: &str| pypath::resolve(s).map_err(|cls| PyErr::new(cls, format!("cannot resolve {s}")));
    let root = resolve(root)?;
    let p = pypath::pathlib_str(&rel.replace('\\', "/"));
    let (drive, _, _) = pypath::splitroot(&p);
    let abs = pypath::is_absolute(&p);
    if (abs || !drive.is_empty() || rel.starts_with('/') || rel.starts_with('\\')) && !absolute_ok {
        return Err(PyErr::new("OutsideError", format!("{rel} is an absolute path - refused.")));
    }
    let target = resolve(&if abs { p } else { pypath::pjoin_all(&root, &[&p]) })?;
    if !pypath::path_eq(&target, &root) && !pypath::parents_str(&target).iter().any(|x| pypath::path_eq(x, &root)) {
        return Err(PyErr::new("OutsideError", format!("{rel} points outside {root} - refused.")));
    }
    Ok(PathBuf::from(target))
}

fn zname(p: &Path) -> String {
    dlss5_core::py::name(p)
}

/// Unpack a whole downloaded zip into dest, refusing it before the first
/// write when any member would land outside dest or is a symbolic link.
///
/// CPython's extractall already drops `..` and drive parts, but it does so
/// silently and keeps going, and a link member is somebody else's path we
/// would write through next (#1025). A release archive never needs either.
pub fn unzip_inside(zpath: &Path, dest: &Path) -> PyResult<()> {
    let mut z = ZipFile::open(zpath)?;
    let d = dest.to_string_lossy().into_owned();
    for info in &z.filelist {
        if (info.external_attr >> 16) & 0o170000 == 0o120000 {
            return Err(PyErr::new(
                "OutsideError",
                format!("{}: {} is a symbolic link - refused.", zname(zpath), info.filename),
            ));
        }
        inside(&d, &info.filename, false)?;
    }
    pyfs::mkdirs(&dest.to_string_lossy())?;
    z.extractall(dest)
}

/// After an outside program unpacked into root (7-Zip, tar.exe): no link,
/// junction or reparse point may be in there (#1025).
pub fn refuse_links(root: &Path) -> PyResult<()> {
    fn walk(root: &Path, d: &Path) -> PyResult<()> {
        let Ok(rd) = fs::read_dir(d) else { return Ok(()) };
        let mut dirs = Vec::new();
        let mut files = Vec::new();
        for e in rd.flatten() {
            let p = e.path();
            if p.is_dir() {
                dirs.push(p);
            } else {
                files.push(p);
            }
        }
        for p in dirs.iter().chain(files.iter()) {
            let Ok(m) = fs::symlink_metadata(p) else { continue };
            if is_reparse(&m) {
                let rel = p.strip_prefix(root).unwrap_or(p).to_string_lossy().into_owned();
                return Err(PyErr::new("OutsideError", format!("{rel} in the unpacked archive is a link - refused.")));
            }
        }
        for p in &dirs {
            let is_link = fs::symlink_metadata(p).map(|m| m.file_type().is_symlink() && !is_junction(&m)).unwrap_or(false);
            if !is_link {
                walk(root, p)?;
            }
        }
        Ok(())
    }
    walk(root, root)
}

#[cfg(windows)]
fn is_reparse(m: &fs::Metadata) -> bool {
    use std::os::windows::fs::MetadataExt;
    m.file_attributes() & 0x400 != 0
}
#[cfg(not(windows))]
fn is_reparse(m: &fs::Metadata) -> bool {
    m.file_type().is_symlink()
}
#[cfg(windows)]
fn is_junction(m: &fs::Metadata) -> bool {
    use std::os::windows::fs::MetadataExt;
    m.file_attributes() & 0x400 != 0 && m.file_attributes() & 0x10 != 0
}
#[cfg(not(windows))]
fn is_junction(_: &fs::Metadata) -> bool {
    false
}

pub fn zip_members(zpath: &Path) -> PyResult<Vec<String>> {
    Ok(ZipFile::open(zpath)?.namelist())
}

/// Extract the first member whose name ends with member_suffix.
pub fn extract_one(zpath: &Path, member_suffix: &str, dest: &Path) -> PyResult<()> {
    let mut z = ZipFile::open(zpath)?;
    let want = member_suffix.to_lowercase();
    let hit = z.namelist().into_iter().find(|n| !n.ends_with('/') && n.to_lowercase().ends_with(&want));
    let Some(hit) = hit else {
        return Err(PyErr::new("RuntimeError", format!("{} does not contain {member_suffix}.", zname(zpath))));
    };
    let ds = pypath::pathlib_str(&dest.to_string_lossy());
    let parent = pypath::split(&ds).0;
    if !parent.is_empty() {
        pyfs::mkdirs(&parent)?;
    }
    let info = z.getinfo(&hit)?;
    let raw = z.open_member(&info, &dlss5_core::py::val::repr_str(&hit))?;
    // open(dest, "wb"): a hidden or system file is refused, as in Python
    let mut out = pyfs::open_wb(Path::new(&ds)).map_err(|e| pyfs::crt_err(&e, &ds))?;
    ZipFile::inflate(&info, &raw, &mut out)
}

/// Flatten files under inner_dir into out_root/dest_dir.
///
/// `only_names` keeps just those file names (case-insensitive) - used to
/// take one shader out of a pack instead of the whole pack.
/// `s` after its first characters whose lower-case forms together are
/// `n` characters long; None when no character boundary falls there.
fn after_lowered(s: &str, n: usize) -> Option<String> {
    let mut got = 0usize;
    for (i, c) in s.char_indices() {
        if got == n {
            return Some(s[i..].to_string());
        }
        got += c.to_lowercase().count();
        if got > n {
            return None;
        }
    }
    (got == n).then(String::new)
}

pub fn extract_tree(
    zpath: &Path,
    inner_dir: &str,
    dest_dir: &str,
    out_root: &str,
    only_ext: Option<&[String]>,
    only_names: Option<&[String]>,
) -> PyResult<Vec<String>> {
    let mut written = Vec::new();
    let key = inner_dir.trim_matches('/').to_lowercase();
    let mut z = ZipFile::open(zpath)?;
    let names = z.namelist();
    let base = pypath::pjoin_all(out_root, &[dest_dir]);
    for n in names {
        if n.ends_with('/') {
            continue;
        }
        let parts: Vec<&str> = n.split('/').collect();
        // 'LumeniteFX-mainline/Shaders/x.fx' -> drop the archive root
        let rel = if parts.len() > 1 { parts[1..].join("/") } else { n.clone() };
        let rl = rel.to_lowercase();
        if !rl.starts_with(&format!("{key}/")) {
            continue;
        }
        // FIXED (net-lower): the tail starts after the characters of `rel`
        // whose lower-case spelling is `key/`. core/ sliced by the length
        // of the lower-cased key, which is longer than the original when
        // lower() grows a character (U+0130 -> "i" + U+0307).
        let Some(tail) = after_lowered(&rel, key.chars().count() + 1) else { continue };
        if tail.contains('/') {
            continue; // only files at this level
        }
        let tl = tail.to_lowercase();
        if let Some(ext) = only_ext.filter(|e| !e.is_empty()) {
            if !ext.iter().any(|x| tl.ends_with(x.as_str())) {
                continue;
            }
        }
        if let Some(names) = only_names.filter(|e| !e.is_empty()) {
            if !names.iter().any(|x| x.to_lowercase() == tl) {
                continue;
            }
        }
        let target = match inside(&base, &tail, false) {
            Ok(t) => t,
            Err(e) if e.isa("OutsideError") => continue,
            Err(e) => return Err(e),
        };
        let ts = target.to_string_lossy().into_owned();
        pyfs::mkdirs(&pypath::split(&ts).0)?;
        let info = z.getinfo(&n)?;
        let raw = z.open_member(&info, &dlss5_core::py::val::repr_str(&n))?;
        let mut out = pyfs::open_wb(&target).map_err(|e| pyfs::crt_err(&e, &ts))?;
        ZipFile::inflate(&info, &raw, &mut out)?;
        // In the caller's own spelling of the folder: inside() resolves,
        // and a game reached through a junction (a Steam library moved
        // with mklink) resolves to another path - every caller then does
        // relative_to(out_root) and the install died there (#306).
        written.push(pypath::pjoin_all(out_root, &[dest_dir, &tail]));
    }
    Ok(written)
}

pub fn human(n: f64) -> String {
    let mut n = n;
    for unit in ["B", "KB", "MB", "GB"] {
        if n < 1024.0 || unit == "GB" {
            return if unit == "B" || unit == "KB" { format!("{n:.0} {unit}") } else { format!("{n:.1} {unit}") };
        }
        n /= 1024.0;
    }
    format!("{n:.1} GB")
}

/// The dict(UA) a request is built from, for callers that need it.
pub fn ua_dict() -> PyDict {
    PyDict::from_str_map(&ua())
}
