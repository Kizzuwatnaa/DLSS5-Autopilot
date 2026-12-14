//! The names core/installer.py defines and dlss, mfg, ownfg, components,
//! dlssupdate, video and autopilot read. In Python those modules import
//! installer for them, which makes an import cycle; here they are a crate
//! of their own that installer and its readers all depend on. Options
//! (installer.Options) is here too, for profiles and autopilot.

use dlss5_core::py::int::PyInt;
use dlss5_core::py::json::{Dict, J};

/// The install record written into the game folder.
pub const MANIFEST: &str = "dlss5-autopilot.json";
/// The folder the feeder's 64-bit helper lives in beside a 32-bit game.
pub const HOST_DIR: &str = "host64";
/// A game file we replaced, kept beside it to put back on uninstall.
pub const BACKUP_SUFFIX: &str = ".dlss5-autopilot-backup";
/// Files moved aside (not backed up) because they break the feed.
pub const SIDELINE: &[&str] = &["d3dcompiler_47.dll"];
pub const SIDELINE_SUFFIX: &str = ".dlss5-off";
/// Records and backups the tool's earlier names wrote.
pub const LEGACY_MANIFESTS: &[&str] = &["dlss5kur-kurulum.json", "dlss5-installer.json"];
pub const LEGACY_BACKUP_SUFFIXES: &[&str] = &[".dlss5kur-yedek", ".dlss5-installer-backup"];
/// What the manifest says where a proxy name would go on the Vulkan layer.
pub const VULKAN_LAYER: &str = "(vulkan layer)";
pub const NO_RECORD_HEAD: &str = "No record of this install could be saved, so 'uninstall' has no list of it. ";
pub const RECORD_LOST_HEAD: &str = "The install finished and its files are in place, but ";

/// dlss.FEEDER, the default route.
pub const FEEDER: &str = "feeder";

// ------------------------------------------------------------------ Options

/// installer.Options: the choices an install is made with. GUI dropdowns default to auto (#30):
/// None / "" mean "pick for this game".
#[derive(Clone, Debug)]
pub struct Options {
    pub provider: PyInt,
    pub renodx: Option<String>,
    pub renodx_local: Option<String>,
    pub dlssnr: Option<String>,
    pub dlss: Option<String>,
    pub dlssd: String,
    pub keep_game_dlss: bool,
    pub feed: J,
    pub ignore_gpu_mismatch: bool,
    pub path: String,
    pub opti_proxy: String,
    pub opti_build: String,
    pub reshade_proxy: String,
    pub native_dlss: bool,
    pub upscaler: String,
    pub feeder_prerelease: bool,
    pub feeder_tag: String,
    pub feed_helper: bool,
    pub dxvk: bool,
    pub nr: J,
    pub fg: bool,
    pub mfg: bool,
    pub vr: bool,
    pub remix_swap: bool,
    pub own_fg: String,
    pub gpu_pref: bool,
    // 3.0 wave B
    pub own_files: J,
    pub hud_untouched: bool,
    pub look: J,
    pub nr_off: bool,
    pub crash_guard: bool,
    // 3.0: the in-game probe add-on on the routes where ReShade loads
    pub probe: bool,
    // 3.0 (Dalga F/G): rollback pins (never recorded), VR headset mode and
    // the OptiScaler frame cap
    pub reshade_version: String,
    pub opti_tag: String,
    pub vr_headset: bool,
    pub fps_cap: i64,
    // 3.0, foveated route: CheekyFoveatedDLSS.ini keys the window sets
    pub fov: J,
    // 3.0: the game ships DLSS 5 itself and the person said install anyway
    pub confirm_builtin_nr: bool,
    // 3.0, feeder and bridge: highlight protect and its dials (-1 = shader's own)
    pub highlight_protect: bool,
    pub highlight_strength: i64,
    pub highlight_threshold: i64,
}

impl Default for Options {
    fn default() -> Self {
        Options {
            provider: PyInt::from_i64(3),
            renodx: dlss5_net::sources::RENODX_DEFAULT.map(String::from),
            renodx_local: None,
            dlssnr: None,
            dlss: None,
            dlssd: String::new(),
            keep_game_dlss: true,
            feed: J::Dict(Dict::new()),
            ignore_gpu_mismatch: false,
            path: FEEDER.into(),
            opti_proxy: String::new(),
            opti_build: String::new(),
            reshade_proxy: String::new(),
            native_dlss: false,
            upscaler: String::new(),
            feeder_prerelease: false,
            feeder_tag: String::new(),
            feed_helper: false,
            dxvk: false,
            nr: J::Dict(Dict::new()),
            fg: false,
            mfg: false,
            vr: false,
            remix_swap: false,
            own_fg: String::new(),
            gpu_pref: true,
            own_files: J::Dict(Dict::new()),
            hud_untouched: false,
            look: J::Dict(Dict::new()),
            nr_off: false,
            crash_guard: false,
            probe: true,
            reshade_version: String::new(),
            opti_tag: String::new(),
            vr_headset: false,
            fps_cap: 0,
            fov: J::Dict(Dict::new()),
            confirm_builtin_nr: false,
            highlight_protect: false,
            highlight_strength: -1,
            highlight_threshold: -1,
        }
    }
}

impl Options {
    pub fn provider_is(&self, n: &[i64]) -> bool {
        n.iter().any(|x| self.provider.cmp_i64(*x) == std::cmp::Ordering::Equal)
    }

    /// dataclasses.asdict(self), fields in declaration order. Each reader
    /// turns the value into its own JSON (probes mark lone surrogates and
    /// big ints their own way).
    pub fn asdict(&self) -> J {
        let s = |x: &str| J::Str(x.to_string());
        let os = |x: &Option<String>| x.as_deref().map(s).unwrap_or(J::Null);
        let fields: Vec<(&str, J)> = vec![
            ("provider", J::Int(self.provider.clone())),
            ("renodx", os(&self.renodx)),
            ("renodx_local", os(&self.renodx_local)),
            ("dlssnr", os(&self.dlssnr)),
            ("dlss", os(&self.dlss)),
            ("dlssd", s(&self.dlssd)),
            ("keep_game_dlss", J::Bool(self.keep_game_dlss)),
            ("feed", self.feed.clone()),
            ("ignore_gpu_mismatch", J::Bool(self.ignore_gpu_mismatch)),
            ("path", s(&self.path)),
            ("opti_proxy", s(&self.opti_proxy)),
            ("opti_build", s(&self.opti_build)),
            ("reshade_proxy", s(&self.reshade_proxy)),
            ("native_dlss", J::Bool(self.native_dlss)),
            ("upscaler", s(&self.upscaler)),
            ("feeder_prerelease", J::Bool(self.feeder_prerelease)),
            ("feeder_tag", s(&self.feeder_tag)),
            ("feed_helper", J::Bool(self.feed_helper)),
            ("dxvk", J::Bool(self.dxvk)),
            ("nr", self.nr.clone()),
            ("fg", J::Bool(self.fg)),
            ("mfg", J::Bool(self.mfg)),
            ("vr", J::Bool(self.vr)),
            ("remix_swap", J::Bool(self.remix_swap)),
            ("own_fg", s(&self.own_fg)),
            ("gpu_pref", J::Bool(self.gpu_pref)),
            ("own_files", self.own_files.clone()),
            ("hud_untouched", J::Bool(self.hud_untouched)),
            ("look", self.look.clone()),
            ("nr_off", J::Bool(self.nr_off)),
            ("crash_guard", J::Bool(self.crash_guard)),
            ("probe", J::Bool(self.probe)),
            ("reshade_version", s(&self.reshade_version)),
            ("opti_tag", s(&self.opti_tag)),
            ("vr_headset", J::Bool(self.vr_headset)),
            ("fps_cap", J::Int(PyInt::from_i64(self.fps_cap))),
            ("fov", self.fov.clone()),
            ("confirm_builtin_nr", J::Bool(self.confirm_builtin_nr)),
            ("highlight_protect", J::Bool(self.highlight_protect)),
            ("highlight_strength", J::Int(PyInt::from_i64(self.highlight_strength))),
            ("highlight_threshold", J::Int(PyInt::from_i64(self.highlight_threshold))),
        ];
        let mut d = Dict::new();
        for (k, v) in fields {
            d.set(s(k), v);
        }
        J::Dict(d)
    }

    /// asdict() as the window's Core calls carry it: a provider past i64
    /// as its digits.
    pub fn to_json(&self) -> serde_json::Value {
        let mut v = dlss5_core::py::json::to_serde(&self.asdict());
        if self.provider.to_i64().is_none() {
            v["provider"] = serde_json::Value::String(self.provider.to_string());
        }
        v
    }

    /// Options(**d) from a JSON answer (a record, a profile, a question):
    /// a key that is there replaces the default - a string field with a
    /// non-string becomes "", an optional one None; a bool field keeps its
    /// default unless the value is a bool; provider only from an integer.
    pub fn from_json(v: &serde_json::Value) -> Options {
        let mut o = Options::default();
        let str_of = |k: &str| v[k].as_str().unwrap_or("").to_string();
        let b = |k: &str, d: bool| v.get(k).and_then(|x| x.as_bool()).unwrap_or(d);
        if let Some(p) = v.get("provider").and_then(|x| x.as_i64()) {
            o.provider = PyInt::from_i64(p);
        }
        for (k, slot) in [
            ("dlssd", &mut o.dlssd),
            ("path", &mut o.path),
            ("opti_proxy", &mut o.opti_proxy),
            ("opti_build", &mut o.opti_build),
            ("reshade_proxy", &mut o.reshade_proxy),
            ("upscaler", &mut o.upscaler),
            ("feeder_tag", &mut o.feeder_tag),
            ("own_fg", &mut o.own_fg),
            ("reshade_version", &mut o.reshade_version),
            ("opti_tag", &mut o.opti_tag),
        ] {
            if v.get(k).is_some() {
                *slot = str_of(k);
            }
        }
        o.keep_game_dlss = b("keep_game_dlss", true);
        o.ignore_gpu_mismatch = b("ignore_gpu_mismatch", false);
        o.native_dlss = b("native_dlss", false);
        o.feeder_prerelease = b("feeder_prerelease", false);
        o.feed_helper = b("feed_helper", false);
        o.dxvk = b("dxvk", false);
        o.fg = b("fg", false);
        o.mfg = b("mfg", false);
        o.vr = b("vr", false);
        o.remix_swap = b("remix_swap", false);
        o.gpu_pref = b("gpu_pref", true);
        o.hud_untouched = b("hud_untouched", false);
        o.nr_off = b("nr_off", false);
        o.crash_guard = b("crash_guard", false);
        o.probe = b("probe", true);
        o.vr_headset = b("vr_headset", false);
        if let Some(n) = v.get("fps_cap").and_then(|x| x.as_i64()) {
            o.fps_cap = n;
        }
        o.confirm_builtin_nr = b("confirm_builtin_nr", false);
        o.highlight_protect = b("highlight_protect", false);
        if let Some(n) = v.get("highlight_strength").and_then(|x| x.as_i64()) {
            o.highlight_strength = n;
        }
        if let Some(n) = v.get("highlight_threshold").and_then(|x| x.as_i64()) {
            o.highlight_threshold = n;
        }
        for (k, slot) in [("dlss", &mut o.dlss), ("dlssnr", &mut o.dlssnr), ("renodx", &mut o.renodx), ("renodx_local", &mut o.renodx_local)] {
            if let Some(x) = v.get(k) {
                *slot = x.as_str().map(String::from);
            }
        }
        if let Some(f) = v.get("feed") {
            o.feed = dlss5_core::py::json::from_serde(f);
        }
        if let Some(f) = v.get("nr") {
            o.nr = dlss5_core::py::json::from_serde(f);
        }
        if let Some(f) = v.get("own_files") {
            o.own_files = dlss5_core::py::json::from_serde(f);
        }
        if let Some(f) = v.get("look") {
            o.look = dlss5_core::py::json::from_serde(f);
        }
        if let Some(f) = v.get("fov") {
            o.fov = dlss5_core::py::json::from_serde(f);
        }
        o
    }
}
