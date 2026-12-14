//! Where every component is downloaded from - all in one place, auditable.
//! The port of core/sources.py.
//!
//! This tool never contacts a private server. It stays within these hosts:
//!     reshade.me
//!     raw.githubusercontent.com   (crosire/reshade-shaders, NVIDIA/DLSS)
//!     api.github.com / github.com (DLSS5-Feeder, rhi-repo, DXVK,
//!                                  DLSS5-Reshade-AIO, dxvk-remix-plus-dlssnr,
//!                                  REFramework-nightly)
//!     codeload.github.com         (LumeniteFX, vort_Shaders)
//!
//! The GitHub answers are somebody else's JSON, so they stay
//! serde_json::Value and are read with pyval's Python semantics: a field of
//! the wrong type fails where the Python fails, with the same words.

use dlss5_core::py::path as pypath;
use std::fs;
use std::path::{Path, PathBuf};
use std::sync::OnceLock;
use std::time::SystemTime;

use regex::Regex;
use serde_json::{json, Value};

use crate::fetch::Request;
use crate::net::{self, Net};
use dlss5_core::py::err::{PyErr, PyResult};
use dlss5_core::py::val::{self as pyval, as_str, get, get_opt, index, iter, str_of, truthy, PyDict};

pub const UA: [(&str, &str); 1] = [("User-Agent", "dlss5-autopilot/1.3.1 (+local install helper)")];

pub const RESHADE_HOME: &str = "https://reshade.me";
pub const RESHADE_HEADERS_BASE: &str = "https://raw.githubusercontent.com/crosire/reshade-shaders/slim/Shaders/";
pub const RESHADE_HEADERS: [&str; 3] = ["ReShade.fxh", "ReShadeUI.fxh", "DrawText.fxh"];

pub const FEEDER_REPO: &str = "jlrouzies-fr/DLSS5-Feeder";
pub const FEEDER_API: &str = "https://api.github.com/repos/jlrouzies-fr/DLSS5-Feeder/releases/latest";
// The feeder's author ships test builds as pre-releases; /latest never lists
// them. Newer add-on builds (renodx-dlss5 4.6+) are only supported by those.
pub const FEEDER_LIST_API: &str = "https://api.github.com/repos/jlrouzies-fr/DLSS5-Feeder/releases?per_page=15";
// LumeniteFX at one commit, not the moving mainline branch: upstream renames
// its shader files (lumenite_QuantMotion.fx became lumenite_PocketMV.fx on
// 2026-10-18), and an install from the branch head then wrote a pack
// without the effect the feed reads. Each file the install takes is checked
// against the SHA-256 below before anything is written; a new commit is a
// deliberate bump of the commit and the table together.
pub const LUMENITE_COMMIT: &str = "a6d42fc9851b55fcb134ab8bb1199122fafbda13";
pub const LUMENITE_ZIP: &str =
    "https://codeload.github.com/umar-afzaal/LumeniteFX/zip/a6d42fc9851b55fcb134ab8bb1199122fafbda13";
pub const LUMENITE_ZIP_NAME: &str = "LumeniteFX-a6d42fc9.zip";
// Path inside the archive (its top folder dropped), lower case -> SHA-256.
pub const LUMENITE_SHA256: [(&str, &str); 6] = [
    ("shaders/lumenite_kernel.fx", "95fdd83c188d46daf106a365a3d4a7ed495c5ed8fb0fc4a61566be4e2c4ed657"),
    ("shaders/include/lumenite_colormanagement.fxh", "116d3c41cd48f7787a2ed87eefc65fb2d9083fc1ab609766a3fbcca3e62649a6"),
    ("shaders/include/lumenite_compute.fxh", "736e3f39fc0c48a405c4d10b0d158502009db940e2673ff778e6b919d3c1a55f"),
    ("shaders/include/lumenite_helpers.fxh", "8826d613944be27e14095982b20098fff6d45e91c7d4028473c2f5b784c80028"),
    ("shaders/include/lumenite_projections.fxh", "709ec414649b74e573ca0f12a5ef25998d332238f7cab14a3d91053c8d388cab"),
    ("textures/lumenite_bluenoise256.png", "2ad9e5b0bd28ddff569dbd756a551fe8e681b67eb72a83bb027434e1be24122b"),
];
pub const RHI_REPO: &str = "RankFTW/rhi-repo";
pub const RHI_API: &str = "https://api.github.com/repos/RankFTW/rhi-repo/releases?per_page=100";
pub const BRIDGE_API: &str = "https://api.github.com/repos/NIGos/dlss5-bridge/releases/latest";
pub const UPSTREAM_API: &str = "https://api.github.com/repos/matiasLombo/neural-upstream/releases/latest";
// ghostinthecamera/GITC-Uplift (#946, vetted 2026-11-02): one zip a release,
// GITC-Uplift-<version>.zip, with SHA256SUMS.txt beside it. The release list,
// not /latest: a release without the zip is skipped, not taken on trust.
pub const UPLIFT_API: &str = "https://api.github.com/repos/ghostinthecamera/GITC-Uplift/releases?per_page=10";
pub const UPLIFT_SUMS: &str = "SHA256SUMS.txt";
pub const UPLIFT_ADDONS: [&str; 3] = ["gitc-uplift.addon64", "gitc-uplift.addon32", "gitc-uplift-helper64.exe"];
pub const UPLIFT_SHADERS: [&str; 2] = ["Uplift.fx", "UpliftMask.fx"];
// ClarkCheekyKent/CheekyFoveatedDLSS (GPL-3.0, vetted CLEAN 2026-12-13,
// _research/FOVEATED-VETTING.md). Pinned by tag and by the Standalone zip's
// SHA-256 (GitHub's own digest, recomputed at the vetting). The zip's suffix
// changed three times (-release, bare, -TEST-SIGNED), so it is found by its
// name prefix; a new tag is a new vetting, Defender scan included.
pub const FOVEATED_REPO: &str = "ClarkCheekyKent/CheekyFoveatedDLSS";
pub const FOVEATED_TAG: &str = "v0.7.0";
pub const FOVEATED_API: &str = "https://api.github.com/repos/ClarkCheekyKent/CheekyFoveatedDLSS/releases/tags/v0.7.0";
pub const FOVEATED_PREFIX: &str = "CheekyFoveatedDLSS-";
pub const FOVEATED_KIND: &str = "-Standalone";
pub const FOVEATED_ZIP: &str = "CheekyFoveatedDLSS-0.7.0-Standalone-TEST-SIGNED.zip";
pub const FOVEATED_SHA256: &str = "6a3594aef8727a0ba0fd731c4b8f084f619bbfca44938b6aa05e2cee0b242911";
// GitHub resolves this one by itself: the way in when the API is out of
// reach. The bytes are checked against the pin either way.
pub const FOVEATED_DOWNLOAD: &str =
    "https://github.com/ClarkCheekyKent/CheekyFoveatedDLSS/releases/download/v0.7.0/CheekyFoveatedDLSS-0.7.0-Standalone-TEST-SIGNED.zip";

/// (name, url) of the Standalone zip on the pinned release, or None. A
/// digest GitHub lists that is not the pinned one means the file was
/// replaced after the vetting: refused, never taken on trust.
pub fn foveated_asset(rel: &Value) -> PyResult<Option<(String, String)>> {
    if !rel.is_object() {
        return Ok(None);
    }
    let a = get_opt(rel, "assets")?;
    let list: Vec<Value> = match a {
        Value::Array(v) if truthy(a) => v.clone(),
        _ => Vec::new(),
    };
    let or_s = |v: &Value| if truthy(v) { str_of(v) } else { String::new() };
    for x in &list {
        if !x.is_object() {
            continue;
        }
        let name = or_s(get_opt(x, "name")?);
        let url = or_s(get_opt(x, "browser_download_url")?);
        let low = name.to_lowercase();
        if url.is_empty()
            || name.contains('/')
            || name.contains('\\')
            || !low.ends_with(".zip")
            || !low.starts_with(&FOVEATED_PREFIX.to_lowercase())
            || !low.contains(&FOVEATED_KIND.to_lowercase())
        {
            continue;
        }
        let dig = or_s(get_opt(x, "digest")?).to_lowercase();
        if let Some(sha) = dig.strip_prefix("sha256:") {
            if sha != FOVEATED_SHA256 {
                return Err(PyErr::new(
                    "RuntimeError",
                    format!(
                        "{name} on CheekyFoveatedDLSS {FOVEATED_TAG} is not the file that was vetted (GitHub lists \
another SHA-256 for it) - not installed."
                    ),
                ));
            }
        }
        return Ok(Some((name, url)));
    }
    Ok(None)
}
// The file name is load-bearing: the NGX snippet only creates the feature
// for a caller whose module path contains "nvngx.dll".
pub const UPSTREAM_ASSET: &str = "nvngx.dll.addon64";
// GitHub's plain redirect to the newest asset. Not an API call, so it still
// works when the 60-an-hour allowance is spent and nothing is cached yet.
pub const UPSTREAM_LATEST: &str = "https://github.com/matiasLombo/neural-upstream/releases/latest/download/nvngx.dll.addon64";
pub const STANDALONE_API: &str = "https://api.github.com/repos/kibblerz/DLSS5-Reshade-AIO/releases/latest";
// kibblerz's standalone add-on ships three loose assets. The plain nvngx.dll
// is its caller-identity bridge: without it beside the add-on nothing
// initialises ("required private runtime dependency missing" in its log).
pub const STANDALONE_ASSETS: [&str; 3] = ["standalone-dlssnr.addon64", "nvngx.dll", "DLSS5_AIO_Feed.fx"];
// From 2.1.0 the release is two laid-out archives instead of loose files;
// resolve_standalone() hands the 64-bit one back under this key and the
// installer extracts by file name.
pub const STANDALONE_ZIP: &str = "__zip64__";
pub const STANDALONE_ZIP_EXTRA: [&str; 1] = ["StandaloneBoundary.fx"];
pub const STANDALONE_REPO: &str = "kibblerz/DLSS5-Reshade-AIO";
// v2.1.0 - v2.2.0: "DLSS5-ReShade-AIO-v2.2.0-64-bit.zip". Only used when the
// API cannot be reached and the asset list has to be guessed from the tag.
pub const STANDALONE_ZIP_NAME: &str = "DLSS5-ReShade-AIO-{tag}-64-bit.zip";
pub const STANDALONE_LATEST: &str = "https://github.com/kibblerz/DLSS5-Reshade-AIO/releases/latest/download/";
// Vortigern's VORT shaders (MIT). vort_Motion.fx is the optical-flow provider
// the standalone add-on schedules for real motion vectors.
pub const VORT_ZIP: &str = "https://codeload.github.com/vortigern11/vort_Shaders/zip/refs/heads/main";
pub const VORT_ZIP_NAME: &str = "vort_Shaders-main.zip";
// lunks/dxvk-remix-plus-dlssnr: an RTX Remix runtime with the DLSS-NR stage
// built in, as a drop-in for any Remix game's .trex folder.
pub const REMIX_RUNTIME_API: &str = "https://api.github.com/repos/lunks/dxvk-remix-plus-dlssnr/releases/latest";
// d3d9.dll is the runtime itself; remix_nvngx.dll is the caller-identity
// bridge, and its name is load-bearing.
pub const REMIX_RUNTIME_ASSETS: [&str; 2] = ["d3d9.dll", "remix_nvngx.dll"];
pub const REMIX_RUNTIME_LATEST: &str = "https://github.com/lunks/dxvk-remix-plus-dlssnr/releases/latest/download/";
// 7-Zip's one-file console build, fetched only when neither 7-Zip nor
// Windows' tar.exe can open a .7z (#87, #93). Pinned by version and hash:
// it is unsigned, and it runs.
pub const SEVEN_ZR: ([&str; 1], &str) = (
    ["https://github.com/ip7z/7zip/releases/download/26.03/7zr.exe"],
    "ad4c82fadcbdf93c03b4fc440f300509c7d60c5c2f4d183e35d9d70d6957037d",
);

/// None = take the newest build from the mirror.
pub const RENODX_DEFAULT: Option<&str> = None;
/// The last renodx-dlss5 build the feeder's 0.7.0 release accepts.
pub const FEEDER_RENODX_PIN: &str = "4.55";
/// The last renodx-dlss5 build that works on OpenGL (4.70's fenced workset
/// pool never recycles under GL).
pub const OPENGL_RENODX_PIN: &str = "4.60";
/// NVIDIA driver 616.64 and 616.86 route NGX feature 18 into
/// nvngx_dlssnr.dll itself, and with renodx-dlss5 4.6/4.7 every evaluate
/// then faults inside D3D12Core.dll (DLSS5-Feeder #54).
pub const DRIVER_FAULT_MIN: &str = "616.64";
pub const DRIVER_FAULT_RENODX_PIN: &str = "4.55";
/// The first DLSS5-Feeder that reaches Direct3D 10.
pub const FEEDER_DX10_MIN: &str = "v0.13.1-beta.1";
/// The first DLSS5-Feeder that handles an HDR swapchain correctly.
pub const FEEDER_HDR_MIN: &str = "v0.15.1";

pub const RATE_LIMITED: &str = "GitHub is rate limiting this connection (60 anonymous API \
requests per hour). Wait an hour and try again, or use a VPN / \
different network. Downloads already in the cache still work.";

// 5xx and a request timeout: the server having a bad minute rather than an
// answer. Retried, and then explained - never shown as a traceback (#103).
pub const RETRY_CODES: [u16; 5] = [500, 502, 503, 504, 408];

// api.github.com is the one host that fails on its own (rate limited per
// address, and the name a filter or an inspecting antivirus tends to catch,
// #175). Which releases exist and what each one's assets are called are on
// github.com's own pages too.
pub const RELEASES_PAGE: &str = "https://github.com/{repo}/releases?page={page}";
pub const EXPANDED_ASSETS: &str = "https://github.com/{repo}/releases/expanded_assets/{tag}";
pub const RELEASE_PAGES_MAX: usize = 4;
// How many releases the list form fills in when it has to be built by hand.
pub const HTML_LIST_MAX: usize = 12;

pub const API_FRESH_SECONDS: f64 = 6.0 * 3600.0;
const LATEST_REDIRECT: &str = "GitHub's API could not be reached; this component came \
from its project's 'latest release' redirect, so the \
exact version is whatever that redirect points at, and \
it may be a test build.";

pub const RESHADE_TAGS_API: &str = "https://api.github.com/repos/crosire/reshade/tags?per_page=5";

// Longest prefix first: "dlssnr-310.8.0" and "dlssg-310.9.1" both start with
// "dlss", so the bare "dlss-" family has to be the last thing tried.
pub const RHI_FAMILIES: [(&str, &str); 5] = [
    ("renodx-dlss5", "renodx"),
    ("renodx-dlss-SF", "renodx_sf"),
    ("dlssnr", "dlssnr"),
    ("dlssg", "dlssg"),
    ("dlss-", "dlss"),
];
pub const RHI_HTML_PER_FAMILY: usize = 3;
// Builds the installer pins by name. A shortened list that leaves one of
// these out is worse than no list: pick() falls back to the newest, so
// "pinned to 4.55" would quietly install the build that faults. Kept
// whatever the cap says.
pub const RHI_HTML_REQUIRED_RENODX: [&str; 3] = [FEEDER_RENODX_PIN, OPENGL_RENODX_PIN, DRIVER_FAULT_RENODX_PIN];

pub const NVIDIA_DLSS_REPO: &str = "NVIDIA/DLSS";
pub const NVIDIA_DLSS_DIR: &str = "lib/Windows_x86_64/rel";
pub const NVIDIA_DLSS_FILES: [(&str, &str); 3] =
    [("dlss", "nvngx_dlss.dll"), ("dlssd", "nvngx_dlssd.dll"), ("dlssg", "nvngx_dlssg.dll")];

const PRE_WORDS: [&str; 5] = ["beta", "alpha", "-rc", "preview", "-pre"];

/// One build in rhi_catalog's lists.
#[derive(Clone, Debug)]
pub struct Entry {
    pub tag: String,
    pub label: String,
    pub url: Value,
    pub size: Value,
    pub key: Vec<i64>,
    /// NVIDIA's runtimes: not an archive, the file IS the download.
    pub raw: Option<String>,
}

impl Entry {
    pub fn to_json(&self) -> Value {
        let mut v = json!({"tag": self.tag, "label": self.label, "url": self.url, "size": self.size, "key": self.key});
        if let Some(r) = &self.raw {
            v["raw"] = json!(r);
        }
        v
    }
}

/// {family: [entry, ...]} in insertion order.
pub type Catalog = Vec<(String, Vec<Entry>)>;

fn cat_get<'a>(c: &'a Catalog, fam: &str) -> Option<&'a Vec<Entry>> {
    c.iter().find(|(f, _)| f == fam).map(|(_, v)| v)
}

fn cat_set(c: &mut Catalog, fam: &str, v: Vec<Entry>) {
    match c.iter_mut().find(|(f, _)| f == fam) {
        Some(slot) => slot.1 = v,
        None => c.push((fam.to_string(), v)),
    }
}

pub fn catalog_json(c: &Catalog) -> Value {
    Value::Array(
        c.iter().map(|(f, v)| json!([f, v.iter().map(Entry::to_json).collect::<Vec<_>>()])).collect(),
    )
}

fn re(cell: &'static OnceLock<Regex>, pat: &str) -> &'static Regex {
    cell.get_or_init(|| Regex::new(pat).unwrap())
}

fn reshade_setup_re() -> &'static Regex {
    static R: OnceLock<Regex> = OnceLock::new();
    re(&R, r"/downloads/ReShade_Setup_([\d.]+)_Addon\.exe")
}

fn uplift_zip_re() -> &'static Regex {
    static R: OnceLock<Regex> = OnceLock::new();
    re(&R, r"(?i)^GITC-Uplift-v?(\d[\w.\-]*)\.zip\n?$")
}

fn release_url_re() -> &'static Regex {
    static R: OnceLock<Regex> = OnceLock::new();
    re(&R, r"^https://api\.github\.com/repos/([^/]+/[^/]+)/releases(?:/(latest)|/tags/([^/?#]+))?(?:\?|\n?$)")
}

fn ua() -> Vec<(String, String)> {
    UA.iter().map(|(k, v)| (k.to_string(), v.to_string())).collect()
}

/// str.split() with no argument
fn split_ws(s: &str) -> Vec<&str> {
    s.split(dlss5_core::py::isspace).filter(|x| !x.is_empty()).collect()
}

/// _is_prerelease: a test build by GitHub's flag, or by its own name.
///
/// The flag is the publisher's to set and the feeder's author does not set
/// it on his betas (#325, #348), so the tag decides as well. This is the
/// same rule release_tags_html applies to the pages, which is what keeps
/// the API path and the github.com path answering the same build.
pub fn is_prerelease(rel: &Value) -> PyResult<bool> {
    let t = get(rel, "tag_name", &Value::String(String::new()))?.clone();
    let low = if truthy(&t) { str_of(&t) } else { String::new() }.to_lowercase();
    let flag = get_opt(rel, "prerelease")?;
    Ok(truthy(flag) || PRE_WORDS.iter().any(|w| low.contains(w)))
}

/// _is_prerelease({"tag_name": tag}): the name alone decides.
pub fn tag_is_prerelease(tag: &str) -> bool {
    name_is_pre(tag)
}

fn name_is_pre(tag: &str) -> bool {
    let low = tag.to_lowercase();
    PRE_WORDS.iter().any(|w| low.contains(w))
}

/// 'v0.9.0-beta.1' -> (0, 9, 0, 0, 1): sortable, betas below the release.
pub fn feeder_key(tag: Option<&str>) -> Vec<i64> {
    let t = tag.unwrap_or("");
    let nums = pyval::ints_in(t);
    let mut base: Vec<i64> = nums.iter().take(3).copied().collect();
    while base.len() < 3 {
        base.push(0);
    }
    if t.to_lowercase().contains("beta") {
        base.push(0);
        base.push(if nums.len() > 3 { nums[3] } else { 0 });
    } else {
        base.push(1);
        base.push(0);
    }
    base
}

/// Which renodx-dlss5 build a given feeder release accepts. None means
/// "the newest is fine". Anything below 0.8.0-beta.3 is pinned to 4.55 -
/// the mismatch behind CreateFeature 0xC0000005 crashes.
pub fn renodx_for_feeder(feeder_tag: Option<&str>) -> Option<&'static str> {
    if feeder_key(feeder_tag) < feeder_key(Some("v0.8.0-beta.3")) {
        Some(FEEDER_RENODX_PIN)
    } else {
        None
    }
}

/// 'dlss-310.8.0' -> (310, 8, 0), a sortable key.
pub fn ver_key(tag: &str, prefix: &str) -> Vec<i64> {
    let raw: String = tag.chars().skip(prefix.chars().count()).collect();
    let raw = raw.trim_start_matches('-');
    let nums = pyval::ints_in(raw);
    if nums.is_empty() {
        vec![0]
    } else {
        nums
    }
}

/// The SHA-256 SHA256SUMS.txt gives for `name`, or "".
pub fn uplift_sum(sums_text: Option<&str>, name: &str) -> String {
    static HEX: OnceLock<Regex> = OnceLock::new();
    let hex = re(&HEX, r"^[0-9a-fA-F]{64}$");
    for line in dlss5_core::py::splitlines(sums_text.unwrap_or("")) {
        let parts = split_ws(dlss5_core::py::strip(line));
        if parts.len() >= 2 {
            let last = parts[parts.len() - 1].trim_start_matches('*');
            let base = last.rsplit('/').next().unwrap_or("");
            if base == name && hex.is_match(parts[0]) {
                return parts[0].to_lowercase();
            }
        }
    }
    String::new()
}

/// Pick the entry whose label/tag matches `want`, else the newest. An
/// empty list is a build list that could not be read, not a programming
/// error: say so, rather than raising IndexError into the install.
pub fn pick<'a>(entries: &'a [Entry], want: Option<&str>) -> PyResult<&'a Entry> {
    if entries.is_empty() {
        return Err(PyErr::new(
            "Unavailable",
            "The build list came back empty - GitHub could not be reached \
and nothing is cached yet. Try again in a few minutes.",
        ));
    }
    if let Some(w) = want.filter(|w| !w.is_empty()) {
        if let Some(e) = entries.iter().find(|e| e.label == w || e.tag == w) {
            return Ok(e);
        }
    }
    Ok(&entries[0])
}

fn mtime_age(p: &Path) -> std::io::Result<f64> {
    let m = fs::metadata(p)?.modified()?;
    let now = SystemTime::now();
    Ok(match now.duration_since(m) {
        Ok(d) => d.as_secs_f64(),
        Err(e) => -e.duration().as_secs_f64(),
    })
}

use dlss5_core::py::os::{read_text_py as read_text, write_text_py as write_text};

impl Net {
    fn head(&self, url: &str, timeout: f64) -> PyResult<Box<dyn crate::fetch::Response>> {
        self.fetch.urlopen(&Request::new("HEAD", url, &ua(), timeout)?)
    }

    /// The newest release's tag, without spending an API request.
    ///
    /// `github.com/<repo>/releases/latest` is a redirect to the tag's own
    /// page, and a redirect is not the API: it still answers when the 60
    /// anonymous API requests an hour are gone. None when even that fails.
    pub fn latest_tag(&self, repo: &str) -> Option<String> {
        let url = format!("https://github.com/{repo}/releases/latest");
        let fin = self.head(&url, 30.0).ok()?.geturl();
        let t = fin.trim_end_matches('/');
        let (_, tag) = t.rsplit_once("/tag/")?;
        (!tag.is_empty()).then(|| tag.to_string())
    }

    /// Does this download answer? One HEAD, no body, never raises.
    pub fn url_exists(&self, url: &str) -> bool {
        match self.head(url, 30.0) {
            Ok(r) => (200..400).contains(&r.status()),
            Err(_) => false,
        }
    }

    /// One HTML page, or "" - a fallback never raises on its way to failing.
    pub fn page(&self, url: &str) -> String {
        match Request::new("GET", url, &ua(), 30.0).and_then(|q| self.fetch.urlopen(&q)).and_then(|mut r| r.read_all()) {
            Ok(b) => dlss5_core::py::text::decode_replace(&b),
            Err(_) => String::new(),
        }
    }

    /// [(tag, is_prerelease)] newest first, from github.com, with no API
    /// call. The pre-release flag is read off the tag's own name rather
    /// than the page's badge, whose markup sits before some titles and
    /// after others.
    pub fn release_tags_html(&self, repo: &str, pages: i64) -> Vec<(String, bool)> {
        let mut out = Vec::new();
        let mut seen = std::collections::HashSet::new();
        // Anchored to this repo: a link in a release body to some other
        // project's release would otherwise come back as a tag of this one.
        let pat = Regex::new(&format!(r#"/{}/releases/tag/([^"?#]+)""#, regex::escape(repo))).unwrap();
        for page in 1..=pages.max(1) {
            let html = self.page(&RELEASES_PAGE.replace("{repo}", repo).replace("{page}", &page.to_string()));
            if html.is_empty() {
                break;
            }
            let mut found = 0;
            for c in pat.captures_iter(&html) {
                let tag = dlss5_core::py::text::unquote(&c[1]);
                if !seen.insert(tag.clone()) {
                    continue;
                }
                found += 1;
                let pre = name_is_pre(&tag);
                out.push((tag, pre));
            }
            if found == 0 {
                break;
            }
        }
        out
    }

    /// {filename: download url} for one release, with no API call.
    pub fn release_assets_html(&self, repo: &str, tag: &str) -> Vec<(String, String)> {
        let html = self.page(&EXPANDED_ASSETS.replace("{repo}", repo).replace("{tag}", tag));
        let pat = Regex::new(&format!(r#""(/{}/releases/download/[^"]+)""#, regex::escape(repo))).unwrap();
        let mut out: Vec<(String, String)> = Vec::new();
        for c in pat.captures_iter(&html) {
            let href = &c[1];
            let name = dlss5_core::py::text::unquote(href.rsplit('/').next().unwrap_or(""));
            if !out.iter().any(|(n, _)| *n == name) {
                out.push((name, format!("https://github.com{href}")));
            }
        }
        out
    }

    /// What the GitHub releases API would have answered, or None - built
    /// out of github.com's own pages so that a rate limited, blocked or
    /// intercepted api.github.com (#175) does not take every component
    /// with it. The shape is the API's.
    pub fn release_json_html(&self, url: &str) -> PyResult<Option<Value>> {
        let Some(m) = release_url_re().captures(url) else { return Ok(None) };
        let repo = m.get(1).unwrap().as_str().to_string();
        let latest = m.get(2).is_some();
        let tag = m.get(3).map(|x| x.as_str().to_string());
        let one = |t: &str| -> Value {
            let assets = self.release_assets_html(&repo, t);
            json!({
                "tag_name": t,
                "draft": false,
                "prerelease": name_is_pre(t),
                "assets": assets.iter().map(|(n, u)| json!({
                    "name": n, "browser_download_url": u, "size": 0, "download_count": 0
                })).collect::<Vec<_>>(),
            })
        };
        let has = |v: &Value| v["assets"].as_array().map(|a| !a.is_empty()).unwrap_or(false);
        if let Some(t) = tag {
            let got = one(&t);
            return Ok(has(&got).then_some(got));
        }
        if latest {
            let Some(t) = self.latest_tag(&repo) else { return Ok(None) };
            let got = one(&t);
            return Ok(has(&got).then_some(got));
        }
        // The list form. Pages are read only until enough releases are filled in.
        let mut out = Vec::new();
        for (t, _) in self.release_tags_html(&repo, 2).into_iter().take(HTML_LIST_MAX) {
            let got = one(&t);
            if has(&got) {
                out.push(got);
            }
        }
        Ok((!out.is_empty()).then_some(Value::Array(out)))
    }

    /// One small read (a release listing, reshade.me's page). A timeout, a
    /// dropped connection or a 5xx is retried with a pause; any other HTTP
    /// error is the answer and is raised as it is.
    pub fn get(&self, url: &str, timeout: f64, attempts: i64) -> PyResult<Vec<u8>> {
        self.get_with(url, timeout, attempts, false)
    }

    /// get(), with a 5xx answered as its HTTPError (body kept) instead of
    /// retried and raised as Unavailable (sources-reshade).
    pub fn get_keep_5xx(&self, url: &str, timeout: f64, attempts: i64) -> PyResult<Vec<u8>> {
        self.get_with(url, timeout, attempts, true)
    }

    fn get_with(&self, url: &str, timeout: f64, attempts: i64, keep_5xx: bool) -> PyResult<Vec<u8>> {
        let req = Request::new("GET", url, &ua(), timeout)?;
        let mut last: Option<PyErr> = None;
        for attempt in 0..attempts.max(0) {
            let e = match self.fetch.urlopen(&req).and_then(|mut r| r.read_all()) {
                Ok(b) => return Ok(b),
                Err(e) => e,
            };
            if e.isa("HTTPError") {
                let code = e.code.unwrap_or(0);
                if (code == 403 || code == 429) && url.contains("api.github.com") {
                    return Err(PyErr::new("RateLimited", RATE_LIMITED).from(e));
                }
                if RETRY_CODES.contains(&code) && keep_5xx {
                    return Err(e);
                }
                if RETRY_CODES.contains(&code) {
                    last = Some(e.clone());
                    if attempt < attempts - 1 {
                        self.fetch.sleep(2.0 * (attempt + 1) as f64);
                        continue;
                    }
                    let host = if url.contains('/') { net::nth_slash(url, 2)? } else { url.to_string() };
                    return Err(PyErr::new(
                        "Unavailable",
                        format!(
                            "{host} is not answering right now (HTTP {code}). \
That is the server this list is published on, not your \
connection and not this tool - it was asked \
{attempts} times. Wait a few minutes and try again; \
anything already downloaded is cached and will not be \
fetched twice."
                        ),
                    )
                    .from(e));
                }
                return Err(e);
            }
            // HTTPException: the body dropped after the headers (IncompleteRead)
            if e.isa("URLError") || e.isa("TimeoutError") || e.isa("OSError") || e.isa("HTTPException") {
                last = Some(e.clone());
                if attempt == attempts - 1 {
                    let h = net::nth_slash(url, 2)?;
                    if let Some(u) = net::untrusted(&h, &e.msg) {
                        return Err(u.from(e));
                    }
                    // The same answers net.download gives (#434, #438).
                    if let Some(u) = net::unreachable(&h, &e) {
                        return Err(u.from(e));
                    }
                    return Err(e);
                }
                self.fetch.sleep(2.0 * (attempt + 1) as f64);
                continue;
            }
            return Err(e);
        }
        Err(last.unwrap_or_else(|| PyErr::new("RuntimeError", url)))
    }

    /// FIXED (sources-cache): a cache file that is not UTF-8 or nests too
    /// deep is a corrupt cache like any other - refetched, never a fallback.
    /// core/ caught only OSError/JSONDecodeError, so UnicodeDecodeError /
    /// RecursionError came out of every resolver until the file was deleted.
    pub fn cache_path(&self, url: &str) -> PathBuf {
        use sha2::Digest;
        let h: String = sha2::Sha256::digest(url.as_bytes()).iter().map(|b| format!("{b:02x}")).collect();
        self.api_cache.join(format!("{}.json", &h[..32]))
    }

    /// Whatever is in the cache for this URL, of any age, or None. For the
    /// preview, which promises not to make a single request.
    pub fn cached_json(&self, url: &str) -> PyResult<Option<Value>> {
        match read_text(&self.cache_path(url)) {
            Ok(t) => match dlss5_core::py::json::loads_value(&t) {
                Ok(v) => Ok(Some(v)),
                Err(e) if bad_cache(&e) => Ok(None),
                Err(e) => Err(e),
            },
            Err(e) if bad_cache(&e) => Ok(None),
            Err(e) => Err(e),
        }
    }

    fn read_cache(&self, p: &Path) -> PyResult<Value> {
        dlss5_core::py::json::loads_value(&read_text(p)?)
    }

    /// Fetch JSON, backed by an on-disk cache. GitHub allows 60 anonymous
    /// API calls an hour per address; being unable to install anything
    /// because of it is unacceptable - so a fresh copy is used without a
    /// request, and a stale one of any age when the live call fails.
    pub fn json(&self, url: &str) -> PyResult<Value> {
        let p = self.cache_path(url);
        match mtime_age(&p) {
            Ok(age) if age < API_FRESH_SECONDS => match self.read_cache(&p) {
                Ok(v) => return Ok(v),
                Err(e) if bad_cache(&e) => {}
                Err(e) => return Err(e),
            },
            _ => {}
        }
        let live = self.get(url, 60.0, 3).and_then(|b| dlss5_core::py::text::decode_utf8(&b)).and_then(|raw| {
            let data = dlss5_core::py::json::loads_value(&raw)?;
            if dlss5_core::py::fs::mkdirs(&self.api_cache.to_string_lossy()).is_ok() {
                let _ = write_text(&p, &raw);
            }
            Ok(data)
        });
        let original = match live {
            Ok(v) => return Ok(v),
            Err(e) => e,
        };
        let data = match self.read_cache(&p) {
            Ok(v) => v,
            // Nothing cached to fall back to: report why the LIVE call
            // failed, not the missing cache file.
            Err(e) if bad_cache(&e) => return Err(original),
            Err(e) => return Err(e),
        };
        let age_h = match mtime_age(&p) {
            Ok(a) => (a / 3600.0) as i64,
            Err(_) => return Err(original),
        };
        self.set_fallback(Some(format!(
            "GitHub could not be reached (rate limit or no \
connection); using the version list cached {age_h}h ago."
        )));
        Ok(data)
    }

    /// _json, and github.com's pages when the API cannot be reached at all.
    /// Not used by rhi_catalog, whose list has to be long enough to still
    /// contain the builds the installer pins by name.
    pub fn json_or_html(&self, url: &str) -> PyResult<Value> {
        match self.json(url) {
            Ok(v) => Ok(v),
            Err(e) => match self.release_json_html(url)? {
                None => Err(e),
                Some(d) => {
                    self.set_fallback(Some(
                        "GitHub's API could not be reached; this release \
was read from github.com's release pages instead."
                            .into(),
                    ));
                    Ok(d)
                }
            },
        }
    }

    /// (version, url) of the latest ReShade add-on installer.
    ///
    /// reshade.me first, then the release tag on GitHub (crosire/reshade
    /// publishes tags, not release assets - but the exe's URL follows the
    /// version), then the newest setup already in the cache.
    pub fn resolve_reshade(&self) -> PyResult<(String, String)> {
        let mut errors: Vec<String> = Vec::new();
        for attempt in 0..3 {
            // FIXED (sources-reshade): one request per pass and a 5xx comes
            // back as the HTTPError with its body. core/'s _get retried the
            // 5xx itself and raised Unavailable, so the page reshade.me
            // sends with its 500s was never read, in up to 9 requests.
            let html = match self.get_keep_5xx(RESHADE_HOME, 60.0, 1) {
                Ok(b) => dlss5_core::py::text::decode_replace(&b),
                Err(e) if e.isa("HTTPError") => {
                    errors.push(format!("reshade.me: HTTP {}", e.code.unwrap_or(0)));
                    dlss5_core::py::text::decode_replace(&e.body)
                }
                Err(e) => {
                    errors.push(format!("reshade.me: {e}"));
                    String::new()
                }
            };
            if let Some(m) = reshade_setup_re().captures(&html) {
                return Ok((m[1].to_string(), format!("{RESHADE_HOME}{}", &m[0])));
            }
            self.fetch.sleep(0.5 * (attempt + 1) as f64);
        }
        let tags = (|| -> PyResult<Option<(String, String)>> {
            static VTAG: OnceLock<Regex> = OnceLock::new();
            let vtag = re(&VTAG, r"^v\d+(\.\d+)+$");
            let tags = self.json(RESHADE_TAGS_API)?;
            if let Value::Array(a) = &tags {
                for t in a {
                    let name = str_of(get(t, "name", &Value::String(String::new()))?);
                    if vtag.is_match(&name) {
                        let v: String = name.chars().skip(1).collect();
                        return Ok(Some((v.clone(), reshade_url(&v))));
                    }
                }
            }
            Ok(None)
        })();
        match tags {
            Ok(Some(x)) => return Ok(x),
            Ok(None) => errors.push("GitHub: no version tag on crosire/reshade".into()),
            Err(e) => errors.push(format!("GitHub tags: {e}")),
        }
        let cached = (|| -> PyResult<Option<String>> {
            let dir = self.cache_dir()?;
            let found = pypath::glob(&dir, "ReShade_Setup_*_Addon.exe");
            let mut keys = Vec::new();
            for p in &found {
                let n = dlss5_core::py::name(p);
                let part = n.split('_').nth(2).unwrap_or("").to_string();
                let mut k = Vec::new();
                for x in part.split('.') {
                    k.push(Value::from(pyval::int_i64(x)?));
                }
                keys.push(Value::Array(k));
            }
            let sorted = pyval::sort_by_keys(found, keys, false)?;
            Ok(sorted.last().map(|p| dlss5_core::py::name(p).split('_').nth(2).unwrap_or("").to_string()))
        })();
        match cached {
            Ok(Some(ver)) => return Ok((ver.clone(), reshade_url(&ver))),
            Ok(None) => {}
            Err(e) => errors.push(format!("cache: {e}")),
        }
        Err(PyErr::new("RuntimeError", format!("Could not find the ReShade add-on installer: {}", errors.join("; "))))
    }

    /// Every feeder release GitHub lists, newest first: (tag, is_prerelease).
    pub fn feeder_releases(&self) -> PyResult<Vec<(Value, bool)>> {
        let rels = match self.json(FEEDER_LIST_API) {
            Ok(r) => r,
            Err(_) => {
                // The dropdown is not worth failing an install for:
                // github.com's own release page lists the same tags (#175).
                return Ok(self
                    .release_tags_html(FEEDER_REPO, 2)
                    .into_iter()
                    .take(15)
                    .map(|(t, p)| (Value::String(t), p))
                    .collect());
            }
        };
        let Value::Array(rels) = rels else { return Ok(Vec::new()) };
        // _is_prerelease, not the flag alone: the dropdown and "newest
        // release" have to call the same builds test builds.
        let mut out = Vec::new();
        for r in &rels {
            if !truthy(get_opt(r, "draft")?) && truthy(get_opt(r, "tag_name")?) {
                let t = get(r, "tag_name", &Value::String("?".into()))?.clone();
                out.push((t, is_prerelease(r)?));
            }
        }
        Ok(out)
    }

    fn non_draft(rels: &Value) -> PyResult<Vec<Value>> {
        let Value::Array(a) = rels else { return Ok(Vec::new()) };
        let mut out = Vec::new();
        for r in a {
            if !truthy(get_opt(r, "draft")?) {
                out.push(r.clone());
            }
        }
        Ok(out)
    }

    /// DLSS5-Feeder release: (tag, {filename: download_url}).
    ///
    /// `tag` pins one exact release. Otherwise `prerelease` takes the
    /// newest build of any kind, and the default is the newest release
    /// that is not a test build - by GitHub's flag or by the tag's own
    /// name, because upstream publishes its betas with that flag off.
    pub fn resolve_feeder(&self, prerelease: bool, tag: &str) -> PyResult<(Value, PyDict)> {
        enum Got {
            Rel(Value),
            Done(String, PyDict),
        }
        let attempt = (|| -> PyResult<Got> {
            if !tag.is_empty() {
                let rels = self.json(FEEDER_LIST_API)?;
                let mut rel = None;
                if let Value::Array(a) = &rels {
                    for r in a {
                        if pyval::eq(get_opt(r, "tag_name")?, &Value::String(tag.into())) {
                            rel = Some(r.clone());
                            break;
                        }
                    }
                }
                return rel.map(Got::Rel).ok_or_else(|| PyErr::new("_NoSuchTag", tag));
            }
            if prerelease {
                let rels = Self::non_draft(&self.json(FEEDER_LIST_API)?)?;
                return Ok(Got::Rel(match rels.into_iter().next() {
                    Some(r) => r,
                    None => self.json(FEEDER_API)?,
                }));
            }
            // "Newest release" has to mean the same build on both paths,
            // and GitHub's /latest is not it: since September the feeder's
            // betas are published with prerelease=false, so /latest
            // answered 1.16.0-beta.x while the github.com fallback answered
            // v0.15.1 (#325, #348). A test build is named as one.
            let rels = Self::non_draft(&self.json(FEEDER_LIST_API)?)?;
            for r in &rels {
                if !is_prerelease(r)? {
                    return Ok(Got::Rel(r.clone()));
                }
            }
            // Nothing but test builds in the newest 15: /latest here would
            // hand back the very build this branch exists to step over, so
            // walk the release pages instead.
            let (want, assets) = self.feeder_html(false, "");
            if !assets.is_empty() {
                self.set_fallback(Some(
                    "The newest releases on GitHub's API \
were all test builds; the feeder \
release was read from github.com's \
release pages instead."
                        .into(),
                ));
                return Ok(Got::Done(want, PyDict::from_str_map(&assets)));
            }
            Ok(Got::Rel(self.json(FEEDER_API)?))
        })();
        let rel = match attempt {
            Ok(Got::Rel(r)) => r,
            Ok(Got::Done(w, a)) => return Ok((Value::String(w), a)),
            Err(e) if e.cls == "_NoSuchTag" => {
                return Err(PyErr::new(
                    "RuntimeError",
                    format!(
                        "DLSS5-Feeder release {tag} is not on GitHub's \
release list (the newest 15 are checked)."
                    ),
                ))
            }
            Err(e) => {
                // The API is the only host that fails on its own - rate
                // limited, or answered by a filter (#175). github.com lists
                // the same releases and the same assets.
                let (want, assets) = self.feeder_html(prerelease, tag);
                if assets.is_empty() {
                    return Err(e);
                }
                self.set_fallback(Some(
                    "GitHub's API could not be reached; the feeder \
release was read from github.com's release pages \
instead."
                        .into(),
                ));
                return Ok((Value::String(want), PyDict::from_str_map(&assets)));
            }
        };
        let assets = asset_map(&rel)?;
        let got = get(&rel, "tag_name", &Value::String("?".into()))?.clone();
        if tag.is_empty() && !prerelease && is_prerelease(&json!({ "tag_name": got }))? {
            // Every source there is has been asked and all of them answered
            // with a test build. Installing one is better than nothing, and
            // saying so is better than letting the settings claim this is
            // the release line.
            self.set_fallback(Some(format!(
                "Every recent DLSS5-Feeder release is a test \
build; {} was installed. Pick an exact \
version under 'feeder build' to change that.",
                str_of(&got)
            )));
        }
        Ok((got, assets))
    }

    /// The same answer as resolve_feeder, off github.com's pages.
    pub fn feeder_html(&self, prerelease: bool, tag: &str) -> (String, Vec<(String, String)>) {
        let tags = self.release_tags_html(FEEDER_REPO, 2);
        let want = if !tag.is_empty() {
            if tags.iter().any(|(t, _)| t == tag) {
                tag.to_string()
            } else {
                String::new()
            }
        } else if prerelease {
            tags.first().map(|(t, _)| t.clone()).unwrap_or_default()
        } else {
            // The tag's own name: the /latest redirect follows the same
            // flag the API does, so it is the answer only when the page
            // walk itself came back empty.
            let w = tags.iter().find(|(_, p)| !p).map(|(t, _)| t.clone()).unwrap_or_default();
            if w.is_empty() && tags.is_empty() {
                self.latest_tag(FEEDER_REPO).unwrap_or_default()
            } else {
                w
            }
        };
        if want.is_empty() {
            return (String::new(), Vec::new());
        }
        let assets = self.release_assets_html(FEEDER_REPO, &want);
        (want, assets)
    }

    /// Latest dlss5-bridge release: (tag, addon download url).
    pub fn resolve_bridge(&self) -> PyResult<(Value, Value)> {
        let rel = self.json_or_html(BRIDGE_API)?;
        for a in iter(get(&rel, "assets", &Value::Array(vec![]))?)? {
            let n = as_str(index(&a, "name")?, "lower")?;
            if n.to_lowercase().ends_with(".addon64") {
                let t = get(&rel, "tag_name", &Value::String("?".into()))?.clone();
                return Ok((t, index(&a, "browser_download_url")?.clone()));
            }
        }
        Err(PyErr::new("RuntimeError", "The dlss5-bridge release has no .addon64 asset."))
    }

    /// Latest neural-upstream release: (tag, addon download url). Falls
    /// back to the "latest" redirect when the API is out of reach and
    /// nothing is cached.
    pub fn resolve_upstream(&self) -> PyResult<(Value, Value)> {
        let rel = match self.json(UPSTREAM_API) {
            Ok(r) => r,
            Err(_) => {
                self.set_fallback(Some(LATEST_REDIRECT.into()));
                return Ok((json!("latest"), json!(UPSTREAM_LATEST)));
            }
        };
        for a in iter(get(&rel, "assets", &Value::Array(vec![]))?)? {
            let n = as_str(index(&a, "name")?, "lower")?;
            if n.to_lowercase() == UPSTREAM_ASSET {
                let t = get(&rel, "tag_name", &Value::String("?".into()))?.clone();
                return Ok((t, index(&a, "browser_download_url")?.clone()));
            }
        }
        Err(PyErr::new("RuntimeError", format!("The neural-upstream release has no {UPSTREAM_ASSET} asset.")))
    }

    /// (tag, zip url, SHA256SUMS url or "") of the newest GITC-Uplift
    /// release, by asset name pattern over the release list, newest first.
    /// With the API out of reach, the newest zip already in the cache.
    /// (tag, zip name, url) of the pinned CheekyFoveatedDLSS Standalone
    /// zip: the release by its tag, else the fixed download URL.
    pub fn resolve_foveated(&self) -> PyResult<(String, String, String)> {
        let rel = self.json(FOVEATED_API).unwrap_or(Value::Null);
        if let Some((name, url)) = foveated_asset(&rel)? {
            return Ok((FOVEATED_TAG.into(), name, url));
        }
        Ok((FOVEATED_TAG.into(), FOVEATED_ZIP.into(), FOVEATED_DOWNLOAD.into()))
    }

    pub fn resolve_uplift(&self) -> PyResult<(String, Value, Value)> {
        let mut errors: Vec<String> = Vec::new();
        let api = (|| -> PyResult<Option<(String, Value, Value)>> {
            let rels = self.json(UPLIFT_API)?;
            let mut keep = Vec::new();
            if let Value::Array(a) = &rels {
                for r in a {
                    if r.is_object() && !truthy(get_opt(r, "draft")?) && !truthy(get_opt(r, "prerelease")?) {
                        keep.push(r.clone());
                    }
                }
            }
            let mut keys = Vec::new();
            for r in &keep {
                let v = get_opt(r, "published_at")?;
                keys.push(if truthy(v) { v.clone() } else { json!("") });
            }
            let rels = pyval::sort_by_keys(keep, keys, true)?;
            for r in &rels {
                let a = get_opt(r, "assets")?;
                let list = if truthy(a) { iter(a)? } else { Vec::new() };
                let mut assets = PyDict::new();
                for x in &list {
                    if x.is_object() {
                        let n = str_of(get(x, "name", &json!(""))?);
                        let u = get(x, "browser_download_url", &json!(""))?.clone();
                        assets.set(json!(n), u)?;
                    }
                }
                let zips: Vec<String> = assets
                    .0
                    .iter()
                    .filter_map(|(k, v)| {
                        let k = k.as_str()?;
                        (uplift_zip_re().is_match(k) && truthy(v)).then(|| k.to_string())
                    })
                    .collect();
                if let Some(z) = zips.first() {
                    let t = get_opt(r, "tag_name")?;
                    let tag = if truthy(t) { str_of(t) } else { "?".into() };
                    let sums = assets.get(UPLIFT_SUMS).cloned().unwrap_or(json!(""));
                    let sums = if truthy(&sums) { sums } else { json!("") };
                    return Ok(Some((tag, assets.get(z).cloned().unwrap(), sums)));
                }
            }
            Ok(None)
        })();
        match api {
            Ok(Some(x)) => return Ok(x),
            Ok(None) => errors.push("no release carries a GITC-Uplift-<version>.zip".into()),
            Err(e) => errors.push(format!("GitHub: {e}")),
        }
        let cached = (|| -> PyResult<Option<(String, Value, Value)>> {
            let dir = self.cache_dir()?;
            let found: Vec<PathBuf> = pypath::glob(&dir, "GITC-Uplift-*.zip")
                .into_iter()
                .filter(|p| uplift_zip_re().is_match(&dlss5_core::py::name(p)))
                .collect();
            let mut keys = Vec::new();
            for p in &found {
                let m = fs::metadata(p).and_then(|m| m.modified()).map_err(|e| PyErr::io(&e, Some(p)))?;
                let secs = match m.duration_since(SystemTime::UNIX_EPOCH) {
                    Ok(d) => d.as_secs_f64(),
                    Err(e) => -e.duration().as_secs_f64(),
                };
                keys.push(json!(secs));
            }
            let sorted = pyval::sort_by_keys(found, keys, false)?;
            let Some(last) = sorted.last() else { return Ok(None) };
            let n = dlss5_core::py::name(last);
            let caps = uplift_zip_re().captures(&n).unwrap();
            let uri = pypath::as_uri(&last.to_string_lossy())?;
            Ok(Some((format!("v{}", &caps[1]), json!(uri), json!(""))))
        })();
        match cached {
            Ok(Some(x)) => return Ok(x),
            Ok(None) => {}
            Err(e) => errors.push(format!("cache: {e}")),
        }
        Err(PyErr::new("RuntimeError", format!("Could not find a GITC-Uplift release: {}", errors.join("; "))))
    }

    /// Latest DLSS5-Reshade-AIO release: (tag, {filename: url}). With the
    /// API out of reach and nothing cached, GitHub's "latest" download
    /// redirect still resolves each asset by name.
    pub fn resolve_standalone(&self) -> PyResult<(Value, PyDict)> {
        let mut urls = PyDict::new();
        urls.set(json!(VORT_ZIP_NAME), json!(VORT_ZIP))?;
        let rel = match self.json(STANDALONE_API) {
            Ok(r) => r,
            Err(_) => {
                self.set_fallback(Some(LATEST_REDIRECT.into()));
                // From 2.2.0 the loose files are gone from the release: the
                // three names below now answer 404, so the old fallback
                // failed the install for exactly the rate-limited people.
                // The archive's name carries the tag, and the tag comes out
                // of a redirect rather than the API.
                if let Some(tag) = self.latest_tag(STANDALONE_REPO) {
                    let guess = format!(
                        "https://github.com/{STANDALONE_REPO}/releases/download/{tag}/{}",
                        STANDALONE_ZIP_NAME.replace("{tag}", &tag)
                    );
                    // The archive's name is a guess - the publisher has
                    // renamed things before. Ask before committing the
                    // install to it.
                    if self.url_exists(&guess) {
                        urls.set(json!(STANDALONE_ZIP), json!(guess))?;
                        return Ok((json!(tag), urls));
                    }
                }
                // Older releases still carry the loose files.
                for name in STANDALONE_ASSETS {
                    urls.set(json!(name), json!(format!("{STANDALONE_LATEST}{name}")))?;
                }
                return Ok((json!("latest"), urls));
            }
        };
        let assets = asset_map(&rel)?;
        let missing: Vec<&str> = STANDALONE_ASSETS.iter().copied().filter(|n| !assets.contains(n)).collect();
        if !missing.is_empty() {
            let mut zip64 = None;
            for (n, u) in &assets.0 {
                if as_str(n, "lower")?.to_lowercase().ends_with("-64-bit.zip") {
                    zip64 = Some(u.clone());
                    break;
                }
            }
            if let Some(z) = zip64 {
                urls.set(json!(STANDALONE_ZIP), z)?;
                return Ok((get(&rel, "tag_name", &json!("?"))?.clone(), urls));
            }
            return Err(PyErr::new(
                "RuntimeError",
                format!(
                    "The DLSS5-Reshade-AIO release is missing {} and has no 64-bit archive.",
                    missing.join(", ")
                ),
            ));
        }
        for name in STANDALONE_ASSETS {
            urls.set(json!(name), assets.get(name).cloned().unwrap())?;
        }
        Ok((get(&rel, "tag_name", &json!("?"))?.clone(), urls))
    }

    /// Latest dxvk-remix-plus-dlssnr release: (tag, {filename: url}).
    pub fn resolve_remix_runtime(&self) -> PyResult<(Value, PyDict)> {
        let rel = match self.json(REMIX_RUNTIME_API) {
            Ok(r) => r,
            Err(_) => {
                self.set_fallback(Some(LATEST_REDIRECT.into()));
                let mut d = PyDict::new();
                for n in REMIX_RUNTIME_ASSETS {
                    d.set(json!(n), json!(format!("{REMIX_RUNTIME_LATEST}{n}")))?;
                }
                return Ok((json!("latest"), d));
            }
        };
        let assets = asset_map(&rel)?;
        let missing: Vec<&str> = REMIX_RUNTIME_ASSETS.iter().copied().filter(|n| !assets.contains(n)).collect();
        if !missing.is_empty() {
            return Err(PyErr::new(
                "RuntimeError",
                format!("The dxvk-remix-plus-dlssnr release is missing {}.", missing.join(", ")),
            ));
        }
        let mut d = PyDict::new();
        for n in REMIX_RUNTIME_ASSETS {
            d.set(json!(n), assets.get(n).cloned().unwrap())?;
        }
        Ok((get(&rel, "tag_name", &json!("?"))?.clone(), d))
    }

    /// rhi_catalog's answer built from github.com's pages, or {}. It walks
    /// as little as it can: it stops as soon as every family has something
    /// and never reads more than RELEASE_PAGES_MAX pages.
    pub fn rhi_html_catalog(&self) -> Catalog {
        let mut fams: Catalog = Vec::new();
        let pat = Regex::new(&format!(r#"/{}/releases/tag/([^"?#]+)""#, regex::escape(RHI_REPO))).unwrap();
        for page in 1..=RELEASE_PAGES_MAX {
            let tags: Vec<(String, bool)> = if page == 1 {
                self.release_tags_html(RHI_REPO, 1)
            } else {
                let html = self.page(&RELEASES_PAGE.replace("{repo}", RHI_REPO).replace("{page}", &page.to_string()));
                let mut raw: Vec<String> = Vec::new();
                for c in pat.captures_iter(&html) {
                    let t = c[1].to_string();
                    if !raw.contains(&t) {
                        raw.push(t);
                    }
                }
                raw.iter().map(|t| (dlss5_core::py::text::unquote(t), false)).collect()
            };
            if tags.is_empty() {
                break;
            }
            for (tag, _) in &tags {
                let Some(fam) = RHI_FAMILIES.iter().find(|(p, _)| tag.starts_with(p)).map(|(_, f)| *f) else {
                    continue;
                };
                let prefix = RHI_FAMILIES.iter().find(|(_, f)| *f == fam).map(|(p, _)| *p).unwrap();
                let lbl = tag[prefix.len()..].trim_start_matches('-');
                let label = if lbl.is_empty() { tag.clone() } else { lbl.to_string() };
                let have_n = cat_get(&fams, fam).map(|v| v.len()).unwrap_or(0);
                let required = fam == "renodx" && RHI_HTML_REQUIRED_RENODX.contains(&label.as_str());
                if have_n >= RHI_HTML_PER_FAMILY && !required {
                    continue;
                }
                let assets = self.release_assets_html(RHI_REPO, tag);
                let Some(url) = assets.iter().find(|(n, _)| n.to_lowercase().ends_with(".zip")).map(|(_, u)| u.clone())
                else {
                    continue;
                };
                if url.is_empty() {
                    continue;
                }
                let e = Entry {
                    tag: tag.clone(),
                    label,
                    url: json!(url),
                    size: json!(0),
                    key: ver_key(tag, prefix.trim_end_matches('-')),
                    raw: None,
                };
                match fams.iter_mut().find(|(f, _)| f == fam) {
                    Some(slot) => slot.1.push(e),
                    None => fams.push((fam.to_string(), vec![e])),
                }
            }
            let have: Vec<String> = cat_get(&fams, "renodx").map(|v| v.iter().map(|e| e.label.clone()).collect()).unwrap_or_default();
            if RHI_FAMILIES.iter().all(|(_, f)| cat_get(&fams, f).map(|v| !v.is_empty()).unwrap_or(false))
                && RHI_HTML_REQUIRED_RENODX.iter().all(|v| have.iter().any(|h| h == v))
            {
                break;
            }
        }
        for (_, entries) in fams.iter_mut() {
            entries.sort_by(|a, b| b.key.cmp(&a.key));
        }
        fams
    }

    /// Group rhi-repo releases by component family (newest first). Cached
    /// for the lifetime of the process: installing several games in one
    /// session should not burn through GitHub's anonymous API allowance.
    pub fn rhi_catalog(&self, force: bool) -> PyResult<Catalog> {
        if !force {
            if let Some(c) = self.state.lock().unwrap().catalog.clone() {
                return Ok(c);
            }
        }
        let rels = match self.json(RHI_API) {
            Ok(r) => r,
            Err(e) => {
                // Every route needs a build from here, so this is the one
                // list whose loss takes the whole tool down (#175).
                let mut fams = self.rhi_html_catalog();
                // NVIDIA's own runtimes first: they come off a redirect and
                // a raw URL rather than the API, and they supply the "dlss"
                // family the installer indexes directly. The guard has to
                // run AFTER them or it rejects a catalog they complete.
                for (fam, entries) in self.nvidia_dlss() {
                    let mut v = entries;
                    v.extend(cat_get(&fams, &fam).cloned().unwrap_or_default());
                    cat_set(&mut fams, &fam, v);
                }
                // Partial is not usable: the installer indexes
                // catalog["dlssnr"] and catalog["renodx"] directly.
                let ok = |f: &str| cat_get(&fams, f).map(|v| !v.is_empty()).unwrap_or(false);
                if !ok("renodx") || !ok("dlssnr") || !ok("dlss") {
                    return Err(e);
                }
                self.set_fallback(Some(
                    "GitHub's API could not be reached; the build list \
was read from github.com's release pages instead. \
It is shorter than usual; if a build the tool \
pins is missing from it, the install says so \
before it writes anything."
                        .into(),
                ));
                // Deliberately NOT cached: this list is the short one.
                return Ok(fams);
            }
        };
        let mut fams: Catalog = Vec::new();
        for r in iter(&rels)? {
            let tag_v = get(&r, "tag_name", &json!(""))?.clone();
            for (prefix, fam) in RHI_FAMILIES {
                if !as_str(&tag_v, "startswith")?.starts_with(prefix) {
                    continue;
                }
                let tag = as_str(&tag_v, "startswith")?.to_string();
                for a in iter(get(&r, "assets", &Value::Array(vec![]))?)? {
                    if !as_str(index(&a, "name")?, "endswith")?.ends_with(".zip") {
                        continue;
                    }
                    let lbl = tag[prefix.len()..].trim_start_matches('-');
                    let e = Entry {
                        tag: tag.clone(),
                        label: if lbl.is_empty() { tag.clone() } else { lbl.to_string() },
                        url: index(&a, "browser_download_url")?.clone(),
                        size: get(&a, "size", &json!(0))?.clone(),
                        key: ver_key(&tag, prefix.trim_end_matches('-')),
                        raw: None,
                    };
                    match fams.iter_mut().find(|(f, _)| f == fam) {
                        Some(slot) => slot.1.push(e),
                        None => fams.push((fam.to_string(), vec![e])),
                    }
                }
                break;
            }
        }
        for (_, v) in fams.iter_mut() {
            v.sort_by(|a, b| b.key.cmp(&a.key));
        }
        // NVIDIA publishes the super-resolution, ray-reconstruction and
        // frame generation runtimes itself, current and under a licence -
        // so the publisher's builds go on the front of each list.
        for (fam, entries) in self.nvidia_dlss() {
            let mut v = entries;
            v.extend(cat_get(&fams, &fam).cloned().unwrap_or_default());
            cat_set(&mut fams, &fam, v);
        }
        self.state.lock().unwrap().catalog = Some(fams.clone());
        Ok(fams)
    }

    /// NVIDIA's published runtimes as catalog entries, or {} when
    /// unreachable. The tag comes from the releases redirect, so this costs
    /// no API request.
    pub fn nvidia_dlss(&self) -> Catalog {
        if let Some(c) = self.state.lock().unwrap().nvidia.clone() {
            if !c.is_empty() {
                return c;
            }
        }
        let Some(tag) = self.latest_tag(NVIDIA_DLSS_REPO) else {
            // Not cached: a redirect that failed once must not take the
            // publisher's builds out of the list for the whole session.
            return Vec::new();
        };
        // The tag is the SDK's, and one SDK ships all three runtimes; the
        // label says which SDK rather than claiming to be each file's own
        // version.
        let label = format!("{} (NVIDIA SDK)", tag.trim_start_matches(['v', 'V']));
        let mut out: Catalog = Vec::new();
        for (fam, name) in NVIDIA_DLSS_FILES {
            out.push((
                fam.to_string(),
                vec![Entry {
                    tag: tag.clone(),
                    label: label.clone(),
                    url: json!(format!("https://raw.githubusercontent.com/{NVIDIA_DLSS_REPO}/{tag}/{NVIDIA_DLSS_DIR}/{name}")),
                    size: json!(0),
                    key: ver_key(&tag, ""),
                    raw: Some(name.to_string()),
                }],
            ));
        }
        self.state.lock().unwrap().nvidia = Some(out.clone());
        out
    }
}

/// {a["name"]: a["browser_download_url"] for a in rel.get("assets", [])}
fn asset_map(rel: &Value) -> PyResult<PyDict> {
    let mut d = PyDict::new();
    for a in iter(get(rel, "assets", &Value::Array(vec![]))?)? {
        let k = index(&a, "name")?.clone();
        let v = index(&a, "browser_download_url")?.clone();
        d.set(k, v)?;
    }
    Ok(d)
}

pub fn reshade_url(version: &str) -> String {
    format!("{RESHADE_HOME}/downloads/ReShade_Setup_{version}_Addon.exe")
}

/// What a corrupt API cache file raises (sources-cache).
fn bad_cache(e: &PyErr) -> bool {
    e.isa("OSError") || e.isa("JSONDecodeError") || e.isa("UnicodeDecodeError") || e.isa("RecursionError")
}
