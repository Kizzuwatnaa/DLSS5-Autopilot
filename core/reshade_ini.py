r"""Reading and writing ReShade .ini files.

ReShade stores multi-values comma-separated and escapes a literal comma as
",,". Key names match crosire/reshade's runtime.cpp:
  ReShade.ini [GENERAL] : EffectSearchPaths, TextureSearchPaths,
                          PreprocessorDefinitions, PresetPath
  ReShade.ini [ADDON]   : AddonPath
  preset root (no section): Techniques, TechniqueSorting, PreprocessorDefinitions
Technique entries look like "TechniqueName@File.fx".

IMPORTANT: the motion-vector provider's technique must sit ABOVE DLSS5_Feed in
the technique list, otherwise the feed never receives vectors.
"""
from __future__ import annotations

import re
from pathlib import Path

# Provider number -> (label, technique entry or None, we install the shader)
PROVIDERS = {
    3: ("LumeniteFX Kernel 2.0 (recommended)", "Lumenite_Kernel@lumenite_Kernel.fx", True),
    0: ("Generic texMotionVectors (qUINT etc. - install it yourself)", None, False),
    1: ("iMMERSE Launchpad (install it yourself)", None, False),
    # VORT Motion (Vortigern, MIT): optical-flow motion vectors from the
    # colour buffer alone. The default on OpenGL, where LumeniteFX reads 0%
    # motion (perseval-BLR, six GL games); works on the other APIs too.
    2: ("VORT Motion (optical flow - the OpenGL default)",
        "vort_MotionEffects@vort_Motion.fx", True),
    # DLSS5-Feeder 2.0.0's own estimator inside DLSS5_Feed.fx: nothing to
    # download and no technique to enable. Upstream has not verified it on
    # Direct3D 10 or Vulkan, so it is offered, not picked for anyone.
    5: ("Built in - DLSS5_Feed.fx's own (feeder 2.0.0 and newer)", None, False),
}
# No longer offered: the pinned LumeniteFX has no lumenite_QuantMotion.fx
# (it became lumenite_PocketMV.fx, namespace PocketMV), and DLSS5_Feed.fx
# reads QuantMotion::tFlow, which nothing provides (#101, #434). Installs
# made with it still carry its technique, so uninstall keeps owning it.
RETIRED = {4: "Lumenite_QuantMotion@lumenite_QuantMotion.fx"}
# The feeder build that first carries provider 5.
BUILTIN = 5
BUILTIN_MIN = "v2.0.0"
FEED_EFFECT = "DLSS5_Feed.fx"
# Techniques DLSS5_Feed.fx itself has (2.0.0 added Restore; Debug is older).
FEED_EXTRA = ("DLSS5_Feed_Restore@DLSS5_Feed.fx", "DLSS5_Feed_Debug@DLSS5_Feed.fx")

FEED_TECHNIQUE = "DLSS5_Feed@DLSS5_Feed.fx"


class Ini:
    """Ordered sections; the first is always the root ("")."""

    def __init__(self) -> None:
        self.sections: list[tuple[str, list[list[str]]]] = [("", [])]

    @classmethod
    def parse(cls, text: str) -> "Ini":
        ini = cls()
        cur = 0
        for line in text.lstrip("\ufeff").splitlines():
            s = line.strip()
            if not s or s[0] in ";#":
                continue
            if s.startswith("[") and s.endswith("]"):
                cur = ini._index(s[1:-1])
                continue
            if "=" in s:
                k, v = s.split("=", 1)
                ini.sections[cur][1].append([k.strip(), v.strip()])
        return ini

    @classmethod
    def load(cls, path: Path) -> "Ini":
        try:
            return cls.parse(path.read_text(encoding="utf8", errors="replace"))
        except OSError:
            return cls()

    def _index(self, name: str) -> int:
        for i, (n, _) in enumerate(self.sections):
            if n.lower() == name.lower():
                return i
        self.sections.append((name, []))
        return len(self.sections) - 1

    def get(self, section: str, key: str) -> str | None:
        for n, kv in self.sections:
            if n.lower() == section.lower():
                for k, v in kv:
                    if k.lower() == key.lower():
                        return v
        return None

    def set(self, section: str, key: str, value: str) -> None:
        kv = self.sections[self._index(section)][1]
        for e in kv:
            if e[0].lower() == key.lower():
                e[1] = value
                return
        kv.append([key, value])

    def set_default(self, section: str, key: str, value: str) -> None:
        if self.get(section, key) is None:
            self.set(section, key, value)

    def dump(self) -> str:
        out: list[str] = []
        for name, kv in self.sections:
            if not kv and not name:
                continue
            if name:
                if out:
                    out.append("")
                out.append(f"[{name}]")
            out += [f"{k}={v}" for k, v in kv]
        return "\n".join(out) + "\n"

    def save(self, path: Path) -> None:
        path.write_text(self.dump(), encoding="utf8")


def split_list(raw: str) -> list[str]:
    """Split on single commas; ",," is an escaped comma."""
    items, cur, i = [], "", 0
    while i < len(raw):
        if raw[i] == ",":
            if i + 1 < len(raw) and raw[i + 1] == ",":
                cur += ","
                i += 2
                continue
            items.append(cur)
            cur = ""
        else:
            cur += raw[i]
        i += 1
    if cur:
        items.append(cur)
    return [s for s in items if s]


def join_list(items: list[str]) -> str:
    return ",".join(s.replace(",", ",,") for s in items)


def _ensure_define(raw: str, define: str) -> str:
    name = define.split("=", 1)[0]
    kept = [d for d in split_list(raw) if d.split("=", 1)[0] != name]
    kept.append(define)
    return join_list(kept)


def write_reshade_ini(game_dir: Path, provider: int = 3) -> None:
    """Create/update ReShade.ini without touching the user's own settings."""
    p = game_dir / "ReShade.ini"
    ini = Ini.load(p)
    ini.set_default("GENERAL", "EffectSearchPaths", r".\reshade-shaders\Shaders\**")
    ini.set_default("GENERAL", "TextureSearchPaths", r".\reshade-shaders\Textures\**")
    ini.set_default("GENERAL", "PresetPath", r".\ReShadePreset.ini")
    ini.set("GENERAL", "PreprocessorDefinitions",
            _ensure_define(ini.get("GENERAL", "PreprocessorDefinitions") or "",
                           f"DLSS5_MV_PROVIDER={provider}"))
    # Add-ons live next to the game executable; tell ReShade explicitly.
    ini.set_default("ADDON", "AddonPath", ".\\")
    ini.save(p)


# The overlay key, for keyboards that do not have the default one. ReShade
# opens on Home and OptiScaler on Insert, and a laptop or a 60% keyboard
# often has neither (#88). Windows virtual-key codes, because that is what
# both of them store: ReShade as "<vk>,0,0,0" in [INPUT] KeyOverlay,
# OptiScaler as hex in [Menu] ShortcutKey.
# What "write nothing" is stored as in the table. ReShade then opens on
# Home and OptiScaler on Insert, which is why the entry is not named after
# either of them - and why it may not carry Home's own key code: with both
# on 0x24 the stored value could not say which of the two had been picked,
# so picking Home wrote Home and then told the person to press Insert.
ROUTE_DEFAULT = 0

OVERLAY_KEYS = {
    # Not "Home": this entry writes nothing, and ReShade then opens on
    # Home while OptiScaler opens on Insert. Naming one was wrong on the
    # other route. It must keep the word "default" - the GUI reads it.
    "route default": ROUTE_DEFAULT,
    # Home is ReShade's own default and OptiScaler's is Insert, so both are
    # listed: on the OptiScaler route "route default" is Insert, and someone
    # who wants Home has to be able to ask for it.
    "Home": 0x24,
    "Insert": 0x2D,
    "End": 0x23,
    "Delete": 0x2E,
    "Page Up": 0x21,
    "Page Down": 0x22,
    "Backspace": 0x08,
    "F9": 0x78,
    "F10": 0x79,
    "F11": 0x7A,
    "F12": 0x7B,
    # Two more that full-size and compact boards both tend to keep, for a
    # keyboard with no Home, Insert or navigation cluster at all (#214).
    "Pause": 0x13,
    "Scroll Lock": 0x91,
}


def overlay_key_name(default: str = "Home") -> str:
    """What to tell the person to press, given what they chose.

    Every "press Home" and "press Insert" in the install instructions and
    the diagnosis goes through here. The video player's own ReShade is not
    written with this key and keeps Home.
    A person who rebound the key because their keyboard has neither (#88)
    must not then be told to press one of them.
    """
    from . import prefs
    # An overlay_key of Infinity/1e400 is no key (int() raised
    # OverflowError out of every "press ..." text, and enable_nr with it),
    # and a code outside a virtual key's 1-254 is the route's own key too:
    # set_overlay_key writes nothing for it, so "0x-5" named a key that was
    # never bound (reshade-key, the Rust port's answer since 2026-11).
    try:
        vk = int(prefs.get("overlay_key") or 0)
    except (TypeError, ValueError, OverflowError):
        vk = 0
    # ROUTE_DEFAULT means "write nothing", and it is stored as 0. A hand
    # edited settings file can still carry the code itself, and the caller
    # knows which key its own route opens on, so it is the same answer.
    if not 1 <= vk <= 0xFE:       # ROUTE_DEFAULT: the caller's own key
        return default
    for name, code in OVERLAY_KEYS.items():
        if code == vk:
            return name
    return f"0x{vk:02X}"


def set_overlay_key(game_dir: Path, vk: int) -> None:
    """Bind ReShade's overlay to `vk`. The three zeros are ctrl/shift/alt."""
    if not vk:
        return
    # A code a virtual key can be (1-254); a negative or too-large one wrote
    # "-5,0,0,0", a binding ReShade cannot open on (reshade-key).
    if isinstance(vk, int) and not 1 <= vk <= 0xFE:
        return
    p = Path(game_dir) / "ReShade.ini"
    if not p.is_file():
        return          # nothing to edit; the install writes it before this
    ini = Ini.load(p)
    if len(ini.sections) == 1 and not ini.sections[0][1]:
        # Load swallows an OSError and hands back an empty Ini (one root
        # section, no keys). Saving that would replace every ReShade
        # setting the person has with a single key.
        raise OSError(f"{p} could not be read")
    ini.set("INPUT", "KeyOverlay", f"{int(vk)},0,0,0")
    ini.save(p)


# The sections of ReShade.ini that hold what the user set up by hand in the
# overlay: key bindings, overlay behaviour (tutorial done, fps counter, font
# size), the theme. ReShade keeps them per game, so every fresh install used
# to start from scratch - Home key tutorial and all.
CARRY_SECTIONS = ("INPUT", "OVERLAY", "STYLE")


def carry_over(game_dir: Path, others: list[Path]) -> Path | None:
    """Seed this game's ReShade.ini with the user's settings from another.

    The source is the most recently modified ReShade.ini among `others` that
    carries any of the sections above. Only keys this file does not have yet
    are copied - nothing the user set here is overruled. Returns the source
    used, or None.
    """
    p = game_dir / "ReShade.ini"
    cands = []
    for d in others:
        try:
            d = Path(d)
            if d.resolve() == game_dir.resolve():
                continue
            src = d / "ReShade.ini"
            if src.is_file():
                cands.append((src.stat().st_mtime, src))
        except OSError:
            continue
    for _, src in sorted(cands, reverse=True):
        theirs = Ini.load(src)
        pairs = [(sec, k, v) for sec, kv in theirs.sections
                 if sec.upper() in CARRY_SECTIONS for k, v in kv]
        if not pairs:
            continue
        mine = Ini.load(p)
        for sec, k, v in pairs:
            mine.set_default(sec, k, v)
        mine.save(p)
        return src
    return None


def write_addon_only_ini(dir_: Path) -> None:
    r"""For the host64\ folder: load add-ons only, no shaders."""
    p = dir_ / "ReShade.ini"
    ini = Ini.load(p)
    ini.set_default("ADDON", "AddonPath", ".\\")
    ini.save(p)


def write_shader_paths(game_dir: Path) -> None:
    r"""Search paths and add-on loading, but no technique in any preset.

    For an add-on that schedules its own shaders (standalone-dlssnr renders
    vort_MotionEffects and DLSS5_AIO_Feed inside its Present callback):
    ReShade only has to be able to FIND them. Listing them in the preset as
    well would run both a second time in the ordinary effect pass.
    """
    p = game_dir / "ReShade.ini"
    ini = Ini.load(p)
    ini.set_default("GENERAL", "EffectSearchPaths", r".\reshade-shaders\Shaders\**")
    ini.set_default("GENERAL", "TextureSearchPaths", r".\reshade-shaders\Textures\**")
    ini.set_default("GENERAL", "PresetPath", r".\ReShadePreset.ini")
    ini.set_default("ADDON", "AddonPath", ".\\")
    ini.save(p)


# Where the DLSS 5 add-on keeps its own switches. ReShade gives an add-on
# config_get/set_config_value, and they land in ReShade.ini under a section
# of the add-on's choosing - this is the DLSS 5 one, confirmed three ways:
# a real ReShade.ini beside DEATHLOOP on the owner's machine carries
# [RenoDX.DLSS5] NeuralUplift=1, the feeder and the bridge both read that
# section out of the file themselves ("DLSS 5 add-on settings, read from
# ReShade.ini"), and the same names are in their binaries.
ADDON_SECTION = "RenoDX.DLSS5"
ADDON_SWITCH = "NeuralUplift"


def addon_state(game_dir: Path) -> dict:
    """What the DLSS 5 add-on has written about itself, or {}.

    The diagnosis used to end "open the overlay and read the status", which
    is the question handed back to the person who asked it. The status is
    in a file, on their disk, next to the game.

    {"switch": "1"|"0"|None, "keys": {...}, "overlay_seen": bool}. An empty
    dict means there is no ReShade.ini to read - not that anything is off.
    """
    p = Path(game_dir) / "ReShade.ini"
    if not p.is_file():
        return {}
    ini = Ini.load(p)
    keys = {}
    for name, kv in ini.sections:
        if name.lower() == ADDON_SECTION.lower():
            keys = {k: v for k, v in kv}
            break
    seen = ""
    for name, kv in ini.sections:
        if name.upper() == "ADDON":
            seen = next((v for k, v in kv if k.lower() == "overlaycollapsed"), "")
            break
    switch = next((v for k, v in keys.items()
                   if k.lower() == ADDON_SWITCH.lower()), None)
    return {"switch": switch, "keys": keys, "overlay_seen": bool(seen)}


def enable_dlss5_addon(game_dir: Path) -> bool:
    """Ask the DLSS 5 add-on for the neural pass, in its own section.

    Its default is on, so this matters for one case and it is the silent
    one: somebody who switched it off in the overlay once. ReShade.ini keeps
    that per game forever, and an install that says "set up" over it is the
    quiet failure this project keeps chasing.

    Only when the key is absent - a deliberate off is not overruled, and the
    diagnosis reads the same key back and says which it is. True when the
    file was written.
    """
    p = Path(game_dir) / "ReShade.ini"
    ini = Ini.load(p)
    for name, kv in ini.sections:
        if name.lower() == ADDON_SECTION.lower():
            if any(k.lower() == ADDON_SWITCH.lower() for k, _ in kv):
                return False          # their choice, whichever way it went
            break
    ini.set_default(ADDON_SECTION, ADDON_SWITCH, "1")
    ini.save(p)
    return True


# Games that close themselves when the add-on hooks neural rendering at
# start, and run fine when it is switched on from the overlay afterwards
# (#808, #886: Mafia II: Definitive Edition, two launches, same fix by hand).
# The add-on's own key for "hook nothing yet" is DirectNeuralRenderingHookStage=0.
START_OFF_EXES = frozenset({"mafia ii definitive edition.exe"})


def starts_off(exe_name: str) -> bool:
    return str(exe_name or "").strip().lower() in START_OFF_EXES


def enable_renodx_dlss_nr(game_dir: Path, exe_name: str = "") -> str:
    """The hook stage of ShortFuse's renodx-dlss add-on, for the games that
    need it held.

    The add-on starts neural rendering by itself: the renodx route worked
    40 of 49 times while the key this used to write (NeuralRenderingEnabled)
    was read by no build at all (_research/AYAR-DENETIMI.md row 36). A stage
    written for every game would override the add-on's own per-game default,
    and #886 shows a non-zero stage at start closes Mafia II. So only a game
    in START_OFF_EXES gets DirectNeuralRenderingHookStage=0 under
    [RENODX-DLSS], and the overlay switches it on. Returns "set" when 0 was
    written, "kept" when a stage was already there (it is left alone), ""
    for every other game - whose ReShade.ini is not touched.
    """
    if not starts_off(exe_name):
        return ""
    p = game_dir / "ReShade.ini"
    ini = Ini.load(p)
    held = ("kept" if ini.get(SF_SECTION, SF_HOOK_KEY) not in (None, "") else "set")
    ini.set_default(SF_SECTION, SF_HOOK_KEY, "0")
    ini.save(p)
    return held


# renodx-dlss SF keeps its settings under this section of ReShade.ini; the
# stage key is its own "hook nothing yet" at 0.
SF_SECTION = "RENODX-DLSS"
SF_HOOK_KEY = "DirectNeuralRenderingHookStage"

# 3.0, "test without DLSS": each add-on's own off switch - the one it reads,
# so the loader and ReShade still go in and only the neural pass stays off.
# renodx-dlss5 (native, bridge, feeder): [RenoDX.DLSS5] NeuralUplift=0;
# renodx-dlss SF: the hook stage at 0; GITC-Uplift: [Uplift] StartEnabled
# with any value but 1 starts every session with NR off.
NR_SWITCHES = {"renodx-dlss5": ("RenoDX.DLSS5", "NeuralUplift"),
               "renodx-sf": (SF_SECTION, SF_HOOK_KEY),
               "uplift": ("Uplift", "StartEnabled")}


def set_nr_switch(game_dir: Path, addon: str, on: bool, exe_name: str = "") -> str:
    """Force one add-on's own NR switch, whatever is there; the line for the log.

    Off writes the off value. On is for the install after one that switched
    it off: NeuralUplift=1 and StartEnabled=1 go back, and the SF stage is
    taken out so the add-on's own default applies again - except on a game in
    START_OFF_EXES, which keeps its 0.
    """
    sec, key = NR_SWITCHES[addon]
    p = Path(game_dir) / "ReShade.ini"
    ini = Ini.load(p)
    if addon == "renodx-sf" and on and not starts_off(exe_name):
        for name, kv in ini.sections:
            if name.lower() == sec.lower():
                kv[:] = [e for e in kv if e[0].lower() != key.lower()]
        line = f"[{sec}] {key} taken out (the add-on's own default)"
    else:
        value = "0" if not on or addon == "renodx-sf" else "1"
        ini.set(sec, key, value)
        line = f"[{sec}] {key}={value}"
    ini.save(p)
    return line


# 3.0, the look of the pass on renodx-dlss SF: the dials its pinned build
# (26.1025.0009) reads, by the name its overlay shows. Each slider runs 0 to 1
# there ("the normalized range 0 to 1"); a value is handed in as a whole
# percent and written as 0.00-1.00, so nothing here rounds a float. Character
# Mask is a switch. GlobalToneStrength is in SF 0.51 only - the build that
# installs reads no such key, so it is not offered.
LOOK_KEYS = {"LocalToneStrength": "DirectNeuralRenderingLocalToneStrength",       # Tone Intensity
             "SkinStructureStrength": "DirectNeuralRenderingSkinStructureStrength",  # Character Intensity
             "AutoMask": "DirectNeuralRenderingAutoMask"}                        # Character Mask
LOOK_SWITCHES = ("AutoMask",)


def look_value(name: str, v) -> str | None:
    """The text written for one look dial, or None when it is not one."""
    if name not in LOOK_KEYS or isinstance(v, bool) or not isinstance(v, int):
        if name in LOOK_SWITCHES and isinstance(v, bool):
            return "1" if v else "0"
        return None
    if name in LOOK_SWITCHES:
        return "1" if v else "0"
    n = max(0, min(100, v))
    return f"{n // 100}.{n % 100:02d}"


def write_look(game_dir: Path, look: dict) -> list[str]:
    """Write the look dials given into [RENODX-DLSS]; "Key=value" for each."""
    out = []
    if not isinstance(look, dict) or not look:
        return out
    p = Path(game_dir) / "ReShade.ini"
    ini = Ini.load(p)
    for name in LOOK_KEYS:
        if name not in look:
            continue
        text = look_value(name, look[name])
        if text is None:
            continue
        ini.set(SF_SECTION, LOOK_KEYS[name], text)
        out.append(f"{LOOK_KEYS[name]}={text}")
    if out:
        ini.save(p)
    return out


# GITC-Uplift 2.0.0 and later switch NR off at every start ("NR starts
# disabled in every session") unless [Uplift] StartEnabled=1 is in
# ReShade.ini; the add-on then writes Enabled=0 back (src/addon/
# host_common.hpp, ApplyStartEnabled). Without the key a tick in its tab
# lasts one session.
UPLIFT_SECTION = "Uplift"
UPLIFT_START_KEY = "StartEnabled"


def enable_uplift_start(game_dir: Path) -> str:
    """[Uplift] StartEnabled=1, only when absent: a value already there was
    put by the person and is left. "set" when written, "kept" otherwise."""
    p = game_dir / "ReShade.ini"
    ini = Ini.load(p)
    held = "kept" if ini.get(UPLIFT_SECTION, UPLIFT_START_KEY) not in (None, "") else "set"
    if held == "set":
        ini.set(UPLIFT_SECTION, UPLIFT_START_KEY, "1")
    ini.save(p)
    return held


def write_preset(game_dir: Path, provider: int = 3) -> None:
    """Put the provider technique ABOVE DLSS5_Feed in the preset."""
    p = game_dir / "ReShadePreset.ini"
    ini = Ini.load(p)
    tech = PROVIDERS.get(provider, (None, None, False))[1]
    ours = ([tech] if tech else []) + [FEED_TECHNIQUE]
    for key in ("Techniques", "TechniqueSorting"):
        if key == "TechniqueSorting" and ini.get("", key) is None:
            continue
        rest = [t for t in split_list(ini.get("", key) or "") if t not in ours]
        ini.set("", key, join_list(ours + rest))
    ini.set("", "PreprocessorDefinitions",
            _ensure_define(ini.get("", "PreprocessorDefinitions") or "",
                           f"DLSS5_MV_PROVIDER={provider}"))
    # The effect's own definition wins over the global one, and feeder
    # 2.0.0's Alt+C menu writes it there ("Use the built-in vectors"). Once
    # that section exists a provider written only globally is ignored, so it
    # is set where it is read. update keeps a choice made in the menu
    # (provider_in_preset).
    if ini.get(FEED_EFFECT, "PreprocessorDefinitions") is not None:
        ini.set(FEED_EFFECT, "PreprocessorDefinitions",
                _ensure_define(ini.get(FEED_EFFECT, "PreprocessorDefinitions") or "",
                               f"DLSS5_MV_PROVIDER={provider}"))
    ini.save(p)


def provider_in_preset(game_dir: Path) -> int | None:
    """DLSS5_MV_PROVIDER as the feeder's effect will read it, or None."""
    ini = Ini.load(Path(game_dir) / "ReShadePreset.ini")
    for sec in (FEED_EFFECT, ""):
        m = re.search(r"DLSS5_MV_PROVIDER\s*=\s*(\d+)",
                      ini.get(sec, "PreprocessorDefinitions") or "")
        if m:
            return int(m.group(1))
    return None


def remove_our_techniques(game_dir: Path, provider: int | None = None) -> None:
    """Take our techniques out of the preset, leaving the user's alone.

    Only rewrites the file when one of ours is actually in it. Parsing and
    re-dumping an untouched preset would reformat somebody's own file for no
    reason - and on the native, bridge and OptiScaler routes we never put
    anything in it to begin with.

    `provider` is the one the install recorded: only that provider's
    technique is ours. VORT in particular is a shader people run for their
    own effects; stripping it from a preset the tool never put it in broke
    those (review, 1.7.0). With no record (an old manifest) the LumeniteFX
    techniques are assumed, as every release before 1.7.0 did.
    """
    p = game_dir / "ReShadePreset.ini"
    if not p.is_file():
        return
    if provider in PROVIDERS:
        # A provider with no technique (0, 1, built-in 5) owns none: LumeniteFX
        # techniques in such a preset are the person's own, and the old else
        # branch stripped them (2.1.1).
        ours = {FEED_TECHNIQUE, *FEED_EXTRA} | (
            {PROVIDERS[provider][1]} if PROVIDERS[provider][1] else set())
    elif provider in RETIRED:
        ours = {FEED_TECHNIQUE, *FEED_EXTRA, RETIRED[provider]}
    else:
        ours = ({FEED_TECHNIQUE, *FEED_EXTRA, PROVIDERS[3][1]}
                | set(RETIRED.values()))
    # the highlight-protect pass is ours on every route that wrote it (3.0)
    ours |= {HP_TECHNIQUE, HP_BEFORE}
    ini = Ini.load(p)
    changed = False
    for key in ("Techniques", "TechniqueSorting"):
        raw = ini.get("", key)
        if raw is None:
            continue
        kept = [t for t in split_list(raw) if t not in ours]
        if len(kept) != len(split_list(raw)):
            ini.set("", key, join_list(kept))
            changed = True
    if changed:
        ini.save(p)


# 3.0, the Look panel's second half: our own DLSS5_HighlightProtect.fx
# (src/shaders, MIT) soft-clips the highlights the neural pass blows out.
# Off by default - its techniques are in the list only once switched on.
# On the feeder route _Before sits right above DLSS5_Feed (the frame before
# the pass) and the protect pass right below DLSS5_Feed and its own extra
# techniques: the add-on runs NR right after DLSS5_Feed, and everything
# below it is applied to the neural output. Anywhere else (the bridge runs
# NR inside the game's frame, before every effect) the protect pass goes
# last, with no _Before and HP_UseBefore=0.
HP_EFFECT = "DLSS5_HighlightProtect.fx"
HP_TECHNIQUE = "DLSS5_HighlightProtect@DLSS5_HighlightProtect.fx"
HP_BEFORE = "DLSS5_HighlightProtect_Before@DLSS5_HighlightProtect.fx"
HP_DIALS = {"strength": "HP_Strength", "threshold": "HP_Threshold"}
HP_USE_BEFORE = "HP_UseBefore"
# whole percents, as the shader's own slider ranges
HP_RANGES = {"strength": (0, 100), "threshold": (50, 98)}


def hp_value(name: str, v) -> str | None:
    """A dial handed in as a whole percent, written as 0.00-1.00 inside its
    slider's range; None when it is not one."""
    if name not in HP_DIALS or isinstance(v, bool) or not isinstance(v, int):
        return None
    lo, hi = HP_RANGES[name]
    n = max(lo, min(hi, v))
    return f"{n // 100}.{n % 100:02d}"


def highlight_protect_order(items: list[str], on: bool) -> list[str]:
    """A technique list with the two highlight-protect techniques placed
    (on) or taken out (off); every other entry keeps its order."""
    rest = [t for t in items if t not in (HP_TECHNIQUE, HP_BEFORE)]
    if not on:
        return rest
    if FEED_TECHNIQUE in rest:
        rest.insert(rest.index(FEED_TECHNIQUE), HP_BEFORE)
        last = max(i for i, t in enumerate(rest) if t in (FEED_TECHNIQUE, *FEED_EXTRA))
        rest.insert(last + 1, HP_TECHNIQUE)
        return rest
    return rest + [HP_TECHNIQUE]


def write_highlight_protect(game_dir: Path, on: bool, dials: dict | None = None) -> list[str]:
    """Switch DLSS5_HighlightProtect on or off in ReShadePreset.ini, and on
    write the dials given (whole percents: strength 0-100, threshold 50-98)
    and HP_UseBefore for the route the list shows. A line per change;
    nothing written (and [] back) when there was nothing to change."""
    p = Path(game_dir) / "ReShadePreset.ini"
    if not on and not p.is_file():
        return []
    ini = Ini.load(p)
    out: list[str] = []
    for key in ("Techniques", "TechniqueSorting"):
        raw = ini.get("", key)
        if raw is None and (key == "TechniqueSorting" or not on):
            continue
        items = split_list(raw or "")
        new = highlight_protect_order(items, on)
        if new != items:
            ini.set("", key, join_list(new))
            out.append(f"{key}: {HP_TECHNIQUE.split('@')[0]} {'on' if on else 'off'}")
    if on:
        feeder = FEED_TECHNIQUE in split_list(ini.get("", "Techniques") or "")
        want = {HP_USE_BEFORE: "1" if feeder else "0"}
        for name, key in HP_DIALS.items():
            text = hp_value(name, dials.get(name)) if isinstance(dials, dict) and name in dials else None
            if text is not None:
                want[key] = text
        for key, text in want.items():
            if ini.get(HP_EFFECT, key) != text:
                ini.set(HP_EFFECT, key, text)
                out.append(f"{key}={text}")
    if out:
        ini.save(p)
    return out
