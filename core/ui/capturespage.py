"""The captures page: on/off screenshots, clips, benchmark cards and share
cards, per game.

The files are the person's own, written by the probe add-on and the share
card (Pictures\\DLSS5-Autopilot) and by clip.py (Videos\\DLSS5-Autopilot).
This page only lists them: a card opens the file, the folder mark shows it
in Explorer. Listing and thumbnails run on a worker; the grouping is
ctl_media.group, under the names the library shows.
"""
from __future__ import annotations

import os
import subprocess
import threading
import time
from pathlib import Path

from ..i18n import t
from . import ctl_media as CM
from . import theme as T
from .shell import Page

SHOWN = 8                      # cards per game before "show all"
THUMBS = 80                    # thumbnails decoded per visit at most
GLYPH = {"onoff": "camera", "clip": "play", "bench": "screen", "card": "people"}


def kind_word(kind: str) -> str:
    """A capture's kind in the window's language (ctl_media keeps the English)."""
    return {"onoff": t("cap.kind_onoff"), "clip": t("cap.kind_clip"), "bench": t("cap.kind_bench"),
            "card": t("cap.kind_card")}.get(kind, CM.KINDS.get(kind, kind))


def folders() -> list[Path]:
    """Where the captures live. DLSS5_CAPTURE_ROOT stands in for the profile
    folder in the test harnesses."""
    home = Path(os.environ.get("DLSS5_CAPTURE_ROOT") or Path.home())
    return [home / p / CM.FOLDER for p in CM.PLACES]


def listing(dirs, budget: float = 5.0):
    """([[path, name, size], ...], which folders exist) - a flat listing of
    each folder within a time budget, like every other walk."""
    files, there = [], []
    end = time.monotonic() + budget
    for d in dirs:
        ok = d.is_dir()
        there.append(ok)
        if not ok:
            continue
        try:
            with os.scandir(d) as it:
                for e in it:
                    if time.monotonic() > end:
                        break
                    try:
                        if e.is_file():
                            files.append([e.path, e.name, e.stat().st_size])
                    except OSError:
                        continue
        except OSError:
            continue
    return files, there


class CapturesPage(Page):
    name = "captures"
    rail = 6

    def __init__(self, shell, app):
        super().__init__(shell)
        self.app = app
        self.read = None            # None: not read yet; else (groups, which folders exist)
        self.reading = False
        self.only = None            # a game's name: only its captures
        self.open_all: set[str] = set()   # games whose every card is shown
        self.thumbs: dict[str, object] = {}
        self._tw = self._th = 0

    def show_game(self, name) -> None:
        """Open on one game's captures (a game page's way in)."""
        self.only = name
        self.shell.show("captures")

    def shown(self) -> None:
        self.look()

    def look(self) -> None:
        if self.reading:
            return
        self.reading = True
        shown = getattr(self.app, "shown_name", lambda g: g.name)
        games = [[str(shown(g)), Path(str(g.exe)).stem if getattr(g, "exe", None) else "",
                  Path(str(g.install_dir)).name] for g in (self.app.all_games or [])]

        def work():
            files, there = listing(folders())
            self.app.q.put(("capread", (CM.group(files, games), there)))
        threading.Thread(target=work, daemon=True).start()

    def got(self, payload) -> None:
        self.read, self.reading = payload, False
        self._thumbs()
        if self.shell.page is self:
            self.shell.redraw()

    def _thumbs(self) -> None:
        """Decode the screenshots' thumbnails on a worker, one message each."""
        tw, th = self._tw, self._th = T.px(288), T.px(162)
        want = [it["path"] for gr in (self.read[0] if self.read else []) for it in gr["items"]
                if it["kind"] != "clip" and it["path"] not in self.thumbs][:THUMBS]
        if not want:
            return

        def work():
            from . import imaging
            for p in want:
                try:
                    buf = imaging.picture(p, tw, th, bg=T.SURF, cover=False)
                except Exception:
                    buf = None
                self.app.q.put(("capthumb", (p, buf, tw, th)))
        threading.Thread(target=work, daemon=True).start()

    def got_thumb(self, payload) -> None:
        p, buf, w, h = payload
        if buf is None or (w, h) != (self._tw, self._th):
            self.thumbs[p] = None
            return
        try:
            import tkinter as tk
            from . import imaging
            self.thumbs[p] = imaging.photo(tk, buf, w, h, self.c)
        except Exception:
            self.thumbs[p] = None
        if self.shell.page is self:
            self.shell.redraw()

    # ------------------------------------------------------------ actions
    @staticmethod
    def open_file(path) -> None:
        try:
            os.startfile(path)
        except OSError:
            pass

    @staticmethod
    def show_in_folder(path) -> None:
        try:
            subprocess.Popen(["explorer", "/select,", str(path)])
        except OSError:
            pass

    @staticmethod
    def open_folder(path) -> None:
        try:
            os.startfile(str(path))
        except OSError:
            pass

    def _all(self, game) -> None:
        self.open_all.add(game)
        self.shell.redraw()

    def _clear(self) -> None:
        self.only = None
        self.shell.redraw()

    # ------------------------------------------------------------ drawing
    def draw(self, width: int) -> int:
        c, k = self.c, self.kit
        tags = ("page",)
        pad = T.px(44)
        w = min(width - 2 * pad, T.px(1600))
        k.text(pad, T.px(50), t("title.captures"), T.TEXT, 22, True, tags=tags)
        k.text(pad + T.px(2), T.px(84), T.fit(t("cap.sub"), T.mono(10), w), T.MUTED, 10, tags=tags)
        y = T.px(130)
        dirs = folders()
        there = self.read[1] if self.read else [d.is_dir() for d in dirs]
        x = pad
        for d, ok, label in zip(dirs, there, (t("cap.open_pictures"), t("cap.open_videos"))):
            if ok:
                _t, wid = k.link(x, y, label, lambda dd=d: self.open_folder(dd), glyph="folder",
                                 colour=T.AMBER, tags=tags, tip=str(d))
                x += wid + T.px(30)
        if x > pad:
            y += T.px(44)
        if self.read is None:
            k.text(pad, y, t("cap.reading"), T.DIM, 9, tags=tags)
            return y + T.px(60)
        groups, there = self.read
        if self.only is not None:
            groups = [g for g in groups if g["game"] == self.only]
            k.text(pad, y, T.fit(self.only, T.mono(10, True), T.px(600)), T.TEXT, 10, True, tags=tags)
            k.link(pad + min(T.width(self.only, T.mono(10, True)), T.px(600)) + T.px(24), y, t("cap.all_games"),
                   self._clear, glyph="back", colour=T.AMBER, tags=tags)
            y += T.px(40)
        if not groups:
            if self.only is not None:
                head = t("cap.none_of", game=self.only)
            elif not any(there):
                head = t("cap.none")
            else:
                head = t("cap.none_here")
            return self._empty(pad, y, w, head)
        cw, ch = T.px(288), T.px(162)
        gap = T.px(18)
        cols = max(1, (w + gap) // (cw + gap))
        for gr in groups:
            name = gr["game"]
            items = gr["items"]
            f = T.mono(11, True)
            k.text(pad, y, T.fit(name, f, w - T.px(120)), T.TEXT if gr["known"] else T.MUTED, 11, True,
                   tags=tags)
            nx = pad + min(T.width(name, f), w - T.px(120)) + T.px(14)
            k.text(nx, y, str(len(items)), T.DIM, 9, tags=tags)
            c.create_line(nx + T.width(str(len(items)), T.mono(9)) + T.px(14), y, pad + w, y, fill=T.LINE,
                          tags=tags)
            y += T.px(26)
            show = items if name in self.open_all else items[:SHOWN]
            for i, it in enumerate(show):
                col, row = i % cols, i // cols
                cx = pad + col * (cw + gap)
                cy = y + row * (ch + T.px(64))
                self._card(cx, cy, cw, ch, it)
            rows = (len(show) + cols - 1) // cols
            y += rows * (ch + T.px(64))
            if len(show) < len(items):
                k.link(pad, y, t("cap.show_all", n=len(items)), lambda n=name: self._all(n), glyph="more",
                       colour=T.AMBER, tags=tags)
                y += T.px(40)
            y += T.px(20)
        return y + T.px(30)

    def _card(self, x, y, w, h, it) -> None:
        c, k = self.c, self.kit
        tag = k.uid("cap")
        k.registry[tag] = ("link", f"open {it['name']}")
        tags = ("page", tag)
        c.create_rectangle(x, y, x + w, y + h, fill=T.SURF, outline=T.LINE, tags=tags)
        img = self.thumbs.get(it["path"])
        if img is not None:
            c.create_image(x + w / 2, y + h / 2, image=img, tags=tags)
        else:
            k.glyph(x + w / 2, y + h / 2, GLYPH.get(it["kind"], "file"), T.DIM, 22, tags=tags)
        k.hover(tag, lambda: c.itemconfigure(f"{tag}_edge", outline=T.MUTED),
                lambda: c.itemconfigure(f"{tag}_edge", outline=T.LINE))
        c.create_rectangle(x, y, x + w, y + h, outline=T.LINE, tags=tags + (f"{tag}_edge",))
        k.on_click(tag, lambda p=it["path"]: self.open_file(p))
        k.tip(tag, it["name"])
        ty = y + h + T.px(18)
        # the two made to be shown to others (a benchmark card, a share card) in amber
        c.create_rectangle(x, ty - T.px(3), x + T.px(6), ty + T.px(3),
                           fill=T.AMBER if it["kind"] in ("bench", "card") else T.MUTED, outline="",
                           tags=("page",))
        label = kind_word(it["kind"])
        lw = T.width(label, T.mono(9, True))
        k.text(x + T.px(14), ty, T.fit(label, T.mono(9, True), w - T.px(14)), T.TEXT, 9, True, tags=("page",))
        k.text(x + T.px(14) + lw + T.px(12), ty, T.fit(it["shown"], T.mono(9), max(0, w - lw - T.px(26))),
               T.MUTED, 9, tags=("page",))
        k.text(x + T.px(14), ty + T.px(22), it["size"], T.DIM, 8, tags=("page",))
        k.link(x + w, ty + T.px(22), t("cap.folder"), lambda p=it["path"]: self.show_in_folder(p), glyph="folder",
               colour=T.DIM, size=8, anchor="e", tags=("page",), tip=t("cap.folder_tip"))

    def _empty(self, pad, y, w, head) -> int:
        c, k, tags = self.c, self.kit, ("page",)
        h = T.px(150)
        c.create_rectangle(pad, y, pad + w, y + h, fill=T.SURF, outline="", tags=tags)
        k.glyph(pad + T.px(40), y + T.px(46), "camera", T.DIM, 20, tags=tags)
        k.text(pad + T.px(76), y + T.px(46), head, T.TEXT, 11, True, tags=tags)
        c.create_text(pad + T.px(76), y + T.px(72), text=t("cap.how"),
                      font=T.mono(9), fill=T.MUTED, anchor="nw", width=w - T.px(110), tags=tags)
        return y + h + T.px(40)
