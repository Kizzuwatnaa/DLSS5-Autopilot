//! urllib.request.urlopen, injectable. Every request net.rs and sources.rs
//! make goes through a `Fetcher`: `Http` is the real one (ureq + rustls
//! over the Windows store and Mozilla's roots, see Cargo.toml), `Fake`
//! answers from a table so the decisions can be diffed with no network.
//!
//! Errors come back as the exceptions urllib raises: a failure to connect
//! is a URLError around the socket/SSL error, a status >= 400 is an
//! HTTPError, and a failure while reading the body is the bare socket or
//! SSL error - so the `except` clauses ported from the Python see what
//! they saw there.

use dlss5_core::py::path as pypath;
use std::collections::HashMap;
use std::io::Read;
use std::sync::{Arc, Mutex, OnceLock};

use serde_json::{json, Value};

use dlss5_core::py::err::{PyErr, PyResult};

#[derive(Clone, Debug)]
pub struct Request {
    pub method: String,
    pub url: String,
    pub headers: Vec<(String, String)>,
    pub timeout: f64,
}

impl Request {
    /// urllib.request.Request(url, headers=..., method=...): the URL is
    /// unwrapped the way urllib does it (blanks, "<URL:...>"), and one
    /// without a scheme is the ValueError urllib raises.
    pub fn new(method: &str, url: &str, headers: &[(String, String)], timeout: f64) -> PyResult<Request> {
        Ok(Request { method: method.into(), url: urllib_url(url)?, headers: headers.to_vec(), timeout })
    }
}

/// Request.full_url for `url`, or urllib's ValueError.
pub fn urllib_url(url: &str) -> PyResult<String> {
    let strip = dlss5_core::py::strip;
    let mut u = strip(url).to_string();
    if u.starts_with('<') && u.ends_with('>') && u.len() >= 2 {
        u = strip(&u[1..u.len() - 1]).to_string();
    }
    if let Some(rest) = u.strip_prefix("URL:") {
        u = strip(rest).to_string();
    }
    let (path, frag) = match u.rfind('#') {
        Some(i) => (u[..i].to_string(), u[i + 1..].to_string()),
        None => (u.clone(), String::new()),
    };
    let full = if frag.is_empty() { path.clone() } else { format!("{path}#{frag}") };
    let scheme_ok = match path.find(':') {
        Some(i) => i > 0 && !path[..i].contains('/'),
        None => false,
    };
    if !scheme_ok {
        return Err(PyErr::new("ValueError", format!("unknown url type: {}", dlss5_core::py::val::repr_str(&full))));
    }
    Ok(full)
}

pub trait Response {
    fn status(&self) -> u16;
    fn header(&self, name: &str) -> Option<String>;
    /// r.geturl(): the URL after redirects
    fn geturl(&self) -> String;
    /// r.read(n); n == 0 reads everything
    fn read(&mut self, n: usize) -> PyResult<Vec<u8>>;
    fn read_all(&mut self) -> PyResult<Vec<u8>> {
        self.read(0)
    }
}

pub trait Fetcher: Send + Sync {
    fn urlopen(&self, req: &Request) -> PyResult<Box<dyn Response>>;
    /// time.sleep
    fn sleep(&self, secs: f64);
}

// ---------------------------------------------------------------- the fake

/// Answers from {url: spec | [spec, ...]}: the n-th request to a URL gets
/// the n-th spec (the last one repeats). A spec is a response
/// {"status", "body" | "hex", "headers", "url", "read_exc"} or {"exc": E}.
/// E is {"cls", "msg", "code", "body", "errno", "winerror", "reason",
/// "partial", "expected"} - the diff's Python side builds the same
/// exception out of the same table.
pub struct Fake {
    table: Value,
    default: Value,
    count: Mutex<HashMap<String, usize>>,
    pub calls: Mutex<Vec<Value>>,
    pub sleeps: Mutex<Vec<f64>>,
}

impl Fake {
    pub fn new(table: Value, default: Value) -> Fake {
        Fake { table, default, count: Mutex::new(HashMap::new()), calls: Mutex::new(Vec::new()), sleeps: Mutex::new(Vec::new()) }
    }
}

fn s(v: &Value, k: &str) -> String {
    v[k].as_str().unwrap_or("").to_string()
}

fn body_of(v: &Value) -> Vec<u8> {
    if let Some(h) = v["hex"].as_str() {
        return (0..h.len() / 2).filter_map(|i| u8::from_str_radix(&h[2 * i..2 * i + 2], 16).ok()).collect();
    }
    v["body"].as_str().unwrap_or("").as_bytes().to_vec()
}

/// The exception a spec describes, str() and all.
pub fn exc_from_spec(e: &Value) -> PyErr {
    let cls = s(e, "cls");
    let msg = s(e, "msg");
    match cls.as_str() {
        "HTTPError" => PyErr::http(e["code"].as_u64().unwrap_or(500) as u16, &msg, body_of(e)),
        "URLError" => match &e["reason"] {
            Value::Object(_) => PyErr::url(exc_from_spec(&e["reason"])),
            r => PyErr::url_text(r.as_str().unwrap_or("")),
        },
        "IncompleteRead" => {
            let p = e["partial"].as_u64().unwrap_or(0);
            let m = match e["expected"].as_u64() {
                Some(x) => format!("IncompleteRead({p} bytes read, {x} more expected)"),
                None => format!("IncompleteRead({p} bytes read)"),
            };
            PyErr::new("IncompleteRead", m)
        }
        _ => {
            let errno = e["errno"].as_i64();
            let winerror = e["winerror"].as_i64();
            if errno.is_some() || winerror.is_some() {
                PyErr::os(&cls, errno, winerror, &msg)
            } else {
                PyErr::new(&cls, msg)
            }
        }
    }
}

struct FakeResp {
    status: u16,
    headers: Vec<(String, String)>,
    url: String,
    body: Vec<u8>,
    pos: usize,
    read_exc: Option<PyErr>,
}

impl Response for FakeResp {
    fn status(&self) -> u16 {
        self.status
    }
    fn header(&self, name: &str) -> Option<String> {
        self.headers.iter().find(|(k, _)| k.eq_ignore_ascii_case(name)).map(|(_, v)| v.clone())
    }
    fn geturl(&self) -> String {
        self.url.clone()
    }
    fn read(&mut self, n: usize) -> PyResult<Vec<u8>> {
        let left = self.body.len() - self.pos;
        if left == 0 || n == 0 {
            if let Some(e) = self.read_exc.take() {
                if n == 0 && left > 0 {
                    // read() of everything meets the error after the data
                    self.pos = self.body.len();
                }
                return Err(e);
            }
        }
        let take = if n == 0 { left } else { n.min(left) };
        let out = self.body[self.pos..self.pos + take].to_vec();
        self.pos += take;
        Ok(out)
    }
}

impl Fetcher for Fake {
    fn urlopen(&self, req: &Request) -> PyResult<Box<dyn Response>> {
        let mut heads: Vec<(String, String)> = req.headers.iter().map(|(k, v)| (k.to_lowercase(), v.clone())).collect();
        heads.sort();
        self.calls.lock().unwrap().push(json!({
            "method": req.method,
            "url": req.url,
            "headers": heads,
            "timeout": req.timeout,
        }));
        let n = {
            let mut c = self.count.lock().unwrap();
            let e = c.entry(req.url.clone()).or_insert(0);
            *e += 1;
            *e - 1
        };
        let spec = match self.table.get(&req.url) {
            Some(Value::Array(a)) if !a.is_empty() => a[n.min(a.len() - 1)].clone(),
            Some(v @ Value::Object(_)) => v.clone(),
            _ => self.default.clone(),
        };
        if spec.get("exc").is_some() {
            return Err(exc_from_spec(&spec["exc"]));
        }
        let mut headers = Vec::new();
        if let Some(h) = spec["headers"].as_object() {
            for (k, v) in h {
                headers.push((k.clone(), v.as_str().map(String::from).unwrap_or_else(|| v.to_string())));
            }
        }
        Ok(Box::new(FakeResp {
            status: spec["status"].as_u64().unwrap_or(200) as u16,
            headers,
            url: spec["url"].as_str().map(String::from).unwrap_or_else(|| req.url.clone()),
            body: body_of(&spec),
            pos: 0,
            read_exc: spec.get("read_exc").map(exc_from_spec),
        }))
    }
    fn sleep(&self, secs: f64) {
        self.sleeps.lock().unwrap().push(secs);
    }
}

// ---------------------------------------------------------------- the real one

/// ureq + rustls with the Windows store and webpki-roots in one root store:
/// what net.ssl_context() is to urlopen.
pub struct Http {
    agents: Mutex<HashMap<u64, ureq::Agent>>,
}

impl Default for Http {
    fn default() -> Self {
        Http { agents: Mutex::new(HashMap::new()) }
    }
}

/// net.ssl_context(): built once.
pub fn tls_config() -> Arc<rustls::ClientConfig> {
    static CFG: OnceLock<Arc<rustls::ClientConfig>> = OnceLock::new();
    CFG.get_or_init(|| {
        let mut roots = rustls::RootCertStore::empty();
        // the system store stays, so a corporate or antivirus root that
        // inspects HTTPS is still trusted ...
        let native = rustls_native_certs::load_native_certs();
        for c in native.certs {
            let _ = roots.add(c);
        }
        // ... and the bundle covers the roots a fresh Windows has not
        // fetched yet (#54)
        roots.extend(webpki_roots::TLS_SERVER_ROOTS.iter().cloned());
        let provider = Arc::new(rustls::crypto::ring::default_provider());
        let cfg = rustls::ClientConfig::builder_with_provider(provider)
            .with_safe_default_protocol_versions()
            .expect("tls versions")
            .with_root_certificates(roots)
            .with_no_client_auth();
        Arc::new(cfg)
    })
    .clone()
}

/// urllib's proxies: the environment first, then Internet Settings.
fn proxy_for(url: &str) -> Option<String> {
    let scheme = if url.starts_with("https:") { "https" } else { "http" };
    for k in [format!("{scheme}_proxy"), format!("{}_PROXY", scheme.to_uppercase())] {
        if let Ok(v) = std::env::var(&k) {
            if !v.is_empty() {
                return Some(v);
            }
        }
    }
    registry_proxy(scheme, url)
}

#[cfg(windows)]
fn reg_value(name: &str) -> Option<Vec<u16>> {
    use windows_sys::Win32::System::Registry::{RegGetValueW, HKEY_CURRENT_USER, RRF_RT_ANY};
    let key: Vec<u16> = "Software\\Microsoft\\Windows\\CurrentVersion\\Internet Settings\0".encode_utf16().collect();
    let val: Vec<u16> = format!("{name}\0").encode_utf16().collect();
    let mut buf = vec![0u16; 4096];
    let mut size = (buf.len() * 2) as u32;
    let r = unsafe {
        RegGetValueW(
            HKEY_CURRENT_USER,
            key.as_ptr(),
            val.as_ptr(),
            RRF_RT_ANY,
            std::ptr::null_mut(),
            buf.as_mut_ptr().cast(),
            &mut size,
        )
    };
    if r != 0 {
        return None;
    }
    buf.truncate(size as usize / 2);
    Some(buf)
}

#[cfg(windows)]
fn registry_proxy(scheme: &str, url: &str) -> Option<String> {
    let enable = reg_value("ProxyEnable")?;
    if enable.first().copied().unwrap_or(0) == 0 {
        return None;
    }
    let server = String::from_utf16_lossy(&reg_value("ProxyServer")?).trim_end_matches('\0').to_string();
    if server.is_empty() {
        return None;
    }
    let host = url.split('/').nth(2).unwrap_or("").split(':').next().unwrap_or("").to_lowercase();
    if let Some(over) = reg_value("ProxyOverride") {
        let over = String::from_utf16_lossy(&over).trim_end_matches('\0').to_string();
        for pat in over.split(';').map(|p| p.trim().to_lowercase()) {
            if pat == "<local>" {
                if !host.contains('.') {
                    return None;
                }
                continue;
            }
            if pypath::glob_match(&host, &pat) {
                return None;
            }
        }
    }
    let pick = if server.contains('=') || server.contains(';') {
        server.split(';').find_map(|p| {
            let (k, v) = p.split_once('=')?;
            (k.trim() == scheme).then(|| v.trim().to_string())
        })?
    } else {
        server
    };
    Some(if pick.contains("://") { pick } else { format!("http://{pick}") })
}

#[cfg(not(windows))]
fn registry_proxy(_: &str, _: &str) -> Option<String> {
    None
}

impl Http {
    fn agent(&self, timeout: f64, url: &str) -> ureq::Agent {
        let proxy = proxy_for(url);
        let key = (timeout * 1000.0) as u64 ^ proxy.as_deref().map(|p| p.len() as u64 * 7919).unwrap_or(0);
        let mut m = self.agents.lock().unwrap();
        m.entry(key)
            .or_insert_with(|| {
                let t = std::time::Duration::from_secs_f64(timeout.max(0.001));
                let mut b = ureq::AgentBuilder::new()
                    .tls_config(tls_config())
                    .timeout_connect(t)
                    .timeout_read(t)
                    .timeout_write(t)
                    .redirects(10);
                if let Some(p) = proxy.as_deref().and_then(|p| ureq::Proxy::new(p).ok()) {
                    b = b.proxy(p);
                }
                b.build()
            })
            .clone()
    }
}

/// The OpenSSL wording of a rustls verification failure: untrusted()
/// reads the reason out of this text (#175).
fn cert_text(e: &rustls::CertificateError, host: &str) -> String {
    use rustls::CertificateError as C;
    let why = match e {
        C::NotValidForName | C::NotValidForNameContext { .. } => {
            format!("Hostname mismatch, certificate is not valid for '{host}'.")
        }
        C::Expired | C::ExpiredContext { .. } => "certificate has expired".into(),
        C::NotValidYet | C::NotValidYetContext { .. } => "certificate is not yet valid".into(),
        C::UnknownIssuer => "unable to get local issuer certificate".into(),
        other => format!("{other:?}"),
    };
    format!("[SSL: CERTIFICATE_VERIFY_FAILED] certificate verify failed: {why} (_ssl.c:1028)")
}

/// A socket/TLS error the way Python's ssl and socket modules raise it.
fn socket_err(e: &(dyn std::error::Error + 'static), host: &str) -> PyErr {
    let mut cur: Option<&(dyn std::error::Error + 'static)> = Some(e);
    while let Some(x) = cur {
        if let Some(r) = x.downcast_ref::<rustls::Error>() {
            return match r {
                rustls::Error::InvalidCertificate(c) => PyErr::new("SSLCertVerificationError", cert_text(c, host)),
                other => PyErr::new("SSLError", format!("[SSL] {other} (_ssl.c:1028)")),
            };
        }
        if let Some(io) = x.downcast_ref::<std::io::Error>() {
            if let Some(inner) = io.get_ref() {
                if inner.downcast_ref::<rustls::Error>().is_some() {
                    cur = Some(inner);
                    continue;
                }
            }
            if let Some(w) = io.raw_os_error() {
                let cls = match w {
                    10013 => "PermissionError",
                    10054 => "ConnectionResetError",
                    10053 => "ConnectionAbortedError",
                    10061 => "ConnectionRefusedError",
                    10060 => "TimeoutError",
                    _ => "OSError",
                };
                let mut p = PyErr::io(io, None);
                p.cls = cls.into();
                return p;
            }
            return match io.kind() {
                std::io::ErrorKind::TimedOut | std::io::ErrorKind::WouldBlock => PyErr::new("TimeoutError", "timed out"),
                std::io::ErrorKind::UnexpectedEof => {
                    PyErr::new("SSLEOFError", "[SSL: UNEXPECTED_EOF_WHILE_READING] EOF occurred in violation of protocol (_ssl.c:1028)")
                }
                std::io::ErrorKind::ConnectionReset => PyErr::new("ConnectionResetError", io.to_string()),
                std::io::ErrorKind::ConnectionAborted => PyErr::new("ConnectionAbortedError", io.to_string()),
                _ => PyErr::new("OSError", io.to_string()),
            };
        }
        cur = x.source();
    }
    PyErr::new("OSError", e.to_string())
}

struct HttpResp {
    status: u16,
    headers: Vec<(String, String)>,
    url: String,
    reader: Box<dyn Read + Send + Sync>,
    host: String,
    got: u64,
    expected: Option<u64>,
}

impl Response for HttpResp {
    fn status(&self) -> u16 {
        self.status
    }
    fn header(&self, name: &str) -> Option<String> {
        self.headers.iter().find(|(k, _)| k.eq_ignore_ascii_case(name)).map(|(_, v)| v.clone())
    }
    fn geturl(&self) -> String {
        self.url.clone()
    }
    fn read(&mut self, n: usize) -> PyResult<Vec<u8>> {
        let mut out = Vec::new();
        let r = if n == 0 {
            self.reader.read_to_end(&mut out).map(|_| ())
        } else {
            out.resize(n, 0);
            let mut filled = 0;
            let mut res = Ok(());
            while filled < n {
                match self.reader.read(&mut out[filled..]) {
                    Ok(0) => break,
                    Ok(k) => filled += k,
                    Err(e) if e.kind() == std::io::ErrorKind::Interrupted => continue,
                    Err(e) => {
                        res = Err(e);
                        break;
                    }
                }
            }
            out.truncate(filled);
            res
        };
        self.got += out.len() as u64;
        match r {
            Ok(()) => Ok(out),
            Err(e) if e.kind() == std::io::ErrorKind::UnexpectedEof && self.expected.is_some() => {
                let exp = self.expected.unwrap_or(0).saturating_sub(self.got);
                Err(PyErr::new("IncompleteRead", format!("IncompleteRead({} bytes read, {exp} more expected)", out.len())))
            }
            Err(e) => Err(socket_err(&e, &self.host)),
        }
    }
}

impl Fetcher for Http {
    fn urlopen(&self, req: &Request) -> PyResult<Box<dyn Response>> {
        let host = req.url.split('/').nth(2).unwrap_or("").split(':').next().unwrap_or("").to_string();
        if !(req.url.starts_with("https://") || req.url.starts_with("http://")) {
            return Err(PyErr::new("ValueError", format!("unknown url type: {}", dlss5_core::py::val::repr_str(&req.url))));
        }
        let agent = self.agent(req.timeout, &req.url);
        let mut r = agent.request(&req.method, &req.url).set("Accept-Encoding", "identity");
        for (k, v) in &req.headers {
            r = r.set(k, v);
        }
        match r.call() {
            Ok(resp) => {
                let status = resp.status();
                let url = resp.get_url().to_string();
                let headers: Vec<(String, String)> = resp
                    .headers_names()
                    .into_iter()
                    .filter_map(|n| resp.header(&n).map(|v| (n.clone(), v.to_string())))
                    .collect();
                let expected = resp.header("Content-Length").and_then(|v| v.trim().parse().ok());
                Ok(Box::new(HttpResp { status, headers, url, reader: resp.into_reader(), host, got: 0, expected }))
            }
            Err(ureq::Error::Status(code, resp)) => {
                let text = resp.status_text().to_string();
                let mut body = Vec::new();
                let _ = resp.into_reader().take(4 << 20).read_to_end(&mut body);
                Err(PyErr::http(code, &text, body))
            }
            Err(ureq::Error::Transport(t)) => {
                use ureq::ErrorKind as K;
                let inner = match t.kind() {
                    K::Dns => PyErr::os("gaierror", Some(11001), None, "getaddrinfo failed"),
                    _ => match std::error::Error::source(&t) {
                        Some(src) => socket_err(src, &host),
                        None => PyErr::new("OSError", t.to_string()),
                    },
                };
                Err(PyErr::url(inner))
            }
        }
    }
    fn sleep(&self, secs: f64) {
        std::thread::sleep(std::time::Duration::from_secs_f64(secs.max(0.0)));
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn tls_roots_are_the_union() {
        // builds offline: the Windows store plus Mozilla's bundle (#54)
        let _ = tls_config();
        assert!(webpki_roots::TLS_SERVER_ROOTS.len() > 100);
    }

    #[test]
    fn urls_like_urllib() {
        assert_eq!(urllib_url("  https://a/b#f ").unwrap(), "https://a/b#f");
        assert_eq!(urllib_url("<URL: https://a/b>").unwrap(), "https://a/b");
        assert_eq!(urllib_url("https://a/b#").unwrap(), "https://a/b");
        assert_eq!(urllib_url("noscheme").unwrap_err().msg, "unknown url type: 'noscheme'");
        assert_eq!(urllib_url("/x:y").unwrap_err().cls, "ValueError");
    }

    #[test]
    fn cert_failures_read_like_openssl() {
        let t = cert_text(&rustls::CertificateError::NotValidForName, "api.github.com");
        assert!(crate::net::untrusted("api.github.com", &t).unwrap().msg.contains("a different name"));
        let t = cert_text(&rustls::CertificateError::UnknownIssuer, "x");
        assert!(crate::net::untrusted("x", &t).unwrap().msg.contains("Open https://x once in Edge"));
    }
}
