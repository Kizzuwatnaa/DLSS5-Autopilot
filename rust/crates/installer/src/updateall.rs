//! "update all" (core/ui/ctl_library.py update_all's worker): every target
//! installed again with the options its record holds; anti-cheat read again
//! and skipped; a record that could not be saved stops the run (the next
//! game would meet the same full drive). The window's queue messages are
//! returned as (text, level) in order.

use super::*;

pub struct UpdateAll {
    /// the games installed again, by name
    pub done: Vec<String>,
    /// ("updating X...", "scan") and the log lines the window shows
    pub msgs: Vec<(String, String)>,
    /// the game the run stopped at ("" when it ran to the end)
    pub stopped: String,
}

pub fn update_all(targets: &[Game], log: &mut dyn FnMut(&str)) -> UpdateAll {
    update_all_each(targets, log, &mut |_, _| {})
}

fn say(out: &mut UpdateAll, on_msg: &mut dyn FnMut(&str, &str), text: String, kind: &str) {
    on_msg(&text, kind);
    out.msgs.push((text, kind.into()));
}

/// update_all with each queue message also handed to `on_msg` the moment
/// the loop reaches it (the window shows them while it runs).
pub fn update_all_each(targets: &[Game], log: &mut dyn FnMut(&str), on_msg: &mut dyn FnMut(&str, &str)) -> UpdateAll {
    let mut out = UpdateAll { done: vec![], msgs: vec![], stopped: String::new() };
    for g in targets {
        let name = g.name.to_string();
        say(&mut out, on_msg, format!("updating {name}..."), "scan");
        let root = g.install_dir();
        let r = (|| -> PyResult<bool> {
            let Some(mut opt) = options_from_manifest(&root)? else { return Ok(false) };
            // read again here: the row's answer may be older than the folder
            if dlss5_anticheat::detect(Path::new(&root), Path::new(&g.folder)).present() {
                say(&mut out, on_msg, format!("{name}: anti-cheat found - not updated"), "warn");
                return Ok(false);
            }
            let mut rep = None;
            let res = install(g, &mut opt, &mut |_, _, _| Ok(()), &mut |_, _| {}, log, &mut rep);
            res?;
            let rep = rep.unwrap_or_default();
            out.done.push(name.clone());
            let warns: Vec<J> = rep.warnings.iter().map(|w| J::s(w)).collect();
            if record_lost(&warns) {
                let last = rep.warnings.last().cloned().unwrap_or_default();
                say(
                    &mut out,
                    on_msg,
                    format!("{name}: {} - update all stopped here, the games after it were not updated", cause_of(&last, "str")),
                    "warn",
                );
                return Ok(true);
            }
            Ok(false)
        })();
        match r {
            Ok(true) => {
                out.stopped = name;
                break;
            }
            Ok(false) => {}
            Err(e) => say(&mut out, on_msg, format!("{name}: {}", cause_of(&e.msg, &e.cls)), "err"),
        }
    }
    out
}
