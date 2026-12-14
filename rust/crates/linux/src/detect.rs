//! Which exe a game runs and what it draws with: dlss5-core's pe, the same
//! rules the Windows build uses (engine rule first, the exe's own D3D
//! import decisive).

use std::path::{Path, PathBuf};

use dlss5_core::pe;

#[derive(Clone, Debug, PartialEq)]
pub struct Detected {
    pub exe: Option<PathBuf>,
    pub api: String,
    pub why: String,
    pub bits: Option<u32>,
}

pub fn detect(folder: &Path, exe: Option<&Path>) -> Detected {
    let exe = exe.map(Path::to_path_buf).or_else(|| pe::find_game_exes(folder).into_iter().next());
    let Some(e) = exe else {
        return Detected { exe: None, api: "Unknown".into(), why: "no Windows .exe found (a native Linux build?)".into(), bits: None };
    };
    let (api, why) = pe::detect_api(&e).unwrap_or_else(|_| ("Unknown".into(), "could not read the exe".into()));
    let bits = pe::exe_bitness(&e).ok();
    Detected { exe: Some(e), api: if api.is_empty() { "Unknown".into() } else { api }, why, bits }
}

/// The APIs the dxgi.dll proxy reaches.
pub fn dxgi_api(api: &str) -> bool {
    matches!(api, "DX10" | "DX11" | "DX12")
}
