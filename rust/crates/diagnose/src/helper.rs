//! core/diagnose/helper.py: the 64-bit helper a 32-bit game's feed hands
//! its frames to.
//!
//! On a 32-bit game DLSS does not run in the game at all: dlss5-feed.addon32
//! ships every frame over a pipe to host64\dlss5-feed-host64.exe, and the
//! neural add-on and NVIDIA's runtime run in THAT process (#252).

use std::sync::LazyLock;

use dlss5_core::py::re::{ci, Pat, Tail};
use dlss5_core::py::repr::fixed;

use crate::evidence::{pat, same_launch};
use crate::model::Report;
use crate::{cut, dec, rstrip, BAD, WARN};

pat!(HOST_BANNER, r"^[\d:.]+\s+dlss5-feed-host\S*\s", r"(?m)^[\d:.]+\s+dlss5-feed-host\S*\s");
// DXGI_ERROR_DEVICE_REMOVED. Any other Present code is left alone: the
// helper says a failed present of its own window does not touch the feed.
static REMOVED: LazyLock<Pat> = LazyLock::new(|| {
    Pat::new(
        r"\[host\] Present failed (0x887A0005)",
        &format!("{}({})", ci("[host] present failed "), ci("0x887a0005")),
        Tail::None,
    )
});
pat!(OUTCOME, r"\[host\] neural consumer outcome: ([^\n]+)");
// "evaluate raised" is half of the driver-fault rule (chain.py); #917's
// report carried the stack line without it and replayed to another answer.
pat!(
    KEEP,
    r"DLSS 5 add-on|NGX_D3D12_Init|NeuralUplift|Present failed|in a row|consumer outcome|feature ready|evaluated|CRASH|EXCEPTION|evaluate raised|stack|\] exit|lost|pipe closed"
);
pat!(CONSUMER_FILE, r"\[host\] DLSS 5 add-on file: (\S+)");
pat!(CONSUMER_V, r"\[host\] DLSS 5 add-on: (v[\d.]+)");
pat!(UPLIFT, r"NeuralUplift=(\d)");
pat!(CLOCK, r"(\d\d):(\d\d):(\d\d)[.:](\d{3})", r"\A(\d\d):(\d\d):(\d\d)[.:](\d{3})");
pat!(SPAWNED, r"^(\S+)\s+\[feed32\] host spawned", r"(?m)^(\S+)\s+\[feed32\] host spawned");
pat!(HOST_LINE, r"^(\S+)\s+\[host\]", r"(?m)^(\S+)\s+\[host\]");
pat!(
    LOST,
    r"^(\S+)\s+\[feed32\] host lost: pipe never appeared",
    r"(?m)^(\S+)\s+\[feed32\] host lost: pipe never appeared"
);
pat!(
    NGX_READY,
    r"^(\S+)\s+\[host\] NVSDK_NGX_D3D12_Init -> 0x0*1 \(Success\)",
    r"(?m)^(\S+)\s+\[host\] NVSDK_NGX_D3D12_Init -> 0x0*1 \(Success\)"
);
pat!(
    PERF,
    r"\[feed32\] (\d+) frames: feed CPU [\d.]+ ms/frame[^\n]*?\(([\d.]+) fps\)[^\n]*pipe write"
);
pat!(PROBE0, r"present probe: 0 presents / \d+ frames fed");

/// The helper's last run, cut at its own banner when the log has several.
pub fn helper_session(text: &str) -> &str {
    match HOST_BANNER.finditer(text).into_iter().last() {
        Some(m) => &text[m.start..],
        None => text,
    }
}

/// The helper's lines a report carries: the ones a rule here reads.
pub fn helper_excerpt(text: &str, n: usize) -> Vec<String> {
    let lines: Vec<String> = dlss5_core::py::splitlines(helper_session(text))
        .into_iter()
        .filter(|ln| KEEP.search(ln).is_some())
        .map(|ln| cut(rstrip(ln), 200).to_string())
        .collect();
    // lines[-n:]; lines[-0:] is the whole list
    let k = if n == 0 { 0 } else { lines.len().saturating_sub(n) };
    lines[k..].to_vec()
}

fn consumer(htext: &str) -> String {
    let mut got = Vec::new();
    if let Some(m) = CONSUMER_FILE.search(htext) {
        got.push(m.group(htext, 1).unwrap_or("").to_string());
    }
    if let Some(m) = CONSUMER_V.search(htext) {
        got.push(m.group(htext, 1).unwrap_or("").to_string());
    }
    let j = got.join(" ");
    if j.is_empty() {
        "the neural add-on".into()
    } else {
        j
    }
}

/// A fault the helper itself logged, named - true when it set the verdict.
pub fn helper_verdict(rep: &mut Report, htext: &str) -> bool {
    let h = helper_session(htext);
    if h.is_empty() {
        return false;
    }
    let removed = REMOVED.search(h);
    let outcome = OUTCOME.finditer(h).into_iter().last();
    let said = outcome.as_ref().map_or("", |m| m.group(h, 1).unwrap_or(""));
    let uplift: Vec<&str> = UPLIFT.finditer(h).iter().map(|m| m.group(h, 1).unwrap_or("")).collect();
    let off = uplift.last().is_some_and(|u| *u == "0");
    let who = consumer(h);
    // "(ReShade.log is unavailable)" - "unknown (this process's ReShade.log
    // could not be opened ...)" from 1.16.0-beta.5 - is the helper saying it
    // could not look, not that nothing was there.
    let no_nr = !off
        && !said.contains("unavailable")
        && !said.contains("could not be opened")
        && (said.contains("did not intercept") || said.contains("feature 18 failed"));
    if removed.is_none() && !no_nr {
        return false;
    }
    if let Some(r) = &removed {
        rep.add(
            BAD,
            &format!(
                "The 64-bit helper lost its graphics device (Present failed {}).",
                r.group(h, 1).unwrap_or("")
            ),
            &format!(
                "0x887A0005 is Windows' 'device removed': the Direct3D 12 \
device the helper runs DLSS on is gone, and the frames it \
hands back to the game stop changing - a frozen picture. \
It happened in host64\\dlss5-feed-host64.exe, where {who} \
and NVIDIA's runtime run, not in the game or its ReShade. \
If the game plays again with neural rendering off, the \
neural pass is what takes the device down: install again \
with another build in 'dlss5 add-on', and send \
host64\\dlss5-feed-host.log to the DLSS5-Feeder project."
            ),
        );
    }
    if no_nr {
        rep.add(
            BAD,
            "The neural add-on in the helper never created the DLSS 5 feature.",
            &format!(
                "The helper's own check says: {}. DLSS \
itself was set up, so what reaches the game is plain DLAA \
with no neural pass. {who} is the add-on that did not \
answer; host64\\ReShade.log says what it did instead.",
                cut(dlss5_core::py::strip(said), 120)
            ),
        );
    }
    rep.verdict = if removed.is_some() {
        "The 64-bit helper lost its graphics device, so the \
picture stops changing - try another 'dlss5 add-on' build."
    } else {
        "DLSS runs in the 64-bit helper, but its neural add-on \
never created the DLSS 5 feature - try another 'dlss5 \
add-on' build."
    }
    .into();
    true
}

/// Seconds since midnight from the logs' "01:20:34.841" stamp.
pub fn clock(stamp: &str) -> Option<f64> {
    let m = CLOCK.search(stamp)?;
    let v: Vec<i64> = (1..=4).map(|i| dec(m.group(stamp, i).unwrap_or(""))).collect();
    Some((v[0] * 3600 + v[1] * 60 + v[2]) as f64 + v[3] as f64 / 1000.0)
}

/// Is the helper's log from the launch the feed log's last session is?
/// Read off the logs' own clocks: the helper's first stamp has to fall
/// within three minutes after the feed's last "host spawned" line (gate
/// 2.0.6, the twin of #482's). Without both stamps, the files' times.
pub fn helper_same_launch(text: &str, htext: &str, feed: &str, host: &str) -> bool {
    let spawn = SPAWNED.finditer(text).into_iter().last();
    // The helper's LAST run, and only when its start is there (gate 2.0.7).
    let run = helper_session(htext);
    let first = if HOST_BANNER.search(run).is_some_and(|m| m.start == 0) { HOST_LINE.search(run) } else { None };
    let lo = spawn.and_then(|m| clock(m.group(text, 1).unwrap_or("")));
    let t0 = first.and_then(|m| clock(m.group(run, 1).unwrap_or("")));
    let (Some(lo), Some(mut t0)) = (lo, t0) else {
        return same_launch(feed, host, 300.0);
    };
    if t0 < lo - 43200.0 {
        t0 += 86400.0; // past midnight
    }
    lo - 10.0 <= t0 && t0 <= lo + 180.0
}

/// The feed stopped waiting for the helper, and the helper came up after
/// (#482: the answer is the feeder's wait, not the helper's log).
fn gave_up_early(rep: &mut Report, text: &str, htext: &str, mut stale: bool) -> bool {
    let Some(lost) = LOST.search(text) else { return false };
    let gave_up = clock(lost.group(text, 1).unwrap_or(""));
    let spawn = SPAWNED.finditer(text).into_iter().last();
    // Is the helper's log from this launch? (gate 2.0.6)
    let first = HOST_LINE.search(htext);
    let mut t0 = first.and_then(|m| clock(m.group(htext, 1).unwrap_or("")));
    let lo = match &spawn {
        Some(m) => clock(m.group(text, 1).unwrap_or("")),
        None => gave_up,
    };
    let mut htext = htext;
    if let (Some(t), Some(lo), Some(gu)) = (t0.as_mut(), lo, gave_up) {
        if *t < lo - 43200.0 {
            *t += 86400.0; // past midnight
        }
        if !(lo - 10.0 <= *t && *t <= gu + 120.0) {
            stale = true;
            htext = "";
        }
    }
    let both = format!("{htext}\n{text}");
    let mut ready = None;
    for m in NGX_READY.finditer(&both) {
        let t = clock(m.group(&both, 1).unwrap_or(""));
        let (Some(mut t), Some(gu)) = (t, gave_up) else { continue };
        if t < gu - 43200.0 {
            t += 86400.0; // past midnight
        }
        // Within two minutes of giving up: anything later is another start.
        if gu <= t && t <= gu + 120.0 {
            ready = Some(t);
            break;
        }
    }
    let started = spawn.and_then(|m| clock(m.group(text, 1).unwrap_or("")));
    let waited = match (started, gave_up) {
        (Some(s), Some(g)) if g >= s => format!(" {} s after starting it", fixed(g - s, 0)),
        _ => String::new(),
    };
    if let Some(ready) = ready {
        let took = match started {
            Some(s) if ready >= s => format!(", {} s after it was started", fixed(ready - s, 0)),
            _ => String::new(),
        };
        rep.add(
            BAD,
            &format!(
                "The feed stopped waiting for the 64-bit helper{waited}, and the helper finished starting later{took}."
            ),
            "The helper's own log shows NVIDIA's runtime coming up after the \
feed had already given up on it ('host lost: pipe never \
appeared'), so the game carried on without the pass. That \
wait is inside DLSS5-Feeder, not in this install. Start the \
game again, and if it keeps happening, try another \
build in 'feeder build' and send both logs to the \
DLSS5-Feeder project.",
        );
        rep.verdict = "The feed stopped waiting for the 64-bit helper while it \
was still starting - a feeder timing bug; start the game \
again or try another feeder build."
            .into();
        return true;
    }
    let tail = if stale {
        "Its own log, host64\\dlss5-feed-host.log, is from an earlier \
launch: the helper wrote nothing this time, which points at \
something stopping it from starting at all."
    } else if htext.is_empty() {
        "Its own log, host64\\dlss5-feed-host.log, says how far it got."
    } else {
        "Its own log shows no NVIDIA runtime coming up after the feed \
gave up."
    };
    rep.add(
        BAD,
        &format!("The feed stopped waiting for the 64-bit helper{waited} ('host lost: pipe never appeared')."),
        &format!(
            "The helper was started and never opened its connection in time, \
so the game carried on without the pass. {tail}"
        ),
    );
    rep.verdict = "The feed stopped waiting for the 64-bit helper before it started - see below.".into();
    true
}

/// The feed shipped frames to the helper, and its log can see no further.
/// `stale`: the helper's log is there but from an earlier launch.
pub fn fed_the_helper(rep: &mut Report, text: &str, htext: &str, stale: bool) -> bool {
    if gave_up_early(rep, text, htext, stale) {
        return true;
    }
    let Some(perf) = PERF.finditer(text).into_iter().last() else { return false };
    let probe = PROBE0.search(text).is_some() && text.contains("the game kept presenting");
    rep.add(
        WARN,
        &format!(
            "The game is handing its frames to the 64-bit helper ({} frames at {} fps).",
            perf.group(text, 1).unwrap_or(""),
            perf.group(text, 2).unwrap_or("")
        ),
        &format!(
            "On a 32-bit game DLSS runs in host64\\dlss5-feed-host64.exe. \
This log sees the frames go out and nothing after that: whether \
a neural frame comes back is in the helper's own log, \
host64\\dlss5-feed-host.log.{}",
            if probe {
                " The 'present probe: 0 presents' lines do not measure the \
helper either - they count the game's own presents at one \
Vulkan entry point, and the same log says the game kept \
presenting while they read 0."
            } else {
                ""
            }
        ),
    );
    rep.verdict = "Frames reach the 64-bit helper, and only its own log \
says what came back - look in host64\\dlss5-feed-host.log."
        .into();
    true
}
