"""The library page: covers, search, filters, one glance at every game.

The header (title, search, scan) is drawn once per width; the grid below it
is redrawn from state whenever something changes, so typing in the search
box never loses focus to a redraw. Hovering a cover lifts it in the game's
own colour and warms the page's glow towards that colour.
"""
from __future__ import annotations

from ..i18n import t, t_or, tn
from . import imaging
from . import theme as T
from .ctl_library import ARCH, FILTERS, SORTS, card_words
from .motion import mix
from .shell import Page


def tab_word(f: str) -> str:
    """A filter tab's word; the controller keeps the English id."""
    return {"all": t("lib.tab_all"), "installed": t("lib.tab_installed"), "working": t("lib.tab_working"),
            "needs a look": t("lib.tab_look"), "update": t("lib.tab_update")}.get(f, f)


def sort_word(key: str) -> str:
    return {"": t("lib.sort_scan"), "name": t("lib.sort_name"), "source": t("lib.sort_source"),
            "api": t("lib.sort_api"), "route": t("lib.sort_route"), "status": t("lib.sort_status")}.get(
        key, dict(SORTS).get(key, key))


def arch_word(key: str) -> str:
    return {"all": t("lib.arch_all"), "64": t("lib.arch_64"), "32": t("lib.arch_32")}.get(
        key, dict(ARCH).get(key, key))


class LibraryPage(Page):
    name = "library"
    rail = 0

    def __init__(self, shell, app):
        super().__init__(shell)
        self.app = app
        self.field = None
        self.cards: list = []
        self.sel = None
        self.heat: dict[str, float] = {}
        self.glow_now = (T.BG, 0)
        self.width = 0
        self.cols = 1

    def forget_cache(self) -> None:
        """After a language change: the header is drawn from t() on the next
        full draw (shell.redraw), so only the width it was drawn for goes."""
        self.width = 0

    # ------------------------------------------------------------ layout
    def metrics(self, width):
        pad = T.px(44)
        cw, ch = T.px(176), T.px(264)
        gap_min = T.px(22)
        room = width - 2 * pad
        cols = max(2, (room + gap_min) // (cw + gap_min))
        gap = (room - cols * cw) / max(1, cols - 1)
        return pad, cw, ch, cols, gap

    def draw(self, width: int) -> int:
        c, k, a = self.c, self.kit, self.app
        self.width = width
        pad = T.px(44)
        tags = ("page",)
        # The glow is a stack of flat bands recoloured in place. It was a
        # gradient image zoomed to the page width, rebuilt on every animation
        # frame - forty full-width images in half a second each time the
        # pointer crossed a cover, which is what made scrolling stutter.
        self.glow = []
        bands, gh = 40, T.px(340)
        for b in range(bands):
            y0 = int(gh * b / bands)
            y1 = int(gh * (b + 1) / bands) + 1
            self.glow.append(c.create_rectangle(0, y0, width, y1, fill=T.BG, outline="",
                                                tags=tags + ("glow",)))
        self._set_glow(*self.glow_now)
        c.create_text(pad, T.px(50), text=t("title.games"), font=T.mono(22, True), fill=T.TEXT, anchor="w",
                      tags=tags)
        # what is in it, in words, under the title - a bare number beside it
        # read as a badge nobody could explain
        self.count = c.create_text(pad + T.px(2), T.px(84), text="", font=T.mono(10), fill=T.MUTED,
                                   anchor="w", tags=tags)
        # scan, with a menu of the other ways to fill the library
        scan_label = t("btn.scan")
        bw = max(T.px(132), T.width(scan_label, T.mono(11)) + T.px(62))
        bx = width - pad - bw
        self.scan_btn = k.button(bx, T.px(36), bw, scan_label, self.scan_menu, glyph="scan",
                                 tags=tags, h=T.px(44), tip=t("tip.scan"))
        # a game the scan did not find, beside the scan and not in its menu:
        # two people asked for a feature that was already behind 'scan'
        # (#374, #441). Only the icon when the words would cut the search's
        # own hint. The search starts after the title's own width: a fixed
        # 220 px for a five-letter word left it 58 px at the window's narrowest.
        left = pad + T.width(t("title.games"), T.mono(22, True)) + T.px(32)
        hint = T.width(t("lib.search"), T.mono(10)) + T.px(76)
        add_label = t("btn.add_game")
        aw = T.width(add_label, T.mono(11)) + T.px(62)
        if bx - T.px(12) - aw - T.px(12) - left < max(T.px(150), hint):
            aw = T.px(46)
        ax = bx - T.px(12) - aw
        self.add_btn = k.button(ax, T.px(36), aw, add_label if aw > T.px(46) else "", a.pick_folder,
                                glyph="add", tags=tags, h=T.px(44), tip=t("tip.add_game"))
        fw = min(T.px(360), ax - T.px(12) - left)
        prev = self.field.get() if self.field else a.query
        self.field = k.field(ax - T.px(12) - fw, T.px(38), fw, t("lib.search"),
                             on_change=self._typed, on_enter=self._first, tags=tags, value=prev)
        # the count line under the title stops short of the search box, which
        # now starts where the title ends
        self.count_room = ax - T.px(12) - fw - T.px(16) - pad
        self.header_h = T.px(150)
        h = self.refresh(first_draw=True)
        return h

    def refresh(self, first_draw: bool = False) -> int:
        """Filters and grid only - the header and its search box stay."""
        # counts(), visible() and every card ask each game's card once per pass
        with self.app.card_pass():
            return self._refresh()

    def _refresh(self) -> int:
        c, k, a = self.c, self.kit, self.app
        c.delete("grid")
        width = self.width
        pad, cw, ch, cols, gap = self.metrics(width)
        self.cols = cols
        tags = ("page", "grid")
        n = a.counts()
        shown = a.visible()
        total = n["all"]
        said = [tn("lib.count_some", total, shown=len(shown)) if len(shown) != total
                else tn("lib.count_all", total)]
        if n["installed"]:
            said.append(t("lib.count_dlss", n=n["installed"]))
        # a scan that stopped (GitHub's rate limit, a store that did not
        # answer) says so where the games are, not only in the closed log
        if a.scan_failed and not a.scanning:
            said.append(a.scan_failed)
        c.itemconfigure(self.count, text=T.fit("  \u00b7  ".join(said), T.mono(10),
                                               min(width - 2 * pad, getattr(self, "count_room", width))))
        # the filter tabs
        y = T.px(124)
        x = pad
        for f in FILTERS:
            if f in ("working", "needs a look", "update") and not n[f] and a.filter != f:
                continue
            on = a.filter == f
            font = T.mono(10, on)
            label = tab_word(f)
            tag = k.uid("flt")
            wid = T.width(label, font)
            c.create_rectangle(x - T.px(6), y - T.px(14), x + wid + T.px(34), y + T.px(16), fill="",
                               outline="", tags=tags + (tag,))
            ti = c.create_text(x, y, text=label, font=font, fill=T.AMBER if on else T.MUTED, anchor="w",
                              tags=tags + (tag,))
            if f != "all" and n[f]:
                colour = {"update": T.AMBER, "needs a look": T.WARN, "working": T.OK}.get(f, T.DIM)
                c.create_text(x + wid + T.px(8), y, text=str(n[f]), font=T.mono(10, True),
                              fill=colour, anchor="w", tags=tags + (tag,))
                wid += T.px(8) + T.width(str(n[f]), T.mono(10, True))
            if on:
                c.create_rectangle(x, y + T.px(13), x + T.width(label, font), y + T.px(15), fill=T.AMBER,
                                   outline="", tags=tags)
            else:
                k.hover(tag, lambda ti=ti: c.itemconfigure(ti, fill=T.TEXT),
                        lambda ti=ti: c.itemconfigure(ti, fill=T.MUTED))
            k.on_click(tag, lambda f=f: a.set_filter(f))
            x += wid + T.px(30)
        # view menu: architecture, hidden games, sort, scan at start
        k.link(width - pad, y, t("lib.view"), self.view_menu, glyph="more", anchor="e", tags=tags,
               tip=t("lib.view_tip"))
        right = width - pad - T.px(90)
        if a.arch != "all" or a.show_hidden or a.sort:
            bits = [arch_word(a.arch)] if a.arch != "all" else []
            if a.show_hidden:
                bits.append(t("lib.hidden_shown"))
            if a.sort:
                bits.append(t("lib.sort_by", label=sort_word(a.sort))
                            + (" " + t("lib.sort_desc") if a.sort_desc else ""))
            c.create_text(right, y, text="  \u00b7  ".join(bits), font=T.mono(9), fill=T.DIM, anchor="e",
                          tags=tags)
        # scanning line
        if a.scanning:
            c.create_rectangle(pad, y + T.px(26), width - pad, y + T.px(28), fill=T.SURF, outline="",
                               tags=tags)
            self._bar = c.create_rectangle(pad, y + T.px(26), pad + T.px(120), y + T.px(28), fill=T.AMBER,
                                           outline="", tags=tags)
            self._sweep()
        top = self.header_h
        self.cards = []
        if not shown:
            return self._empty(top, n)
        for i, g in enumerate(shown):
            r, col = divmod(i, cols)
            x = int(pad + col * (cw + gap))
            yy = top + r * (ch + T.px(64))
            self._card(i, g, x, yy, cw, ch)
        rows = (len(shown) + cols - 1) // cols
        foot = top + rows * (ch + T.px(64)) + T.px(10)
        # only what the person can act on: games that are hidden (and where to get them back)
        if n["hidden"] and not a.show_hidden:
            c.create_text(pad, foot, text=tn("lib.hidden", n["hidden"]),
                          font=T.mono(9), fill=T.DIM, anchor="w", tags=tags)
        if self.sel is not None and self.sel < len(self.cards):
            self._heat(self.sel, 1.0, ms=1)
        return foot + T.px(40)

    def _empty(self, top, n) -> int:
        c, k, a = self.c, self.kit, self.app
        pad = T.px(44)
        tags = ("page", "grid")
        if not a.have_library():
            if a.scanning:
                c.create_text(pad, top + T.px(40), text=t("lib.finding"), font=T.mono(14, True),
                              fill=T.TEXT, anchor="w", tags=tags)
                c.create_text(pad, top + T.px(74), text=t("lib.finding_where"),
                              font=T.mono(10), fill=T.MUTED, anchor="w", tags=tags)
                return top + T.px(200)
            c.create_text(pad, top + T.px(40), text=t("lib.empty_title"), font=T.mono(16, True),
                          fill=T.TEXT, anchor="w", tags=tags)
            c.create_text(pad, top + T.px(76),
                          text=t("lib.empty_text"),
                          font=T.mono(10), fill=T.MUTED, anchor="w", tags=tags)
            # measured: the words differ per language, the English sizes are the floor
            find_label, add_label = t("btn.find_games"), t("btn.add_game")
            find_w = max(T.px(240), T.width(find_label, T.mono(11, True)) + T.px(62))
            add_w = max(T.px(220), T.width(add_label, T.mono(11)) + T.px(62))
            k.button(pad, top + T.px(110), find_w, find_label, lambda: a.scan(full=True),
                     glyph="search", kind="primary", tags=tags)
            k.button(pad + find_w + T.px(12), top + T.px(110), add_w, add_label, a.pick_folder,
                     glyph="add", tags=tags)
            y = top + T.px(200)
            for line, colour in ((t("lib.best_1"), T.DIM), (t("lib.best_2"), T.DIM), (t("lib.best_3"), T.AMBER)):
                c.create_text(pad, y, text=line, font=T.mono(9), fill=colour, anchor="w", tags=tags)
                y += T.px(22)
            return y + T.px(60)
        q = a.query.strip()
        if q:
            msg = t("lib.no_match", q=q)
        elif a.filter != "all":
            msg = t("lib.no_filter", filter=tab_word(a.filter))
        elif n["hidden"] and not a.show_hidden:
            msg = tn("lib.all_hidden", n["hidden"])
        else:
            msg = t("lib.no_view")
        c.create_text(pad, top + T.px(40), text=T.fit(msg, T.mono(12), self.width - 2 * pad), font=T.mono(12),
                      fill=T.MUTED, anchor="w", tags=tags)
        k.link(pad, top + T.px(76), t("lib.show_all"), self._reset_view, glyph="refresh", colour=T.AMBER,
               hot=T.TEXT, tags=tags)
        # A row of its own, and only when a search found nothing: that is
        # the moment a game the scanners do not know about is being looked
        # for, and until now the only way in was a dropdown behind 'scan'
        # (#374 - "please add a button that can search for a game").
        if q:
            k.link(pad, top + T.px(106), t("lib.add_link"), a.pick_folder, glyph="add", tags=tags,
                   tip=t("lib.add_tip"))
            return top + T.px(190)
        return top + T.px(160)

    # ------------------------------------------------------------ a card
    def _card(self, i, g, x, y, cw, ch):
        c, k, a = self.c, self.kit, self.app
        # bound through a tag of its own: "card{i}" is reused by every redraw,
        # and its bindings piled up on the next grid's card of that number.
        # card{i} stays on the items as the name the checks find a card by.
        tag = k.uid("card")
        tags = ("page", "grid", tag, f"card{i}")
        info = a.card(g)
        cov = a.cover(g, cw, ch)
        items = {"ring": c.create_rectangle(x - T.px(4), y - T.px(4), x + cw + T.px(4), y + ch + T.px(4),
                                            outline="", width=T.px(2), tags=tags)}
        levels = []
        if cov and cov["kind"] == "cover":
            levels = [cov["dim"]] if info["dim"] else cov["levels"]
            items["img"] = c.create_image(x, y, image=levels[0], anchor="nw", tags=tags)
        else:
            c.create_rectangle(x, y, x + cw, y + ch, fill=T.SURF, outline="", tags=tags)
            if cov and cov["kind"] == "icon" and cov["levels"]:
                c.create_image(x + cw / 2, y + ch / 2 - T.px(12), image=cov["levels"][0], tags=tags)
            else:
                c.create_text(x + cw / 2, y + ch / 2 - T.px(12), text=T.GLYPH["game"], font=T.icons(30),
                              fill=T.LINE, tags=tags)
        if levels:
            # a hairline holds dark covers off the dark ground
            c.create_rectangle(x, y, x + cw - T.px(1), y + ch - T.px(1), outline=T.LINE, tags=tags)
        accent = (cov or {}).get("accent") or T.AMBER
        name_col = T.DIM if info["dim"] else T.TEXT
        nx = x
        # installed is the one status worth seeing from across the room
        installed_ok = info["status"] == "installed"
        colour = info["colour"]
        if installed_ok:
            colour = T.OK
        elif not info["dot"] and colour == T.MUTED:
            colour = T.DIM
        if info["dot"]:
            # square markers: the terminal's sharp corners
            c.create_rectangle(x, y + ch + T.px(15), x + T.px(8), y + ch + T.px(23), fill=colour,
                               outline="", tags=tags)
            nx = x + T.px(16)
        items["name"] = c.create_text(nx, y + ch + T.px(19), text=T.fit(a.shown_name(g), T.mono(10, True),
                                                                        x + cw - nx),
                                      font=T.mono(10, True), fill=name_col, anchor="w", tags=tags)
        words = card_words(info["status"])
        if words and installed_ok:
            c.create_rectangle(x, y + ch + T.px(38), x + T.px(6), y + ch + T.px(44), fill=T.OK, outline="",
                               tags=tags)
            c.create_text(x + T.px(13), y + ch + T.px(41), text=T.fit(words, T.mono(8), cw - T.px(13)),
                          font=T.mono(8), fill=colour, anchor="w", tags=tags)
        elif words:
            c.create_text(x, y + ch + T.px(41), text=T.fit(words, T.mono(8), cw), font=T.mono(8),
                          fill=colour, anchor="w", tags=tags)
        self.cards.append({"g": g, "tag": tag, "items": items, "levels": levels, "accent": accent,
                           "name_col": name_col})
        key = str(g.folder)
        self.heat[key] = 0.0
        # not while the wheel is moving the page: every cover passing under
        # the pointer would light up and pull the glow along
        k.hover(tag, lambda i=i: None if self.shell.scrolling() else self._select(i))
        k.on_click(tag, lambda g=g: a.open_game(g))
        # through the kit, which forgets it with the card: a bare tag_bind left
        # one Tcl command behind per card per redraw
        k._bind(tag, "<Button-3>", lambda e, g=g: self._card_menu(e, g), role="menu")

    # ------------------------------------------------------------ hover and glow
    def _select(self, i, glow=True):
        if i is None or i >= len(self.cards):
            return
        if self.sel is not None and self.sel != i and self.sel < len(self.cards):
            self._heat(self.sel, 0.0)
        self.sel = i
        self._heat(i, 1.0)
        if glow:
            if getattr(self, "_rest", None):
                self.c.after_cancel(self._rest)
            accent = self.cards[i]["accent"]
            self._rest = self.c.after(90, lambda: self.sel == i and self._glow_to(accent))

    def _heat(self, i, to, ms=None):
        card = self.cards[i]
        key = str(card["g"].folder)
        k0 = self.heat.get(key, 0.0)
        items, levels = card["items"], card["levels"]
        c = self.c

        def step(kk):
            h = k0 + (to - k0) * kk
            self.heat[key] = h
            if levels and "img" in items:
                c.itemconfigure(items["img"], image=levels[round(h * (len(levels) - 1))])
            c.itemconfigure(items["ring"], outline=mix(T.BG, card["accent"], h) if h > 0.02 else "")
            c.itemconfigure(items["name"], fill=mix(card["name_col"], card["accent"], h))
        self.shell.motion.run(card["tag"], ms or (220 if to else 320), step)

    def _set_glow(self, colour, alpha):
        """colour at `alpha` (0-255) over the page at the top, fading to nothing."""
        try:
            n = len(self.glow)
            for b, item in enumerate(self.glow):
                k = alpha / 255.0 * (1.0 - (b + 0.5) / n)
                self.c.itemconfigure(item, fill=mix(T.BG, colour, k))
            self.glow_now = (colour, alpha)
        except Exception:
            pass

    def _glow_to(self, colour, alpha=34):
        c0, a0 = self.glow_now

        def step(k):
            self._set_glow(mix(c0, colour, k), a0 + (alpha - a0) * k)
        self.shell.motion.run("glow", 520, step)

    def _sweep(self):
        """The scanning line: a short bar travelling across, while scanning."""
        pad = T.px(44)
        span = self.width - 2 * pad - T.px(120)
        c = self.c

        def loop(k):
            try:
                x = pad + span * k
                y1 = c.coords(self._bar)[1]
                c.coords(self._bar, x, y1, x + T.px(120), y1 + T.px(2))
            except Exception:
                pass

        def again():
            if self.app.scanning and self.shell.page is self:
                self.shell.motion.run("sweep", 1400, loop, again)
        self.shell.motion.run("sweep", 1400, loop, again)

    # ------------------------------------------------------------ menus
    def scan_menu(self):
        a = self.app
        items = [(t("lib.menu_rescan"), lambda: a.scan()),
                 (t("lib.menu_full"), lambda: a.scan(full=True)),
                 (t("lib.menu_add"), a.pick_folder),
                 (t("lib.menu_search"), lambda: self.c.after(1, self.field.focus) if self.field else None)]
        # the number update all acts on, not the update tab's: a 'reinstall -
        # was DX11' card and a game with anti-cheat are on the tab, and update
        # all leaves both alone
        todo, _skipped = a.update_targets()
        if todo:
            items.append((t("lib.menu_update_all", n=len(todo)), a.update_all))
        x1, y1, x2, y2 = self.c.bbox(self.scan_btn.tag)
        self.kit.menu(x2 - T.px(380), y2 + T.px(4), items, opener=self.scan_btn.tag, width=T.px(380))

    def view_menu(self):
        from .. import prefs
        a = self.app
        n = a.counts()
        cur = a.sort
        items = []
        for key, _label in SORTS:
            mark = ("  " + (t("lib.sort_desc") if a.sort_desc else t("lib.sort_asc"))) if key and key == cur else ""
            items.append((t("lib.sort", label=sort_word(key)) + mark, lambda key=key: a.set_sort(key)))
        items.append(None)
        for key, _label in ARCH:
            items.append((("\u2022 " if a.arch == key else "  ") + arch_word(key), lambda key=key: a.set_arch(key)))
        items.append(None)
        items.append(((t("lib.hidden_hide", n=n["hidden"]) if a.show_hidden else t("lib.hidden_show", n=n["hidden"])),
                      self._toggle_hidden))
        at_start = prefs.get("scan_on_start", True)
        items.append((("\u2022 " if at_start else "  ") + t("lib.scan_on_start"),
                      lambda: prefs.set_("scan_on_start", not at_start)))
        # the one setting that sends something (a game's name to Steam's
        # store search), so it says so where it is switched
        from .. import covers as _covers
        online = _covers.online()
        items.append((("\u2022 " if online else "  ") + t("lib.online_art"),
                      lambda: a.set_online_art(not online)))
        hidden = self.shell.rail_hidden()
        shown = [t_or("nav." + p, p) for p in self.shell.HIDEABLE if p not in hidden]
        items.append((t("lib.sidebar", pages=", ".join(shown) if shown else t("lib.sidebar_none")),
                      lambda: self.shell.root.after(1, self.sidebar_menu)))
        vx2 = self.c.canvasx(self.c.winfo_width())
        self.kit.menu(vx2 - T.px(44) - T.px(400), T.px(144), items, width=T.px(400), max_rows=16)

    def sidebar_menu(self):
        """Which of video, remix and vr the rail shows (#293)."""
        sh = self.shell
        hidden = sh.rail_hidden()
        items = [(("\u2022 " if p not in hidden else "  ") + t("lib.in_sidebar", page=t_or("nav." + p, p)),
                  lambda p=p: sh.set_rail_hidden(p, p not in hidden))
                 for p in sh.HIDEABLE]
        vx2 = self.c.canvasx(self.c.winfo_width())
        self.kit.menu(vx2 - T.px(44) - T.px(400), T.px(144), items, width=T.px(400))

    def _toggle_hidden(self):
        self.app.show_hidden = not self.app.show_hidden
        self.app.refresh("library")

    def _card_menu(self, e, g):
        a = self.app
        hid = str(g.folder) in a.hidden()
        # One way out of the list. A game added by hand leaves the list of
        # added folders; a scanned one would come back with the next scan, so
        # removing it hides it, and the label says so. Nothing on disk moves.
        if hid:
            out = (t("lib.card_unhide"), lambda: a.set_hidden(g, False))
        elif a.added_by_hand(g):
            out = (t("lib.card_remove"), lambda: a.remove_game(g))
        else:
            out = (t("lib.card_hide"), lambda: a.remove_game(g))
        items = [(t("lib.card_open"), lambda: a.open_game(g)), out,
                 (t("lib.card_folder"), lambda: __import__("webbrowser").open(str(g.install_dir))),
                 None,
                 # the dialog opens after the click, never inside it
                 (t("lib.card_rename"), lambda: self.c.after(1, lambda: self.rename(g)))]
        if a.renamed(g):
            items.append((t("lib.card_name_back"), lambda: a.rename_game(g, "")))
        items += a.picture_items(g)
        if getattr(g, "installed", False):
            # the install comes out from here too, without opening the game's
            # settings (#259). "uninstall" alone, in a menu whose other entries
            # act on the game, reads as uninstalling the game.
            items += [None, (t("lib.card_uninstall"), lambda: (a.open_game(g),
                                                               self.shell.root.after(1, a.uninstall)))]
        # as wide as its longest row: Russian and Spanish rows ran past 300 px
        w = max([T.px(300)] + [T.width(i[0], T.mono(10)) + T.px(48) for i in items if i])
        self.kit.menu(self.c.canvasx(e.x), self.c.canvasy(e.y), items, width=w)

    def rename(self, g) -> None:
        """Ask for the name this tool shows for a game."""
        a = self.app
        name = self.shell.ask_text(t("lib.rename_title", game=a.shown_name(g)),
                                   t("lib.rename_body", original=g.name), a.shown_name(g))
        if name is not None:
            a.rename_game(g, name)

    # ------------------------------------------------------------ keys and search
    def _typed(self, text):
        self.app.query = text
        self.sel = None
        if getattr(self, "_typed_job", None):
            self.c.after_cancel(self._typed_job)
        self._typed_job = self.c.after(120, lambda: self.app.refresh("library", soft=True))

    def _first(self):
        if self.cards:
            self.c.focus_set()
            self._select(0)

    def _reset_view(self):
        a = self.app
        a.filter, a.arch, a.show_hidden = "all", "all", False
        if self.field:
            self.field.reset()
        a.query = ""
        a.refresh("library")

    def key(self, e) -> bool:
        if self.kit.top() is not None:
            return False
        ks = e.keysym
        if ks in ("Left", "Right", "Up", "Down") and self.cards:
            d = {"Left": -1, "Right": 1, "Up": -self.cols, "Down": self.cols}[ks]
            i = 0 if self.sel is None else max(0, min(len(self.cards) - 1, self.sel + d))
            self._select(i)
            self._scroll_to_card(i)
            return True
        if ks == "Return" and self.sel is not None and self.sel < len(self.cards):
            self.app.open_game(self.cards[self.sel]["g"])
            return True
        # the right-click menu from the keyboard: Shift+F10 or the Menu key
        if (ks == "App" or (ks == "F10" and e.state & 0x1)) and self.cards:
            i = self.sel if self.sel is not None and self.sel < len(self.cards) else 0
            self._select(i)
            box = self.c.bbox(self.cards[i]["tag"])
            if box:
                from types import SimpleNamespace
                self._card_menu(SimpleNamespace(x=box[0] - self.c.canvasx(0) + T.px(24),
                                                y=box[1] - self.c.canvasy(0) + T.px(24)), self.cards[i]["g"])
            return True
        if (e.state & 0x4) and ks.lower() == "f":
            self.field.focus()
            return True
        # 'add a game' from the keyboard; the folder dialog opens after the
        # key, not inside its handler
        if (e.state & 0x4) and ks.lower() == "o":
            self.c.after(1, self.app.pick_folder)
            return True
        if e.char and e.char.isprintable() and not (e.state & 0x4) and self.field:
            self.field.focus(append=e.char)
            return True
        return False

    def _scroll_to_card(self, i):
        c = self.c
        items = c.bbox(self.cards[i]["tag"])
        if not items:
            return
        top, bottom = c.canvasy(0), c.canvasy(c.winfo_height())
        if items[1] < top + T.px(20) or items[3] > bottom - T.px(20):
            self.shell.scroll_to(max(0, items[1] - T.px(160)))

    def shown(self) -> None:
        self.sel = None
