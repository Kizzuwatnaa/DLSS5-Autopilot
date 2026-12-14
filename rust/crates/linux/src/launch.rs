//! What the person pastes into the store: the launch options line for
//! Steam, the environment variables for Heroic and Lutris, and the
//! d3dcompiler_47 step. Printed only: Steam rewrites localconfig.vdf
//! while it runs, so this tool never edits it.

use std::path::Path;

use crate::scan::{Found, Store};

/// ReShade is dxgi.dll beside the exe: Wine has to load that copy first.
/// PROTON_ENABLE_NVAPI turns on DXVK-NVAPI, which NGX needs under Proton
/// (clshortfuse/renodx#732, Nicholasvoador/DLSS5-Swapper-Linux-Support#4).
pub const ENV: [(&str, &str); 2] = [("WINEDLLOVERRIDES", "dxgi=n,b"), ("PROTON_ENABLE_NVAPI", "1")];
/// Outside Proton (Heroic / Lutris with Wine-GE or a plain Wine) the same
/// switch is DXVK's own.
pub const ENV_WINE: [(&str, &str); 1] = [("DXVK_ENABLE_NVAPI", "1")];

pub fn steam_line() -> String {
    let env: Vec<String> = ENV.iter().map(|(k, v)| if v.contains(',') { format!("{k}=\"{v}\"") } else { format!("{k}={v}") }).collect();
    format!("{} %command%", env.join(" "))
}

/// The lines to print for this game's store.
pub fn instructions(g: &Found) -> Vec<String> {
    match g.store {
        Store::Steam => vec![
            "Steam: right-click the game > Properties > General > Launch Options, and paste:".into(),
            format!("  {}", steam_line()),
        ],
        Store::Heroic | Store::Lutris | Store::Manual => {
            let mut v = vec![format!(
                "{}: add these environment variables to the game's settings{}:",
                g.store.label(),
                if g.store == Store::Heroic { " (Advanced > Environment Variables)" } else if g.store == Store::Lutris { " (Configure > System options > Environment variables)" } else { "" }
            )];
            for (k, val) in ENV.iter().chain(ENV_WINE.iter()) {
                v.push(format!("  {k} = {val}"));
            }
            v
        }
    }
}

/// Wine's own d3dcompiler_47 is a stub ReShade cannot compile effects with
/// (#732 needed the native one). True when the prefix already has a native copy.
pub fn native_d3dcompiler(prefix: &Path) -> Option<bool> {
    let p = prefix.join("drive_c/windows/system32/d3dcompiler_47.dll");
    let b = std::fs::read(p).ok()?;
    Some(!b.windows(16).any(|w| w == b"Wine builtin DLL"))
}

/// The command that puts the native d3dcompiler_47 into the prefix.
pub fn d3dcompiler_step(g: &Found) -> String {
    match (&g.store, &g.prefix) {
        (Store::Steam, _) if g.flatpak => {
            format!("flatpak run com.github.Matoking.protontricks {} -q d3dcompiler_47", g.id)
        }
        (Store::Steam, _) => format!("protontricks {} -q d3dcompiler_47", g.id),
        (_, Some(p)) => format!("WINEPREFIX=\"{}\" winetricks -q d3dcompiler_47", p.display()),
        (_, None) => "winetricks -q d3dcompiler_47   (with WINEPREFIX set to the game's prefix)".into(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::testdir::TestDir;
    use std::path::PathBuf;

    fn g(store: Store, prefix: Option<PathBuf>, flatpak: bool) -> Found {
        Found { name: "G".into(), id: "1091500".into(), folder: PathBuf::new(), store, prefix, flatpak }
    }

    #[test]
    fn steam_launch_line() {
        assert_eq!(steam_line(), "WINEDLLOVERRIDES=\"dxgi=n,b\" PROTON_ENABLE_NVAPI=1 %command%");
        let i = instructions(&g(Store::Steam, None, false));
        assert!(i[1].ends_with("%command%"));
        let h = instructions(&g(Store::Heroic, None, false));
        assert!(h.iter().any(|l| l.contains("DXVK_ENABLE_NVAPI = 1")));
        assert!(!h.iter().any(|l| l.contains("%command%")));
    }

    #[test]
    fn d3dcompiler_steps() {
        assert_eq!(d3dcompiler_step(&g(Store::Steam, None, false)), "protontricks 1091500 -q d3dcompiler_47");
        assert!(d3dcompiler_step(&g(Store::Steam, None, true)).starts_with("flatpak run com.github.Matoking.protontricks 1091500"));
        assert!(d3dcompiler_step(&g(Store::Lutris, Some(PathBuf::from("/p")), false)).starts_with("WINEPREFIX="));
    }

    #[test]
    fn builtin_vs_native() {
        let t = TestDir::new("d3dc");
        let p = t.path("pfx");
        assert_eq!(native_d3dcompiler(&p), None);
        let f = p.join("drive_c/windows/system32/d3dcompiler_47.dll");
        t.write(&f, "MZ....Wine builtin DLL....");
        assert_eq!(native_d3dcompiler(&p), Some(false));
        t.write(&f, "MZ....Microsoft....");
        assert_eq!(native_d3dcompiler(&p), Some(true));
    }
}
