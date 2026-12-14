//! Downloads. Which release and which file come from dlss5-net's sources
//! (the same pins, fallbacks and rate-limit handling as Windows); the bytes
//! are fetched with its rustls client and kept in
//! $XDG_CACHE_HOME/dlss5-autopilot-linux.

use std::fs;
use std::path::{Path, PathBuf};

use dlss5_core::py::err::PyResult;
use dlss5_core::py::zip::ZipFile;
use dlss5_net::fetch::{Http, Request};
use dlss5_net::net::Net;
use dlss5_net::sources;

pub struct Dl {
    pub cache: PathBuf,
    net: Net,
}

pub fn cache_dir(home: &Path) -> PathBuf {
    match std::env::var_os("XDG_CACHE_HOME") {
        Some(v) if Path::new(&v).is_absolute() => PathBuf::from(v),
        _ => home.join(".cache"),
    }
    .join("dlss5-autopilot-linux")
}

/// A cache file name from a release's own name: no folders, no dots first.
pub fn safe_name(name: &str) -> String {
    let n: String = name.chars().map(|c| if c == '/' || c == '\\' || c.is_control() { '_' } else { c }).collect();
    let n = n.trim_start_matches('.').to_string();
    if n.is_empty() {
        "download".into()
    } else {
        n
    }
}

impl Dl {
    pub fn new(cache: PathBuf) -> Result<Dl, String> {
        fs::create_dir_all(cache.join("files")).map_err(|e| format!("{}: {e}", cache.display()))?;
        // relative on purpose: see crate::in_dir
        let net = Net::new(Box::<Http>::default(), PathBuf::from("cache"), PathBuf::from("api-cache"));
        Ok(Dl { cache, net })
    }

    /// A Dl over another fetcher (a test's: offline, a 5xx).
    #[cfg(test)]
    pub fn with_fetcher(cache: PathBuf, fetch: Box<dyn dlss5_net::fetch::Fetcher>) -> Result<Dl, String> {
        fs::create_dir_all(cache.join("files")).map_err(|e| format!("{}: {e}", cache.display()))?;
        let net = Net::new(fetch, PathBuf::from("cache"), PathBuf::from("api-cache"));
        Ok(Dl { cache, net })
    }

    /// Ask sources something, with its caches inside ours.
    pub fn resolve<T>(&self, f: impl FnOnce(&Net) -> PyResult<T>) -> Result<T, String> {
        crate::in_dir(&self.cache, || f(&self.net))?.map_err(|e| e.to_string())
    }

    pub fn fallback_note(&self) -> Option<String> {
        self.net.last_fallback()
    }

    pub fn get(&self, url: &str) -> Result<Vec<u8>, String> {
        let ua: Vec<(String, String)> = sources::UA.iter().map(|(a, b)| (a.to_string(), b.to_string())).collect();
        let req = Request::new("GET", url, &ua, 120.0).map_err(|e| e.to_string())?;
        let mut r = self.net.fetch.urlopen(&req).map_err(|e| format!("{url}: {e}"))?;
        r.read_all().map_err(|e| format!("{url}: {e}"))
    }

    /// url -> a file in the cache, fetched once. A cached zip that does not
    /// open is fetched again, not served forever (#140).
    pub fn file(&self, url: &str, name: &str) -> Result<PathBuf, String> {
        if url.is_empty() {
            return Err(format!("no download address for {name}"));
        }
        let p = self.cache.join("files").join(safe_name(name));
        let is_zip = |p: &Path| ZipFile::open(p).is_ok();
        let wants_zip = name.to_lowercase().ends_with(".zip") || name.to_lowercase().ends_with("_addon.exe");
        if fs::metadata(&p).map(|m| m.len() > 0).unwrap_or(false) && (!wants_zip || is_zip(&p)) {
            return Ok(p);
        }
        let body = self.get(url)?;
        let tmp = p.with_extension("part");
        fs::write(&tmp, &body).map_err(|e| format!("{}: {e}", tmp.display()))?;
        fs::rename(&tmp, &p).map_err(|e| format!("{}: {e}", p.display()))?;
        if wants_zip && !is_zip(&p) {
            let _ = fs::remove_file(&p);
            return Err(format!("{name} from {url} is not a readable archive"));
        }
        Ok(p)
    }
}

/// The first member whose name ends with `suffix` (case-insensitive), unpacked.
pub fn member(zip: &Path, suffix: &str) -> Result<(String, Vec<u8>), String> {
    let mut z = ZipFile::open(zip).map_err(|e| format!("{}: {e}", zip.display()))?;
    let want = suffix.to_lowercase();
    let hit = z
        .namelist()
        .into_iter()
        .find(|n| !n.ends_with('/') && n.to_lowercase().ends_with(&want))
        .ok_or_else(|| format!("{} does not contain {suffix}.", zip.file_name().unwrap_or_default().to_string_lossy()))?;
    let data = z.read(&hit).map_err(|e| format!("{hit}: {e}"))?;
    Ok((hit, data))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn names() {
        assert_eq!(safe_name("../../etc/x.zip"), "_.._etc_x.zip");
        assert_eq!(safe_name("..."), "download");
        assert_eq!(safe_name("renodx-4.55.zip"), "renodx-4.55.zip");
    }
}
