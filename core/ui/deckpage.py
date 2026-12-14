"""The deck page: DLSS 5 on a Steam Deck.

Three things, in the order a Deck owner needs them: the route on the Deck
itself (experimental, the estimate in frames per second, the command that
installs it, whose work it is), which frame generation the route uses per
graphics API (_research/DECK-FG.md), and the side route of streaming a game
from this PC through Sunshine or Apollo (core/stream.py).

On a Steam Deck the window opens here (app._open_start, on_deck()). The
streaming server is read on a worker: detect() looks at services, the
process list and file versions.
"""
from __future__ import annotations

import os
import threading
import webbrowser

from .. import stream
from ..i18n import t
from . import ctl_media as CM
from . import theme as T
from .shell import Page

TRACKING = "https://github.com/Kizzuwatnaa/DLSS5-Autopilot/issues/1099"
DLSSNR_AMD = "https://github.com/TheAutomatic/DLSSNR-AMD/tree/dlssnr_rdna2_port_evaluation"
LINUX_DL = "https://github.com/Kizzuwatnaa/DLSS5-Autopilot/releases/latest"
DECKY_LSFG = "https://github.com/xXJSONDeruloXx/decky-lsfg-vk"
APOLLO = "https://github.com/ClassicOldSong/Apollo"
SUNSHINE = "https://github.com/LizardByte/Sunshine"
COMMAND = "dlss5-autopilot-linux deck install <game>"

# README roadmap: estimate for a game at 40 fps, not measured on a Deck yet
FPS = ("24-26 fps", "30-32 fps", "61-63 fps", "33-34 fps", "66-68 fps")


def fps_cells():
    """The estimate strip: (label, value), labels in the window's language."""
    fg = t("deck.fps_fg")
    return list(zip((t("deck.fps_nr"), t("deck.fps_2nd"), fg, t("deck.fps_3rd"), fg), FPS))


def fg_rows():
    """Which frame generation the Deck route uses, per graphics API."""
    return (("dx12", t("deck.fg_dx12")), ("dx11 / vulkan", t("deck.fg_lsfg")))


def on_deck() -> bool:
    """This machine is a Steam Deck (DMI board or product name). DLSS5_DECK=1
    or 0 decides it for a test."""
    force = os.environ.get("DLSS5_DECK")
    if force in ("0", "1"):
        return force == "1"
    product = board = ""
    try:
        if os.name == "nt":
            import winreg
            with winreg.OpenKey(winreg.HKEY_LOCAL_MACHINE, r"HARDWARE\DESCRIPTION\System\BIOS") as k:
                for name in ("SystemProductName", "BaseBoardProduct"):
                    try:
                        v = str(winreg.QueryValueEx(k, name)[0])
                    except OSError:
                        v = ""
                    if name == "SystemProductName":
                        product = v
                    else:
                        board = v
        else:
            for name in ("product_name", "board_name"):
                try:
                    with open(f"/sys/class/dmi/id/{name}", encoding="utf8", errors="replace") as f:
                        v = f.read()
                except OSError:
                    v = ""
                if name == "product_name":
                    product = v
                else:
                    board = v
    except OSError:
        return False
    return CM.is_deck(product, board)


def read_server():
    """(servers, the one shown or None, its listed game folders, notes) - on a worker."""
    try:
        servers = stream.detect()
    except Exception:
        servers = []
    pick = next((s for s in servers if s.running), servers[0] if servers else None)
    listed: list[str] = []
    if pick is not None:
        try:
            with open(pick.apps, "rb") as f:
                listed = CM.stream_listed(f.read().decode("utf-8-sig", "replace"))
        except OSError:
            listed = []
    try:
        notes = stream.notes(pick)
    except Exception:
        notes = []
    return servers, pick, listed, notes


class DeckPage(Page):
    name = "deck"
    rail = 5

    def __init__(self, shell, app):
        super().__init__(shell)
        self.app = app
        self.server = None          # None: not read yet; else (servers, pick, listed, notes)
        self.reading = False
        self.pick_game = ""         # install folder picked in the dropdown
        self.busy = False

    def shown(self) -> None:
        self.read()

    def read(self) -> None:
        if self.reading:
            return
        self.reading = True

        def work():
            self.app.q.put(("deckread", read_server()))
        threading.Thread(target=work, daemon=True).start()

    def got(self, payload) -> None:
        self.server, self.reading = payload, False
        if self.shell.page is self:
            self.shell.redraw()

    # ------------------------------------------------------------ actions
    def _games(self):
        return [g for g in (self.app.all_games or []) if getattr(g, "exe", None)]

    def _game(self):
        return next((g for g in self._games() if str(g.folder) == self.pick_game), None)

    def change(self, add: bool, game=None) -> None:
        """Add or remove a game in the server's app list, on a worker."""
        if self.server is None or self.server[1] is None or self.busy:
            return
        g = game or self._game()
        if g is None:
            return
        server = self.server[1]
        self.busy = True
        self.shell.redraw()

        def work():
            try:
                ch = stream.add_game(g, server) if add else stream.remove_game(g, server)
            except Exception as e:
                ch = stream.Change(False, "refused", f"{type(e).__name__}: {e}")
            self.app.q.put(("deckchange", (g.name, ch)))
        threading.Thread(target=work, daemon=True).start()

    def changed(self, payload) -> None:
        name, ch = payload
        self.busy = False
        tag = "ok" if ch.ok else "warn"
        self.app.write(f"> {name}: {ch.message}", tag)
        self.shell.status(ch.message)
        if ch.action == "admin":
            self.shell.info("deck", ch.message + "\n\n" + "\n".join(f"{i}. {s}" for i, s in enumerate(ch.steps, 1)))
        elif not ch.ok:
            self.shell.info("deck", ch.message)
        self.read()
        self.shell.redraw()

    def copy_command(self) -> None:
        done = self.app._to_clipboard(COMMAND)
        self.shell.status(t("deck.copied") if done else t("deck.no_clipboard"))

    # ------------------------------------------------------------ drawing
    def draw(self, width: int) -> int:
        c, k = self.c, self.kit
        tags = ("page",)
        pad = T.px(44)
        w = min(width - 2 * pad, T.px(1100))
        k.text(pad, T.px(50), t("title.deck"), T.TEXT, 22, True, tags=tags)
        k.text(pad + T.px(2), T.px(84), t("deck.sub"), T.MUTED, 10, tags=tags)
        y = T.px(130)

        # --- on the Deck itself: the main route, experimental
        y = self._head(pad, y, w, t("deck.on_deck"), t("deck.experimental"), T.UNTRIED)
        y = self._strip(pad, y, w, fps_cells())
        k.text(pad, y, T.fit(t("deck.estimate"), T.mono(9), w), T.DIM, 9, tags=tags)
        y += T.px(34)
        bw = T.width(COMMAND, T.mono(10)) + T.px(40)
        c.create_rectangle(pad, y, pad + bw, y + T.px(40), fill=T.SURF, outline=T.LINE, tags=tags)
        k.text(pad + T.px(20), y + T.px(20), COMMAND, T.TEXT, 10, tags=tags)
        copy = t("deck.copy")
        k.button(pad + bw + T.px(12), y + T.px(1), max(T.px(110), T.width(copy, T.mono(10)) + T.px(60)), copy,
                 self.copy_command, glyph="copy", h=T.px(38), size=10, tags=tags, tip=t("deck.copy_tip"))
        y += T.px(62)
        body = c.create_text(pad, y, text=t("deck.credit"), font=T.mono(9), fill=T.MUTED, anchor="nw",
                             width=w, tags=tags)
        box = c.bbox(body)
        y = (box[3] if box else y + T.px(20)) + T.px(22)
        x = pad
        for label, url in ((t("deck.results"), TRACKING), ("DLSSNR-AMD", DLSSNR_AMD),
                           (t("deck.linux"), LINUX_DL)):
            _tag, wid = k.link(x, y, label, lambda u=url: webbrowser.open(u), glyph="link", colour=T.AMBER,
                               tags=tags)
            x += wid + T.px(30)
        y += T.px(54)

        # --- frame generation
        y = self._section(pad, y, w, t("deck.fg"))
        for api, what in fg_rows():
            k.text(pad, y, api, T.TEXT, 10, True, tags=tags)
            k.text(pad + T.px(170), y, T.fit(what, T.mono(9), w - T.px(170)), T.MUTED, 9, tags=tags)
            y += T.px(30)
        k.text(pad, y, T.fit(t("deck.fg_off"), T.mono(9), w), T.DIM, 9, tags=tags)
        y += T.px(30)
        k.link(pad, y, "decky-lsfg-vk", lambda: webbrowser.open(DECKY_LSFG), glyph="link", colour=T.AMBER,
               tags=tags)
        y += T.px(54)

        # --- streaming from this PC: a side route
        y = self._section(pad, y, w, t("deck.stream"), t("deck.side"))
        y = self._stream(pad, y, w)
        return y + T.px(40)

    def _stream(self, pad, y, w) -> int:
        c, k, tags = self.c, self.kit, ("page",)
        if self.server is None:
            k.text(pad, y, t("deck.looking"), T.DIM, 9, tags=tags)
            return y + T.px(30)
        servers, pick, listed, notes = self.server
        if pick is None:
            self._square(pad, y, T.DIM)
            k.text(pad + T.px(18), y, t("deck.no_server"), T.MUTED, 10, tags=tags)
            y += T.px(36)
            x = pad
            for label, url in ((t("deck.get", name="Apollo"), APOLLO), (t("deck.get", name="Sunshine"), SUNSHINE)):
                _tag, wid = k.link(x, y, label, lambda u=url: webbrowser.open(u), glyph="download",
                                   colour=T.AMBER, tags=tags)
                x += wid + T.px(30)
            y += T.px(44)
        else:
            colour = T.OK if pick.running else T.AMBER
            self._square(pad, y, colour)
            name = f"{pick.kind} {pick.version}".strip()
            k.text(pad + T.px(18), y, name, T.TEXT, 10, True, tags=tags)
            k.text(pad + T.px(30) + T.width(name, T.mono(10, True)), y,
                   t("deck.running") if pick.running else t("deck.not_running"), colour, 10, tags=tags)
            y += T.px(40)
            games = self._games()
            if games:
                shown = getattr(self.app, "shown_name", lambda g: g.name)
                opts = [(str(g.folder), shown(g)) for g in games]
                if self.pick_game not in [o[0] for o in opts]:
                    self.pick_game = opts[0][0]
                dw = min(T.px(420), w - T.px(250))
                k.dropdown(pad, y, dw, self.pick_game, opts, self._picked, tags=tags,
                           enabled=not self.busy)
                lab = t("deck.add", server=pick.kind)
                k.button(pad + dw + T.px(12), y, T.width(lab, T.mono(10, True)) + T.px(60), lab,
                         lambda: self.change(True), glyph="add", h=T.px(38), size=10, tags=tags,
                         enabled=not self.busy, tip=t("deck.add_tip", server=pick.kind))
                y += T.px(60)
            else:
                k.text(pad, y, t("deck.no_games"), T.DIM, 9, tags=tags)
                y += T.px(34)
            by_dir = {str(g.folder): g for g in games}
            for key in listed:
                g = by_dir.get(key)
                label = getattr(self.app, "shown_name", lambda g: g.name)(g) if g is not None else key
                k.glyph(pad, y, "check", T.OK, 10, anchor="w", tags=tags)
                k.text(pad + T.px(22), y, T.fit(label, T.mono(10), T.px(460)), T.TEXT, 10, tags=tags)
                if g is not None:
                    k.link(pad + T.px(500), y, t("deck.remove"), lambda gg=g: self.change(False, gg), glyph="trash",
                           colour=T.MUTED, tags=tags, tip=t("deck.remove_tip", server=pick.kind))
                y += T.px(30)
            if listed:
                y += T.px(10)
        if notes:
            k.text(pad, y, t("deck.steps"), T.MUTED, 9, True, tags=tags)
            y += T.px(26)
            for i, line in enumerate(notes, 1):
                k.text(pad, y, f"{i}.", T.DIM, 9, anchor="nw", tags=tags)
                item = c.create_text(pad + T.px(26), y, text=line, font=T.mono(9), fill=T.MUTED, anchor="nw",
                                     width=w - T.px(26), tags=tags)
                box = c.bbox(item)
                y = (box[3] if box else y + T.px(18)) + T.px(8)
        return y + T.px(10)

    def _picked(self, v) -> None:
        self.pick_game = v
        self.shell.redraw()

    # ------------------------------------------------------------ pieces
    def _square(self, x, y, colour) -> None:
        self.c.create_rectangle(x, y - T.px(4), x + T.px(8), y + T.px(4), fill=colour, outline="",
                                tags=("page",))

    def _section(self, pad, y, w, head, tag="") -> int:
        k, tags = self.kit, ("page",)
        f = T.mono(9, True)
        k.text(pad, y, head, T.MUTED, 9, True, tags=tags)
        x = pad + T.width(head, f) + T.px(14)
        if tag:
            k.text(x, y, tag, T.DIM, 8, tags=tags)
            x += T.width(tag, T.mono(8)) + T.px(14)
        self.c.create_line(x, y, pad + w, y, fill=T.LINE, tags=tags)
        return y + T.px(34)

    def _head(self, pad, y, w, head, state, colour) -> int:
        k, tags = self.kit, ("page",)
        k.text(pad, y, head, T.TEXT, 12, True, tags=tags)
        x = pad + T.width(head, T.mono(12, True)) + T.px(20)
        self._square(x, y, colour)
        k.text(x + T.px(16), y, state, T.MUTED, 10, tags=tags)
        return y + T.px(30)

    def _strip(self, pad, y, w, cells) -> int:
        """Readouts in one framed strip: a small label over a value."""
        c, k, tags = self.c, self.kit, ("page",)
        lab, val = T.mono(8), T.mono(11, True)
        cpad, h = T.px(16), T.px(56)
        x, top, row_start = pad, y, True
        for label, value in cells:
            cw = max(T.width(value, val), T.width(label, lab)) + 2 * cpad
            if not row_start and x + cw > pad + w:
                x, y = pad, y + h
            if not row_start and x > pad:
                c.create_line(x, y + T.px(10), x, y + h - T.px(10), fill=T.LINE, tags=tags)
            k.text(x + cpad, y + T.px(17), label, T.DIM, 8, tags=tags)
            k.text(x + cpad, y + T.px(38), value, T.TEXT, 11, True, tags=tags)
            x += cw
            row_start = False
        right = pad + w if y > top else x
        c.create_rectangle(pad, top, right, y + h, outline=T.LINE, tags=tags)
        return y + h + T.px(22)
