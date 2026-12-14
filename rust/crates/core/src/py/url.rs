//! urllib.parse.urlparse as Python 3.13 runs it: scheme, netloc, path,
//! with its ValueErrors (brackets, NFKC netloc characters).

use super::err::{PyErr, PyResult};
use super::repr::repr_str;

// Characters whose NFKC form holds one of "/?#@:" (urllib's _checknetloc).
const NFKC_BAD: [u32; 19] = [
    0x2047, 0x2048, 0x2049, 0x2100, 0x2101, 0x2105, 0x2106, 0x2A74, 0xFE13, 0xFE16, 0xFE55, 0xFE56, 0xFE5F, 0xFE6B,
    0xFF03, 0xFF0F, 0xFF1A, 0xFF1F, 0xFF20,
];

const USES_PARAMS: [&str; 16] = [
    "", "ftp", "hdl", "prospero", "http", "imap", "https", "shttp", "rtsp", "rtsps", "rtspu", "sip", "sips", "mms",
    "sftp", "tel",
];

fn ipv4_strict(s: &str) -> bool {
    let parts: Vec<&str> = s.split('.').collect();
    parts.len() == 4
        && parts.iter().all(|p| {
            !p.is_empty()
                && p.len() <= 3
                && p.bytes().all(|b| b.is_ascii_digit())
                && !(p.len() > 1 && p.starts_with('0'))
                && p.parse::<u32>().map(|v| v <= 255).unwrap_or(false)
        })
}

fn check_bracketed_host(host: &str) -> PyResult<()> {
    if host.starts_with('v') {
        let re = regex::Regex::new(r"\Av[a-fA-F0-9]+\.[^\n]+\z").unwrap();
        if !re.is_match(host) {
            return Err(PyErr::new("ValueError", "IPvFuture address is invalid"));
        }
        return Ok(());
    }
    if ipv4_strict(host) {
        return Err(PyErr::new("ValueError", "An IPv4 address cannot be in brackets"));
    }
    let bad = || PyErr::new("ValueError", format!("{} does not appear to be an IPv4 or IPv6 address", repr_str(host)));
    let (addr, scope) = match host.split_once('%') {
        Some((a, s)) => (a, Some(s)),
        None => (host, None),
    };
    if let Some(s) = scope {
        if s.is_empty() || s.contains('%') {
            return Err(bad());
        }
    }
    addr.parse::<std::net::Ipv6Addr>().map(|_| ()).map_err(|_| bad())
}

fn check_bracketed_netloc(netloc: &str) -> PyResult<()> {
    let hp = netloc.rsplit_once('@').map(|x| x.1).unwrap_or(netloc);
    let host = match hp.split_once('[') {
        Some((before, bracketed)) => {
            if !before.is_empty() {
                return Err(PyErr::new("ValueError", "Invalid IPv6 URL"));
            }
            let (h, port) = bracketed.split_once(']').unwrap_or((bracketed, ""));
            if !port.is_empty() && !port.starts_with(':') {
                return Err(PyErr::new("ValueError", "Invalid IPv6 URL"));
            }
            h
        }
        None => hp.split_once(':').map(|x| x.0).unwrap_or(hp),
    };
    check_bracketed_host(host)
}

/// urllib.parse.urlparse(url)'s (scheme, netloc, path), Python 3.13.
pub fn urlparse(url: &str) -> PyResult<(String, String, String)> {
    let mut url: String = url.trim_start_matches(|c: char| c <= ' ').chars().filter(|c| !matches!(c, '\t' | '\r' | '\n')).collect();
    let mut scheme = String::new();
    if let Some(i) = url.find(':') {
        let first = url.chars().next().unwrap_or(' ');
        if i > 0
            && first.is_ascii_alphabetic()
            && url[..i].chars().all(|c| c.is_ascii_alphanumeric() || "+-.".contains(c))
        {
            scheme = url[..i].to_lowercase();
            url = url[i + 1..].to_string();
        }
    }
    let mut netloc = String::new();
    if url.starts_with("//") {
        let delim = ['/', '?', '#'].iter().filter_map(|c| url[2..].find(*c).map(|x| x + 2)).min().unwrap_or(url.len());
        netloc = url[2..delim].to_string();
        url = url[delim..].to_string();
        if netloc.contains('[') != netloc.contains(']') {
            return Err(PyErr::new("ValueError", "Invalid IPv6 URL"));
        }
        if netloc.contains('[') && netloc.contains(']') {
            check_bracketed_netloc(&netloc)?;
        }
    }
    if let Some(i) = url.find('#') {
        url.truncate(i);
    }
    if let Some(i) = url.find('?') {
        url.truncate(i);
    }
    if !netloc.is_empty() && !netloc.is_ascii() && netloc.chars().any(|c| NFKC_BAD.contains(&(c as u32))) {
        return Err(PyErr::new(
            "ValueError",
            format!("netloc '{netloc}' contains invalid characters under NFKC normalization"),
        ));
    }
    if USES_PARAMS.contains(&scheme.as_str()) && url.contains(';') {
        let i = match url.rfind('/') {
            Some(s) => url[s..].find(';').map(|x| x + s),
            None => url.find(';'),
        };
        if let Some(i) = i {
            url.truncate(i);
        }
    }
    Ok((scheme, netloc, url))
}
