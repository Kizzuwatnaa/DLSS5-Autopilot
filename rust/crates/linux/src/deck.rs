//! Steam Deck: is this one, and what its Vulkan driver reports. The Deck
//! is known by any of four things: the DMI board name (Jupiter, Galileo),
//! the GPU's PCI id, gfx1033 in amdgpu's KFD topology, or RADV naming the
//! device VANGOGH in `vulkaninfo`. The install itself is deck_install.rs.

use std::process::Command;

use crate::hw::Hw;

/// The VkPhysicalDeviceShaderIntegerDotProductProperties fields that say
/// whether packed int8 dot products are fast on this GPU (RDNA2 has the
/// dot4 instructions but no WMMA; whether RADV reports them as
/// accelerated on gfx1033 is the open question).
pub const DOT4_KEYS: [&str; 3] = [
    "integerDotProduct4x8BitPackedSignedAccelerated",
    "integerDotProduct4x8BitPackedUnsignedAccelerated",
    "integerDotProduct4x8BitPackedMixedSignednessAccelerated",
];

/// RADV's name for gfx1033 (LCD "AMD Custom GPU 0405 (RADV VANGOGH)"; the
/// OLED's Sephiroth is the same gfx1033 family).
pub const RADV_DECK: &str = "VANGOGH";

/// Each DOT4 key's value in `vulkaninfo` output, None when not printed.
/// The first GPU's block wins (vulkaninfo lists llvmpipe after the real one).
pub fn dot4_from_vulkaninfo(text: &str) -> Vec<(&'static str, Option<bool>)> {
    DOT4_KEYS
        .iter()
        .map(|k| {
            let v = text.lines().find_map(|l| {
                let (a, b) = l.split_once('=')?;
                (a.trim() == *k).then(|| b.trim().starts_with("true"))
            });
            (*k, v)
        })
        .collect()
}

/// The first `deviceName` vulkaninfo prints.
pub fn device_name(text: &str) -> Option<String> {
    text.lines().find_map(|l| {
        let (a, b) = l.split_once('=')?;
        (a.trim() == "deviceName").then(|| b.trim().to_string())
    })
}

/// True when the first Vulkan device is RADV's Van Gogh (gfx1033).
pub fn vulkan_is_deck(device: Option<&str>) -> bool {
    device.is_some_and(|d| d.to_uppercase().contains(RADV_DECK))
}

pub struct Check {
    pub deck: bool,
    pub board: String,
    pub gfx1033: bool,
    pub vulkan_device: Option<String>,
    pub dot4: Vec<(&'static str, Option<bool>)>,
    /// why vulkaninfo gave nothing
    pub vulkan_error: Option<String>,
}

pub fn run_vulkaninfo() -> Result<String, String> {
    let out = Command::new("vulkaninfo").output().map_err(|e| format!("vulkaninfo could not be started ({e})"))?;
    if out.stdout.is_empty() {
        return Err(format!("vulkaninfo printed nothing (exit {})", out.status));
    }
    Ok(String::from_utf8_lossy(&out.stdout).into_owned())
}

pub fn check(hw: &Hw, vulkaninfo: Result<String, String>) -> Check {
    let (vulkan_device, dot4, vulkan_error) = match vulkaninfo {
        Ok(t) => (device_name(&t), dot4_from_vulkaninfo(&t), None),
        Err(e) => (None, DOT4_KEYS.iter().map(|k| (*k, None)).collect(), Some(e)),
    };
    let deck = hw.is_deck() || vulkan_is_deck(vulkan_device.as_deref());
    Check { deck, board: hw.board.clone(), gfx1033: hw.gfx1033, vulkan_device, dot4, vulkan_error }
}

pub fn report(c: &Check) -> Vec<String> {
    let mut v = Vec::new();
    v.push(if c.deck {
        let by = if !c.board.is_empty() {
            c.board.clone()
        } else if c.gfx1033 {
            "by its GPU, gfx1033".into()
        } else {
            "by its GPU".into()
        };
        format!("Steam Deck: yes ({by})")
    } else {
        "Steam Deck: no - the deck commands are for the Deck's own GPU".into()
    });
    match (&c.vulkan_device, &c.vulkan_error) {
        (_, Some(e)) => v.push(format!("Vulkan: {e}. Install vulkan-tools and run this again.")),
        (Some(d), None) => v.push(format!("Vulkan device: {d}")),
        (None, None) => v.push("Vulkan device: not named in vulkaninfo's output".into()),
    }
    for (k, val) in &c.dot4 {
        let s = match val {
            Some(true) => "true",
            Some(false) => "false",
            None => "not reported",
        };
        v.push(format!("  {k} = {s}"));
    }
    v.push(format!("Please post this output in {}.", crate::deck_install::TRACKING));
    v
}

#[cfg(test)]
mod tests {
    use super::*;

    const VK: &str = "GPU0:\nVkPhysicalDeviceProperties:\n\tdeviceName        = AMD Custom GPU 0405 (RADV VANGOGH)\n\
VkPhysicalDeviceShaderIntegerDotProductProperties:\n\
\tintegerDotProduct4x8BitPackedUnsignedAccelerated                = true\n\
\tintegerDotProduct4x8BitPackedSignedAccelerated                  = false\n\
GPU1:\n\tdeviceName = llvmpipe\n\tintegerDotProduct4x8BitPackedSignedAccelerated = true\n";

    #[test]
    fn parses_first_gpu() {
        let d = dot4_from_vulkaninfo(VK);
        assert_eq!(d[0], (DOT4_KEYS[0], Some(false)));
        assert_eq!(d[1], (DOT4_KEYS[1], Some(true)));
        assert_eq!(d[2], (DOT4_KEYS[2], None));
        assert_eq!(device_name(VK).unwrap(), "AMD Custom GPU 0405 (RADV VANGOGH)");
    }

    #[test]
    fn deck_by_any_of_four() {
        let deck = Hw { board: "Jupiter".into(), amd: true, ..Hw::default() };
        let c = check(&deck, Err("vulkaninfo could not be started".into()));
        let r = report(&c);
        assert!(r[0].contains("Jupiter"));
        assert!(r.iter().any(|l| l.contains("not reported")));
        // no DMI name, no PCI match: RADV's device name alone
        let c = check(&Hw::default(), Ok(VK.into()));
        assert!(c.deck);
        let c = check(&Hw { gfx1033: true, ..Hw::default() }, Err("x".into()));
        assert!(c.deck && report(&c)[0].contains("gfx1033"));
        let c = check(&Hw { amd: true, ..Hw::default() }, Ok("deviceName = AMD Radeon RX 6800 (RADV NAVI21)".into()));
        assert!(!c.deck);
    }
}
