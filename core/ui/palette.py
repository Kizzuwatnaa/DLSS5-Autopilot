"""Ctrl+K and the What's new card - two overlays the shell opens over the page.

The palette is one search box over everything a person can go to: the
pages, the games by name, what the game page on screen can do right now
(the same controller methods its buttons call) and the help menu's rows.
The card names what 3.0 added, once, the first start after an update.

Both sit on the kit's layer stack, so they close the way every other panel
does: Esc, a click outside, the control that opened them (a second Ctrl+K).

The twin is rust/crates/ui/src/palette.rs: the same rows, the same order,
the same matching.
"""
from __future__ import annotations

import tkinter as tk
from typing import Callable, NamedTuple

from ..i18n import t
from . import theme as T
from .kit import Layer

# The version the What's new card describes. The card shows once for it
# (prefs "whats_new" holds the version it was shown for); a later release
# with nothing new to name keeps this and shows nothing.
WHATS_NEW = "3.0"


# ================================================================ the hook
class GameAction(NamedTuple):
    """One thing the game page can do, as a palette row.

    label(f) and shown(f) read the facts (game_facts); run(app) calls the
    controller method the page's button calls."""
    id: str
    label: Callable[[dict], str]
    glyph: str
    shown: Callable[[dict], bool]
    run: Callable[[object], None]


def _settings(a) -> None:
    """Open the settings (the Rust twin sends OpenSettings, which only opens)."""
    page = getattr(a, "game_page", None)
    if page is not None and not getattr(page, "settings_open", False):
        page.toggle_settings()


# The game page's buttons for the state on screen, in the order the page
# draws them (gamepage._actions, then _features). A row the page would draw
# greyed out is not offered.
GAME_ACTIONS: list[GameAction] = [
    GameAction("stop", lambda f: t("btn.stop"), "close", lambda f: f["autopilot"],
               lambda a: a.stop_autopilot()),
    GameAction("open_player", lambda f: t("btn.open_player"), "play",
               lambda f: not f["busy"] and f["video"] and f["installed"], lambda a: a.video_launch()),
    GameAction("update", lambda f: t("btn.update_n", n=f["stale"]), "download",
               lambda f: not f["busy"] and not f["video"] and f["installed"] and f["stale"] > 0
               and not f["entering"] and f["ok"], lambda a: a.install()),
    GameAction("play", lambda f: t("btn.play"), "play",
               lambda f: not f["busy"] and not f["video"] and f["installed"] and not f["launching"],
               lambda a: a.start_game()),
    GameAction("did_it_work", lambda f: t("btn.did_it_work"), "check",
               lambda f: not f["busy"] and not f["video"] and f["installed"], lambda a: a.diagnose()),
    GameAction("install_again", lambda f: t("btn.install_again"), "download",
               lambda f: not f["busy"] and f["installed"] and not f["entering"]
               and (f["video"] or (f["stale"] == 0 and f["ok"])), lambda a: a.install()),
    GameAction("install", lambda f: t("btn.install"), "download",
               lambda f: not f["busy"] and not f["installed"] and not f["entering"]
               and (f["video"] or f["ok"]), lambda a: a.install()),
    GameAction("autopilot", lambda f: t("btn.autopilot"), "pilot",
               lambda f: not f["busy"] and not f["video"] and not f["installed"] and not f["entering"]
               and f["ok"], lambda a: a.autopilot()),
    # 3.0: the page's fix offers (repair after a game update, the versions
    # that worked), then its feature row, then the launch-arguments row's
    # links - each only where the page shows it
    GameAction("repair", lambda f: t("btn.repair"), "download",
               lambda f: not f["busy"] and bool(f.get("repair")), lambda a: a.repair()),
    GameAction("rollback", lambda f: t("btn.rollback_worked"), "back",
               lambda f: not f["busy"] and bool(f.get("rollback")), lambda a: a.rollback()),
    GameAction("settings", lambda f: t("btn.settings"), "gear",
               lambda f: not f["busy"] and not f["entering"], _settings),
    GameAction("uninstall", lambda f: t("btn.uninstall"), "trash",
               lambda f: not f["busy"] and f["installed"] and not f["any_busy"], lambda a: a.uninstall()),
    GameAction("before_after", lambda f: t("btn.before_after"), "compare",
               lambda f: f["installed"], lambda a: a.compare()),
    GameAction("bench", lambda f: t("btn.bench"), "chip",
               lambda f: not f["busy"] and bool(f.get("bench")), lambda a: a.run_benchmark()),
    GameAction("card", lambda f: t("btn.share_card"), "camera",
               lambda f: not f["busy"] and f["installed"] and not f["video"], lambda a: a.make_card()),
    GameAction("clip", lambda f: t("btn.record_clip"), "video",
               lambda f: not f["busy"] and bool(f.get("clip")), lambda a: a.record_clip()),
    GameAction("copy_code", lambda f: t("btn.copy_code"), "copy",
               lambda f: not f["busy"] and bool(f.get("code")) and not f["video"], lambda a: a.copy_code()),
    GameAction("paste_code", lambda f: t("btn.paste_code"), "copy",
               lambda f: not f["any_busy"] and bool(f.get("code")) and not f["video"], lambda a: a.paste_code()),
    GameAction("steam", lambda f: t("btn.add_to_steam"), "play",
               lambda f: not f["any_busy"] and not f["video"], lambda a: a.steam_shortcut()),
    GameAction("copy_line", lambda f: t("btn.copy_line"), "copy",
               lambda f: not f["busy"] and not f["video"], lambda a: a.copy_launch("line")),
    GameAction("copy_playnite", lambda f: t("btn.copy_playnite"), "copy",
               lambda f: not f["busy"] and not f["video"], lambda a: a.copy_launch("playnite")),
    GameAction("what_will_happen", lambda f: t("btn.what_will_happen"), "info",
               lambda f: True, lambda a: a.preview()),
    GameAction("open_folder", lambda f: t("btn.open_folder"), "folder",
               lambda f: True, lambda a: a.open_folder()),
]


def add_game_action(action: GameAction, before: str | None = None) -> None:
    """Add (or replace, by id) a game action; `before` puts it ahead of that id."""
    GAME_ACTIONS[:] = [x for x in GAME_ACTIONS if x.id != action.id]
    ids = [x.id for x in GAME_ACTIONS]
    GAME_ACTIONS.insert(ids.index(before) if before in ids else len(GAME_ACTIONS), action)


BUSY_ACTIONS = ("installing", "autopilot", "stopping", "diagnosing", "uninstalling", "preview",
                "checking", "dlss", "remix")


def _asked(a, name: str) -> bool:
    """A controller offer (repair_offer, bench_offer, ...); False when it raises."""
    try:
        f = getattr(a, name, None)
        return bool(f()) if callable(f) else False
    except Exception:
        return False


def game_facts(a, g) -> dict:
    """What GAME_ACTIONS decide on, read the way gamepage._actions reads it."""
    busy = bool(getattr(a, "busy", False) and getattr(a, "action", "") in BUSY_ACTIONS)
    try:
        stale = int(a.stale.get(str(g.install_dir), 0) or 0)
    except (AttributeError, TypeError, ValueError):
        stale = 0
    return {
        "installed": bool(getattr(g, "installed", False)),
        "video": getattr(g, "kind", "") == "video",
        "busy": busy,
        "autopilot": busy and getattr(a, "action", "") == "autopilot",
        "entering": bool(getattr(a, "entering", False) or getattr(a, "support", None) is None),
        "ok": bool((getattr(a, "entry", {}) or {}).get("ok", (True, ""))[0]),
        "stale": stale,
        "launching": bool(getattr(a, "launching", False)),
        "any_busy": bool(getattr(a, "busy", False)),
        "repair": _asked(a, "repair_offer"),
        "rollback": _asked(a, "rollback_offer"),
        "bench": _asked(a, "bench_offer"),
        "clip": _asked(a, "clip_offer"),
        "code": getattr(a, "support", None) is not None,
    }


def game_rows(a, g) -> list:
    f = game_facts(a, g)
    out = []
    for act in GAME_ACTIONS:
        try:
            if act.shown(f):
                out.append(Item(act.glyph, act.label(f), t("palette.action"), lambda act=act: act.run(a)))
        except Exception:
            continue
    return out


# ================================================================ rows
class Item(NamedTuple):
    glyph: str
    label: str
    hint: str
    run: Callable[[], None]
    searched: bool = False          # listed only once something is typed (the games)


def matches(items: list, query: str, limit: int = 60) -> list:
    """Every word of the query inside the label, case ignored. A label that
    starts with the query first, then one with a word that starts with its
    first word, then the rest - each in the order it came."""
    q = " ".join(query.lower().split())
    if not q:
        return [x for x in items if not x.searched][:limit]
    words = q.split()
    ranked = []
    for i, x in enumerate(items):
        low = x.label.lower()
        if not all(w in low for w in words):
            continue
        rank = 0 if low.startswith(q) else (1 if any(p.startswith(words[0]) for p in low.split()) else 2)
        ranked.append((rank, i, x))
    ranked.sort(key=lambda r: (r[0], r[1]))
    return [x for _r, _i, x in ranked[:limit]]


# ================================================================ the palette
class Palette:
    """The search box and its list, under the top edge of the page."""
    TAG = "palette"
    MAX_ROWS = 8

    def __init__(self, shell, items: list):
        self.shell, self.kit, self.c = shell, shell.kit, shell.content
        self.items = items
        self.shown: list = []
        self.sel = 0
        self.offset = 0
        c = self.c
        vx1, vy1 = c.canvasx(0), c.canvasy(0)
        vw, vh = max(1, c.winfo_width()), max(1, c.winfo_height())
        self.w = max(T.px(320), min(T.px(680), vw - T.px(48)))
        self.x = vx1 + max(T.px(8), (vw - self.w) // 2)
        self.y = vy1 + max(T.px(12), min(T.px(80), vh // 8))
        self.row = T.px(36)
        self.top = T.px(68)                  # the field and its margin
        room = vy1 + vh - self.y - self.top - T.px(20)
        self.rows = max(2, min(self.MAX_ROWS, int(room // self.row)))
        layer = Layer(self.TAG, self._close)
        layer.wheel = self._wheel
        self.layer = layer
        self.kit.push(layer)
        # a real Entry always paints over canvas items: hide the page's own
        # boxes under the palette while it is open (kit.Menu does the same)
        bottom = self.y + self.top + self.rows * self.row + T.px(12)
        self.covered = [i for i in c.find_overlapping(self.x, self.y, self.x + self.w, bottom)
                        if c.type(i) == "window" and c.itemcget(i, "state") != "hidden"]
        for i in self.covered:
            c.itemconfigure(i, state="hidden")
        self.bg = c.create_rectangle(self.x, self.y, self.x + self.w, bottom, fill=T.SURF2,
                                     outline=T.LINE, tags=(self.TAG,))
        self.field = self.kit.field(self.x + T.px(14), self.y + T.px(14), self.w - T.px(28),
                                    t("palette.placeholder"), on_change=lambda _s: self._filter(),
                                    on_enter=self._enter, tags=(self.TAG,), down=False)
        e = self.field.entry
        e.bind("<Escape>", lambda _e: (self.shell.close_palette(), "break")[1])
        e.bind("<Down>", lambda _e: (self._move(1), "break")[1])
        e.bind("<Up>", lambda _e: (self._move(-1), "break")[1])
        e.bind("<Next>", lambda _e: (self._move(self.rows), "break")[1])
        e.bind("<Prior>", lambda _e: (self._move(-self.rows), "break")[1])
        self.field.focus()
        self._filter()

    # ------------------------------------------------------------ state
    def _filter(self) -> None:
        self.shown = matches(self.items, self.field.get())
        self.sel, self.offset = 0, 0
        self._draw()

    def _move(self, d: int) -> None:
        if not self.shown:
            return
        self.sel = max(0, min(len(self.shown) - 1, self.sel + d))
        if self.sel < self.offset:
            self.offset = self.sel
        elif self.sel >= self.offset + self.rows:
            self.offset = self.sel - self.rows + 1
        self._draw()

    def _wheel(self, e) -> bool:
        """The wheel scrolls the list, never the page under it."""
        if len(self.shown) > self.rows:
            step = -1 if e.delta > 0 else 1
            self.offset = max(0, min(len(self.shown) - self.rows, self.offset + step))
            self.sel = max(self.offset, min(self.offset + self.rows - 1, self.sel))
            self._draw()
        return True

    def _click(self, item: Item) -> None:
        self.kit._handled = True             # the canvas' own press handler leaves it
        self._run(item)

    def _enter(self) -> None:
        if self.shown:
            self._run(self.shown[self.sel])

    def _run(self, item: Item) -> None:
        self.shell.close_palette()
        # after the key or the press, never inside it (a modal opened in a
        # press does not show on Windows)
        self.c.after(1, item.run)

    # ------------------------------------------------------------ drawing
    def _draw(self) -> None:
        c, tag = self.c, self.TAG
        c.delete("palrows")
        x, w, row = self.x, self.w, self.row
        y0 = self.y + self.top
        n = min(self.rows, max(1, len(self.shown) - self.offset))
        c.coords(self.bg, x, self.y, x + w, y0 + n * row + T.px(10))
        if not self.shown:
            c.create_text(x + T.px(28), y0 + row / 2, text=t("palette.none"), font=T.mono(10),
                          fill=T.DIM, anchor="w", tags=(tag, "palrows"))
            c.tag_raise(tag)
            return
        self._rects = {}
        for i in range(self.offset, min(len(self.shown), self.offset + self.rows)):
            it = self.shown[i]
            ry = y0 + (i - self.offset) * row
            rt = f"palrow{i}"
            tags = (tag, "palrows", rt)
            r = c.create_rectangle(x + T.px(6), ry, x + w - T.px(6), ry + row,
                                   fill=T.LINE if i == self.sel else T.SURF2, outline="", tags=tags)
            self._rects[i] = r
            self.kit.glyph(x + T.px(28), ry + row / 2, it.glyph, T.AMBER if i == self.sel else T.DIM, 11,
                           tags=tags)
            hint_w = T.width(it.hint, T.mono(9)) if it.hint else 0
            c.create_text(x + T.px(52), ry + row / 2,
                          text=T.fit(it.label, T.mono(10), w - T.px(90) - hint_w), font=T.mono(10),
                          fill=T.TEXT, anchor="w", tags=tags)
            if it.hint:
                c.create_text(x + w - T.px(20), ry + row / 2, text=it.hint, font=T.mono(9), fill=T.DIM,
                              anchor="e", tags=tags)
            self.kit.registry[rt] = ("palette", it.label)
            self.kit.hover(rt, lambda i=i: self._hot(i))
            self.kit._bind(rt, "<Button-1>", lambda _e, it=it: self._click(it), role="click")
        if len(self.shown) > self.rows:
            k = self.offset / (len(self.shown) - self.rows)
            th = self.rows * row * self.rows / len(self.shown)
            ty = y0 + (self.rows * row - th) * k
            c.create_rectangle(x + w - T.px(4), ty, x + w - T.px(1), ty + th, fill=T.MUTED, outline="",
                               tags=(tag, "palrows"))
        c.tag_raise(tag)

    def _hot(self, i: int) -> None:
        """The pointer picks the row it rests on; recoloured in place, a
        redraw would delete the item under the pointer."""
        self.sel = i
        for j, r in self._rects.items():
            try:
                self.c.itemconfigure(r, fill=T.LINE if j == i else T.SURF2)
            except tk.TclError:
                pass

    def _close(self, _animate) -> None:
        c = self.c
        c.delete(self.TAG)
        for i in self.covered:
            try:
                c.itemconfigure(i, state="normal")
            except tk.TclError:
                pass
        self.kit.prune()                     # the Entry goes with its items
        try:
            c.focus_set()
        except tk.TclError:
            pass
        if self.shell.palette is self:
            self.shell.palette = None


# ================================================================ What's new
def whats_new_rows(shell) -> list:
    """(heading, [(name, words, action label, command)]) - the game page's new
    parts first (they have no single place to open from), then the window's."""
    from .. import i18n
    langs = ", ".join(label for code, label in i18n.choices() if code != "auto")
    game = [(t("whatsnew.probe"), t("whatsnew.probe_text"), "", None),
            (t("whatsnew.bench"), t("whatsnew.bench_text"), "", None),
            (t("whatsnew.share"), t("whatsnew.share_text"), "", None),
            (t("whatsnew.code"), t("whatsnew.code_text"), "", None),
            (t("whatsnew.worked"), t("whatsnew.worked_text"), "", None),
            (t("whatsnew.diag"), t("whatsnew.diag_text"), "", None)]
    window = [(t("nav.captures"), t("whatsnew.captures_text"), t("whatsnew.open"),
               lambda: shell.show("captures")),
              (t("nav.deck"), t("whatsnew.deck_text"), t("whatsnew.open"), lambda: shell.show("deck")),
              (t("whatsnew.lang"), langs, t("whatsnew.choose"),
               lambda: shell.on_language and shell.on_language()),
              ("ctrl+k", t("keys.ctrl_k"), t("whatsnew.open"), shell.open_palette)]
    return [(t("whatsnew.on_game"), game), (t("whatsnew.window"), window)]


class WhatsNew:
    """A card over the page: a name, a few words, and where there is one
    place to open it from, that place."""
    TAG = "whatsnew"

    def __init__(self, shell):
        self.shell, self.kit, self.c = shell, shell.kit, shell.content
        c, k = self.c, self.kit
        vx1, vy1 = c.canvasx(0), c.canvasy(0)
        vw, vh = max(1, c.winfo_width()), max(1, c.winfo_height())
        w = max(T.px(360), min(T.px(780), vw - T.px(48)))
        x = vx1 + max(T.px(8), (vw - w) // 2)
        y = vy1 + T.px(24)
        tags = (self.TAG,)
        layer = Layer(self.TAG, self._close)
        layer.wheel = self._wheel            # the page does not scroll under it
        k.push(layer)
        groups = whats_new_rows(shell)
        f_name, f_text, f_act = T.mono(10, True), T.mono(9), T.mono(9)
        pad = T.px(32)
        names = [n for _h, rows in groups for n, _x, _a, _c in rows]
        acts = [a for _h, rows in groups for _n, _x, a, _c in rows if a]
        act_w = max((T.width(a, f_act) for a in acts), default=0) + T.px(30)
        name_w = min(int(w * 0.4), max(T.width(n, f_name) for n in names) + T.px(28))
        room = w - 2 * pad - name_w - act_w
        bg = c.create_rectangle(x, y, x + w, y + 10, fill=T.SURF2, outline=T.LINE, tags=tags)
        k.text(x + pad, y + T.px(36), t("whatsnew.title"), T.TEXT, 12, True, tags=tags)
        k.link(x + w - T.px(16), y + T.px(34), "", self.shell.close_whats_new, glyph="close",
               colour=T.DIM, anchor="e", tags=tags)
        ty = y + T.px(72)
        for heading, rows in groups:
            k.text(x + pad, ty, heading, T.DIM, 9, tags=tags)
            ty += T.px(14)
            for name, words, act, cmd in rows:
                top = ty
                n = c.create_text(x + pad, top + T.px(10), text=name, font=f_name, fill=T.TEXT, anchor="nw",
                                  width=name_w - T.px(16), tags=tags)
                d = c.create_text(x + pad + name_w, top + T.px(11), text=words, font=f_text, fill=T.MUTED,
                                  anchor="nw", width=room, tags=tags)
                bottom = max(c.bbox(n)[3], c.bbox(d)[3])
                if act and cmd:
                    k.link(x + w - pad, top + T.px(19), act, (lambda cmd=cmd: self._go(cmd)),
                           colour=T.AMBER, hot=T.TEXT, anchor="e", tags=tags)
                ty = max(top + T.px(38), bottom + T.px(10))
                c.create_line(x + pad, ty, x + w - pad, ty, fill=T.LINE, tags=tags)
            ty += T.px(22)
        c.coords(bg, x, y, x + w, ty + T.px(8))
        c.tag_raise(self.TAG)
        self.rect = (x, y, x + w, ty + T.px(8))
        # taller than the window (a short window, a large scale): the wheel
        # moves the card up until its last row shows
        self.room = vy1 + vh - T.px(16) - self.rect[3]
        self._thumb()
        # the page's own boxes would paint through the card
        self.covered = [i for i in c.find_overlapping(*self.rect)
                        if c.type(i) == "window" and c.itemcget(i, "state") != "hidden"]
        for i in self.covered:
            c.itemconfigure(i, state="hidden")

    def _thumb(self) -> None:
        """Where the view is in a card taller than it, at the window's edge
        (the card itself moves, so the thumb is not part of it)."""
        c, thumb = self.c, self.TAG + "_thumb"
        c.delete(thumb)
        if self.room >= 0:
            return
        top = c.canvasy(0) + T.px(24)
        track = c.winfo_height() - T.px(40)
        full = self.rect[3] - self.rect[1]
        th = max(T.px(24), track * track / full)
        k = (top - self.rect[1]) / -self.room
        y = top + (track - th) * k
        x = self.rect[2] - T.px(5)
        c.create_rectangle(x, y, x + T.px(3), y + th, fill=T.MUTED, outline="", tags=(thumb,))

    def _wheel(self, e) -> bool:
        if self.room < 0:
            moved = self.rect[1] - (self.c.canvasy(0) + T.px(24))
            dy = max(self.room - moved, min(-moved, int(e.delta / 120 * T.px(60))))
            if dy:
                self.c.move(self.TAG, 0, dy)
                self.rect = (self.rect[0], self.rect[1] + dy, self.rect[2], self.rect[3] + dy)
                self._thumb()
        return True

    def _go(self, cmd) -> None:
        self.shell.close_whats_new()
        cmd()

    def _close(self, _animate) -> None:
        c = self.c
        c.delete(self.TAG)
        c.delete(self.TAG + "_thumb")
        for i in self.covered:
            try:
                c.itemconfigure(i, state="normal")
            except tk.TclError:
                pass
        if self.shell.whats_new is self:
            self.shell.whats_new = None
