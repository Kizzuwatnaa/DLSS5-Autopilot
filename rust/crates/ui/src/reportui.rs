//! The two questions a bug report cannot be read without (core/reportui.py).
//!
//! The report button already fills in the machine, the route, the folder and
//! every log. What it cannot fill in is what the person saw - and that is the
//! half that decides which of the buckets a report lands in. So they are
//! asked here, in the tool, before the browser opens. Two questions, both
//! required, and the button stays dim until they are answered.
//!
//! Python's modal Toplevel is an in-window card over a dim here, like the
//! shell's dialog. `ask` runs on the controller thread and blocks it until
//! the person answers (a slot + a channel, as shell::Handle::ask does) while
//! the UI thread draws the card in `draw`. Esc and a click on the dim cancel;
//! ctrl+1..3 pick a row; ctrl+enter opens the report (Enter does too when
//! the caret is not in the text box).

use std::sync::mpsc::{channel, Sender};
use std::sync::{Arc, Mutex, OnceLock};
use std::thread::ThreadId;

use eframe::egui::{self, Color32, CursorIcon, Id, Key, Modifiers, Order, Pos2, Rect, Sense, Stroke, UiBuilder, Vec2};
use serde_json::{json, Value};

use crate::kit::{Area, Btn, BtnKind, Kind, Kit, Layer, LayerKind, View};
use crate::rt::Shared;
use crate::shell::Shell;
use crate::theme::{self as T, px};

/// (value written into the report, what the person reads)
pub const STARTED: [(&str, &str); 3] = [
    ("it started and ran", "it started and ran"),
    ("it started, then closed itself", "it started, then closed itself"),
    ("it never started", "it never started"),
];
pub const MIN_WORDS: usize = 3;
const LAYER: &str = "reportui";

struct Ask {
    name: String,
    started: String,
    text: String,
    reply: Sender<Option<Value>>,
    first: bool,
    /// the kit layer was pushed: its going away means cancel
    layer_seen: bool,
    /// the questions' height as last drawn (the card is placed before it is measured)
    body_h: f32,
    /// how far the questions are scrolled, where the card is taller than the window
    scroll: f32,
}

static SLOT: Mutex<Option<Ask>> = Mutex::new(None);
static UI_THREAD: OnceLock<ThreadId> = OnceLock::new();

fn slot() -> std::sync::MutexGuard<'static, Option<Ask>> {
    SLOT.lock().unwrap_or_else(|e| e.into_inner())
}

/// Show the questions and return the answers ({"started", "happened"}), or
/// None if they were cancelled. Controller thread only: it blocks until the
/// person answers. Asked from the UI thread it would wait for itself, so it
/// is refused (logged, answered as cancel).
pub fn ask(sh: &Arc<Shared>, name: &str) -> Option<Value> {
    if UI_THREAD.get() == Some(&std::thread::current().id()) {
        crate::rt_log("reportui.ask on the UI thread refused: it would wait for itself");
        return None;
    }
    if sh.auto_answer.lock().map(|a| a.is_some()).unwrap_or(false) {
        return None; // a test or capture: nobody is there to type
    }
    let (tx, rx) = channel();
    {
        let mut s = slot();
        if let Some(old) = s.take() {
            let _ = old.reply.send(None);
        }
        *s = Some(Ask { name: name.to_string(), started: String::new(), text: String::new(), reply: tx, first: true, layer_seen: false, body_h: 0.0, scroll: 0.0 });
    }
    sh.ctx.request_repaint();
    // the window closing (closing()) is an answer too
    rx.recv().unwrap_or(None)
}

/// The window is closing: a question on screen is answered as cancelled,
/// so the controller thread waiting on it does not hang.
pub fn closing() {
    if let Some(a) = slot().take() {
        let _ = a.reply.send(None);
    }
}

pub fn is_open() -> bool {
    slot().is_some()
}

/// Python's _typed: the text box, stripped.
fn typed(text: &str) -> &str {
    text.trim()
}

pub fn ready(started: &str, text: &str) -> bool {
    !started.is_empty() && typed(text).split_whitespace().count() >= MIN_WORDS
}

pub fn hint(started: &str, text: &str) -> &'static str {
    if started.is_empty() {
        "pick one above"
    } else if !ready(started, text) {
        "a few words about what happened"
    } else {
        "ctrl+enter opens it"
    }
}

pub fn answers(started: &str, text: &str) -> Value {
    json!({"started": started, "happened": typed(text)})
}

/// Every frame, after the shell drew (winapp's `after` hook). Nothing when
/// no question is up.
pub fn draw(shell: &mut Shell, ctx: &egui::Context) {
    let _ = UI_THREAD.set(std::thread::current().id());
    let mut g = slot();
    let Some(a) = g.as_mut() else {
        shell.kit.remove(LAYER);
        return;
    };
    let full = ctx.content_rect();
    if a.layer_seen && !shell.kit.is_open(LAYER) {
        // the shell's Esc (it sees the frame's input first) closed the top
        // layer, which was this card's: that is cancel
        if let Some(a) = g.take() {
            let _ = a.reply.send(None);
        }
        ctx.request_repaint();
        return;
    }
    if shell.kit.is_open(LAYER) {
        shell.kit.set_rect(LAYER, full);
    } else {
        shell.kit.push(Layer { tag: LAYER.into(), opener: None, modal: true, kind: LayerKind::Panel, rect: full, area: Area::Overlay });
    }
    a.layer_seen = true;
    // None: still asking; Some(None): cancelled; Some(Some(v)): answered
    let mut done: Option<Option<Value>> = None;
    // keys first, before the text box can take them
    let (picks, ctrl_enter) = ctx.input_mut(|i| {
        let mut picks = None;
        for (n, k) in [Key::Num1, Key::Num2, Key::Num3].into_iter().enumerate() {
            if i.consume_key(Modifiers::CTRL, k) {
                picks = Some(n);
            }
        }
        let ce = i.consume_key(Modifiers::CTRL, Key::Enter);
        (picks, ce)
    });
    if let Some(n) = picks {
        a.started = STARTED[n].0.to_string();
    }
    if ctrl_enter && ready(&a.started, &a.text) {
        done = Some(Some(answers(&a.started, &a.text)));
    }

    let (rw, rh) = (full.width(), full.height());
    let w = px(520.0).min(rw);
    let pad = px(28.0);
    let bh = px(40.0);
    let foot = bh + pad;
    let body_h = if a.body_h > 0.0 { a.body_h } else { px(460.0) };
    // The whole card when the window has the room. Where it has not (350%
    // on a 1080p screen), the questions scroll and the buttons stay put at
    // the bottom of the card: a button below the window cannot be pressed.
    let h = (body_h + foot).min((rh - px(16.0)).max(foot + px(40.0)));
    let view_h = h - foot;
    let room = (body_h - view_h).max(0.0);
    // over the window, a third of the way down, never off it
    let cx = full.min.x + ((rw - w) / 2.0).floor().max(0.0);
    let cy = full.min.y + ((rh - h) / 3.0).floor().max(0.0);
    let card = Rect::from_min_size(Pos2::new(cx, cy), Vec2::new(w, h));
    let (wheel, at) = ctx.input(|i| {
        let mut d = 0.0f32;
        for e in &i.events {
            if let egui::Event::MouseWheel { unit, delta, .. } = e {
                d += match unit {
                    egui::MouseWheelUnit::Line => delta.y * px(90.0),
                    egui::MouseWheelUnit::Page => delta.y * 3.0 * px(90.0),
                    egui::MouseWheelUnit::Point => delta.y,
                };
            }
        }
        (d, i.pointer.hover_pos())
    });
    if wheel != 0.0 && at.is_some_and(|p| card.contains(p)) {
        a.scroll -= wheel;
    }
    a.scroll = a.scroll.clamp(0.0, room).round();
    let edit_id = Id::unique("reportui-text");
    let in_box = ctx.memory(|m| m.has_focus(edit_id));
    let plain_enter = !in_box && ctx.input(|i| i.key_pressed(Key::Enter));
    let mut measured = body_h;
    egui::Area::new(Id::unique("reportui-area")).order(Order::Foreground).fixed_pos(full.min).show(ctx, |ui| {
        ui.set_min_size(full.size());
        ui.set_clip_rect(full);
        ui.painter().rect_filled(full, 0.0, Color32::from_rgba_unmultiplied(0, 0, 0, 140));
        let scrim = ui.interact(full, Id::unique("reportui-scrim"), Sense::click());
        let _card = ui.interact(card, Id::unique("reportui-card"), Sense::click());
        ui.painter().rect_filled(card, 0.0, T::BG.c());
        ui.painter().rect_stroke(card.shrink(0.5), 0.0, Stroke::new(1.0, T::LINE.c()), egui::StrokeKind::Middle);
        // the questions: clipped to the part above the buttons, so a row
        // scrolled under them can neither show nor take a click
        let body = Rect::from_min_size(card.min, Vec2::new(w, view_h));
        {
            let mut bui = ui.new_child(UiBuilder::new().max_rect(body).layer_id(ui.layer_id()));
            bui.set_clip_rect(body);
            let mut k = Kit::new(&mut bui, &mut shell.kit, Area::Overlay, View { clip: body, origin: card.min - Vec2::new(0.0, a.scroll) });
            measured = draw_body(a, &mut k, w, edit_id);
        }
        if room > 0.0 {
            // where the questions go on: a thin thumb on the card's right edge
            let t = (view_h / body_h * view_h).max(px(24.0));
            let y0 = card.min.y + (a.scroll / room) * (view_h - t);
            ui.painter().rect_filled(Rect::from_min_size(Pos2::new(card.max.x - px(4.0), y0), Vec2::new(px(3.0), t)), 0.0, T::LINE.c());
        }
        let mut k = Kit::new(ui, &mut shell.kit, Area::Overlay, View { clip: card, origin: Pos2::new(card.min.x, card.max.y - foot) });
        let said = draw_buttons(a, &mut k, w);
        if done.is_none() {
            done = said;
        }
        if done.is_none() && scrim.clicked() && !card.contains(scrim.interact_pointer_pos().unwrap_or(card.center())) {
            done = Some(None);
        }
    });
    if done.is_none() && plain_enter && ready(&a.started, &a.text) {
        done = Some(Some(answers(&a.started, &a.text)));
    }
    if (measured - a.body_h).abs() > 0.5 {
        a.body_h = measured;
        ctx.request_repaint();
    }
    if let Some(v) = done {
        if let Some(a) = g.take() {
            let _ = a.reply.send(v);
        }
        shell.kit.remove(LAYER);
        ctx.request_repaint();
    }
}

/// The questions (Python's __init__ layout down to the hint); the height
/// they take, which is where Python put the buttons.
fn draw_body(a: &mut Ask, k: &mut Kit, width: f32, edit_id: Id) -> f32 {
    let pad = px(28.0);
    let inner = width - 2.0 * pad;
    let mut y = pad;
    let t = k.text(pad, y, "two questions, then the report opens", T::TEXT, 13.0, true, "nw", None);
    let t = k.text(pad, t.max.y + px(6.0), "the card, driver, route, files and logs are filled in for you.", T::MUTED, 9.0, false, "nw", Some(inner));
    y = t.max.y + px(22.0);
    let who = if a.name.is_empty() { "the game" } else { a.name.as_str() };
    let t = k.text(pad, y, &format!("did {who} start?"), T::TEXT, 10.0, false, "nw", Some(inner));
    y = t.max.y + px(10.0);
    let rh = px(36.0);
    let mut refocus = false;
    for (n, (value, label)) in STARTED.iter().enumerate() {
        let on = a.started == *value;
        let rect = crate::kit::tk_rect(pad, y, pad + inner, y + rh);
        let id = k.id_for(Kind::Item, label, Some(&format!("rep-pick-{n}")));
        let hit = k.hit(id, rect, true, false, CursorIcon::PointingHand);
        shown(k, id, Kind::Item, label, rect);
        k.rect(pad, y, pad + inner, y + rh, Some(if on || hit.hovered { T::SURF2 } else { T::SURF }), None);
        if on {
            k.rect(pad, y, pad + px(3.0), y + rh, Some(T::AMBER), None);
        }
        let r = px(6.0);
        let (dx, dy) = (pad + px(22.0), y + rh / 2.0);
        let centre = k.view.to_screen(dx, dy);
        if on {
            k.painter().circle_filled(centre, r, T::AMBER.c());
        }
        k.painter().circle_stroke(centre, r, Stroke::new(px(2.0).max(1.0), if on { T::AMBER.c() } else { T::LINE.c() }));
        k.text(pad + px(40.0), dy, label, if on { T::TEXT } else { T::MUTED }, 10.0, false, "w", None);
        // the text box has the focus, so the rows answer to ctrl+1..3
        k.text(pad + inner - px(14.0), dy, &format!("ctrl+{}", n + 1), T::DIM, 8.0, false, "e", None);
        if hit.clicked {
            a.started = value.to_string();
            // the text box keeps the keyboard, as Tk's did under a canvas
            // click (asked for after the box drew: a click elsewhere makes
            // the box give the keyboard up while it draws)
            refocus = true;
        }
        y += rh + px(4.0);
    }
    let t = k.text(pad, y + px(14.0), "what happened?", T::TEXT, 10.0, false, "nw", None);
    let t = k.text(pad, t.max.y + px(4.0), "a sentence is enough: what you saw, and what you expected instead.", T::DIM, 9.0, false, "nw", Some(inner));
    y = t.max.y + px(8.0);
    let font = T::mono(10.0, false);
    let line = crate::fonts::tk_px(font).linespace;
    let th = line * 5.0 + px(20.0);
    let ctx = k.ctx();
    let focused = ctx.memory(|m| m.has_focus(edit_id));
    k.rect(pad, y, pad + inner, y + th, Some(T::SURF), if focused { Some(T::LINE) } else { None });
    let box_id = k.id_for(Kind::Field, "what happened?", Some("rep-text"));
    let box_hit = k.hit(box_id, crate::kit::tk_rect(pad, y, pad + inner, y + th), true, false, CursorIcon::Text);
    shown(k, box_id, Kind::Field, "what happened?", crate::kit::tk_rect(pad, y, pad + inner, y + th));
    refocus |= box_hit.clicked || a.first;
    a.first = false;
    {
        let (ex, ey) = (pad + px(12.0), y + px(10.0));
        let (ew, eh) = (inner - px(24.0), th - px(20.0));
        let er = Rect::from_min_size(k.view.to_screen(ex, ey), Vec2::new(ew, eh));
        let layer = k.ui.layer_id();
        let clip = er.intersect(k.view.clip);
        let mut child = k.ui.new_child(UiBuilder::new().max_rect(er).layer_id(layer));
        child.set_clip_rect(clip);
        {
            let v = child.visuals_mut();
            v.text_cursor.stroke.color = T::AMBER.c();
            v.selection.bg_fill = T::AMBER.c();
            v.selection.stroke.color = T::BG.c();
        }
        let mut layouter = |ui: &egui::Ui, buf: &dyn egui::TextBuffer, wrap: f32| crate::fonts::galley(ui.ctx(), buf.as_str(), font, T::TEXT.c(), Some(wrap));
        egui::ScrollArea::vertical().id_salt("reportui-scroll").max_height(eh).auto_shrink([false, false]).show(&mut child, |ui| {
            egui::TextEdit::multiline(&mut a.text)
                .id(edit_id)
                .frame(egui::Frame::NONE)
                .margin(Vec2::ZERO)
                .font(crate::fonts::font_id(font))
                .text_color(T::TEXT.c())
                .desired_width(ew - px(12.0))
                .min_size(Vec2::new(ew - px(12.0), eh))
                .layouter(&mut layouter)
                .show(ui);
        });
    }
    if refocus {
        ctx.memory_mut(|m| m.request_focus(edit_id));
    }
    k.text(pad, y + th + px(14.0), hint(&a.started, &a.text), T::DIM, 9.0, false, "w", None);
    y + th + px(34.0)
}

/// A control in the registry only as far as it shows: a row scrolled under
/// the buttons is neither found nor pressed by its old place.
fn shown(k: &mut Kit, id: Id, kind: Kind, label: &str, rect: Rect) {
    let r = rect.intersect(k.visible());
    if r.width() > 0.0 && r.height() > 0.0 {
        k.register(id, kind, label, r, true);
    }
}

/// The two buttons, in their own strip at the card's bottom (y 0 is the
/// top of the strip, where Python's `y` was). The answer when one said it.
fn draw_buttons(a: &mut Ask, k: &mut Kit, width: f32) -> Option<Option<Value>> {
    let mut done = None;
    let pad = px(28.0);
    let inner = width - 2.0 * pad;
    let bh = px(40.0);
    let ok = ready(&a.started, &a.text);
    let (go_label, cancel_label) = ("open the report", "cancel");
    let go_w = T::width(go_label, T::mono(10.0, true)) + px(44.0);
    let cancel_w = T::width(cancel_label, T::mono(10.0, false)) + px(44.0);
    let gx = pad + inner - go_w;
    if k.button(gx, 0.0, go_w, go_label, Btn { kind: BtnKind::Primary, accent: T::AMBER, h: Some(bh), enabled: ok, size: 10.0, key: Some("rep-go"), ..Default::default() }).clicked && ok {
        done = Some(Some(answers(&a.started, &a.text)));
    }
    if k.button(gx - cancel_w - px(10.0), 0.0, cancel_w, cancel_label, Btn { h: Some(bh), size: 10.0, key: Some("rep-cancel"), ..Default::default() }).clicked {
        done = Some(None);
    }
    done
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn readiness_and_hint() {
        assert_eq!(hint("", "a b c"), "pick one above");
        assert_eq!(hint(STARTED[0].0, "  two words\n"), "a few words about what happened");
        assert!(ready(STARTED[2].0, " it  crashed\nat once "));
        assert_eq!(hint(STARTED[2].0, "it crashed at once"), "ctrl+enter opens it");
        assert_eq!(answers(STARTED[1].0, "  black screen then exit \n"), json!({"started": "it started, then closed itself", "happened": "black screen then exit"}));
    }
}
