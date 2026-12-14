//! The public log doctor: the diagnosis of core/diagnose (the Rust port,
//! dlss5-diagnose) over logs somebody pastes or drops into a web page.
//!
//! Two ways in, the same two _tools/replay_report.py has:
//!
//! * a DLSS5-Autopilot bug report (the issue text, with its ``` blocks):
//!   the folder is rebuilt from the report's own file list exactly the way
//!   _tools/verdict_check.py rebuilds it (replay_report.build, folder_state,
//!   machine), so the page answers what the corpus measurement answers;
//! * loose logs (ReShade.log, dlss5-feed.log, OptiScaler.log, ...), from this
//!   tool or another one: only the files given are put in the folder - no
//!   proxy, add-on or shader is invented (the replay must not invent) - and
//!   the install record carries just the route, API and exe the person
//!   picked or the logs name. An install record dropped in with them
//!   (dlss5-autopilot.json) is used as it is.
//!
//! The folder lives in the WASI shim's memory on the page (site/doctor),
//! and in a temp folder in the native CLI; nothing leaves either.
#![allow(clippy::too_many_arguments, clippy::result_large_err)]

pub mod versions;

mod known {
    include!(concat!(env!("OUT_DIR"), "/known.rs"));
}

use std::path::{Path, PathBuf};
use std::sync::LazyLock;

use dlss5_core::py::err::{PyErr, PyResult};
use dlss5_core::py::json::J;
use dlss5_core::py::path as pp;
use dlss5_diagnose::{self as dg, model, Machine, Report};
use regex::Regex;
use serde_json::{json, Map, Value};

/// core/video.PLAYER_EXE (dlss5-video is window code; the name is all the
/// replay reads of it).
const PLAYER_EXE: &str = "mpc-hc64.exe";

const RELEASES: &str = "https://github.com/Kizzuwatnaa/DLSS5-Autopilot/releases/latest";

// ------------------------------------------------------------ report text

/// replay_report.BLOCKS: the report template's headings and their keys.
const BLOCKS: &[(&str, &str)] = &[
    ("ReShade.log", "reshade"),
    ("dlss5-feed.log", "feed"),
    ("OptiScaler.log", "opti"),
    ("standalone-dlssnr.log", "standalone"),
    ("remix-dxvk.log", "remix"),
    ("dlss5-feed-host.log", "host"),
    ("dlss5-bridge.log", "bridge"),
];

macro_rules! re {
    ($name:ident, $p:expr) => {
        static $name: LazyLock<Regex> = LazyLock::new(|| Regex::new($p).unwrap());
    };
}

re!(API_RE, r"(DX8|DX9|DX10|DX11|DX12|Vulkan|OpenGL)");
re!(DIAG, r"(?m)^\*\*Diagnosis\*\*:\s*(.+)$");
re!(SYNTH, r"(?m)^- bridge contract: synthetic\s*$");
re!(LAST_ERR_ANY, r"(?s)\*\*Last error\*\*(.*?)```");
re!(LAST_ERR, r"(?s)\*\*Last error\*\*\s*```(.*?)```");
re!(STARTED, r"\*\*Did the game start\?\*\*[ \t]*(.*)");
re!(FILES, r"(?s)\*\*Files in the folder\*\*\s*\n(.*?)(?:\n\*\*|\z)");
re!(DXVK_LOG, r"(?i)_(d3d8|d3d9|d3d10|d3d11|dxgi)\.log$");
re!(OPTI_TAG, r"\(([^)]+)\)\s*$");
re!(PROXY_ANY, r"(?i)^(dxgi|d3d9|d3d10|d3d11|d3d12|opengl32|winmm|version|dinput8|nvngx)\.dll$");
re!(PROXY, r"(?i)^(dxgi|d3d9|d3d10|d3d11|d3d12|opengl32|winmm|version|dinput8)\.dll$");
re!(DXVK_PROXY, r"(?i)^(d3d9|d3d10|d3d11|dxgi)\.dll$");
re!(STANDALONE_OLD, r"\*\*standalone-dlssnr\.log \(last written [^\n]*before this install");
re!(DRIVER, r"driver\s+([\d.]+)");
re!(SEEN_AT, r"\(seen at (\d{1,2} \w{3} \d{2}:\d{2})\)");
re!(YEAR, r"(?m)^(20\d\d)-\d\d-\d\d \d\d:\d\d");
re!(SIGHTING, r"(?s)\*\*What ran, and what it loaded\*\*[^\n]*\n(.*?)(?:\n\s*\n|\z)");
re!(NON_DIGIT, r"\D");
re!(EVENT, r"(?m)^- windows event: (.+?) at [\d-]+ [\d:]+ UTC\s*$");
re!(REFUSED, r"(?m)^- DLL list: refused - (.+?)\s*$");
re!(ANTICHEAT, r"(?m)^- anti-cheat: (.+?)\s*$");

/// str.strip()
fn strip(s: &str) -> &str {
    dlss5_core::py::strip(s)
}

/// replay_report._blocks
pub fn blocks(text: &str) -> Vec<(&'static str, String)> {
    let mut out = Vec::new();
    for (name, key) in BLOCKS {
        let p = format!(r"(?s)\*\*{}[^\n]*\*\*\s*\n```[^\n]*\n(.*?)```", regex::escape(name));
        let re = Regex::new(&p).unwrap();
        if let Some(c) = re.captures(text) {
            let body = c.get(1).unwrap().as_str();
            let s = strip(body);
            if s != "(none)" && !s.is_empty() {
                out.push((*key, body.to_string()));
            }
        }
    }
    out
}

fn block<'a>(logs: &'a [(&'static str, String)], key: &str) -> Option<&'a str> {
    logs.iter().find(|(k, _)| *k == key).map(|(_, v)| v.as_str()).filter(|v| !v.is_empty())
}

/// replay_report._header
pub fn header(text: &str) -> Vec<(&'static str, String)> {
    let mut out = Vec::new();
    for k in [
        "version",
        "gpu",
        "game",
        "exe",
        "arch/api",
        "route",
        "work area",
        "bridge contract",
        "starts as administrator",
        "compatibility flags",
        "this tool",
    ] {
        let re = Regex::new(&format!(r"(?m)^- {}:\s*(.+)$", regex::escape(k))).unwrap();
        if let Some(c) = re.captures(text) {
            out.push((k, strip(c.get(1).unwrap().as_str()).to_string()));
        }
    }
    out
}

fn hget<'a>(h: &'a [(&'static str, String)], k: &str) -> Option<&'a str> {
    h.iter().find(|(x, _)| *x == k).map(|(_, v)| v.as_str())
}

/// replay_report.printed_verdict
pub fn printed_verdict(text: &str) -> String {
    DIAG.captures(text).map(|c| strip(c.get(1).unwrap().as_str()).to_string()).unwrap_or_default()
}

/// replay_report.UNFINISHED
fn unfinished(v: &str) -> bool {
    [
        "The install never finished - install again.",
        "The install stopped for a reason of its own - see below.",
        "The drive was full - free up space and install again.",
        "The uninstall left files behind - close the game and uninstall again.",
    ]
    .contains(&v)
        || dg::evidence::NET_VERDICTS.iter().any(|(_, x)| *x == v)
}

/// replay_report.finished: what the record's "complete" (and the synthetic
/// bridge's native_dlss) must have said.
fn finished(text: &str) -> Vec<(&'static str, Value)> {
    let said = printed_verdict(text);
    let mut out = Vec::new();
    let complete = if !said.is_empty() {
        !unfinished(&said)
    } else {
        !(LAST_ERR_ANY.is_match(text) && text.contains("installer.py"))
    };
    out.push(("complete", Value::Bool(complete)));
    if SYNTH.is_match(text) {
        out.push(("native_dlss", Value::Bool(false)));
    }
    out
}

/// replay_report.started
fn started(text: &str) -> String {
    STARTED.captures(text).map(|c| strip(c.get(1).unwrap().as_str()).to_string()).unwrap_or_default()
}

/// replay_report.presence
fn presence(text: &str) -> Vec<String> {
    match FILES.captures(text) {
        Some(c) => c
            .get(1)
            .unwrap()
            .as_str()
            .lines()
            .map(strip)
            .filter(|l| l.starts_with("- "))
            .map(str::to_string)
            .collect(),
        None => Vec::new(),
    }
}

/// replay_report.last_error
fn last_error(text: &str) -> String {
    LAST_ERR.captures(text).map(|c| strip(c.get(1).unwrap().as_str()).to_string()).unwrap_or_default()
}

#[derive(Default, Debug)]
struct Remix {
    trex: bool,
    files: Vec<(String, bool)>,
    flavour: String,
    key: String,
    key_set: bool,
    swapped: bool,
    stale: bool,
}

/// replay_report.folder_state
#[derive(Default, Debug)]
struct State {
    files: Vec<(String, bool)>,
    manifest: bool,
    proxy: String,
    layer: Option<bool>,
    dxvk_logs: Vec<(String, bool)>,
    remix: Option<Remix>,
    opti_tag: String,
    opti_build: String,
    addon_switch: Option<String>,
}

fn set(v: &mut Vec<(String, bool)>, k: &str, x: bool) {
    match v.iter_mut().find(|(n, _)| n == k) {
        Some(e) => e.1 = x,
        None => v.push((k.to_string(), x)),
    }
}

fn folder_state(text: &str) -> Option<State> {
    let c = FILES.captures(text)?;
    let mut files: Vec<(String, bool)> = Vec::new();
    let mut dxvk_logs: Vec<(String, bool)> = Vec::new();
    let mut named = false;
    let mut layer: Option<bool> = None;
    let (mut opti_tag, mut opti_build) = (String::new(), String::new());
    let mut no_record = false;
    let mut switch: Option<String> = None;
    let mut rx = Remix { stale: text.contains("The Remix log predates the current install"), ..Default::default() };
    for line in c.get(1).unwrap().as_str().lines() {
        let line = strip(line);
        if !line.starts_with("- ") || !line.contains(':') {
            continue;
        }
        let (name, state) = line[2..].split_once(':').unwrap();
        let (name, state) = (strip(name), strip(state));
        let low = name.to_lowercase();
        if low == "install record" {
            no_record = state.to_uppercase().starts_with("MISSING");
            continue;
        }
        if low == ".trex" {
            rx.trex = !state.to_uppercase().starts_with("MISSING");
            named = named || rx.trex;
            continue;
        }
        if low.contains('/') && low.split('/').next().unwrap_or("").ends_with(".trex") {
            set(&mut rx.files, name.split_once('/').unwrap().1, state.starts_with("present"));
            rx.trex = true;
            named = true;
            continue;
        }
        if low == "remix runtime" {
            rx.swapped = state.to_lowercase().starts_with("swapped");
            named = true;
            continue;
        }
        if low == "dlss 5 add-on switch" {
            if let Some((_, v)) = state.split_once('=') {
                // files["(addon switch)"] = ..., popped again below
                switch = Some(strip(v).to_string());
            }
            named = true;
            continue;
        }
        if low == "frame generation files" || low == "windows graphics setting" {
            named = true;
            continue;
        }
        if low == "runtime flavour" {
            rx.flavour = if state.starts_with("no ") { String::new() } else { state.to_string() };
            named = true;
            continue;
        }
        if low.starts_with("rtx.") {
            rx.key = name.to_string();
            rx.key_set = state.to_lowercase().starts_with("set");
            named = true;
            continue;
        }
        if low == "optiscaler build" {
            if let Some(m) = OPTI_TAG.captures(state) {
                opti_tag = strip(m.get(1).unwrap().as_str()).to_string();
            }
            opti_build = strip(state.split(" (").next().unwrap_or("")).to_string();
            if opti_build.to_lowercase() == "dagherbou" {
                opti_build.clear();
            }
            named = true;
            continue;
        }
        if DXVK_LOG.is_match(name) {
            set(&mut dxvk_logs, name, !state.contains("before the install"));
            continue;
        }
        if low.starts_with("reshade openxr") || low.starts_with("reshade ") || low.starts_with("the game's own upscaler") {
            if low.contains("vulkan layer") {
                layer = Some(!state.to_uppercase().starts_with("NOT"));
                named = true;
            } else {
                named = named || state.to_lowercase().contains("registered");
            }
            continue;
        }
        set(&mut files, name, state.starts_with("present") || state.starts_with("not written"));
        if PROXY_ANY.is_match(name) || low.contains(".addon") {
            named = true;
        }
    }
    // the "(addon switch)" entry counts as a file for this test in Python
    if files.is_empty() && !named && switch.is_none() {
        return None;
    }
    let mut proxy = files.iter().find(|(n, _)| PROXY.is_match(n)).map(|(n, _)| n.clone()).unwrap_or_default();
    let has_layer_file = files.iter().any(|(n, _)| n == model::VULKAN_LAYER);
    if proxy.is_empty() && (layer.is_some() || has_layer_file) {
        proxy = model::VULKAN_LAYER.to_string();
        if layer.is_none() {
            layer = Some(files.iter().find(|(n, _)| n == model::VULKAN_LAYER).map(|(_, x)| *x).unwrap_or(false));
        }
        files.retain(|(n, _)| n != model::VULKAN_LAYER);
    }
    if dxvk_logs.is_empty() && printed_verdict(text).starts_with("DXVK ran and ReShade did not") {
        let head = header(text);
        let exe = hget(&head, "exe").filter(|s| !s.is_empty()).unwrap_or("Game.exe");
        let stem = pp::stem_of(&pp::name(&pp::pathlib_str(exe)));
        let api = hget(&head, "arch/api").unwrap_or("");
        let kind = if api.contains("DX9") {
            "d3d9"
        } else if api.contains("DX8") {
            "d3d8"
        } else {
            "d3d11"
        };
        dxvk_logs.push((format!("{stem}_{kind}.log"), true));
    }
    Some(State {
        files,
        manifest: named && !no_record,
        proxy,
        layer,
        dxvk_logs,
        remix: if rx.trex || !rx.key.is_empty() { Some(rx) } else { None },
        opti_tag,
        opti_build,
        addon_switch: switch,
    })
}

// ------------------------------------------------------------ the folder

/// Where the rebuilt folder goes: the shim's memory on the page, a temp
/// folder of its own in the native CLI.
fn base_dir() -> String {
    #[cfg(target_arch = "wasm32")]
    {
        "C:\\doctor\\game".to_string()
    }
    #[cfg(not(target_arch = "wasm32"))]
    {
        let p = std::env::temp_dir().join(format!("dlss5-doctor-{}", std::process::id()));
        p.to_string_lossy().into_owned()
    }
}

/// Path.write_text on Windows: "\n" goes out as "\r\n", as it did on the
/// machine that rebuilt the folder for verdict_check.
fn write_text(p: &str, text: &str) {
    write_bytes(p, text.replace('\n', "\r\n").as_bytes());
}

fn write_bytes(p: &str, data: &[u8]) {
    // The parent the Windows way (ntpath): on wasm std's Path does not
    // split at a backslash, and the shim makes every missing folder in one
    // create_dir call.
    let parent = pp::parent(p);
    if !parent.is_empty() {
        let _ = std::fs::create_dir_all(native(&parent));
    }
    let _ = std::fs::write(native(p), data);
}

/// A path the OS under us opens: on wasm the shim takes "\" as a
/// separator; natively it is Windows anyway.
fn native(p: &str) -> String {
    p.to_string()
}

fn exists(p: &str) -> bool {
    std::fs::metadata(native(p)).is_ok()
}

fn utime(p: &str, t: f64) {
    let when = if t >= 0.0 {
        std::time::UNIX_EPOCH + std::time::Duration::from_secs_f64(t)
    } else {
        std::time::UNIX_EPOCH - std::time::Duration::from_secs_f64(-t)
    };
    if let Ok(f) = std::fs::OpenOptions::new().write(true).open(native(p)) {
        let _ = f.set_times(std::fs::FileTimes::new().set_modified(when).set_accessed(when));
    }
}

fn mtime(p: &str) -> Option<f64> {
    dlss5_core::py::os::mtime(Path::new(&native(p))).ok()
}

fn join(a: &str, b: &str) -> String {
    pp::pjoin(a, b)
}

const ADDONS: [&str; 2] = ["dlss5-feed.addon64", "renodx-dlss5.addon64"];

/// replay_report.build (without work_area, as verdict_check calls it)
fn build(
    d: &str,
    route: &str,
    api: &str,
    exe: &str,
    logs: &[(&'static str, String)],
    bitness: i64,
    extra_manifest: &[(&'static str, Value)],
    state: Option<&State>,
) {
    let _ = std::fs::create_dir_all(native(d));
    let mut proxy = "dxgi.dll".to_string();
    let mut files: Vec<String> = vec![proxy.clone()];
    if route == "feeder" {
        files.extend(ADDONS.iter().map(|s| s.to_string()));
    }
    let mut on_disk: Vec<String> = files.clone();
    on_disk.extend(
        [
            "ReShade.ini",
            "nvngx_dlssnr.dll",
            "reshade-shaders/Shaders/DLSS5_Feed.fx",
            "reshade-shaders/Shaders/lumenite_Kernel.fx",
        ]
        .iter()
        .map(|s| s.to_string()),
    );
    let mut write_manifest = true;
    if let Some(st) = state {
        on_disk = st.files.iter().filter(|(_, x)| *x).map(|(n, _)| n.clone()).collect();
        proxy = st.proxy.clone();
        let mut all: Vec<String> = st.files.iter().map(|(n, _)| n.clone()).collect();
        if !proxy.is_empty() {
            all.push(proxy.clone());
        }
        all.sort();
        all.dedup();
        files = all;
        write_manifest = st.manifest;
    }
    let mut man = Map::new();
    man.insert("version".into(), json!(1));
    man.insert("complete".into(), json!(true));
    man.insert("exe".into(), json!(exe));
    man.insert("bitness".into(), json!(bitness));
    man.insert("api".into(), json!(api));
    man.insert("proxy".into(), json!(proxy));
    man.insert("path".into(), json!(route));
    man.insert("files".into(), json!(files));
    if let Some(st) = state {
        if st.layer.is_some() && DXVK_PROXY.is_match(&proxy) {
            man.insert("dxvk".into(), json!(true));
            man.insert("proxy".into(), json!(model::VULKAN_LAYER));
        }
    }
    let rx = state.and_then(|s| s.remix.as_ref());
    if let Some(rx) = rx {
        man.insert(
            "remix".into(),
            if rx.key.is_empty() { json!({}) } else { json!({"key": rx.key, "conf": dlss5_remix::CONF}) },
        );
        if rx.swapped {
            let mut comp = man.get("components").and_then(Value::as_object).cloned().unwrap_or_default();
            comp.insert("remix_runtime".into(), json!("swapped"));
            man.insert("components".into(), Value::Object(comp));
        }
    }
    if route == "feeder" {
        if let Some(st) = state {
            for (key, fx) in model::PROVIDER_FX {
                let n = format!("reshade-shaders/Shaders/{fx}");
                if st.files.iter().any(|(x, _)| *x == n) {
                    man.insert("provider".into(), json!(key));
                }
            }
        }
    }
    if let Some(st) = state {
        if !st.opti_build.is_empty() {
            man.insert("opti_build".into(), json!(st.opti_build));
        }
        if !st.opti_tag.is_empty() {
            let mut comp = man.get("components").and_then(Value::as_object).cloned().unwrap_or_default();
            comp.insert("optiscaler".into(), json!(st.opti_tag));
            man.insert("components".into(), Value::Object(comp));
        }
    }
    for (k, v) in extra_manifest {
        man.insert((*k).into(), v.clone());
    }
    if write_manifest {
        // json.dumps: ", " and ": " separators, ASCII only
        write_text(&join(d, model::MANIFEST), &py_dumps(&Value::Object(man)));
    }
    for n in &on_disk {
        write_bytes(&join(d, n), b"MZ");
    }
    if let Some(st) = state {
        for (n, fresh) in &st.dxvk_logs {
            let p = join(d, n);
            write_text(&p, "info:  DXVK\n");
            if !fresh {
                utime(&p, 978_307_200.0);
            }
        }
    }
    let _ = std::fs::create_dir_all(native(&join(d, "reshade-shaders\\Shaders")));
    if let Some(sw) = state.and_then(|s| s.addon_switch.as_ref()) {
        write_text(
            &join(d, "ReShade.ini"),
            &format!("[{}]\n{}={}\n", dlss5_reshade_ini::ADDON_SECTION, dlss5_reshade_ini::ADDON_SWITCH, sw),
        );
    }
    for (key, name) in [("reshade", "ReShade.log"), ("feed", "dlss5-feed.log"), ("opti", "OptiScaler.log"), ("bridge", model::BRIDGE_LOG)] {
        if let Some(t) = block(logs, key) {
            write_text(&join(d, name), t);
        }
    }
    if let Some(t) = block(logs, "host") {
        write_text(&join(d, model::HOST_LOG), t);
    }
    if let Some(rx) = rx {
        build_remix(d, rx);
    }
    if let Some(t) = block(logs, "remix") {
        let p = join(d, dlss5_remix::LOG);
        write_text(&p, t);
        if rx.is_some_and(|r| r.stale) {
            utime(&p, 978_307_200.0);
        }
    }
    if route == "optiscaler" && !exists(&join(d, "OptiScaler.ini")) {
        write_text(&join(d, "OptiScaler.ini"), "[DlssNr]\nEnabled=true\n\n[Log]\nLogToFile=true\nLogLevel=2\n");
    }
}

/// replay_report._build_remix
fn build_remix(d: &str, rx: &Remix) {
    if !rx.trex {
        return;
    }
    let trex = join(d, dlss5_remix::TREX);
    let _ = std::fs::create_dir_all(native(&trex));
    let mut present = rx.files.clone();
    if !present.iter().any(|(n, _)| n == dlss5_remix::RUNTIME_DLL) {
        present.push((dlss5_remix::RUNTIME_DLL.to_string(), true));
    }
    for (name, there) in &present {
        if !there {
            continue;
        }
        let mut body = b"MZ".to_vec();
        if name == dlss5_remix::RUNTIME_DLL && !rx.flavour.is_empty() {
            let pre = dlss5_remix::PREFIX.iter().find(|(k, _)| *k == rx.flavour).map(|(_, v)| *v).unwrap_or("");
            body.extend_from_slice(pre.as_bytes());
        }
        write_bytes(&join(&trex, name), &body);
    }
    if !rx.key.is_empty() && rx.key_set {
        write_text(&join(d, dlss5_remix::CONF), &format!("{} = True\n", rx.key));
    }
}

/// json.dumps(v): Python's separators, ensure_ascii.
fn py_dumps(v: &Value) -> String {
    match v {
        Value::Object(m) => {
            let items: Vec<String> = m.iter().map(|(k, x)| format!("{}: {}", py_str(k), py_dumps(x))).collect();
            format!("{{{}}}", items.join(", "))
        }
        Value::Array(a) => format!("[{}]", a.iter().map(py_dumps).collect::<Vec<_>>().join(", ")),
        Value::String(s) => py_str(s),
        Value::Number(n) => {
            if let Some(f) = n.as_f64().filter(|_| n.is_f64()) {
                py_float(f)
            } else {
                n.to_string()
            }
        }
        other => other.to_string(),
    }
}

fn py_float(f: f64) -> String {
    if f.fract() == 0.0 && f.abs() < 1e16 {
        format!("{f:.1}")
    } else {
        format!("{f:?}")
    }
}

fn py_str(s: &str) -> String {
    let mut out = String::from("\"");
    for c in s.chars() {
        match c {
            '"' => out.push_str("\\\""),
            '\\' => out.push_str("\\\\"),
            '\n' => out.push_str("\\n"),
            '\r' => out.push_str("\\r"),
            '\t' => out.push_str("\\t"),
            c if (c as u32) < 0x20 || (c as u32) > 0x7e => {
                let mut b = [0u16; 2];
                for u in c.encode_utf16(&mut b) {
                    out.push_str(&format!("\\u{:04x}", u));
                }
            }
            c => out.push(c),
        }
    }
    out.push('"');
    out
}

// ------------------------------------------------------------ the machine

/// What replay_report.machine() patches, answered from the report.
struct Doctor {
    standalone_log: String,
    layer: (bool, bool),
    start_flags: String,
    elevated: bool,
    driver: Option<String>,
    record: String,
}

impl Machine for Doctor {
    fn standalone_log(&self) -> PyResult<String> {
        Ok(pp::pathlib_str(&self.standalone_log))
    }
    fn layer_state(&self, _man: &J) -> PyResult<(bool, bool)> {
        Ok(self.layer)
    }
    fn user_data_roots(&self) -> Vec<String> {
        Vec::new()
    }
    fn name_clash(&self) -> PyResult<Option<String>> {
        Ok(None)
    }
    fn reaches_elevated(&self, _x64: bool) -> PyResult<bool> {
        Ok(false)
    }
    fn start_flags(&self, _exe: &str) -> String {
        self.start_flags.clone()
    }
    fn elevated(&self) -> bool {
        self.elevated
    }
    fn driver_version(&self) -> Option<String> {
        self.driver.clone()
    }
    fn watch_record(&self) -> PathBuf {
        PathBuf::from(native(&self.record))
    }
    fn inspect(&self, _folder: &str, _ours: &Value, _exe: &str) -> PyResult<Vec<dlss5_watch::Sighting>> {
        Ok(Vec::new())
    }
    fn installs(&self) -> PyResult<Vec<String>> {
        Ok(Vec::new())
    }
    fn other_standalone(&self, _install_dir: &str) -> Option<Vec<String>> {
        Some(Vec::new())
    }
    fn last_crash(&self, _exe: &str, _since: f64) -> Option<dlss5_wincrash::Crash> {
        None
    }
    fn now(&self) -> f64 {
        dlss5_core::py::time::time()
    }
}

const MONTHS: [&str; 12] = ["jan", "feb", "mar", "apr", "may", "jun", "jul", "aug", "sep", "oct", "nov", "dec"];

/// replay_report._seen_at
fn seen_at(text: &str) -> f64 {
    let fallback = || dlss5_core::py::time::naive_timestamp(2026, 1, 1, 0, 0, 0).unwrap_or(0.0);
    let Some(m) = SEEN_AT.captures(text) else { return fallback() };
    let y: i64 = YEAR.captures(text).and_then(|c| c[1].parse().ok()).unwrap_or(2026);
    let s = m.get(1).unwrap().as_str();
    let p: Vec<&str> = s.split([' ', ':']).collect();
    let (Ok(d), Some(mo), Ok(h), Ok(mi)) = (
        p[0].parse::<i64>(),
        MONTHS.iter().position(|x| *x == p[1].to_lowercase()),
        p[2].parse::<i64>(),
        p[3].parse::<i64>(),
    ) else {
        return fallback();
    };
    if h > 23 || mi > 59 {
        return fallback();
    }
    dlss5_core::py::time::naive_timestamp(y, mo as i64 + 1, d, h, mi, 0).unwrap_or_else(|_| fallback())
}

/// replay_report.sighting, as (record, ran_from)
fn sighting(text: &str) -> Option<(Map<String, Value>, String)> {
    let c = SIGHTING.captures(text)?;
    let mut rec = Map::new();
    rec.insert("at".into(), json!(seen_at(text)));
    for k in ["exe", "name", "refused"] {
        rec.insert(k.into(), json!(""));
    }
    rec.insert("modules".into(), json!(0));
    for k in ["ours", "elsewhere", "missing"] {
        rec.insert(k.into(), json!([]));
    }
    let names = |v: &str| -> Vec<String> {
        v.split(',').map(strip).filter(|x| !x.is_empty() && *x != "none").map(str::to_string).collect()
    };
    let mut ran_from = String::new();
    let mut missing: Vec<String> = Vec::new();
    for line in c.get(1).unwrap().as_str().lines() {
        let l = strip(line).trim_start_matches(['-', ' ']);
        let (key, val) = l.split_once(':').unwrap_or((l, ""));
        let (key, val) = (strip(key).to_lowercase(), strip(val));
        match key.as_str() {
            "process" => {
                rec.insert("name".into(), json!(val));
            }
            "ran from" => ran_from = val.to_string(),
            "dll list" => {
                let r = val.split_once(" - ").map(|x| x.1).unwrap_or(val);
                rec.insert("refused".into(), json!(if r.is_empty() { "refused" } else { r }));
            }
            "dlls in the process" => {
                let digits = NON_DIGIT.replace_all(val, "");
                rec.insert("modules".into(), json!(dlss5_diagnose::dec(&digits)));
            }
            "graphics dlls in the process" => {
                rec.insert("graphics".into(), json!(names(val)));
            }
            "ours, loaded" => {
                rec.insert("ours".into(), json!(names(val)));
            }
            "same name, loaded from elsewhere" => {
                rec.insert("elsewhere".into(), json!(names(val)));
            }
            k if k.starts_with("ours, not loaded") || k.starts_with("also written") => missing.extend(names(val)),
            _ => {}
        }
    }
    rec.insert("missing".into(), json!(missing));
    Some((rec, ran_from))
}

/// replay_report.machine(), for the folder at `d`
fn machine_for(text: &str, d: &str, logs: &[(&'static str, String)], state: Option<&State>) -> Doctor {
    let sa = join(d, "standalone-dlssnr.log");
    if let Some(t) = block(logs, "standalone") {
        write_text(&sa, t);
        let man = join(d, model::MANIFEST);
        if STANDALONE_OLD.is_match(text) {
            if let Some(t) = mtime(&man) {
                utime(&sa, t - 3600.0);
            }
        }
    }
    let layer = state.and_then(|s| s.layer);
    let reg = match layer {
        None => (true, true),
        Some(l) => (l, l),
    };
    let head = header(text);
    let driver = DRIVER.captures(hget(&head, "gpu").unwrap_or("")).map(|c| c[1].to_string());
    let rec_file = join(d, "_sightings.json");
    let mut record = Map::new();
    if let Some((mut seen, rel)) = sighting(text) {
        if rel == "outside the game folder" {
            let drive = &d[..2];
            let name = seen.get("name").and_then(Value::as_str).filter(|s| !s.is_empty()).unwrap_or("game.exe").to_string();
            seen.insert("exe".into(), json!(format!("{drive}\\_outside_\\{name}")));
        } else if !rel.is_empty() {
            seen.insert("exe".into(), json!(pp::normpath(&join(d, &rel))));
        }
        let man = join(d, model::MANIFEST);
        if exists(&man) {
            let at = seen["at"].as_f64().unwrap_or(0.0);
            utime(&man, at - 120.0);
        }
        record.insert(pp::normcase(d), Value::Object(seen));
    }
    write_text(&rec_file, &py_dumps(&Value::Object(record)));
    let flags = hget(&head, "starts as administrator")
        .filter(|s| !s.is_empty())
        .or_else(|| hget(&head, "compatibility flags"))
        .unwrap_or("")
        .to_string();
    let tool_admin = hget(&head, "this tool").unwrap_or("").contains("administrator");
    Doctor { standalone_log: sa, layer: reg, start_flags: flags, elevated: tool_admin, driver, record: rec_file }
}

// ------------------------------------------------------------ loose logs

/// Which log a dropped file is, by its name first and its lines second.
pub fn classify(name: &str, text: &str) -> &'static str {
    let low = pp::name(&pp::pathlib_str(name)).to_lowercase();
    let by_name = match low.as_str() {
        "reshade.log" | "reshade64.log" | "reshade32.log" => "reshade",
        "dlss5-feed.log" => "feed",
        "optiscaler.log" => "opti",
        "standalone-dlssnr.log" => "standalone",
        "remix-dxvk.log" => "remix",
        "dlss5-feed-host.log" => "host",
        "dlss5-bridge.log" => "bridge",
        "dlssnr-amd.log" => "amd",
        "optiscaler.ini" => "opti_ini",
        "reshade.ini" => "reshade_ini",
        "dlss5-feed.cfg" => "feed_cfg",
        "dlss5-autopilot.json" => "record",
        _ => "",
    };
    if !by_name.is_empty() {
        return by_name;
    }
    if DXVK_LOG.is_match(&low) {
        return "dxvk";
    }
    if text.contains("**Diagnosis**") || text.contains("**Files in the folder**") || (text.contains("- route:") && text.contains("```")) {
        return "report";
    }
    if text.contains(model::RESHADE_SESSION) || text.contains("| INFO  |") || text.contains("Registered add-on") {
        return "reshade";
    }
    if text.contains("[DlssNr]") && text.contains("Enabled") {
        return "opti_ini";
    }
    if text.contains("DLSSNR-AMD") || text.contains("dlssnr-amd") {
        return "amd";
    }
    if text.contains("OptiScaler") {
        return "opti";
    }
    if text.contains("rtx.") && text.contains("dxvk") {
        return "remix";
    }
    if text.contains("[bridge]") || text.contains("DLSS 5 Bridge") {
        return "bridge";
    }
    if text.contains("[feed]") || text.contains("DLSS5_MV_PROVIDER") || text.contains("[host]") {
        return "feed";
    }
    ""
}

/// The route the logs name, for a person who did not pick one.
fn guess_route(kinds: &[(&'static str, String)]) -> &'static str {
    let has = |k: &str| kinds.iter().any(|(x, _)| *x == k);
    if has("amd") {
        return "amd";
    }
    if has("opti") || has("opti_ini") {
        return "optiscaler";
    }
    if has("remix") {
        return "remix";
    }
    if has("standalone") {
        return "standalone";
    }
    if has("bridge") {
        return "bridge";
    }
    if has("feed") || has("host") || has("feed_cfg") {
        return "feeder";
    }
    let rs = kinds.iter().filter(|(k, _)| *k == "reshade").map(|(_, t)| t.as_str()).collect::<Vec<_>>().join("\n");
    let reg = |s: &str| rs.contains(&format!("Registered add-on \"{s}"));
    if reg("Standalone DLSS") {
        "standalone"
    } else if reg("DLSS 5 Feed") {
        "feeder"
    } else if reg("DLSS 5 Bridge") || reg("DLSS 5 DX11 Bridge") {
        "bridge"
    } else if rs.contains("gitc-uplift") || reg("GITC") {
        "uplift"
    } else if rs.contains("nvngx.dll.addon") || reg("Neural Upstream") {
        "upstream"
    } else if reg("RenoDX DLSS") {
        "renodx"
    } else {
        "feeder"
    }
}

/// The folder for loose logs: the logs and config files given, an install
/// record naming only what the person picked, nothing else.
fn build_loose(d: &str, route: &str, api: &str, exe: &str, bitness: i64, files: &[(&'static str, String, String)]) {
    let _ = std::fs::create_dir_all(native(d));
    let mut own_record = false;
    for (kind, name, text) in files {
        let target = match *kind {
            "reshade" => "ReShade.log".to_string(),
            "feed" => "dlss5-feed.log".into(),
            "opti" => "OptiScaler.log".into(),
            "bridge" => model::BRIDGE_LOG.into(),
            "host" => model::HOST_LOG.into(),
            "remix" => dlss5_remix::LOG.into(),
            "amd" => dlss5_amdnr::LOG.into(),
            "standalone" => "standalone-dlssnr.log".into(),
            "opti_ini" => "OptiScaler.ini".into(),
            "reshade_ini" => "ReShade.ini".into(),
            "feed_cfg" => "dlss5-feed.cfg".into(),
            "dxvk" => pp::name(&pp::pathlib_str(name)),
            "record" => {
                own_record = true;
                model::MANIFEST.into()
            }
            _ => continue,
        };
        write_text(&join(d, &target), text);
    }
    if !own_record {
        let mut man = Map::new();
        man.insert("version".into(), json!(1));
        man.insert("complete".into(), json!(true));
        man.insert("exe".into(), json!(exe));
        man.insert("bitness".into(), json!(bitness));
        man.insert("api".into(), json!(api));
        man.insert("proxy".into(), json!(""));
        man.insert("path".into(), json!(route));
        man.insert("files".into(), json!([]));
        write_text(&join(d, model::MANIFEST), &py_dumps(&Value::Object(man)));
        // an hour before now: the logs given are read as this install's
        let t = dlss5_core::py::time::time() - 3600.0;
        utime(&join(d, model::MANIFEST), t);
    }
}

// ------------------------------------------------------------ the answer

/// The anti-cheat the live tool finds by the executable's name.
fn anticheat_of(exe: &str) -> String {
    let n = pp::name(&pp::pathlib_str(exe));
    if n.is_empty() {
        return String::new();
    }
    dlss5_anticheat::match_name(&n).unwrap_or("").to_string()
}

/// What the report body does with the person's own answers, after the
/// diagnosis: the window's crash correction of a "play once" verdict over
/// a counted fault (ctl_game.waiting_verdict / crashed_waiting, #748), then
/// diagnose.answered. `event` is the "<exe> faulted in <module>" text.
fn answer(rep: &mut Report, started: &str, presence: &[String], kind: &str, event: &str, refused: &str, acs: &str) {
    if !event.is_empty() && !rep.never_ran && rep.verdict.ends_with("play once and check again.") {
        let module = dg::body::event_module(event);
        rep.verdict = format!(
            "ReShade loaded, and the game crashed before the add-on got going - Windows recorded the fault{}",
            if module.is_empty() { ".".to_string() } else { format!(" in {module}.") }
        );
        rep.findings.retain(|f| !format!("{} {}", f.title, f.detail).contains("play once and check again"));
    }
    dg::body::answered(rep, started, presence, kind, strip(event), refused, acs);
}

/// Who can act on a verdict, in the page's words.
fn whose(verdict: &str, route: &str) -> Value {
    let (stage, who) = dlss5_verdicts::stage(verdict);
    let (name, link) = component(route);
    let (kind, label) = match who.as_str() {
        "-" if stage == "0 working" => ("none", "Nothing to fix: it is working.".to_string()),
        "us" => ("ours", "DLSS5-Autopilot's own install or detection.".to_string()),
        "NVIDIA" => ("driver", "The NVIDIA driver's DLSS runtime.".to_string()),
        "upstream" => ("upstream", format!("{name}, the component this route runs.")),
        "the person's antivirus" => (
            "system",
            "Something on the PC removed a file after the install - usually an antivirus or a cleanup tool.".to_string(),
        ),
        "the person" => ("game", "The game's own settings or another tool in the game folder.".to_string()),
        _ => ("unknown", "The logs do not say whose it is.".to_string()),
    };
    json!({
        "kind": kind,
        "label": label,
        "stage": stage,
        "component": if kind == "upstream" { name } else { "" },
        "link": if kind == "upstream" { link } else { "" },
    })
}

/// The project a route runs, and where it takes reports.
fn component(route: &str) -> (&'static str, &'static str) {
    match route {
        "feeder" => ("DLSS5-Feeder", "https://github.com/jlrouzies-fr/DLSS5-Feeder/issues"),
        "bridge" => ("dlss5-bridge", "https://github.com/NIGos/dlss5-bridge/issues"),
        "upstream" => ("neural-upstream", "https://github.com/matiasLombo/neural-upstream/issues"),
        "standalone" => ("DLSS5-Reshade-AIO", "https://github.com/kibblerz/DLSS5-Reshade-AIO/issues"),
        "uplift" => ("GITC-Uplift", "https://github.com/ghostinthecamera/GITC-Uplift/issues"),
        "remix" => ("the DLSS 5 RTX Remix runtime", "https://github.com/lunks/dxvk-remix-plus-dlssnr/issues"),
        "amd" => ("DLSSNR-AMD", "https://github.com/TheAutomatic/DLSSNR-AMD/issues"),
        "optiscaler" => ("the OptiScaler build", "https://github.com/optiscaler/OptiScaler/issues"),
        "renodx" | "native" => ("the RenoDX DLSS 5 add-on", "https://github.com/clshortfuse/renodx/issues"),
        _ => ("the route's component", ""),
    }
}

/// Versions in the logs newer than any the doctor has been checked against.
fn newer_components(texts: &[&str]) -> Vec<Value> {
    let mut known: Vec<(String, String)> = known::KNOWN.iter().map(|(c, v)| (c.to_string(), v.to_string())).collect();
    for pin in [dlss5_net::sources::FEEDER_HDR_MIN, dlss5_net::sources::FEEDER_DX10_MIN] {
        known.push(("DLSS 5 Feed".into(), pin.trim_start_matches('v').into()));
    }
    let mut out: Vec<Value> = Vec::new();
    let mut said: Vec<String> = Vec::new();
    for t in texts {
        for (c, v) in versions::extract(t) {
            let best = known.iter().filter(|(k, _)| *k == c).map(|(_, v)| v.as_str()).fold(None::<&str>, |acc, x| match acc {
                Some(a) if !versions::newer(x, a) => Some(a),
                _ => Some(x),
            });
            if let Some(best) = best {
                if versions::newer(&v, best) && !said.contains(&c) {
                    said.push(c.clone());
                    out.push(json!({"component": c, "version": v, "known": best}));
                }
            }
        }
    }
    out
}

fn report_json(rep: &Report, route: &str) -> (Value, Value) {
    let findings: Vec<Value> =
        rep.findings.iter().map(|f| json!({"level": f.level, "title": f.title, "detail": f.detail})).collect();
    let mut steps: Vec<String> = Vec::new();
    for f in &rep.findings {
        if (f.level == dg::BAD || f.level == dg::WARN) && !f.detail.is_empty() && !steps.contains(&f.detail) {
            steps.push(f.detail.clone());
        }
    }
    if steps.is_empty() {
        if let Some(f) = rep.findings.iter().find(|f| !f.detail.is_empty()) {
            steps.push(f.detail.clone());
        }
    }
    let w = whose(&rep.verdict, route);
    match w["kind"].as_str().unwrap_or("") {
        "upstream" if !w["link"].as_str().unwrap_or("").is_empty() => steps.push(format!(
            "If it stays like this, report it to {} ({}) with these logs.",
            w["component"].as_str().unwrap_or(""),
            w["link"].as_str().unwrap_or("")
        )),
        "ours" | "unknown" => steps.push("If it stays like this, report a bug on DLSS5-Autopilot with these logs.".into()),
        _ => {}
    }
    (Value::Array(findings), json!({"whose": w, "steps": steps}))
}

fn input_str<'a>(v: &'a Value, k: &str) -> &'a str {
    v.get(k).and_then(Value::as_str).map(str::trim).unwrap_or("")
}

/// diagnose_logs(files: {name: text}, hints: {route?, api?, gpu?, exe?,
/// started?, event?}) - started is the answer to "did the game start?"
/// ("closed itself" / "never started"), event the fault Windows recorded.
/// -> {headline, whose_bug, findings, next_steps, ...}
pub fn diagnose_logs(files: &Map<String, Value>, hints: &Value) -> Value {
    let d = base_dir();
    let _ = std::fs::remove_dir_all(native(&d));
    let mut given: Vec<(&'static str, String, String)> = Vec::new();
    for (name, v) in files {
        let text = v.as_str().unwrap_or("").replace("\r\n", "\n");
        given.push((classify(name, &text), name.clone(), text));
    }
    let report = given.iter().find(|(k, _, _)| *k == "report").map(|(_, _, t)| t.clone());
    let mut notes: Vec<String> = Vec::new();
    let ignored: Vec<String> = given.iter().filter(|(k, _, _)| k.is_empty()).map(|(_, n, _)| n.clone()).collect();
    if !ignored.is_empty() {
        notes.push(format!("Not read (not a log this doctor knows): {}.", ignored.join(", ")));
    }
    let result: PyResult<(Report, String, String)> = (|| {
        if let Some(text) = report.as_deref() {
            // replay_report / verdict_check._answer, step for step
            let logs = blocks(text);
            let head = header(text);
            let route = hget(&head, "route").unwrap_or("feeder").to_string();
            let exe = hget(&head, "exe").unwrap_or("Game.exe").to_string();
            let (mut api, mut bitness) = ("DX12".to_string(), 64);
            if let Some(a) = hget(&head, "arch/api") {
                if let Some(m) = API_RE.captures(a) {
                    api = m[1].to_string();
                }
                if a.contains("32-bit") {
                    bitness = 32;
                }
            }
            let state = folder_state(text);
            build(&d, &route, &api, &exe, &logs, bitness, &finished(text), state.as_ref());
            let m = machine_for(text, &d, &logs, state.as_ref());
            let mut rep = dg::chain::analyse(&m, &d, &last_error(text))?;
            let kind = if hget(&head, "exe").unwrap_or("").to_lowercase().contains(PLAYER_EXE) { "video" } else { "game" };
            let ev = EVENT.captures(text).map(|c| c[1].to_string()).unwrap_or_default();
            let refused = REFUSED.captures(text).map(|c| c[1].to_string()).unwrap_or_default();
            let mut acs = ANTICHEAT.captures(text).map(|c| c[1].to_string()).unwrap_or_default();
            if acs.is_empty() {
                acs = anticheat_of(hget(&head, "exe").unwrap_or(""));
            }
            answer(&mut rep, &started(text), &presence(text), kind, &ev, &refused, &acs);
            Ok((rep, route, "report".to_string()))
        } else {
            let read: Vec<(&'static str, String)> =
                given.iter().filter(|(k, _, _)| !k.is_empty()).map(|(k, _, t)| (*k, t.clone())).collect();
            if read.is_empty() {
                return Err(PyErr::new("NoLogs", "none of the files given is a log this doctor reads"));
            }
            let hint_route = input_str(hints, "route");
            let route = if hint_route.is_empty() || hint_route == "auto" {
                let r = guess_route(&read).to_string();
                notes.push(format!("Route read from the logs: {r}. Pick the route if that is wrong."));
                r
            } else {
                hint_route.to_string()
            };
            let hint_api = input_str(hints, "api");
            let api = API_RE.captures(hint_api).map(|c| c[1].to_string()).unwrap_or_else(|| "DX12".into());
            let bitness = if hint_api.contains("32") { 32 } else { 64 };
            let exe = Some(input_str(hints, "exe")).filter(|s| !s.is_empty()).unwrap_or("Game.exe").to_string();
            build_loose(&d, &route, &api, &exe, bitness, &given);
            let driver = DRIVER.captures(input_str(hints, "gpu")).map(|c| c[1].to_string());
            let m = Doctor {
                standalone_log: join(&d, "standalone-dlssnr.log"),
                layer: (true, true),
                start_flags: String::new(),
                elevated: false,
                driver,
                record: join(&d, "_sightings.json"),
            };
            write_text(&m.record, "{}");
            notes.push(
                "Read from logs alone: the game folder was not seen, so nothing here says which files are in it."
                    .into(),
            );
            let mut rep = dg::chain::analyse(&m, &d, "")?;
            // What the person can add that no log carries: whether the game
            // started, and the fault Windows recorded (Event Viewer's
            // "<exe> faulted in <module> <code>" line).
            let kind = if exe.to_lowercase().contains(PLAYER_EXE) { "video" } else { "game" };
            let event = input_str(hints, "event").to_string();
            answer(&mut rep, input_str(hints, "started"), &[], kind, &event, "", &anticheat_of(&exe));
            Ok((rep, route, "logs".to_string()))
        }
    })();
    #[cfg(not(target_arch = "wasm32"))]
    let _ = std::fs::remove_dir_all(native(&d));
    let texts: Vec<&str> = given.iter().map(|(_, _, t)| t.as_str()).collect();
    let newer = newer_components(&texts);
    match result {
        Ok((rep, route, mode)) => {
            let (findings, extra) = report_json(&rep, &route);
            json!({
                "ok": true,
                "mode": mode,
                "headline": rep.verdict,
                "route": if rep.route.is_empty() { route } else { rep.route.clone() },
                "ran": rep.ran,
                "never_ran": rep.never_ran,
                "whose_bug": extra["whose"],
                "findings": findings,
                "next_steps": extra["steps"],
                "newer": newer,
                "notes": notes,
                "known_from_reports": known::REPORTS_READ,
                "release": RELEASES,
            })
        }
        Err(e) => json!({
            "ok": false,
            "headline": if e.cls == "NoLogs" { "No log to read.".to_string() } else { "The diagnosis stopped on these logs.".to_string() },
            "error": format!("{}: {}", e.cls, e.msg),
            "whose_bug": {"kind": "unknown", "label": "", "stage": "", "component": "", "link": ""},
            "findings": [],
            "next_steps": [if e.cls == "NoLogs" {
                "Drop ReShade.log, dlss5-feed.log, OptiScaler.log, dlssnr-amd.log, the bridge log or a DLSS5-Autopilot report.".to_string()
            } else {
                "Report a bug on DLSS5-Autopilot with these logs: the doctor itself failed on them.".to_string()
            }],
            "newer": newer,
            "notes": notes,
            "release": RELEASES,
        }),
    }
}

/// JSON in, JSON out: {"files": {name: text}, "hints": {...}}.
pub fn run_json(input: &str) -> String {
    let v: Value = serde_json::from_str(input).unwrap_or(Value::Null);
    let files = v.get("files").and_then(Value::as_object).cloned().unwrap_or_default();
    let hints = v.get("hints").cloned().unwrap_or(Value::Null);
    diagnose_logs(&files, &hints).to_string()
}

// ------------------------------------------------------------ wasm exports

/// Memory for the page to write its input into.
#[no_mangle]
pub extern "C" fn ld_alloc(n: usize) -> *mut u8 {
    let mut v = Vec::<u8>::with_capacity(n.max(1));
    let p = v.as_mut_ptr();
    std::mem::forget(v);
    p
}

/// Give back what ld_alloc or ld_run handed out.
///
/// # Safety
/// `p` and `n` must come from ld_alloc(n) or from ld_run's answer.
#[no_mangle]
pub unsafe extern "C" fn ld_free(p: *mut u8, n: usize) {
    drop(Vec::from_raw_parts(p, 0, n.max(1)));
}

/// Run the diagnosis over the JSON at (p, n); the answer's pointer and
/// length come back packed as (ptr << 32) | len.
///
/// # Safety
/// `p` must point at `n` readable bytes.
#[no_mangle]
pub unsafe extern "C" fn ld_run(p: *const u8, n: usize) -> u64 {
    let input = String::from_utf8_lossy(std::slice::from_raw_parts(p, n)).into_owned();
    let out = run_json(&input).into_bytes().into_boxed_slice();
    let len = out.len();
    let ptr = Box::into_raw(out) as *mut u8;
    ((ptr as usize as u64) << 32) | len as u64
}

/// The diagnosis this build carries: the workspace version.
#[no_mangle]
pub extern "C" fn ld_version() -> u32 {
    let v: Vec<u32> = env!("CARGO_PKG_VERSION").split('.').map(|x| x.parse().unwrap_or(0)).collect();
    (v[0] << 16) | (v.get(1).copied().unwrap_or(0) << 8) | v.get(2).copied().unwrap_or(0)
}
