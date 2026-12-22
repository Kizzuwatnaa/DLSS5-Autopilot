//! NVIDIA GPU detection and nvngx_dlssnr.dll compatibility checking. A port
//! of core/gpu.py: the CUDA code inside the DLSS 5 neural rendering library
//! is compiled for specific GPU architectures, and a build that does not
//! match the card never starts. Which architectures a file carries is read
//! from its fatbin records, not from a table.
//!
//! Detection (registry, DXGI, display config, nvapi64.dll) is kept apart
//! from the decisions (name -> SM, compatibility verdicts, driver version
//! parsing) so the decisions can be fed any adapter list.

use std::collections::BTreeSet;
use std::path::{Path, PathBuf};
use std::sync::OnceLock;

use regex::Regex;
use serde_json::Value;

pub mod reg;

use dlss5_core::py::chars::{isdigit, search_b};
use dlss5_core::py::int::PyInt;
pub use reg::{Hive, RegVal};

/// CUDA compute capability -> human-readable card family.
pub const SM_NAMES: &[(i64, &str)] = &[
    (75, "RTX 20 / GTX 16 (Turing)"),
    (80, "A100 (Ampere DC)"),
    (86, "RTX 30 (Ampere)"),
    (87, "Orin"),
    (89, "RTX 40 (Ada Lovelace)"),
    (90, "H100 (Hopper)"),
    (100, "Blackwell (data centre)"),
    (120, "RTX 50 (Blackwell)"),
    (121, "Blackwell"),
];

pub fn sm_name(sm: i64) -> Option<&'static str> {
    SM_NAMES.iter().find(|(k, _)| *k == sm).map(|(_, v)| *v)
}

pub fn known_sm(sm: u32) -> bool {
    sm_name(sm as i64).is_some() || matches!(sm, 50 | 52 | 53 | 60 | 61 | 62 | 70 | 72 | 101)
}

const FATBIN_MAGIC: [u8; 4] = 0xBA55ED50u32.to_le_bytes();

fn re(cell: &'static OnceLock<Regex>, pat: &str) -> &'static Regex {
    cell.get_or_init(|| Regex::new(pat).unwrap())
}

// Python's \s also takes \x1c-\x1f (str.isspace); Rust's does not.
macro_rules! rx {
    ($pat:expr) => {{
        static C: OnceLock<Regex> = OnceLock::new();
        re(&C, $pat)
    }};
}

// ------------------------------------------------------------ card detection

/// Display adapter names from the registry.
pub fn adapters_from(hive: &dyn Hive) -> Vec<String> {
    let mut names = Vec::new();
    let Some(subs) = hive.subkeys() else { return names };
    for sub in subs {
        if !isdigit(&sub) {
            continue;
        }
        if let Some(v) = hive.query(&sub, "DriverDesc") {
            names.push(v.py_str());
        }
    }
    names
}

// The diff harness's stand-in for the registry (Python patches _adapters).
static ADAPTERS_SEAM: std::sync::Mutex<Option<Vec<String>>> = std::sync::Mutex::new(None);

pub fn set_adapters(names: Option<Vec<String>>) {
    *ADAPTERS_SEAM.lock().unwrap() = names;
}

pub fn adapters() -> Vec<String> {
    if let Some(v) = ADAPTERS_SEAM.lock().unwrap().clone() {
        return v;
    }
    adapters_from(&reg::DisplayClass)
}

/// Derive the CUDA architecture number from a card name.
pub fn sm_for_name(name: &str) -> Option<i64> {
    let n = name.to_uppercase();
    if !n.contains("NVIDIA") && !n.contains("GEFORCE") && !n.contains("RTX") && !n.contains("QUADRO") {
        return None;
    }
    // Workstation cards name the architecture, and their model numbers are
    // not GeForce series: "RTX 2000 Ada" is Ada (sm_89), not Turing, and
    // "RTX 5000 Ada" is not an RTX 50 (gate 2.0.5).
    if search_b(rx!("ADA"), &n, true, true).is_some() {
        return Some(89);
    }
    if n.contains("BLACKWELL") {
        return Some(120);
    }
    if search_b(rx!(r"RTX[\s\x1c-\x1f]*A\d{3,4}"), &n, false, true).is_some() {
        return Some(86); // RTX A2000-A6000: Ampere
    }
    if n.contains("QUADRO RTX") || n.contains("TITAN RTX") {
        return Some(75); // Quadro RTX 3000-8000, TITAN RTX: Turing
    }
    if let Some(c) = rx!(r"(?:RTX|GTX)[\s\x1c-\x1f]*(\d{3,4})").captures(&n) {
        let num = PyInt::parse_str(&c[1]).ok().and_then(|v| v.to_i64()).unwrap_or(-1);
        if (5000..=5999).contains(&num) {
            return Some(120);
        }
        if (4000..=4999).contains(&num) {
            return Some(89);
        }
        if (3000..=3999).contains(&num) {
            return Some(86);
        }
        if (2000..=2999).contains(&num) || (1600..=1699).contains(&num) {
            return Some(75);
        }
        if (1000..=1099).contains(&num) {
            return Some(61); // Pascal - DLSS 5 will not run anyway
        }
    }
    None
}

/// (card_name, sm) from a list of adapter names.
pub fn detect_from(names: &[String]) -> (Option<String>, Option<i64>) {
    let mut best: (Option<String>, Option<i64>) = (None, None);
    for name in names {
        if let Some(sm) = sm_for_name(name) {
            // Prefer the newest architecture (laptops list iGPU + dGPU), and
            // of two Turing cards the one with tensor cores.
            let take = match best.1 {
                None => true,
                Some(b) => {
                    sm > b
                        || (sm == b && no_tensor_cores(best.0.as_deref()) && !no_tensor_cores(Some(name)))
                }
            };
            if take {
                best = (Some(name.clone()), Some(sm));
            }
        }
    }
    best
}

/// (card_name, sm) - (None, None) when there is no NVIDIA card.
pub fn detect() -> (Option<String>, Option<i64>) {
    detect_from(&adapters())
}

/// A Turing card without tensor cores: GTX 16 (sm 75 like RTX 20, which
/// the fatbin check needs), the MX 450/550 and the T400-T1200 workstation
/// cards. The driver offers no DLSS on them at all (#770).
pub fn no_tensor_cores(name: Option<&str>) -> bool {
    let n = name.unwrap_or("").to_uppercase();
    search_b(rx!(r"GTX[\s\x1c-\x1f]*16\d{2}"), &n, true, true).is_some()
        || search_b(rx!(r"MX[\s\x1c-\x1f]*[45]50"), &n, true, true).is_some()
        || search_b(
            rx!(r"(?:NVIDIA|QUADRO)[\s\x1c-\x1f]+T(?:400|500|550|600|1000|1200|2000)"),
            &n,
            false,
            true,
        )
        .is_some()
}

/// no_dlss() for a list of adapter names.
///
/// Windows keeps the registry entry of a card that was taken out, so a
/// GTX 1660 swapped for a card this tool cannot name still lists the 1660.
/// While any NVIDIA adapter is one nothing can read, nothing is refused.
pub fn no_dlss_here_from(all: &[String]) -> Option<String> {
    // FIXED (gpu-names): the same names sm_for_name reads (NVIDIA, GEFORCE,
    // RTX, QUADRO). core/ looked only at "NVIDIA", so a DriverDesc "GeForce
    // GTX 1650" was detected and never refused (#770's class).
    let names: Vec<&String> = all
        .iter()
        .filter(|n| {
            let u = n.to_uppercase();
            ["NVIDIA", "GEFORCE", "RTX", "QUADRO"].iter().any(|w| u.contains(w))
        })
        .collect();
    if names.iter().any(|n| sm_for_name(n).is_none() && !no_tensor_cores(Some(n))) {
        return None;
    }
    if names.is_empty() {
        return None;
    }
    let key = |n: &str| (sm_for_name(n).unwrap_or(0), !no_tensor_cores(Some(n)));
    let mut best = names[0];
    for n in &names[1..] {
        if key(n) > key(best) {
            best = n;
        }
    }
    no_dlss(Some(best), sm_for_name(best))
}

pub fn no_dlss_here() -> Option<String> {
    no_dlss_here_from(&adapters())
}

/// Why no route can run DLSS 5 on this card, or None.
///
/// None for an unknown card too: the installer's own build check still
/// decides there, and refusing a card nothing can name would refuse the
/// people the detection got wrong.
pub fn no_dlss(name: Option<&str>, sm: Option<i64>) -> Option<String> {
    if no_tensor_cores(name) {
        return Some(format!(
            "{} has no tensor cores - NVIDIA's driver does not offer DLSS on it, so DLSS 5 cannot run on it with any route. It needs an RTX card (RTX 20 or newer).",
            name.unwrap_or("None")
        ));
    }
    if let Some(s) = sm {
        if s < 75 {
            let who = match name {
                Some(n) if !n.is_empty() => n,
                _ => "This card",
            };
            return Some(format!(
                "{who} is older than RTX 20 and has no tensor cores - DLSS 5 cannot run on it with any route."
            ));
        }
    }
    None
}

/// "AMD" / "Intel" when there is one and no NVIDIA card (#53).
pub fn other_vendor_from(names: &[String]) -> Option<&'static str> {
    if detect_from(names).0.is_some_and(|n| !n.is_empty()) {
        return None;
    }
    let all = names.join(" ").to_lowercase();
    if ["radeon", "amd ", "advanced micro"].iter().any(|k| all.contains(k)) {
        return Some("AMD");
    }
    if ["intel", "arc "].iter().any(|k| all.contains(k)) {
        return Some("Intel");
    }
    None
}

pub fn other_vendor() -> Option<&'static str> {
    other_vendor_from(&adapters())
}

// What to say to somebody on an AMD card: the amd route (DLSSNR-AMD).
pub const AMD_ANSWER: &str = "This is an AMD card. DLSS 5's neural rendering normally runs inside NVIDIA's own nvngx_dlssnr.dll, which cannot run on Radeon - so on this card the tool installs TheAutomatic's DLSSNR-AMD instead (route 'amd'), which runs the same network on Radeon through Vulkan.\n  - Radeon RX 9000 (RDNA4): its main target;\n  - Radeon RX 7000 and the Radeon 700M/800M graphics (RDNA3 / RDNA3.5): experimental;\n  - older Radeon cards (RX 6000 and before): DLSSNR-AMD's Windows package does not support them; this tool runs its RDNA 2 port only on the Steam Deck.\nThe model is read out of NVIDIA's nvngx_dlssnr.dll 310.9.16, which the tool downloads for it; that DLL is never loaded or run. DirectX 10/11/12 games go through ReShade, 64-bit games with a DLSS, FSR or XeSS option through OptiScaler.";

// Radeon names by architecture, from model numbers only. Python's \s also
// takes \x1c-\x1f; the class below says so.
const AMD_RDNA4: &[&str] = &[r"\bRX[\s\x1c-\x1f]*90[5-9]0\b", r"\bAI[\s\x1c-\x1f]*PRO[\s\x1c-\x1f]*R9\d{3}\b"];
const AMD_RDNA3: &[&str] = &[
    r"\bRX[\s\x1c-\x1f]*7\d{3}\b",
    r"\bPRO[\s\x1c-\x1f]*W7\d{3}\b",
    r"\bRADEON[\s\x1c-\x1f]*(?:\(TM\)[\s\x1c-\x1f]*)?7[4-8]0M\b",
    r"\bRADEON[\s\x1c-\x1f]*(?:\(TM\)[\s\x1c-\x1f]*)?8[4-9]0M\b",
    r"\bRADEON[\s\x1c-\x1f]*(?:\(TM\)[\s\x1c-\x1f]*)?80[4-6]0S\b",
];
const AMD_OLD: &[&str] = &[
    r"\bRX[\s\x1c-\x1f]*[56]\d{3}\b",
    r"\bRX[\s\x1c-\x1f]*[45]\d0\b",
    r"\bVEGA\b",
    r"\bR[579][\s\x1c-\x1f]+\d{3}",
    r"\bPRO[\s\x1c-\x1f]*W[56]\d{3}\b",
    r"\bRADEON[\s\x1c-\x1f]*(?:\(TM\)[\s\x1c-\x1f]*)?6[1-8]0M\b",
    r"\bHD[\s\x1c-\x1f]*\d{4}\b",
];

fn amd_tables() -> &'static Vec<(&'static str, Vec<Regex>)> {
    static T: OnceLock<Vec<(&'static str, Vec<Regex>)>> = OnceLock::new();
    T.get_or_init(|| {
        [("rdna4", AMD_RDNA4), ("rdna3", AMD_RDNA3), ("old", AMD_OLD)]
            .iter()
            .map(|(a, pats)| (*a, pats.iter().map(|p| Regex::new(p).unwrap()).collect()))
            .collect()
    })
}

/// "rdna4" / "rdna3" (3.5 included) / "old" for a Radeon name, None for
/// anything else - another vendor, or a Radeon whose name has no model.
pub fn amd_arch(name: &str) -> Option<&'static str> {
    let n = name.to_uppercase();
    if !n.contains("RADEON") && !rx!(r"\bAMD\b").is_match(&n) {
        return None;
    }
    for (arch, pats) in amd_tables() {
        if pats.iter().any(|r| r.is_match(&n)) {
            return Some(arch);
        }
    }
    None
}

fn amd_rank(arch: Option<&str>) -> i32 {
    match arch {
        Some("rdna4") => 3,
        Some("rdna3") => 2,
        None => 1,
        _ => 0,
    }
}

/// An NVIDIA adapter by its name, whether or not its model is known.
pub fn is_nvidia(name: &str) -> bool {
    let n = name.to_uppercase();
    sm_for_name(&n).is_some() || ["NVIDIA", "GEFORCE", "QUADRO"].iter().any(|k| n.contains(k))
}

/// (name, arch) of the Radeon the amd route runs on, or (None, None) - on a
/// PC with an NVIDIA card too, one whose model sm_for_name cannot read
/// (GTX 900, MX) included. Of several Radeons the newest.
pub fn amd_card_from(names: &[String]) -> (Option<String>, Option<&'static str>) {
    if names.iter().any(|n| is_nvidia(n)) {
        return (None, None);
    }
    let mut best: (Option<String>, Option<&'static str>) = (None, None);
    for n in names {
        let low = n.to_lowercase();
        if !["radeon", "amd ", "advanced micro"].iter().any(|k| low.contains(k)) {
            continue;
        }
        let arch = amd_arch(n);
        if best.0.is_none() || amd_rank(arch) > amd_rank(best.1) {
            best = (Some(n.clone()), arch);
        }
    }
    best
}

pub fn amd_card() -> (Option<String>, Option<&'static str>) {
    amd_card_from(&adapters())
}

/// Why the amd route cannot run on this Radeon, or None.
pub fn amd_refusal(name: Option<&str>, arch: Option<&str>) -> Option<String> {
    if arch == Some("old") {
        let who = match name {
            Some(n) if !n.is_empty() => n,
            _ => "This Radeon",
        };
        return Some(format!(
            "{who} is older than RDNA3 (RX 7000). DLSSNR-AMD runs on Radeon RX 9000 (RDNA4), and on RX 7000 and the Radeon 700M/800M graphics (RDNA3 / RDNA3.5) as experimental. Its Windows package does not support older Radeon cards (RX 6000 and before); this tool runs its RDNA 2 port only on the Steam Deck."
        ));
    }
    None
}

pub fn label(sm: Option<i64>) -> &'static str {
    sm.and_then(sm_name).unwrap_or("unknown")
}

/// "32.0.16.1692" -> "616.92"; anything else comes back as it was.
pub fn marketing(raw: &str) -> String {
    let parts: Vec<&str> = raw.split('.').collect();
    if parts.len() == 4 && isdigit(parts[3]) {
        let mut digits: Vec<char> = parts[2].chars().last().into_iter().collect();
        digits.extend(parts[3].chars());
        if digits.len() >= 5 {
            let cut = digits.len() - 2;
            let a: String = digits[..cut].iter().collect();
            let b: String = digits[cut..].iter().collect();
            return format!("{a}.{b}");
        }
    }
    raw.to_string()
}

/// tuple(int(x) for x in v.split(".")), or () when any piece is not an int.
pub fn as_number(v: &str) -> Vec<PyInt> {
    v.split('.').map(PyInt::parse_str).collect::<Result<Vec<_>, _>>().unwrap_or_default()
}

/// The driver version from nvapi64.dll under `sysroot`, else the newest
/// NVIDIA entry in the display class.
///
/// The display class keeps an entry for every NVIDIA card or driver the PC
/// ever had: #242's machine ran 616.92 and the tool read an old 581.80 entry
/// from it, then told that person to update their driver. The registry is
/// the fallback, and of several NVIDIA entries the newest is taken.
pub fn driver_version_with(hive: &dyn Hive, sysroot: &Path) -> Option<String> {
    let dll = sysroot.join("System32").join("nvapi64.dll");
    if dll.is_file() {
        let v = marketing(&dlss5_core::pe::file_version(&dll));
        if !as_number(&v).is_empty() {
            return Some(v);
        }
    }
    let subs = hive.subkeys()?;
    let mut best: Option<String> = None;
    for sub in subs {
        if !isdigit(&sub) {
            continue;
        }
        let Some(desc) = hive.query(&sub, "DriverDesc") else { continue };
        if !desc.py_str().to_uppercase().contains("NVIDIA") {
            continue;
        }
        let Some(ver) = hive.query(&sub, "DriverVersion") else { continue };
        let v = marketing(&ver.py_str());
        if best.as_deref().is_none_or(|b| as_number(&v) > as_number(b)) {
            best = Some(v);
        }
    }
    best
}

pub fn system_root() -> PathBuf {
    PathBuf::from(std::env::var("SystemRoot").unwrap_or_else(|_| r"C:\Windows".into()))
}

/// The NVIDIA driver version as people know it ("616.56"), or None. Read
/// once per run.
pub fn driver_version() -> Option<String> {
    static D: OnceLock<Option<String>> = OnceLock::new();
    D.get_or_init(|| driver_version_with(&reg::DisplayClass, &system_root())).clone()
}

/// driver_at_least(want) with the version handed in: None when it is
/// unknown (""), never a lookup of the installed one.
pub fn driver_at_least_known(want: &str, have: &str) -> Option<bool> {
    if have.is_empty() {
        return None;
    }
    driver_at_least(want, Some(have))
}

/// Is the driver >= `want` ("616.56")? None when unknown. Without `have`
/// the installed one is looked up.
pub fn driver_at_least(want: &str, have: Option<&str>) -> Option<bool> {
    let looked;
    let have = match have {
        Some(h) if !h.is_empty() => h,
        _ => {
            looked = driver_version()?;
            if looked.is_empty() {
                return None;
            }
            &looked
        }
    };
    let h: Vec<PyInt> = have.split('.').map(PyInt::parse_str).collect::<Result<_, _>>().ok()?;
    let w: Vec<PyInt> = want.split('.').map(PyInt::parse_str).collect::<Result<_, _>>().ok()?;
    Some(h >= w)
}

/// Is any display running in HDR right now? None when it cannot be told.
///
/// An HDR10 swapchain is R10G10B10A2_UNORM carrying PQ BT.2020, which is
/// neither of the two things the neural pass assumed - the feeder's 0.15.1
/// release is the fix.
#[cfg(windows)]
pub fn hdr_on() -> Option<bool> {
    use windows_sys::Win32::System::LibraryLoader::{GetProcAddress, LoadLibraryA};
    #[repr(C)]
    #[derive(Clone, Copy)]
    struct PathInfo {
        source: [u32; 5], // LUID + id + modeInfoIdx + statusFlags
        target_luid: [u32; 2],
        target_id: u32,
        target_rest: [u32; 9],
        flags: u32,
    }
    #[repr(C)]
    struct AdvancedColor {
        kind: u32,
        size: u32,
        luid: [u32; 2],
        id: u32,
        value: u32,
        encoding: u32,
        bits: u32,
    }
    const QDC_ONLY_ACTIVE_PATHS: u32 = 0x2;
    const GET_ADVANCED_COLOR_INFO: u32 = 9;
    type Sizes = unsafe extern "system" fn(u32, *mut u32, *mut u32) -> i32;
    type Query = unsafe extern "system" fn(u32, *mut u32, *mut PathInfo, *mut u32, *mut u8, *mut u8) -> i32;
    type GetInfo = unsafe extern "system" fn(*mut AdvancedColor) -> i32;
    unsafe {
        let user32 = LoadLibraryA(c"user32".as_ptr().cast());
        if user32.is_null() {
            return None;
        }
        let sizes: Sizes = std::mem::transmute(GetProcAddress(user32, c"GetDisplayConfigBufferSizes".as_ptr().cast())?);
        let query: Query = std::mem::transmute(GetProcAddress(user32, c"QueryDisplayConfig".as_ptr().cast())?);
        let get: GetInfo = std::mem::transmute(GetProcAddress(user32, c"DisplayConfigGetDeviceInfo".as_ptr().cast())?);
        let (mut n_path, mut n_mode) = (0u32, 0u32);
        if sizes(QDC_ONLY_ACTIVE_PATHS, &mut n_path, &mut n_mode) != 0 {
            return None;
        }
        let mut paths = vec![std::mem::zeroed::<PathInfo>(); n_path as usize];
        // Only the size matters: the modes are never read, but
        // QueryDisplayConfig will not fill the paths without them.
        let mut modes = vec![0u8; 64 * n_mode as usize];
        if query(QDC_ONLY_ACTIVE_PATHS, &mut n_path, paths.as_mut_ptr(), &mut n_mode, modes.as_mut_ptr(), std::ptr::null_mut()) != 0 {
            return None;
        }
        for p in paths.iter().take(n_path as usize) {
            let mut info = AdvancedColor {
                kind: GET_ADVANCED_COLOR_INFO,
                size: std::mem::size_of::<AdvancedColor>() as u32,
                luid: p.target_luid,
                id: p.target_id,
                value: 0,
                encoding: 0,
                bits: 0,
            };
            if get(&mut info) != 0 {
                continue;
            }
            // bit 1 is "advanced colour enabled"; bit 0 only says the
            // display is capable of it, which is not the same thing at all.
            if info.value & 0x2 != 0 {
                return Some(true);
            }
        }
        Some(false)
    }
}

#[cfg(not(windows))]
pub fn hdr_on() -> Option<bool> {
    None
}

// ------------------------------------------------------ which build for whom
//
//   RTX 50   NVIDIA's own 310.8.0 build: FP8 kernels for Blackwell.
//   RTX 40   310.8.0-RTX40: kernels re-targeted to sm_89.
//   RTX 20/30  310.8.SF builds: an FP16 path for cards without FP8.
//
// The fatbin check in check() is still the authority - these only decide the
// ORDER builds are tried in, so an RTX 50 gets the original rather than a
// patched build that also happens to list sm_120.

/// Reorder the mirror's dlssnr builds so this card's best fit comes first.
/// Err is the Python exception class e["label"] raises on a bad entry.
pub fn order_dlssnr(entries: &[Value], sm: Option<i64>) -> Result<Vec<Value>, &'static str> {
    if entries.is_empty() {
        return Ok(Vec::new());
    }
    let prefer: &[&str] = match sm {
        Some(s) if s >= 120 => &["310.8.0"],
        Some(89) => &["310.8.0-RTX40"],
        Some(75) | Some(86) => &["310.8.SF-v2", "310.8.SF"],
        _ => return Ok(entries.to_vec()),
    };
    let mut first: Vec<Value> = Vec::new();
    for lab in prefer {
        for e in entries {
            let l = match e {
                Value::Object(m) => m.get("label").ok_or("KeyError")?,
                _ => return Err("TypeError"),
            };
            if l.as_str() == Some(lab) {
                first.push(e.clone());
            }
        }
    }
    let rest: Vec<Value> = entries.iter().filter(|e| !first.contains(e)).cloned().collect();
    first.extend(rest);
    Ok(first)
}

// Runtime 310.9.16 comes as two builds of one name: NVIDIA's own file has
// code for RTX 50 only, ShortFuse's compatibility build for sm_75 to sm_120
// (#1088 picked the first on an RTX 4090).
pub const NR_NEW: &str = "310.9.16";
pub const NR_NEW_NVIDIA: &str = "310.9.16-nvidia";

/// A runtime build as the version list shows it. `takes`: the builds the
/// route can read, when it reads the model out instead of running the file
/// (amd) - which cards the file has code for says nothing there.
pub fn build_label(name: &str, takes: &[&str]) -> String {
    if !takes.is_empty() {
        return if takes.contains(&name) { name.to_string() } else { format!("{name}  -  not for this route") };
    }
    match name {
        NR_NEW => format!("{name}  -  RTX 20 to 50, lighter"),
        NR_NEW_NVIDIA => format!("{name}  -  RTX 50 only, lighter"),
        _ => name.to_string(),
    }
}

/// What to pick instead of a build this card has no code for, or "".
pub fn other_build(name: &str) -> String {
    if name != NR_NEW_NVIDIA {
        return String::new();
    }
    format!("\n\nPick {NR_NEW} (without -nvidia) instead: the same model, with code for RTX 20 to 50.")
}

/// One honest sentence about what this card gets, for the log and notes.
pub fn tier_note(sm: Option<i64>, chosen: &str) -> Option<&'static str> {
    let sm = sm?;
    if chosen.starts_with(NR_NEW) && sm >= 75 {
        return None; // the sentences below are about the 310.8 builds
    }
    Some(if sm >= 120 {
        "RTX 50: this is NVIDIA's own FP8 build, full speed. The 3 September Game Ready driver ships the same runtime, but a game still needs the add-on to ask for neural rendering - swapping DLSS DLLs alone does nothing."
    } else if sm == 89 {
        "RTX 40: a community build with kernels re-targeted to your card. Works; expect a moderate frame-time cost."
    } else if sm == 75 || sm == 86 {
        "RTX 20/30: a community FP16 build - your card has no FP8 tensor path. Works, but heavy: roughly half your fps at full model resolution. Lower the work area / model resolution."
    } else {
        "This card is below RTX 20; DLSS 5 will not run on it."
    })
}

// ------------------------------------------------- file architecture scanning

fn u16_at(d: &[u8], o: u64) -> Option<u64> {
    let o = usize::try_from(o).ok()?;
    d.get(o..o.checked_add(2)?).map(|s| u16::from_le_bytes([s[0], s[1]]) as u64)
}

fn u32_at(d: &[u8], o: u64) -> Option<u64> {
    let o = usize::try_from(o).ok()?;
    d.get(o..o.checked_add(4)?).map(|s| u32::from_le_bytes(s.try_into().unwrap()) as u64)
}

fn u64_at(d: &[u8], o: u64) -> Option<u64> {
    let o = usize::try_from(o).ok()?;
    d.get(o..o.checked_add(8)?).map(|s| u64::from_le_bytes(s.try_into().unwrap()))
}

/// The sm numbers the fatbin records in `d` carry code for.
pub fn architectures_in(d: &[u8]) -> BTreeSet<u32> {
    let mut found = BTreeSet::new();
    let len = d.len() as u64;
    let mut off = 0usize;
    while let Some(rel) = memchr::memmem::find(&d[off.min(d.len())..], &FATBIN_MAGIC) {
        let i = (off + rel) as u64;
        off = off + rel + 4;
        let (Some(hsize), Some(fatsize)) = (u16_at(d, i + 6), u64_at(d, i + 8)) else { continue };
        if hsize < 16 || !(0 < fatsize && fatsize <= len) {
            continue;
        }
        let mut p = i + hsize;
        let end = p + fatsize;
        while p + 32 < end {
            // a short read raises struct.error, which drops this fatbin
            let (Some(ehdr), Some(payload)) = (u32_at(d, p + 4), u64_at(d, p + 8)) else { break };
            if !(24..=4096).contains(&ehdr) || !(0 < payload && payload <= len) {
                break;
            }
            for so in [24u64, 28, 20] {
                if p + so + 4 > len {
                    continue;
                }
                let sm = u32_at(d, p + so).unwrap() as u32;
                if known_sm(sm) {
                    found.insert(sm);
                    break;
                }
            }
            p += ehdr + payload;
        }
    }
    found
}

/// Supported sm versions, from the CUDA fatbin records inside the DLL. The
/// cubins are compressed, so the sm field is read from the fatbin entry
/// headers rather than ELF headers. The file is mapped, not read: 165 MB.
pub fn dll_architectures(path: &Path) -> BTreeSet<u32> {
    let Ok(fh) = std::fs::File::open(path) else { return BTreeSet::new() };
    if let Some(found) = mapped(&fh, architectures_in) {
        return found;
    }
    let mut fh = fh;
    let mut buf = Vec::new();
    match std::io::Read::read_to_end(&mut fh, &mut buf) {
        Ok(_) => architectures_in(&buf),
        Err(_) => BTreeSet::new(),
    }
}

#[cfg(windows)]
fn mapped<T>(fh: &std::fs::File, f: impl FnOnce(&[u8]) -> T) -> Option<T> {
    use std::os::windows::io::AsRawHandle;
    use windows_sys::Win32::Foundation::CloseHandle;
    use windows_sys::Win32::System::Memory::{
        CreateFileMappingW, MapViewOfFile, UnmapViewOfFile, FILE_MAP_READ, PAGE_READONLY,
    };
    let len = fh.metadata().ok()?.len();
    if len == 0 {
        return None; // mmap refuses an empty file; the read path answers
    }
    unsafe {
        let m = CreateFileMappingW(fh.as_raw_handle() as _, std::ptr::null(), PAGE_READONLY, 0, 0, std::ptr::null());
        if m.is_null() {
            return None;
        }
        let view = MapViewOfFile(m, FILE_MAP_READ, 0, 0, 0);
        if view.Value.is_null() {
            CloseHandle(m);
            return None;
        }
        let out = f(std::slice::from_raw_parts(view.Value as *const u8, len as usize));
        UnmapViewOfFile(view);
        CloseHandle(m);
        Some(out)
    }
}

#[cfg(not(windows))]
fn mapped<T>(_fh: &std::fs::File, _f: impl FnOnce(&[u8]) -> T) -> Option<T> {
    None
}

pub fn listed(archs: &BTreeSet<u32>) -> String {
    archs
        .iter()
        .map(|a| sm_name(*a as i64).map(str::to_string).unwrap_or_else(|| format!("sm_{a}")))
        .collect::<Vec<_>>()
        .join(", ")
}

/// check() once the architectures are read.
pub fn check_archs(archs: &BTreeSet<u32>, sm: Option<i64>) -> (Option<bool>, String) {
    if archs.is_empty() {
        return (None, "could not read architectures from the file".into());
    }
    let l = listed(archs);
    let Some(sm) = sm else {
        return (None, format!("card not detected; file supports: {l}"));
    };
    if u32::try_from(sm).is_ok_and(|s| archs.contains(&s)) {
        return (Some(true), format!("compatible with your card (file supports: {l})"));
    }
    (
        Some(false),
        format!("THIS BUILD WILL NOT RUN ON YOUR CARD. It contains no code for {}. File supports: {l}", label(Some(sm))),
    )
}

/// (compatible, explanation). (None, ...) when it cannot be determined.
pub fn check(path: &Path, sm: Option<i64>) -> (Option<bool>, String) {
    check_archs(&dll_architectures(path), sm)
}

// ------------------------------------------------------------ adapters, and NR on a second GPU
//
// Asked for in 3.0: run NR on a second GPU. Checked against every component
// the tool installs (2026-12-13), and none can:
//   - DLSS5-Feeder: the host64 helper creates its device with a null adapter
//     (DXGI's default) and the add-on uses the game's; the frame crosses as
//     shared NT handles and shared D3D12 fences, which are same-adapter only.
//     The author answered the request itself (feeder issue #71, closed) and
//     #100 shows what a split does: "cross-process fence import failed".
//   - DLSS5-Reshade-AIO (standalone): matches the adapter LUID on purpose to
//     prevent cross-GPU sharing.
//   - DLSSNR-AMD: its Vulkan device is made on the adapter the game renders
//     with, matched by LUID (nr_pe_bridge.hpp); no override.
//   - OptiScaler: NR runs on the game's device; PreferDedicatedGpu moves the
//     GAME, not the NR pass.
// So the tool lists the adapters and says plainly that it cannot be done; it
// writes no setting, because nothing would read one.

pub const VENDORS: &[(i128, &str)] =
    &[(0x10DE, "NVIDIA"), (0x1002, "AMD"), (0x1022, "AMD"), (0x8086, "Intel"), (0x1414, "Microsoft")];

pub const SECOND_GPU_WHY: &str = "Not possible with the current components. The feeder, the standalone add-on, OptiScaler and DLSSNR-AMD all run NR on the GPU the game draws on: they share the game's frame and fences with it, and Windows cannot share those between two GPUs.";
pub const ONE_GPU_WHY: &str = "This PC has one GPU.";

/// An int field of a DXGI description; anything else is 0.
pub fn whole(v: &Value) -> i128 {
    match v {
        Value::Number(n) => n.as_i64().map(i128::from).or_else(|| n.as_u64().map(i128::from)).unwrap_or(0),
        _ => 0,
    }
}

/// A LUID the way the feeder's logs print it: %08lX:%08lX, high first.
pub fn luid_text(high: i128, low: i128) -> String {
    format!("{:08X}:{:08X}", high & 0xFFFF_FFFF, low & 0xFFFF_FFFF)
}

/// One DXGI adapter description as list_adapters reports it.
pub fn adapter_entry(desc: &serde_json::Map<String, Value>) -> Value {
    let name = match desc.get("name") {
        Some(Value::String(s)) => dlss5_core::py::strip(s).to_string(),
        _ => String::new(),
    };
    let null = Value::Null;
    let vid = whole(desc.get("vendor_id").unwrap_or(&null));
    let vendor = match VENDORS.iter().find(|(k, _)| *k == vid) {
        Some((_, v)) => v.to_string(),
        None if vid != 0 => format!("{:04X}", vid & 0xFFFF_FFFF),
        None => String::new(),
    };
    let sm = if vendor == "NVIDIA" { sm_for_name(&name) } else { None };
    let arch: Option<&str> = match sm {
        Some(_) => Some(label(sm)),
        None if vendor == "AMD" => amd_arch(&name),
        None => None,
    };
    let dlss = vendor == "NVIDIA" && sm.is_some() && no_dlss(Some(&name), sm).is_none();
    serde_json::json!({
        "luid": luid_text(whole(desc.get("luid_high").unwrap_or(&null)), whole(desc.get("luid_low").unwrap_or(&null))),
        "name": name,
        "vendor": vendor,
        "vendor_id": vid as i64,
        "device_id": whole(desc.get("device_id").unwrap_or(&null)) as i64,
        "vram_mb": (whole(desc.get("vram").unwrap_or(&null)) >> 20) as i64,
        "sm": sm,
        "arch": arch,
        "dlss": dlss,
    })
}

/// The hardware adapters DXGI lists, in its order, or None.
#[cfg(windows)]
pub fn dxgi_descs() -> Option<Vec<Value>> {
    use std::ffi::c_void;
    use windows_sys::Win32::System::LibraryLoader::{GetProcAddress, LoadLibraryA};

    #[repr(C)]
    struct Desc1 {
        description: [u16; 128],
        vendor_id: u32,
        device_id: u32,
        sub_sys_id: u32,
        revision: u32,
        dedicated_video: usize,
        dedicated_system: usize,
        shared_system: usize,
        luid_low: u32,
        luid_high: i32,
        flags: u32,
    }
    #[repr(C)]
    struct Guid(u32, u16, u16, [u8; 8]);
    // IID_IDXGIFactory1 {770aae78-f26f-4dba-a829-253c83d1b387}
    let iid = Guid(0x770AAE78, 0xF26F, 0x4DBA, [0xA8, 0x29, 0x25, 0x3C, 0x83, 0xD1, 0xB3, 0x87]);
    type Create = unsafe extern "system" fn(*const Guid, *mut *mut c_void) -> i32;
    type Release = unsafe extern "system" fn(*mut c_void) -> u32;
    type Enum1 = unsafe extern "system" fn(*mut c_void, u32, *mut *mut c_void) -> i32;
    type GetDesc1 = unsafe extern "system" fn(*mut c_void, *mut Desc1) -> i32;
    unsafe fn slot(obj: *mut c_void, index: usize) -> *const c_void {
        let vtbl = *(obj as *const *const *const c_void);
        *vtbl.add(index)
    }
    unsafe {
        let dxgi = LoadLibraryA(c"dxgi".as_ptr().cast());
        if dxgi.is_null() {
            return None;
        }
        let create: Create = std::mem::transmute(GetProcAddress(dxgi, c"CreateDXGIFactory1".as_ptr().cast())?);
        let mut factory: *mut c_void = std::ptr::null_mut();
        if create(&iid, &mut factory) != 0 || factory.is_null() {
            return None;
        }
        let enum1: Enum1 = std::mem::transmute(slot(factory, 12));
        let mut out = Vec::new();
        for i in 0..16 {
            let mut adapter: *mut c_void = std::ptr::null_mut();
            if enum1(factory, i, &mut adapter) != 0 {
                break; // DXGI_ERROR_NOT_FOUND: the end
            }
            let get: GetDesc1 = std::mem::transmute(slot(adapter, 10));
            let mut d: Desc1 = std::mem::zeroed();
            if get(adapter, &mut d) == 0 && d.flags & 2 == 0 {
                // not DXGI_ADAPTER_FLAG_SOFTWARE; c_wchar * 128 ends at the first NUL
                let end = d.description.iter().position(|&c| c == 0).unwrap_or(128);
                out.push(serde_json::json!({
                    "name": String::from_utf16_lossy(&d.description[..end]),
                    "vendor_id": d.vendor_id,
                    "device_id": d.device_id,
                    "vram": d.dedicated_video as u64,
                    "luid_high": d.luid_high,
                    "luid_low": d.luid_low,
                }));
            }
            let rel: Release = std::mem::transmute(slot(adapter, 2));
            rel(adapter);
        }
        let rel: Release = std::mem::transmute(slot(factory, 2));
        rel(factory);
        Some(out)
    }
}

#[cfg(not(windows))]
pub fn dxgi_descs() -> Option<Vec<Value>> {
    None
}

/// Every hardware GPU DXGI lists, first = DXGI's default adapter.
pub fn list_adapters() -> Vec<Value> {
    dxgi_descs()
        .unwrap_or_default()
        .iter()
        .filter_map(|d| d.as_object().map(adapter_entry))
        .collect()
}

/// Can NR run on a second GPU here: never, with today's components.
/// `adapters` are the items of the list; non-objects are not adapters.
pub fn second_gpu_nr(adapters: &[Value]) -> Value {
    let hw: Vec<&serde_json::Map<String, Value>> = adapters.iter().filter_map(|a| a.as_object()).collect();
    let one = hw.len() < 2;
    serde_json::json!({
        "possible": false,
        "state": if one { "one_gpu" } else { "no_component" },
        "why": if one { ONE_GPU_WHY } else { SECOND_GPU_WHY },
        "adapters": hw.len(),
        "dlss_cards": hw.iter().filter(|a| a.get("dlss") == Some(&Value::Bool(true))).count(),
    })
}

// The feeder's own adapter lines (DLSS5-Feeder, LogHostAdapter and
// LogAdapterIdentity, and the D3D11 opener's game adapter):
//   [host] device adapter: <name>  LUID HHHHHHHH:LLLLLLLL  PCI ...
//   [feed] private device adapter: <name>  LUID ...
//   [feed] adapter: <name>  LUID ...                    (the game's, D3D11)
static ADAPTER_LINE: OnceLock<Regex> = OnceLock::new();

/// The adapters a feeder log says its devices sit on, in order:
/// (who, name, luid). who: "helper" (host64), "game" (the game's own
/// adapter) or "nr" (the add-on's private NR device). "about to create ...
/// on DXGI's default adapter" names a device that may never exist.
pub fn log_adapters(text: &str) -> Vec<(&'static str, String, String)> {
    let rx = re(&ADAPTER_LINE, r"\[(host|feed)\] (.*?)adapter: (.+?)  LUID ([0-9A-Fa-f]{8}:[0-9A-Fa-f]{8})");
    let mut out = Vec::new();
    for line in dlss5_core::py::splitlines(text) {
        let Some(m) = rx.captures(line) else { continue };
        let pre = &m[2];
        let who = if &m[1] == "host" {
            if pre != "device " {
                continue;
            }
            "helper"
        } else if pre.is_empty() {
            "game"
        } else if pre.ends_with(" device ") && !pre.starts_with("about ") {
            if pre.starts_with("same ") { "game" } else { "nr" }
        } else {
            continue;
        };
        out.push((who, dlss5_core::py::strip(&m[3]).to_string(), m[4].to_ascii_uppercase()));
    }
    out
}

/// One line when the feeder's devices landed on two different GPUs. The
/// frame and the fences do not cross between GPUs (feeder #100), so a split
/// is the cause, whatever the next failure line says.
pub fn adapter_split(text: &str) -> Option<String> {
    let mut seen: Vec<(String, String)> = Vec::new();
    for (_, name, luid) in log_adapters(text) {
        if !seen.iter().any(|(l, _)| *l == luid) {
            seen.push((luid, name));
        }
    }
    if seen.len() < 2 {
        return None;
    }
    let names = seen.iter().map(|(l, n)| format!("{n} ({l})")).collect::<Vec<_>>().join(" and ");
    Some(format!(
        "The feeder's devices are on two GPUs: {names}. They must be on the same one - set the game and dlss5-feed-host64.exe to the same GPU in Settings > System > Display > Graphics."
    ))
}
