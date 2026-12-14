//! The port of core/ui/setpanel.py: the settings of one game, in place on
//! its page.
//!
//! Every row asks the controller whether it is shown for the route
//! (`shown_setting`) - the same rule Options is built with - so a setting is
//! on the page exactly when it does something. "auto" is drawn dim with what
//! it resolves to; only a setting the person changed is drawn in the accent.
//! Labels are the names the diagnosis and the docs use for these controls.
//!
//! Dropdowns show the controller's own value: when it is not on the list
//! the value itself is shown, never the first entry (#30 - a pre-selected
//! build bypassed every installer pin).

use dlss5_ctl_game::{pstr, truthy, GameControl, V};
use dlss5_i18n::{t, t_or};
use serde_json::json;

use crate::gamepage::D;
use crate::kit::{Drop, Link, Sld, Tog};
use crate::theme::{self as T, px, Rgb};

/// ("", "off") and the frame rates 'aim for' offers.
fn fps_choices() -> Vec<(V, String)> {
    let mut v = vec![(json!(""), "off".to_string())];
    for f in [30, 40, 45, 50, 60, 72, 90, 100, 120, 144, 165, 240] {
        v.push((json!(f.to_string()), format!("{f} fps")));
    }
    v
}

/// key, label, kind, tip - in English, as the diagnosis and the docs name
/// them; drawn through set.<key> / set.<key>.hint (t_or: a row without a key
/// keeps the English here). The group names draw through set.section.<group>.
type Row = (&'static str, &'static str, &'static str, &'static str);

pub const GROUPS: &[(&str, &[Row])] = &[
    ("setup", &[
        ("route", "route", "dd", "which way DLSS 5 gets into this game"),
        ("bits", "architecture", "dd", "this executable is protected and cannot be read - pick 64 or 32-bit"),
        ("exe", "target exe", "dd", "the executable the game really starts"),
        ("api", "graphics api", "dd", "what the game renders with - auto reads the executable"),
        ("opti_proxy", "loads as", "dd", "the name OptiScaler is loaded under; try another if nothing loads"),
        ("reshade_proxy", "reshade loads as", "dd", "the name ReShade is loaded under; try d3d11.dll if dxgi does nothing"),
        ("provider", "motion vectors", "dd", "where the feeder gets motion from"),
        ("renodx", "dlss5 add-on", "dd", "auto picks the newest build that works on this driver and route"),
        ("dlssnr", "nvngx_dlssnr", "dd", "the neural runtime - auto matches your card"),
        ("dlss", "nvngx_dlss", "dd", "the build that goes in where the game has none of its own beside the executable, or with 'keep the game's own nvngx_dlss' off"),
        ("dlssd", "ray reconstruction", "dd", "this game ships one; a swap is backed up and comes back on uninstall"),
        ("optibuild_row", "", "", ""),
        // 3.0 "use your own file": each its own row, on the routes that
        // install that component (installer.OWN_ROUTES)
        ("own_dlssnr", "your own nvngx_dlssnr.dll", "own", "a file you already have instead of the download"),
        ("own_optiscaler", "your own OptiScaler package", "own", "a .zip or .7z you already have"),
        ("own_reshade", "your own ReShade DLL", "own", "ReShade64.dll or ReShade32.dll you already have"),
        ("own_feeder", "your own DLSS5-Feeder add-on", "own", "an .addon64 or .addon32 you already have"),
    ]),
    ("picture", &[
        ("workres", "work area", "slider", ""),
        ("target_fps", "aim for", "dd", "after a session, 'did it work?' suggests the work area for this frame rate"),
        ("preset", "dlss preset", "dd", "the feeder path is always DLAA"),
        ("nr_preset", "model preset", "dd", "the rest of the model's dials are in OptiScaler's overlay"),
        ("nr_style", "style", "dd", ""),
        ("nr_passes", "model passes", "dd", "runs the model again on its own output; 2x costs about twice, 3x three times"),
        ("hdr", "hdr", "dd", ""),
        ("feeder", "feeder build", "dd", "pin a feeder build; the matching add-on is chosen for it"),
        ("opti_build", "optiscaler build", "dd", "the default takes the newest package on Dagherbou's release page; RTX 40 MFG is for RTX 40 cards only"),
        ("fps_cap", "frame cap", "dd", "OptiScaler holds the game at this frame rate; off leaves it to the game"),
        ("hud_untouched", "leave the HUD untouched", "toggle",
         "the neural pass runs before the game draws its HUD, so text and markers stay as the game drew them"),
    ]),
    ("look", &[
        ("highlight_protect", "protect highlights", "toggle", "keeps bright skies, lamps and fire from being flattened by the neural pass"),
        ("hp_strength", "how much", "dial", "how strongly bright areas are held back"),
        ("hp_threshold", "from brightness", "dial", "how bright a pixel must be before it is protected"),
        ("look_tone", "tone intensity", "dial", "how much the model changes light and colour"),
        ("look_skin", "character intensity", "dial", "how much the model changes faces and skin"),
        ("look_mask", "character mask", "dd", "finds characters and treats them on their own"),
    ]),
    ("foveated", &[
        ("fov_foveated", "full DLSS 5 in the centre only", "toggle", "off runs the neural pass over the whole frame, at its full cost"),
        ("fov_scale", "working scale", "dial", "the size the model works at, as a share of the frame"),
        ("fov_preset", "preset", "dd", "CheekyFoveatedDLSS's own model preset, 0-7"),
        ("fov_passes", "passes", "dd", "how many times the model runs on a frame"),
    ]),
    ("extras", &[
        ("keep_dlss", "keep the game's own nvngx_dlss", "toggle",
         "leave the DLSS file the game ships alone - the safe choice for anything played online"),
        ("fg", "frame generation  (FSR 3.1, 2x)", "toggle", "D3D12; turn the game's own frame generation off"),
        ("mfg", "multi-frame generation 3x/4x  (RTX 40)", "toggle",
         "dashdogy's MFG-Unlocker (v1.2.1) with the Ultimate ASI Loader - research software"),
        ("own_fg", "frame generation files", "dd",
         "RTX 30: dlssg_for_sm86; RTX 20/30: DLSS Enabler - downloaded by you; experimental, out again on uninstall"),
        // its own row: beside 'add your own...' it did not fit at common
        // window widths (gate 2.0.7), and it shows only with a set chosen
        ("own_fg_forget", "forget frame generation files", "action",
         "deletes the tool's copy of the chosen files, for every game; each game's next install or uninstall takes them out of that game's folder"),
        ("dxvk", "run through DXVK (Vulkan)", "toggle",
         "for games that close when ReShade loads inside them; DirectX 8 and 9 always go through DXVK"),
        ("feed_helper", "run DLSS in a helper process", "toggle",
         "64-bit games whose own process cannot start DLSS: the feeder hands its frames to host64\\dlss5-feed-host64.exe, which runs it"),
        ("vr", "VR headset (OpenXR layer)", "toggle", "registers ReShade's OpenXR layer: ReShade loads into the headset image; the DLSS 5 pass does not run there - the foveated route has its own headset support"),
        ("remix_swap", "swap the Remix runtime", "toggle",
         "only needed when this mod's runtime has no DLSS 5 pass; the mod's own comes back on uninstall"),
        ("gpu_pref", "use the NVIDIA card (Windows setting)", "toggle",
         "sets Windows' graphics setting to High performance for the game, so it does not draw on the other GPU; a choice you made there is kept, uninstall takes it out"),
        ("vr_headset", "headset mode (no proxy DLL)", "toggle", "ReShade goes in as its OpenXR layer only, with no DLL beside the game's exe"),
        ("probe", "in-game probe", "toggle", "a tab in ReShade's overlay that says whether frames and the feed ran; the benchmark needs it"),
        ("nr_off", "test without DLSS 5", "toggle", "everything goes in with the neural pass switched off: a crash then is not DLSS 5's"),
        ("overlay_key", "overlay key", "dd", "the key that opens the overlay in the game"),
        ("launch_args", "launch arguments", "args", "added when this tool starts the game"),
    ]),
];

/// A dropdown value as the kit compares it: Python's str(), with None as "".
pub fn vkey(v: &V) -> String {
    match v {
        V::Null => String::new(),
        V::Bool(b) => if *b { "True".into() } else { "False".into() },
        V::String(s) => s.clone(),
        o => pstr(o),
    }
}

fn shown(gc: &GameControl, key: &str) -> bool {
    let k = if key == "target_fps" { "workres" } else { key };
    gc.shown_setting(k).unwrap_or(false)
}

fn value(d: &mut D, key: &str) -> String {
    let gc = &d.st.game;
    let Some(g) = gc.game.as_ref() else { return String::new() };
    match key {
        "route" => gc.route.clone(),
        "exe" => g.exe.clone().unwrap_or_default(),
        "bits" => {
            let b = g.bitness.to_int().ok().and_then(|i| i.to_i64());
            match b {
                Some(32) | Some(64) => b.unwrap().to_string(),
                _ => String::new(),
            }
        }
        "api" => {
            let o = gc.core.call("games.api_override", vec![json!(g.folder)]).unwrap_or(V::Null);
            if truthy(&o) { vkey(&o) } else { String::new() }
        }
        "overlay_key" => gc.overlay_key().unwrap_or_default(),
        "target_fps" => if truthy(&gc.target_fps) { vkey(&gc.target_fps) } else { String::new() },
        k => gc.settings.get(k).map(vkey).unwrap_or_default(),
    }
}

fn auto_hint(gc: &GameControl, key: &str, value: &str) -> String {
    if key == "bits" {
        return String::new();
    }
    if value == "auto" || value.is_empty() || (key == "overlay_key" && value.contains("default")) {
        let said = gc.auto_says(key);
        return if said.is_empty() { t!("set.auto") } else { t!("set.auto_said", value = said) };
    }
    String::new()
}

fn work_hint(route: &str, v: i64) -> String {
    if route == "optiscaler" {
        let cost = T::round_half_even((v * v) as f64 / 100.0) as i64;
        if v == 100 {
            return "100%  \u{b7}  full size, about half your fps".into();
        }
        return format!("{v}%  \u{b7}  about {cost}% of the full-size cost");
    }
    if v == 100 {
        return "100%  \u{b7}  full quality".into();
    }
    format!("{v}%  \u{b7}  {}", if v >= 80 { t!("set.workres.faster") } else { t!("set.workres.softer") })
}

/// Draw the panel; returns the y under it and whether 'close' was pressed.
pub fn draw(d: &mut D, x0: f32, y: f32, w: f32, accent: Rgb) -> (f32, bool) {
    let mut y = y;
    let mut close = false;
    let title = t!("title.settings");
    d.kit.text(x0, y + px(18.0), &title, T::TEXT, 14.0, true, "w", None);
    // measured: the title is longer than "settings" in most languages
    let sub_x = x0 + px(120.0).max(T::width(&title, T::mono(14.0, true)) + px(20.0));
    d.kit.text(sub_x, y + px(19.0), &t!("set.subtitle"), T::DIM, 9.0, false, "w", None);
    let (h, _) = d.kit.link(x0 + w, y + px(18.0), &t!("btn.close"), Link { glyph: Some("close"), colour: T::MUTED, anchor_e: true, ..Default::default() });
    if h.clicked {
        close = true;
    }
    y += px(56.0);
    let cols: usize = if w >= px(1060.0) { 3 } else if w >= px(680.0) { 2 } else { 1 };
    let gap = px(32.0);
    let colw = (w - gap * (cols as f32 - 1.0)) / cols as f32;
    for (group, rows) in GROUPS {
        let visible: Vec<&Row> = rows.iter().filter(|r| !r.2.is_empty() && shown(&d.st.game, r.0)).collect();
        if visible.is_empty() {
            continue;
        }
        let gname = t_or(&format!("set.section.{group}"), group, &[]);
        d.kit.text(x0, y, &gname, T::DIM, 9.0, false, "w", None);
        let mut line_end = x0 + w;
        if d.st.game.group_changed(group).unwrap_or(false) {
            // only a group with something changed in it can go back
            let rl = t!("set.reset_group");
            let rtip = t!("set.reset_group.hint");
            let (h, _) = d.kit.link(x0 + w, y, &rl, Link { glyph: Some("refresh"), colour: T::MUTED, anchor_e: true, size: 8.0, tip: &rtip, ..Default::default() });
            if h.clicked {
                let g_ = group.to_string();
                d.rt.game(move |g, v| g.reset_group(v, &g_));
            }
            line_end = x0 + w - T::width(&rl, T::mono(8.0, false)) - px(40.0);
        }
        d.kit.line(x0 + T::width(&gname, T::mono(9.0, false)) + px(12.0), y, line_end, y, T::LINE);
        y += px(26.0);
        let mut col = 0usize;
        let mut row_y = y;
        let mut row_h: f32 = 0.0;
        for (key, label, kind, tip) in visible {
            let span = if *kind == "slider" { cols } else { 1 };
            if col + span > cols {
                row_y += row_h;
                col = 0;
                row_h = 0.0;
            }
            let cx = x0 + col as f32 * (colw + gap);
            let cw = colw * span as f32 + gap * (span as f32 - 1.0);
            let label = t_or(&format!("set.{key}"), label, &[]);
            let tip = if tip.is_empty() { String::new() } else { t_or(&format!("set.{key}.hint"), tip, &[]) };
            let used = control(d, key, &label, kind, &tip, cx, row_y, cw, accent);
            row_h = row_h.max(used);
            col += span;
            if col >= cols {
                row_y += row_h;
                col = 0;
                row_h = 0.0;
            }
        }
        y = row_y + row_h + px(14.0);
    }
    let y = cards(d, x0, y, w);
    (profile_and_actions(d, x0, y, w, accent), close)
}

/// The PC's graphics cards, read-only: name, memory, architecture; with
/// two or more, why NR cannot run on the second one.
fn cards(d: &mut D, x0: f32, y: f32, w: f32) -> f32 {
    let Some((rows, why)) = d.st.game.adapters_view() else { return y };
    let mut y = y;
    let gname = t!("set.section.cards");
    d.kit.text(x0, y, &gname, T::DIM, 9.0, false, "w", None);
    d.kit.line(x0 + T::width(&gname, T::mono(9.0, false)) + px(12.0), y, x0 + w, y, T::LINE);
    y += px(26.0);
    for (name, mem, arch) in rows {
        let line = [name, mem, arch].into_iter().filter(|x| !x.is_empty()).collect::<Vec<_>>().join("  \u{b7}  ");
        d.kit.text(x0, y, &T::fit(&line, T::mono(10.0, false), w), T::TEXT, 10.0, false, "w", None);
        y += px(24.0);
    }
    if !why.is_empty() {
        let r = d.kit.text(x0, y, &why, T::MUTED, 9.0, false, "nw", Some(w));
        y = r.max.y + px(8.0);
    }
    y + px(14.0)
}

#[allow(clippy::too_many_arguments)]
fn control(d: &mut D, key: &'static str, label: &str, kind: &str, tip: &str, x: f32, y: f32, w: f32, accent: Rgb) -> f32 {
    let busy = d.st.game.busy;
    let changed = if key == "target_fps" { truthy(&d.st.game.target_fps) } else { d.st.game.changed(key).unwrap_or(false) };
    match kind {
        "dd" => {
            let mut options = if key == "target_fps" { fps_choices() } else { d.st.game.choices(key).unwrap_or_default() };
            if key == "renodx" && !truthy(&d.st.game.catalog) {
                options = vec![(json!("auto"), "auto".to_string())];
            }
            // the values stay the controller's English ids; only "auto" is drawn translated
            for o in options.iter_mut() {
                if o.1 == "auto" {
                    o.1 = t!("set.auto");
                }
            }
            let val = value(d, key);
            let hint = auto_hint(&d.st.game, key, &val);
            let shown_opts: Vec<(String, String)> = options.iter().map(|(v, l)| (vkey(v), l.clone())).collect();
            let a = d.kit.dropdown(x, y, w, &val, &shown_opts, Drop {
                label: Some(label), enabled: !busy, changed, accent, tip, auto_hint: &hint, key: Some(key),
            });
            if let Some(p) = a.picked {
                if let Some((v, _)) = options.iter().find(|(v, _)| vkey(v) == p) {
                    let v = v.clone();
                    d.rt.game(move |g, view| match key {
                        "api" => g.set_api(view, &vkey(&v)),
                        "bits" => g.set_bitness(view, if truthy(&v) { v } else { V::Null }),
                        "exe" => g.set_exe(view, &vkey(&v)),
                        _ => g.set_setting(view, key, v),
                    });
                }
            }
            if key == "renodx" {
                let (h, _) = d.kit.link(x + w, y, "use my file", Link { glyph: Some("file"), colour: T::DIM, anchor_e: true, size: 8.0, ..Default::default() });
                if h.clicked {
                    d.rt.game(|g, v| g.pick_renodx(v));
                }
            }
            if key == "own_fg" {
                let (h, _) = d.kit.link(x + w, y, &t!("btn.add_own"), Link { glyph: Some("file"), colour: T::DIM, anchor_e: true, size: 8.0, ..Default::default() });
                if h.clicked {
                    d.rt.game(|g, v| g.pick_own_fg(v));
                }
            }
            let note = d.st.game.option_note(key);
            if !note.is_empty() {
                d.kit.text(x, y + px(68.0), &T::fit(&note, T::mono(8.0, false), w), T::MUTED, 8.0, false, "w", None);
                return px(92.0);
            }
            px(74.0)
        }
        "dial" => {
            let (lo, hi, mid) = dlss5_ctl_game::v30::look_dial(key).unwrap_or((0, 100, 50));
            let raw = d.st.game.settings.get(key).cloned().unwrap_or(json!(-1));
            let v = match raw.as_i64() {
                Some(x) if raw.is_i64() && (lo..=hi).contains(&x) => x,
                _ => -1,
            };
            d.kit.text(x, y, label, T::DIM, 9.0, false, "w", None);
            let a = d.kit.slider(x + px(10.0), y + px(34.0), w - px(20.0), if v >= 0 { v } else { mid }, lo, hi, 5, Sld { enabled: !busy, accent, key: Some(key) });
            let mut shown_v = v;
            if let Some((nv, done)) = a.changed {
                shown_v = nv;
                if done {
                    d.rt.game(move |g, view| g.set_setting(view, key, json!(nv)));
                }
            }
            // NrWorkingScale is written as a fraction with two decimals
            let hint = if shown_v < 0 {
                t!("set.auto")
            } else if key == "fov_scale" {
                format!("{:.2}", shown_v as f64 / 100.0)
            } else {
                format!("{shown_v}%")
            };
            d.kit.text(x + w, y, &hint, if shown_v >= 0 { accent } else { T::MUTED }, 9.0, false, "e", None);
            px(66.0)
        }
        "args" => {
            let value = d.st.game.launch_args();
            d.kit.text(x, y, label, T::DIM, 9.0, false, "w", None);
            let shown_v = if value.is_empty() { t!("set.launch_args.none") } else { value.clone() };
            d.kit.text(x, y + px(26.0), &T::fit(&shown_v, T::mono(10.0, false), w - px(90.0)), if value.is_empty() { T::MUTED } else { T::TEXT }, 10.0, false, "w", None);
            let (h, _) = d.kit.link(x + w, y + px(26.0), &t!("btn.edit"), Link { glyph: Some("gear"), colour: T::MUTED, anchor_e: true, size: 9.0, tip, ..Default::default() });
            if h.clicked {
                d.rt.game(|g, v| {
                    g.edit_launch_args(v);
                    Ok(())
                });
            }
            // the same arguments for a launcher this tool does not start
            let mut lx = x;
            for (i, label_) in [t!("btn.add_to_steam"), t!("btn.copy_line"), t!("btn.copy_playnite")].iter().enumerate() {
                let (h, lw) = d.kit.link(lx, y + px(54.0), label_, Link { colour: T::MUTED, size: 9.0, ..Default::default() });
                if h.clicked {
                    match i {
                        0 => d.rt.game(|g, v| {
                            g.steam_shortcut(v);
                            Ok(())
                        }),
                        1 => d.rt.game(|g, v| {
                            g.copy_launch(v, "line");
                            Ok(())
                        }),
                        _ => d.rt.game(|g, v| {
                            g.copy_launch(v, "playnite");
                            Ok(())
                        }),
                    }
                }
                lx += lw + px(26.0);
            }
            px(80.0)
        }
        "own" => {
            let value = d.st.game.own_value(key);
            d.kit.text(x, y, label, T::DIM, 9.0, false, "w", None);
            let mut room = w;
            let mut rx = x + w;
            let mut links: Vec<(String, &str, bool)> = vec![(t!("btn.choose"), "file", true)];
            if !value.is_empty() {
                links.push((t!("btn.clear"), "close", false));
            }
            for (lab, gl, choose) in links.iter().rev() {
                let (h, _) = d.kit.link(rx, y + px(26.0), lab, Link {
                    glyph: Some(gl), colour: if busy { T::DIM } else { T::MUTED }, anchor_e: true, size: 9.0, tip, ..Default::default()
                });
                if h.clicked && !busy {
                    if *choose {
                        d.rt.game(move |g, v| g.pick_own(v, key));
                    } else {
                        d.rt.game(move |g, v| {
                            g.clear_own(v, key);
                            Ok(())
                        });
                    }
                }
                let used = T::width(lab, T::mono(9.0, false)) + px(48.0);
                rx -= used;
                room -= used;
            }
            let shown_v = if value.is_empty() { t!("set.own.none") } else { value.clone() };
            d.kit.text(x, y + px(26.0), &T::fit(&shown_v, T::mono(10.0, false), room.max(px(40.0))), if value.is_empty() { T::MUTED } else { accent }, 10.0, false, "w", None);
            px(58.0)
        }
        "action" => {
            let (h, _) = d.kit.link(x, y + px(14.0), label, Link {
                glyph: Some("trash"), colour: if busy { T::DIM } else { T::MUTED }, size: 9.0, tip, ..Default::default()
            });
            if h.clicked && key == "own_fg_forget" {
                // a.busy is read when the click lands, as the lambda did
                d.rt.game(|g, v| if g.busy { Ok(()) } else { g.forget_own_fg(v) });
            }
            px(46.0)
        }
        "toggle" => {
            let on = d.st.game.settings.get(key).map(truthy).unwrap_or(false);
            let t = d.kit.toggle(x, y + px(14.0), label, on, Tog { enabled: !busy, accent, tip, width: Some(w), key: Some(key) });
            if let Some(nv) = t.flipped {
                d.rt.game(move |g, v| g.set_setting(v, key, json!(nv)));
            }
            px(46.0).max(t.bottom - y + px(16.0))
        }
        "slider" => {
            let route = d.st.game.route.clone();
            let (lo, hi, step) = if route == "optiscaler" {
                (NR_SCALE_MIN, NR_SCALE_MAX, 5)
            } else {
                (50, 100, 5)
            };
            let v = d.st.game.settings.get("workres").map(|x| x.as_i64().or_else(|| x.as_f64().map(|f| f as i64)).unwrap_or(100)).unwrap_or(100);
            d.kit.text(x, y, label, T::DIM, 9.0, false, "w", None);
            let a = d.kit.slider(x + px(10.0), y + px(34.0), w - px(20.0), v, lo, hi, step, Sld { enabled: !busy, accent, key: Some("workres") });
            let mut shown_v = v;
            if let Some((nv, done)) = a.changed {
                shown_v = nv;
                if done {
                    d.rt.game(move |g, view| g.set_setting(view, "workres", json!(nv)));
                } else {
                    d.st.game.settings.insert("workres".into(), json!(nv));
                }
            }
            d.kit.text(x + w, y, &work_hint(&route, shown_v), T::MUTED, 9.0, false, "e", None);
            px(66.0)
        }
        _ => 0.0,
    }
}

/// optiscaler.NR_SCALE_MIN / NR_SCALE_MAX (dlss5-optiscaler is not a
/// dependency of this crate; the values are core/optiscaler.py's).
const NR_SCALE_MIN: i64 = 25;
const NR_SCALE_MAX: i64 = 100;

fn profile_and_actions(d: &mut D, x0: f32, y: f32, w: f32, accent: Rgb) -> f32 {
    let mut y = y;
    let f9 = T::mono(9.0, false);
    let pname = t!("set.profile");
    d.kit.text(x0, y, &pname, T::DIM, 9.0, false, "w", None);
    d.kit.line(x0 + T::width(&pname, f9) + px(12.0), y, x0 + w, y, T::LINE);
    y += px(26.0);
    let dw = px(320.0).min(w);
    let names = d.st.game.profile_names();
    // "(none)" is the stored value; only its display is translated
    let opts: Vec<(String, String)> = names.iter().map(|n| (n.clone(), if n == "(none)" { t!("set.profile.none") } else { n.clone() })).collect();
    let cur = d.st.game.profile.clone();
    let ptip = t!("set.profile.hint");
    let a = d.kit.dropdown(x0, y, dw, &cur, &opts, Drop {
        changed: cur != "(none)", accent, tip: &ptip, key: Some("profile"), ..Default::default()
    });
    if let Some(p) = a.picked {
        d.rt.game(move |g, v| g.load_profile(v, &p));
    }
    let (mut lx, mut ly) = (x0 + dw + px(20.0), y + px(19.0));
    if lx + px(260.0) > x0 + w {
        // no room beside the dropdown: the two links go under it
        lx = x0;
        ly = y + px(62.0);
        y += px(36.0);
    }
    let (h, wid) = d.kit.link(lx, ly, "save as...", Link { glyph: Some("save"), colour: T::MUTED, ..Default::default() });
    if h.clicked {
        d.rt.game(|g, v| g.save_profile(v));
    }
    lx += wid + px(26.0);
    let (h, _) = d.kit.link(lx, ly, &t!("btn.delete"), Link { glyph: Some("trash"), colour: T::MUTED, ..Default::default() });
    if h.clicked {
        d.rt.game(|g, v| g.delete_profile(v));
    }
    y += px(62.0);
    d.kit.line(x0, y, x0 + w, y, T::LINE);
    y += px(26.0);
    // uninstall is on the page itself (gamepage features), a few rows above
    // this panel: two of the same link is one too many (#259)
    let right = x0 + w;
    let mut x = x0;
    for (label, glyph, act) in [
        (t!("btn.what_will_happen"), "info", 0u8),
        (t!("btn.check_versions"), "update", 1),
        (t!("btn.before_after"), "compare", 2),
        (t!("btn.open_folder"), "folder", 3),
        (t!("btn.reset_auto"), "refresh", 4),
    ] {
        let label = label.as_str();
        let wid = T::width(label, f9) + px(22.0);
        if x + wid > right && x > x0 {
            // no room left on this row: the rest go on the next one
            y += px(36.0);
            x = x0;
        }
        let (h, wid) = d.kit.link(x, y, label, Link { glyph: Some(glyph), colour: T::MUTED, ..Default::default() });
        if h.clicked {
            match act {
                0 => d.rt.game(|g, v| g.preview(v)),
                1 => d.rt.game(|g, v| g.check_versions(v)),
                2 => d.rt.game(|g, v| {
                    g.compare(v);
                    Ok(())
                }),
                3 => d.rt.game(|g, v| g.open_folder(v)),
                _ => d.rt.game(|g, v| g.reset_settings(v)),
            }
        }
        x += wid + px(30.0);
    }
    y + px(40.0)
}
