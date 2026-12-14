//! Frame generation on the Deck, read-only (see _research/DECK-FG.md):
//!
//! - lsfg-vk (PancakeTAS, CC BY-NC-ND 4.0) and the decky-lsfg-vk plugin
//!   (xXJSONDeruloXx, BSD-3): detected, never downloaded; Lossless.dll /
//!   lsfg-vk.dll is the user's own file from Lossless Scaling (Steam app
//!   993090) and is never copied. We print the profile and the launch line.
//! - Decky-Framegen (CAUTION, never fetched): its ~/fgmod wrapper copies an
//!   OptiScaler in as dxgi.dll at launch, which fights ours.

use std::fs;
use std::path::{Path, PathBuf};

use crate::scan::Home;

pub const LAYER_JSON: [&str; 2] = ["VkLayer_LSFGVK_frame_generation.json", "VkLayer_LS_frame_generation.json"];
pub const FLATPAK_LAYER: &str = "org.freedesktop.Platform.VulkanLayer.lsfgvk";
pub const LOSSLESS_APPID: &str = "993090";
pub const LOSSLESS_DLLS: [&str; 2] = ["lsfg-vk.dll", "Lossless.dll"];
pub const DECKY_PLUGIN_URL: &str = "https://github.com/xXJSONDeruloXx/decky-lsfg-vk";
pub const FGMOD_DIR: &str = "fgmod";

/// What of lsfg-vk is on this machine.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Lsfg {
    /// the implicit-layer manifest (user, system or the plugin's)
    pub layer: Option<PathBuf>,
    /// decky-lsfg-vk's launch wrapper, ~/.lsfg
    pub wrapper: Option<PathBuf>,
    /// decky-lsfg-vk's plugin folder
    pub plugin: Option<PathBuf>,
    pub flatpak: bool,
    /// conf.toml, when it exists
    pub conf: Option<PathBuf>,
    /// the user's Lossless Scaling DLL
    pub dll: Option<PathBuf>,
}

impl Lsfg {
    pub fn installed(&self) -> bool {
        self.layer.is_some() || self.wrapper.is_some() || self.plugin.is_some() || self.flatpak
    }
}

fn first_file(cands: impl IntoIterator<Item = PathBuf>) -> Option<PathBuf> {
    cands.into_iter().find(|p| p.is_file())
}

/// `root` is "/" on a real machine; `libraries` are the Steam libraries.
pub fn detect_lsfg(h: &Home, root: &Path, libraries: &[PathBuf]) -> Lsfg {
    let layer_dirs = [
        h.data.join("vulkan/implicit_layer.d"),
        root.join("usr/share/vulkan/implicit_layer.d"),
        root.join("etc/vulkan/implicit_layer.d"),
        root.join("usr/local/share/vulkan/implicit_layer.d"),
    ];
    let layer = first_file(layer_dirs.iter().flat_map(|d| LAYER_JSON.iter().map(move |n| d.join(n))));
    let wrapper = first_file([h.home.join(".lsfg")]);
    let plugin = fs::read_dir(h.home.join("homebrew/plugins"))
        .ok()
        .and_then(|rd| rd.flatten().map(|e| e.path()).find(|p| p.is_dir() && p.file_name().is_some_and(|n| n.to_string_lossy().to_lowercase().contains("lsfg"))));
    let flatpak = [h.data.join("flatpak/runtime"), root.join("var/lib/flatpak/runtime")].iter().any(|d| d.join(FLATPAK_LAYER).is_dir());
    let conf = std::env::var_os("LSFGVK_CONFIG")
        .map(PathBuf::from)
        .filter(|p| p.is_absolute())
        .unwrap_or_else(|| h.config.join("lsfg-vk/conf.toml"));
    let conf = conf.is_file().then_some(conf);
    let dll = first_file(libraries.iter().flat_map(|l| LOSSLESS_DLLS.iter().map(move |n| l.join("steamapps/common/Lossless Scaling").join(n))));
    Lsfg { layer, wrapper, plugin, flatpak, conf, dll }
}

/// True when conf.toml already has a profile for this exe (then OptiScaler
/// FG stays off: never two frame generators at once).
pub fn profile_for(conf_text: &str, exe: &str) -> bool {
    let want = exe.to_lowercase();
    conf_text.lines().any(|l| {
        let l = l.trim();
        let Some((k, v)) = l.split_once('=') else { return false };
        k.trim() == "active_in" && v.to_lowercase().contains(&format!("\"{want}\""))
    })
}

/// The profile to add to conf.toml (DECK-FG.md section 4: 2x, flow scale
/// 0.5, performance mode - the light settings for the Deck).
pub fn profile_text(exe: &str) -> String {
    let stem = exe.rsplit_once('.').map(|x| x.0).unwrap_or(exe);
    format!(
        "[[profile]]\nname = \"dlss5-{stem}\"\nactive_in = \"{exe}\"\nmultiplier = 2\nflow_scale = 0.5\nperformance_mode = true\n"
    )
}

/// The lines that say how to turn lsfg-vk on for this game.
pub fn lsfg_lines(l: &Lsfg, exe: &str, already: bool) -> Vec<String> {
    if !l.installed() {
        return vec![
            "Frame generation for this game comes from lsfg-vk, which is not installed. Install the LSFG-VK Decky \
plugin (Decky Loader > store, or "
                .to_string()
                + DECKY_PLUGIN_URL
                + "), own Lossless Scaling on Steam and switch it to the lsfg-vk beta branch, then run this again.",
        ];
    }
    let mut v = vec![format!(
        "lsfg-vk found ({}).",
        [
            l.layer.as_ref().map(|p| format!("layer {}", p.display())),
            l.wrapper.as_ref().map(|_| "Decky plugin wrapper ~/.lsfg".to_string()),
            l.flatpak.then(|| "Flatpak layer".to_string()),
        ]
        .into_iter()
        .flatten()
        .collect::<Vec<_>>()
        .join(", ")
    )];
    if l.dll.is_none() {
        v.push(format!(
            "Lossless Scaling's lsfg-vk.dll was not found: lsfg-vk needs Lossless Scaling (Steam app {LOSSLESS_APPID}) \
installed on its lsfg-vk beta branch."
        ));
    }
    if already {
        v.push(format!("conf.toml already has a profile for {exe}; it is left as it is."));
    } else if l.wrapper.is_some() || l.plugin.is_some() {
        v.push(format!("Turn it on for {exe} in the Decky plugin (2x, flow scale 0.5, performance mode), or add this to {}:", conf_path_text(l)));
        v.extend(profile_text(exe).lines().map(|x| format!("    {x}")));
    } else {
        v.push(format!("Add this profile to {} (this tool does not edit it):", conf_path_text(l)));
        v.extend(profile_text(exe).lines().map(|x| format!("    {x}")));
    }
    v
}

fn conf_path_text(l: &Lsfg) -> String {
    l.conf.as_ref().map(|p| p.display().to_string()).unwrap_or_else(|| "~/.config/lsfg-vk/conf.toml".into())
}

/// The launch-line wrapper lsfg-vk needs, when the Decky plugin is there.
pub fn wrapper_prefix(l: &Lsfg) -> Option<&'static str> {
    l.wrapper.as_ref().map(|_| "~/.lsfg")
}

/// Decky-Framegen's folder, when it is there.
pub fn fgmod(h: &Home) -> Option<PathBuf> {
    let p = h.home.join(FGMOD_DIR);
    p.is_dir().then_some(p)
}

pub fn fgmod_warning(p: &Path) -> String {
    format!(
        "Decky-Framegen is installed ({}). Its launch option (`{}/fgmod %command%`) copies its own OptiScaler in as \
dxgi.dll at every start and would replace this one: do not use it for this game.",
        p.display(),
        p.display()
    )
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::testdir::TestDir;

    #[test]
    fn finds_the_plugin_and_the_users_dll() {
        let t = TestDir::new("lsfg");
        let h = Home::at(&t.path("home"));
        let root = t.path("root");
        let lib = t.path("lib");
        assert!(!detect_lsfg(&h, &root, std::slice::from_ref(&lib)).installed());
        t.write(&h.data.join("vulkan/implicit_layer.d/VkLayer_LSFGVK_frame_generation.json"), "{}");
        t.write(&h.home.join(".lsfg"), "#!/bin/sh");
        t.mkdir(&h.home.join("homebrew/plugins/Decky-LSFG-VK"));
        t.write(&lib.join("steamapps/common/Lossless Scaling/lsfg-vk.dll"), "MZ");
        let l = detect_lsfg(&h, &root, std::slice::from_ref(&lib));
        assert!(l.installed() && l.wrapper.is_some() && l.plugin.is_some() && l.dll.is_some());
        assert_eq!(wrapper_prefix(&l), Some("~/.lsfg"));
        let lines = lsfg_lines(&l, "Game.exe", false);
        assert!(lines.iter().any(|x| x.contains("active_in = \"Game.exe\"")));
        // system layer only, no DLL
        let h2 = Home::at(&t.path("home2"));
        t.write(&root.join("usr/share/vulkan/implicit_layer.d/VkLayer_LS_frame_generation.json"), "{}");
        let l2 = detect_lsfg(&h2, &root, &[]);
        assert!(l2.installed() && l2.wrapper.is_none());
        assert!(lsfg_lines(&l2, "g.exe", false).iter().any(|x| x.contains(LOSSLESS_APPID)));
        assert!(lsfg_lines(&Lsfg::default(), "g.exe", false)[0].contains("Decky"));
    }

    #[test]
    fn profile_match_and_text() {
        let conf = "version = 2\n[[profile]]\nname = \"x\"\nactive_in = \"Game.EXE\"\n";
        assert!(profile_for(conf, "game.exe"));
        assert!(!profile_for(conf, "other.exe"));
        assert!(profile_text("Game.exe").starts_with("[[profile]]\nname = \"dlss5-Game\""));
    }

    #[test]
    fn fgmod_folder() {
        let t = TestDir::new("fgmod");
        let h = Home::at(&t.path("home"));
        assert!(fgmod(&h).is_none());
        t.mkdir(&h.home.join("fgmod"));
        assert!(fgmod_warning(&fgmod(&h).unwrap()).contains("dxgi.dll"));
    }
}
