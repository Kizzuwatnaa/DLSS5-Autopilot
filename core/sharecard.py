"""The share card: one PNG per game that shows what DLSS 5 did there.

    <Pictures>\\DLSS5-Autopilot\\<exe stem>-card-<UTC yyyymmddThhmmssZ>.png

It holds the probe add-on's newest on/off screenshot of the game, a frame
of the newest clip when there is one, the benchmark's frame rates, the
game's name, the graphics card, the driver and the route. Nothing is
uploaded: the card is a file in the person's own pictures folder, and
sharing it is theirs to do.

Anything missing is said on the card in its place ("no on/off
screenshot", "no benchmark") with the button that makes it, so a card made
early is still a true card.

Split so both twins can be compared:
  plan()    pure: every rectangle, picture slot and line of text with its
            position, size and colour. rust_diff compares it whole.
  render()  draws a plan: Pillow here, the image crate and the port's own
            glyph rasteriser in rust/crates/sharecard. Two font engines
            never agree to the pixel, so the diff checks the file (a PNG of
            the plan's size), not the pixels.
  make()    finds the pictures, plans, renders, returns the path.

Fonts are the ones the app already draws with: Segoe UI (bold for titles,
clip.py's burned-in labels use segoeuib.ttf) on Windows, DejaVu or Noto
Sans on Linux. No font at all is an error, not a card without words.

The names come from the writers: the probe saves `<exe stem>-<UTC
yyyymmddThhmmssZ>.png` (`-2`..`-9` for a second shot in the same second,
_research/probe/README.md) under %USERPROFILE%\\Pictures\\DLSS5-Autopilot;
clip.py saves `<safe name>-<UTC yyyymmdd-hhmmss>Z.mp4` under
Videos\\DLSS5-Autopilot.
"""
from __future__ import annotations

import os
import re
import tempfile
import time
from pathlib import Path

from . import benchmark, community

FOLDER = "DLSS5-Autopilot"
W, H = 1600, 900
BG = (11, 12, 14)
PANEL = (24, 26, 31)
TEXT = (236, 233, 226)
MUTED = (150, 156, 165)
AMBER = (230, 172, 80)
TITLE_MAX = 52
LINE_MAX = 90
SHOT_BOX = (48, 148, 1024, 640)
CLIP_BOX = (1112, 500, 440, 248)
COL = 1112
# Windows first, then the Linux families a Deck or a desktop ships
FONT_FILES = {
    False: ("segoeui.ttf", "/usr/share/fonts/truetype/dejavu/DejaVuSans.ttf",
            "/usr/share/fonts/TTF/DejaVuSans.ttf", "/usr/share/fonts/dejavu/DejaVuSans.ttf",
            "/usr/share/fonts/noto/NotoSans-Regular.ttf",
            "/usr/share/fonts/truetype/noto/NotoSans-Regular.ttf"),
    True: ("segoeuib.ttf", "/usr/share/fonts/truetype/dejavu/DejaVuSans-Bold.ttf",
           "/usr/share/fonts/TTF/DejaVuSans-Bold.ttf", "/usr/share/fonts/dejavu/DejaVuSans-Bold.ttf",
           "/usr/share/fonts/noto/NotoSans-Bold.ttf",
           "/usr/share/fonts/truetype/noto/NotoSans-Bold.ttf"),
}
NO_SHOT = ("no on/off screenshot",
           "in the game, press Home, open the DLSS 5 Autopilot tab and press 'on/off screenshot'.")
NO_BENCH = ("no benchmark",
            "press 'benchmark 60 s' on the game's page",
            "with the game running and DLSS 5 on.")
NO_FONT = "No font to write the card with (looked for Segoe UI, DejaVu Sans and Noto Sans)."
NO_PIL = "This build cannot draw pictures (Pillow is missing) - use the main dlss5-autopilot.exe."
NO_NAME = "Nine cards were already made this second - wait a second and try again."
NO_WRITE = "Could not save the card in {folder}."

SHOT_NAME = re.compile(r"(.+)-([0-9]{8})[Tt]([0-9]{6})[Zz](?:-([2-9]))?\.[Pp][Nn][Gg]")
CLIP_NAME = re.compile(r"(.+)-([0-9]{8})-([0-9]{6})[Zz]\.[Mm][Pp]4")


class CardError(Exception):
    pass


def _lower(s: str) -> str:
    return "".join(chr(ord(c) + 32) if "A" <= c <= "Z" else c for c in s)


def safe_name(name: str) -> str:
    """clip.safe_name: the name clip.py gives a game's clips."""
    s = re.sub(r"[^A-Za-z0-9._-]+", "_", name).strip("._ ")[:60].strip("._ ")
    return s or "clip"


def place(kind: str, env: dict | None = None) -> Path:
    """%USERPROFILE%\\<kind>\\DLSS5-Autopilot - where the probe and clip.py
    write ("Pictures", "Videos"); the home folder where USERPROFILE is unset."""
    e = os.environ if env is None else env
    home = e.get("USERPROFILE") or e.get("HOME") or str(Path.home())
    return Path(home) / kind / FOLDER


def find_shot(folder, exe_stem: str) -> str | None:
    """The newest probe screenshot of this game in `folder`, or None.
    Newest by the name's own UTC stamp, then its -2..-9: the clock the
    probe wrote, not a file time a copy or a sync rewrites."""
    want = _lower(str(exe_stem or ""))
    if not want:
        return None
    best, key = None, None
    try:
        names = os.listdir(folder)
    except OSError:
        return None
    for n in names:
        m = SHOT_NAME.fullmatch(n)
        if not m or _lower(m.group(1)) != want:
            continue
        k = (m.group(2), m.group(3), m.group(4) or "1", n)
        if key is None or k > key:
            best, key = n, k
    return str(Path(folder) / best) if best else None


def find_clip(folder, exe_stem: str) -> str | None:
    """The newest clip.py clip of this game in `folder`, or None."""
    want = _lower(safe_name(str(exe_stem or "")))
    best, key = None, None
    try:
        names = os.listdir(folder)
    except OSError:
        return None
    for n in names:
        m = CLIP_NAME.fullmatch(n)
        if not m or _lower(m.group(1)) != want:
            continue
        k = (m.group(2), m.group(3), n)
        if key is None or k > key:
            best, key = n, k
    return str(Path(folder) / best) if best else None


def stamp(now: int) -> str:
    if isinstance(now, bool) or not isinstance(now, int) or not 0 <= now < 32503680000:
        raise ValueError("time out of range")
    return time.strftime("%Y%m%dT%H%M%SZ", time.gmtime(now))


def out_path(folder, exe_stem: str, now: int) -> str:
    """The first free <stem>-card-<stamp>.png, then -2 .. -9 (the probe's
    rule for a second picture in the same second). Raises CardError."""
    base = f"{safe_name(exe_stem)}-card-{stamp(now)}"
    for nth in ("", "-2", "-3", "-4", "-5", "-6", "-7", "-8", "-9"):
        p = Path(folder) / f"{base}{nth}.png"
        if not p.exists():
            return str(p)
    raise CardError(NO_NAME)


def fit(iw: int, ih: int, box) -> list[int]:
    """[x, y, w, h]: a picture iw x ih inside `box` (x, y, w, h), whole and
    centred. Integer arithmetic, so both twins put it on the same pixel."""
    bx, by, bw, bh = box
    if iw * bh >= ih * bw:
        w, h = bw, max(1, ih * bw // iw)
    else:
        w, h = max(1, iw * bh // ih), bh
    return [bx + (bw - w) // 2, by + (bh - h) // 2, w, h]


def _cut(s: str, n: int) -> str:
    s = " ".join(str(s or "").split())
    return s if len(s) <= n else s[:n - 3].rstrip() + "..."


def _wrap(s: str, n: int) -> list[str]:
    """One line of at most n characters, or two: the words that fit, then
    the rest (cut at n). A first word longer than n is cut on its own."""
    words = " ".join(str(s or "").split()).split(" ")
    first, i = "", 0
    while i < len(words) and len((first + " " + words[i]).strip()) <= n:
        first = (first + " " + words[i]).strip()
        i += 1
    if not first:
        return [_cut(s, n)]
    rest = " ".join(words[i:])
    return [first] + ([_cut(rest, n)] if rest else [])


def _t(x, y, size, bold, color, text):
    return {"x": x, "y": y, "size": size, "bold": bold, "color": list(color), "text": text}


def plan(game: str, exe_stem: str, gpu: str, driver: str, route: str,
         bench, shot, clip, version: str, now: int) -> dict:
    """Everything the card draws. `bench` is benchmark.parse()'s result (or
    None); `shot` and `clip` are [path, width, height] of a picture that
    was read whole, or None."""
    texts, rects, images, missing = [], [], [], []
    name = _cut(game or exe_stem or "?", TITLE_MAX)
    texts.append(_t(48, 40, 40, True, TEXT, name))
    sub = " | ".join([_cut(gpu, 40) or "graphics card unknown",
                      f"driver {_cut(driver, 20)}" if driver else "driver unknown",
                      f"route: {_cut(community.route_name(route), 40)}" if route else "route unknown"])
    texts.append(_t(48, 96, 22, False, MUTED, sub))
    rects.append({"x": SHOT_BOX[0], "y": SHOT_BOX[1], "w": SHOT_BOX[2], "h": SHOT_BOX[3],
                  "color": list(PANEL)})
    if shot:
        x, y, w, h = fit(shot[1], shot[2], SHOT_BOX)
        images.append({"slot": "shot", "path": shot[0], "x": x, "y": y, "w": w, "h": h})
    else:
        missing.append("screenshot")
        texts.append(_t(80, 420, 28, True, TEXT, NO_SHOT[0]))
        texts.append(_t(80, 464, 20, False, MUTED, NO_SHOT[1]))
    texts.append(_t(COL, 148, 20, True, AMBER, "benchmark"))
    s = benchmark.summary(bench) if bench else {}
    if s:
        texts.append(_t(COL, 184, 64, True, TEXT, f"{s['on_fps']} fps"))
        texts.append(_t(COL, 266, 22, False, MUTED, "with DLSS 5 on"
                        + (f", 1% low {s['on_low_fps']}" if s["on_low_fps"] else "")))
        texts.append(_t(COL, 308, 44, True, TEXT, f"{s['off_fps']} fps"))
        texts.append(_t(COL, 366, 22, False, MUTED, "with DLSS 5 off"
                        + (f", 1% low {s['off_low_fps']}" if s["off_low_fps"] else "")))
        # the cost line, or "No cost measured: ..." over two lines
        y = 410
        for part in _wrap(s["lines"][2], 44):
            texts.append(_t(COL, y, 22, False, AMBER, part))
            y += 30
        if len(s["lines"]) > 3:
            texts.append(_t(COL, y + 4, 20, False, MUTED, _cut(s["lines"][3], 44)))
    else:
        missing.append("benchmark")
        texts.append(_t(COL, 184, 28, True, TEXT, NO_BENCH[0]))
        texts.append(_t(COL, 228, 20, False, MUTED, NO_BENCH[1]))
        texts.append(_t(COL, 256, 20, False, MUTED, NO_BENCH[2]))
    if clip:
        x0, y0, bw, bh = CLIP_BOX
        rects.append({"x": x0, "y": y0, "w": bw, "h": bh, "color": list(PANEL)})
        x, y, w, h = fit(clip[1], clip[2], CLIP_BOX)
        images.append({"slot": "clip", "path": clip[0], "x": x, "y": y, "w": w, "h": h})
        texts.append(_t(COL, y0 + bh + 8, 18, False, MUTED, "a frame from the clip"))
    when = time.strftime("%Y-%m-%d %H:%M", time.gmtime(now)) if stamp(now) else ""
    texts.append(_t(48, 830, 18, False, MUTED,
                    _cut(f"{when} UTC" if when else "", LINE_MAX)))
    return {"w": W, "h": H, "bg": list(BG), "rects": rects, "images": images,
            "texts": texts, "missing": missing}


def font_file(bold: bool, windir: str | None = None) -> str | None:
    """The font this card writes with, or None."""
    wd = windir if windir is not None else os.environ.get("WINDIR", r"C:\Windows")
    for f in FONT_FILES[bool(bold)]:
        p = Path(f) if f.startswith("/") else Path(wd) / "Fonts" / f
        if p.is_file():
            return str(p)
    return None


def _pil():
    try:
        from PIL import Image, ImageDraw, ImageFont
    except ImportError:
        raise CardError(NO_PIL) from None
    return Image, ImageDraw, ImageFont


def load(path) -> object | None:
    """A picture read whole, as RGB, or None when it cannot be."""
    if not path:
        return None
    Image, _d, _f = _pil()
    try:
        with Image.open(path) as im:
            if im.format != "PNG":
                return None
            return im.convert("RGB")
    except Exception:
        return None


def render(p: dict, out: str, pictures: dict | None = None) -> None:
    """Draw plan `p` into `out` (PNG, written beside it and moved over).
    `pictures` maps a slot's path to the picture load() already read."""
    Image, ImageDraw, ImageFont = _pil()
    faces = {b: font_file(b) for b in (False, True)}
    if not faces[False] or not faces[True]:
        raise CardError(NO_FONT)
    img = Image.new("RGB", (p["w"], p["h"]), tuple(p["bg"]))
    d = ImageDraw.Draw(img)
    for r in p["rects"]:
        d.rectangle([r["x"], r["y"], r["x"] + r["w"] - 1, r["y"] + r["h"] - 1], fill=tuple(r["color"]))
    for im in p["images"]:
        src = (pictures or {}).get(im["path"]) or load(im["path"])
        if src is None:
            continue
        img.paste(src.resize((im["w"], im["h"]), Image.LANCZOS), (im["x"], im["y"]))
    cache: dict = {}
    for t in p["texts"]:
        key = (t["bold"], t["size"])
        if key not in cache:
            cache[key] = ImageFont.truetype(faces[t["bold"]], t["size"])
        d.text((t["x"], t["y"]), t["text"], font=cache[key], fill=tuple(t["color"]))
    tmp = out + ".tmp"
    try:
        img.save(tmp, "PNG")
        os.replace(tmp, out)
    except OSError:
        try:
            os.unlink(tmp)
        except OSError:
            pass
        raise CardError(NO_WRITE.format(folder=str(Path(out).parent))) from None


def clip_still(mp4: str, at: float = 1.5) -> str | None:
    """One frame of a clip as a PNG in the temp folder, through ffmpeg (the
    video player's copy or PATH). None when there is no ffmpeg or it fails.
    The clip starts with DLSS 5 on (clip.timeline), so 1.5 s is an "on" frame."""
    from . import child, clip as cl
    import subprocess
    ff = cl.find_ffmpeg()
    if ff is None or not mp4:
        return None
    fd, out = tempfile.mkstemp(prefix="dlss5-card-", suffix=".png")
    os.close(fd)
    try:
        r = child.run([str(ff), "-v", "error", "-ss", str(at), "-i", str(mp4), "-frames:v", "1",
                       "-y", out], capture_output=True, timeout=30,
                      creationflags=getattr(subprocess, "CREATE_NO_WINDOW", 0))
        if r.returncode == 0 and os.path.getsize(out) > 0:
            return out
    except Exception:
        pass
    try:
        os.unlink(out)
    except OSError:
        pass
    return None


def make(game: str, exe, *, route: str = "", gpu_name: str = "", driver: str = "",
         bench=None, version: str = "", pictures=None, videos=None, clip=True,
         now: int | None = None) -> str:
    """Make the card and return its path. `bench` is benchmark.read()'s
    result or None; `clip` is True (the newest clip of this game, when
    ffmpeg is there), False (none), or a PNG to use as the clip frame.
    Raises CardError with the sentence for the person."""
    _pil()
    if not font_file(False) or not font_file(True):
        raise CardError(NO_FONT)
    now = int(time.time()) if now is None else now
    stem = Path(exe).stem if exe else safe_name(game or "game")
    pics = Path(pictures) if pictures else place("Pictures")
    vids = Path(videos) if videos else place("Videos")
    got: dict = {}
    shot = None
    sp = find_shot(pics, stem)
    im = load(sp)
    if im is not None:
        got[sp] = im
        shot = [sp, im.width, im.height]
    clip_dims, still = None, None
    if clip is True:
        still = clip_still(find_clip(vids, stem) or "")
        cp = still
    else:
        cp = str(clip) if clip else None
    try:
        im = load(cp)
        if im is not None:
            got[cp] = im
            clip_dims = [cp, im.width, im.height]
        p = plan(game, stem, gpu_name, driver, route, bench, shot, clip_dims, version, now)
        try:
            pics.mkdir(parents=True, exist_ok=True)
        except OSError:
            raise CardError(NO_WRITE.format(folder=str(pics))) from None
        out = out_path(pics, stem, now)
        render(p, out, got)
        return out
    finally:
        if still:
            try:
                os.unlink(still)
            except OSError:
                pass


__all__ = ["make", "plan", "render", "fit", "find_shot", "find_clip", "out_path", "place",
           "CardError", "font_file"]
