//! Driving the real window from a script: real input through app::inject
//! (egui's own event path, one event per frame), waits, assertions over
//! what was drawn (KitState.controls), and capture points for
//! tools/compare.py. Used by `ui-pages` (captures) and `ui-check` (the
//! real-event checks).
//!
//! A script is a JSON list of steps, each an object with one verb:
//!   {"page": "dlss"}                 show a page (as the rail does)
//!   {"open": 0}                      open game i of the fake's library
//!   {"run": "game.install"}          a controller handler (see `handler`)
//!   {"click": "label", "kind": "Button", "nth": 0, "right": false}
//!   {"hover": "label"}               the pointer rests on it
//!   {"move": [x, y]}  {"press_at": [x, y]}   raw pointer, screen pixels
//!   {"wheel": "label", "dy": -1}     the wheel over a control (notches)
//!   {"wheel_until": "label", "kind": k}  the wheel over the page, a notch at a time, until that control is whole on screen
//!   {"key": "Escape", "mods": "ctrl|shift"}  {"type": "text"}
//!   {"wait": ms}                     {"until": "label", "ms": 4000}
//!   {"fake": {"name": [answers]}}    change the fake's answers
//!   {"answer": true}                 answer the next questions (null: ask)
//!   {"capture": "name"}              write <out>/<name>.ready, wait for <name>.done
//!   {"expect": {...}, "why": "..."}  an assertion (see `check`)
//!   {"dump": "path.json"}              every control label seen so far
//!   {"quit": true}

use std::sync::Arc;
use std::time::{Duration, Instant};

use eframe::egui::{self, Event, Key, Modifiers, PointerButton, Pos2};
use serde_json::{json, Value};

use crate::app::inject;
use crate::fake::Stub;
use crate::kit::{Control, Kind};
use crate::rt::{Later, Rt};
use crate::shell::Shell;

pub struct Driver {
    steps: Vec<Value>,
    i: usize,
    wait_until: Option<Instant>,
    until: Option<(String, Instant)>,
    frames: u32,
    pub out: Option<std::path::PathBuf>,
    capture: Option<String>,
    pub fake: Option<Arc<Stub>>,
    /// assertions turned around: every check must then FAIL (proves each can)
    pub invert: bool,
    pub failures: Vec<String>,
    pub passed: Vec<String>,
    pub done: bool,
    started: Instant,
    pub timeout: Duration,
    /// every control label drawn while the script ran (the tick-text check)
    pub seen: std::collections::BTreeSet<String>,
    scrolls: u32,
    left: bool,
}

fn kind_of(s: &str) -> Option<Kind> {
    Some(match s {
        "Button" => Kind::Button,
        "Link" => Kind::Link,
        "Dropdown" => Kind::Dropdown,
        "Toggle" => Kind::Toggle,
        "Slider" => Kind::Slider,
        "Field" => Kind::Field,
        "MenuRow" => Kind::MenuRow,
        "Item" => Kind::Item,
        "Mark" => Kind::Mark,
        _ => return None,
    })
}

fn key_of(s: &str) -> Option<Key> {
    Key::from_name(s)
}

fn mods_of(s: &str) -> Modifiers {
    let mut m = Modifiers::NONE;
    for p in s.split('|') {
        match p {
            "ctrl" => {
                m.ctrl = true;
                m.command = true;
            }
            "shift" => m.shift = true,
            "alt" => m.alt = true,
            _ => {}
        }
    }
    m
}

/// The controls matching a step's "label"/"kind" (exact first, then prefix,
/// then substring when "contains" is set).
pub fn matching<'a>(controls: &'a [Control], step: &Value) -> Vec<&'a Control> {
    let label = step.get("click").or(step.get("hover")).or(step.get("wheel")).or(step.get("label"))
        .and_then(|v| v.as_str()).unwrap_or("");
    let kind = step.get("kind").and_then(|k| k.as_str()).and_then(kind_of);
    let of_kind: Vec<&Control> = controls.iter().filter(|c| kind.is_none_or(|k| c.kind == k)).collect();
    let exact: Vec<&Control> = of_kind.iter().copied().filter(|c| c.label == label).collect();
    if !exact.is_empty() {
        return exact;
    }
    let pre: Vec<&Control> = of_kind.iter().copied().filter(|c| c.label.starts_with(label)).collect();
    if !pre.is_empty() || !step.get("contains").and_then(|v| v.as_bool()).unwrap_or(false) {
        return pre;
    }
    of_kind.into_iter().filter(|c| c.label.contains(label)).collect()
}

impl Driver {
    pub fn new(steps: Vec<Value>) -> Driver {
        Driver {
            steps,
            i: 0,
            wait_until: None,
            until: None,
            frames: 0,
            out: None,
            capture: None,
            fake: None,
            invert: false,
            failures: vec![],
            passed: vec![],
            done: false,
            started: Instant::now(),
            timeout: Duration::from_secs(120),
            seen: Default::default(),
            scrolls: 0,
            left: false,
        }
    }

    fn fail(&mut self, text: String) {
        self.failures.push(format!("step {}: {text}", self.i));
    }

    /// One frame. False = close the window.
    pub fn frame(&mut self, shell: &mut Shell, ctx: &egui::Context, rt: &Rt) -> bool {
        ctx.request_repaint();
        self.frames += 1;
        for c in &shell.kit.controls {
            if !self.seen.contains(&c.label) {
                self.seen.insert(c.label.clone());
            }
        }
        if self.started.elapsed() > self.timeout {
            self.fail("the script timed out".into());
            self.done = true;
            return false;
        }
        if self.frames < 3 {
            return true;
        }
        if let Some(name) = &self.capture {
            let done = self.out.as_ref().map(|o| o.join(format!("{name}.done")));
            match done {
                Some(d) if d.is_file() => {
                    let _ = std::fs::remove_file(&d);
                    self.capture = None;
                }
                Some(_) => return true,
                None => self.capture = None,
            }
        }
        if let Some(t) = self.wait_until {
            if Instant::now() < t {
                return true;
            }
            self.wait_until = None;
        }
        if let Some((label, t)) = self.until.clone() {
            let found = !matching(&shell.kit.controls, &json!({"label": label, "contains": true})).is_empty();
            if !found && Instant::now() < t {
                return true;
            }
            if !found {
                self.fail(format!("'{label}' never appeared"));
            }
            self.until = None;
        }
        // the controller thread is still on the last click: let it finish
        if rt.sh.busy_handler.load(std::sync::atomic::Ordering::Relaxed) && self.frames % 2 == 0 {
            return true;
        }
        let Some(step) = self.steps.get(self.i).cloned() else {
            self.done = true;
            return false;
        };
        self.i += 1;
        self.step(shell, ctx, rt, &step)
    }

    fn settle(&mut self, ms: u64) {
        self.wait_until = Some(Instant::now() + Duration::from_millis(ms));
    }

    fn step(&mut self, shell: &mut Shell, ctx: &egui::Context, rt: &Rt, s: &Value) -> bool {
        if let Some(p) = s.get("page").and_then(|v| v.as_str()) {
            shell.show(p, true);
            self.settle(250);
        } else if let Some(i) = s.get("open").and_then(|v| v.as_u64()) {
            let i = i as usize;
            rt.run(move |st, _| {
                if let Some(g) = st.ctl.lib.all_games.get(i).cloned() {
                    st.app.later.push(Later::OpenGame(g));
                }
            });
            self.settle(600);
        } else if let Some(label) = s.get("wheel_until").and_then(|v| v.as_str()) {
            // the way a person scrolls to a control: the pointer stays over
            // the page and the wheel turns a notch at a time until it shows
            let area = shell.content_area();
            let m = matching(&shell.kit.controls, &json!({"label": label, "kind": s.get("kind").cloned().unwrap_or(Value::Null)}));
            let Some(c) = m.first().copied() else {
                self.fail(format!("no control for {s}"));
                return true;
            };
            if area.contains_rect(c.rect) {
                self.scrolls = 0;
                return true;
            }
            if self.scrolls >= 40 {
                self.fail(format!("'{label}' never came into view: at {:?}, page {:?}, scroll {}", c.rect, area, shell.scroll));
                self.scrolls = 0;
                return true;
            }
            self.scrolls += 1;
            let down = c.rect.center().y > area.center().y;
            let at = area.center();
            inject(ctx, vec![
                Event::PointerMoved(at),
                Event::MouseWheel {
                    unit: egui::MouseWheelUnit::Line,
                    delta: egui::vec2(0.0, if down { -1.0 } else { 1.0 }),
                    phase: egui::TouchPhase::Move,
                    source: egui::MouseWheelSource::Wheel,
                    modifiers: Modifiers::NONE,
                },
            ]);
            self.i -= 1;
            self.settle(250);
        } else if let Some(h) = s.get("run").and_then(|v| v.as_str()) {
            handler(rt, h, s.get("arg").cloned().unwrap_or(Value::Null));
            self.settle(s.get("ms").and_then(|v| v.as_u64()).unwrap_or(400));
        } else if s.get("click").is_some() || s.get("hover").is_some() || s.get("wheel").is_some() {
            let nth = s.get("nth").and_then(|v| v.as_u64()).unwrap_or(0) as usize;
            let m = matching(&shell.kit.controls, s);
            let Some(c) = m.get(nth) else {
                let names: Vec<String> = shell.kit.controls.iter().take(80).map(|c| format!("{}:{}", c.kind.name(), c.label)).collect();
                self.fail(format!("no control for {s} (have: {})", names.join(", ")));
                return true;
            };
            let at = s.get("at").and_then(|v| v.as_array()).map(|a| {
                Pos2::new(c.rect.min.x + a[0].as_f64().unwrap_or(0.5) as f32 * c.rect.width(),
                          c.rect.min.y + a[1].as_f64().unwrap_or(0.5) as f32 * c.rect.height())
            }).unwrap_or(c.rect.center());
            // a person scrolls a control into view before clicking it: a page
            // control outside the view is brought to its middle first
            let area = shell.content_area();
            let cy = at.y; // the point the click lands on, not the middle
            let page_ctl = c.rect.min.x >= area.min.x && c.rect.max.x <= area.max.x;
            if s.get("click").is_some() && page_ctl && !(area.min.y..area.max.y - 8.0).contains(&cy) && self.scrolls < 3
                && !s.get("noscroll").and_then(|v| v.as_bool()).unwrap_or(false)
            {
                self.scrolls += 1;
                let to = shell.scroll + cy - area.center().y;
                shell.scroll_to(to);
                self.i -= 1;
                self.settle(400);
                return true;
            }
            self.scrolls = 0;
            let mut ev = vec![Event::PointerMoved(at)];
            if s.get("click").is_some() {
                let button = if s.get("right").and_then(|v| v.as_bool()).unwrap_or(false) {
                    PointerButton::Secondary
                } else {
                    PointerButton::Primary
                };
                ev.push(Event::PointerButton { pos: at, button, pressed: true, modifiers: Modifiers::NONE });
                ev.push(Event::PointerButton { pos: at, button, pressed: false, modifiers: Modifiers::NONE });
            }
            if let Some(dy) = s.get("dy").and_then(|v| v.as_f64()) {
                ev.push(Event::MouseWheel {
                    unit: egui::MouseWheelUnit::Line,
                    delta: egui::vec2(0.0, -dy as f32),
                    phase: egui::TouchPhase::Move,
                    source: egui::MouseWheelSource::Wheel,
                    modifiers: Modifiers::NONE,
                });
            }
            inject(ctx, ev);
            self.settle(s.get("ms").and_then(|v| v.as_u64()).unwrap_or(350));
        } else if let Some(p) = s.get("move").or(s.get("press_at")).and_then(|v| v.as_array()) {
            let at = Pos2::new(p[0].as_f64().unwrap_or(0.0) as f32, p[1].as_f64().unwrap_or(0.0) as f32);
            let mut ev = vec![Event::PointerMoved(at)];
            if s.get("press_at").is_some() {
                ev.push(Event::PointerButton { pos: at, button: PointerButton::Primary, pressed: true, modifiers: Modifiers::NONE });
                ev.push(Event::PointerButton { pos: at, button: PointerButton::Primary, pressed: false, modifiers: Modifiers::NONE });
            }
            inject(ctx, ev);
            self.settle(300);
        } else if let Some(k) = s.get("key").and_then(|v| v.as_str()) {
            let Some(key) = key_of(k) else {
                self.fail(format!("no key {k}"));
                return true;
            };
            let modifiers = mods_of(s.get("mods").and_then(|v| v.as_str()).unwrap_or(""));
            // the modifiers change first, as winit reports a held ctrl
            inject(ctx, vec![
                Event::ModifiersChanged(modifiers),
                Event::Key { key, physical_key: None, pressed: true, repeat: false, modifiers },
                Event::Key { key, physical_key: None, pressed: false, repeat: false, modifiers },
                Event::ModifiersChanged(Modifiers::NONE),
            ]);
            self.settle(300);
        } else if let Some(t) = s.get("type").and_then(|v| v.as_str()) {
            inject(ctx, t.chars().map(|c| Event::Text(c.to_string())).collect());
            self.settle(150 + 20 * t.chars().count() as u64);
        } else if let Some(ms) = s.get("wait").and_then(|v| v.as_u64()) {
            self.settle(ms);
        } else if let Some(l) = s.get("until").and_then(|v| v.as_str()) {
            let ms = s.get("ms").and_then(|v| v.as_u64()).unwrap_or(4000);
            self.until = Some((l.to_string(), Instant::now() + Duration::from_millis(ms)));
        } else if let Some(f) = s.get("fake").and_then(|v| v.as_object()) {
            if let Some(stub) = &self.fake {
                for (k, v) in f {
                    stub.set_answer(k, v.clone());
                }
            }
        } else if let Some(a) = s.get("answer") {
            *rt.sh.auto_answer.lock().unwrap_or_else(|e| e.into_inner()) = a.as_bool();
        } else if let Some(n) = s.get("capture").and_then(|v| v.as_str()) {
            // the pointer leaves first: no hover or tooltip from the last click
            // (Tk's capture has the person's own pointer, usually elsewhere)
            if !self.left && !s.get("keep_pointer").and_then(|v| v.as_bool()).unwrap_or(false) {
                self.left = true;
                inject(ctx, vec![Event::PointerGone]);
                self.i -= 1;
                self.settle(250);
                return true;
            }
            self.left = false;
            if let Some(o) = &self.out {
                let _ = std::fs::create_dir_all(o);
                let _ = std::fs::write(o.join(format!("{n}.ready")), b"");
                self.capture = Some(n.to_string());
            }
        } else if let Some(e) = s.get("expect") {
            let why = s.get("why").and_then(|v| v.as_str()).unwrap_or("").to_string();
            let r = check(shell, rt, self.fake.as_deref(), e);
            let ok = r.is_ok() != self.invert;
            let what = format!("{why} {e}");
            if ok {
                self.passed.push(what);
            } else {
                self.fail(format!("{}{} ({})", if self.invert { "(inverted) " } else { "" }, what, r.err().unwrap_or_else(|| "held".into())));
            }
        } else if let Some(p) = s.get("dump").and_then(|v| v.as_str()) {
            let all: Vec<&String> = self.seen.iter().collect();
            let _ = std::fs::write(p, serde_json::to_string_pretty(&all).unwrap_or_default());
        } else if s.get("quit").is_some() {
            self.done = true;
            return false;
        }
        true
    }
}

/// A controller handler by name, for scripts.
pub fn handler(rt: &Rt, name: &str, arg: Value) {
    match name {
        "game.install" => rt.game(|g, v| g.install(v)),
        "game.uninstall" => rt.game(|g, v| g.uninstall(v)),
        "game.autopilot" => rt.game(|g, v| g.autopilot(v, None, false)),
        "game.preview" => rt.game(|g, v| g.preview(v)),
        "game.diagnose" => rt.game(|g, v| {
            g.diagnose(v);
            Ok(())
        }),
        "lib.scan" => rt.ctl(|c, v, _| {
            c.scan(v, false);
            Ok(())
        }),
        "lib.check_stale" => rt.ctl(|c, v, _| {
            c.check_stale(v);
            Ok(())
        }),
        "lib.query" => {
            let q = arg.as_str().unwrap_or("").to_string();
            rt.ctl(move |c, v, _b| {
                c.set_query(v, &q);
                Ok(())
            });
        }
        "watch.toggle" => rt.ctl(|c, v, b| c.toggle_watch(v, b)),
        "dlss.scan" => rt.ctl(|c, v, b| c.dlss_scan(v, b, false)),
        "captures.game" => crate::capturespage::show_game(&rt.sh.handle, arg.as_str().unwrap_or("")),
        "compare.fixture" => crate::compareui::open_fixture(rt, arg.as_str().unwrap_or("pair")),
        // the driver-change notice with these lines (drivernote's own reading
        // needs a real driver change; the window's part is what is checked)
        "app.drivernote" => {
            let lines: Vec<String> = arg.as_array().map(|a| a.iter().filter_map(|x| x.as_str().map(str::to_string)).collect()).unwrap_or_default();
            rt.run(move |st, sh| crate::winapp::on_drivernote(st, sh, lines));
        }
        other => rt.sh.handle.write(&format!("no handler '{other}'"), crate::shell::Tag::Err),
    }
}

/// One assertion over the window as drawn. Ok = it holds.
///   {"exists": "label", "kind": k}  {"absent": "label"}  {"enabled": "label", "is": bool}
///   {"page": "name"}   {"layers": n}   {"layers_min": n}
///   {"count_min": n, "kind": k, "label": prefix}   rows of a list
///   {"whole": k}        every control of kind k that shows is whole inside the window
///   {"on_screen": "label", "kind": k}   that control is whole inside the window as it
///                       opened - nothing scrolled to reach it
///   {"min_w": "label", "px": n}   a control at least n px wide (theme px)
///   {"log_has": "text"}  {"status_has": "text"}  {"banner_has": "text"}
///   {"opened_has": "text"}  (a URL the window asked the browser for)
///   {"called": "name"}  {"not_called": "name"}  (the fake's calls)
///   {"value": "label", "is": "text"}  (a dropdown's value, its label after '=')
///   {"dialog_text": "text"}  (what is typed in the top dialog's box)
pub fn check(shell: &Shell, rt: &Rt, fake: Option<&Stub>, e: &Value) -> Result<(), String> {
    let cs = &shell.kit.controls;
    let kind = e.get("kind").and_then(|k| k.as_str()).and_then(kind_of);
    let find = |label: &str| -> Vec<&Control> {
        matching(cs, &json!({"label": label, "kind": e.get("kind").cloned().unwrap_or(Value::Null), "contains": true}))
    };
    let screen = rt.sh.ctx.content_rect();
    if let Some(l) = e.get("exists").and_then(|v| v.as_str()) {
        return if find(l).is_empty() { Err(format!("'{l}' is not drawn")) } else { Ok(()) };
    }
    if let Some(l) = e.get("absent").and_then(|v| v.as_str()) {
        return if find(l).is_empty() { Ok(()) } else { Err(format!("'{l}' is drawn")) };
    }
    if let Some(l) = e.get("enabled").and_then(|v| v.as_str()) {
        let want = e.get("is").and_then(|v| v.as_bool()).unwrap_or(true);
        let f = find(l);
        let Some(c) = f.first() else { return Err(format!("'{l}' is not drawn")) };
        return if c.enabled == want { Ok(()) } else { Err(format!("'{l}' enabled={}", c.enabled)) };
    }
    if let Some(l) = e.get("on_screen").and_then(|v| v.as_str()) {
        let f = find(l);
        let Some(c) = f.first() else { return Err(format!("'{l}' is not drawn")) };
        return if screen.contains_rect(c.rect.shrink(0.5)) { Ok(()) } else { Err(format!("'{l}' at {:?}, window {:?}", c.rect, screen)) };
    }
    if let Some(p) = e.get("page").and_then(|v| v.as_str()) {
        let now = shell.page_name().unwrap_or_default();
        return if now == p { Ok(()) } else { Err(format!("on page '{now}'")) };
    }
    if let Some(n) = e.get("layers").and_then(|v| v.as_u64()) {
        let have = shell.kit.layers.len() as u64;
        return if have == n { Ok(()) } else { Err(format!("{have} layers open")) };
    }
    if let Some(n) = e.get("layers_min").and_then(|v| v.as_u64()) {
        let have = shell.kit.layers.len() as u64;
        return if have >= n { Ok(()) } else { Err(format!("{have} layers open")) };
    }
    if let Some(n) = e.get("count_min").and_then(|v| v.as_u64()) {
        let prefix = e.get("label").and_then(|v| v.as_str()).unwrap_or("");
        let have = cs
            .iter()
            .filter(|c| kind.is_none_or(|k| c.kind == k) && c.label.starts_with(prefix))
            .filter(|c| screen.contains_rect(c.rect))
            .count() as u64;
        if have >= n {
            return Ok(());
        }
        // where they are, so a failure says which way the page is off
        let at: Vec<String> = cs
            .iter()
            .filter(|c| kind.is_none_or(|k| c.kind == k) && c.label.starts_with(prefix))
            .take(4)
            .map(|c| format!("{:?}", c.rect))
            .collect();
        return Err(format!("{have} whole on screen; screen {screen:?}; at {}", at.join(" ")));
    }
    if let Some(k) = e.get("whole").and_then(|v| v.as_str()) {
        let k = kind_of(k);
        let bad: Vec<String> = cs
            .iter()
            .filter(|c| k.is_none_or(|kk| c.kind == kk) && c.rect.intersects(screen) && !screen.contains_rect(c.rect.shrink(0.5)))
            .filter(|c| e.get("label").and_then(|v| v.as_str()).is_none_or(|p| c.label.starts_with(p)))
            .map(|c| format!("{} {:?}", c.label, c.rect))
            .collect();
        return if bad.is_empty() { Ok(()) } else { Err(format!("cut: {}", bad.join("; "))) };
    }
    if let Some(l) = e.get("min_w").and_then(|v| v.as_str()) {
        let want = crate::theme::px(e.get("px").and_then(|v| v.as_f64()).unwrap_or(150.0));
        let f = find(l);
        let Some(c) = f.first() else { return Err(format!("'{l}' is not drawn")) };
        return if c.rect.width() >= want { Ok(()) } else { Err(format!("'{l}' is {} px wide", c.rect.width())) };
    }
    if let Some(t) = e.get("log_has").and_then(|v| v.as_str()) {
        return if shell.log.iter().any(|l| l.0.contains(t)) { Ok(()) } else { Err("not in the log".into()) };
    }
    if let Some(t) = e.get("status_has").and_then(|v| v.as_str()) {
        return if shell.status_text.contains(t) { Ok(()) } else { Err(format!("status is '{}'", shell.status_text)) };
    }
    if let Some(t) = e.get("banner_has").and_then(|v| v.as_str()) {
        return if shell.banners.iter().any(|b| b.text.contains(t)) { Ok(()) } else { Err("no such banner".into()) };
    }
    if let Some(t) = e.get("opened_has").and_then(|v| v.as_str()) {
        let o = crate::dialogs::OPENED.lock().map(|o| o.clone()).unwrap_or_default();
        return if o.iter().any(|u| u.contains(t)) { Ok(()) } else { Err(format!("opened: {o:?}")) };
    }
    if let Some(n) = e.get("called").or(e.get("not_called")).and_then(|v| v.as_str()) {
        let Some(f) = fake else { return Err("no fake".into()) };
        let calls = f.calls();
        let made = calls.iter().any(|c| c.get(1).and_then(|x| x.as_str()) == Some(n));
        let want = e.get("called").is_some();
        // a failure names what was called last: a full record (5000) or a
        // per-frame call shows here at once
        let last: Vec<&str> = calls.iter().rev().take(4).filter_map(|c| c.get(1).and_then(|x| x.as_str())).collect();
        return if made == want { Ok(()) } else { Err(format!("'{n}' called={made}; {} calls, last {last:?}", calls.len())) };
    }
    if let Some(want) = e.get("dialog").and_then(|v| v.as_bool()) {
        let have = shell.dialog_open();
        return if have == want { Ok(()) } else { Err(format!("dialog open={have} ({:?})", shell.dialog_title())) };
    }
    if let Some(t) = e.get("dialog_text").and_then(|v| v.as_str()) {
        let have = shell.dialog_text().unwrap_or_default();
        return if have == t { Ok(()) } else { Err(format!("dialog text '{have}'")) };
    }
    if let Some(t) = e.get("dialog_has").and_then(|v| v.as_str()) {
        let have = shell.dialog_title().unwrap_or_default();
        return if have.contains(t) { Ok(()) } else { Err(format!("dialog '{have}'")) };
    }
    if let Some(want) = e.get("log_open").and_then(|v| v.as_bool()) {
        return if shell.log_open == want { Ok(()) } else { Err(format!("log open={}", shell.log_open)) };
    }
    if let Some(l) = e.get("value").and_then(|v| v.as_str()) {
        let want = e.get("is").and_then(|v| v.as_str()).unwrap_or("");
        let f = find(l);
        let Some(c) = f.first() else { return Err(format!("'{l}' is not drawn")) };
        return if c.label.ends_with(&format!("={want}")) || c.label.contains(&format!("={want}")) {
            Ok(())
        } else {
            Err(format!("'{}'", c.label))
        };
    }
    Err(format!("unknown expectation {e}"))
}
