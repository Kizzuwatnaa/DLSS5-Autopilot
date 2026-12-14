//! The graphics card and the machine, read from sysfs / procfs under a
//! root (so the tests can fake them). The decisions themselves - which
//! card has tensor cores, which nvngx_dlssnr build suits it - are
//! dlss5-gpu's, shared with the Windows build.

use std::fs;
use std::path::Path;

pub const VENDOR_NVIDIA: &str = "0x10de";
pub const VENDOR_AMD: &str = "0x1002";
pub const VENDOR_INTEL: &str = "0x8086";
/// Steam Deck APUs: Van Gogh (LCD, "Jupiter") and Sephiroth (OLED,
/// "Galileo"). From the PCI ID database; not read off a real Deck here.
pub const DECK_GPU_IDS: [&str; 2] = ["0x163f", "0x1435"];
pub const DECK_BOARDS: [&str; 2] = ["Jupiter", "Galileo"];

#[derive(Clone, Debug, Default, PartialEq)]
pub struct Hw {
    /// NVIDIA model names (procfs), or "NVIDIA" when only the PCI vendor is known
    pub nvidia: Vec<String>,
    pub amd: bool,
    pub intel: bool,
    /// the NVIDIA kernel module's version, "620.70.06"
    pub driver: Option<String>,
    /// DMI product name
    pub board: String,
    pub deck_gpu: bool,
    /// amdgpu's KFD topology names the shader ISA: gfx_target_version
    /// 100303 is gfx1033, the Deck's Van Gogh / Sephiroth GPU
    pub gfx1033: bool,
}

/// gfx1033 as KFD writes it (major * 10000 + minor * 100 + stepping).
pub const GFX1033_TARGET: &str = "100303";

/// True when a KFD node's `properties` text says gfx1033.
pub fn kfd_is_gfx1033(props: &str) -> bool {
    props.lines().any(|l| {
        let mut w = l.split_whitespace();
        w.next() == Some("gfx_target_version") && w.next() == Some(GFX1033_TARGET)
    })
}

fn read(p: &Path) -> String {
    fs::read(p).map(|b| String::from_utf8_lossy(&b).trim().to_string()).unwrap_or_default()
}

fn sorted_dir(p: &Path) -> Vec<std::path::PathBuf> {
    let mut v: Vec<_> = fs::read_dir(p).map(|rd| rd.flatten().map(|e| e.path()).collect()).unwrap_or_default();
    v.sort();
    v
}

/// "NVRM version: NVIDIA UNIX x86_64 Kernel Module  620.70.06  Thu ..." -> 620.70.06
pub fn driver_from_proc(text: &str) -> Option<String> {
    let line = text.lines().find(|l| l.contains("NVRM version"))?;
    line.split_whitespace()
        .find(|w| w.contains('.') && w.split('.').all(|p| !p.is_empty() && p.chars().all(|c| c.is_ascii_digit())))
        .map(str::to_string)
}

impl Hw {
    /// `root` is "/" on a real machine.
    pub fn read(root: &Path) -> Hw {
        let mut h = Hw { board: read(&root.join("sys/class/dmi/id/product_name")), ..Hw::default() };
        for card in sorted_dir(&root.join("sys/class/drm")) {
            let dev = card.join("device");
            match read(&dev.join("vendor")).to_lowercase().as_str() {
                VENDOR_NVIDIA => {
                    if h.nvidia.is_empty() {
                        h.nvidia.push("NVIDIA".into());
                    }
                }
                VENDOR_AMD => {
                    h.amd = true;
                    if DECK_GPU_IDS.contains(&read(&dev.join("device")).to_lowercase().as_str()) {
                        h.deck_gpu = true;
                    }
                }
                VENDOR_INTEL => h.intel = true,
                _ => {}
            }
        }
        h.gfx1033 = sorted_dir(&root.join("sys/class/kfd/kfd/topology/nodes"))
            .iter()
            .any(|n| kfd_is_gfx1033(&read(&n.join("properties"))));
        let models: Vec<String> = sorted_dir(&root.join("proc/driver/nvidia/gpus"))
            .iter()
            .filter_map(|g| {
                let t = read(&g.join("information"));
                t.lines().find_map(|l| l.strip_prefix("Model:").map(|m| m.trim().to_string()))
            })
            .collect();
        if !models.is_empty() {
            h.nvidia = models;
        }
        h.driver = driver_from_proc(&read(&root.join("proc/driver/nvidia/version")));
        if h.driver.is_some() && h.nvidia.is_empty() {
            h.nvidia.push("NVIDIA".into());
        }
        h
    }

    pub fn is_deck(&self) -> bool {
        DECK_BOARDS.contains(&self.board.as_str()) || self.deck_gpu || self.gfx1033
    }

    /// The first NVIDIA card's name and CUDA architecture.
    pub fn card(&self) -> (Option<String>, Option<i64>) {
        let name = self.nvidia.first().cloned();
        let sm = name.as_deref().and_then(dlss5_gpu::sm_for_name);
        (name, sm)
    }
}

/// Why this machine cannot take an NVIDIA route, or None.
pub fn refusal(h: &Hw) -> Option<String> {
    if h.nvidia.is_empty() {
        if h.is_deck() {
            return Some(
                "This is a Steam Deck (AMD). The NVIDIA routes cannot run here. See `dlss5-autopilot-linux deck`."
                    .into(),
            );
        }
        if h.amd {
            return Some(format!(
                "No NVIDIA card found, only AMD. DLSS 5 on AMD under Linux comes from other projects, not from this \
tool:\n  {AMD_POINTERS}"
            ));
        }
        if h.intel {
            return Some("No NVIDIA card found, only Intel. DLSS 5 needs an NVIDIA RTX card (RTX 20 or newer).".into());
        }
        return None; // nothing readable: the build check below still decides
    }
    let (name, sm) = h.card();
    dlss5_gpu::no_dlss(name.as_deref(), sm)
}

pub const AMD_POINTERS: &str = "DLSSNR-AMD (RDNA4, Mesa 26.2+, GE-Proton): https://gitlab.com/mochizuki0323/DLSSNR-AMD\n  \
AMD-NR / OptiScaler (RDNA4 tested; AppImage): https://github.com/3zwr1/AMD-NR---OptiScaler";

#[cfg(test)]
mod tests {
    use super::*;
    use crate::testdir::TestDir;

    #[test]
    fn nvidia_with_driver() {
        let t = TestDir::new("hw-nv");
        let r = t.path("root");
        t.write(&r.join("sys/class/drm/card1/device/vendor"), "0x10de\n");
        t.write(&r.join("proc/driver/nvidia/gpus/0000-01-00.0/information"), "Model: \t\t NVIDIA GeForce RTX 4060 Ti\nIRQ: 1\n");
        t.write(&r.join("proc/driver/nvidia/version"), "NVRM version: NVIDIA UNIX x86_64 Kernel Module  620.70.06  Thu Nov 1 2026\nGCC version: 14\n");
        let h = Hw::read(&r);
        assert_eq!(h.nvidia, ["NVIDIA GeForce RTX 4060 Ti"]);
        assert_eq!(h.driver.as_deref(), Some("620.70.06"));
        assert_eq!(h.card().1, Some(89));
        assert!(refusal(&h).is_none());
        assert!(!h.is_deck());
    }

    #[test]
    fn amd_desktop_and_deck() {
        let t = TestDir::new("hw-amd");
        let r = t.path("root");
        t.write(&r.join("sys/class/drm/card0/device/vendor"), "0x1002");
        t.write(&r.join("sys/class/drm/card0/device/device"), "0x744c");
        let h = Hw::read(&r);
        assert!(refusal(&h).unwrap().contains("DLSSNR-AMD"));
        t.write(&r.join("sys/class/drm/card0/device/device"), "0x163F");
        let h = Hw::read(&r);
        assert!(h.is_deck());
        assert!(refusal(&h).unwrap().contains("deck"));
        let r2 = t.path("root2");
        t.write(&r2.join("sys/class/dmi/id/product_name"), "Galileo\n");
        assert!(Hw::read(&r2).is_deck());
        // gfx1033 from the KFD topology alone (no DMI name, no PCI id match)
        let r3 = t.path("root3");
        t.write(&r3.join("sys/class/kfd/kfd/topology/nodes/0/properties"), "cpu_cores_count 8\ngfx_target_version 0\n");
        t.write(&r3.join("sys/class/kfd/kfd/topology/nodes/1/properties"), "simd_count 16\ngfx_target_version 100303\n");
        let h3 = Hw::read(&r3);
        assert!(h3.gfx1033 && h3.is_deck());
        assert!(!kfd_is_gfx1033("gfx_target_version 100300"));
    }

    #[test]
    fn gtx_refused_unknown_allowed() {
        let h = Hw { nvidia: vec!["NVIDIA GeForce GTX 1660 SUPER".into()], ..Hw::default() };
        assert!(refusal(&h).unwrap().contains("tensor cores"));
        assert!(refusal(&Hw::default()).is_none());
        assert_eq!(driver_from_proc("nothing"), None);
    }
}
