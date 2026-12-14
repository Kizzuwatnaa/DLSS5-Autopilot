//! Where Linux stores keep their games: Steam (native, ~/.steam symlinks,
//! Flatpak), Heroic (Epic / GOG / Amazon) and Lutris. Every path is built
//! from a `Home` so the tests run on fake trees.

use std::collections::HashSet;
use std::fs;
use std::path::{Path, PathBuf};

use crate::vdf;

/// The directories a scan starts from.
#[derive(Clone, Debug)]
pub struct Home {
    pub home: PathBuf,
    /// $XDG_DATA_HOME or ~/.local/share
    pub data: PathBuf,
    /// $XDG_CONFIG_HOME or ~/.config
    pub config: PathBuf,
}

impl Home {
    pub fn at(home: &Path) -> Home {
        Home { home: home.to_path_buf(), data: home.join(".local/share"), config: home.join(".config") }
    }

    pub fn from_env() -> Home {
        let home = std::env::var_os("HOME").map(PathBuf::from).unwrap_or_else(|| PathBuf::from("/"));
        let xdg = |k: &str, d: PathBuf| match std::env::var_os(k) {
            Some(v) if Path::new(&v).is_absolute() => PathBuf::from(v),
            _ => d,
        };
        Home { data: xdg("XDG_DATA_HOME", home.join(".local/share")), config: xdg("XDG_CONFIG_HOME", home.join(".config")), home }
    }
}

pub const STEAM_FLATPAK: &str = ".var/app/com.valvesoftware.Steam";
pub const HEROIC_FLATPAK: &str = ".var/app/com.heroicgameslauncher.hgl";
pub const LUTRIS_FLATPAK: &str = ".var/app/net.lutris.Lutris";

#[derive(Clone, Debug, PartialEq)]
pub enum Store {
    Steam,
    Heroic,
    Lutris,
    Manual,
}

impl Store {
    pub fn label(&self) -> &'static str {
        match self {
            Store::Steam => "Steam",
            Store::Heroic => "Heroic",
            Store::Lutris => "Lutris",
            Store::Manual => "Manual",
        }
    }
}

/// One installed game as its store lists it.
#[derive(Clone, Debug)]
pub struct Found {
    pub name: String,
    /// Steam app id, Heroic appName or the Lutris config's slug
    pub id: String,
    pub folder: PathBuf,
    pub store: Store,
    /// The Wine prefix (the folder holding drive_c), when one exists
    pub prefix: Option<PathBuf>,
    /// Installed through the Flatpak build of the store
    pub flatpak: bool,
}

fn real(p: &Path) -> PathBuf {
    fs::canonicalize(p).unwrap_or_else(|_| p.to_path_buf())
}

/// Every Steam root on this machine, each once (~/.steam/steam is usually a
/// symlink to ~/.local/share/Steam). (root, is_flatpak)
pub fn steam_roots(h: &Home) -> Vec<(PathBuf, bool)> {
    let cands = [
        (h.home.join(".steam/steam"), false),
        (h.home.join(".steam/root"), false),
        (h.data.join("Steam"), false),
        (h.home.join(".local/share/Steam"), false),
        (h.home.join(STEAM_FLATPAK).join(".local/share/Steam"), true),
        (h.home.join(STEAM_FLATPAK).join("data/Steam"), true),
    ];
    let mut seen = HashSet::new();
    let mut out = Vec::new();
    for (p, fp) in cands {
        if p.join("steamapps").is_dir() && seen.insert(real(&p)) {
            out.push((p, fp));
        }
    }
    out
}

/// The root itself plus every library libraryfolders.vdf names, each once.
pub fn steam_libraries(root: &Path) -> Vec<PathBuf> {
    let mut libs = vec![root.to_path_buf()];
    let mut seen: HashSet<PathBuf> = HashSet::from([real(root)]);
    let Ok(text) = fs::read(root.join("steamapps/libraryfolders.vdf")) else { return libs };
    let n = vdf::parse(&String::from_utf8_lossy(&text));
    let Some(lf) = n.get("libraryfolders") else { return libs };
    for (_, v) in lf.entries() {
        // new format: "0" { "path" "..." }; old format: "1" "/path"
        let p = match v {
            vdf::Node::Obj(_) => v.str("path").map(str::to_string),
            vdf::Node::Str(s) if s.starts_with('/') => Some(s.clone()),
            vdf::Node::Str(_) => None,
        };
        if let Some(p) = p.map(PathBuf::from) {
            if p.join("steamapps").is_dir() && seen.insert(real(&p)) {
                libs.push(p);
            }
        }
    }
    libs
}

/// One appmanifest_<id>.acf: (appid, name, installdir, installed).
pub fn parse_acf(text: &str) -> Option<(String, String, String, bool)> {
    let n = vdf::parse(text);
    let a = n.get("AppState")?;
    let id = a.str("appid")?.to_string();
    let dir = a.str("installdir")?.to_string();
    let name = a.str("name").unwrap_or(&dir).to_string();
    // StateFlags bit 2 (4) = fully installed; an absent value is read as
    // installed, a half-downloaded game says 1026 or 1030 and still has 4.
    let installed = match a.str("StateFlags") {
        Some(s) => s.trim().parse::<u64>().map(|f| f & 4 != 0).unwrap_or(true),
        None => true,
    };
    if dir.is_empty() || dir.contains('/') || dir == ".." {
        return None;
    }
    Some((id, name, dir, installed))
}

/// Steam's own runtimes and compatibility tools are listed as apps too.
pub fn is_steam_tool(id: &str, name: &str, folder: &Path) -> bool {
    const IDS: [&str; 2] = ["228980", "1070560"];
    let l = name.to_lowercase();
    IDS.contains(&id)
        || l.starts_with("proton")
        || l.starts_with("steam linux runtime")
        || l.starts_with("steamworks common")
        || folder.join("toolmanifest.vdf").is_file()
}

/// compatdata/<appid>/pfx in the game's own library first, then any.
pub fn proton_prefix(libs: &[PathBuf], own: &Path, appid: &str) -> Option<PathBuf> {
    std::iter::once(own)
        .chain(libs.iter().map(PathBuf::as_path))
        .map(|l| l.join("steamapps/compatdata").join(appid).join("pfx"))
        .find(|p| p.is_dir())
}

pub fn steam_games(h: &Home) -> Vec<Found> {
    let mut out = Vec::new();
    let mut seen = HashSet::new();
    for (root, flatpak) in steam_roots(h) {
        let libs = steam_libraries(&root);
        for lib in &libs {
            let apps = lib.join("steamapps");
            let Ok(rd) = fs::read_dir(&apps) else { continue };
            let mut names: Vec<PathBuf> = rd.flatten().map(|e| e.path()).collect();
            names.sort();
            for p in names {
                let fname = p.file_name().map(|s| s.to_string_lossy().into_owned()).unwrap_or_default();
                if !(fname.starts_with("appmanifest_") && fname.ends_with(".acf")) {
                    continue;
                }
                let Ok(b) = fs::read(&p) else { continue };
                let Some((id, name, dir, installed)) = parse_acf(&String::from_utf8_lossy(&b)) else { continue };
                let folder = apps.join("common").join(&dir);
                if !installed || !folder.is_dir() || is_steam_tool(&id, &name, &folder) || !seen.insert(real(&folder)) {
                    continue;
                }
                let prefix = proton_prefix(&libs, lib, &id);
                out.push(Found { name, id, folder, store: Store::Steam, prefix, flatpak });
            }
        }
    }
    out
}

fn read_json(p: &Path) -> Option<serde_json::Value> {
    serde_json::from_slice(&fs::read(p).ok()?).ok()
}

/// Heroic's prefix for a game: GamesConfig/<appName>.json winePrefix. A
/// Proton prefix keeps drive_c one level down, in pfx/.
pub fn heroic_prefix(cfg: &Path, app: &str) -> Option<PathBuf> {
    let v = read_json(&cfg.join("GamesConfig").join(format!("{app}.json")))?;
    let wp = PathBuf::from(v.get(app)?.get("winePrefix")?.as_str()?);
    [wp.join("pfx"), wp].into_iter().find(|p| p.join("drive_c").is_dir())
}

pub fn heroic_games(h: &Home) -> Vec<Found> {
    let mut out = Vec::new();
    for (cfg, flatpak) in [(h.config.join("heroic"), false), (h.home.join(HEROIC_FLATPAK).join("config/heroic"), true)] {
        if !cfg.is_dir() {
            continue;
        }
        let mut add = |app: &str, title: &str, path: &str, platform: &str| {
            if platform.eq_ignore_ascii_case("linux") || path.is_empty() {
                return;
            }
            let folder = PathBuf::from(path);
            if !folder.is_dir() {
                return;
            }
            let name = if title.is_empty() {
                folder.file_name().map(|s| s.to_string_lossy().into_owned()).unwrap_or_default()
            } else {
                title.to_string()
            };
            let prefix = heroic_prefix(&cfg, app);
            out.push(Found { name, id: app.to_string(), folder, store: Store::Heroic, prefix, flatpak });
        };
        let s = |v: &serde_json::Value, k: &str| v.get(k).and_then(|x| x.as_str()).unwrap_or("").to_string();
        // Epic, through legendary: {appName: {title, install_path, platform}}
        if let Some(serde_json::Value::Object(m)) = read_json(&cfg.join("legendaryConfig/legendary/installed.json")) {
            for (app, v) in &m {
                add(app, &s(v, "title"), &s(v, "install_path"), &s(v, "platform"));
            }
        }
        // GOG: {"installed": [{appName, install_path, platform}]}
        if let Some(v) = read_json(&cfg.join("gog_store/installed.json")) {
            for g in v.get("installed").and_then(|x| x.as_array()).into_iter().flatten() {
                add(&s(g, "appName"), "", &s(g, "install_path"), &s(g, "platform"));
            }
        }
        // Amazon, through nile: [{id, path}]
        if let Some(serde_json::Value::Array(a)) = read_json(&cfg.join("nile_config/nile/installed.json")) {
            for g in &a {
                add(&s(g, "id"), "", &s(g, "path"), "");
            }
        }
    }
    out
}

/// The keys a Lutris game config holds under `game:` (exe, prefix,
/// working_dir) and whether it is a Wine game. Lutris writes plain YAML
/// with two-space indents; only scalar values are read.
pub fn parse_lutris_yml(text: &str) -> (Vec<(String, String)>, bool) {
    let mut section = String::new();
    let mut keys = Vec::new();
    let mut wine = false;
    for line in text.lines() {
        if line.trim().is_empty() || line.trim_start().starts_with('#') {
            continue;
        }
        let indented = line.starts_with(' ') || line.starts_with('\t');
        let Some((k, v)) = line.trim().split_once(':') else { continue };
        let v = v.trim().trim_matches(|c| c == '\'' || c == '"').to_string();
        if !indented {
            section = k.to_string();
            if k == "wine" {
                wine = true;
            }
        } else if section == "game" && !v.is_empty() {
            keys.push((k.trim().to_string(), v));
        }
    }
    (keys, wine)
}

pub fn lutris_games(h: &Home) -> Vec<Found> {
    let dirs = [
        (h.config.join("lutris/games"), false),
        (h.data.join("lutris/games"), false),
        (h.home.join(LUTRIS_FLATPAK).join("config/lutris/games"), true),
        (h.home.join(LUTRIS_FLATPAK).join("data/lutris/games"), true),
    ];
    let mut out = Vec::new();
    let mut seen = HashSet::new();
    for (d, flatpak) in dirs {
        let Ok(rd) = fs::read_dir(&d) else { continue };
        let mut files: Vec<PathBuf> = rd.flatten().map(|e| e.path()).collect();
        files.sort();
        for f in files {
            if f.extension().and_then(|x| x.to_str()) != Some("yml") {
                continue;
            }
            let Ok(t) = fs::read_to_string(&f) else { continue };
            let (keys, wine) = parse_lutris_yml(&t);
            let get = |k: &str| keys.iter().find(|(a, _)| a == k).map(|(_, v)| PathBuf::from(v));
            let exe = get("exe");
            let is_exe = exe.as_ref().is_some_and(|e| e.to_string_lossy().to_lowercase().ends_with(".exe"));
            if !wine && !is_exe {
                continue;
            }
            let prefix = get("prefix").filter(|p| p.join("drive_c").is_dir());
            // a relative exe is relative to the prefix
            let exe = match (exe, &prefix) {
                (Some(e), Some(p)) if e.is_relative() => Some(p.join(e)),
                (e, _) => e,
            };
            let Some(folder) = get("working_dir").or_else(|| exe.as_ref().and_then(|e| e.parent().map(Path::to_path_buf))) else {
                continue;
            };
            if !folder.is_dir() || !seen.insert(real(&folder)) {
                continue;
            }
            let stem = f.file_stem().map(|s| s.to_string_lossy().into_owned()).unwrap_or_default();
            // "<slug>-<timestamp>.yml"
            let slug = match stem.rsplit_once('-') {
                Some((a, b)) if !b.is_empty() && b.chars().all(|c| c.is_ascii_digit()) => a.to_string(),
                _ => stem.clone(),
            };
            out.push(Found { name: slug.replace('-', " "), id: slug, folder, store: Store::Lutris, prefix, flatpak });
        }
    }
    out
}

pub fn all_games(h: &Home) -> Vec<Found> {
    let mut v = steam_games(h);
    v.extend(heroic_games(h));
    v.extend(lutris_games(h));
    v
}

/// Games matching `what`: an exact id, else a case-insensitive part of the name.
pub fn pick<'a>(games: &'a [Found], what: &str) -> Vec<&'a Found> {
    let exact: Vec<&Found> = games.iter().filter(|g| g.id == what).collect();
    if !exact.is_empty() {
        return exact;
    }
    let w = what.to_lowercase();
    let same: Vec<&Found> = games.iter().filter(|g| g.name.to_lowercase() == w).collect();
    if !same.is_empty() {
        return same;
    }
    games.iter().filter(|g| g.name.to_lowercase().contains(&w)).collect()
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::testdir::TestDir;

    /// A path as Steam writes it into a .vdf (the tests also run on Windows).
    fn vdf_esc(p: &Path) -> String {
        p.display().to_string().replace('\\', r"\\")
    }

    fn steam_tree(t: &TestDir) -> Home {
        let h = Home::at(&t.path("home"));
        let root = h.data.join("Steam");
        let lib2 = t.path("sd");
        t.write(
            &root.join("steamapps/libraryfolders.vdf"),
            &format!(
                "\"libraryfolders\"\n{{\n\"0\" {{ \"path\" \"{}\" }}\n\"1\" {{ \"path\" \"{}\" }}\n\"2\" {{ \"path\" \"/nonexistent\" }}\n}}",
                vdf_esc(&root),
                vdf_esc(&lib2)
            ),
        );
        let acf = |id: &str, name: &str, dir: &str, flags: &str| {
            format!("\"AppState\"\n{{\n\"appid\" \"{id}\"\n\"name\" \"{name}\"\n\"installdir\" \"{dir}\"\n\"StateFlags\" \"{flags}\"\n}}")
        };
        t.write(&root.join("steamapps/appmanifest_100.acf"), &acf("100", "Game A", "GameA", "4"));
        t.write(&root.join("steamapps/common/GameA/a.exe"), "MZ");
        t.write(&root.join("steamapps/appmanifest_1493710.acf"), &acf("1493710", "Proton Experimental", "Proton - Experimental", "4"));
        t.write(&root.join("steamapps/common/Proton - Experimental/toolmanifest.vdf"), "x");
        t.write(&root.join("steamapps/appmanifest_300.acf"), &acf("300", "Half", "Half", "1026"));
        t.write(&root.join("steamapps/common/Half/x"), "");
        t.write(&lib2.join("steamapps/appmanifest_200.acf"), &acf("200", "Game B", "GameB", "6"));
        t.write(&lib2.join("steamapps/common/GameB/b.exe"), "MZ");
        // B's prefix lives in the main library, A's beside it
        t.mkdir(&root.join("steamapps/compatdata/200/pfx/drive_c"));
        t.mkdir(&root.join("steamapps/compatdata/100/pfx/drive_c"));
        h
    }

    #[test]
    fn steam_libraries_games_and_prefixes() {
        let t = TestDir::new("steam");
        let h = steam_tree(&t);
        let roots = steam_roots(&h);
        assert_eq!(roots.len(), 1);
        assert_eq!(steam_libraries(&roots[0].0).len(), 2);
        let g = steam_games(&h);
        let names: Vec<&str> = g.iter().map(|x| x.name.as_str()).collect();
        assert_eq!(names, ["Game A", "Game B"]);
        assert!(g[0].prefix.as_ref().unwrap().ends_with("steamapps/compatdata/100/pfx"));
        assert!(g[1].prefix.as_ref().unwrap().starts_with(&h.data));
        assert!(!g[0].flatpak);
    }

    #[test]
    fn flatpak_steam() {
        let t = TestDir::new("flatpak");
        let h = Home::at(&t.path("home"));
        let root = h.home.join(STEAM_FLATPAK).join("data/Steam");
        t.write(&root.join("steamapps/appmanifest_5.acf"), "\"AppState\" { \"appid\" \"5\" \"installdir\" \"G\" }");
        t.mkdir(&root.join("steamapps/common/G"));
        let g = steam_games(&h);
        assert_eq!(g.len(), 1);
        assert!(g[0].flatpak);
        assert_eq!(g[0].name, "G");
        assert!(g[0].prefix.is_none());
    }

    #[test]
    fn acf_rejects_and_flags() {
        assert!(parse_acf("\"AppState\" { \"appid\" \"1\" \"installdir\" \"../x\" }").is_none());
        assert!(parse_acf("\"AppState\" { \"appid\" \"1\" }").is_none());
        assert!(parse_acf("garbage").is_none());
        let (_, _, _, inst) = parse_acf("\"AppState\" { \"appid\" \"1\" \"installdir\" \"d\" \"StateFlags\" \"2\" }").unwrap();
        assert!(!inst);
        let (_, _, _, inst) = parse_acf("\"AppState\" { \"appid\" \"1\" \"installdir\" \"d\" \"StateFlags\" \"x\" }").unwrap();
        assert!(inst);
    }

    #[test]
    fn heroic_epic_gog_and_prefix() {
        let t = TestDir::new("heroic");
        let h = Home::at(&t.path("home"));
        let cfg = h.config.join("heroic");
        let epic = t.path("games/Epic1");
        let gog = t.path("games/Gog1");
        let pfx = t.path("prefixes/Epic1");
        t.mkdir(&epic);
        t.mkdir(&gog);
        t.mkdir(&pfx.join("pfx/drive_c"));
        let j = |p: &Path| serde_json::to_string(&p.to_string_lossy()).unwrap();
        t.write(
            &cfg.join("legendaryConfig/legendary/installed.json"),
            &format!("{{\"abc\": {{\"title\": \"Epic One\", \"install_path\": {}, \"platform\": \"Windows\"}}, \"lin\": {{\"title\": \"L\", \"install_path\": {}, \"platform\": \"Linux\"}}}}", j(&epic), j(&epic)),
        );
        t.write(&cfg.join("gog_store/installed.json"), &format!("{{\"installed\": [{{\"appName\": \"9\", \"install_path\": {}, \"platform\": \"windows\"}}]}}", j(&gog)));
        t.write(&cfg.join("GamesConfig/abc.json"), &format!("{{\"abc\": {{\"winePrefix\": {}}}}}", j(&pfx)));
        t.write(&cfg.join("nile_config/nile/installed.json"), "{not json");
        let g = heroic_games(&h);
        assert_eq!(g.len(), 2);
        assert_eq!(g[0].name, "Epic One");
        assert_eq!(g[0].prefix.as_deref(), Some(pfx.join("pfx").as_path()));
        assert_eq!(g[1].name, "Gog1");
        assert!(g[1].prefix.is_none());
    }

    #[test]
    fn lutris_yml() {
        let t = TestDir::new("lutris");
        let h = Home::at(&t.path("home"));
        let pfx = t.path("pfx");
        t.mkdir(&pfx.join("drive_c/Games/X"));
        t.write(
            &h.config.join("lutris/games/my-game-1700000000.yml"),
            &format!("game:\n  exe: drive_c/Games/X/x.exe\n  prefix: '{}'\nsystem: {{}}\nwine:\n  version: ge\n", pfx.display()),
        );
        t.write(&h.config.join("lutris/games/native-1.yml"), "game:\n  exe: /usr/bin/foo\n");
        let g = lutris_games(&h);
        assert_eq!(g.len(), 1);
        assert_eq!(g[0].name, "my game");
        assert_eq!(g[0].folder, pfx.join("drive_c/Games/X"));
        assert_eq!(g[0].prefix.as_deref(), Some(pfx.as_path()));
    }

    #[test]
    fn pick_by_id_name_and_part() {
        let f = |n: &str, id: &str| Found { name: n.into(), id: id.into(), folder: PathBuf::new(), store: Store::Steam, prefix: None, flatpak: false };
        let g = vec![f("Cyberpunk 2077", "1091500"), f("Cyber Shadow", "861250"), f("Portal", "400"), f("Portal 2", "620")];
        assert_eq!(pick(&g, "620")[0].name, "Portal 2");
        assert_eq!(pick(&g, "portal").len(), 1);
        assert_eq!(pick(&g, "cyber").len(), 2);
        assert!(pick(&g, "zzz").is_empty());
    }
}
