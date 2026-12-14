//! Spotting anti-cheat before it wastes the user's time - or gets them
//! banned. Port of core/anticheat.py.
//!
//! ReShade with add-ons injects a DLL and detours graphics entry points;
//! every kernel-level anti-cheat treats that as tampering. Detection is by
//! file, not by name list, so it covers games nobody has told us about.
//!
//! A marker matches a whole word of a file or folder name, never the middle
//! of one: "vanguard" inside some asset name told the owner of Rise of the
//! Tomb Raider - a single-player game - that Riot Vanguard was installed
//! (#187). And every warning names the file it rests on.

use std::collections::BTreeSet;
use std::path::Path;

use dlss5_core::py::chars::is_decimal;
use dlss5_core::py::os::is_dir;

/// (marker, product). Matched case-insensitively against file and directory
/// names in and around the install folder, as a whole word: the character
/// before it and after it (digits after it aside, mhyprot3.sys) must not be
/// a letter or digit.
pub const MARKERS: &[(&str, &str)] = &[
    ("beservice", "BattlEye"),
    ("beclient", "BattlEye"),
    ("battleye", "BattlEye"),
    ("easyanticheat", "Easy Anti-Cheat"),
    ("eac_launcher", "Easy Anti-Cheat"),
    // Riot Vanguard installs under Program Files, never into a game folder;
    // only its own two files are evidence, not the word.
    ("vgk.sys", "Riot Vanguard"),
    ("vgc.exe", "Riot Vanguard"),
    ("gameguard", "nProtect GameGuard"),
    ("xigncode", "XIGNCODE3"),
    // Denuvo alone is the copy protection most single-player games carry;
    // only its anti-cheat product is anti-cheat.
    ("denuvo-anti-cheat", "Denuvo Anti-Cheat"),
    ("denuvoanticheat", "Denuvo Anti-Cheat"),
    ("punkbuster", "PunkBuster"),
    ("faceit", "FACEIT AC"),
    ("ricochet", "Ricochet"),
    // Activision's PC titles since Warzone/Vanguard all start from cod.exe
    // in the install root and carry no file named for the anti-cheat beside
    // it (#856: Black Ops 7 took part in "update all").
    ("cod.exe", "Ricochet"),
    // EA's own anti-cheat (EA SPORTS FC, Battlefield)
    ("eaanticheat", "EA Javelin"),
    ("ea_anticheat", "EA Javelin"),
    // HoYoverse titles: the driver installs system-wide, so the executable
    // name is the evidence; the anti-cheat closes the game the moment a
    // proxy DLL is seen (#29).
    ("zenlesszonezero", "HoYoverse anti-cheat"),
    ("genshinimpact", "HoYoverse anti-cheat"),
    ("starrail", "HoYoverse anti-cheat"),
    ("mhyprot", "HoYoverse anti-cheat"),
    // Elytra: new Unreal shooters ship it as a folder of its own beside the
    // game (WARDOGS), so the folder name is the evidence.
    ("elytra", "Elytra Anti-Cheat"),
    ("ace-base", "ACE (Anti-Cheat Expert)"),
    ("anticheatexpert", "ACE (Anti-Cheat Expert)"),
    // Arknights: Endfield ships ACE with nothing named after it beside the
    // game; its own message named our dxgi.dll an "illegal hijack module"
    // (#991 #992), so the executable name is the evidence.
    ("endfield", "ACE (Anti-Cheat Expert)"),
];

fn word_char(c: char) -> bool {
    c.is_ascii_lowercase() || c.is_ascii_digit()
}

/// `(?<![a-z0-9])frag\d*(?![a-z0-9])` searched in `low`. \d* backtracks, so
/// a run of digits ends the word at any non-ASCII digit inside it too.
fn found_word(low: &str, frag: &str) -> bool {
    for (i, _) in low.char_indices() {
        if !low[i..].starts_with(frag) {
            continue;
        }
        if low[..i].chars().next_back().is_some_and(word_char) {
            continue;
        }
        let rest: Vec<char> = low[i + frag.len()..].chars().collect();
        let run = rest.iter().take_while(|c| is_decimal(**c)).count();
        let ok = (0..=run).rev().any(|k| match rest.get(k) {
            None => true,
            Some(c) => !word_char(*c),
        });
        if ok {
            return true;
        }
    }
    false
}

/// The product a file or folder name belongs to, or None.
pub fn match_name(name: &str) -> Option<&'static str> {
    let low = name.to_lowercase();
    MARKERS.iter().find(|(frag, _)| found_word(&low, frag)).map(|(_, p)| *p)
}

#[derive(Debug, Clone, Default)]
pub struct Finding {
    pub products: Vec<String>,
    pub evidence: Vec<String>,
}

impl Finding {
    pub fn present(&self) -> bool {
        !self.products.is_empty()
    }

    pub fn summary(&self) -> String {
        let set: BTreeSet<&String> = self.products.iter().collect();
        set.into_iter().cloned().collect::<Vec<_>>().join(", ")
    }

    /// The files the warning rests on, for the person to check.
    pub fn found(&self) -> String {
        if self.evidence.is_empty() {
            String::new()
        } else {
            format!("found: {}", self.evidence.join(", "))
        }
    }
}

/// Look for anti-cheat in and just below the game folder.
pub fn detect(install_dir: &Path, folder: &Path) -> Finding {
    let mut products: BTreeSet<String> = BTreeSet::new();
    let mut evidence: BTreeSet<String> = BTreeSet::new();
    let mut look = |name: &str| {
        if let Some(p) = match_name(name) {
            products.insert(p.to_string());
            evidence.insert(name.to_string());
        }
    };
    let mut dirs = vec![install_dir];
    if folder.to_string_lossy().to_lowercase() != install_dir.to_string_lossy().to_lowercase() {
        dirs.push(folder);
    }
    for d in dirs {
        if !is_dir(d) {
            continue;
        }
        let Ok(rd) = std::fs::read_dir(d) else { continue };
        for entry in rd {
            let Ok(entry) = entry else { break };
            let name = entry.file_name().to_string_lossy().into_owned();
            look(&name);
            // Anti-cheat usually lives one level down in its own folder
            let path = entry.path();
            if is_dir(&path) && !name.starts_with('.') {
                let Ok(sub) = std::fs::read_dir(&path) else { continue };
                let Ok(subs) = sub.collect::<Result<Vec<_>, _>>() else { continue };
                for s in subs.iter().take(80) {
                    look(&s.file_name().to_string_lossy());
                }
            }
        }
    }
    Finding { products: products.into_iter().collect(), evidence: evidence.into_iter().take(4).collect() }
}

pub const WARNING: &str = "{product} is installed with this game.\n\n\
Anti-cheat and ReShade add-ons do not coexist. Expect one of: the game \
refuses to start, ReShade is blocked so nothing happens at all, or your \
account is banned. This is not something the tool can work around - it is \
the anti-cheat doing its job.\n\n\
If you play this game online, do not install here.";

// Replacing a runtime the game ships is not the same act as injecting a
// DLL, and it carries its own risk: a launcher that verifies its files puts
// the old one back (harmless), and an online game's anti-cheat may treat a
// changed file as tampering (not harmless). Said before the swap, not after.
pub const SWAP_WARNING: &str = "Swapping {name} replaces a file the game itself ships.\n\n\
The one that is there is backed up and comes back when you uninstall, \
so nothing is lost. Two things to know before you do it: a launcher \
that verifies its files will simply put its own copy back, and in an \
online game an anti-cheat can treat a changed file as tampering.\n\n\
For a single-player game this is the usual way to move off an old \
build. For anything you play online, keep the game's own file.";

/// What to say before replacing a runtime the game shipped.
pub fn swap_message(name: &str) -> String {
    SWAP_WARNING.replace("{name}", name)
}

pub fn message(f: &Finding) -> String {
    let mut out = WARNING.replace("{product}", &f.summary());
    let found = f.found();
    if !found.is_empty() {
        out.push_str(&format!("\n\n({found})"));
    }
    out
}
