"""The video page: DLSS 5 on a file, a link, a webcam or a screen, and on
any window through the mirror (core/mirror.py, experimental)."""
from __future__ import annotations

from .. import mirror, video
from ..i18n import t, t_or
from . import theme as T
from .shell import Page

# video.SCALES / video.STYLES are compared and stored as they are; these are
# only what is drawn for them
SCALE_KEYS = {"native": "video.scale_native", "4K (3840 wide)": "video.scale_4k"}


def _bw(label: str, floor: int, bold: bool = False) -> int:
    """A button as wide as its words (glyph and padding included), never
    narrower than the English layout's width."""
    return max(T.px(floor), T.width(label, T.mono(11, bold)) + T.px(62))


class VideoPage(Page):
    name = "video"
    rail = 2

    def __init__(self, shell, app):
        super().__init__(shell)
        self.app = app
        self.url_field = None

    def shown(self):
        a = self.app
        if video.known() is not None and a.cameras is None:
            a.list_sources()
        if a.mirror_proc is None and not a.mirror_busy:
            a.mirror_look()

    def refresh(self) -> int:
        self.shell.redraw()
        return self.shell.content_h

    def paint_progress(self) -> bool:
        """The busy button and its line changed in place; False when the page
        drawn is not the busy one (the caller redraws then)."""
        held = getattr(self, "_busy", None)
        a = self.app
        if held is None or self.shell.page is not self or not a.video_busy:
            return False
        b, busy, line, w = held
        if busy != a.video_busy:
            return False
        p, m = a.video_progress or (0, "")
        try:
            if not self.c.type(line):
                return False
            b.set(label=f"{t_or('video.busy_' + busy, busy)}  \u00b7  {p}%", progress=max(0, min(100, p)) / 100)
            self.c.itemconfigure(line, text=T.fit(str(m), T.mono(9), w))
        except Exception:
            return False
        return True

    def draw(self, width: int) -> int:
        a, c, k = self.app, self.c, self.kit
        pad = T.px(44)
        tags = ("page",)
        w = min(width - 2 * pad, T.px(1100))
        # the same header as the library and remix
        c.create_text(pad, T.px(50), text=t("title.video"), font=T.mono(22, True), fill=T.TEXT, anchor="w", tags=tags)
        c.create_text(pad + T.px(2), T.px(84), text=t("page.video_sub"),
                      font=T.mono(10), fill=T.MUTED, anchor="w", tags=tags)
        y = T.px(130)
        g = video.known()
        busy = a.video_busy
        self._busy = None
        if busy:
            p, m = a.video_progress or (0, "")
            b = k.button(pad, y, T.px(420), f"{t_or('video.busy_' + busy, busy)}  \u00b7  {p}%", None, glyph="refresh",
                         kind="primary", tags=tags)
            b.set(progress=p / 100)
            line = c.create_text(pad, y + T.px(66), text=T.fit(str(m), T.mono(9), w), font=T.mono(9), fill=T.DIM,
                                 anchor="w", tags=tags)
            self._busy = (b, busy, line, w)
            y += T.px(100)
        if g is None:
            # what it can do, as four tiles, then the one thing to press
            tiles = (("file", "video.tile_file"), ("link", "video.tile_link"),
                     ("camera", "video.tile_camera"), ("screen", "video.tile_screen"))
            cols = 4 if w >= T.px(1000) else 2
            gap = T.px(14)
            tw = (w - gap * (cols - 1)) / cols
            th = T.px(92)
            for i, (glyph, key) in enumerate(tiles):
                tx, ty = pad + (i % cols) * (tw + gap), y + (i // cols) * (th + gap)
                c.create_rectangle(tx, ty, tx + tw, ty + th, fill=T.SURF, outline="", tags=tags)
                k.glyph(tx + T.px(30), ty + th / 2, glyph, T.AMBER, 16, tags=tags)
                c.create_text(tx + T.px(60), ty + T.px(36), text=T.fit(t(key), T.mono(10, True), tw - T.px(72)),
                              font=T.mono(10, True), fill=T.TEXT, anchor="w", tags=tags)
                c.create_text(tx + T.px(60), ty + T.px(60), text=T.fit(t(key + "_sub"), T.mono(9), tw - T.px(72)),
                              font=T.mono(9), fill=T.MUTED, anchor="w", tags=tags)
            y += ((len(tiles) + cols - 1) // cols) * (th + gap) + T.px(18)
            if not busy:
                label = t("btn.setup_player")
                bw = _bw(label, 280, True)
                k.button(pad, y, bw, label, a.video_setup, glyph="download", kind="primary",
                         tags=tags, tip=t("video.setup_tip", player=video.PLAYER))
                hint = t("video.setup_hint", player=video.PLAYER)
                hx = pad + bw + T.px(20)
                # two short lines beside the button rather than a cut one: the
                # cut half is the F6 key
                c.create_text(hx, y + T.px(23), text=hint, width=pad + w - hx,
                              font=T.mono(9), fill=T.DIM, anchor="w", tags=tags)
                y += T.px(80)
            y = self._mirror(pad, y, w)
            return y + T.px(40)
        # the player itself
        x = pad
        if not busy:
            if g.installed:
                label = t("btn.open_player")
                bw = _bw(label, 250, True)
                k.button(x, y, bw, label, a.video_open_player, glyph="play", kind="primary", tags=tags)
                x += bw + T.px(12)
                label = t("btn.nr_toggle")
                bw = _bw(label, 300)
                if x + bw > pad + w:
                    x, y = pad, y + T.px(58)
                k.button(x, y, bw, label, a.video_toggle, glyph="refresh", tags=tags)
                x += bw + T.px(12)
                label = t("btn.settings")
                bw = _bw(label, 180)
                if x + bw > pad + w:
                    x, y = pad, y + T.px(58)
                k.button(x, y, bw, label, lambda: a.open_game(g), glyph="gear", tags=tags)
            else:
                label = t("btn.install")
                k.button(x, y, _bw(label, 250, True), label, lambda: a.open_game(g), glyph="download", kind="primary",
                         tags=tags, tip=t("video.install_tip"))
        y += T.px(80)
        # a link: the box and its two buttons on one row, or the buttons under
        # the box when the box would be narrower than its placeholder's start
        y = self._section(t("video.sec_link"), pad, y, w)
        prev = self.url_field.get() if self.url_field else a.video_url
        play_l, dl_l = t("btn.play"), t("btn.download_play")
        play_w, dl_w = _bw(play_l, 120), _bw(dl_l, 260)
        beside = play_w + dl_w + T.px(40)
        one_row = w - beside >= T.px(260)
        fw = w - beside if one_row else w
        self.url_field = k.field(pad, y, fw, t("video.url_hint"), glyph="link",
                                 on_enter=lambda: a.video_play_url(self.url_field.get()), tags=tags, value=prev)
        bx, by = (pad + fw + T.px(12), y) if one_row else (pad, y + T.px(52))
        k.button(bx, by, play_w, play_l, lambda: a.video_play_url(self.url_field.get()),
                 glyph="play", h=T.px(40), tags=tags, enabled=not busy)
        k.button(bx + play_w + T.px(12), by, dl_w, dl_l,
                 lambda: a.video_download(self.url_field.get()), glyph="download", h=T.px(40), tags=tags,
                 enabled=not busy)
        y = by + T.px(58)
        full_l = t("video.full")
        k.toggle(pad, y + T.px(8), full_l, a.video_full, lambda v: setattr(a, "video_full", v), tags=tags)
        lx = pad + max(T.px(300), T.px(30) + T.width(full_l, T.mono(10)) + T.px(30))
        k.link(lx, y + T.px(8), t("video.downloads_folder"), lambda: a.video_folder("downloads"),
               glyph="folder", tags=tags)
        y += T.px(48)
        # a file
        y = self._section(t("video.sec_file"), pad, y, w)
        k.link(pad, y + T.px(10), t("video.open_file"), a.video_open_file, glyph="file", colour=T.TEXT, tags=tags)
        y += T.px(46)
        # render
        y = self._section(t("video.sec_render"), pad, y, w)
        dw = T.px(220)
        k.dropdown(pad, y, dw, a.video_scale, [(s, t_or(SCALE_KEYS.get(s, ""), s)) for s in video.SCALES],
                   lambda v: setattr(a, "video_scale", v), label=t("video.size"), tags=tags, enabled=not busy)
        k.dropdown(pad + dw + T.px(16), y, dw, a.video_style,
                   [(n, t_or("video.style_" + str(s), str(s))) for n, s in video.STYLES.items()],
                   lambda v: setattr(a, "video_style", v), label=t("video.style"), tags=tags, enabled=not busy)
        label = t("btn.render_video")
        rw = _bw(label, 290)
        rx, ry = (pad + 2 * dw + T.px(32), y) if 2 * dw + T.px(32) + rw <= w else (pad, y + T.px(70))
        k.button(rx, ry + T.px(16), rw, label, a.video_render,
                 glyph="play", h=T.px(38), tags=tags, enabled=not busy and g.installed,
                 tip=t("video.render_tip"))
        k.link(rx, ry + T.px(74), t("video.rendered_folder"), lambda: a.video_folder("processed"),
               glyph="folder", tags=tags)
        y = ry + T.px(110)
        # capture
        y = self._section(t("video.sec_capture"), pad, y, w)
        for kind, items, cur in (("webcam", a.cameras, a.camera), ("screen", a.screens, a.screen)):
            if items is None:
                opts, value = [("", t("video.looking"))], ""
            elif not items:
                opts, value = [("", t("video.none_found"))], ""
            else:
                opts, value = [(i, i) for i in items], cur
            k.dropdown(pad, y, T.px(420), value, opts,
                       lambda v, kind=kind: setattr(a, "camera" if kind == "webcam" else "screen", v),
                       label=t("video." + kind), tags=tags, enabled=bool(items))
            start_l, stop_l = t("btn.start"), t("btn.stop")
            start_w, stop_w = _bw(start_l, 120), _bw(stop_l, 110)
            cx, cy = (pad + T.px(436), y) if T.px(448) + start_w + stop_w <= w else (pad, y + T.px(62))
            k.button(cx, cy + T.px(16), start_w, start_l, lambda kind=kind: a.capture_start(kind),
                     glyph="play", h=T.px(38), tags=tags, enabled=bool(items) and g.installed)
            k.button(cx + start_w + T.px(12), cy + T.px(16), stop_w, stop_l, a.capture_stop,
                     glyph="close", h=T.px(38), tags=tags)
            y = cy + T.px(76)
        k.link(pad, y + T.px(6), t("video.look_again"), lambda: (a.list_sources(), a.mirror_look()),
               glyph="refresh", colour=T.DIM, tags=tags)
        y += T.px(60)
        y = self._mirror(pad, y, w)
        return y + T.px(40)

    def _mirror(self, x, y, w):
        """DLSS 5 on any window: a picker of windows and screens, one button
        whose label is the next step, and one line saying why or what now."""
        a, c, k = self.app, self.c, self.kit
        tags = ("page",)
        state = a.mirror_state()
        y = self._section(t("mirror.label"), x, y, w)
        items = a.mirror_targets
        if items is None:
            opts, value = [("", t("video.looking"))], ""
        elif not items:
            opts, value = [("", t("video.none_found"))], ""
        else:
            opts, value = [(i, i) for i in items], a.mirror_target
        free = state in ("ready", "absent", "error")
        k.dropdown(x, y, T.px(420), value, opts, lambda v: setattr(a, "mirror_target", v),
                   label=t("mirror.target"), tags=tags, enabled=bool(items) and free)
        busy = state in ("setting up", "starting")
        if state == "running":
            label, glyph, kind, cmd = t("mirror.stop"), "close", "secondary", a.mirror_go
        elif busy:
            p = (a.mirror_progress or (0, ""))[0]
            word = t("mirror.busy_setup") if state == "setting up" else t("mirror.busy_start")
            label, glyph, kind, cmd = f"{word}  \u00b7  {p}%", "refresh", "secondary", None
        elif state == "absent" or (a.mirror_seen is not None and not a.mirror_seen[1]):
            label, glyph, kind, cmd = t("mirror.setup_start"), "download", "secondary", a.mirror_go
        else:
            label, glyph, kind, cmd = t("mirror.start"), "play", "secondary", a.mirror_go
        bw = max(_bw(label, 260, True), _bw(t("mirror.setup_start"), 260, True))
        bx, by = (x + T.px(436), y) if T.px(436) + bw <= w else (x, y + T.px(62))
        enabled = state == "running" or (free and bool(items))
        b = k.button(bx, by + T.px(16), bw, label, cmd, glyph=glyph, kind=kind, h=T.px(38), tags=tags,
                     enabled=enabled or busy, tip=t("mirror.blurb", hotkey=mirror.HOTKEY))
        if busy:
            b.set(progress=max(0, min(100, (a.mirror_progress or (0, ""))[0])) / 100)
        y = by + T.px(76)
        if state == "running":
            text, colour = t("mirror.line_running", target=a.mirror_on, hotkey=mirror.HOTKEY), T.OK
        elif busy:
            text, colour = str((a.mirror_progress or (0, ""))[1]), T.DIM
        elif state == "reading":
            text, colour = t("video.looking"), T.DIM
        elif state == "refused":
            text, colour = t("mirror.game_running", game=a.mirror_seen[0]), T.AMBER
        elif state == "error":
            text, colour = a.mirror_error, T.WARN
        elif state == "ready":
            text, colour = t("mirror.line_ready", hotkey=mirror.HOTKEY), T.DIM
        else:
            text, colour = t("mirror.line_absent"), T.DIM
        if text:
            item = c.create_text(x, y, text=" ".join(text.split()), font=T.mono(9), fill=colour, anchor="nw",
                                 width=w, tags=tags)
            box = c.bbox(item)
            y += (box[3] - box[1] if box else T.px(16)) + T.px(8)
        return y

    def _section(self, title, x, y, w):
        c = self.c
        c.create_text(x, y, text=title, font=T.mono(9), fill=T.DIM, anchor="w", tags=("page",))
        c.create_line(x + T.width(title, T.mono(9)) + T.px(12), y, x + w, y, fill=T.LINE, tags=("page",))
        return y + T.px(26)
