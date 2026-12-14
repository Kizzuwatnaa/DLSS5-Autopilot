"""The vr page: DLSS 5 on what the headset shows, and what that needs.

A VR game on OpenXR draws the headset's picture through the OpenXR runtime;
the window on the desktop is a mirror of it. A proxy DLL or the Vulkan layer
reaches that mirror only, so the headset sees nothing (issue #33). ReShade 6
ships an OpenXR API layer, and that layer is the one thing that reaches the
picture the eyes get - registered once per user, not per game.

This page is the whole of that in one place: whether the layer is registered
and by whom, which games in the library carry OpenXR's own loader (the only
hard evidence a game goes through OpenXR at all), what is still unproven,
and the way to take the registration out again. Installing it stays where
installs live - the game's own page, the 'VR headset' box - because it is an
install like any other.

Nobody here has a headset. Every line on this page says what is known and
what is not, and asks for the report that would settle it.
"""
from __future__ import annotations

import threading
import time
import webbrowser

from .. import openxr, prefs
from ..i18n import t, tn
from . import theme as T
from .shell import Page

# What a game that goes through OpenXR carries. The loader is the runtime's
# own DLL: a game that ships it asks OpenXR for the headset.
XR_FILES = ("openxr_loader.dll", "openxr_loader64.dll")

RESHADE_XR = "https://reshade.me/forum/general-discussion/6451-reshade-in-vr"
# CheekyFoveatedDLSS (GPL-3.0): a second OpenXR layer some people have; it is
# named here as a conflict, never installed or removed by this tool
CHEEKY = "CheekyFoveatedDLSS"
CHEEKY_URL = "https://github.com/ClarkCheekyKent/CheekyFoveatedDLSS"
OUR_DOCS = "https://github.com/Kizzuwatnaa/DLSS5-Autopilot/blob/main/docs/vr.md"


class VrPage(Page):
    name = "vr"
    rail = 4

    def __init__(self, shell, app):
        super().__init__(shell)
        self.app = app
        self.found: dict[str, list[str]] | None = None    # game folder -> files found
        self.looking = False

    def hidden(self) -> None:
        # the shell draws a page before it calls shown(): forget what this
        # visit read on the way out, so the next visit draws a fresh read
        self._layer_seen = None
        self._cheeky_seen = None

    def shown(self) -> None:
        self._layer_seen = None
        self._cheeky_seen = None
        if self.found is None and not self.looking:
            self.look()

    def _layer(self):
        """(manifest or None, is it ours) - cached for this visit."""
        hit = getattr(self, "_layer_seen", None)
        if hit is not None:
            return hit
        where = None
        try:
            where = openxr.existing_registration()
        except Exception:
            where = None
        ours = False
        if where is not None:
            try:
                ours = bool(openxr.is_ours(where))
            except Exception:
                ours = False
        self._layer_seen = (where, ours)
        return self._layer_seen

    def _cheeky(self) -> list:
        """CheekyFoveatedDLSS's registered OpenXR manifests [(path, value)] -
        read once per visit, like the layer."""
        hit = getattr(self, "_cheeky_seen", None)
        if hit is not None:
            return hit
        try:
            found = [(str(p), v) for p, v in openxr.cheeky_layers()]
        except Exception:
            found = []
        self._cheeky_seen = found
        return found

    def refresh(self) -> int:
        self.shell.redraw()
        return self.shell.content_h

    # ------------------------------------------------------------ the search
    def look(self) -> None:
        """Which games carry OpenXR's loader - a folder walk, so on a worker."""
        self.looking = True
        games = [g for g in (self.app.all_games or []) if getattr(g, "install_dir", None)]

        def work():
            out: dict[str, list[str]] = {}
            end = time.monotonic() + 20.0      # a budget, like every other walk
            for g in games:
                hits: list[str] = []
                try:
                    for name in XR_FILES:
                        # the first hit, not every hit: the slice ran after
                        # the whole tree had been walked, twice per game
                        p = next(g.install_dir.rglob(name), None)
                        if p is not None:
                            hits.append(p.name)
                        if time.monotonic() > end:
                            break
                except OSError:
                    pass
                if time.monotonic() > end:
                    break
                if hits:
                    out[str(g.install_dir)] = sorted(set(hits))
            self.app.q.put(("vrfound", out))
        threading.Thread(target=work, daemon=True).start()

    def got_found(self, out) -> None:
        self.found, self.looking = out, False
        if self.shell.page is self:
            self.shell.redraw()

    # ------------------------------------------------------------ the layer
    def remove_layer(self) -> None:
        where = openxr.existing_registration()
        if where is None:
            self.shell.info(t("title.vr"), t("vr.none_body"))
            return
        if not openxr.is_ours(where):
            self.shell.info(t("title.vr"), t("vr.not_ours_body", path=where))
            return
        if not self.shell.ask(t("title.vr"), t("vr.remove_ask"), t("btn.remove"), t("btn.keep"), danger=True):
            return
        gone = openxr.unregister()
        self._layer_seen = None
        self.app.write(f"> the OpenXR layer registration was {'removed' if gone else 'not found'}",
                       "ok" if gone else "warn")
        self.shell.status(t("vr.status_out") if gone else t("vr.status_nothing"))
        self.shell.redraw()

    # ------------------------------------------------------------ drawing
    def draw(self, width: int) -> int:
        a, c, k = self.app, self.c, self.kit
        pad = T.px(44)
        tags = ("page",)
        w = min(width - 2 * pad, T.px(1100))
        c.create_text(pad, T.px(50), text=t("title.vr"), font=T.mono(22, True), fill=T.TEXT, anchor="w", tags=tags)
        c.create_text(pad + T.px(2), T.px(84),
                      text=t("page.vr_sub"),
                      font=T.mono(10), fill=T.MUTED, anchor="w", tags=tags)
        y = T.px(130)

        # --- what is registered right now, read once per visit and after
        # anything that changes it, never on every redraw: it enumerates a
        # registry key and resolves paths, and draw() runs on the Tk thread
        where, ours = self._layer()
        if where is None:
            state, colour, detail = t("vr.not_registered"), T.DIM, t("vr.not_registered_detail")
        elif ours:
            state, colour, detail = t("vr.registered"), T.OK, str(where)
        else:
            state, colour, detail = t("vr.registered_reshade"), T.AMBER, t("vr.foreign_detail", path=where)
        y = self._card(pad, y, w, t("vr.layer_head"), state, colour, detail)
        if ours:
            label = t("btn.remove_layer")
            k.button(pad, y, T.width(label, T.mono(10, True)) + T.px(70), label,
                     self.remove_layer, glyph="trash", h=T.px(38), tags=tags, size=10,
                     tip=t("vr.remove_tip"))
            y += T.px(58)

        # --- CheekyFoveatedDLSS's own OpenXR layer: it loads into every
        # OpenXR game beside ReShade's, so a person installing VR here must
        # know it is there. Nothing at all when it is not.
        cheeky = self._cheeky()
        if cheeky:
            rows = [(f"{p}  \u00b7  {t('vr.cheeky_on') if v == 0 else t('vr.cheeky_off')}",
                     T.AMBER if v == 0 else T.DIM) for p, v in cheeky]
            y = self._card(pad, y, w, CHEEKY, t("vr.cheeky_state"), T.AMBER, t("vr.cheeky_detail"), rows)
            k.link(pad, y, t("vr.cheeky_link"), lambda: webbrowser.open(CHEEKY_URL), glyph="link",
                   colour=T.AMBER, tags=tags)
            y += T.px(40)

        # --- the games that go through OpenXR at all
        y += T.px(10)
        head = t("page.vr_games")
        c.create_text(pad, y, text=head, font=T.mono(9, True), fill=T.MUTED,
                      anchor="w", tags=tags)
        c.create_line(pad + T.width(head, T.mono(9, True)) + T.px(14), y,
                      pad + w, y, fill=T.LINE, tags=tags)
        y += T.px(30)
        if self.found is None:
            c.create_text(pad, y, text=t("page.reading_library") if self.looking else t("vr.nothing_read"),
                          font=T.mono(9), fill=T.DIM, anchor="w", tags=tags)
            y += T.px(30)
        elif not self.found:
            item = c.create_text(pad, y, text=t("vr.no_loader"), font=T.mono(9), fill=T.DIM, anchor="nw",
                                 width=w, tags=tags)
            box = c.bbox(item)
            y += (box[3] - box[1] if box else T.px(16)) + T.px(20)
        else:
            for g in (a.all_games or []):
                hits = self.found.get(str(getattr(g, "install_dir", "")))
                if not hits:
                    continue
                tag, wid = k.link(pad, y, T.fit(g.name, T.mono(10), T.px(420)),
                                  lambda gg=g: a.open_game(gg), glyph="game", colour=T.TEXT,
                                  tags=tags, tip=t("vr.game_tip"))
                c.create_text(pad + T.px(460), y, text=", ".join(hits), font=T.mono(9), fill=T.DIM,
                              anchor="w", tags=tags)
                y += T.px(30)
            y += T.px(10)

        # --- what is known and what is not
        y += T.px(10)
        y = self._card(pad, y, w, t("vr.proven_head"), t("vr.proven_state"), T.WARN, t("vr.proven_detail"))
        row = [(t("vr.link_reshade"), RESHADE_XR), (t("vr.link_docs"), OUR_DOCS)]
        x = pad
        for label, url in row:
            tag, wid = k.link(x, y, label, lambda u=url: webbrowser.open(u), glyph="link", colour=T.AMBER,
                              tags=tags)
            x += wid + T.px(30)
        y += T.px(40)
        return y + T.px(40)

    def _card(self, x, y, w, head, state, colour, detail, rows=()) -> int:
        """A block: a heading, one word of state in its colour, the why under
        it over as many rows as it needs, then `rows` [(text, colour)] one
        line each. Measured before it is drawn, so the background is the
        right height the first time."""
        c, tags = self.c, ("page",)
        text = " ".join(str(detail).split())
        probe = c.create_text(0, -9999, text=text, font=T.mono(9), anchor="nw", width=w - T.px(40))
        pbox = c.bbox(probe)
        c.delete(probe)
        body = (pbox[3] - pbox[1]) if pbox else T.px(40)
        bottom = y + T.px(52) + body + T.px(18) + len(rows) * T.px(22)
        c.create_rectangle(x, y, x + w, bottom, fill=T.SURF, outline="", tags=tags)
        c.create_rectangle(x, y, x + T.px(3), bottom, fill=colour, outline="", tags=tags)
        c.create_text(x + T.px(20), y + T.px(26), text=head, font=T.mono(10, True), fill=T.TEXT,
                      anchor="w", tags=tags)
        c.create_text(x + T.px(20) + T.width(head, T.mono(10, True)) + T.px(20), y + T.px(26),
                      text=state, font=T.mono(10), fill=colour, anchor="w", tags=tags)
        c.create_text(x + T.px(20), y + T.px(44), text=text, font=T.mono(9), fill=T.MUTED,
                      anchor="nw", width=w - T.px(40), tags=tags)
        ry = y + T.px(44) + body + T.px(20)
        for line, ink in rows:
            c.create_text(x + T.px(20), ry, text=T.fit(line, T.mono(9), w - T.px(40)), font=T.mono(9), fill=ink,
                          anchor="w", tags=tags)
            ry += T.px(22)
        return bottom + T.px(16)
