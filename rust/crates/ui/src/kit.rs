//! The window's building blocks and the rule that keeps them easy: whatever
//! is open closes first (core/ui/kit.py).
//!
//! Every control has its own hover state and hand cursor. Nothing looks
//! clickable that is not, and nothing clickable looks like plain text.
//!
//! Layers - a menu, a panel, a drawer, a toast - sit on a stack. A press
//! outside the top one closes it and goes no further; a click on navigation
//! (`nav`) closes it and still goes where it says; Esc closes the top one;
//! the control that opened a layer closes it again on a second click. The
//! owner found the first version of this without that rule within a minute.
//!
//! The Tk kit drew canvas items under tags and kept them; this one is
//! immediate: a page calls the same constructors every frame with the same
//! coordinates, and a control answers what happened to it this frame
//! (`clicked`, `picked`, `flipped`). Coordinates are the page's own (Tk's
//! canvas coordinates), in physical pixels; the kit adds the scroll offset.
//!
//! A command runs when the button comes up over the control it went down on
//! (egui's click), never inside the press - the Tk lesson (#tk-press) that a
//! question opened mid-press got none of the clicks aimed at it.

use std::collections::HashMap;
use std::time::{Duration, Instant};

use eframe::egui::{
    self, Align2, Color32, CornerRadius, CursorIcon, Id, LayerId, Order, Painter, Pos2, Rect, Response,
    Sense, Stroke, StrokeKind, TextureId, Ui, UiBuilder, Vec2,
};

use crate::fonts;
use crate::motion::{ink_on, mix, Motion};
use crate::theme::{self as T, px, Font, Rgb};

// ================================================================ layers

#[derive(Clone, Debug, PartialEq)]
pub struct MenuItem {
    pub label: String,
    pub enabled: bool,
}

impl MenuItem {
    pub fn new(label: impl Into<String>) -> Option<MenuItem> {
        Some(MenuItem { label: label.into(), enabled: true })
    }
    pub fn off(label: impl Into<String>) -> Option<MenuItem> {
        Some(MenuItem { label: label.into(), enabled: false })
    }
    /// A row with a key hint drawn right-aligned ("ctrl+k"). The hint rides
    /// in the label after a tab (Kit.keyed), so every caller that builds
    /// `MenuItem { label, enabled }` keeps working.
    pub fn keyed(label: impl Into<String>, hint: &str) -> Option<MenuItem> {
        Some(MenuItem { label: keyed(&label.into(), hint), enabled: true })
    }
}

/// kit.Kit.keyed: a menu label carrying its key hint after a tab.
pub fn keyed(label: &str, hint: &str) -> String {
    if hint.is_empty() {
        label.to_string()
    } else {
        format!("{label}\t{hint}")
    }
}

/// kit.menu_parts: (label, key hint) of a menu row's label.
pub fn menu_parts(label: &str) -> (&str, &str) {
    label.split_once('\t').unwrap_or((label, ""))
}

/// A popup list under a control. Scrolls when it is long. `None` items are rules.
#[derive(Clone, Debug)]
pub struct MenuState {
    pub owner: Id,
    pub items: Vec<Option<MenuItem>>,
    pub x: f32,
    pub y: f32,
    pub w: f32,
    pub h: f32,
    pub row: f32,
    pub rows: usize,
    pub offset: usize,
    pub current: Option<usize>,
    pub accent: Rgb,
    /// the area the menu belongs to (its coordinates are that area's)
    pub area: Area,
}

#[derive(Clone, Debug)]
pub enum LayerKind {
    Menu(MenuState),
    /// a page's own panel or the shell's toast: drawn by its owner, which
    /// keeps `rect` current
    Panel,
    Toast,
}

#[derive(Clone, Debug)]
pub struct Layer {
    pub tag: String,
    pub opener: Option<Id>,
    pub modal: bool,
    pub kind: LayerKind,
    /// on screen, as last drawn
    pub rect: Rect,
    pub area: Area,
}

/// The parts of the window that have their own coordinates.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum Area {
    Content,
    Rail,
    Bottom,
    Banner,
    LogHead,
    Dialog,
    Overlay,
    /// the shell's own cards over the page (Ctrl+K, What's new)
    Card,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Kind {
    Button,
    Link,
    Dropdown,
    Toggle,
    Slider,
    Field,
    MenuRow,
    Item,
    /// not a control: a drawn state a check can see (the library's focus ring)
    Mark,
}

impl Kind {
    pub fn name(self) -> &'static str {
        match self {
            Kind::Button => "button",
            Kind::Link => "link",
            Kind::Dropdown => "dropdown",
            Kind::Toggle => "toggle",
            Kind::Slider => "slider",
            Kind::Field => "field",
            Kind::MenuRow => "menu",
            Kind::Item => "item",
            Kind::Mark => "mark",
        }
    }
}

/// One control drawn this frame: what a test finds by its words and presses
/// with real input, and what the "tick 'X'" text check reads.
#[derive(Clone, Debug)]
pub struct Control {
    pub id: Id,
    pub kind: Kind,
    pub label: String,
    pub rect: Rect,
    pub enabled: bool,
}

struct Tip {
    id: Id,
    text: String,
    since: Instant,
    at: Pos2,
    hidden: bool,
}

/// Where each area sits on screen this frame: its clip and the offset of
/// its (0, 0).
#[derive(Clone, Copy, Debug)]
pub struct View {
    pub clip: Rect,
    pub origin: Pos2,
}

impl View {
    pub fn to_screen(&self, x: f32, y: f32) -> Pos2 {
        Pos2::new(self.origin.x + x, self.origin.y + y)
    }
    pub fn from_screen(&self, p: Pos2) -> Pos2 {
        Pos2::new(p.x - self.origin.x, p.y - self.origin.y)
    }
    /// the visible part, in the area's own coordinates (Tk's canvasx/canvasy box)
    pub fn visible(&self) -> Rect {
        Rect::from_min_max(self.from_screen(self.clip.min), self.from_screen(self.clip.max))
    }
}

/// Everything the kit keeps between frames.
pub struct KitState {
    pub layers: Vec<Layer>,
    picks: HashMap<Id, usize>,
    pub controls: Vec<Control>,
    seen: HashMap<(u8, String, Area), u32>,
    /// a press outside the top layer closed it: the click that follows goes
    /// nowhere, except to navigation; the opener does not open it again
    swallow: Option<Option<Id>>,
    clicked_any: bool,
    tip: Option<Tip>,
    pub motion: Motion,
    pub views: HashMap<Area, View>,
    /// for captures and tests: labels drawn as if the pointer were over them
    pub forced_hot: Vec<String>,
    /// fields drawn last frame: id -> has text
    fields: HashMap<Id, bool>,
    fields_now: HashMap<Id, bool>,
    clear_field: Option<Id>,
    pub background_clicked: bool,
    pub ppp: f32,
    pub wheel_steps: f32,
    pub wheel_pixels: f32,
    /// a control (by label) that acts as clicked on its next draw, wherever
    /// it is - what Tk's capture did with `dropdown.open()`. Real input
    /// goes through app::inject; this is for a control scrolled out of view.
    pub press: Option<String>,
}

impl Default for KitState {
    fn default() -> Self {
        KitState {
            layers: Vec::new(),
            picks: HashMap::new(),
            controls: Vec::new(),
            seen: HashMap::new(),
            swallow: None,
            clicked_any: false,
            tip: None,
            motion: Motion::default(),
            views: HashMap::new(),
            forced_hot: Vec::new(),
            fields: HashMap::new(),
            fields_now: HashMap::new(),
            clear_field: None,
            background_clicked: false,
            ppp: 1.0,
            wheel_steps: 0.0,
            wheel_pixels: 0.0,
            press: None,
        }
    }
}

impl KitState {
    /// Once per frame, before anything is drawn: a press outside the top
    /// layer closes it (Tk's _background_click ran on the press, too).
    pub fn begin(&mut self, ctx: &egui::Context) {
        fonts::set_context(ctx);
        self.controls.clear();
        self.seen.clear();
        self.clicked_any = false;
        self.background_clicked = false;
        self.fields = std::mem::take(&mut self.fields_now);
        let (pressed, at) = ctx.input(|i| (i.pointer.primary_pressed(), i.pointer.press_origin()));
        if pressed {
            self.hide_tip();
            if let (Some(top), Some(at)) = (self.layers.last(), at) {
                if !top.rect.contains(at) {
                    let opener = top.opener;
                    self.pop();
                    self.swallow = Some(opener);
                }
            }
        }
    }

    /// After everything is drawn.
    pub fn end(&mut self, ctx: &egui::Context) {
        let (clicked, released, down) =
            ctx.input(|i| (i.pointer.primary_clicked(), i.pointer.any_released(), i.pointer.primary_down()));
        if clicked && !self.clicked_any && self.swallow.is_none() && self.layers.is_empty() {
            self.background_clicked = true;
        }
        if released || !down {
            self.swallow = None;
        }
        let (_ended, moving) = self.motion.tick();
        if moving {
            ctx.request_repaint_after(Motion::FRAME);
        }
        if let Some(t) = &self.tip {
            if !t.hidden {
                let left = Duration::from_millis(450).saturating_sub(t.since.elapsed());
                if !left.is_zero() {
                    ctx.request_repaint_after(left);
                }
            }
        }
    }

    // ------------------------------------------------------------ layers
    pub fn top(&self) -> Option<&Layer> {
        self.layers.last()
    }

    pub fn push(&mut self, layer: Layer) {
        self.layers.retain(|l| l.tag != layer.tag);
        self.layers.push(layer);
    }

    /// Close the top layer.
    pub fn pop(&mut self) -> Option<Layer> {
        self.layers.pop()
    }

    /// Close this one layer and nothing above it: a toast timing out must
    /// not close the menu somebody opened after it appeared.
    pub fn remove(&mut self, tag: &str) -> bool {
        let n = self.layers.len();
        self.layers.retain(|l| l.tag != tag);
        n != self.layers.len()
    }

    /// Close the given layer and everything above it.
    pub fn pop_to(&mut self, tag: &str) -> bool {
        match self.layers.iter().position(|l| l.tag == tag) {
            Some(i) => {
                self.layers.truncate(i);
                true
            }
            None => false,
        }
    }

    pub fn close_all(&mut self) {
        self.layers.clear();
    }

    pub fn is_open(&self, tag: &str) -> bool {
        self.layers.iter().any(|l| l.tag == tag)
    }

    pub fn set_rect(&mut self, tag: &str, rect: Rect) {
        if let Some(l) = self.layers.iter_mut().find(|l| l.tag == tag) {
            l.rect = rect;
        }
    }

    /// What a menu opened by `owner` had picked (taken once).
    pub fn take_pick(&mut self, owner: Id) -> Option<usize> {
        self.picks.remove(&owner)
    }

    pub fn hide_tip(&mut self) {
        if let Some(t) = &mut self.tip {
            t.hidden = true;
        }
    }

    /// The text field that has the keyboard, and whether it holds text.
    pub fn focused_field(&self, ctx: &egui::Context) -> Option<(Id, bool)> {
        let f = ctx.memory(|m| m.focused())?;
        self.fields.get(&f).map(|has| (f, *has))
    }

    /// Esc in a field with text clears it (kit.Field._escape).
    pub fn clear_field(&mut self, id: Id) {
        self.clear_field = Some(id);
    }

    /// (tag, kind, label) for every control drawn this frame.
    pub fn find(&self, label: &str, kind: Option<Kind>) -> Option<&Control> {
        let items: Vec<&Control> = self.controls.iter().filter(|c| kind.is_none_or(|k| c.kind == k)).collect();
        items.iter().find(|c| c.label == label).or_else(|| items.iter().find(|c| c.label.starts_with(label))).copied()
    }

    /// The wheel over an open menu scrolls the menu, never the page.
    pub fn wheel_menu(&mut self, at: Pos2, notches: f32) -> bool {
        let Some(top) = self.layers.last_mut() else { return false };
        let LayerKind::Menu(m) = &mut top.kind else { return false };
        if !top.rect.contains(at) {
            return false;
        }
        let n = m.items.len();
        if n > m.rows && notches != 0.0 {
            let step: i64 = if notches > 0.0 { -1 } else { 1 };
            m.offset = (m.offset as i64 + step).clamp(0, (n - m.rows) as i64) as usize;
        }
        true
    }
}

// ================================================================ the kit

/// A control's answer for this frame.
#[derive(Clone, Copy, Debug)]
pub struct Hit {
    pub hovered: bool,
    pub clicked: bool,
    pub right: bool,
    pub double: bool,
    pub rect: Rect,
    pub id: Option<Id>,
}

impl Default for Hit {
    fn default() -> Self {
        Hit { hovered: false, clicked: false, right: false, double: false, rect: Rect::NOTHING, id: None }
    }
}

pub struct Kit<'a> {
    pub ui: &'a mut Ui,
    pub st: &'a mut KitState,
    pub area: Area,
    pub view: View,
    painter: Painter,
}

fn rr(v: f32) -> f32 {
    (v + 0.5).floor()
}

/// A Tk rectangle's fill: the box from (x1, y1) to (x2, y2), on whole pixels.
pub fn tk_rect(x1: f32, y1: f32, x2: f32, y2: f32) -> Rect {
    Rect::from_min_max(Pos2::new(rr(x1.min(x2)), rr(y1.min(y2))), Pos2::new(rr(x1.max(x2)), rr(y1.max(y2))))
}

impl<'a> Kit<'a> {
    /// The kit for one area of the window, drawn into `ui` (whose layer
    /// decides what it paints over).
    pub fn new(ui: &'a mut Ui, st: &'a mut KitState, area: Area, view: View) -> Kit<'a> {
        st.views.insert(area, view);
        let painter = ui.painter().with_clip_rect(view.clip);
        Kit { ui, st, area, view, painter }
    }

    pub fn ctx(&self) -> egui::Context {
        self.ui.ctx().clone()
    }

    pub fn painter(&self) -> &Painter {
        &self.painter
    }

    /// The visible box in this area's coordinates.
    pub fn visible(&self) -> Rect {
        self.view.visible()
    }

    fn s(&self, x: f32, y: f32) -> Pos2 {
        self.view.to_screen(x, y)
    }

    fn sr(&self, r: Rect) -> Rect {
        Rect::from_min_max(self.s(r.min.x, r.min.y), self.s(r.max.x, r.max.y))
    }

    /// A stable id for a control: its kind, its words and how many such
    /// controls came before it in this area this frame.
    pub fn id_for(&mut self, kind: Kind, label: &str, salt: Option<&str>) -> Id {
        let key = (kind as u8, salt.map(str::to_string).unwrap_or_else(|| label.to_string()), self.area);
        let n = self.st.seen.entry(key.clone()).or_insert(0);
        *n += 1;
        Id::unique(("kit", key.0, key.1, key.2, *n))
    }

    // ------------------------------------------------------------ input
    /// Hover and click for `rect` (area coordinates), with the layer rule.
    pub fn hit(&mut self, id: Id, rect: Rect, enabled: bool, nav: bool, cursor: CursorIcon) -> Hit {
        let screen = self.sr(rect);
        let resp: Response = self.ui.interact(screen, id, Sense::click());
        let mut h = Hit { hovered: resp.hovered(), rect, id: Some(id), ..Default::default() };
        if h.hovered && enabled && cursor != CursorIcon::Default {
            self.ui.ctx().set_cursor_icon(cursor);
        }
        if resp.clicked() || resp.secondary_clicked() {
            self.st.clicked_any = true;
            self.st.hide_tip();
            let allowed = match self.st.swallow {
                Some(opener) => opener != Some(id) && nav,
                None => true,
            };
            if allowed {
                h.clicked = resp.clicked();
                h.right = resp.secondary_clicked();
            }
        }
        h.double = resp.double_clicked();
        h
    }

    pub fn pressed(&mut self, label: &str) -> bool {
        if !label.is_empty() && self.st.press.as_deref() == Some(label) {
            self.st.press = None;
            return true;
        }
        false
    }

    pub fn hot_forced(&self, label: &str) -> bool {
        !label.is_empty() && self.st.forced_hot.iter().any(|l| l == label)
    }

    pub fn register(&mut self, id: Id, kind: Kind, label: &str, rect: Rect, enabled: bool) {
        let screen = self.sr(rect);
        self.st.controls.push(Control { id, kind, label: label.to_string(), rect: screen, enabled });
    }

    /// A short explanation after a moment's rest over a control.
    pub fn tip(&mut self, h: &Hit, text: &str) {
        if text.is_empty() {
            return;
        }
        let Some(id) = h.id else { return };
        let ctx = self.ctx();
        if h.hovered {
            let same = self.st.tip.as_ref().is_some_and(|t| t.id == id);
            if !same {
                let at = ctx.input(|i| i.pointer.hover_pos()).unwrap_or(self.s(h.rect.min.x, h.rect.min.y));
                self.st.tip = Some(Tip { id, text: text.to_string(), since: Instant::now(), at, hidden: false });
            }
        } else if self.st.tip.as_ref().is_some_and(|t| t.id == id) {
            self.st.tip = None;
        }
    }

    // ------------------------------------------------------------ drawing
    pub fn rect(&self, x1: f32, y1: f32, x2: f32, y2: f32, fill: Option<Rgb>, outline: Option<Rgb>) {
        self.rect_w(x1, y1, x2, y2, fill, outline, 1.0)
    }

    /// Tk's create_rectangle: a fill, and an outline `width` px wide drawn
    /// on the box's edge pixels.
    #[allow(clippy::too_many_arguments)]
    pub fn rect_w(&self, x1: f32, y1: f32, x2: f32, y2: f32, fill: Option<Rgb>, outline: Option<Rgb>, width: f32) {
        let r = self.sr(tk_rect(x1, y1, x2, y2));
        if let Some(f) = fill {
            self.painter.rect_filled(r, CornerRadius::ZERO, f.c());
        }
        if let Some(o) = outline {
            let r1 = Rect::from_min_max(r.min, r.max + Vec2::splat(1.0));
            self.painter.rect_stroke(r1, CornerRadius::ZERO, Stroke::new(width, o.c()), StrokeKind::Inside);
        }
    }

    pub fn rect_alpha(&self, x1: f32, y1: f32, x2: f32, y2: f32, fill: Color32) {
        let r = self.sr(tk_rect(x1, y1, x2, y2));
        self.painter.rect_filled(r, CornerRadius::ZERO, fill);
    }

    pub fn line(&self, x1: f32, y1: f32, x2: f32, y2: f32, colour: Rgb) {
        // a Tk line one pixel wide: the pixels from (x1, y1) up to (x2, y2)
        if (y1 - y2).abs() < 0.01 {
            self.rect(x1.min(x2), y1, x1.max(x2), y1 + 1.0, Some(colour), None);
        } else if (x1 - x2).abs() < 0.01 {
            self.rect(x1, y1.min(y2), x1 + 1.0, y1.max(y2), Some(colour), None);
        } else {
            self.painter.line_segment([self.s(x1, y1), self.s(x2, y2)], Stroke::new(1.0, colour.c()));
        }
    }

    pub fn oval(&self, x1: f32, y1: f32, x2: f32, y2: f32, fill: Rgb) {
        let r = self.sr(tk_rect(x1, y1, x2, y2));
        self.painter.circle_filled(r.center(), r.width().min(r.height()) / 2.0, fill.c());
    }

    pub fn image(&self, tex: TextureId, x: f32, y: f32, w: f32, h: f32, anchor: Align2) {
        let r = anchor.anchor_size(Pos2::new(x, y), Vec2::new(w, h));
        let r = self.sr(tk_rect(r.min.x, r.min.y, r.max.x, r.max.y));
        self.painter.image(tex, r, Rect::from_min_max(Pos2::ZERO, Pos2::new(1.0, 1.0)), Color32::WHITE);
    }

    /// Tk's create_text: anchored at (x, y), `wrap` its width=. The bbox back.
    #[allow(clippy::too_many_arguments)]
    pub fn text_font(&self, x: f32, y: f32, s: &str, colour: Color32, font: Font, anchor: &str, wrap: Option<f32>) -> Rect {
        let ctx = self.ctx();
        let g = fonts::galley(&ctx, s, font, colour, wrap);
        let (pos, rect) = fonts::place(&g, font, x, y, fonts::egui_align(anchor));
        self.painter.galley(self.s(pos.x, pos.y), g, colour);
        rect
    }

    #[allow(clippy::too_many_arguments)]
    pub fn text(&self, x: f32, y: f32, s: &str, colour: Rgb, size: f32, bold: bool, anchor: &str, wrap: Option<f32>) -> Rect {
        self.text_font(x, y, s, colour.c(), T::mono(size, bold), anchor, wrap)
    }

    /// The size a text would take, without drawing it.
    pub fn measure(&self, s: &str, font: Font, wrap: Option<f32>) -> Rect {
        let g = fonts::galley(&self.ctx(), s, font, Color32::WHITE, wrap);
        fonts::place(&g, font, 0.0, 0.0, Align2::LEFT_TOP).1
    }

    pub fn glyph(&self, x: f32, y: f32, name: &str, colour: Rgb, size: f32, anchor: &str) -> Rect {
        self.text_font(x, y, &T::glyph(name), colour.c(), T::icons(size), anchor, None)
    }

    // ------------------------------------------------------------ link
    /// Words that do something: an icon, a label, hover brightens them.
    /// Returns the hit and the width it took.
    pub fn link(&mut self, x: f32, y: f32, label: &str, l: Link) -> (Hit, f32) {
        let f = T::mono(l.size, false);
        let lw = T::width(label, f);
        let gw = if l.glyph.is_some() { px(22.0) } else { 0.0 };
        let wid = lw + gw;
        let mut x0 = if l.anchor_e { x - wid } else { x };
        let hit_rect = tk_rect(x0 - px(6.0), y - px(13.0), x0 + gw + lw + px(6.0), y + px(13.0));
        let id = self.id_for(Kind::Link, &format!("{label}|{}", l.glyph.unwrap_or("")), l.key);
        let h = self.hit(id, hit_rect, true, l.nav, CursorIcon::PointingHand);
        let hot = h.hovered || self.hot_forced(label);
        let col = if hot { l.hot } else { l.colour };
        if let Some(g) = l.glyph {
            self.glyph(x0, y, g, col, l.size + 2.0, "w");
            x0 += px(22.0);
        }
        if !label.is_empty() {
            self.text(x0, y, label, col, l.size, false, "w", None);
        }
        self.register(id, Kind::Link, label, hit_rect, true);
        self.tip(&h, l.tip);
        (h, wid)
    }

    // ------------------------------------------------------------ button
    /// kind: primary (filled accent), secondary (raised), ghost, danger.
    pub fn button(&mut self, x: f32, y: f32, w: f32, label: &str, b: Btn) -> Hit {
        let h = b.h.unwrap_or_else(|| px(46.0));
        let rect = tk_rect(x, y, x + w, y + h);
        let id = self.id_for(Kind::Button, &format!("{label}|{}", b.glyph.unwrap_or("")), b.key);
        let hit = self.hit(id, rect, b.enabled, b.nav, CursorIcon::PointingHand);
        let hot = (hit.hovered || self.hot_forced(label)) && b.enabled;
        let (fill, ink) = button_colours(b.kind, b.accent, hot, b.enabled);
        if let Some(f) = fill {
            self.rect(x, y, x + w, y + h, Some(f), None);
        }
        let f = T::mono(b.size, matches!(b.kind, BtnKind::Primary | BtnKind::Danger));
        match (b.glyph, label.is_empty()) {
            (Some(g), false) => {
                let tw = T::width(label, f) + px(26.0);
                let left = x + px(18.0).max((w - tw) / 2.0);
                self.glyph(left, y + h / 2.0, g, ink, b.size + 1.0, "w");
                self.text_font(left + px(26.0), y + h / 2.0, label, ink.c(), f, "w", None);
            }
            (Some(g), true) => {
                self.glyph(x + w / 2.0, y + h / 2.0, g, ink, b.size + 2.0, "center");
            }
            (None, _) => {
                self.text_font(x + w / 2.0, y + h / 2.0, label, ink.c(), f, "center", None);
            }
        }
        if let Some(p) = b.progress {
            let p = p.clamp(0.0, 1.0);
            let bar_ink = if b.kind == BtnKind::Primary { ink_on(b.accent) } else { b.accent };
            self.rect(x, y + h - px(3.0), x + w * p, y + h, Some(mix(b.accent, bar_ink, 0.5)), None);
        }
        self.register(id, Kind::Button, if label.is_empty() { b.glyph.unwrap_or("") } else { label }, rect, b.enabled);
        self.tip(&hit, b.tip);
        Hit { clicked: hit.clicked && b.enabled, ..hit }
    }

    // ------------------------------------------------------------ dropdown
    /// A labelled field that opens a Menu of choices.
    ///
    /// options: (value, label). "auto" as a value shows what auto resolves to
    /// (auto_hint), so a person can see what the tool will do without
    /// choosing anything.
    pub fn dropdown(&mut self, x: f32, y: f32, w: f32, value: &str, options: &[(String, String)], d: Drop) -> DropAnswer {
        let id = self.id_for(Kind::Dropdown, d.label.unwrap_or(""), d.key);
        let mut top = y;
        if let Some(l) = d.label {
            self.text(x, y, l, T::DIM, 9.0, false, "w", None);
            top = y + px(16.0);
        }
        let hgt = px(38.0);
        let rect = tk_rect(x, top, x + w, top + hgt);
        let picked = self.st.take_pick(id).and_then(|i| options.get(i)).map(|(v, _)| v.clone());
        let shown = picked.clone().unwrap_or_else(|| value.to_string());
        let hit = self.hit(id, rect, d.enabled, false, CursorIcon::PointingHand);
        let hot = (hit.hovered || self.hot_forced(d.label.unwrap_or("\u{0}"))) && d.enabled;
        self.rect(x, top, x + w, top + hgt, Some(if hot { T::SURF2 } else { T::SURF }), None);
        if d.changed && d.enabled {
            self.rect(x, top, x + px(3.0), top + hgt, Some(d.accent), None);
        }
        // "auto" is the value "auto", or an empty value on a control that
        // says what auto resolves to - "" means a real choice elsewhere.
        let auto = shown == "auto" || (shown.is_empty() && !d.auto_hint.is_empty());
        let text = if auto && !d.auto_hint.is_empty() {
            d.auto_hint.to_string()
        } else {
            options.iter().find(|(v, _)| *v == shown).map(|(_, l)| l.clone()).unwrap_or(shown.clone())
        };
        let room = w - px(14.0) - px(30.0);
        let f = T::mono(10.0, d.changed);
        let col = if !d.enabled { T::DIM } else if d.changed { d.accent } else { T::TEXT };
        self.text_font(x + px(14.0), top + hgt / 2.0, &T::fit(&text, f, room), col.c(), f, "w", None);
        self.glyph(x + w - px(12.0), top + hgt / 2.0, "down", if d.enabled { T::DIM } else { T::SURF2 }, 8.0, "e");
        self.register(id, Kind::Dropdown, &format!("{}={value}", d.label.unwrap_or("")), rect, d.enabled);
        self.tip(&hit, d.tip);
        let forced = self.pressed(d.label.unwrap_or(""));
        if (hit.clicked || forced) && d.enabled {
            let cur = options.iter().position(|(v, _)| *v == shown);
            let items = options.iter().map(|(_, l)| MenuItem::new(l.clone())).collect();
            self.menu(id, x, top + hgt + px(2.0), items, Menu { opener: Some(id), width: Some(w), current: cur, accent: d.accent, max_rows: 10 });
        }
        DropAnswer { picked, bottom: top + hgt, hit }
    }

    // ------------------------------------------------------------ toggle
    pub fn toggle(&mut self, x: f32, y: f32, label: &str, value: bool, t: Tog) -> TogAnswer {
        let id = self.id_for(Kind::Toggle, label, t.key);
        let s = px(18.0);
        let f = T::mono(10.0, false);
        let wrap = t.width.map(|w| w - s - px(12.0));
        let lb = self.measure(label, f, wrap);
        let (lx, ly) = (x + s + px(12.0), y);
        let lrect = Rect::from_min_size(Pos2::new(lx, ly - lb.height() / 2.0), lb.size());
        let (y1, y2) = (lrect.min.y.min(y - s / 2.0), lrect.max.y.max(y + s / 2.0));
        let hit_rect = tk_rect(x - px(4.0), y1 - px(4.0), lrect.max.x + px(6.0), y2 + px(4.0));
        let hit = self.hit(id, hit_rect, t.enabled, false, CursorIcon::PointingHand);
        let mut v = value;
        if hit.clicked && t.enabled {
            v = !v;
        }
        let (on, en) = (v, t.enabled);
        let hot = (hit.hovered || self.hot_forced(label)) && en && !on;
        let fill = if on && en { t.accent } else { T::SURF };
        let outline = if on && en { t.accent } else if hot { T::MUTED } else { T::LINE };
        self.rect_w(x, y - s / 2.0, x + s, y + s / 2.0, Some(fill), Some(outline), px(1.0));
        let mark = if on && en { Some(ink_on(t.accent)) } else if on { Some(T::DIM) } else { None };
        if let Some(m) = mark {
            self.glyph(x + s / 2.0, y, "check", m, 9.0, "center");
        }
        let lc = if !en { T::DIM } else if on { T::TEXT } else { T::MUTED };
        self.text_font(lx, ly, label, lc.c(), f, "w", wrap);
        self.register(id, Kind::Toggle, label, hit_rect, en);
        self.tip(&hit, t.tip);
        TogAnswer { flipped: (v != value).then_some(v), bottom: y2, hit }
    }

    // ------------------------------------------------------------ slider
    #[allow(clippy::too_many_arguments)]
    pub fn slider(&mut self, x: f32, y: f32, w: f32, value: i64, lo: i64, hi: i64, step: i64, s: Sld) -> SldAnswer {
        let id = self.id_for(Kind::Slider, "", s.key);
        let t = px(4.0);
        let r = px(9.0);
        let hit_rect = tk_rect(x - r, y - px(16.0), x + w + r, y + px(16.0));
        let screen = self.sr(hit_rect);
        let resp = self.ui.interact(screen, id, Sense::click_and_drag());
        if resp.hovered() && s.enabled {
            self.ui.ctx().set_cursor_icon(CursorIcon::PointingHand);
        }
        let mut v = value;
        let mut changed = None;
        let pressed_here = resp.is_pointer_button_down_on() || resp.drag_stopped() || resp.clicked();
        let swallowed = self.st.swallow.is_some();
        if pressed_here && s.enabled && !swallowed {
            if let Some(p) = self.ctx().input(|i| i.pointer.interact_pos()) {
                let cx = self.view.from_screen(p).x;
                let k = ((cx - x) / w).clamp(0.0, 1.0) as f64;
                let raw = lo as f64 + k * (hi - lo) as f64;
                let nv = (T::round_half_even(raw / step as f64) * step as f64) as i64;
                v = nv.clamp(lo, hi);
            }
            if v != value {
                changed = Some((v, false));
            }
            if resp.drag_stopped() || resp.clicked() {
                changed = Some((v, true));
            }
            self.st.clicked_any = true;
        }
        let k = (v - lo) as f32 / ((hi - lo).max(1)) as f32;
        let kx = x + w * k;
        let col = if s.enabled { s.accent } else { T::DIM };
        self.rect(x, y - t / 2.0, x + w, y + t / 2.0, Some(T::SURF2), None);
        self.rect(x, y - t / 2.0, kx, y + t / 2.0, Some(col), None);
        self.oval(kx - r, y - r, kx + r, y + r, col);
        self.register(id, Kind::Slider, "", hit_rect, s.enabled);
        SldAnswer { changed, value: v }
    }

    // ------------------------------------------------------------ field
    /// A text box: a real text edit, a placeholder, a clear button. The
    /// placeholder shows while empty and not focused.
    pub fn field(&mut self, x: f32, y: f32, w: f32, placeholder: &str, text: &mut String, fl: Fld) -> FieldAnswer {
        let id = self.id_for(Kind::Field, placeholder, fl.key);
        let edit_id = id.with("edit");
        let h = px(40.0);
        let mut ans = FieldAnswer { bottom: y + h, ..Default::default() };
        let ctx = self.ctx();
        if self.st.clear_field == Some(edit_id) {
            self.st.clear_field = None;
            if !text.is_empty() {
                text.clear();
                ans.changed = true;
            }
        }
        let focused = ctx.memory(|m| m.has_focus(edit_id));
        self.rect(x, y, x + w, y + h, Some(T::SURF), if focused { Some(T::LINE) } else { None });
        let mut left = x + px(12.0);
        if let Some(g) = fl.glyph {
            self.glyph(x + px(20.0), y + h / 2.0, g, T::DIM, 11.0, "center");
            left = x + px(38.0);
        }
        // the whole box takes the keyboard on a click, not only the words
        let box_rect = tk_rect(x, y, x + w - px(30.0), y + h);
        let bh = self.hit(id, box_rect, true, false, CursorIcon::Text);
        if bh.clicked {
            ctx.memory_mut(|m| m.request_focus(edit_id));
        }
        let font = T::mono(10.0, false);
        let ew = w - (left - x) - px(34.0);
        let eh = px(26.0);
        let er = self.sr(tk_rect(left, y + h / 2.0 - eh / 2.0, left + ew, y + h / 2.0 + eh / 2.0));
        let down = fl.down.unwrap_or(fl.glyph == Some("search"));
        let (enter, arrow) = ctx.input(|i| (i.key_pressed(egui::Key::Enter), i.key_pressed(egui::Key::ArrowDown)));
        let before = text.clone();
        let mut child = self.ui.new_child(UiBuilder::new().max_rect(er).layer_id(self.ui.layer_id()));
        child.set_clip_rect(er.intersect(self.view.clip));
        let fmt_font = fonts::font_id(font);
        let mut layouter = |ui: &Ui, buf: &dyn egui::TextBuffer, _wrap: f32| {
            fonts::galley(ui.ctx(), buf.as_str(), font, T::TEXT.c(), None)
        };
        let mut te = egui::TextEdit::singleline(text)
            .id(edit_id)
            // egui drops focus on Esc itself unless the field takes it; the shell
            // decides (clear the text, or leave the field), so the field takes it
            .event_filter(egui::EventFilter { horizontal_arrows: true, vertical_arrows: true, tab: false, escape: true })
            .frame(egui::Frame::NONE)
            .margin(Vec2::ZERO)
            .font(fmt_font)
            .text_color(T::TEXT.c())
            .desired_width(ew)
            .align(Align2::LEFT_CENTER)
            .min_size(Vec2::new(ew, eh))
            .layouter(&mut layouter);
        if !focused && !placeholder.is_empty() {
            te = te.hint_text(egui::RichText::new(placeholder).color(T::DIM.c()).font(fonts::font_id(font)));
        }
        let out = te.show(&mut child);
        if *text != before {
            ans.changed = true;
        }
        if out.response.has_focus() || out.response.lost_focus() {
            if enter && fl.enter {
                ans.entered = true;
                // Enter keeps the caret in the box (Tk's Entry did)
                ctx.memory_mut(|m| m.request_focus(edit_id));
            }
            if arrow && down && fl.enter {
                ans.entered = true;
            }
        }
        if !text.is_empty() {
            let cx = x + w - px(16.0);
            let crect = tk_rect(cx - px(12.0), y + h / 2.0 - px(12.0), cx + px(12.0), y + h / 2.0 + px(12.0));
            let cid = id.with("clear");
            let ch = self.hit(cid, crect, true, false, CursorIcon::PointingHand);
            self.glyph(cx, y + h / 2.0, "close", if ch.hovered { T::TEXT } else { T::DIM }, 9.0, "center");
            if ch.clicked {
                text.clear();
                ans.changed = true;
            }
        }
        self.st.fields_now.insert(edit_id, !text.is_empty());
        self.register(id, Kind::Field, placeholder, tk_rect(x, y, x + w, y + h), true);
        ans.focused = ctx.memory(|m| m.has_focus(edit_id));
        ans.edit_id = Some(edit_id);
        ans
    }

    // ------------------------------------------------------------ menus
    /// A popup list. A menu replaces any other open menu. Its pick comes
    /// back through `take_pick(owner)` / a dropdown's `picked`.
    pub fn menu(&mut self, owner: Id, x: f32, y: f32, items: Vec<Option<MenuItem>>, m: Menu) {
        self.st.layers.retain(|l| !matches!(l.kind, LayerKind::Menu(_)));
        let row = px(34.0);
        let f = T::mono(10.0, false);
        let widest = items
            .iter()
            .flatten()
            .map(|i| {
                let (l, k) = menu_parts(&i.label);
                T::width(l, f) + if k.is_empty() { 0.0 } else { T::width(k, T::mono(9.0, false)) + px(28.0) }
            })
            .fold(0.0, f32::max);
        let w = m.width.unwrap_or_else(|| px(180.0).max(widest + px(60.0)));
        let rows = items.len().min(m.max_rows);
        let h = rows as f32 * row + px(8.0);
        let vis = self.visible();
        let (vy1, vy2, vx2) = (vis.min.y, vis.max.y, vis.max.x);
        let mut y = y;
        if y + h > vy2 - px(8.0) && y - h - px(50.0) > vy1 {
            y = y - h - px(46.0); // open upwards when there is no room below
        }
        let x = x.min(vx2 - w - px(8.0));
        let mut offset = 0;
        if let Some(c) = m.current {
            if c >= rows {
                offset = (c as i64 - (rows / 2) as i64).min(items.len() as i64 - rows as i64).max(0) as usize;
            }
        }
        let state = MenuState { owner, items, x, y, w, h, row, rows, offset, current: m.current, accent: m.accent, area: self.area };
        let rect = self.sr(tk_rect(x, y, x + w, y + h));
        self.st.push(Layer {
            tag: format!("menu{:?}", owner),
            opener: m.opener,
            modal: false,
            kind: LayerKind::Menu(state),
            rect,
            area: self.area,
        });
    }
}

/// Draw the open menus and the tooltip, above everything. The shell calls
/// it last in a frame, in a foreground ui.
pub fn draw_overlays(ui: &mut Ui, st: &mut KitState) {
    let menus: Vec<(usize, MenuState)> = st
        .layers
        .iter()
        .enumerate()
        .filter_map(|(i, l)| if let LayerKind::Menu(m) = &l.kind { Some((i, m.clone())) } else { None })
        .collect();
    for (i, m) in menus {
        let view = st.views.get(&m.area).copied().unwrap_or(View { clip: ui.max_rect(), origin: Pos2::ZERO });
        let content = st.views.get(&Area::Content).map(|v| v.clip).unwrap_or(view.clip);
        // a menu is drawn over the page, inside the page's part of the window
        let clip = view.clip.union(content);
        let layer = LayerId::new(Order::Foreground, Id::unique(("menu", m.owner)));
        let mut mui = ui.new_child(UiBuilder::new().layer_id(layer).max_rect(clip));
        mui.set_clip_rect(clip);
        let mut kit = Kit::new(&mut mui, st, Area::Overlay, View { clip, origin: view.origin });
        // it covers what is under it, for egui's own widgets too (a text box)
        let r = kit.sr(tk_rect(m.x, m.y, m.x + m.w, m.y + m.h));
        if let Some(l) = kit.st.layers.get_mut(i) {
            l.rect = r; // it scrolls with the page it was opened on
        }
        kit.ui.interact(r, Id::unique(("menu-bg", m.owner)), Sense::click());
        draw_menu(&mut kit, &m);
        st.views.remove(&Area::Overlay);
    }
    draw_tip(ui, st);
}

fn draw_menu(kit: &mut Kit, m: &MenuState) {
    let (x, y, w) = (m.x, m.y, m.w);
    kit.rect(x, y, x + w, y + m.h, Some(T::SURF2), Some(T::LINE));
    let end = (m.offset + m.rows).min(m.items.len());
    let mut picked = None;
    for (i, item) in m.items[m.offset..end].iter().enumerate() {
        let idx = m.offset + i;
        let ry = y + px(4.0) + i as f32 * m.row;
        let Some(item) = item else {
            kit.line(x + px(10.0), ry + m.row / 2.0, x + w - px(10.0), ry + m.row / 2.0, T::LINE);
            continue;
        };
        let rect = tk_rect(x + 1.0, ry, x + w - 1.0, ry + m.row);
        let id = Id::unique(("menurow", m.owner, idx));
        let hit = kit.hit(id, rect, item.enabled, false, if item.enabled { CursorIcon::PointingHand } else { CursorIcon::Default });
        let (label, hint) = menu_parts(&item.label);
        let hot = (hit.hovered || kit.hot_forced(label)) && item.enabled;
        kit.rect(x + 1.0, ry, x + w - 1.0, ry + m.row, Some(if hot { T::LINE } else { T::SURF2 }), None);
        let cur = Some(idx) == m.current;
        let col = if cur { m.accent } else if item.enabled { T::TEXT } else { T::DIM };
        let f = T::mono(10.0, cur);
        let hint_w = if hint.is_empty() { 0.0 } else { T::width(hint, T::mono(9.0, false)) + px(20.0) };
        kit.text_font(x + px(14.0), ry + m.row / 2.0, &T::fit(label, f, w - px(48.0) - hint_w), col.c(), f, "w", None);
        if cur {
            kit.glyph(x + w - px(14.0), ry + m.row / 2.0, "check", m.accent, 9.0, "e");
        } else if !hint.is_empty() {
            // the key that does the same, where the check mark would go
            kit.text(x + w - px(14.0), ry + m.row / 2.0, hint, T::DIM, 9.0, false, "e", None);
            kit.register(id.with("key"), Kind::Mark, &format!("key {hint}"), rect, true);
        }
        kit.register(id, Kind::MenuRow, label, rect, item.enabled);
        if hit.clicked && item.enabled {
            picked = Some(idx);
        }
    }
    let n = m.items.len();
    if n > m.rows {
        let k = m.offset as f32 / (n - m.rows) as f32;
        let th = m.h * m.rows as f32 / n as f32;
        let ty = y + (m.h - th) * k;
        kit.rect(x + w - px(4.0), ty, x + w - px(1.0), ty + th, Some(T::MUTED), None);
    }
    if let Some(i) = picked {
        kit.st.layers.retain(|l| !matches!(&l.kind, LayerKind::Menu(mm) if mm.owner == m.owner));
        kit.st.picks.insert(m.owner, i);
        kit.ctx().request_repaint();
    }
}

fn draw_tip(ui: &mut Ui, st: &mut KitState) {
    let Some(t) = &st.tip else { return };
    if t.hidden || t.since.elapsed() < Duration::from_millis(450) {
        return;
    }
    let (text, at) = (t.text.clone(), t.at);
    let screen = ui.ctx().content_rect();
    let layer = LayerId::new(Order::Tooltip, Id::unique("kit_tip"));
    let mut tui = ui.new_child(UiBuilder::new().layer_id(layer).max_rect(screen));
    tui.set_clip_rect(screen);
    let kit = Kit::new(&mut tui, st, Area::Overlay, View { clip: screen, origin: Pos2::ZERO });
    let f = T::mono(9.0, false);
    let room = px(360.0);
    let pad = px(10.0);
    let b = kit.measure(&text, f, Some(room));
    let (w, h) = (b.width() + 2.0 * pad, b.height() + 2.0 * pad);
    // the tip stays inside the part of the window it was asked in
    let vis = kit.st.views.get(&Area::Content).map(|v| v.clip).unwrap_or(screen);
    let tx = (at.x + px(14.0)).min(vis.max.x.max(screen.max.x) - w - px(8.0));
    let ty = if at.y + px(22.0) + h < screen.max.y { at.y + px(22.0) } else { at.y - h - px(10.0) };
    kit.rect(tx, ty, tx + w, ty + h, Some(T::SURF2), Some(T::LINE));
    kit.text_font(tx + pad, ty + pad, &text, T::TEXT.c(), f, "nw", Some(room));
    st.views.remove(&Area::Overlay);
}

pub fn button_colours(kind: BtnKind, accent: Rgb, hot: bool, enabled: bool) -> (Option<Rgb>, Rgb) {
    let (mut fill, mut ink) = match kind {
        BtnKind::Primary => (Some(accent), ink_on(accent)),
        BtnKind::Danger => (Some(T::WARN), ink_on(T::WARN)),
        BtnKind::Ghost => (if hot { Some(T::SURF) } else { None }, T::TEXT),
        BtnKind::Secondary => (Some(if hot { T::LINE } else { T::SURF2 }), T::TEXT),
    };
    if hot && matches!(kind, BtnKind::Primary | BtnKind::Danger) {
        fill = fill.map(|f| mix(f, Rgb::hex(0xffffff), 0.14));
    }
    if !enabled {
        fill = if kind != BtnKind::Ghost { Some(T::SURF) } else { None };
        ink = T::DIM;
    }
    (fill, ink)
}

// ================================================================ options

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum BtnKind {
    Primary,
    Secondary,
    Ghost,
    Danger,
}

#[derive(Clone, Copy, Debug)]
pub struct Btn<'s> {
    pub glyph: Option<&'s str>,
    pub kind: BtnKind,
    pub accent: Rgb,
    pub h: Option<f32>,
    pub enabled: bool,
    pub tip: &'s str,
    pub size: f32,
    pub progress: Option<f32>,
    pub nav: bool,
    pub key: Option<&'s str>,
}

impl Default for Btn<'_> {
    fn default() -> Self {
        Btn { glyph: None, kind: BtnKind::Secondary, accent: T::AMBER, h: None, enabled: true, tip: "", size: 11.0, progress: None, nav: false, key: None }
    }
}

#[derive(Clone, Copy, Debug)]
pub struct Link<'s> {
    pub glyph: Option<&'s str>,
    pub colour: Rgb,
    pub hot: Rgb,
    pub size: f32,
    pub anchor_e: bool,
    pub nav: bool,
    pub tip: &'s str,
    pub key: Option<&'s str>,
}

impl Default for Link<'_> {
    fn default() -> Self {
        Link { glyph: None, colour: T::MUTED, hot: T::TEXT, size: 9.0, anchor_e: false, nav: false, tip: "", key: None }
    }
}

#[derive(Clone, Copy, Debug)]
pub struct Drop<'s> {
    pub label: Option<&'s str>,
    pub enabled: bool,
    pub changed: bool,
    pub accent: Rgb,
    pub tip: &'s str,
    pub auto_hint: &'s str,
    pub key: Option<&'s str>,
}

impl Default for Drop<'_> {
    fn default() -> Self {
        Drop { label: None, enabled: true, changed: false, accent: T::AMBER, tip: "", auto_hint: "", key: None }
    }
}

#[derive(Clone, Debug)]
pub struct DropAnswer {
    pub picked: Option<String>,
    pub bottom: f32,
    pub hit: Hit,
}

#[derive(Clone, Copy, Debug)]
pub struct Tog<'s> {
    pub enabled: bool,
    pub accent: Rgb,
    pub tip: &'s str,
    pub width: Option<f32>,
    pub key: Option<&'s str>,
}

impl Default for Tog<'_> {
    fn default() -> Self {
        Tog { enabled: true, accent: T::AMBER, tip: "", width: None, key: None }
    }
}

#[derive(Clone, Copy, Debug)]
pub struct TogAnswer {
    /// the new value, when it was flipped this frame
    pub flipped: Option<bool>,
    pub bottom: f32,
    pub hit: Hit,
}

#[derive(Clone, Copy, Debug)]
pub struct Sld<'s> {
    pub enabled: bool,
    pub accent: Rgb,
    pub key: Option<&'s str>,
}

impl Default for Sld<'_> {
    fn default() -> Self {
        Sld { enabled: true, accent: T::AMBER, key: None }
    }
}

#[derive(Clone, Copy, Debug)]
pub struct SldAnswer {
    /// (value, released): Python's on_change(v, final)
    pub changed: Option<(i64, bool)>,
    pub value: i64,
}

#[derive(Clone, Copy, Debug)]
pub struct Fld<'s> {
    pub glyph: Option<&'s str>,
    /// Enter (and Down, see `down`) answer `entered`
    pub enter: bool,
    /// the Down arrow answers `entered` too. None means only in a search
    /// box, where Down goes from the box into the results; in the
    /// save-profile dialog it saved the profile.
    pub down: Option<bool>,
    pub key: Option<&'s str>,
}

impl Default for Fld<'_> {
    fn default() -> Self {
        Fld { glyph: Some("search"), enter: true, down: None, key: None }
    }
}

#[derive(Clone, Copy, Debug, Default)]
pub struct FieldAnswer {
    pub changed: bool,
    pub entered: bool,
    pub focused: bool,
    pub bottom: f32,
    pub edit_id: Option<Id>,
}

#[derive(Clone, Copy, Debug)]
pub struct Menu {
    pub opener: Option<Id>,
    pub width: Option<f32>,
    pub current: Option<usize>,
    pub accent: Rgb,
    pub max_rows: usize,
}

impl Default for Menu {
    fn default() -> Self {
        Menu { opener: None, width: None, current: None, accent: T::AMBER, max_rows: 10 }
    }
}
