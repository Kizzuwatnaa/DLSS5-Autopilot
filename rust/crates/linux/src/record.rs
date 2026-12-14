//! The install record in the game folder and the uninstall that reads it.
//!
//! Same file name and the same keys the Windows installer writes
//! (dlss5-autopilot.json: files, sidelined, path, complete ...), with
//! forward slashes, so either build can take the other's install out on a
//! dual-boot disk. Backups follow the Windows rule: the game's original
//! sits beside ours as <name>.dlss5-autopilot-backup and is listed in
//! "files" too.

use std::fs;
use std::path::{Component, Path, PathBuf};

use serde_json::{json, Value};

pub use dlss5_installbase::{BACKUP_SUFFIX, LEGACY_MANIFESTS, MANIFEST, SIDELINE, SIDELINE_SUFFIX};

/// What an install wrote so far; kept as the steps run so a failure can be
/// rolled back from the same list.
#[derive(Clone, Debug, Default)]
pub struct Rec {
    pub files: Vec<String>,
    pub sidelined: Vec<String>,
    pub notes: Vec<String>,
    pub warnings: Vec<String>,
    pub components: serde_json::Map<String, Value>,
}

/// A record's relative path, or None when it would leave the folder (a
/// record is a file another program may have written: #69, #79).
pub fn safe_rel(rel: &str) -> Option<PathBuf> {
    let r = rel.replace('\\', "/");
    let p = PathBuf::from(&r);
    if r.is_empty() || r.starts_with('/') || r.contains(':') {
        return None;
    }
    for c in p.components() {
        match c {
            Component::Normal(_) | Component::CurDir => {}
            _ => return None,
        }
    }
    Some(p)
}

impl Rec {
    pub fn note_file(&mut self, rel: &str) {
        let r = rel.replace('\\', "/");
        if !self.files.contains(&r) {
            self.files.push(r);
        }
    }

    /// Before `rel` is written: keep the game's own file beside it, once.
    /// A file this install already wrote is not the game's.
    pub fn backup(&mut self, root: &Path, rel: &str) -> Result<(), String> {
        let r = rel.replace('\\', "/");
        let dst = root.join(&r);
        if self.files.contains(&r) || !dst.is_file() {
            return Ok(());
        }
        let b = format!("{r}{BACKUP_SUFFIX}");
        let bp = root.join(&b);
        if bp.exists() {
            // an older backup is the original; this file is a leftover of ours
            fs::remove_file(&dst).map_err(|e| format!("{}: {e}", dst.display()))?;
        } else {
            fs::rename(&dst, &bp).map_err(|e| format!("{}: {e}", dst.display()))?;
        }
        self.note_file(&b);
        Ok(())
    }

    /// Write `data` to root/rel, backing up the game's file first.
    pub fn put(&mut self, root: &Path, rel: &str, data: &[u8]) -> Result<(), String> {
        let dst = root.join(rel);
        if let Some(p) = dst.parent() {
            fs::create_dir_all(p).map_err(|e| format!("{}: {e}", p.display()))?;
        }
        self.backup(root, rel)?;
        fs::write(&dst, data).map_err(|e| format!("{}: {e}", dst.display()))?;
        self.note_file(rel);
        Ok(())
    }

    /// Move the files that break the feed out of the way (Windows: SIDELINE).
    pub fn sideline(&mut self, root: &Path) -> Result<(), String> {
        for n in SIDELINE {
            let p = root.join(n);
            let off = root.join(format!("{n}{SIDELINE_SUFFIX}"));
            if p.is_file() && !off.exists() {
                fs::rename(&p, &off).map_err(|e| format!("{}: {e}", p.display()))?;
                self.sidelined.push(n.to_string());
            }
        }
        Ok(())
    }

    pub fn to_json(&self, exe: &str, bits: u32, api: &str, route: &str, complete: bool, launch: &str) -> Value {
        json!({
            "version": 1,
            "tool": format!("{}-linux", env!("CARGO_PKG_VERSION")),
            "platform": "linux",
            "complete": complete,
            "exe": exe,
            "bitness": bits,
            "api": api,
            "proxy": "dxgi.dll",
            "provider": 3,
            "path": route,
            "reliability": "untested",
            "files": self.files,
            "skipped": [],
            "notes": self.notes,
            "warnings": self.warnings,
            "feed_helper": route == dlss5_installbase::FEEDER,
            "components": self.components,
            "sidelined": self.sidelined,
            "launch_options": launch,
        })
    }

    pub fn save(&self, root: &Path, v: &Value) -> Result<(), String> {
        let p = root.join(MANIFEST);
        let tmp = root.join(format!("{MANIFEST}.tmp"));
        let text = serde_json::to_string_pretty(v).map_err(|e| e.to_string())?;
        fs::write(&tmp, text).map_err(|e| format!("{}: {e}", tmp.display()))?;
        fs::rename(&tmp, &p).map_err(|e| format!("{}: {e}", p.display()))
    }
}

/// The record in `root`, ours or an older release's, if it reads as an object.
pub fn load(root: &Path) -> Option<(PathBuf, Value)> {
    std::iter::once(MANIFEST).chain(LEGACY_MANIFESTS.iter().copied()).find_map(|n| {
        let p = root.join(n);
        let v: Value = serde_json::from_slice(&fs::read(&p).ok()?).ok()?;
        v.is_object().then_some((p, v))
    })
}

fn strs(v: &Value, k: &str) -> Vec<String> {
    v.get(k).and_then(|x| x.as_array()).map(|a| a.iter().filter_map(|s| s.as_str().map(str::to_string)).collect()).unwrap_or_default()
}

/// Remove what the record lists, put the game's originals back, remove the
/// record. Returns one line per action. A path that leaves the folder is
/// skipped and said, never followed.
pub fn uninstall(root: &Path) -> Result<Vec<String>, String> {
    let Some((man, v)) = load(root) else {
        return Err(format!("No install record ({MANIFEST}) in {}.", root.display()));
    };
    let mut out = Vec::new();
    if v.get("platform").and_then(|p| p.as_str()) != Some("linux") {
        out.push("this record was written by the Windows build; its files are removed here, but anything it \
registered in Windows (layers, registry) is not reachable from Linux"
            .into());
    }
    let files = strs(&v, "files");
    let (backups, ours): (Vec<&String>, Vec<&String>) = files.iter().partition(|f| f.ends_with(BACKUP_SUFFIX));
    let mut dirs: Vec<PathBuf> = Vec::new();
    for f in ours {
        let Some(rel) = safe_rel(f) else {
            out.push(format!("skipped {f}: outside the game folder"));
            continue;
        };
        let p = root.join(&rel);
        if p.is_file() {
            fs::remove_file(&p).map_err(|e| format!("{}: {e}", p.display()))?;
            out.push(format!("removed {}", rel.display()));
        }
        let mut d = rel.parent().map(Path::to_path_buf);
        while let Some(x) = d.filter(|x| !x.as_os_str().is_empty()) {
            dirs.push(x.clone());
            d = x.parent().map(Path::to_path_buf);
        }
    }
    for b in backups {
        let Some(rel) = safe_rel(b) else {
            out.push(format!("skipped {b}: outside the game folder"));
            continue;
        };
        let bp = root.join(&rel);
        let s = rel.to_string_lossy();
        let orig = root.join(&s[..s.len() - BACKUP_SUFFIX.len()]);
        if bp.is_file() {
            if orig.exists() {
                fs::remove_file(&orig).map_err(|e| format!("{}: {e}", orig.display()))?;
            }
            fs::rename(&bp, &orig).map_err(|e| format!("{}: {e}", bp.display()))?;
            out.push(format!("restored the game's {}", &s[..s.len() - BACKUP_SUFFIX.len()]));
        }
    }
    for n in strs(&v, "sidelined") {
        if safe_rel(&n).is_none() || n.contains('/') || n.contains('\\') {
            continue;
        }
        let off = root.join(format!("{n}{SIDELINE_SUFFIX}"));
        let p = root.join(&n);
        if off.is_file() && !p.exists() {
            fs::rename(&off, &p).map_err(|e| format!("{}: {e}", off.display()))?;
            out.push(format!("put back {n}"));
        }
    }
    // deepest first; only folders left empty, never the game folder itself
    dirs.sort_by_key(|d| std::cmp::Reverse(d.components().count()));
    dirs.dedup();
    for d in dirs {
        let _ = fs::remove_dir(root.join(d));
    }
    fs::remove_file(&man).map_err(|e| format!("{}: {e}", man.display()))?;
    out.push(format!("removed {}", man.file_name().unwrap_or_default().to_string_lossy()));
    Ok(out)
}

// ----------------------------------------------------------------- the index

/// Where this tool remembers the folders it installed into, for `status`
/// and `uninstall` by name: $XDG_DATA_HOME/dlss5-autopilot-linux/installs.json.
pub fn index_path(data: &Path) -> PathBuf {
    data.join("dlss5-autopilot-linux/installs.json")
}

#[derive(Clone, Debug, PartialEq)]
pub struct Entry {
    pub name: String,
    pub id: String,
    pub store: String,
    pub root: PathBuf,
}

pub fn index_read(data: &Path) -> Vec<Entry> {
    let Ok(b) = fs::read(index_path(data)) else { return vec![] };
    let Ok(Value::Array(a)) = serde_json::from_slice::<Value>(&b) else { return vec![] };
    let s = |v: &Value, k: &str| v.get(k).and_then(|x| x.as_str()).unwrap_or("").to_string();
    a.iter()
        .filter(|v| !s(v, "root").is_empty())
        .map(|v| Entry { name: s(v, "name"), id: s(v, "id"), store: s(v, "store"), root: PathBuf::from(s(v, "root")) })
        .collect()
}

pub fn index_write(data: &Path, entries: &[Entry]) -> Result<(), String> {
    let p = index_path(data);
    if let Some(d) = p.parent() {
        fs::create_dir_all(d).map_err(|e| format!("{}: {e}", d.display()))?;
    }
    let a: Vec<Value> = entries
        .iter()
        .map(|e| json!({"name": e.name, "id": e.id, "store": e.store, "root": e.root.to_string_lossy()}))
        .collect();
    fs::write(&p, serde_json::to_string_pretty(&a).unwrap_or_default()).map_err(|e| format!("{}: {e}", p.display()))
}

/// Add or replace (by root), or drop when `e` is None.
pub fn index_set(data: &Path, root: &Path, e: Option<Entry>) -> Result<(), String> {
    let mut v: Vec<Entry> = index_read(data).into_iter().filter(|x| x.root != root).collect();
    v.extend(e);
    index_write(data, &v)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::testdir::TestDir;

    #[test]
    fn safe_paths() {
        assert!(safe_rel("dxgi.dll").is_some());
        assert!(safe_rel("host64\\dxgi.dll").is_some());
        for bad in ["", "/etc/passwd", "../x", "a/../../x", "C:\\x", "\\\\srv\\x"] {
            assert!(safe_rel(bad).is_none(), "{bad}");
        }
    }

    #[test]
    fn install_then_uninstall_restores_the_game() {
        let t = TestDir::new("rec");
        let root = t.path("game");
        t.write(&root.join("dxgi.dll"), "GAME");
        t.write(&root.join("d3dcompiler_47.dll"), "OLD");
        t.write(&root.join("game.exe"), "MZ");
        let mut r = Rec::default();
        r.sideline(&root).unwrap();
        r.put(&root, "dxgi.dll", b"RESHADE").unwrap();
        r.put(&root, "dxgi.dll", b"RESHADE2").unwrap(); // a second write is not a second backup
        r.put(&root, "host64/dxgi.dll", b"R").unwrap();
        r.put(&root, "reshade-shaders/Shaders/include/a.fxh", b"x").unwrap();
        assert_eq!(r.files, ["dxgi.dll.dlss5-autopilot-backup", "dxgi.dll", "host64/dxgi.dll", "reshade-shaders/Shaders/include/a.fxh"]);
        r.save(&root, &r.to_json("game.exe", 64, "DX11", "renodx", true, "x")).unwrap();
        let lines = uninstall(&root).unwrap();
        assert!(lines.iter().any(|l| l.contains("restored")));
        assert_eq!(fs::read(root.join("dxgi.dll")).unwrap(), b"GAME");
        assert_eq!(fs::read(root.join("d3dcompiler_47.dll")).unwrap(), b"OLD");
        assert!(!root.join("host64").exists());
        assert!(!root.join("reshade-shaders").exists());
        assert!(!root.join(MANIFEST).exists());
        assert!(root.join("game.exe").exists());
    }

    #[test]
    fn hostile_record_never_leaves_the_folder() {
        let t = TestDir::new("hostile");
        let root = t.path("game");
        let outside = t.path("outside.txt");
        t.write(&outside, "keep");
        let rel_out = "../outside.txt";
        t.write(
            &root.join(MANIFEST),
            &json!({"files": [rel_out, 5, null, format!("{rel_out}{BACKUP_SUFFIX}")], "sidelined": ["../x", {}]}).to_string(),
        );
        let lines = uninstall(&root).unwrap();
        assert!(outside.exists());
        assert!(lines.iter().filter(|l| l.starts_with("skipped")).count() == 2);
        // not an object: no record
        t.write(&root.join(MANIFEST), "[1,2]");
        assert!(uninstall(&root).is_err());
    }

    #[test]
    fn windows_record_with_backslashes() {
        let t = TestDir::new("winrec");
        let root = t.path("game");
        t.write(&root.join("reshade-shaders/Shaders/DLSS5_Feed.fx"), "x");
        t.write(&root.join(MANIFEST), &json!({"files": ["reshade-shaders\\Shaders\\DLSS5_Feed.fx"]}).to_string());
        let lines = uninstall(&root).unwrap();
        assert!(lines[0].contains("Windows build"));
        assert!(!root.join("reshade-shaders").exists());
    }

    #[test]
    fn index_roundtrip() {
        let t = TestDir::new("index");
        let d = t.path("data");
        let e = |n: &str| Entry { name: n.into(), id: "1".into(), store: "Steam".into(), root: PathBuf::from(format!("/g/{n}")) };
        index_set(&d, Path::new("/g/a"), Some(e("a"))).unwrap();
        index_set(&d, Path::new("/g/b"), Some(e("b"))).unwrap();
        index_set(&d, Path::new("/g/a"), None).unwrap();
        assert_eq!(index_read(&d), vec![e("b")]);
        t.write(&index_path(&d), "{bad");
        assert!(index_read(&d).is_empty());
    }
}
