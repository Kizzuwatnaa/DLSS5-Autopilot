//! The Windows resources of dlss5-autopilot.exe: the icon, the version
//! block and the manifest the Python exe carries (version_info.txt and
//! PyInstaller's manifest), plus per-monitor DPI awareness.
//!
//! An .exe with no company, product or version is one of the signals
//! machine-learning antivirus models weigh, and SignPath's artifact
//! configuration refuses a file whose product name is not "DLSS 5
//! Autopilot" or whose product version is not the release's. The .res is
//! written here byte by byte and handed to link.exe, which takes a .res as
//! an input: no resource compiler, no build dependency.

use std::path::{Path, PathBuf};

const COMPANY: &str = "Kizzuwatnaa";
const DESCRIPTION: &str = "DLSS 5 Autopilot - installs DLSS 5 neural rendering into your games";
const INTERNAL: &str = "dlss5-autopilot";
const COPYRIGHT: &str = "MIT licensed. Not affiliated with NVIDIA.";
const ORIGINAL: &str = "DLSS5-Autopilot-rs.exe";
const PRODUCT: &str = "DLSS 5 Autopilot";
const COMMENTS: &str = "https://github.com/Kizzuwatnaa/DLSS5-Autopilot";

/// PyInstaller's manifest (asInvoker, the supported OS list, long paths,
/// Common Controls 6) with the DPI awareness win.rs also asks for at run
/// time: PerMonitorV2, falling back to per-monitor on older Windows 10.
const MANIFEST: &str = r#"<?xml version="1.0" encoding="UTF-8" standalone="yes"?>
<assembly xmlns="urn:schemas-microsoft-com:asm.v1" manifestVersion="1.0">
  <trustInfo xmlns="urn:schemas-microsoft-com:asm.v3">
    <security>
      <requestedPrivileges>
        <requestedExecutionLevel level="asInvoker" uiAccess="false"/>
      </requestedPrivileges>
    </security>
  </trustInfo>
  <compatibility xmlns="urn:schemas-microsoft-com:compatibility.v1">
    <application>
      <supportedOS Id="{e2011457-1546-43c5-a5fe-008deee3d3f0}"/>
      <supportedOS Id="{35138b9a-5d96-4fbd-8e2d-a2440225f93a}"/>
      <supportedOS Id="{4a2f28e3-53b9-4441-ba9c-d69d4a4a6e38}"/>
      <supportedOS Id="{1f676c76-80e1-4239-95bb-83d0f6d0da78}"/>
      <supportedOS Id="{8e0f7a12-bfb3-4fe8-b9a5-48fd50a15a9a}"/>
    </application>
  </compatibility>
  <application xmlns="urn:schemas-microsoft-com:asm.v3">
    <windowsSettings>
      <longPathAware xmlns="http://schemas.microsoft.com/SMI/2016/WindowsSettings">true</longPathAware>
      <dpiAware xmlns="http://schemas.microsoft.com/SMI/2005/WindowsSettings">true/pm</dpiAware>
      <dpiAwareness xmlns="http://schemas.microsoft.com/SMI/2016/WindowsSettings">PerMonitorV2, PerMonitor</dpiAwareness>
    </windowsSettings>
  </application>
  <dependency>
    <dependentAssembly>
      <assemblyIdentity type="win32" name="Microsoft.Windows.Common-Controls" version="6.0.0.0" processorArchitecture="*" publicKeyToken="6595b64144ccf1df" language="*"/>
    </dependentAssembly>
  </dependency>
</assembly>
"#;

const RT_ICON: u16 = 3;
const RT_GROUP_ICON: u16 = 14;
const RT_VERSION: u16 = 16;
const RT_MANIFEST: u16 = 24;
const LANG_EN_US: u16 = 0x0409;

fn main() {
    let dir = PathBuf::from(std::env::var("CARGO_MANIFEST_DIR").unwrap());
    let icon = dir.join("assets").join("icon.ico");
    println!("cargo:rerun-if-changed=build.rs");
    println!("cargo:rerun-if-changed={}", icon.display());
    let version = std::env::var("CARGO_PKG_VERSION").unwrap();
    check_version(&dir, &version);
    if std::env::var("CARGO_CFG_TARGET_OS").as_deref() != Ok("windows")
        || std::env::var("CARGO_CFG_TARGET_ENV").as_deref() != Ok("msvc")
    {
        println!("cargo:warning=no Windows resources: link.exe (msvc) takes the .res");
        return;
    }
    let out = PathBuf::from(std::env::var("OUT_DIR").unwrap()).join("dlss5-autopilot.res");
    let res = build_res(&std::fs::read(&icon).expect("assets/icon.ico"), &version);
    std::fs::write(&out, res).unwrap();
    println!("cargo:rustc-link-arg-bin=dlss5-autopilot={}", out.display());
}

/// The exe's version is the workspace's; dlss5-update's VERSION and the
/// Python side's version_info.txt must say the same, or a release would
/// name two versions.
fn check_version(dir: &Path, version: &str) {
    let update = dir.join("..").join("update").join("src").join("lib.rs");
    println!("cargo:rerun-if-changed={}", update.display());
    if let Ok(src) = std::fs::read_to_string(&update) {
        let want = format!("pub const VERSION: &str = \"{version}\";");
        assert!(src.contains(&want), "dlss5-update VERSION is not the workspace version {version}");
    }
    let info = dir.join("..").join("..").join("..").join("version_info.txt");
    println!("cargo:rerun-if-changed={}", info.display());
    if let Ok(src) = std::fs::read_to_string(&info) {
        let want = format!("StringStruct('ProductVersion', '{version}.0')");
        assert!(src.contains(&want), "version_info.txt's ProductVersion is not {version}.0");
    }
}

fn parts(version: &str) -> [u16; 4] {
    let mut p = [0u16; 4];
    for (i, x) in version.split(['.', '-', '+']).take(3).enumerate() {
        p[i] = x.parse().unwrap_or(0);
    }
    p
}

fn wide(s: &str) -> Vec<u8> {
    s.encode_utf16().chain(Some(0)).flat_map(|u| u.to_le_bytes()).collect()
}

fn pad4(b: &mut Vec<u8>) {
    while !b.len().is_multiple_of(4) {
        b.push(0);
    }
}

/// One resource entry: a header naming type and id by ordinal, then the data.
fn entry(out: &mut Vec<u8>, kind: u16, id: u16, flags: u16, data: &[u8]) {
    out.extend_from_slice(&(data.len() as u32).to_le_bytes());
    out.extend_from_slice(&32u32.to_le_bytes());
    for x in [0xFFFF, kind, 0xFFFF, id] {
        out.extend_from_slice(&x.to_le_bytes());
    }
    out.extend_from_slice(&0u32.to_le_bytes()); // DataVersion
    out.extend_from_slice(&flags.to_le_bytes());
    out.extend_from_slice(&(if kind == 0 { 0 } else { LANG_EN_US }).to_le_bytes());
    out.extend_from_slice(&0u32.to_le_bytes()); // Version
    out.extend_from_slice(&0u32.to_le_bytes()); // Characteristics
    out.extend_from_slice(data);
    pad4(out);
}

/// A VS_VERSIONINFO node: wLength, wValueLength, wType, key, value, children.
fn node(key: &str, kind: u16, value: &[u8], value_len: u16, children: &[Vec<u8>]) -> Vec<u8> {
    let mut b = vec![0, 0];
    b.extend_from_slice(&value_len.to_le_bytes());
    b.extend_from_slice(&kind.to_le_bytes());
    b.extend_from_slice(&wide(key));
    pad4(&mut b);
    b.extend_from_slice(value);
    for c in children {
        pad4(&mut b);
        b.extend_from_slice(c);
    }
    let n = b.len() as u16;
    b[..2].copy_from_slice(&n.to_le_bytes());
    b
}

fn version_block(version: &str) -> Vec<u8> {
    let p = parts(version);
    let dotted = format!("{}.{}.{}.{}", p[0], p[1], p[2], p[3]);
    let ms = ((p[0] as u32) << 16) | p[1] as u32;
    let ls = ((p[2] as u32) << 16) | p[3] as u32;
    let mut fixed = Vec::new();
    for x in [0xFEEF04BDu32, 0x0001_0000, ms, ls, ms, ls, 0x3f, 0, 0x40004, 1, 0, 0, 0] {
        fixed.extend_from_slice(&x.to_le_bytes());
    }
    let strings: Vec<Vec<u8>> = [
        ("CompanyName", COMPANY),
        ("FileDescription", DESCRIPTION),
        ("FileVersion", dotted.as_str()),
        ("InternalName", INTERNAL),
        ("LegalCopyright", COPYRIGHT),
        ("OriginalFilename", ORIGINAL),
        ("ProductName", PRODUCT),
        ("ProductVersion", dotted.as_str()),
        ("Comments", COMMENTS),
    ]
    .iter()
    .map(|(k, v)| {
        let w = wide(v);
        node(k, 1, &w, (w.len() / 2) as u16, &[])
    })
    .collect();
    let table = node("040904B0", 1, &[], 0, &strings);
    let sfi = node("StringFileInfo", 1, &[], 0, &[table]);
    let mut tr = Vec::new();
    tr.extend_from_slice(&1033u16.to_le_bytes());
    tr.extend_from_slice(&1200u16.to_le_bytes());
    let var = node("Translation", 0, &tr, 4, &[]);
    let vfi = node("VarFileInfo", 1, &[], 0, &[var]);
    node("VS_VERSION_INFO", 0, &fixed, fixed.len() as u16, &[sfi, vfi])
}

fn build_res(ico: &[u8], version: &str) -> Vec<u8> {
    let mut out = Vec::new();
    entry(&mut out, 0, 0, 0, &[]); // the empty first entry every .res starts with
    let u16_at = |o: usize| u16::from_le_bytes([ico[o], ico[o + 1]]);
    let u32_at = |o: usize| u32::from_le_bytes([ico[o], ico[o + 1], ico[o + 2], ico[o + 3]]);
    assert!(ico.len() >= 6 && u16_at(2) == 1, "icon.ico is not an icon");
    let count = u16_at(4) as usize;
    let mut group = Vec::new();
    group.extend_from_slice(&0u16.to_le_bytes());
    group.extend_from_slice(&1u16.to_le_bytes());
    group.extend_from_slice(&(count as u16).to_le_bytes());
    for i in 0..count {
        let e = 6 + 16 * i;
        let size = u32_at(e + 8) as usize;
        let at = u32_at(e + 12) as usize;
        let id = (i + 1) as u16;
        entry(&mut out, RT_ICON, id, 0x1010, &ico[at..at + size]);
        group.extend_from_slice(&ico[e..e + 12]); // width .. bytes in res
        group.extend_from_slice(&id.to_le_bytes());
    }
    entry(&mut out, RT_GROUP_ICON, 1, 0x1030, &group);
    entry(&mut out, RT_VERSION, 1, 0x0030, &version_block(version));
    entry(&mut out, RT_MANIFEST, 1, 0x0030, MANIFEST.as_bytes());
    out
}
