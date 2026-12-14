//! core/diagnose/model.py: the shapes and the constants every reader of
//! the diagnosis shares - the Report a diagnosis fills in, the log names,
//! the phrases the add-ons print. It stands on nothing else in the
//! package, so everything else can stand on it.
//!
//! The patterns are Python's `re` patterns; dlss5-core's `Pat` answers
//! search, finditer and sub the way re does (\d, \s, \w and \b by Python's
//! classes, re.I by Python's case table). The original pattern text is
//! kept beside each one (`py`), and the diff checks it against model.py.
//!
//! STANDALONE_LOG, _layer_state and _user_data_roots are what the suite
//! and the replay tools patch; here they are plain functions, and a
//! caller that needs another answer passes its own.
#![allow(clippy::result_large_err)]

use std::sync::LazyLock;

pub use dlss5_core::py::re::{ci, Pat, Tail, M};
use dlss5_core::py::err::{PyErr, PyResult};
use dlss5_core::py::json::{self as pj, J};
use dlss5_core::py::path as pp;

pub const FEED_LOG: &str = "dlss5-feed.log";
/// str(Path("host64") / "dlss5-feed-host.log")
pub const HOST_LOG: &str = "host64\\dlss5-feed-host.log";
pub const RESHADE_LOG: &str = "ReShade.log";

// The bridge's own log, beside the add-on, emptied when it attaches: one
// launch per file. Every pattern below is a format string in the released
// dlss5-bridge.addon64 (1.4.11 and 1.4.12 read byte for byte), and every
// line starts with its "%02u:%02u:%02u.%03u  " clock. Numbers from %.1f are
// read with a comma as well: a C++ add-on's locale is not ours (#69).
pub const BRIDGE_LOG: &str = "dlss5-bridge.log";

pub const MANIFEST: &str = "dlss5-autopilot.json";
pub const OK: &str = "ok";
pub const WARN: &str = "warn";
pub const BAD: &str = "bad";
pub const INFO: &str = "info";
pub const UPSTREAM_ADDON_NAME: &str = "DLSS5 NR Pre-Upscale";
pub const UPSTREAM_PANEL: &str = "'NR Pre-Upscale' tab (neural-upstream)";
pub const NATIVE_ADDON_NAME: &str = "DLSS 5 Neural Rendering";
pub const STANDALONE_ADDON_NAME: &str = "Standalone DLSS-NR + SR";
/// What GITC-Uplift registers as, and the prefix of its own ReShade.log lines.
pub const UPLIFT_ADDON_NAME: &str = "GITC Uplift";
pub const STANDALONE_PANEL: &str = "'Standalone DLSS-NR + SR' add-on tab";
pub const STANDALONE_SESSION: &str = " attached; requested profile=";
pub const STANDALONE_NO_RUNTIME: &str = "required private runtime dependency missing";
pub const FEED_SHADERS: &[&str] = &["dlss5_feed.fx", "lumenite_kernel.fx", "lumenite_quantmotion.fx"];

pub const DEPTH_HINT: &str = "In the ReShade overlay open the Add-ons tab and look at the depth \
buffer list: one has to be selected. If none is, or it switches when \
you change display mode, try 'Use aspect ratio heuristics' set to off \
there. Borderless, display scaling and an in-game render scale below \
100% are the usual reason the buffer stops matching. If one is selected \
and the depth is still flat, tick 'Copy depth buffer before clear \
operations' on the same tab - Mass Effect Legendary Edition needs it.";

pub const COMPILER_FIX: &str = "The game ships its own d3dcompiler_47.dll and it predates Shader Model \
5.1, so the neural pass never compiles - frames still flow, nothing \
changes on screen. Rename that file to d3dcompiler_47.dll.dlss5-off so \
Windows uses the System32 copy; the tool's next install does this by \
itself.";

#[derive(Clone, Debug, PartialEq)]
pub struct Finding {
    pub level: String,
    pub title: String,
    pub detail: String,
}

impl Finding {
    pub fn new(level: &str, title: &str, detail: &str) -> Finding {
        Finding { level: level.into(), title: title.into(), detail: detail.into() }
    }
}

// Everything the diagnosis says when it believes the game has NOT run since
// the install. Proof that it DID run - a sighting, a Windows fault record -
// makes every one of them false, and a correction that reaches the verdict
// and leaves these on the screen is #171's shape. It lives here so the two
// places that prune it cannot drift apart again (gate 1.9.1). "Own files
// changed after the install" is not on it: that finding is evidence the
// game DID run.
pub const NEVER_RAN_SAID: &[&str] = &[
    "has not been started since the install",
    "is older than the install",
    "predates this install",
    "has not been run since installing",
    "play once and check again",
];

/// Does f"{title} {detail}" say the game never ran?
pub fn says_never_ran(title: &str, detail: &str) -> bool {
    let t = format!("{title} {detail}");
    NEVER_RAN_SAID.iter().any(|s| t.contains(s))
}

/// The findings that survive proof that the game ran.
pub fn drop_never_ran(findings: &[Finding]) -> Vec<Finding> {
    findings.iter().filter(|f| !says_never_ran(&f.title, &f.detail)).cloned().collect()
}

#[derive(Clone, Debug, Default, PartialEq)]
pub struct Report {
    pub ran: bool,
    pub verdict: String,
    pub route: String,
    pub findings: Vec<Finding>,
    pub log_time: String,
    /// This verdict rests on there being no log at all: whoever has better
    /// evidence that the game ran (Windows' fault record) must replace it.
    pub never_ran: bool,
    /// There is no install record in this folder. Nothing may date anything
    /// "since the install" - and a log older than it cannot be told from a
    /// new one.
    pub no_record: bool,
}

impl Report {
    pub fn add(&mut self, level: &str, title: &str, detail: &str) {
        self.findings.push(Finding::new(level, title, detail));
    }
}

pub const RESHADE_SESSION: &str = "Initializing crosire's ReShade";

pub const OURS_IN_STACK: &[&str] = &[
    "dlss5-feed.addon64", "dlss5-feed.addon32", "dlss5-feed-helper.addon64",
    "dlss5-feed-host64.exe", "dlss5-feed-host32.exe",
    "renodx-dlss5.addon64", "renodx-dlss.addon64",
    "dlss5-bridge.addon64", "dlss5-dx11-bridge.addon64",
    "nvngx.dll.addon64", "standalone-dlssnr.addon64",
    "gitc-uplift.addon64", "gitc-uplift.addon32",
    "gitc-uplift-helper64.exe",
    "dlssnr_amd.addon64", "dlssnr_amd.addon32", "dlssnr-amd.asi",
];

pub const NGX_IN_STACK: &[&str] = &["nvngx_dlssnr.dll", "_nvngx.dll", "nvngx.dll", "nvngx_dlss.dll", "D3D12Core.dll"];

pub const LEGACY_MANIFESTS: &[&str] = &["dlss5kur-kurulum.json", "dlss5-installer.json"];

pub const OUR_MARKS: &[&str] = &[
    "dlss5-feed.addon64", "dlss5-feed.addon32",
    "dlss5-bridge.addon64", "renodx-dlss5.addon64",
    "dlss5-feed.log", "OptiScaler.ini", "nvngx_dlssnr.dll",
];

// A fallback only. As the answer this hand list rotted: net.py and mfg.py
// were never in it, so a download dying below the installer's frames was
// no crash (the report keeps only a 900-character tail).
pub const INSTALL_FRAMES: &[&str] = &[
    "installer.py", "optiscaler.py", "remix.py", "dxvk.py",
    "vulkan.py", "openxr.py", "feedcfg.py", "reshade_ini.py",
    "emulators.py", "refw.py", "reengine.py", "net.py",
    "sources.py", "mfg.py",
];
/// Reached by the install, and by the window and the scan as well.
pub const SHARED_MODULES: &[&str] = &["games", "gpu", "pe", "update", "log", "prefs", "autotune", "dlss", "anticheat"];

/// Every core module the installer reaches, minus the shared modules, the
/// window and the diagnosis. The Python reads this from the installer's
/// bytecode at run time; a Rust build has no bytecode, so this is the
/// answer that read gives on the 3.0.0 tree (amdnr and child; probe and
/// watch; selfupdate is skipped - child reaches it for one clean
/// environment and its own frames are the update check) (the diff compares
/// the two while the Python ships).
pub const INSTALL_MODULES: &[&str] = &[
    "amdnr", "child", "community", "dxvk", "emulators", "feedcfg", "gpupref", "installer", "mfg", "net", "openxr",
    "optiscaler", "ownfg", "probe", "reengine", "refw", "remix", "reshade_ini", "sources", "verdicts", "vulkan",
    "watch", "wincrash",
];

pub fn install_modules() -> &'static [&'static str] {
    INSTALL_MODULES
}

/// The answer when the installer's imports cannot be read: the hand list.
pub fn install_modules_fallback() -> Vec<String> {
    let mut v: Vec<String> = INSTALL_FRAMES
        .iter()
        .map(|f| f[..f.len() - 3].to_string())
        .filter(|m| !SHARED_MODULES.contains(&m.as_str()))
        .collect();
    v.sort();
    v.dedup();
    v
}

pub const CRASH_CAUSES: &[(&str, &str)] = &[
    // urllib wraps the socket error, so the class name is usually gone by
    // the time this reads the line: match what is left of it (#213).
    ("getaddrinfo", "this PC could not look up the download's address"),
    ("gaierror", "this PC could not look up the download's address"),
    // By the code, ahead of the words: the WinError text is in the PC's own
    // language (#26 is German), and #438's EOF line also says "SSL".
    ("winerror 10013", "Windows blocked this tool's connection"),
    ("unexpected_eof", "the connection was cut off during the download"),
    ("eof occurred in violation", "the connection was cut off during the download"),
    ("winerror 10054", "the connection was reset part way through"),
    ("winerror 10060", "the download timed out"),
    ("winerror 10061", "the download server refused the connection"),
    ("ssl", "the secure connection to the download failed"),
    ("timed out", "the download timed out"),
    ("connectionreset", "the connection was reset part way through"),
    ("connectionrefused", "the download server refused the connection"),
    ("connection", "the download could not reach the internet"),
    ("urlerror", "the download could not reach the internet"),
    ("httperror", "the download server answered with an error"),
    ("permissionerror", "Windows refused a file the install had to write"),
    ("filenotfounderror", "a file the install expected was not there"),
    // "[WinError 112] There is not enough space on the disk" / "[Errno 28]
    // No space left on device": a full drive was answered with "Windows
    // refused a file" before these.
    ("no space left", "the drive filled up"),
    ("not enough space", "the drive filled up"),
    ("errno 28", "the drive filled up"),
    ("winerror 112", "the drive filled up"),
    ("oserror", "Windows would not let the install finish a file"),
    ("memoryerror", "this PC ran out of memory during the install"),
];

pub const CORE_NAMES: &[&str] = &["nvngx_dlssnr.dll"];
pub const OPTI_LOG: &str = "OptiScaler.log";
pub const INPUT_SEEN: &[&str] = &[
    "context created", "hk_ffxFsr2", "hk_ffxFsr3", "hk_ffxCreateContext", "hk_xess", "XeSS Version:", "libxess.dll found",
];
pub const INPUT_NEVER: &[&str] = &["libxess.dll not found!", "disabling FSR2 hooks!"];
pub const VULKAN_LAYER: &str = "(vulkan layer)";

/// (any ReShade layer active, one this game's architecture can load).
/// `man` is the install record; a value that is not a dict raises
/// AttributeError as man.get does.
pub fn layer_state(v: &dlss5_vulkan::Vulkan, man: &J) -> PyResult<(bool, bool)> {
    let J::Dict(d) = man else {
        return Err(PyErr::new("AttributeError", "object has no attribute 'get'"));
    };
    // FIXED (diagnose-bitness): "bitness": "32" (text, hand-edited) is 32;
    // core/ compared it with the number and read it as 64-bit.
    let x64 = !d.get_str("bitness").is_some_and(|b| {
        pj::py_eq(b, &J::Int(dlss5_core::py::int::PyInt::from_i64(32)))
            || matches!(b, J::Str(t) if dlss5_core::py::strip(t) == "32")
    });
    Ok((v.existing_registration().is_some(), v.registered_for(x64)?.is_some()))
}

pub const RAN_LOOK: &[&str] = &[
    "", "Saved/Logs", "Saved/SaveGames", "Saved/Config/WindowsClient",
    "Saved/Config/Windows", "Saved", "Logs", "logs", "Config",
    "config", "SavedGames", "profiles", "Profiles", "UserData",
    "savegames",
];
pub const RAN_PARENTS: i64 = 3;
pub const RAN_ENTRIES: i64 = 4000;
pub const RAN_PER_DIR: i64 = 400;
pub const RAN_SECONDS: f64 = 1.0;
/// A set in the Python: membership only, no order.
pub const RAN_SKIP: &[&str] = &[
    "reshade.log", "dlss5-feed.log", "optiscaler.log",
    "standalone-dlssnr.log", "dlss5-autopilot.json",
    "dlss5-feed-host64.log", "reshade.ini", "reshadepreset.ini",
    "dlss5-feed.cfg", "dlss5-feed-crash.dmp",
    // the dlss page's record: written by the tool, not the game
    "dlss5-dlss-update.json",
];
pub const RAN_SKIP_SUFFIX: &[&str] = &[".dlss5-autopilot-backup", ".tmp"];
// Anywhere in the name, not only at its end: the dlss page keeps the game's
// own runtime as `.dlss5-dlss-original`, sets one aside as
// `.dlss5-dlss-displaced-<time>` and copies through `.dlss5-dlss-part`. A
// fresh one of those read as "the game ran and loaded nothing".
pub const RAN_SKIP_PART: &[&str] = &[".dlss5-dlss-"];
pub const RAN_NOT_EVIDENCE: &[&str] = &[
    ".dll", ".addon64", ".addon32", ".fx", ".fxh", ".asi",
    ".json", ".7z", ".zip", ".pdb",
    // An executable's timestamp moves when the store updates the game,
    // which is not a session: Crimson Desert answered with its own .exe.
    ".exe",
];
pub const RAN_MARGIN: f64 = 60.0;
pub const RAN_CONTAINERS: &[&str] = &[
    "binaries", "win64", "win32", "wingdk", "winarm64", "bin",
    "bin64", "x64", "x86", "retail", "shipping", "game",
];
pub const RAN_NOT_A_NAME: &[&str] = &[
    "binaries", "win64", "win32", "wingdk", "winarm64", "bin",
    "bin64", "x64", "x86", "retail", "shipping", "game",
    "common", "steamapps", "steamlibrary", "steam", "epic games", "gog galaxy",
    "gog games", "ubisoft", "ubisoft game launcher", "origin games", "ea games",
    "ea", "battle.net", "riot games", "amazon games", "xboxgames",
    "program files", "program files (x86)", "games", "program data",
];

fn env_str(k: &str) -> Option<String> {
    std::env::var_os(k).map(|v| v.to_string_lossy().into_owned())
}

/// Path.home(), or None where Python raises RuntimeError ("~" unexpanded).
fn home() -> Option<String> {
    let h = pp::home().to_string_lossy().into_owned();
    (h != "~").then_some(h)
}

/// Where engines keep per-user game data on Windows.
pub fn user_data_roots() -> Vec<String> {
    let mut roots = Vec::new();
    let local = env_str("LOCALAPPDATA").filter(|s| !s.is_empty());
    let app = env_str("APPDATA").filter(|s| !s.is_empty());
    if let Some(l) = &local {
        roots.push(pp::pathlib_str(l));
        roots.push(pp::pathlib_str(&format!("{l}Low")));
    }
    if let Some(a) = &app {
        roots.push(pp::pathlib_str(a));
    }
    if let Some(h) = home() {
        roots.push(pp::pjoin_all(&h, &["Documents", "My Games"]));
        roots.push(pp::pjoin_all(&h, &["Saved Games"]));
    }
    roots
}

/// STANDALONE_LOG: (LOCALAPPDATA or home) \ RHI \ Logs \ standalone-dlssnr.log.
/// The Python fixes it at import; this reads the environment when called.
/// Err(RuntimeError) where Path.home() cannot name a folder.
/// The user's LocalAppData folder from Windows itself (no environment).
#[cfg(windows)]
pub fn known_local_appdata() -> Option<String> {
    use windows_sys::Win32::System::Com::CoTaskMemFree;
    use windows_sys::Win32::UI::Shell::{FOLDERID_LocalAppData, SHGetKnownFolderPath};
    let mut p: windows_sys::core::PWSTR = std::ptr::null_mut();
    let hr = unsafe { SHGetKnownFolderPath(&FOLDERID_LocalAppData, 0, std::ptr::null_mut(), &mut p) };
    if hr != 0 || p.is_null() {
        if !p.is_null() {
            unsafe { CoTaskMemFree(p as *const _) };
        }
        return None;
    }
    let len = (0..).take_while(|&i| unsafe { *p.add(i) } != 0).count();
    let s = String::from_utf16_lossy(unsafe { std::slice::from_raw_parts(p, len) });
    unsafe { CoTaskMemFree(p as *const _) };
    (!s.is_empty()).then_some(s)
}
#[cfg(not(windows))]
pub fn known_local_appdata() -> Option<String> {
    None
}

pub fn standalone_log() -> PyResult<String> {
    // FIXED (diagnose-standalone-log): with no LOCALAPPDATA and no home in
    // the environment core/ raised RuntimeError at import and the whole
    // diagnosis failed to load; Windows still knows the folder.
    let base = match env_str("LOCALAPPDATA").filter(|s| !s.is_empty()) {
        Some(l) => l,
        None => match home().or_else(known_local_appdata) {
            Some(h) => h,
            None => return Err(PyErr::new("RuntimeError", "Could not determine home directory.")),
        },
    };
    Ok(pp::pjoin_all(&base, &["RHI", "Logs", "standalone-dlssnr.log"]))
}

pub const RESHADE_KEEP: &[&str] = &[
    "WARN", "ERROR", "Registered add-on", "CreateSwapChain",
    "Direct3DCreate9", "Exiting", "EvaluateFeature",
    // GITC-Uplift's INFO lines its reader decides on (2.0.0 writes
    // "registered (build N, ReShade API ...)", #1001)
    "registered (ReShade API", "registered (build ", "NR ran on the game's frame",
    "NR running: ", "NR diagnostic: enabled ", "soon after NR ran", "while NR ran",
    // and its switch: 2.0.0+ turns NR off at start without
    // [Uplift] StartEnabled=1, and says so
    "NR starts disabled: ", "Enabled set to ", "Hotkey: NR ",
];
pub const RESHADE_GOT_GOING: &[&str] = &[
    "registered add-on", "redirecting", "initialized runtime",
    "swap chain", "swapchain", "compiled", "exiting", "effect", "created",
];
pub const RESHADE_STARTED: &str = "initializing crosire";
pub const RESHADE_FIRM: &[&str] = &["EvaluateFeature"];
pub const RESHADE_ALSO: &[&str] = &["Registered add-on"];
/// The two lines that tell a Direct3D 9 device from a DXGI swap chain.
pub const RESHADE_DECIDES: &[&str] = &[
    "Direct3DCreate9", "CreateSwapChain",
    "registered (ReShade API", "registered (build ", "NR ran on the game's frame",
    "NR running: ", "NR diagnostic: enabled ",
];
pub const PROVIDER_FX: &[(i64, &str)] = &[(2, "vort_Motion.fx"), (3, "lumenite_Kernel.fx"), (4, "lumenite_QuantMotion.fx")];
pub const RR_RUNTIME: &str = "nvngx_dlssd.dll";
pub const BACKUP_SUFFIX: &str = ".dlss5-autopilot-backup";

// ---------------------------------------------------------------- patterns

macro_rules! pat {
    ($name:ident, $py:expr) => {
        pub static $name: LazyLock<Pat> = LazyLock::new(|| Pat::new($py, $py, Tail::None));
    };
    ($name:ident, $py:expr, $rust:expr, $tail:expr) => {
        pub static $name: LazyLock<Pat> = LazyLock::new(|| Pat::new($py, $rust, $tail));
    };
}

pat!(
    BRIDGE_ATTACHED,
    r"^(\d\d:\d\d:\d\d\.\d{3})\s+dlss5-bridge (\S+) \(built [^)\n]*\) attached\.",
    r"(?m)^(\d\d:\d\d:\d\d\.\d{3})\s+dlss5-bridge (\S+) \(built [^)\n]*\) attached\.",
    Tail::None
);
// "[bridge] frame %llu delivered (%ux%u)" at frame 1 and every 1800, the
// synthetic path's D3D12 and Vulkan spellings, CountDelivered's
// "[bridge] %ld frames delivered so far." every 600 (the running count), and
// the Vulkan mirror's "[vkmirror] frame %llu recorded (...)" - that path
// writes no "delivered" line of its own (gate 2.0.7).
pat!(
    BRIDGE_FRAME,
    r"\[(?:bridge|synth)\] (?:(?:D3D12 |Vulkan )?frame (\d+) delivered|(\d+) frames delivered so far\.)|\[vkmirror\] frame (\d+) recorded"
);
// The game called DLSS in this launch: a feature was built or refused, an
// evaluate failed, or the unload summary counted evaluates. "Turn DLSS on"
// is the wrong answer to a log with any of these (gate 2.0.7).
pat!(
    BRIDGE_CALLED,
    r"\[bridge\] (?:evaluate failed with result|CreateFeature failed with result|feature ready)|EvaluateFeature calls: [1-9]|\[vkmirror\] frame \d+ recorded"
);
// NGX's answer when it would not build the game's feature; the bridge goes on
// without a "stopped:" line (bridge.inc CreateFeature).
pat!(BRIDGE_CREATE_FAILED, r"\[bridge\] CreateFeature failed with result (0x[0-9A-Fa-f]{8}), (\S+)");
// "[bridge] %.0f frames: bridge CPU %.2f ms/frame | frame interval %.2f ms (%.1f fps)"
pat!(
    BRIDGE_STATS,
    r"\[bridge\] (\d+) frames: bridge CPU [\d.,]+ ms/frame \| frame interval [\d.,]+ ms \(([\d.,]+) fps\)"
);
pat!(BRIDGE_STOP0, r"stopped: (.+?)\. The game renders normally");
pat!(BRIDGE_STOP1, r"\[bridge\] (evaluate raised exception 0x[0-9A-Fa-f]{8}) -- disabling");
pat!(
    BRIDGE_STOP2,
    r"\[synth\] (the D3D12 evaluate raised exception 0x[0-9A-Fa-f]{8}) after \d+ delivered frames"
);
pat!(
    BRIDGE_STOP3,
    r"\[synth\] (?:optical flow: )?(the (?:driver's optical flow engine|session on the private D3D11 device) has stopped)"
);
// VkmRefuse: the Vulkan mirror stands down for the rest of the session and
// forwards the game's own DLSS; it never goes through BridgeDisable.
pat!(BRIDGE_STOP4, r"\[vkmirror\] (.+?)\. The game's own DLSS was forwarded");

/// The lines after which the bridge delivers nothing more, and the reason
/// each gives. "stopped: %s. The game renders normally" is BridgeDisable's
/// own line - every way the bridge turns itself off goes through it.
pub fn bridge_stops() -> [&'static Pat; 5] {
    [&BRIDGE_STOP0, &BRIDGE_STOP1, &BRIDGE_STOP2, &BRIDGE_STOP3, &BRIDGE_STOP4]
}

// A fault that stops nothing on its own: three in a row turn the bridge off,
// and that is said with the "stopped:" line above.
pat!(BRIDGE_FAILED, r"\[bridge\] evaluate failed with result (0x[0-9A-Fa-f]{8}), (\S+)");
// "[bridge]   it faulted in %ls" / "[synth]   it faulted in %ls": the module
// that owned the faulting address, logged just before the stop it caused.
pat!(BRIDGE_FAULTED, r"\[(?:bridge|synth)\]\s+it faulted in ([^\r\n]+)");
// The crash handler's block, written in the launch it happened in. The next
// launch reprints it without this marker, under "The previous run crashed".
pat!(
    BRIDGE_CRASH,
    "### CRASH RECORDED ###[^\\n]*\\n(?:[^\\n]*\\n){0,3}?[^\\n]*exception (0x[0-9A-Fa-f]{8})[^\\n]*\\n(?:[^\\n]*\\bin: ([^\\n]+))?",
    r"### CRASH RECORDED ###[^\n]*\n(?:[^\n]*\n){0,3}?[^\n]*exception (0x[0-9A-Fa-f]{8})[^\n]*\n",
    Tail::OptRestOfLine("in: ")
);
// ReShade's own line for the bridge add-on, which ties the bridge's log to
// ReShade's session: the bridge writes "attached." just after it registers.
pat!(
    BRIDGE_REGISTERED,
    r#"^(\d\d:\d\d:\d\d[:.]\d{3})[^\n]*Registered add-on \"DLSS 5 Bridge"#,
    r#"(?m)^(\d\d:\d\d:\d\d[:.]\d{3})[^\n]*Registered add-on "DLSS 5 Bridge"#,
    Tail::None
);
// 1.18.0-beta prints "attached%s." - a suffix such as "; loader notifications
// unavailable, ..." can sit between the word and the full stop.
pat!(
    FEED_SESSION,
    r"^[\d:.]+\s+dlss5-feed\S*\s[^\n]*attached[.;]",
    r"(?m)^[\d:.]+\s+dlss5-feed\S*\s[^\n]*attached[.;]",
    Tail::None
);
/// re.I
pub static FEED_GOT_RUNTIME: LazyLock<Pat> = LazyLock::new(|| {
    let rust = format!(
        r"{}|{}\w+{}|{}|{}|{}|{}|{}|{}\d+",
        ci("effect runtime"),
        ci("runtime "),
        ci(" initialis"),
        ci("effects:"),
        ci("technique"),
        ci("building:"),
        ci("feature ready"),
        ci("session ready"),
        ci("frame "),
    );
    Pat::new(
        r"effect runtime|runtime \w+ initialis|effects:|technique|building:|feature ready|session ready|frame \d+",
        &rust,
        Tail::None,
    )
});
pat!(DISPATCH_MS, r"\d+(?:[.,]\d+)?\s*ms\b", r"\d+(?:[.,]\d+)?\s*ms", Tail::WordEnd);
pat!(HOOK_ADDRESSES, r" with 0x[0-9A-Fa-f]+ => 0x[0-9A-Fa-f]+");
pat!(
    SCAN_NOISE,
    r"scan \S+: \d+ found|is not readable yet|an earlier install is recorded in|the store names|could not read |no executable under|inspected .+ in [\d.]+s|checked .+ in [\d.]+s|scan: .+ is the same executable|stopped looking for"
);

/// Every pattern by its model.py name.
pub fn patterns() -> Vec<(&'static str, &'static Pat)> {
    vec![
        ("_BRIDGE_ATTACHED", &BRIDGE_ATTACHED),
        ("_BRIDGE_FRAME", &BRIDGE_FRAME),
        ("_BRIDGE_CALLED", &BRIDGE_CALLED),
        ("_BRIDGE_CREATE_FAILED", &BRIDGE_CREATE_FAILED),
        ("_BRIDGE_STATS", &BRIDGE_STATS),
        ("_BRIDGE_STOPS[0]", &BRIDGE_STOP0),
        ("_BRIDGE_STOPS[1]", &BRIDGE_STOP1),
        ("_BRIDGE_STOPS[2]", &BRIDGE_STOP2),
        ("_BRIDGE_STOPS[3]", &BRIDGE_STOP3),
        ("_BRIDGE_STOPS[4]", &BRIDGE_STOP4),
        ("_BRIDGE_FAILED", &BRIDGE_FAILED),
        ("_BRIDGE_FAULTED", &BRIDGE_FAULTED),
        ("_BRIDGE_CRASH", &BRIDGE_CRASH),
        ("_BRIDGE_REGISTERED", &BRIDGE_REGISTERED),
        ("_FEED_SESSION", &FEED_SESSION),
        ("_FEED_GOT_RUNTIME", &FEED_GOT_RUNTIME),
        ("_DISPATCH_MS", &DISPATCH_MS),
        ("_HOOK_ADDRESSES", &HOOK_ADDRESSES),
        ("_SCAN_NOISE", &SCAN_NOISE),
    ]
}
