"""The settings of one game, in place on its page.

Every row asks the controller whether it is shown for the route
(`shown_setting`) - the same rule Options is built with - so a setting is
on the page exactly when it does something. "auto" is drawn dim with what
it resolves to; only a setting the person changed is drawn in the accent.
Labels are the names the diagnosis and the docs use for these controls.
"""
from __future__ import annotations

from .. import dlss, optiscaler
from ..i18n import t, t_or
from . import theme as T

FPS_CHOICES = [("", "off")] + [(str(v), f"{v} fps") for v in (30, 40, 45, 50, 60, 72, 90, 100, 120, 144, 165, 240)]

# key, label, kind, tip - in English, as the diagnosis and the docs name them;
# drawn through set.<key> / set.<key>.hint (t_or: a row without a key keeps
# the English here). The group names draw through set.section.<group>.
GROUPS = (
    ("setup", (
        ("route", "route", "dd", "which way DLSS 5 gets into this game"),
        ("bits", "architecture", "dd", "this executable is protected and cannot be read - pick 64 or 32-bit"),
        ("exe", "target exe", "dd", "the executable the game really starts"),
        ("api", "graphics api", "dd", "what the game renders with - auto reads the executable"),
        ("opti_proxy", "loads as", "dd", "the name OptiScaler is loaded under; try another if nothing loads"),
        ("reshade_proxy", "reshade loads as", "dd", "the name ReShade is loaded under; try d3d11.dll if dxgi does nothing"),
        ("provider", "motion vectors", "dd", "where the feeder gets motion from"),
        ("renodx", "dlss5 add-on", "dd", "auto picks the newest build that works on this driver and route"),
        ("dlssnr", "nvngx_dlssnr", "dd", "the neural runtime - auto matches your card"),
        ("dlss", "nvngx_dlss", "dd", "the build that goes in where the game has none of its own beside the "
                                     "executable, or with 'keep the game's own nvngx_dlss' off"),
        ("dlssd", "ray reconstruction", "dd", "this game ships one; a swap is backed up and comes back on uninstall"),
        ("optibuild_row", "", "", ""),
        # 3.0 "use your own file": each its own row, on the routes that
        # install that component (installer.OWN_ROUTES)
        ("own_dlssnr", "your own nvngx_dlssnr.dll", "own", "a file you already have instead of the download"),
        ("own_optiscaler", "your own OptiScaler package", "own", "a .zip or .7z you already have"),
        ("own_reshade", "your own ReShade DLL", "own", "ReShade64.dll or ReShade32.dll you already have"),
        ("own_feeder", "your own DLSS5-Feeder add-on", "own", "an .addon64 or .addon32 you already have"),
    )),
    ("picture", (
        ("workres", "work area", "slider", ""),
        ("target_fps", "aim for", "dd", "after a session, 'did it work?' suggests the work area for this frame rate"),
        ("preset", "dlss preset", "dd", "the feeder path is always DLAA"),
        ("nr_preset", "model preset", "dd", "the rest of the model's dials are in OptiScaler's overlay"),
        ("nr_style", "style", "dd", ""),
        ("nr_passes", "model passes", "dd", "runs the model again on its own output; 2x costs about twice, 3x three times"),
        ("hdr", "hdr", "dd", ""),
        ("feeder", "feeder build", "dd", "pin a feeder build; the matching add-on is chosen for it"),
        ("opti_build", "optiscaler build", "dd", "the default takes the newest package on Dagherbou's release page; RTX 40 MFG is for RTX 40 cards only"),
        ("fps_cap", "frame cap", "dd", "OptiScaler holds the game at this frame rate; off leaves it to the game"),
        ("hud_untouched", "leave the HUD untouched", "toggle",
         "the neural pass runs before the game draws its HUD, so text and markers stay as the game drew them"),
    )),
    ("look", (
        ("highlight_protect", "protect highlights", "toggle",
         "keeps bright skies, lamps and fire from being flattened by the neural pass"),
        ("hp_strength", "how much", "dial", "how strongly bright areas are held back"),
        ("hp_threshold", "from brightness", "dial", "how bright a pixel must be before it is protected"),
        ("look_tone", "tone intensity", "dial", "how much the model changes light and colour"),
        ("look_skin", "character intensity", "dial", "how much the model changes faces and skin"),
        ("look_mask", "character mask", "dd", "finds characters and treats them on their own"),
    )),
    ("foveated", (
        ("fov_foveated", "full DLSS 5 in the centre only", "toggle",
         "off runs the neural pass over the whole frame, at its full cost"),
        ("fov_scale", "working scale", "dial", "the size the model works at, as a share of the frame"),
        ("fov_preset", "preset", "dd", "CheekyFoveatedDLSS's own model preset, 0-7"),
        ("fov_passes", "passes", "dd", "how many times the model runs on a frame"),
    )),
    ("extras", (
        ("keep_dlss", "keep the game's own nvngx_dlss", "toggle",
         "leave the DLSS file the game ships alone - the safe choice for anything played online"),
        ("fg", "frame generation  (FSR 3.1, 2x)", "toggle", "D3D12; turn the game's own frame generation off"),
        ("mfg", "multi-frame generation 3x/4x  (RTX 40)", "toggle",
         "dashdogy's MFG-Unlocker (v1.2.1) with the Ultimate ASI Loader - research software"),
        ("own_fg", "frame generation files", "dd",
         "RTX 30: dlssg_for_sm86; RTX 20/30: DLSS Enabler - downloaded by you; experimental, out again on uninstall"),
        # its own row: beside 'add your own...' it did not fit at common
        # window widths (gate 2.0.7), and it shows only with a set chosen
        ("own_fg_forget", "forget frame generation files", "action",
         "deletes the tool's copy of the chosen files, for every game; each game's next install or "
         "uninstall takes them out of that game's folder"),
        ("dxvk", "run through DXVK (Vulkan)", "toggle",
         "for games that close when ReShade loads inside them; DirectX 8 and 9 always go through DXVK"),
        ("feed_helper", "run DLSS in a helper process", "toggle",
         "64-bit games whose own process cannot start DLSS: the feeder hands its frames to "
         "host64\\dlss5-feed-host64.exe, which runs it"),
        ("vr", "VR headset (OpenXR layer)", "toggle", "registers ReShade's OpenXR layer: ReShade loads into the "
                                                      "headset image; the DLSS 5 pass does not run there - the "
                                                      "foveated route has its own headset support"),
        ("remix_swap", "swap the Remix runtime", "toggle",
         "only needed when this mod's runtime has no DLSS 5 pass; the mod's own comes back on uninstall"),
        ("gpu_pref", "use the NVIDIA card (Windows setting)", "toggle",
         "sets Windows' graphics setting to High performance for the game, so it does not draw on the other "
         "GPU; a choice you made there is kept, uninstall takes it out"),
        ("vr_headset", "headset mode (no proxy DLL)", "toggle",
         "ReShade goes in as its OpenXR layer only, with no DLL beside the game's exe"),
        ("probe", "in-game probe", "toggle",
         "a tab in ReShade's overlay that says whether frames and the feed ran; the benchmark needs it"),
        ("nr_off", "test without DLSS 5", "toggle",
         "everything goes in with the neural pass switched off: a crash then is not DLSS 5's"),
        ("overlay_key", "overlay key", "dd", "the key that opens the overlay in the game"),
        ("launch_args", "launch arguments", "args", "added when this tool starts the game"),
    )),
)


class SettingsSection:
    def __init__(self, page):
        self.page = page

    def draw(self, x0, y, w, accent) -> int:
        page = self.page
        a, c, k = page.app, page.c, page.kit
        tags = ("page",)
        top = y
        title = t("title.settings")
        tf = T.mono(14, True)
        c.create_text(x0, y + T.px(18), text=title, font=tf, fill=T.TEXT, anchor="w", tags=tags)
        # measured: the title is longer than "settings" in most languages
        c.create_text(x0 + max(T.px(120), T.width(title, tf) + T.px(20)), y + T.px(19), text=t("set.subtitle"),
                      font=T.mono(9), fill=T.DIM, anchor="w", tags=tags)
        k.link(x0 + w, y + T.px(18), t("btn.close"), page.toggle_settings, glyph="close", colour=T.MUTED, anchor="e",
               tags=tags)
        y += T.px(56)
        cols = 3 if w >= T.px(1060) else 2 if w >= T.px(680) else 1
        gap = T.px(32)
        colw = (w - gap * (cols - 1)) / cols
        for group, rows in GROUPS:
            visible = [r for r in rows if r[2] and self._shown(r[0])]
            if not visible:
                continue
            gname = t_or("set.section." + group, group)
            c.create_text(x0, y, text=gname, font=T.mono(9), fill=T.DIM, anchor="w", tags=tags)
            line_end = x0 + w
            if getattr(a, "group_changed", None) and a.group_changed(group):
                # only a group with something changed in it can go back
                rl = t("set.reset_group")
                k.link(x0 + w, y, rl, lambda g_=group: a.reset_group(g_), glyph="refresh", colour=T.MUTED,
                       anchor="e", tags=tags, size=8, tip=t("set.reset_group.hint"))
                line_end = x0 + w - T.width(rl, T.mono(8)) - T.px(40)
            c.create_line(x0 + T.width(gname, T.mono(9)) + T.px(12), y, line_end, y, fill=T.LINE, tags=tags)
            y += T.px(26)
            col = 0
            row_y = y
            row_h = 0
            for key, label, kind, tip in visible:
                if kind == "slider" or (kind == "toggle" and cols == 1):
                    span = cols if kind == "slider" else 1
                else:
                    span = 1
                if col + span > cols:
                    row_y += row_h
                    col, row_h = 0, 0
                cx = x0 + col * (colw + gap)
                cw = colw * span + gap * (span - 1)
                used = self._control(key, t_or("set." + key, label), kind,
                                     t_or("set." + key + ".hint", tip) if tip else tip, cx, row_y, cw, accent)
                row_h = max(row_h, used)
                col += span
                if col >= cols:
                    row_y += row_h
                    col, row_h = 0, 0
            y = row_y + row_h + T.px(14)
        y = self._cards(x0, y, w)
        y = self._profile_and_actions(x0, y, w, accent)
        return y

    def _cards(self, x0, y, w) -> int:
        """The PC's graphics cards, read-only: name, memory, architecture;
        with two or more, why NR cannot run on the second one."""
        page = self.page
        a, c = page.app, page.c
        view = a.adapters_view() if hasattr(a, "adapters_view") else None
        if not view:
            return y
        tags = ("page",)
        gname = t("set.section.cards")
        c.create_text(x0, y, text=gname, font=T.mono(9), fill=T.DIM, anchor="w", tags=tags)
        c.create_line(x0 + T.width(gname, T.mono(9)) + T.px(12), y, x0 + w, y, fill=T.LINE, tags=tags)
        y += T.px(26)
        for name, mem, arch in view["cards"]:
            line = "  \u00b7  ".join(x for x in (name, mem, arch) if x)
            c.create_text(x0, y, text=T.fit(line, T.mono(10), w), font=T.mono(10), fill=T.TEXT, anchor="w",
                          tags=tags + ("gpu_card",))
            y += T.px(24)
        if view["why"]:
            item = c.create_text(x0, y, text=view["why"], font=T.mono(9), fill=T.MUTED, anchor="nw", width=w,
                                 tags=tags + ("gpu_why",))
            box = c.bbox(item)
            y = (box[3] if box else y + T.px(20)) + T.px(8)
        return y + T.px(14)

    def _shown(self, key) -> bool:
        a = self.page.app
        if key in ("target_fps",):
            return a.shown_setting("workres")
        if key == "overlay_key":
            return a.shown_setting("overlay_key")
        return a.shown_setting(key)

    def _value(self, key):
        a = self.page.app
        if key == "route":
            return a.route
        if key == "exe":
            return a.game.exe
        if key == "bits":
            return a.game.bitness if a.game.bitness in (32, 64) else ""
        if key == "api":
            from .. import games
            return games.api_override(a.game.folder) or ""
        if key == "overlay_key":
            return a.overlay_key()
        if key == "target_fps":
            return str(a.target_fps or "")
        return a.settings.get(key)

    def _control(self, key, label, kind, tip, x, y, w, accent) -> int:
        page = self.page
        a, k = page.app, page.kit
        tags = ("page",)
        changed = a.changed(key) if key not in ("target_fps",) else bool(a.target_fps)
        busy = a.busy
        if kind == "dd":
            options = a.choices(key) if key != "target_fps" else FPS_CHOICES
            if key == "renodx" and not a.catalog:
                options = [("auto", "auto")]
            # the values stay the controller's English ids; only "auto" is drawn translated
            options = [(v, t("set.auto") if lab == "auto" else lab) for v, lab in options]
            value = self._value(key)

            def pick(v, key=key):
                if key == "api":
                    a.set_api(v)
                elif key == "bits":
                    a.set_bitness(v or None)
                elif key == "exe":
                    a.set_exe(v)
                elif key == "route":
                    a.set_setting("route", v)
                else:
                    a.set_setting(key, v)
            k.dropdown(x, y, w, value, options, pick, label=label, tags=tags, enabled=not busy,
                       changed=changed, accent=accent, tip=tip, auto_hint=self._auto_hint(key, value))
            if key == "renodx":
                k.link(x + w, y, "use my file", a.pick_renodx, glyph="file", colour=T.DIM, anchor="e", tags=tags,
                       size=8)
            if key == "own_fg":
                k.link(x + w, y, t("btn.add_own"), a.pick_own_fg, glyph="file", colour=T.DIM, anchor="e",
                       tags=tags, size=8)
            note = a.option_note(key) if hasattr(a, "option_note") else ""
            if note:
                page.c.create_text(x, y + T.px(68), text=T.fit(note, T.mono(8), w), font=T.mono(8), fill=T.MUTED,
                                   anchor="w", tags=tags)
                return T.px(92)
            return T.px(74)
        if kind == "own":
            value = a.own_value(key)
            page.c.create_text(x, y, text=label, font=T.mono(9), fill=T.DIM, anchor="w", tags=tags)
            links = [(t("btn.choose"), lambda key=key: a.pick_own(key), "file")]
            if value:
                links.append((t("btn.clear"), lambda key=key: a.clear_own(key), "close"))
            room = w
            rx = x + w
            for lab, cmd, gl in reversed(links):
                k.link(rx, y + T.px(26), lab, None if busy else cmd, glyph=gl, colour=T.DIM if busy else T.MUTED,
                       anchor="e", tags=tags, size=9, tip=tip)
                used = T.width(lab, T.mono(9)) + T.px(48)
                rx -= used
                room -= used
            page.c.create_text(x, y + T.px(26), text=T.fit(value or t("set.own.none"), T.mono(10), max(T.px(40), room)),
                               font=T.mono(10), fill=accent if value else T.MUTED, anchor="w", tags=tags)
            return T.px(58)
        if kind == "action":
            k.link(x, y + T.px(14), label,
                   (lambda: None if a.busy else a.forget_own_fg()) if key == "own_fg_forget" else None,
                   glyph="trash", colour=T.DIM if busy else T.MUTED, tags=tags, size=9, tip=tip)
            return T.px(46)
        if kind == "toggle":
            tg = k.toggle(x, y + T.px(14), label, bool(a.settings.get(key)),
                         lambda v, key=key: a.set_setting(key, v), tags=tags, enabled=not busy, accent=accent,
                         tip=tip, width=w)
            return max(T.px(46), tg.bottom - y + T.px(16))
        if kind == "dial":
            from .ctl_game import LOOK_DIALS
            lo, hi, mid = LOOK_DIALS[key]
            raw = a.settings.get(key, -1)
            v = raw if isinstance(raw, int) and not isinstance(raw, bool) and lo <= raw <= hi else -1
            page.c.create_text(x, y, text=label, font=T.mono(9), fill=T.DIM, anchor="w", tags=tags)
            hint = page.c.create_text(x + w, y, text=self._dial_hint(v, key), font=T.mono(9),
                                      fill=accent if v >= 0 else T.MUTED, anchor="e", tags=tags)

            def turned(val, done, key=key):
                page.c.itemconfigure(hint, text=self._dial_hint(val, key), fill=accent)
                if done:
                    a.set_setting(key, int(val))
            k.slider(x + T.px(10), y + T.px(34), w - T.px(20), v if v >= 0 else mid, lo, hi, 5, turned, tags=tags,
                     enabled=not busy, accent=accent)
            return T.px(66)
        if kind == "args":
            value = a.launch_args() if hasattr(a, "launch_args") else ""
            page.c.create_text(x, y, text=label, font=T.mono(9), fill=T.DIM, anchor="w", tags=tags)
            page.c.create_text(x, y + T.px(26), text=T.fit(value or t("set.launch_args.none"), T.mono(10),
                                                           w - T.px(90)),
                               font=T.mono(10), fill=T.TEXT if value else T.MUTED, anchor="w", tags=tags)
            k.link(x + w, y + T.px(26), t("btn.edit"), a.edit_launch_args, glyph="gear", colour=T.MUTED,
                   anchor="e", tags=tags, size=9, tip=tip)
            # the same arguments for a launcher this tool does not start
            lx = x
            for label_, cmd in ((t("btn.add_to_steam"), getattr(a, "steam_shortcut", None)),
                                (t("btn.copy_line"), lambda: a.copy_launch("line")),
                                (t("btn.copy_playnite"), lambda: a.copy_launch("playnite"))):
                if cmd is None:
                    continue
                k.link(lx, y + T.px(54), label_, cmd, colour=T.MUTED, tags=tags, size=9)
                lx += T.width(label_, T.mono(9)) + T.px(26)
            return T.px(80)
        if kind == "slider":
            route = a.route
            lo, hi, step = ((optiscaler.NR_SCALE_MIN, optiscaler.NR_SCALE_MAX, 5) if route == dlss.OPTI
                            else (50, 100, 5))
            v = a.settings.get("workres", 100)
            page.c.create_text(x, y, text=label, font=T.mono(9), fill=T.DIM, anchor="w", tags=tags)
            hint = page.c.create_text(x + w, y, text=self._work_hint(v), font=T.mono(9), fill=T.MUTED,
                                      anchor="e", tags=tags)

            def moved(val, done):
                page.c.itemconfigure(hint, text=self._work_hint(val))
                if done:
                    a.set_setting("workres", val)
                else:
                    a.settings["workres"] = val
            k.slider(x + T.px(10), y + T.px(34), w - T.px(20), v, lo, hi, step, moved, tags=tags, enabled=not busy,
                     accent=accent)
            return T.px(66)
        return 0

    def _auto_hint(self, key, value):
        a = self.page.app
        if key == "bits":
            return ""
        if value in ("auto", "", None) or (key == "overlay_key" and "default" in str(value)):
            said = a.auto_says(key)
            return t("set.auto_said", value=said) if said else t("set.auto")
        return ""

    @staticmethod
    def _dial_hint(v, key=""):
        if v is None or v < 0:
            return t("set.auto")
        # NrWorkingScale is written as a fraction with two decimals
        return f"{int(v) / 100:.2f}" if key == "fov_scale" else f"{int(v)}%"

    def _work_hint(self, v):
        a = self.page.app
        if a.route == dlss.OPTI:
            cost = int(round(v * v / 100))
            if v == 100:
                return "100%  \u00b7  full size, about half your fps"
            return f"{v}%  \u00b7  about {cost}% of the full-size cost"
        if v == 100:
            return "100%  \u00b7  full quality"
        return f"{v}%  \u00b7  " + (t("set.workres.faster") if v >= 80 else t("set.workres.softer"))

    def _profile_and_actions(self, x0, y, w, accent) -> int:
        page = self.page
        a, c, k = page.app, page.c, page.kit
        tags = ("page",)
        pname = t("set.profile")
        c.create_text(x0, y, text=pname, font=T.mono(9), fill=T.DIM, anchor="w", tags=tags)
        c.create_line(x0 + T.width(pname, T.mono(9)) + T.px(12), y, x0 + w, y, fill=T.LINE, tags=tags)
        y += T.px(26)
        dw = min(T.px(320), w)
        names = a.profile_names()
        # "(none)" is the stored value; only its display is translated
        k.dropdown(x0, y, dw, a.profile, [(n, t("set.profile.none") if n == "(none)" else n) for n in names],
                   a.load_profile, tags=tags, changed=a.profile != "(none)", accent=accent,
                   tip=t("set.profile.hint"))
        lx, ly = x0 + dw + T.px(20), y + T.px(19)
        if lx + T.px(260) > x0 + w:
            # no room beside the dropdown: the two links go under it
            lx, ly = x0, y + T.px(62)
            y += T.px(36)
        tag, wid = k.link(lx, ly, "save as...", a.save_profile, glyph="save", colour=T.MUTED, tags=tags)
        box = c.bbox(tag)
        lx = (box[2] if box else lx + wid) + T.px(26)
        k.link(lx, ly, t("btn.delete"), a.delete_profile, glyph="trash", colour=T.MUTED, tags=tags)
        y += T.px(62)
        c.create_line(x0, y, x0 + w, y, fill=T.LINE, tags=tags)
        y += T.px(26)
        # uninstall is on the page itself (gamepage._features), a few rows
        # above this panel: two of the same link, same word, same colour, is
        # one too many - and the one down here was the one nobody found (#259)
        right = x0 + w
        x = x0
        for label, glyph, cmd in ((t("btn.what_will_happen"), "info", a.preview),
                                  (t("btn.check_versions"), "update", a.check_versions),
                                  (t("btn.before_after"), "compare", a.compare),
                                  (t("btn.open_folder"), "folder", a.open_folder),
                                  (t("btn.reset_auto"), "refresh", a.reset_settings)):
            tag, wid = k.link(x, y, label, cmd, glyph=glyph, colour=T.MUTED, tags=tags)
            box = c.bbox(tag)
            if box and box[2] > right and x > x0:
                # no room left on this row: the rest go on the next one
                y += T.px(36)
                right = x0 + w
                c.move(tag, x0 - box[0], T.px(36))
                box = c.bbox(tag)
                x = x0
            x = (box[2] if box else x + wid) + T.px(30)
        return y + T.px(40)
