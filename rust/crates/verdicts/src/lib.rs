//! Where on the chain a diagnosis verdict stands, and who can act on it.
//! Port of core/verdicts.py.
//!
//! One list, read by two things that must never disagree: the corpus tool
//! that says which kind of failure to fix next, and the autopilot pass that
//! decides whether another route is worth a try. A verdict nobody added
//! here is "unmapped", which the pass treats as "do not guess".

use dlss5_core::py::val as pyval;

// (stage, who can fix it, fragments of the printed verdict)
// Every fragment is a piece of a string core/diagnose (or the crash override
// in ui/ctl_game.py) really prints - a fragment nothing prints matched
// nothing for a whole release, and "ReShade's" alone matched #238's Vulkan
// layer answer as antivirus removal.
pub const CHAIN: &[(&str, &str, &[&str])] = &[
    ("1 the install stopped", "us", &[
        // RTX 50 loads a runtime beside the exe first; the install moves it
        "loaded an nvngx_dlssnr.dll from beside the executable",
        "The install never finished",
        "The install crashed",
        "The install stopped",
        "The drive was full",
        "The build picked will not run on this card",
        "Nothing is installed in this folder",
        "No install record here and no ReShade.log",
        // #364: the manifest said OptiScaler was installed and no proxy was
        // ever beside the executable - the package that was unpacked into
        // the folder held no OptiScaler.dll at all. Ours, and stage 1.
        // LIMIT: the first of these two is also printed when a proxy WAS
        // written and something removed it afterwards, which is stage 2's
        // shape (the person's antivirus). It is counted here because an
        // install of ours that wrote nothing looks exactly the same from
        // the folder, and blaming a virus scanner on a guess is the one
        // answer this project does not give.
        "OptiScaler is not in the game folder",
        "The release installed here was not an OptiScaler build",
    ]),
    ("2 a file went missing after it", "the person's antivirus", &[
        "GITC-Uplift found no nvngx_dlssnr.dll",
        "is missing from the folder - reinstall", // ReShade's proxy, DXVK
        "ReShade's Vulkan layer is not registered",
        "ReShade Vulkan layer is not registered",
        "Files the install wrote are gone",
        "The motion-vector shader was removed",
        "A shader the feed needs was removed", // #1086
        "The motion-vector shaders were removed",
        "Shaders the feed needs were removed",
        "OptiScaler.ini is missing",
    ]),
    ("3 nothing of ours loaded", "us", &[
        "Not started since the install",
        "Installed after the last run",
        // "did not load" today, "never loaded" in the reports before it
        "Not run yet, or OptiScaler",
        "DXVK ran and ReShade did not",
        "It started, and nothing here recorded the session",
        "The install went beside a launcher",
        "is running and has loaded nothing from this folder",
        "and loaded nothing from this folder",
        // #328: "The game loads d3d9.dll from another folder - ours is never reached."
        "from another folder - ours is never",
        "Not run yet, or the Remix runtime never",
        "It looks as though it ran and nothing this install wrote was loaded",
        "and no log was written - ReShade's Vulkan layer is not reaching the game",
        // #740: a native Vulkan install, and nothing of it in the process
        "and ReShade's Vulkan layer did not reach it - nothing of this install",
        "and no log was written - the proxy is reached and ReShade is not",
        // 2.0.5: how Windows started the game kept the per-user layer out
        // (#400, #348, #238), and an engine a DXGI proxy never reaches (#403)
        "runs as administrator, so ReShade's Vulkan layer is skipped",
        "not DXGI - 'full rescan', then install again",
        // #682: the running game held another renderer and no DXGI at all
        "loaded and no DirectX 10/11/12 when the tool looked",
        "had only DirectDraw loaded when the tool looked",
        // #479: the game drew with D3D9 on an install set up for D3D11/12
        "ReShade found a Direct3D 9 device, not the D3D11/12",
        "on a renderer this tool cannot reach",
        // the watcher saw another executable run (was unmapped until 2.0.8)
        ", and the install went beside",
        // #850 #874: the process held no graphics DLL at all - a starter
        "looked like a starter (no graphics DLL loaded)",
        // 2.0.8, #577: the OptiScaler route's proxy was never loaded
        "was not loaded in it - try another 'loads as' name",
    ]),
    ("4 the game refused the hook", "upstream", &[
        "The game refused OptiScaler's swapchain",
        "The game refused the swapchain",
        "The game's DLSS call was never hooked",
        // 2.1.1, #992: "never started" + a protected process = its anti-cheat
        "The game is protected and stopped with our files in",
        // 2.1.1, #1047: "never started" + an anti-cheat found beside the game
        "never started with our files in - its anti-cheat",
        // 2.1.1, #1035: the game's Agility SDK request breaks every D3D12 device
        "Direct3D 12 cannot start inside this game on this Windows",
    ]),
    ("5 loaded, the feed never got going", "upstream", &[
        // 2.0.7: DLSS was called and the bridge's log has no frame
        "The game called DLSS and the bridge delivered no frame",
        // #862: the game made no DLSS call and the bridge has nothing to take over
        "The bridge counted no DLSS call and delivered no frame",
        "Inconclusive - the feed did not get far enough",
        "Inconclusive - the add-on attached but built nothing",
        "It started and closed during start-up",
        "Remix ran; the neural pass was never even attempted",
        "Remix ran, but the DLSS 5 snippet never started",
        // 2.0.8: lunks' runtime says it skipped the pass, and why
        "Remix ran; the neural pass skipped its frames",
        "No Remix runtime",
        "The Remix runtime here has no neural pass",
        "The add-on runs but never produces a frame",
        // 2.1.1: GITC-Uplift's [Uplift] Enabled=1 and no "NR ran" line
        "Switched on, but no frame got NR in this session",
    ]),
    ("6 set up, not switched on", "the person", &[
        "Set up correctly, but not switched on yet",
        "Loaded and set up; no neural frame yet",
        // #390: switched on and hooked, and the game made no DLSS call
        // ("The game never called DLSS" before 2.0.6 - see RETIRED)
        "The game made no D3D12 DLSS call",
        // 2.0.7: the bridge attached and its log has no frame line
        // ("- turn DLSS on" before #637 - see RETIRED)
        "The bridge attached and delivered no frame - its log shows no DLSS",
        // #127: the bridge replaced the settings the install wrote
        "The bridge's substitute is off",
        "OptiScaler loaded; neural rendering not switched on",
        "The add-ons are loaded and the neural pass is switched off",
        "ReShade never gave it an effect runtime",
        // 2.0.8: lunks' runtime logged "NVIDIA DLSS-NR inactive:"
        "Remix ran with the neural pass switched off",
        // 3.0: the feeder's game and helper devices on two GPUs - a Windows
        // graphics setting of the person's (gpu.adapter_split, feeder #100)
        "The feeder's devices are on two GPUs",
    ]),
    ("7 loaded, and we cannot see", "us", &[
        // 2.0.8: the watcher saw OptiScaler's proxy loaded and no log came
        "and no log was written.",
        // #787: ReShade's add-on in the process, and no log in the folder
        "and wrote no log here - most likely it cannot write",
        "Inconclusive - open the overlay",
        "Add-ons loaded. Confirm in",
        // 2.1.1, #1014: a bridge install on a game that drew with D3D12 - the
        // native route is the one; nothing shows the add-on took a call
        "The game ran on Direct3D 12, where the DLSS 5 add-on",
        // 2.1.1, #975: read before the game opened any graphics runtime
        "was read before it loaded any graphics DLL",
        "Add-ons loaded and the switch is on",
        "Frames reach the 64-bit helper, and only its own log",
        // 2.0.7: the bridge's own log counts its frames; whether the neural
        // pass drew them is in no log (look-in-the-overlay class, #352)
        "; whether the neural pass drew them is in no log",
        "The bridge attached and delivered no frame from the driver's",
        "The bridge's log has nothing from this launch",
        // upstream: a CreateFeature/eval line and no heartbeat after it
        "DLSS was called, and no neural frame followed",
        // 2.0.8: lunks' runtime logs at info level, and rtx.conf can raise
        // the level above it - a silent log is not a failed pass. Two of the
        // four "failed" remix records (#268 #281) were this, shared as failed.
        "Inconclusive - the Remix log shows no neural frame",
        // The report's own correction when the person said the game closed
        // itself or never started (diagnose.answered, #412): the logs could
        // not see why, and what to take out first is the answer.
        "Neural rendering ran, then the game closed itself",
        "this time the game never started - see below",
        "The game closed itself and nothing here recorded why",
        "Windows recorded the game faulting - see below",
        "The game never started with this install in",
    ]),
    ("8 the add-on crashed", "upstream", &[
        "GITC-Uplift's helper did not run",
        // #1001: its own "device removed / lost soon after NR ran" lines
        "GITC-Uplift ran NR and then the game's device was lost",
        "GITC-Uplift could not start on the game's device",
        "The feed crashed after starting",
        // #1104: std::bad_alloc in the feed's crash record
        "The game ran out of memory",
        // #482: the feeder's own wait for its 64-bit helper ran out
        "The feed stopped waiting for the 64-bit helper",
        "The crash is in the",
        // #562: a file of somebody else's (an .asi mod) took the process down
        "not in this install - take that file out",
        "The 64-bit helper lost its graphics device",
        "its neural add-on never created the DLSS 5 feature",
        "the add-on crashed creating the feature",
        "It started, then the feed stopped",
        // 2.0.7: the bridge's own "stopped: ..." line, or its crash handler
        "It started, then the bridge stopped",
        "The bridge stopped before it delivered a frame",
        "It started, then the game crashed - see below",
        // the window's crash correction (ctl_game.crash_overrides) and the
        // report's own (diagnose.answered, #749): it drew, then a fault
        "It ran, and then the game crashed - Windows recorded",
        // #748: ReShade loaded, the add-on's log had nothing, and a fault
        "and the game crashed before the add-on got going",
        "The game crashed before the bridge delivered a frame",
        // #768: the model drew, and a later Present failed (a window change)
        "Neural rendering ran; a Present failed later",
        // #420, #20: Streamline's crash handler wrote a dump on this route
        "The game crashed with OptiScaler loaded",
    ]),
    ("9 the model refused", "upstream", &[
        "OptiScaler loaded, but the model refused or failed",
        "Neural rendering stopped after it started",
        "The neural feature was refused by NGX",
        // 2.0.8: NGX's own result, from feeder 1.18.0-beta
        "DLSS could not start inside this game's process",
        "NGX refused to create DLSS",
    ]),
    ("10 the driver's runtime", "NVIDIA", &[
        "Driver 616.64+ faults",
        "The driver has no DLSS 5 entry point",
        "Every DLSS evaluate faults",
        // 2.1.1: feeder 2.0.0's add-on and host refuse each other across releases
        "The feeder's add-on and its helper are from different releases",
    ]),
    ("0 working", "-", &["Working"]),
    // Last: an appended "...beside ours too" keeps the stage its own verdict
    // names; only the replaced "we cannot see" verdicts land here (#250).
    ("11 a second DLSS hook beside ours", "the person", &[
        "Another DLSS hook was loaded beside ours",
        "GITC-Uplift refuses to run beside",
        // #439: the bridge route's own add-on under its 1.0.x name
        "An older bridge add-on was loaded beside ours",
        // #348: a ReShade d3d9.dll found before DXVK's
        "ReShade loaded as the game's d3d9.dll in front of DXVK",
        // 2.0.8: the feeder's helper-mode add-on beside the in-process one
        "Two feeder add-ons in one folder",
    ]),
];

// The stages where the route itself is what failed, so a different route
// can rescue the game.
pub const ROUTE_FAILED: &[&str] = &[
    "3 nothing of ours loaded",
    "4 the game refused the hook",
    "5 loaded, the feed never got going",
    "8 the add-on crashed",
    "9 the model refused",
];

// Verdicts inside those stages that another route does not change: a
// launcher is fixed by picking the executable that draws, and a feed that
// "did not get far enough to tell" is a cannot-tell answer (#142).
pub const NOT_A_ROUTE: &[&str] = &[
    "The install went beside a launcher",
    "Inconclusive - the feed did not get far enough",
    "runs as administrator, so ReShade's Vulkan layer is skipped",
    "not DXGI - 'full rescan', then install again",
    "on a renderer this tool cannot reach",
    "loaded and no DirectX 10/11/12 when the tool looked",
    "had only DirectDraw loaded when the tool looked",
    // #479: a D3D9 device on an install set up for D3D11/12
    "ReShade found a Direct3D 9 device, not the D3D11/12",
    // the game ran from another executable or folder (gate 2.0.8)
    ", and the install went beside",
    // a starter (#850 #874), and somebody else's file that crashed the game
    "looked like a starter (no graphics DLL loaded)",
    "not in this install - take that file out",
    // a proxy name the game does not load (gate 2.0.8)
    "try another 'loads as' name",
    // #787: ReShade ran and wrote nothing
    "and wrote no log here - most likely it cannot write",
];

const SECOND_HOOK: &str = "another dlss hook was loaded beside ours";

// Verdicts an older build printed and this one does not; shared results and
// reports written by those builds still carry them.
pub const RETIRED: &[(&str, &str)] = &[
    ("6 set up, not switched on", "The game never called DLSS"), // 2.0.5, #390
    ("6 set up, not switched on", "The bridge attached and delivered no frame - turn DLSS on"), // 2.0.8, #637
];

/// Python's `str(verdict or "")` for a JSON value.
pub fn text_of(v: &serde_json::Value) -> String {
    if pyval::truthy(v) {
        pyval::str_of(v)
    } else {
        String::new()
    }
}

/// (stage, who can fix it) for a printed verdict.
pub fn stage(verdict: &str) -> (String, String) {
    if dlss5_core::py::strip(verdict).is_empty() {
        return ("no verdict".into(), "-".into());
    }
    let low = verdict.to_lowercase();
    // The hook's own verdict first: it names the other hook's modules, and a
    // name that happens to hold a fragment of an earlier stage re-staged it.
    if low.starts_with(SECOND_HOOK) {
        let last = CHAIN[CHAIN.len() - 1];
        return (last.0.into(), last.1.into());
    }
    // An appended "Another DLSS hook ... too (names)" keeps the stage of the
    // verdict in front of it; the names in it are not read.
    let cut = format!(" {SECOND_HOOK}");
    let low = low.split(cut.as_str()).next().unwrap_or("");
    for (name, who, starts) in CHAIN {
        for s in *starts {
            if low.contains(&s.to_lowercase()) {
                return ((*name).into(), (*who).into());
            }
        }
    }
    for (name, s) in RETIRED {
        if low.contains(&s.to_lowercase()) {
            let who = CHAIN.iter().find(|c| c.0 == *name).map(|c| c.1).unwrap_or("");
            return ((*name).into(), who.into());
        }
    }
    let head: String = verdict.chars().take(40).collect();
    (format!("unmapped: {head}"), "?".into())
}

/// A verdict about how the game was set up or started, not about the route.
pub fn not_a_route(verdict: &str) -> bool {
    let low = verdict.to_lowercase();
    NOT_A_ROUTE.iter().any(|s| low.contains(&s.to_lowercase()))
}

/// Is this a verdict another route could change? Not while a second DLSS
/// hook sits beside ours: switching routes leaves it there.
pub fn route_failed(verdict: &str) -> bool {
    let low = verdict.to_lowercase();
    if low.contains(SECOND_HOOK) || NOT_A_ROUTE.iter().any(|s| low.contains(&s.to_lowercase())) {
        return false;
    }
    ROUTE_FAILED.contains(&stage(verdict).0.as_str())
}

/// One short line for a toast: what went wrong with this route.
pub fn why_next(verdict: &str, route: &str) -> String {
    match stage(verdict).0.as_str() {
        "3 nothing of ours loaded" => format!("nothing of the {route} route loaded in the game"),
        "4 the game refused the hook" => format!("the game refused the {route} hook"),
        "5 loaded, the feed never got going" => {
            format!("the {route} route did not get the neural pass going")
        }
        "8 the add-on crashed" => format!("the {route} add-on crashed"),
        "9 the model refused" => format!("the model refused on the {route} route"),
        _ => String::new(),
    }
}

// The stages where the tool cannot tell from the logs whether the person saw
// DLSS 5, so a shared result has to take the person's word for it (#414:
// 27 of the first 230 shared results were an unseen outcome filed as
// failed; #437 filed "never called DLSS" and its reporter saw it work).
pub const UNSEEN: &[&str] =
    &["6 set up, not switched on", "7 loaded, and we cannot see", "11 a second DLSS hook beside ours"];
const PERSON_SAID_FAILED: &[&str] = &[
    "Neural rendering ran, then the game closed itself",
    "this time the game never started - see below",
    "The game closed itself and nothing here recorded why",
    "Windows recorded the game faulting - see below",
    "The game never started with this install in",
    // #348: a ReShade d3d9.dll in front of DXVK (gate 2.0.6)
    "ReShade loaded as the game's d3d9.dll in front of DXVK",
];

/// Some("worked"), Some("failed"), or None when only the person can say.
pub fn outcome(verdict: &str) -> Option<&'static str> {
    let name = stage(verdict).0;
    if name == "0 working" {
        return Some("worked");
    }
    // Written from the person's own "it closed itself" / "it never started"
    // (diagnose.answered): that answer is the outcome.
    let low = verdict.to_lowercase();
    if PERSON_SAID_FAILED.iter().any(|s| low.contains(&s.to_lowercase())) {
        return Some("failed");
    }
    if UNSEEN.contains(&name.as_str()) || name.starts_with("unmapped") || name == "no verdict" {
        return None;
    }
    Some("failed")
}
