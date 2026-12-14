//! core/wincrash.py: what Windows itself recorded when the game closed.
//!
//! Split in two: `fetch` asks Windows (the same PowerShell Get-WinEvent
//! command the Python runs, same timeout), `parse` reads its text. Nothing
//! here writes to the event log or the registry.

use std::sync::OnceLock;

use dlss5_core::py;
use dlss5_core::py::chars::WORD_CLASS;
use dlss5_core::py::int::PyInt;
#[cfg(windows)]
use dlss5_core::winreg;
use regex::Regex;
use serde::Serialize;

// Application Error covers native crashes; .NET Runtime and Application
// Hang are the other two a game can end up in. Windows Error Reporting's
// own provider repeats them, so it is left out.
pub const PROVIDERS: [&str; 3] = ["Application Error", ".NET Runtime", "Application Hang"];
pub const TIMEOUT_SECS: u64 = 8;

/// The file name alone, lower case.
///
/// Windows puts a bare module name in some events and the full path in
/// others (#480 GettingUp.exe, #171 GTA5.exe).
pub fn base(name: &str) -> String {
    let t = name.replace('\\', "/");
    let last = t.rsplit('/').next().unwrap_or("");
    py::strip(last).to_lowercase()
}

#[derive(Clone, Debug, PartialEq, Serialize)]
pub struct Crash {
    pub when: String,
    pub exe: String,
    pub module: String,
    pub code: String,
    pub provider: String,
}

impl Crash {
    /// Certainly a file this tool put there. `written` is the install
    /// record's own file list (a name list missed the MFG unlock, the ASI
    /// loader, REFramework and DXVK).
    pub fn ours(&self, written: &[String]) -> bool {
        let m = base(&self.module);
        if !m.is_empty() && written.iter().any(|w| base(w) == m) {
            return true;
        }
        m.contains("reshade")
            || m.contains("dlss5")
            || m.contains("renodx")
            || m.contains("optiscaler")
            || m.starts_with("nvngx")
    }

    /// The name this install's proxy uses - and also a Windows DLL.
    pub fn ambiguous(&self, proxy: &str) -> bool {
        !proxy.is_empty() && base(&self.module) == base(proxy) && !self.ours(&[])
    }
}

/// The PowerShell command line's script, with the code-page pin in front.
pub fn script(days: i64) -> String {
    let providers = PROVIDERS.iter().map(|p| format!("'{p}'")).collect::<Vec<_>>().join(",");
    format!(
        "$ErrorActionPreference='SilentlyContinue';\
Get-WinEvent -FilterHashtable @{{LogName='Application';\
ProviderName=@({providers});StartTime=(Get-Date).AddDays(-{days})}} \
-MaxEvents 60 | \
ForEach-Object {{ $p=$_.Properties; \
($_.TimeCreated.ToUniversalTime().ToString('s')) + '|' + \
$_.ProviderName + '|' + \
(($p | ForEach-Object {{ $_.Value }}) -join '~') }}"
    )
}

/// (a) Run one PowerShell command with no profile and a hard timeout.
///
/// Event text is written by whatever produced the event, in whatever the
/// machine's code page is (a Turkish cp1254 console killed the Python on
/// the first try): both ends are pinned to UTF-8 and anything still
/// undecodable is replaced. Newlines come back the way Python's text mode
/// gives them: \r\n and \r turn into \n.
#[cfg(windows)]
pub fn ps(script: &str) -> String {
    use std::io::Read;
    use std::os::windows::process::CommandExt;
    use std::process::{Command, Stdio};
    use std::time::{Duration, Instant};
    const CREATE_NO_WINDOW: u32 = 0x0800_0000;
    let full = format!("[Console]::OutputEncoding=[System.Text.Encoding]::UTF8; {script}");
    let child = Command::new("powershell")
        .args(["-NoProfile", "-NonInteractive", "-Command", &full])
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::null())
        .creation_flags(CREATE_NO_WINDOW)
        .spawn();
    let Ok(mut child) = child else { return String::new() };
    let mut so = child.stdout.take().expect("piped");
    let reader = std::thread::spawn(move || {
        let mut v = Vec::new();
        let _ = so.read_to_end(&mut v);
        v
    });
    let t0 = Instant::now();
    loop {
        match child.try_wait() {
            Ok(Some(_)) => break,
            Ok(None) if t0.elapsed() < Duration::from_secs(TIMEOUT_SECS) => {
                std::thread::sleep(Duration::from_millis(15))
            }
            _ => {
                let _ = child.kill();
                let _ = child.wait();
                return String::new();
            }
        }
    }
    let bytes = reader.join().unwrap_or_default();
    String::from_utf8_lossy(&bytes).replace("\r\n", "\n").replace('\r', "\n")
}

#[cfg(not(windows))]
pub fn ps(_script: &str) -> String {
    String::new()
}

fn exe_re() -> &'static Regex {
    static R: OnceLock<Regex> = OnceLock::new();
    // Python's \w (WORD_CLASS), not Rust's word class
    R.get_or_init(|| Regex::new(&format!(r"^[{WORD_CLASS} .\-()+]{{1,120}}$")).unwrap())
}

/// Python's int(str): whitespace, a sign, digits with single underscores,
/// as a float to keep huge values. Err is "ValueError".
pub fn py_int_str(s: &str) -> Result<f64, &'static str> {
    PyInt::parse_str(s).map(|i| i.to_string().parse().unwrap_or(0.0))
}

/// calendar.timegm(time.strptime(s, "%Y-%m-%dT%H:%M:%S")); None where
/// Python raises ValueError.
pub fn utc_stamp(s: &str) -> Option<i64> {
    let (y, mo, d, h, mi, se) = dlss5_core::py::time::strptime_ymd_hms(s, "T")?;
    Some(dlss5_core::py::time::timegm(y, mo, d, h, mi, se))
}

/// `since` as Python sees it: falsy, a number, or a truthy thing that is
/// not a number (TypeError once it is subtracted from).
#[derive(Clone, Copy, Debug)]
pub enum Since {
    Off,
    At(f64),
    NotANumber,
}

fn ends_module(f: &str) -> bool {
    let l = f.to_lowercase();
    [".dll", ".exe", ".sys", ".addon64", ".addon32"].iter().any(|e| l.ends_with(e))
}

fn code_re() -> &'static Regex {
    static R: OnceLock<Regex> = OnceLock::new();
    R.get_or_init(|| Regex::new(r"^[0-9A-Fa-f]{8}$").unwrap())
}

/// (b) The newest crash in Get-WinEvent's text for `exe` (already
/// stripped and checked). Err is a Python exception class.
pub fn parse(out: &str, exe: &str, since: Since) -> Result<Option<Crash>, &'static str> {
    let exe_l = exe.to_lowercase();
    for line in py::splitlines(out) {
        let parts: Vec<&str> = py::strip(line).splitn(3, '|').collect();
        if parts.len() != 3 {
            continue;
        }
        let (when, provider, rest) = (parts[0], parts[1], parts[2]);
        let fields: Vec<&str> = rest.split('~').collect();
        if !fields.iter().take(2).any(|f| py::strip(f).to_lowercase() == exe_l) {
            continue;
        }
        // FIXED (wincrash-hang): an Application Hang (1002) is not a crash.
        // Its field 5 is the exe's full path, so the module test below read
        // every hang as "faulting in its own code (no code)", and a newer
        // hang hid the real crash from before it.
        if provider == "Application Hang" {
            continue;
        }
        match since {
            // FIXED (wincrash-since): a `since` that is not a number is no
            // install time at all; it used to raise TypeError.
            Since::Off | Since::NotANumber => {}
            Since::At(s) => {
                // The string is already UTC (time.mktime read it as local
                // and was an hour out all winter in most of Europe).
                // FIXED (wincrash-since): an event whose date cannot be read
                // cannot be shown to be after the install, so it is not
                // evidence about it (it used to skip the filter).
                match utc_stamp(when) {
                    Some(stamp) if (stamp as f64) >= s - 60.0 || s.is_nan() => {}
                    _ => continue,
                }
            }
        }
        // Application Error's own field order: exe, version, stamp, module,
        // version, stamp, exception code, offset, pid, ... The code is bare
        // hex, read by position and then checked. A ReShade add-on is a DLL
        // with its own extension - leaving .addon64/.addon32 off hid exactly
        // the "this is ours" case.
        let module = fields.iter().skip(3).take(3).find(|f| ends_module(f)).copied().unwrap_or("");
        // An Application Hang carries no module at all; one hang must not
        // hide the crash that actually explains the evening.
        if module.is_empty() {
            continue;
        }
        let mut code = String::new();
        if fields.len() > 6 {
            let c = py::strip(fields[6]);
            if code_re().is_match(c) {
                code = format!("0x{}", c.to_ascii_uppercase());
            }
        }
        return Ok(Some(Crash {
            when: when.replace('T', " "),
            exe: exe.to_string(),
            module: module.to_string(),
            code,
            provider: provider.to_string(),
        }));
    }
    Ok(None)
}

/// last_crash with the fetch passed in, so (b) can be fed recorded text.
/// `exe` is already `(exe_name or "").strip()`; `days` is int(within_days)
/// or the exception it raised (raised only after the name passed).
pub fn last_crash_with(
    exe: &str,
    since: Since,
    days: Result<f64, &'static str>,
    fetch: impl FnOnce(&str) -> String,
) -> Result<Option<Crash>, &'static str> {
    if exe.is_empty() || !exe_re().is_match(exe) {
        return Ok(None);
    }
    let d = days?.clamp(1.0, 60.0) as i64;
    let out = fetch(&script(d));
    parse(&out, exe, since)
}

/// The newest crash Windows recorded for `exe_name`, or None.
pub fn last_crash(exe_name: &str, since: f64, within_days: i64) -> Option<Crash> {
    let s = if since != 0.0 { Since::At(since) } else { Since::Off };
    last_crash_with(py::strip(exe_name), s, Ok(within_days as f64), ps).ok().flatten()
}

// Windows' own runtime libraries: a fault in one says who was called.
const SHARED_RUNTIME: [&str; 7] = [
    "ucrtbase.dll",
    "msvcrt.dll",
    "vcruntime140.dll",
    "vcruntime140_1.dll",
    "msvcp140.dll",
    "ntdll.dll",
    "kernelbase.dll",
];

// The proxy names (dxgi.dll, d3d9.dll...) are not here: they are ReShade's,
// DXVK's or OptiScaler's depending on the route.
const MADE_BY_EXACT: [(&str, &str); 2] = [
    // the standalone route's caller bridge, and OptiScaler's forwarder: both
    // start with "nvngx" and neither is NVIDIA's
    ("nvngx.dll", "DLSS5-ReShade-AIO (standalone-dlssnr)"),
    ("nvngx.dll_dlssnr.dll", "OptiScaler"),
];
const MADE_BY: [(&str, &str); 12] = [
    ("dlss5-feed", "DLSS5-Feeder"),
    ("vklayer_feed", "DLSS5-Feeder"),
    ("dlss5-dx11-bridge", "dlss5-bridge"),
    ("renodx", "renodx-dlss5"),
    ("standalone-dlssnr", "DLSS5-ReShade-AIO (standalone-dlssnr)"),
    ("dlss5-bridge", "dlss5-bridge"),
    ("nvngx.dll.addon", "neural-upstream"),
    ("reshade", "ReShade"),
    ("optiscaler", "OptiScaler"),
    ("rtx40mfg", "RTX40MFG-Unlock"),
    ("mfgunlocker", "RTX40MFG-Unlock"),
    ("nvngx", "NVIDIA's DLSS runtime"),
];

/// The project whose file `module` is, or "" when the name says nothing.
pub fn made_by(module: &str) -> String {
    let low = base(module);
    if let Some((_, who)) = MADE_BY_EXACT.iter().find(|(k, _)| *k == low) {
        return who.to_string();
    }
    MADE_BY.iter().find(|(k, _)| low.starts_with(k)).map(|(_, w)| w.to_string()).unwrap_or_default()
}

/// (title, detail) for the report, or None when there is nothing to say.
pub fn describe(c: Option<&Crash>, proxy: &str, written: &[String]) -> Option<(String, String)> {
    let c = c?;
    if c.module.is_empty() {
        return None;
    }
    let where_ = if c.when.is_empty() { "an unrecorded time".to_string() } else { format!("{} UTC", c.when) };
    let code = if c.code.is_empty() { "no code" } else { &c.code };
    let title = format!("Windows recorded {} faulting in {} ({}).", c.exe, c.module, code);
    if base(&c.module) == base(&c.exe) {
        return Some((
            format!("Windows recorded {} faulting in its own code ({}).", c.exe, code),
            format!(
                "The crash was inside the game itself, not in anything this \
tool loaded, at {where_}. That does not clear the install - \
a hook can push a game into its own bad path - but it means \
the fault is not in our module. Uninstalling and starting \
the game once is the fastest way to tell the two apart."
            ),
        ));
    }
    // The ambiguous case FIRST: the event names a module, not a path, so
    // "it is in our file list" is not proof it was our copy. Testing
    // ownership first made this branch unreachable.
    if c.ambiguous(proxy) {
        return Some((
            title,
            format!(
                "That is the name this install writes beside the game \
({proxy}), and it is also the name of a Windows system \
DLL - the event does not say which copy faulted, at \
{where_}. If it was ours, press 'report a bug'. To tell \
them apart: uninstall from here and start the game once. \
A fault in the same place with our file gone is the \
driver's or the game's."
            ),
        ));
    }
    if c.ours(written) {
        // Every file this tool installs is another project's (#511:
        // dlss5-feed.addon32 was called "ours to fix").
        let who = made_by(&c.module);
        let tail = if !who.is_empty() {
            format!(
                " - {who}'s code, which this tool installs. That is where \
it faulted; the cause can still be another file in the \
same process that called it. Press 'report a bug' so the \
module, the exception code and the route go in together; \
another build or route can be tried here."
            )
        } else {
            ". Press 'report a bug' so the module, the exception code \
and the route go in together."
                .to_string()
        };
        return Some((title, format!("That module is part of this install, at {where_}{tail}")));
    }
    if SHARED_RUNTIME.contains(&base(&c.module).as_str()) {
        // The event names who was called, not who called (#987, #289).
        return Some((
            title,
            format!(
                "{} is a Windows or Visual C++ runtime library that \
every module in the process calls, so the event names it, \
not the caller, at {where_}. The last lines of the add-on logs \
before that time may point to the caller. To tell ours apart \
from the game's: uninstall from here and start the game once.",
                c.module
            ),
        ));
    }
    Some((
        title,
        format!(
            "That module is neither the game's executable nor anything this \
tool installs, at {where_} - an overlay, a driver component or \
another mod. Close overlays (RivaTuner, Discord, GeForce \
Experience) and try again; if it persists, that module is the \
one to chase."
        ),
    ))
}

// How Windows starts an executable. An elevated process gets none of the
// Vulkan layers registered per user, so a DXVK game that starts elevated
// runs DXVK and never ReShade (#400, #348, #238).
pub const COMPAT_LAYERS: &str = r"Software\Microsoft\Windows NT\CurrentVersion\AppCompatFlags\Layers";

/// Is this process running as administrator? False when it cannot tell.
pub fn elevated() -> bool {
    #[cfg(windows)]
    unsafe {
        windows_sys::Win32::UI::Shell::IsUserAnAdmin() != 0
    }
    #[cfg(not(windows))]
    false
}

/// Every (name, str(value)) under one view of COMPAT_LAYERS, or None when
/// the key does not open.
#[cfg(windows)]
fn enum_layers(hive: winreg::HKEY, view: u32) -> Option<Vec<(String, String)>> {
    use windows_sys::Win32::System::Registry::KEY_READ;
    let k = winreg::open(hive, COMPAT_LAYERS, KEY_READ | view).ok()?;
    Some(winreg::enum_values(&k).into_iter().map(|(n, v)| (n, v.py_str())).collect())
}

/// The compatibility flags Windows applies to this exe, and where.
/// "RUNASADMIN (per user)" when the exe is set to run as administrator;
/// both registry views are read for the machine-wide one, because a 32-bit
/// writer lands in the other.
pub fn start_flags(exe_path: &str) -> String {
    #[cfg(windows)]
    {
        use windows_sys::Win32::System::Registry::*;
        if exe_path.is_empty() {
            return String::new();
        }
        let want = exe_path.to_lowercase();
        let mut found: Vec<String> = Vec::new();
        let views = [
            (HKEY_CURRENT_USER, 0u32, "per user"),
            (HKEY_LOCAL_MACHINE, KEY_WOW64_64KEY, "all users"),
            (HKEY_LOCAL_MACHINE, KEY_WOW64_32KEY, "all users"),
        ];
        for (hive, view, label) in views {
            let Some(vals) = enum_layers(hive, view) else { continue };
            for (name, value) in vals {
                if name.to_lowercase() != want {
                    continue;
                }
                let flags = value
                    .split(py::isspace)
                    .filter(|w| !w.is_empty() && *w != "~")
                    .collect::<Vec<_>>()
                    .join(" ");
                let item = format!("{flags} ({label})");
                if !flags.is_empty() && !found.contains(&item) {
                    found.push(item);
                }
            }
        }
        found.join("; ")
    }
    #[cfg(not(windows))]
    {
        let _ = exe_path;
        String::new()
    }
}

/// Does a start_flags() answer make every start of the exe elevated?
pub fn runs_as_admin(flags: &str) -> bool {
    flags.to_uppercase().contains("RUNASADMIN")
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn stamps() {
        assert_eq!(utc_stamp("2024-02-29T00:00:61"), Some(1709164861));
        assert_eq!(utc_stamp("2026-1-1T00:00:00"), Some(1767225600));
        assert_eq!(utc_stamp("2026-01- 1t00:00:00"), Some(1767225600));
        assert_eq!(utc_stamp("2026-02-29T00:00:00"), None);
        assert_eq!(utc_stamp("0000-01-01T00:00:00"), None);
        assert_eq!(utc_stamp("2026-01-01T00:00:599"), None);
        assert_eq!(py_int_str(" \u{663}_4 "), Ok(34.0));
    }
}
