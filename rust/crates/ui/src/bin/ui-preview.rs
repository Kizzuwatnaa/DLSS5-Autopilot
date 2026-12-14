//! ui-preview: the shell with every kit control and made-up content, to be
//! looked at and captured beside the Tk window (tools/compare.py draws the
//! same gallery in Tk: tools/tk_gallery.py - keep the two in step).
//!
//!   ui-preview [--scale 1.5] [--size 1880x990] [--pos 10x10]
//!              [--state base|hover|menu|toast|log|dialog|scrolled]
//!              [--title "DLSS 5 Autopilot preview"]
//!
//! Nothing is written outside a scratch folder: settings.json and the log
//! go to %TEMP%\dlss5-ui-preview (or DLSS5_UI_SCRATCH).

use dlss5_ui::egui::{self, Key, Modifiers};
use dlss5_ui::kit::{Btn, BtnKind, Drop, Fld, Kit, Link, Sld, Tog};
use dlss5_ui::shell::{Action, Banner, Cmd, Page, Question, Shell, Tag, Toast};
use dlss5_ui::theme::{self as T, px};

struct Gallery {
    route: String,
    preset: String,
    fg: bool,
    watch: bool,
    long: bool,
    scale: i64,
    search: String,
    name: String,
    clicks: u32,
}

const ROWS: usize = 24;

impl Page for Gallery {
    fn name(&self) -> &str {
        "library"
    }
    fn draw(&mut self, kit: &mut Kit, cmds: &mut Vec<Cmd>, w: f32) -> f32 {
        let x0 = px(44.0);
        kit.text(x0, px(40.0), "the kit, every control", T::TEXT, 14.0, true, "w", None);
        kit.text(x0, px(66.0), "buttons, dropdowns, toggles, a slider, fields, links and a list", T::DIM, 9.0, false, "w", None);
        // buttons
        let y = px(96.0);
        let mut x = x0;
        let specs: [(&str, Option<&str>, BtnKind, f64, bool, Option<f32>); 6] = [
            ("install and test", Some("play"), BtnKind::Primary, 250.0, true, None),
            ("scan", Some("scan"), BtnKind::Secondary, 130.0, true, None),
            ("more", None, BtnKind::Ghost, 110.0, true, None),
            ("uninstall", None, BtnKind::Danger, 150.0, true, None),
            ("disabled", None, BtnKind::Secondary, 140.0, false, None),
            ("installing", None, BtnKind::Primary, 170.0, true, Some(0.4)),
        ];
        for (label, glyph, kind, bw, enabled, progress) in specs {
            let bw = px(bw);
            let h = kit.button(x, y, bw, label, Btn { glyph, kind, enabled, progress, tip: if label == "scan" { "look for games again" } else { "" }, ..Default::default() });
            if h.clicked {
                self.clicks += 1;
                cmds.push(Cmd::Status(format!("pressed {label} ({})", self.clicks)));
            }
            x += bw + px(14.0);
        }
        let gy = y + px(46.0) + px(16.0);
        kit.button(x0, gy, px(46.0), "", Btn { glyph: Some("gear"), ..Default::default() });
        kit.button(x0 + px(60.0), gy, px(46.0), "", Btn { glyph: Some("folder"), kind: BtnKind::Ghost, ..Default::default() });
        // dropdowns
        let y = px(228.0);
        let routes: Vec<(String, String)> = [("auto", "auto"), ("feeder", "feeder"), ("optiscaler", "OptiScaler"), ("remix", "RTX Remix")]
            .iter()
            .map(|(a, b)| (a.to_string(), b.to_string()))
            .collect();
        let d = kit.dropdown(x0, y, px(300.0), &self.route, &routes, Drop { label: Some("route"), auto_hint: "auto: feeder (DX12)", ..Default::default() });
        if let Some(v) = d.picked {
            self.route = v;
        }
        let presets: Vec<(String, String)> = (0..14).map(|i| { let c = (b'A' + i as u8) as char; (c.to_string(), format!("preset {c}")) }).collect();
        let d = kit.dropdown(x0 + px(330.0), y, px(220.0), &self.preset, &presets, Drop { label: Some("preset"), changed: self.preset != "A", ..Default::default() });
        if let Some(v) = d.picked {
            self.preset = v;
        }
        let builds = vec![("4.55".to_string(), "4.55 (pinned)".to_string())];
        kit.dropdown(x0 + px(580.0), y, px(220.0), "4.55", &builds, Drop { label: Some("build"), enabled: false, ..Default::default() });
        // toggles
        let y = px(320.0);
        if let Some(v) = kit.toggle(x0, y, "frame generation", self.fg, Tog::default()).flipped {
            self.fg = v;
        }
        if let Some(v) = kit.toggle(x0 + px(260.0), y, "watch the game", self.watch, Tog::default()).flipped {
            self.watch = v;
        }
        kit.toggle(x0 + px(520.0), y, "not here", false, Tog { enabled: false, ..Default::default() });
        kit.toggle(x0 + px(520.0), y + px(40.0), "on, not here", true, Tog { enabled: false, ..Default::default() });
        let t = kit.toggle(x0, y + px(52.0), "a long label that wraps onto a second line inside its width", self.long, Tog { width: Some(px(330.0)), ..Default::default() });
        if let Some(v) = t.flipped {
            self.long = v;
        }
        // slider
        let y = px(450.0);
        let s = kit.slider(x0 + px(9.0), y, px(300.0), self.scale, 25, 100, 5, Sld::default());
        if let Some((v, _)) = s.changed {
            self.scale = v;
        }
        kit.text(x0 + px(330.0), y, &format!("{}%", self.scale), T::MUTED, 10.0, false, "w", None);
        // fields
        let y = px(490.0);
        kit.field(x0, y, px(360.0), "search games", &mut self.search, Fld::default());
        kit.field(x0 + px(390.0), y, px(300.0), "profile name", &mut self.name, Fld { glyph: None, ..Default::default() });
        // links
        let y = px(566.0);
        let mut x = x0;
        for (label, glyph) in [("open folder", "folder"), ("copy", "copy"), ("report a problem", "bug")] {
            let (_h, wid) = kit.link(x, y, label, Link { glyph: Some(glyph), ..Default::default() });
            x += wid + px(28.0);
        }
        // a list long enough to scroll
        let mut y = px(606.0);
        let row = px(44.0);
        for i in 0..ROWS {
            let fill = if i % 2 == 0 { T::SURF } else { T::BG };
            kit.rect(x0, y, w - px(44.0), y + row, Some(fill), None);
            kit.text(x0 + px(16.0), y + row / 2.0, &format!("{:02}", i + 1), T::DIM, 9.0, false, "w", None);
            kit.text(x0 + px(60.0), y + row / 2.0, &format!("Game number {} - {}", i + 1, ["DirectX 12", "Vulkan", "DirectX 11"][i % 3]), T::TEXT, 10.0, false, "w", None);
            kit.text(w - px(64.0), y + row / 2.0, ["working", "not tried", "failed"][i % 3], [T::OK, T::DIM, T::WARN][i % 3], 9.0, false, "e", None);
            y += row;
        }
        y + px(40.0)
    }
    fn key(&mut self, _k: Key, _m: Modifiers) -> bool {
        false
    }
}

fn arg(args: &[String], name: &str) -> Option<String> {
    args.iter().position(|a| a == name).and_then(|i| args.get(i + 1).cloned())
}

fn pair(s: &str) -> Option<(f32, f32)> {
    let (a, b) = s.split_once('x')?;
    Some((a.trim().parse().ok()?, b.trim().parse().ok()?))
}

fn main() {
    let args: Vec<String> = std::env::args().collect();
    let scratch = std::env::var_os("DLSS5_UI_SCRATCH")
        .map(std::path::PathBuf::from)
        .unwrap_or_else(|| std::env::temp_dir().join("dlss5-ui-preview"));
    let _ = std::fs::create_dir_all(&scratch);
    dlss5_prefs::set_file(scratch.join("settings.json"));
    std::env::set_var(dlss5_core::log::DIR_ENV, &scratch);
    let state = arg(&args, "--state").unwrap_or_else(|| "base".into());
    let capture = arg(&args, "--size").is_some();
    let opts = dlss5_ui::app::RunOptions {
        scale: arg(&args, "--scale").and_then(|s| s.parse().ok()),
        size: arg(&args, "--size").as_deref().and_then(pair),
        pos: arg(&args, "--pos").as_deref().and_then(pair),
        title: arg(&args, "--title"),
        no_persist: capture,
        frozen_motion: capture,
    };
    let st = state.clone();
    let mut frames = 0u32;
    let r = dlss5_ui::app::run(
        opts,
        move |shell: &mut Shell, _ctx: &egui::Context| {
            shell.add(Box::new(Gallery {
                route: "auto".into(),
                preset: "K".into(),
                fg: true,
                watch: false,
                long: false,
                scale: 70,
                search: String::new(),
                name: "cyberpunk".into(),
                clicks: 0,
            }));
            shell.show("library", false);
            shell.watching = Some((true, "watching".into()));
            shell.help_items = vec![("read the guide".into(), true), ("report a problem".into(), true), ("about".into(), true)];
            for (t, tag) in [
                ("DLSS 5 Autopilot 2.1.1", Tag::Head),
                ("scanning the library", Tag::Plain),
                ("found 41 games in 3 stores", Tag::Plain),
                ("Cyberpunk 2077: DirectX 12, 64-bit", Tag::Plain),
                ("installing the feeder route", Tag::Warn),
                ("ReShade 6.5.1 in place", Tag::Ok),
                ("DLSS5-Feeder 0.9.3 in place", Tag::Ok),
                ("the game was started", Tag::Plain),
                ("no frames from the add-on after 20 s", Tag::Err),
                ("working, 61 fps", Tag::Ok),
            ] {
                shell.write(t, tag);
            }
            match st.as_str() {
                "toast" => {
                    shell.toast(Toast {
                        title: "did it work?".into(),
                        text: "Cyberpunk 2077 closed after 12 min".into(),
                        actions: vec![Action { label: "yes".into(), primary: true }, Action { label: "no".into(), primary: false }],
                        timeout_ms: 0,
                        ..Toast::new("", "")
                    });
                    shell.banners.push(Banner {
                        key: "update".into(),
                        text: "version 2.1.2 is out".into(),
                        actions: vec![Action { label: "update".into(), primary: true }, Action { label: "notes".into(), primary: false }],
                        colour: T::AMBER,
                    });
                }
                "hover" => {
                    shell.kit.forced_hot = vec!["install and test".into(), "scan".into(), "route".into(), "watch the game".into(), "copy".into(), "games".into()];
                }
                "log" => shell.toggle_log(Some(true)),
                "dialog" => {
                    shell.ask(Question {
                        danger: true,
                        ok: "uninstall".into(),
                        ..Question::ask("uninstall Cyberpunk 2077?", "Every file the tool put in the game folder goes, and the game's own files that were set aside come back.")
                    });
                }
                _ => {}
            }
        },
        Box::new(move |shell: &mut Shell, ctx: &egui::Context| {
            frames += 1;
            // a state that needs the layout of a drawn frame first
            if frames == 3 {
                match state.as_str() {
                    "menu" => {
                        let view = shell.kit.views.get(&dlss5_ui::kit::Area::Content).map(|v| v.clip);
                        let c = shell.kit.find("route", Some(dlss5_ui::kit::Kind::Dropdown)).cloned();
                        if c.as_ref().zip(view).is_some_and(|(c, v)| !v.contains(c.rect.center())) {
                            shell.kit.press = Some("route".into());
                        } else if let Some(c) = c {
                            // a real click on it, as a person makes one
                            let p = c.rect.center();
                            let ev = |pressed| egui::Event::PointerButton { pos: p, button: egui::PointerButton::Primary, pressed, modifiers: Modifiers::NONE };
                            pending_events(ctx, vec![egui::Event::PointerMoved(p), ev(true), ev(false)]);
                        }
                    }
                    "hover" => {
                        if let Some(c) = shell.kit.find("search games", None).cloned() {
                            let p = c.rect.center();
                            let ev = |pressed| egui::Event::PointerButton { pos: p, button: egui::PointerButton::Primary, pressed, modifiers: Modifiers::NONE };
                            pending_events(ctx, vec![egui::Event::PointerMoved(p), ev(true), ev(false), egui::Event::PointerGone]);
                        }
                    }
                    "scrolled" => shell.scroll_to(px(600.0)),
                    _ => {}
                }
            }
            for e in shell.events.drain(..) {
                shell.status_text = format!("{e:?}");
            }
        }),
    );
    if let Err(e) = r {
        eprintln!("ui-preview: {e}");
        std::process::exit(1);
    }
}

fn pending_events(ctx: &egui::Context, events: Vec<egui::Event>) {
    dlss5_ui::app::inject(ctx, events);
}
