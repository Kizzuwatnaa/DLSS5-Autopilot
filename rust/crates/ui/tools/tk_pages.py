r"""The Tk half of the real-window comparison: Python's real core.ui App on a
sandboxed library, driven by the same state script ui-pages walks.

    python tk_pages.py --scale 1.5 --size 1880x990 --pos 10,10 --script S.json --out DIR [--frozen] [--empty]

Same arguments and the same capture protocol as ui-pages (rust/crates/ui/src/
drive.rs): at a {"capture": name} step it writes <out>/<name>.ready and waits
for <out>/<name>.done. Every input is a real Tk event (event_generate), never
a handler call - except "open", "page" and "run", which ui-pages also does
without a click.

Verbs: page, open, run, click (label, kind, nth, right), hover, wheel, key,
type, wait, until, capture, quit. A step with "side": "rs" is skipped here. Tk-only: {"mode": "install:ok|hold|fail"}
and {"mode": "release"} script the installer (ui-pages ignores them; it
gets the same story from the fixture's answers). "fake" and "answer" are
ui-pages' and do nothing here.

Nothing is written outside a temporary folder and %TEMP%\dlss5-pages-games
(the fake game folders, at the same paths for both windows).
"""
from __future__ import annotations

import argparse
import json
import os
# test and capture windows open off the screens and never take focus
# (_tools/offscreen.py, ui/src/app.rs); DLSS5_OFFSCREEN=0 shows them
os.environ.setdefault("DLSS5_OFFSCREEN", "1")
import shutil
import sys
import threading
import time
import tkinter as tk
from pathlib import Path
from unittest.mock import patch

SRC = Path(__file__).resolve().parents[4]
sys.path.insert(0, str(SRC))
sys.path.insert(0, str(SRC / "_tools"))
from ui_sandbox import Sandbox  # noqa: E402

GAMES_ROOT = Path(os.environ.get("TEMP", ".")) / "dlss5-pages-games"

# name, api, bits, installed route ("" = not installed), extra files, store
LIBRARY = (
    ("Half-Life 2", "DX9", 32, "", (), "Steam"),
    ("Cyberpunk 2077", "DX12", 64, "feeder", ("nvngx_dlss.dll",), "Steam"),
    ("The Witcher 3", "DX11", 64, "optiscaler", ("nvngx_dlss.dll",), "GOG"),
    ("Doom Eternal", "Vulkan", 64, "", (), "Steam"),
    ("Quake III Arena", "OpenGL", 32, "", (), "Manual"),
    ("Apex Legends", "DX11", 64, "", ("EasyAntiCheat/EasyAntiCheat_x64.dll",), "Steam"),
    ("The Elder Scrolls V Skyrim Special Edition Anniversary Upgrade With Every Creation", "DX11", 64, "",
     (), "Steam"),
    ("Elden Ring", "DX12", 64, "", (), "Steam"),
)

ROUTE_FILES = {
    "feeder": ["dxgi.dll", "dlss5-feed.addon64", "ReShade.ini"],
    "optiscaler": ["dxgi.dll", "OptiScaler.ini", "nvngx.dll"],
}


def make_games():
    """The fake game folders (the same paths for every run and both windows)."""
    from core import games
    out = []
    for name, api, bits, route, extra, store in LIBRARY:
        d = GAMES_ROOT / name.replace(":", "")
        if d.is_dir() and d.parent == GAMES_ROOT:
            shutil.rmtree(d, ignore_errors=True)       # what an earlier run installed into it
        d.mkdir(parents=True, exist_ok=True)
        (d / "Game.exe").write_bytes(b"MZ" + b"\0" * 200)
        for n in extra:
            (d / n).parent.mkdir(parents=True, exist_ok=True)
            (d / n).write_bytes(b"MZ")
        rec = d / "dlss5-autopilot.json"
        if route:
            files = ROUTE_FILES[route]
            for n in files:
                (d / n).write_bytes(b"MZ")
            rec.write_text(json.dumps(
                {"version": 1, "complete": True, "exe": "Game.exe", "bitness": bits, "api": api,
                 "proxy": "dxgi.dll", "path": route, "files": files}), encoding="utf8")
        elif rec.exists():
            rec.unlink()          # an earlier run installed into it
        out.append(games.Game(name=name, folder=d, exe=d / "Game.exe", bitness=bits, api=api, source=store))
    return out


def save_library(gs):
    """Saved the way a scan saves it, so the window opens on it."""
    from core import gpu, library, update
    from core.ui.ctl_library import LibraryControl
    sm = None
    try:
        sm = gpu.detect()[1]
    except Exception:
        pass
    rows = {(str(g.folder), str(g.exe)): LibraryControl.inspect_row(g, sm) for g in gs}
    library.save(gs, rows, update.VERSION, sm)


# ---------------------------------------------------------------- the installer, scripted
class Installer:
    """installer.install as a story: ok, hold (mid-progress until released) or fail."""
    STEPS = ("checking the game", "downloading ReShade", "downloading the feeder", "writing the files")

    def __init__(self):
        self.mode = "ok"
        self.go = threading.Event()

    def install(self, g, opt, on_step=None, on_prog=None, on_log=None):
        from core import installer
        n = len(self.STEPS)
        hold = self.mode == "hold"
        for i, s in enumerate(self.STEPS):
            if on_step:
                on_step(i, n, s)
            if on_log:
                on_log(f"  {s}")
            if on_prog and i == 1:
                on_prog(0.45, "ReShade 6.5.1  2.1 / 4.7 MB")
            if hold and i == 1:
                self.go.wait(30)
                hold = False
            if self.mode == "fail" and i == 1:
                raise installer.InstallError("ReShade could not be downloaded: the network is switched off")
            time.sleep(0.05)
        # nothing is written: ui-pages reads the same folders from disk and its
        # fake installer cannot write them, so both windows stay on "install"
        files = ROUTE_FILES["feeder"]
        return installer.Report(written=list(files), notes=["ReShade 6.5.1 in place"])


# ---------------------------------------------------------------- the window
def start_app(sb, scale, size, pos, frozen):
    from core.ui import motion
    if frozen:
        # every animation at its end at once; a loop (its done starts it again) stops at one pass
        ending: set = set()

        def run(self, key, ms, step, done=None):
            try:
                step(1.0)
            except Exception:
                return
            if done and key not in ending:
                ending.add(key)
                try:
                    done()
                finally:
                    ending.discard(key)
        motion.Motion.run = run
    app = sb.app(scale=scale, size=size)
    app.root.geometry(f"{size[0]}x{size[1]}+{pos[0]}+{pos[1]}")
    sb.pump(app.root, 0.3)
    return app


KEYS = {"Enter": "Return", "Escape": "Escape", "Tab": "Tab", "Backspace": "BackSpace", "Space": "space",
        "ArrowDown": "Down", "ArrowUp": "Up", "ArrowLeft": "Left", "ArrowRight": "Right",
        "PageDown": "Next", "PageUp": "Prior", "Home": "Home", "End": "End", "Delete": "Delete"}
KINDS = {"Button": "button", "Link": "link", "Dropdown": "dropdown", "Toggle": "toggle", "Slider": "slider",
         "Field": "field", "MenuRow": "menurow", "Item": "item"}


class Driver:
    def __init__(self, sb, app, steps, out: Path | None, installer: Installer):
        self.sb, self.app, self.steps, self.out, self.inst = sb, app, steps, out, installer
        self.root, self.shell = app.root, app.shell
        self.i = 0
        self.wait_until = 0.0
        self.capture = None
        self.until = None
        self.failures: list[str] = []
        self.done = False
        self.ended = False
        self.snapshots = True          # record.py turns them off: nobody looks

    # ------------------------------------------------------------ finding controls
    def kits(self):
        s = self.shell
        return [k for k in (s.kit, s.banner_kit, s.bottom_kit, s.rail_kit, getattr(s, "log_head_kit", None)) if k]

    def controls(self):
        """(canvas, tag, kind, label) for every control drawn, menus and cards too."""
        from core.ui import kit as K
        out = []
        for k in self.kits():
            for tag, kind, label in k.controls():
                out.append((k.c, tag, kind, label))
            for layer in reversed(k.layers):
                m = getattr(getattr(layer, "wheel", None), "__self__", None)
                if isinstance(m, K.Menu):
                    for r, it in enumerate(m.items):
                        if it and k.c.find_withtag(f"{m.tag}r{r}"):
                            out.append((k.c, f"{m.tag}r{r}", "menurow", it[0]))
        # the rail draws its buttons outside the registry
        rc = self.shell.rail_c
        for t in ("help", "watch", "library", "dlss", "video", "remix", "vr"):
            if rc.find_withtag(f"nav_{t}"):
                out.append((rc, f"nav_{t}", "item", f"nav_{t}"))
        page = self.shell.page
        for n, cd in enumerate(getattr(page, "cards", None) or []):
            if self.shell.content.find_withtag(f"card{n}"):
                out.append((self.shell.content, f"card{n}", "item", cd["g"].name))
        return out

    def matching(self, step):
        label = next((step[k] for k in ("click", "hover", "wheel", "label") if isinstance(step.get(k), str)), "")
        kind = KINDS.get(step.get("kind", ""), None)
        cs = [c for c in self.controls() if kind is None or c[2] == kind]
        exact = [c for c in cs if c[3] == label]
        if exact:
            return exact
        pre = [c for c in cs if c[3].startswith(label)]
        if pre or not step.get("contains"):
            return pre
        return [c for c in cs if label in c[3]]

    def xy(self, canvas, tag, at=None):
        if canvas is self.shell.content:
            self.sb.reveal(self.shell, tag)
        box = canvas.bbox(tag)
        if not box:
            return None
        fx, fy = (at or (0.5, 0.5))
        return (int(box[0] + (box[2] - box[0]) * fx - canvas.canvasx(0)),
                int(box[1] + (box[3] - box[1]) * fy - canvas.canvasy(0)))

    # ------------------------------------------------------------ the loop
    def tick(self, again=True):
        # scheduled first: a step that opens a modal (it waits in its own loop) keeps the walk going
        if again and not self.ended:
            self.root.after(40, self.tick)
        if self.done or getattr(self, "_in", False):
            return
        self._in = True
        try:
            self._tick()
        except Exception as e:
            import traceback
            self.failures.append(f"step {self.i}: {type(e).__name__}: {e}")
            traceback.print_exc()
        finally:
            self._in = False

    def _tick(self):
        if self.capture:
            done = self.out / f"{self.capture}.done"
            if not done.is_file():
                return
            done.unlink()
            self.capture = None
        if time.monotonic() < self.wait_until:
            return
        if self.until:
            label, t = self.until
            found = bool(self.matching({"label": label, "contains": True}))
            if not found and time.monotonic() < t:
                return
            if not found:
                self.failures.append(f"'{label}' never appeared")
            self.until = None
        if self.i >= len(self.steps):
            self.finish()
            return
        s = self.steps[self.i]
        self.i += 1
        if s.get("side") == "rs":
            return              # a step only the egui window needs (it draws in-window what Tk opens apart)
        # a click (or a handler) that opens a modal waits inside it: the walk must
        # go on from the modal's loop. Every other step keeps later ticks out.
        self._in = not ("click" in s or "run" in s)
        self.step(s)

    def settle(self, ms):
        self.wait_until = time.monotonic() + ms / 1000.0

    def finish(self):
        self.done = True
        if self.failures:
            print("tk_pages:", *self.failures, sep="\n  ", file=sys.stderr)
        if self.out:
            (self.out / "tk-report.json").write_text(json.dumps({"failed": self.failures}, indent=1), encoding="utf8")

        def end():
            # a modal still open waits in tkwait, which quit does not end: close it first
            for w in self.root.winfo_children():
                if isinstance(w, tk.Toplevel):
                    try:
                        w.destroy()
                    except tk.TclError:
                        pass
            self.ended = True
            self.root.quit()
        self.root.after(50, end)

    def step(self, s):
        app, shell = self.app, self.shell
        if "page" in s:
            shell.show(s["page"])
            self.settle(250)
        elif "open" in s:
            gs = app.all_games
            if s["open"] < len(gs):
                app.open_game(gs[s["open"]])
            self.settle(800)
        elif "run" in s:
            self.handler(s["run"], s.get("arg"))
            self.settle(s.get("ms", 400))
        elif any(k in s for k in ("click", "hover", "wheel")):
            m = self.matching(s)
            n = s.get("nth", 0)
            if n >= len(m):
                have = ", ".join(f"{c[2]}:{c[3]}" for c in self.controls()[:80])
                self.failures.append(f"step {self.i - 1}: no control for {s} (have: {have})")
                return
            canvas, tag = m[n][0], m[n][1]
            p = self.xy(canvas, tag, s.get("at"))
            if p is None:
                self.failures.append(f"step {self.i - 1}: {s} is not drawn")
                return
            x, y = p
            canvas.event_generate("<Motion>", x=x, y=y, when="now")
            if "click" in s:
                b = 3 if s.get("right") else 1
                self.settle(s.get("ms", 350))
                canvas.event_generate(f"<Button-{b}>", x=x, y=y, when="now")
                canvas.event_generate(f"<ButtonRelease-{b}>", x=x, y=y, when="now")
            if "dy" in s:
                canvas.event_generate("<MouseWheel>", delta=int(-s["dy"] * 120), x=x, y=y,
                                      rootx=canvas.winfo_rootx() + x, rooty=canvas.winfo_rooty() + y, when="now")
            self.settle(s.get("ms", 350))
        elif "move" in s or "press_at" in s:
            x, y = s.get("move") or s.get("press_at")
            w = self.root.winfo_containing(self.root.winfo_rootx() + x, self.root.winfo_rooty() + y) or self.root
            lx, ly = x - (w.winfo_rootx() - self.root.winfo_rootx()), y - (w.winfo_rooty() - self.root.winfo_rooty())
            w.event_generate("<Motion>", x=lx, y=ly, when="now")
            if "press_at" in s:
                w.event_generate("<Button-1>", x=lx, y=ly, when="now")
                w.event_generate("<ButtonRelease-1>", x=lx, y=ly, when="now")
            self.settle(300)
        elif "key" in s:
            w = self.root.focus_get() or shell.content
            mods = s.get("mods", "")
            ks = KEYS.get(s["key"], s["key"].lower() if len(s["key"]) == 1 else s["key"])
            pre = ("Control-" if "ctrl" in mods else "") + ("Shift-" if "shift" in mods else "")
            w.event_generate(f"<{pre}KeyPress-{ks}>", when="now")
            w.event_generate(f"<{pre}KeyRelease-{ks}>", when="now")
            self.settle(300)
        elif "type" in s:
            for ch in s["type"]:
                w = self.root.focus_get() or shell.content
                ks = "space" if ch == " " else ch
                w.event_generate("<KeyPress>", keysym=ks, when="now")
                w.event_generate("<KeyRelease>", keysym=ks, when="now")
                self.root.update()
            self.settle(150 + 20 * len(s["type"]))
        elif "wait" in s:
            self.settle(s["wait"])
        elif "until" in s:
            self.until = (s["until"], time.monotonic() + s.get("ms", 4000) / 1000.0)
        elif "mode" in s:
            m = s["mode"]
            if m == "release":
                self.inst.go.set()
            else:
                self.inst.mode = m.split(":", 1)[1]
                self.inst.go.clear()
        elif "capture" in s:
            if self.out:
                self.out.mkdir(parents=True, exist_ok=True)
                # the pumps below run Tk's timer too: no tick may take the next step meanwhile
                self._in = True
                self.root.update()
                if not s.get("keep_pointer"):
                    # as ui-pages does (PointerGone, 250 ms): no hover left from the last step
                    c = shell.content
                    c.event_generate("<Motion>", x=1, y=1, when="now")
                    c.event_generate("<Leave>", when="now")
                    t = time.monotonic() + 0.25
                    while time.monotonic() < t:
                        self.root.update()
                        time.sleep(0.01)
                if self.snapshots:
                    self.snap(s["capture"])
                (self.out / f"{s['capture']}.ready").write_bytes(b"")
                self.capture = s["capture"]
        elif "close_windows" in s:
            # Tk-only: the separate windows a state opened (ui-pages draws them inside its window)
            for w in self.root.winfo_children():
                if isinstance(w, tk.Toplevel):
                    try:
                        w.destroy()
                    except tk.TclError:
                        pass
            self.settle(300)
        elif "dump" in s:
            if self.out:
                self.out.mkdir(parents=True, exist_ok=True)
                rows = [[kind, label] for _c, _t, kind, label in self.controls()]
                page = getattr(shell.page, "name", None)
                (self.out / f"{s['dump']}.controls.json").write_text(
                    json.dumps({"page": page, "controls": rows}, indent=0), encoding="utf8")
        elif "quit" in s:
            self.finish()

    def snap(self, name):
        """This process's windows, captured here on the Tk thread (PrintWindow
        of our own windows, the dialogs composited over the main one) into
        <out>/<name>.rgb for compare.py. Asked from compare.py's process, the
        same PrintWindow now and then left Tk blocked inside one event."""
        try:
            import compare as C
            frame = int(self.root.wm_frame(), 16)
            C.grab_pid(os.getpid(), frame, 0).save_rgb(self.out / f"{name}.rgb")
        except Exception as e:
            self.failures.append(f"capture {name}: {type(e).__name__}: {e}")

    def handler(self, name, arg):
        a = self.app
        table = {
            "game.install": a.install, "game.uninstall": getattr(a, "uninstall", None),
            "game.autopilot": getattr(a, "autopilot", None), "game.preview": getattr(a, "preview", None),
            "game.diagnose": getattr(a, "diagnose", None), "lib.scan": a.scan,
            "watch.toggle": a.toggle_watch, "dlss.scan": getattr(a, "dlss_scan", None),
            "game.compare": getattr(a, "compare", None), "app.report": lambda: a.report_bug("bug"),
        }
        if name == "lib.query":
            a.query = arg or ""
            a.refresh("library")
            return
        fn = table.get(name)
        if fn is None:
            self.failures.append(f"no handler '{name}'")
            return
        # a handler that opens a modal waits in it: after the walk has moved on
        self.root.after(1, fn)


def run(root, d) -> None:
    """The event loop, with the walk ticked from it as well as from Tk's timer:
    a capture (PrintWindow from compare.py) now and then left Tk's timer chain
    dead and the walk waiting forever, with mainloop idle."""
    import _tkinter
    root.after(300, d.tick)
    while not d.ended:
        try:
            # a bounded batch, not update(): update() runs until no event is left and
            # never returned once something kept posting them
            for _ in range(400):
                if not root.tk.dooneevent(_tkinter.DONT_WAIT):
                    break
        except tk.TclError:
            break
        d.tick(again=False)
        time.sleep(0.01)


def read_script(p):
    v = json.loads(Path(p).read_text(encoding="utf8"))
    return v.get("steps", []) if isinstance(v, dict) else v


def setup(sb, empty: bool):
    """The library on disk and the patches both windows' stories share."""
    from core import games, installer
    gs = make_games()
    if not empty:
        save_library(gs)
    inst = Installer()
    sb._start(patch.object(installer, "install", inst.install))
    # a scan finds the sandbox games, never this machine's
    sb._start(patch.object(games, "quick_scan", lambda known, progress=None: (list(gs), [])))
    sb._start(patch.object(games, "scan_all", lambda progress=None: list(gs)))
    return gs, inst


def parse(argv=None):
    ap = argparse.ArgumentParser()
    ap.add_argument("--scale", type=float, default=1.0)
    ap.add_argument("--size", default="1400x900")
    ap.add_argument("--pos", default="10,10")
    ap.add_argument("--script")
    ap.add_argument("--out")
    ap.add_argument("--frozen", action="store_true")
    ap.add_argument("--empty", action="store_true", help="no saved library (the empty state)")
    a = ap.parse_args(argv)
    a.wh = tuple(int(v) for v in a.size.lower().split("x"))
    a.xy = tuple(int(v) for v in a.pos.replace("x", ",").split(","))
    return a


def main() -> int:
    a = parse()
    import faulthandler
    # a walk that stops moving says where it stands (compare.py keeps this in tk.log.txt)
    faulthandler.dump_traceback_later(90, repeat=True)
    sb = Sandbox(prefix="ui_pages_")
    _gs, inst = setup(sb, a.empty)
    app = start_app(sb, a.scale, a.wh, a.xy, a.frozen)
    steps = read_script(a.script) if a.script else []
    d = Driver(sb, app, steps, Path(a.out) if a.out else None, inst)
    if steps:
        run(app.root, d)
    else:
        app.root.mainloop()
    for e in sb.errors[:5]:
        print("tk error:", e, file=sys.stderr)
    return 1 if d.failures else 0


if __name__ == "__main__":
    code = main()
    sys.stdout.flush()
    sys.stderr.flush()
    os._exit(code)          # a worker the window started must not keep the process alive
