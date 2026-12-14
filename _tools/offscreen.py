"""DLSS5_OFFSCREEN=1 for the test and capture harnesses (test_all's _UiLive,
ui_sandbox and the tools built on it): every Tk window opens 30000 px up and
left of the screens and never takes the foreground, so a run does not pop up
over what the person is doing. PrintWindow(PW_RENDERFULLCONTENT) still
captures it there, and event_generate still reaches it.

The shipped app never imports this; the egui side reads the same variable in
rust/crates/ui/src/app.rs, for harness starts only (no_persist).
"""
from __future__ import annotations

import os
import re
import sys
from unittest.mock import patch

ACTIVE = os.environ.get("DLSS5_OFFSCREEN") == "1"
SHIFT = -30000
_GEO = re.compile(r"(\d+x\d+)?([+-]-?\d+)([+-]-?\d+)")
_SIZE = re.compile(r"\d+x\d+")


def noactivate(win) -> None:
    """WS_EX_NOACTIVATE on a Tk toplevel's frame: showing it takes no focus."""
    if sys.platform != "win32":
        return
    try:
        import ctypes
        u = ctypes.windll.user32
        u.GetWindowLongW.restype = ctypes.c_long
        h = int(win.wm_frame(), 16)
        u.SetWindowLongW(h, -20, u.GetWindowLongW(h, -20) | 0x08000000)
    except Exception:
        pass


def patches() -> list:
    """Every geometry a window asks for lands off the screens (a dialog
    centred on the screen too), 'zoomed' stays 'normal' (a zoomed window fills
    the person's monitor wherever it was placed), and focus_force only moves
    Tk's own focus. Tk rebuilds the extended style on every attributes set
    (-alpha), so NOACTIVATE goes back on after one."""
    import tkinter as tk
    real_geo, real_state, real_attr = tk.Wm.wm_geometry, tk.Wm.wm_state, tk.Wm.wm_attributes

    def geometry(self, newGeometry=None):
        if newGeometry:
            spec = str(newGeometry)
            m = _GEO.fullmatch(spec)
            if m:
                x, y = int(m.group(2).lstrip("+")), int(m.group(3).lstrip("+"))
                if x > SHIFT // 2:
                    x, y = x + SHIFT, y + SHIFT
                newGeometry = f"{m.group(1) or ''}+{x}+{y}"
            elif _SIZE.fullmatch(spec) and self.winfo_x() > SHIFT // 2:
                newGeometry = f"{spec}+{SHIFT}+{SHIFT}"
        return real_geo(self, newGeometry)

    def state(self, newstate=None):
        return real_state(self, "normal" if newstate == "zoomed" else newstate)

    def attributes(self, *args, **kw):
        out = real_attr(self, *args, **kw)
        if len(args) > 1 or kw:
            noactivate(self)
        return out
    return [patch.object(tk.Wm, "wm_geometry", geometry), patch.object(tk.Wm, "geometry", geometry),
            patch.object(tk.Wm, "wm_state", state), patch.object(tk.Wm, "state", state),
            patch.object(tk.Wm, "wm_attributes", attributes), patch.object(tk.Wm, "attributes", attributes),
            patch.object(tk.Misc, "focus_force", lambda self: self.focus_set())]


def place(root) -> None:
    """A fresh tk.Tk(): hidden before it is ever drawn, made non-activating,
    then shown where no screen is. Call with patches() started."""
    if not ACTIVE:
        return
    root.withdraw()
    root.update_idletasks()
    noactivate(root)
    root.geometry("+0+0")
    root.deiconify()
