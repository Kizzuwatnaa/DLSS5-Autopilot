//! core/diagnose/live.py: what the bridge's own log says about the launch a
//! report reads.
//!
//! The bridge route was answered "this route logs no frames" in every report
//! it ever sent (#27 #127 #198 #217 #287 #352), while the bridge wrote
//! dlss5-bridge.log beside itself the whole time. The file is emptied when
//! the bridge attaches, so it holds one launch - tied to ReShade's session
//! by the two logs' own clocks, never by the files' times.



use dlss5_core::py::re::M;

use crate::evidence::pat;
use crate::helper::clock;
use crate::model::{self, Report, BRIDGE_LOG};
use crate::{clen, cut, dedup, join, rstrip, BAD, INFO, OK, WARN};

// BridgeFail's one word for what failed, three times in a row, in words.
const FAIL_WORDS: &[&str] = &["evaluate", "command list", "resource build", "HDR10 decode"];

// How far after ReShade's "Registered add-on" line the bridge may write
// "attached.": it registers inside DllMain and writes the line a moment
// later, so anything outside this window is another launch.
const TIE_BEFORE: f64 = 5.0;
const TIE_AFTER: f64 = 120.0;

// The bridge's own count when it is asked to say what the game did with DLSS
// (#862: RPCS3 asked for nothing, and the verdict said "turn DLSS on").
pat!(BRIDGE_ASKED_NONE, r"CreateFeature calls: 0, EvaluateFeature calls: 0");
// The Vulkan mirror's note when ReShade's effect runtime is a D3D12 one
// (#1014): the game draws with Direct3D 12, where the bridge takes no call.
pat!(BRIDGE_ON_D3D12, r"\[vkmirror\] ReShade created an effect runtime on D3D12");
pat!(EXC_CODE, r"exception (0x[0-9A-Fa-f]{8})");
pat!(POINTERS, r" -- the results are named above --|;? the lines above say why");
pat!(TAG, r"\[(bridge|synth|vkmirror)\]");
pat!(AFTER_N, r"after (\d+) delivered frames");
pat!(OWN_CLOCK, r"^\S+\s+\d\d:\d\d:\d\d\.\d{3}\s", r"\A\S+\s+\d\d:\d\d:\d\d\.\d{3}\s");
pat!(QUOTE_CLOCK, r"^[\d:.]+\s+", r"\A[\d:.]+\s+");
pat!(
    QUOTE_TAIL,
    r"\. (?:The game renders normally|This backend stops here|The game keeps|The game's own DLSS was forwarded)"
);

#[derive(Clone, Debug, Default, PartialEq)]
pub struct BridgeRun {
    pub version: String,
    /// the "attached." line itself
    pub attached: String,
    /// the highest count the log carries
    pub frames: i64,
    /// the first "delivered" line
    pub first: String,
    /// from the last frame-rate line
    pub fps: String,
    /// that line says the window was not in focus
    pub unfocused: bool,
    /// why it stopped after its last frame, or ""
    pub stop: String,
    pub stop_line: String,
    /// "it faulted in <module>" beside the stop
    pub module: String,
    /// the stop's own tag: bridge, synth or vkmirror
    pub path: String,
    /// the crash handler's block is the stop
    pub crashed: bool,
    /// the log shows the game calling DLSS
    pub called: bool,
    /// the bridge counted no call at all
    pub asked_none: bool,
    /// ReShade's runtime was on D3D12 (vkmirror says so)
    pub on_d3d12: bool,
    /// Vulkan mirror frames recorded, not yet delivered
    pub recorded: i64,
    /// NGX's answer to CreateFeature, when it refused
    pub refused: String,
    /// evaluate failures after it
    pub failed: Vec<String>,
}

/// The file, or its first and last parts: the "attached." line is the
/// first line and the frames and the stop are at the end.
pub fn bridge_text(path: &str, head: u64, tail: u64) -> String {
    use std::io::{Read, Seek, SeekFrom};
    let dec = dlss5_core::py::text::decode_replace;
    let p = std::path::Path::new(path);
    let Ok(meta) = std::fs::metadata(p) else { return String::new() };
    let size = meta.len();
    let Ok(mut f) = std::fs::File::open(p) else { return String::new() };
    let read = |n: Option<u64>, f: &mut std::fs::File| -> Option<Vec<u8>> {
        let mut buf = Vec::new();
        match n {
            Some(n) => f.take(n).read_to_end(&mut buf).ok()?,
            None => f.read_to_end(&mut buf).ok()?,
        };
        Some(buf)
    };
    if size <= head + tail {
        return read(None, &mut f).map(|b| dec(&b)).unwrap_or_default();
    }
    let Some(a) = read(Some(head), &mut f) else { return String::new() };
    let a = dec(&a);
    let first = match a.rfind('\n') {
        Some(i) => a[..i].to_string(),
        None => a,
    };
    if f.seek(SeekFrom::Start(size - tail)).is_err() {
        return String::new();
    }
    let Some(b) = read(None, &mut f) else { return String::new() };
    let b = dec(&b);
    let last = match b.find('\n') {
        Some(i) => b[i + 1..].to_string(),
        None => b,
    };
    format!("{first}\n...\n{last}")
}

/// From the last "attached." line on; "" without one.
pub fn bridge_session(text: &str) -> &str {
    match model::BRIDGE_ATTACHED.finditer(text).into_iter().last() {
        Some(m) => &text[m.start..],
        None => "",
    }
}

fn line_around(text: &str, start: usize, end_from: usize) -> String {
    let s = text[..start].rfind('\n').map_or(0, |i| i + 1);
    let e = text[end_from..].find('\n').map_or(text.len(), |i| end_from + i);
    dlss5_core::py::strip(&text[s..e]).to_string()
}

/// Parse one bridge session. None when there is no "attached." line.
pub fn read_bridge(text: &str) -> Option<BridgeRun> {
    let text = drop_carried(bridge_session(text));
    let text = text.as_str();
    let att = model::BRIDGE_ATTACHED.search(text)?;
    let mut run = BridgeRun {
        version: att.group(text, 2).unwrap_or("").to_string(),
        attached: dlss5_core::py::strip(att.group(text, 0).unwrap_or("")).to_string(),
        path: "bridge".into(),
        ..Default::default()
    };
    run.called = model::BRIDGE_CALLED.search(text).is_some();
    run.asked_none = BRIDGE_ASKED_NONE.search(text).is_some() && !run.called;
    run.on_d3d12 = BRIDGE_ON_D3D12.search(text).is_some();
    if let Some(r) = model::BRIDGE_CREATE_FAILED.finditer(text).into_iter().last() {
        run.refused = format!(
            "{}, {}",
            r.group(text, 1).unwrap_or(""),
            r.group(text, 2).unwrap_or("").trim_end_matches(',')
        );
    }
    let mut last_end: Option<usize> = None;
    for m in model::BRIDGE_FRAME.finditer(text) {
        if let Some(g3) = m.group(text, 3) {
            // recorded before its evaluate ran: not a delivered frame (gate
            // 2.0.7 pass 3); delivery is the "so far" count on that path
            run.recorded = run.recorded.max(crate::dec(g3));
            continue;
        }
        let n = crate::dec(m.group(text, 1).or(m.group(text, 2)).unwrap_or(""));
        run.frames = run.frames.max(n);
        last_end = Some(m.end);
        if run.first.is_empty() && m.group(text, 1).is_some() {
            run.first = line_around(text, m.start, m.end);
        }
    }
    let stats = model::BRIDGE_STATS.finditer(text);
    if let Some(st) = stats.last() {
        run.fps = st.group(text, 2).unwrap_or("").replace(',', ".");
        let e = text[st.end..].find('\n').map_or(text.len(), |i| st.end + i);
        run.unfocused = text[st.end..e].contains("WINDOW NOT IN FOCUS");
    }
    // After the last frame line - or, with none, after the attached line.
    let after = &text[last_end.unwrap_or(att.end)..];
    let stops = model::bridge_stops();
    let hits: Vec<(usize, M)> = stops.iter().enumerate().filter_map(|(i, p)| p.search(after).map(|m| (i, m))).collect();
    let mut first_stop: Option<(M, String)> = None;
    // BridgeDisable's own "stopped: <why>" names the reason in words; the
    // exception line before it carries the code, which goes beside it.
    if let Some((_, words)) = hits.iter().find(|(i, _)| *i == 0) {
        // Only this launch's own lines (gate 2.0.7).
        let own = own(&after[..words.start]);
        let codes: Vec<String> =
            EXC_CODE.finditer(&own).iter().map(|m| m.group(&own, 1).unwrap_or("").to_string()).collect();
        let code = codes.last().cloned().unwrap_or_default();
        let mut why = words.group(after, 1).unwrap_or("").to_string();
        // BridgeFail passes one word ("evaluate", "command list"), and its
        // counter is shared by all four kinds (gate 2.0.7).
        if FAIL_WORDS.contains(&why.as_str()) {
            let before = &after[..words.start];
            let fails = model::BRIDGE_FAILED.finditer(before);
            let extra = match fails.last() {
                Some(f) if why == "evaluate" => format!(
                    " ({}, {})",
                    f.group(before, 1).unwrap_or(""),
                    f.group(before, 2).unwrap_or("").trim_end_matches(',')
                ),
                _ => String::new(),
            };
            why = format!("it failed three times in a row, the last in its {why}{extra}");
        }
        let full = if !code.is_empty() && !why.contains(&code) { format!("{why} ({code})") } else { why };
        first_stop = Some((words.clone(), full));
    } else if !hits.is_empty() {
        let (_, m) = hits.iter().min_by_key(|(_, h)| h.start).unwrap();
        first_stop = Some((m.clone(), m.group(after, 1).unwrap_or("").to_string()));
    }
    if let Some(crash) = model::BRIDGE_CRASH.search(after) {
        if first_stop.as_ref().is_none_or(|(m, _)| crash.start < m.start) {
            let who = dlss5_core::py::strip(crash.group(after, 2).unwrap_or("")).to_string();
            let who = if who.is_empty() {
                String::new()
            } else {
                split_last(&who)
            };
            let why = format!(
                "exception {}{}",
                crash.group(after, 1).unwrap_or(""),
                if who.is_empty() { String::new() } else { format!(" in {who}") }
            );
            first_stop = Some((crash, why));
            run.crashed = true;
        }
    }
    if let Some((m, why)) = first_stop {
        // the bridge's own pointers to lines above it mean nothing in a
        // headline of ours (gate 2.0.7 pass 3)
        let why = POINTERS.sub("", &why);
        run.stop = dlss5_core::py::strip(&why).trim_end_matches('.').to_string();
        run.stop_line = line_around(after, m.start, m.start);
        run.path = TAG
            .search(&run.stop_line)
            .map(|t| t.group(&run.stop_line, 1).unwrap_or("").to_string())
            .unwrap_or_else(|| "bridge".into());
        // The fault's owner: logged just before a BridgeDisable, just after
        // the synthetic path's own stop line (gate 2.0.7).
        let before = &after[..m.start];
        let owners = model::BRIDGE_FAULTED.finditer(before);
        let win_end = char_bound(after, m.end, 600);
        let win = &after[m.end..win_end];
        let pick = match owners.last() {
            Some(o) => Some(o.group(before, 1).unwrap_or("").to_string()),
            None => model::BRIDGE_FAULTED.search(win).map(|n| n.group(win, 1).unwrap_or("").to_string()),
        };
        if let Some(p) = pick {
            if !run.crashed {
                run.module = split_last(dlss5_core::py::strip(&p));
            }
        }
        // "... after 1234 delivered frames": a count the frame lines had
        // not reached yet
        if let Some(c) = AFTER_N.search(&run.stop_line) {
            run.frames = run.frames.max(crate::dec(c.group(&run.stop_line, 1).unwrap_or("")));
        }
    }
    run.failed = model::BRIDGE_FAILED
        .finditer(after)
        .iter()
        .map(|m| {
            format!("{} {}", m.group(after, 1).unwrap_or(""), m.group(after, 2).unwrap_or(""))
                .trim_end_matches(',')
                .to_string()
        })
        .collect();
    Some(run)
}

/// text[a:a+n] in characters: the byte where it ends.
fn char_bound(text: &str, a: usize, n: usize) -> usize {
    text[a..].char_indices().nth(n).map_or(text.len(), |(i, _)| a + i)
}

/// re.split(r"[\\/]", s)[-1]
fn split_last(s: &str) -> String {
    s.rsplit(['\\', '/']).next().unwrap_or("").to_string()
}

/// The launch without the previous run's crash, which the bridge reprints
/// at attach (gate 2.0.7 pass 3). Line by line: a regex for "up to the
/// first blank line" backtracked without end on a log with no blank line.
pub fn drop_carried(text: &str) -> String {
    let lines: Vec<&str> = text.split('\n').collect();
    let Some(start) = lines.iter().position(|ln| ln.contains("The previous run crashed")) else {
        return text.to_string();
    };
    let hi = (lines.len() as i64 - 1).min(start as i64 + 62);
    let end = ((start as i64 + 1)..hi.max(start as i64 + 1))
        .map(|i| i as usize)
        .find(|&i| dlss5_core::py::strip(lines[i]).is_empty());
    let Some(end) = end else { return text.to_string() };
    let mut keep: Vec<&str> = lines[..start].to_vec();
    keep.extend_from_slice(&lines[end + 1..]);
    keep.join("\n")
}

/// The lines this launch wrote: a reprinted line from the previous run
/// carries that run's clock after this one's.
pub fn own(text: &str) -> String {
    dlss5_core::py::splitlines(text)
        .into_iter()
        .filter(|ln| OWN_CLOCK.search(ln).is_none() && !ln.contains("The previous run crashed"))
        .collect::<Vec<_>>()
        .join("\n")
}

/// The bridge's own line, without its clock and the sentence it adds to
/// every stop, and marked when cut.
pub fn quote(line: &str, width: usize) -> String {
    let said = QUOTE_CLOCK.sub("", line);
    let said = match QUOTE_TAIL.search(&said) {
        Some(m) => said[..m.start].to_string(),
        None => said.clone(),
    };
    let said = said.trim_end_matches('.').to_string();
    if clen(&said) <= width {
        return said;
    }
    let c = cut(&said, width);
    let head = match c.rfind(' ') {
        Some(i) => &c[..i],
        None => c,
    };
    format!("{head}...")
}

/// Was the bridge's "attached." line written in ReShade's last session?
pub fn tied(att: &str, rtext: &str) -> bool {
    let t = model::BRIDGE_ATTACHED.search(att).and_then(|m| clock(m.group(att, 1).unwrap_or("")));
    let r = model::BRIDGE_REGISTERED.finditer(rtext).into_iter().last().and_then(|m| clock(m.group(rtext, 1).unwrap_or("")));
    let (Some(mut t), Some(r)) = (t, r) else { return false };
    if t < r - 43200.0 {
        t += 86400.0; // past midnight
    } else if t > r + 43200.0 {
        t -= 86400.0;
    }
    r - TIE_BEFORE <= t && t <= r + TIE_AFTER
}

/// The bridge's log for the launch ReShade's last session describes, or
/// None: no log, no session in it, or one from another launch.
pub fn bridge_run(install_dir: &str, rtext: &str) -> Option<BridgeRun> {
    let run = read_bridge(&bridge_text(&join(install_dir, BRIDGE_LOG), 65_536, 1_000_000))?;
    if !tied(&run.attached, rtext) {
        return None;
    }
    Some(run)
}

/// Say what the bridge's log says; true when that is the verdict.
/// Delivered frames are not "Working.": whether the neural pass then
/// changed the picture is written in neither log.
pub fn bridge_verdict(rep: &mut Report, run: &BridgeRun, panel: &str, _rtext: &str, synthetic: bool) -> bool {
    let n = run.frames;
    let frames = format!("at least {n} frame{}", if n == 1 { "" } else { "s" });
    let own_panel = "DLSS 5 Bridge panel in the overlay";
    if n != 0 {
        rep.add(
            OK,
            &format!(
                "The bridge delivered {frames} in this launch{}.",
                if run.fps.is_empty() { String::new() } else { format!(", {} fps at its last count", run.fps) }
            ),
            &format!(
                "Read from {BRIDGE_LOG} (dlss5-bridge {}). The \
bridge began that file when ReShade loaded it, in the launch \
of ReShade.log's last session.{}",
                run.version,
                if run.unfocused {
                    " The last frame-rate line was taken with the game window out of focus."
                } else {
                    ""
                }
            ),
        );
    } else {
        rep.add(
            INFO,
            &format!(
                "The bridge attached in this launch (dlss5-bridge {}); its log has no delivered-frame line.",
                run.version
            ),
            "It writes a line at the first frame it delivers (on the \
Vulkan mirror, at the first frame it records), so none went \
through it in this launch.",
        );
    }
    if run.crashed {
        rep.add(
            BAD,
            &if n != 0 {
                format!("The game crashed after the bridge delivered {frames}: {}.", run.stop)
            } else {
                format!("The game crashed before the bridge delivered a frame: {}.", run.stop)
            },
            &format!(
                "The bridge's crash handler wrote this in {BRIDGE_LOG}. It \
records any crash in the game's process, and the module \
named is where the fault was - not always the bridge. \
'report a bug' carries the lines."
            ),
        );
        rep.verdict = if n != 0 {
            "It started, then the game crashed - see below."
        } else {
            "The game crashed before the bridge delivered a frame - see below."
        }
        .into();
        return true;
    }
    if !run.stop.is_empty() {
        let after = match run.path.as_str() {
            "synth" => "The bridge's substitute stopped delivering there, and the game draws on without the pass.",
            "vkmirror" => {
                "The Vulkan mirror stood down there for the rest of the session; the game's own DLSS is what is on screen."
            }
            _ => "The bridge turned itself off there, and the game draws without the pass from then on.",
        };
        rep.add(
            BAD,
            &if n != 0 {
                format!("The bridge stopped after delivering {frames}: {}.", run.stop)
            } else {
                format!("The bridge stopped before it delivered a frame: {}.", run.stop)
            },
            &format!(
                "Its own line: '{}'. {after}{} 'report a bug' carries the last lines of {BRIDGE_LOG}. The \
feeder route does not go through the bridge.",
                quote(&run.stop_line, 160),
                if run.module.is_empty() { String::new() } else { format!(" It faulted in {}.", run.module) }
            ),
        );
        rep.verdict = if n != 0 {
            "It started, then the bridge stopped - see why below."
        } else {
            "The bridge stopped before it delivered a frame - see why below."
        }
        .into();
        return true;
    }
    if !run.failed.is_empty() {
        let lastf = run.failed.last().unwrap();
        let last: Vec<&str> = lastf.splitn(2, ' ').collect();
        let k = run.failed.len();
        rep.add(
            WARN,
            &format!(
                "The bridge's evaluate failed {k} time{} {} ({}).",
                if k > 1 { "s" } else { "" },
                if n != 0 { "after its last frame line" } else { "in this launch" },
                last.join(", ")
            ),
            "Three failures in a row turn the bridge off; this log has no \
such stop, so it kept running. A frame whose evaluate failed \
gets no neural output.",
        );
    }
    if n == 0 && !run.refused.is_empty() {
        rep.add(
            BAD,
            &format!("NVIDIA's runtime would not create the game's DLSS feature ({}).", run.refused),
            "The bridge asks NGX for the feature the game asked for and has \
nothing to deliver into without it. The DLSS 5 add-on is not \
involved yet at that point; the driver and the nvngx_dlss build \
the game loads are.",
        );
    }
    if n == 0 && run.recorded != 0 {
        rep.add(
            INFO,
            &format!(
                "The Vulkan mirror recorded at least {} frame{}; none is counted as delivered yet.",
                run.recorded,
                if run.recorded == 1 { "" } else { "s" }
            ),
            "It counts delivered frames every 600, after their evaluate finished.",
        );
    }
    if n == 0 && run.on_d3d12 && !run.called && !synthetic {
        // #1014 (Atomic Heart, read as DX11 from its d3d11 import): the game
        // drew with D3D12, the bridge counted no call. On D3D12 the DLSS 5
        // add-on hooks the game's own DLSS call itself - the native route.
        rep.add(
            INFO,
            "The game drew with Direct3D 12 in this launch.",
            &format!(
                "{BRIDGE_LOG} says ReShade's effect runtime was on D3D12 and \
the bridge counted no DLSS call. The bridge carries a \
DirectX 11 game's DLSS call; on Direct3D 12 the DLSS 5 \
add-on takes the game's own call by itself, with no bridge. \
That is the native route."
            ),
        );
        rep.verdict = "The game ran on Direct3D 12, where the DLSS 5 add-on \
takes the game's own DLSS call without the bridge - \
install the native route for this game; if F6 already \
switches the pass, the add-on is doing it."
            .into();
        return true;
    }
    if n == 0 {
        // The "no frame log" line is gone for this launch, so the verdict
        // cannot say the route logs none (gate 2.0.7).
        rep.verdict = if run.called {
            format!(
                "The game called DLSS and the bridge delivered no frame - \
the {own_panel} says why, and 'report a bug' carries \
{BRIDGE_LOG}."
            )
        } else if synthetic && run.asked_none {
            // A synthetic contract is for games that make no call, so "no
            // call" alone does not blame the game (gate 2.1.0).
            format!(
                "The bridge counted no DLSS call and delivered no \
frame - the {own_panel} says why. The feeder route \
draws its own frame and needs no call."
            )
        } else if synthetic {
            format!(
                "The bridge attached and delivered no frame from the \
driver's optical flow - the {own_panel} says why."
            )
        } else {
            // Not "turn DLSS on": it was on for #637, with Ray
            // Reconstruction - which replaces Super Resolution.
            format!(
                "The bridge attached and delivered no frame - its log \
shows no DLSS Super Resolution call from the game. In \
the game's menu turn DLSS on and, if it has Ray \
Reconstruction, turn that off, then check the \
{own_panel}."
            )
        };
        return true;
    }
    rep.verdict = format!(
        "The bridge delivered {frames}; whether the neural pass \
drew them is in no log - switch the pass off and on in \
the {panel} and compare the picture."
    );
    true
}

/// The lines a report carries, in the log's order, inside the budget. The
/// replay rebuilds the file from exactly these.
pub fn bridge_excerpt(text: &str, n: usize, budget: usize, width: usize) -> Vec<String> {
    let lines: Vec<String> =
        dlss5_core::py::splitlines(bridge_session(text)).into_iter().map(|l| rstrip(l).to_string()).collect();
    if lines.is_empty() {
        // A file with no "attached." line is still a file: its last lines,
        // rather than "(none)", which reads as no log at all (#155).
        let all: Vec<String> = dlss5_core::py::splitlines(text)
            .into_iter()
            .filter(|l| !dlss5_core::py::strip(l).is_empty())
            .map(|l| cut(rstrip(l), width).to_string())
            .collect();
        let k = all.len().saturating_sub(8);
        return all[k..].to_vec();
    }
    let found: Vec<Option<M>> = lines.iter().map(|ln| model::BRIDGE_FRAME.search(ln)).collect();
    let frames: Vec<usize> = (0..lines.len())
        .filter(|&i| found[i].as_ref().is_some_and(|m| m.groups[0].is_some() || m.groups[2].is_some()))
        .collect();
    let so_far: Vec<usize> = (0..lines.len()).filter(|&i| found[i].as_ref().is_some_and(|m| m.groups[1].is_some())).collect();
    let stats: Vec<usize> = (0..lines.len()).filter(|&i| model::BRIDGE_STATS.search(&lines[i]).is_some()).collect();
    let stops: Vec<usize> = (0..lines.len())
        .filter(|&i| {
            model::bridge_stops().iter().any(|p| p.search(&lines[i]).is_some())
                || model::BRIDGE_FAULTED.search(&lines[i]).is_some()
        })
        .collect();
    let failed: Vec<usize> = (0..lines.len()).filter(|&i| model::BRIDGE_FAILED.search(&lines[i]).is_some()).collect();
    // what made "the game called DLSS" true, or the replay says "turn it on"
    let called: Vec<usize> = (0..lines.len())
        .filter(|&i| model::BRIDGE_CALLED.search(&lines[i]).is_some() && model::BRIDGE_FAILED.search(&lines[i]).is_none())
        .collect();
    let asked: Vec<usize> = (0..lines.len()).filter(|&i| BRIDGE_ASKED_NONE.search(&lines[i]).is_some()).collect();
    let mut crash: Vec<usize> = Vec::new();
    for (i, ln) in lines.iter().enumerate() {
        if ln.contains("### CRASH RECORDED ###") {
            crash.extend(i..(i + 4).min(lines.len()));
        }
    }
    let last = |v: &[usize], k: usize| -> Vec<usize> { v[v.len().saturating_sub(k)..].to_vec() };
    let first = |v: &[usize], k: usize| -> Vec<usize> { v[..k.min(v.len())].to_vec() };
    // Most important first: what is dropped over budget is the end of this,
    // so the oldest tail lines go first and the attached line last. The crash
    // block and the stop lines come before the failures (gate 2.0.7); the
    // highest frame count goes before them too.
    let mut firm: Vec<usize> = vec![0];
    firm.extend(last(&frames, 1));
    firm.extend(last(&so_far, 1));
    firm.extend(first(&crash, 4));
    firm.extend(last(&stops, 4));
    firm.extend(first(&frames, 1));
    firm.extend(last(&called, 1));
    firm.extend(last(&asked, 1));
    firm.extend(last(&failed, 2));
    firm.extend(last(&stats, 1));
    // stats[-3:-1]
    let sl = stats.len();
    let mid: Vec<usize> = stats[sl.saturating_sub(3)..sl.saturating_sub(1)].to_vec();
    firm.extend(mid);
    let total = lines.len();
    let lo = total.saturating_sub(n);
    // range(len-1, max(0, len-n) - 1, -1)
    let mut i = total as i64 - 1;
    while i > lo as i64 - 1 {
        firm.push(i as usize);
        i -= 1;
    }
    let mut keep: Vec<usize> = Vec::new();
    for x in firm {
        if !keep.contains(&x) {
            keep.push(x);
        }
    }
    let size = |idx: &[usize]| -> usize {
        let parts: Vec<&str> = idx.iter().map(|&i| cut(&lines[i], width)).collect();
        clen(&parts.join("\n"))
    };
    let sorted = |k: &[usize]| -> Vec<usize> {
        let mut v = k.to_vec();
        v.sort();
        v
    };
    while keep.len() > 1 && size(&sorted(&keep)) > budget {
        keep.pop();
    }
    sorted(&keep).into_iter().map(|i| cut(&lines[i], width).to_string()).collect()
}

#[allow(dead_code)]
fn _keep_dedup() -> Vec<String> {
    dedup(Vec::new())
}
