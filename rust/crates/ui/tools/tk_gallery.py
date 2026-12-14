r"""The Tk half of the side-by-side check: the real core.ui Shell with the
same gallery page ui-preview draws (src/bin/ui-preview.rs - keep the two in
step: same coordinates, same words, same states).

    python tk_gallery.py --scale 1.5 --size 1880x990 --pos 10x10 --state menu

Runs until it is killed; compare.py captures its window and stops it.
Nothing is written outside a temporary folder (ui_sandbox.Sandbox).
"""
from __future__ import annotations

import os
# test and capture windows open off the screens and never take focus
# (_tools/offscreen.py, ui/src/app.rs); DLSS5_OFFSCREEN=0 shows them
os.environ.setdefault("DLSS5_OFFSCREEN", "1")

import argparse
import sys
import tkinter as tk
from pathlib import Path

SRC = Path(__file__).resolve().parents[4]
sys.path.insert(0, str(SRC))
sys.path.insert(0, str(SRC / "_tools"))
from ui_sandbox import Sandbox  # noqa: E402

ROWS = 24


def main() -> int:
    ap = argparse.ArgumentParser()
    ap.add_argument("--scale", type=float, default=1.0)
    ap.add_argument("--size", default="1400x900")
    ap.add_argument("--pos", default="10x10")
    ap.add_argument("--state", default="base")
    a = ap.parse_args()
    w, h = (int(v) for v in a.size.split("x"))
    x, y = (int(v) for v in a.pos.split("x"))

    sb = Sandbox(prefix="ui_compare_")
    from core.ui import theme as T
    from core.ui.shell import Page, Shell
    T.set_scale(96 * a.scale)
    T._measure.clear()
    root = tk.Tk()
    root.tk.call("tk", "scaling", 96 * a.scale / 72.0)
    px = T.px

    class Gallery(Page):
        name = "library"
        rail = 0

        def __init__(self, shell):
            super().__init__(shell)
            self.route, self.preset = "auto", "K"
            self.fg, self.watch, self.long, self.scale = True, False, False, 70
            self.refs = {}

        def draw(self, width):
            k, c, P = self.kit, self.c, ("page",)
            x0 = px(44)
            k.text(x0, px(40), "the kit, every control", T.TEXT, 14, True, tags=P)
            k.text(x0, px(66), "buttons, dropdowns, toggles, a slider, fields, links and a list", T.DIM, 9, tags=P)
            yy = px(96)
            xx = x0
            specs = (("install and test", "play", "primary", 250, True, None),
                     ("scan", "scan", "secondary", 130, True, None),
                     ("more", None, "ghost", 110, True, None),
                     ("uninstall", None, "danger", 150, True, None),
                     ("disabled", None, "secondary", 140, False, None),
                     ("installing", None, "primary", 170, True, 0.4))
            for label, glyph, kind, bw, enabled, progress in specs:
                bw = px(bw)
                b = k.button(xx, yy, bw, label, lambda: None, glyph=glyph, kind=kind, enabled=enabled,
                             tip="look for games again" if label == "scan" else "", tags=P)
                if progress is not None:
                    b.set(progress=progress)
                self.refs[label] = b
                xx += bw + px(14)
            gy = yy + px(46) + px(16)
            k.button(x0, gy, px(46), "", lambda: None, glyph="gear", tags=P)
            k.button(x0 + px(60), gy, px(46), "", lambda: None, glyph="folder", kind="ghost", tags=P)
            yy = px(228)
            routes = [("auto", "auto"), ("feeder", "feeder"), ("optiscaler", "OptiScaler"), ("remix", "RTX Remix")]
            self.refs["route"] = k.dropdown(x0, yy, px(300), self.route, routes, lambda v: setattr(self, "route", v),
                                            label="route", tags=P, auto_hint="auto: feeder (DX12)")
            presets = [(chr(65 + i), f"preset {chr(65 + i)}") for i in range(14)]
            k.dropdown(x0 + px(330), yy, px(220), self.preset, presets, lambda v: None, label="preset", tags=P,
                       changed=self.preset != "A")
            k.dropdown(x0 + px(580), yy, px(220), "4.55", [("4.55", "4.55 (pinned)")], lambda v: None, label="build",
                       tags=P, enabled=False)
            yy = px(320)
            k.toggle(x0, yy, "frame generation", self.fg, lambda v: None, tags=P)
            self.refs["watch the game"] = k.toggle(x0 + px(260), yy, "watch the game", self.watch, lambda v: None, tags=P)
            k.toggle(x0 + px(520), yy, "not here", False, lambda v: None, tags=P, enabled=False)
            k.toggle(x0 + px(520), yy + px(40), "on, not here", True, lambda v: None, tags=P, enabled=False)
            k.toggle(x0, yy + px(52), "a long label that wraps onto a second line inside its width", self.long,
                     lambda v: None, tags=P, width=px(330))
            yy = px(450)
            k.slider(x0 + px(9), yy, px(300), self.scale, 25, 100, 5, lambda v, f: None, tags=P)
            k.text(x0 + px(330), yy, f"{self.scale}%", T.MUTED, 10, tags=P)
            yy = px(490)
            self.refs["search"] = k.field(x0, yy, px(360), "search games", tags=P)
            k.field(x0 + px(390), yy, px(300), "profile name", glyph=None, value="cyberpunk", tags=P)
            yy = px(566)
            xx = x0
            for label, glyph in (("open folder", "folder"), ("copy", "copy"), ("report a problem", "bug")):
                tag, wid = k.link(xx, yy, label, lambda: None, glyph=glyph, tags=P)
                self.refs["link " + label] = tag
                xx += wid + px(28)
            yy = px(606)
            row = px(44)
            for i in range(ROWS):
                fill = T.SURF if i % 2 == 0 else T.BG
                c.create_rectangle(x0, yy, width - px(44), yy + row, fill=fill, outline="", tags=P)
                k.text(x0 + px(16), yy + row / 2, f"{i + 1:02d}", T.DIM, 9, tags=P)
                k.text(x0 + px(60), yy + row / 2,
                       f"Game number {i + 1} - {('DirectX 12', 'Vulkan', 'DirectX 11')[i % 3]}", T.TEXT, 10, tags=P)
                k.text(width - px(64), yy + row / 2, ("working", "not tried", "failed")[i % 3],
                       (T.OK, T.DIM, T.WARN)[i % 3], 9, anchor="e", tags=P)
                yy += row
            return yy + px(40)

    shell = Shell(root)
    root.state("normal")
    root.geometry(f"{w}x{h}+{x}+{y}")
    page = Gallery(shell)
    shell.add(page)
    shell.watching = (True, "watching")
    shell.on_help = lambda: [("read the guide", lambda: None), ("report a problem", lambda: None), ("about", lambda: None)]
    for t, tag in (("DLSS 5 Autopilot 2.1.1", "head"), ("scanning the library", ""),
                   ("found 41 games in 3 stores", ""), ("Cyberpunk 2077: DirectX 12, 64-bit", ""),
                   ("installing the feeder route", "warn"), ("ReShade 6.5.1 in place", "ok"),
                   ("DLSS5-Feeder 0.9.3 in place", "ok"), ("the game was started", ""),
                   ("no frames from the add-on after 20 s", "err"), ("working, 61 fps", "ok")):
        shell.write(t, tag)
    sb.pump(root, 0.4)
    shell.show("library", remember=False)
    shell.draw_rail()
    sb.pump(root, 0.4)

    st = a.state
    if st == "hover":
        for label in ("install and test", "scan"):
            page.refs[label]._paint(True)
        page.refs["route"]._hot(True)
        page.refs["watch the game"]._hot(True)
        for i in shell.content.find_withtag(page.refs["link copy"]):
            if shell.content.type(i) == "text":
                shell.content.itemconfigure(i, fill=T.TEXT)
        page.refs["search"].entry.focus_force()
        page.refs["search"]._focus(True)
    elif st == "menu":
        page.refs["route"].open()
    elif st == "toast":
        shell.toast("did it work?", "Cyberpunk 2077 closed after 12 min",
                    actions=(("yes", lambda: None, True), ("no", lambda: None, False)), timeout=0)
        shell.banner("update", "version 2.1.2 is out",
                     actions=(("update", lambda: None, True), ("notes", lambda: None, False)))
    elif st == "log":
        shell.toggle_log(True)
    elif st == "scrolled":
        shell.scroll_to(px(600))
    elif st == "dialog":
        root.after(300, lambda: shell.ask(
            "uninstall Cyberpunk 2077?",
            "Every file the tool put in the game folder goes, and the game's own files that were set aside come back.",
            ok="uninstall", danger=True))
    root.mainloop()
    return 0


if __name__ == "__main__":
    raise SystemExit(main())
