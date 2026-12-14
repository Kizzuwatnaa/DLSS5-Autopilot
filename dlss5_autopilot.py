r"""DLSS 5 Autopilot - entry point.

GUI:            dlss5-autopilot.exe
Command line:   dlss5-autopilot.exe "D:\Games\Game" [--check | --remove]
                                                    [--route native|upstream|optiscaler|renodx|bridge|feeder|standalone|uplift|remix|amd|foveated]
                                                    [--dxvk | --no-dxvk] [--remix-swap] [--vr]
                                                    [--no-gpu-pref]
                                                    [--opti-build y4my4my4m|wilsjo2|wilsjo2-mfg|janblade|jlrouzies]
                                                    [--feed-helper]
                                                    [--own-fg "D:\Downloads\version.dll" | sm86 | enabler]
                                                    [--vr-headset | --no-vr-headset] [--fps-cap 60]
                                                    [--highlight-protect | --no-highlight-protect]
                                                    [--own dlssnr|optiscaler|reshade|feeder="D:\Downloads\file"]
                dlss5-autopilot.exe --video ["D:\DLSS5 Player"]  the video player
                dlss5-autopilot.exe --mirror "window title" | "screen 1"  (experimental)
                dlss5-autopilot.exe --clip "D:\Games\Game\game.exe" [--seconds 20]
                dlss5-autopilot.exe --self-check  what this build carries

--clip records a before/after MP4 of the running game into
Videos\DLSS5-Autopilot: DLSS 5 on, off, on, labelled, by pressing
ReShade's effect toggle key (Scroll Lock unless you changed it) twice.

--mirror (experimental) runs DLSS 5 over another window, or a whole
monitor ("screen 1"), through a click-through copy of it with the feeder
route installed beside it. It shares the graphics card with what it shows,
so it refuses to start while a game is running. Ctrl+Alt+Shift+M closes
it; --mirror --remove takes its install out again.

--route amd runs DLSS 5's neural-rendering network on an AMD Radeon card
through TheAutomatic's DLSSNR-AMD, on Vulkan - NVIDIA's runtime is not
used. A 64-bit game with a DLSS, FSR or XeSS option gets it as an
OptiScaler plugin (End opens NR Control); other DirectX 10/11/12 games get
it through ReShade. RDNA4 (RX 9000) is its main target; RDNA3 and RDNA3.5
run it as experimental.

--route foveated installs ClarkCheekyKent's CheekyFoveatedDLSS: the game's
own DLSS at full cost in the centre of the frame and cheaper at the edges,
for ultrawide screens and VR, with the neural pass in the same place (F8
opens its menu). It needs a 64-bit DirectX 11/12 or Vulkan game that
already uses DLSS (SR); VR games with DLSS work the same way, per its
author. Its OpenXR layer has an installer of its own, which this tool
does not run. No ReShade.

--dxvk runs a D3D11 game on Vulkan through DXVK, with ReShade as a Vulkan
layer instead of a DLL inside the game. Games known to need it (MGS V) get
it by default; --no-dxvk turns that off.

--remix-swap applies to --route remix only: when the game's RTX Remix mod
ships a runtime with no DLSS 5 neural pass, replace it with a community
build that has one. Experimental - it also replaces whatever game-specific
fixes the mod's own runtime carried.

--vr registers ReShade's OpenXR layer as well, for a game that draws
through OpenXR. The desktop window is only a mirror, so a proxy DLL on its
own changes nothing in the headset; OpenVR/SteamVR titles are not reached
either way. The registration is per user rather than per game, and the
last VR uninstall removes it.

--no-gpu-pref leaves Windows' graphics setting alone. By default, on a
machine with an NVIDIA card and another GPU (a laptop), the game - and the
feeder's helper process - are set to High performance so they draw on the
NVIDIA card; a choice already made there is kept, --remove takes it out.

--opti-build applies to --route optiscaler only and picks a fork other
than Dagherbou's: y4my4my4m (multi-pass, multi-frame generation),
wilsjo2 (the neural pass before the upscaler - installed with that
placement switched on, which is off in the fork's own default), or
wilsjo2-mfg (the same, from that fork's RTX 40 multi-frame generation
package; refused on a card known not to be an RTX 40), or janblade (a fork
of wilsjo2's, the same placement), or jlrouzies (wilsjo2's, with the
neural-rendering settings in OptiScaler.ini applied while the game runs).

--feed-helper applies to --route feeder on a 64-bit game: DLSS runs in
host64\dlss5-feed-host64.exe instead of the game's own process, for a game
whose process cannot start it (feeder 1.18.0 and newer).

--own-fg applies to --route optiscaler on a D3D12 game only: frame
generation files you downloaded yourself - dlssg_for_sm86 (its version.dll,
with dlssg_sm86.ini beside it, or one of its alternatives\ proxies with the
ini copied beside it) or DLSS Enabler (its version.dll). Give the path of
the dll the first time; the tool keeps a copy, and after that its name is
enough: sm86, sm86-winmm, sm86-dxgi, sm86-d3d12, sm86-dbghelp or enabler.
Experimental, and out again on --remove.

--vr-headset applies with --vr to a 64-bit game on the ReShade routes:
ReShade goes in as its OpenXR layer only, with no proxy DLL beside the
game. Untested.

--fps-cap applies to --route optiscaler only: OptiScaler holds the game at
that many frames per second (1-1000); 0 takes the cap off.

--highlight-protect applies to --route feeder and bridge only: a shader
after the neural pass that keeps bright skies, lamps and fire from being
flattened by it.

A reinstall keeps the last install's headset mode, frame cap and highlight
protection unless one of these flags is given.

--own puts a file you downloaded yourself in place of the download for
one component: --own dlssnr="D:\Downloads\nvngx_dlssnr.dll". The kinds are
dlssnr, optiscaler (its .zip or .7z), reshade (ReShade64.dll or
ReShade32.dll) and feeder (its .addon64 or .addon32); give --own once for
each. Every file is checked against the game, the route and the card
before anything is written.

--self-check says whether this build carries its translations, the
highlight shader, the probe add-ons and the mirror helper; exit code 1
when one is missing.
"""
from __future__ import annotations

import sys
from pathlib import Path

if __package__ in (None, ""):
    sys.path.insert(0, str(Path(__file__).resolve().parent))

from core import (community, dlss, games, gpu, installer,  # noqa: E402
                  optiscaler, prefs, reshade_ini, update)


def _console() -> None:
    """The exe is built without a console window, so attach to the calling
    terminal when run from one - otherwise CLI output goes nowhere."""
    try:
        import ctypes
        ATTACH_PARENT = -1
        if ctypes.windll.kernel32.AttachConsole(ATTACH_PARENT):
            sys.stdout = open("CONOUT$", "w", encoding="utf-8", errors="replace",
                              buffering=1)
            sys.stderr = open("CONOUT$", "w", encoding="utf-8", errors="replace",
                              buffering=1)
            return
    except Exception:
        pass
    try:
        sys.stdout.reconfigure(encoding="utf-8", errors="replace")
        sys.stderr.reconfigure(encoding="utf-8", errors="replace")
    except Exception:
        pass


def _settings(route: str, vr: bool, prev, vr_headset: bool | None,
              fps_cap: int | None, highlight_protect: bool | None):
    """Headset mode, frame cap and highlight protect for this run: the flag
    when one was given, else the last install's record - a command-line
    reinstall used to drop what the window had set. Each only where it
    applies. Returns (Options fields, lines to print)."""
    hs = vr_headset if vr_headset is not None else bool(prev is not None and prev.vr_headset)
    cap = fps_cap if fps_cap is not None else (prev.fps_cap if prev is not None else 0)
    hp = (highlight_protect if highlight_protect is not None
          else bool(prev is not None and prev.highlight_protect))
    applies_hs = vr and route not in (dlss.OPTI, dlss.REMIX, dlss.AMD)
    applies_cap = route == dlss.OPTI
    applies_hp = route in installer.HP_ROUTES
    lines = []
    if vr_headset and not applies_hs:
        lines.append("note    : --vr-headset applies with --vr on the ReShade routes only; ignored here")
    if fps_cap and not applies_cap:
        lines.append("note    : --fps-cap applies to --route optiscaler only; ignored here")
    if highlight_protect and not applies_hp:
        lines.append("note    : --highlight-protect applies to --route feeder and bridge only; ignored here")
    hs, cap, hp = hs and applies_hs, (cap if applies_cap else 0), hp and applies_hp
    kept = [w for w, on, flag in (("VR headset mode", hs, vr_headset),
                                  (f"frame cap {cap} fps", cap, fps_cap),
                                  ("highlight protect", hp, highlight_protect))
            if on and flag is None]
    if kept:
        lines.append(f"kept    : {', '.join(kept)} (from the last install)")
    return dict(vr_headset=hs, fps_cap=cap, highlight_protect=hp,
                highlight_strength=prev.highlight_strength if hp and prev is not None else -1,
                highlight_threshold=prev.highlight_threshold if hp and prev is not None else -1), lines


def _self_check_rows() -> list:
    """(name, what, present) for each file the exe must carry."""
    from core import i18n, mirror
    word = i18n.t_in("en", "nav.games")
    return [("lang", f"nav.games = {word}", word != "nav.games"),
            ("shader", reshade_ini.HP_EFFECT, installer.hp_source() is not None),
            ("probe", "dlss5-probe.addon64, dlss5-probe.addon32",
             installer.probe_source(True) is not None and installer.probe_source(False) is not None),
            ("mirror", mirror.HELPER, mirror.helper_source() is not None)]


def cli(target: Path, remove: bool, check: bool, route: str = "",
        dxvk: bool | None = None, game=None, remix_swap: bool = False,
        vr: bool = False, opti_build: str = "", gpu_pref: bool = True,
        own_fg: str = "", feed_helper: bool = False, vr_headset: bool | None = None,
        fps_cap: int | None = None, highlight_protect: bool | None = None,
        own_files: dict | None = None) -> int:
    g = game or games.manual(target)
    if not g.exe:
        print(f"error: no executable found in {target}", file=sys.stderr)
        return 1
    need = installer.wants_dxvk(g)
    use_dxvk = bool(need) if dxvk is None else dxvk
    card, sm = gpu.detect()
    sup = dlss.detect(g.install_dir, g.folder, g.api, g.bitness or 0, sm,
                      driver=gpu.driver_version(), shared=community.cached(),
                      exe=g.exe)
    level, why_rel = installer.reliability(g, sup.recommended)
    print(f"game    : {g.name}")
    if card:
        drv = gpu.driver_version()
        print(f"gpu     : {card} ({gpu.label(sm)})" + (f"  driver {drv}" if drv else ""))
        # ...the warning itself is printed after --route has had its say,
        # a few lines below: it depends on which route is actually used.
    else:
        vendor = gpu.other_vendor()
        if vendor == "AMD":
            print("gpu     : no NVIDIA card detected")
            for line in gpu.AMD_ANSWER.splitlines():
                print("          " + line.strip())
        else:
            print("gpu     : no NVIDIA card detected - dlss5 will not run")
    print(f"exe     : {g.exe}")
    print(f"arch    : {g.bit_label}   API: {g.api} ({g.api_why})")
    if route:
        if route not in sup.options:
            print(f"error: route '{route}' is not available for this game "
                  f"(options: {', '.join(sup.options)})", file=sys.stderr)
            return 1
        sup.recommended = route
        # An explicit --route is the answer; the reason and the outlook
        # belong to the recommendation it just overrode - printing either
        # would describe a route this run is not taking.
        sup.reason = ""
        level, why_rel = installer.reliability(g, sup.recommended)
    if card:
        # The same warning the install page shows, for the route that will
        # actually be installed. A command-line install on a driver that
        # cannot run any of this used to proceed in silence.
        warn = dlss.driver_warning(sup.recommended, gpu.driver_version(),
                                   offered=sup.options)
        if warn:
            print(f"driver  : {warn}")
        said = community.driver_note(community.cached(), gpu.driver_version() or "",
                                     sup.recommended)
        if said:
            print(f"shared  : {said}")
    print(f"route   : {dlss.LABELS[sup.recommended]}")
    for o in sup.options:
        usable, note = dlss.fit(o, g.api, sup.native_dlss, sm,
                                upscaler=sup.upscaler)
        print(f"          {'*' if o == sup.recommended else ' '} {o:<11}"
              f"{'' if usable else 'NOT FOR THIS PC - '}{note}")
    if sup.native_dlss:
        print(f"          this game ships its own DLSS "
              f"({', '.join(sup.evidence[:3])})")
    elif sup.upscaler:
        print(f"          this game ships {dlss.UPSCALER_NAMES[sup.upscaler]} "
              f"and no DLSS ({', '.join(sup.upscaler_evidence[:3])})")
    if sup.reason:
        print(f"          {sup.reason}")
    print(f"outlook : {level} - {why_rel}")
    if use_dxvk:
        print(f"dxvk    : yes - {need + ' closes itself when ReShade hooks it; ' if need else ''}"
              f"the game will render on Vulkan and ReShade loads as a Vulkan "
              f"layer (--no-dxvk to turn this off)")

    if own_fg and sup.recommended != installer.OPTI:
        print("note    : --own-fg applies to --route optiscaler only; ignored here")
        own_fg = ""
    elif own_fg and g.api != "DX12":
        # the window shows the row on D3D12 games only: DLSS frame
        # generation is D3D12 (gate 2.0.7)
        print(f"note    : --own-fg applies to D3D12 games only ({g.api} here); ignored")
        own_fg = ""
    elif own_fg:
        from core import ownfg as _ofg
        print(f"fg files: {_ofg.label(own_fg)} - {', '.join(_ofg.dests(own_fg))} "
              f"({_ofg.UNTRIED})")

    keep, lines = _settings(sup.recommended, vr, installer.options_from_manifest(g.install_dir),
                            vr_headset, fps_cap, highlight_protect)
    for line in lines:
        print(line)
    popt = installer.Options(path=sup.recommended,
                             native_dlss=sup.native_dlss, dxvk=use_dxvk, vr=vr, opti_build=opti_build,
                             upscaler=sup.upscaler,
                             remix_swap=remix_swap, gpu_pref=gpu_pref, own_fg=own_fg,
                             feed_helper=feed_helper, own_files=dict(own_files or {}), **keep)
    # --own: each file checked as the window checks it, before anything is
    # written (a wrong kind, a missing file, the wrong architecture or card)
    for kind, path in popt.own_files.items():
        why = installer.own_file_problem(kind, path, g, popt)
        if why:
            print(f"error: --own {kind}: {why}", file=sys.stderr)
            return 2

    ok, why = installer.check_supported(g)
    if check:
        # The RTX 40 MFG package on another card is refused by install()
        # before a file is written; --check said "ready" over it (gate
        # 2.0.5). The same check, the same words.
        refused = (optiscaler.card_refusal(opti_build, sm)
                   if ok and sup.recommended == installer.OPTI else "")
        if ok and not refused:
            # the card no route runs on (#770), refused by install() too
            from core import gpu as _gpu
            refused = _gpu.no_dlss_here() or ""
        if ok and not refused and own_fg:
            refused = installer._own_fg_refusal(g.install_dir, installer.Options(
                path=sup.recommended, own_fg=own_fg))
        # ...and everything else install() refuses before the first write
        # (an old Radeon, CheekyFoveatedDLSS's files, a mod manager's
        # folder, DLSS 5 built in, the game running): --check said "ready"
        # over all of them.
        blockers = installer.preview(g, popt).blockers if ok and not refused else []
        print(f"installed: {'yes' if g.installed else 'no'}")
        print(f"status   : {refused or (blockers[0] if blockers else 'ready') if ok else why}")
        for b in blockers[1:]:
            print(f"blocked  : {b}")
        # The one mode whose whole job is "look, write nothing" was the one
        # that never said the executable is a launcher: the warning reached
        # the command line only in install()'s report, after the files were
        # already written.
        launcher = installer.launcher_warning(g)
        if launcher:
            print(f"warning  : {launcher}")
        local, _ = prefs.find_renodx()
        print(f"renodx   : {local.name if local else 'will download from the mirror'}")
        if ok:
            print(f"plan     : {' -> '.join(installer.plan(g, popt))}")
            # ...and what the MFG package needs from the game, which only
            # the finished install used to say.
            for w in installer._mfg_warnings(g, popt, g.install_dir):
                print(f"warning  : {w}")
            if popt.opti_build == optiscaler.PRESR_MFG and popt.fg and g.api == "DX12":
                print(f"warning  : {installer.MFG_FSR_FG}")
            gp = installer._gpu_pref_line(g.install_dir, g, popt)
            if gp:
                print(f"outside  : {gp} (--no-gpu-pref to skip)")
        # an unsupported game is not ready either: a script read
        # "status: <why>" with exit code 0 as fine
        return 1 if refused or blockers or not ok else 0
    if not ok:
        print(f"error: {why}", file=sys.stderr)
        return 1

    if remove:
        installer.uninstall(g, on_log=print)
        return 0

    try:
        rep = installer.install(
            g, popt,
            on_log=print,
            on_prog=lambda p, m: print(f"\r  {p:3d}%  {m:<60}", end="", flush=True))
    except installer.InstallError as e:
        print(f"\nerror: {e}", file=sys.stderr)
        return 1
    if installer.record_lost(rep):
        print(f"\n\nInstalled, but no record was saved - {len(rep.written)} files written.")
    else:
        print(f"\n\nDone - {len(rep.written)} files written.")
    for w in rep.warnings:
        print(f"  ! {w}")
    # The remix route has no ReShade overlay at all - its settings live in
    # the Remix menu, so the usual advice would send people to a key that
    # does nothing there.
    if sup.recommended == dlss.REMIX or route == dlss.REMIX:
        print("In game: press Alt+X, then 'Developer Settings Menu', then the "
              "Post-Processing tab: 'Enable Neural Uplift (DLSS-NR)'.")
    elif sup.recommended == dlss.FOVEATED:
        # no ReShade on this route; CheekyFoveatedDLSS has its own menu
        print("In game: turn DLSS on in the game's own settings - CheekyFoveatedDLSS works on the game's DLSS. F8 opens its menu, and what you change there is saved by it.")
    elif sup.recommended == dlss.AMD:
        # DLSSNR-AMD has no DLSS 5 panel: its keys and settings depend on how
        # it went in (OptiScaler plugin or ReShade), which install() says
        for n in rep.notes:
            print(f"  {n}")
    elif route == dlss.UPLIFT:
        print(f"In game: press {reshade_ini.overlay_key_name()}, open the GITC "
              f"Uplift tab and tick Enable - it starts switched off. The card "
              f"at the top of the tab says whether it is working.")
    elif sup.recommended == dlss.FEEDER and g.bitness == 32:
        # See the matching note in gui.py: the DLSS 5 page is in the game's
        # own overlay and drives the 64-bit helper; the helper's separate
        # window must NOT be alt-tabbed to while playing.
        print(f"In game: press {reshade_ini.overlay_key_name()}, then turn on "
              f"neural rendering in the "
              "DLSS 5 page (F6 toggles it) - it drives the 64-bit helper for "
              "you. Play BORDERLESS or true fullscreen at your display's own "
              "resolution: in a bordered window the game presents a few "
              "pixels short and the result never lands on screen. Do NOT "
              "alt-tab to the helper's window while playing. Turn the game's "
              "own MSAA/SSAA off.")
    else:
        # The route's own key, not ReShade's: OptiScaler opens on Insert.
        _dflt = (optiscaler.OVERLAY_KEY if sup.recommended == dlss.OPTI
                 else "Home")
        print(f"In game: press {reshade_ini.overlay_key_name(_dflt)}, then "
              f"enable neural rendering in the DLSS 5 panel. Turn the game's "
              f"own MSAA/SSAA off.")
    return 0


def main() -> int:
    args = list(sys.argv[1:])
    # --remove as administrator with no Vulkan install left also takes off
    # the all-users Vulkan layer an earlier uninstall could not - the
    # clean-up the window does at start. Only on --remove: --check looks
    # and writes nothing.
    if "--remove" in args:
        try:
            from core import prefs, vulkan
            if vulkan.cleanup_machine(prefs.vulkan_games_or_none()):
                _console()
                print("removed: our ReShade Vulkan layer from the all-users "
                      "list (no Vulkan install left)")
        except Exception:
            pass
    route = ""
    if "--route" in args and args.index("--route") + 1 < len(args):
        route = args[args.index("--route") + 1]
        args.remove(route)
    opti_build = ""
    if "--opti-build" in args and args.index("--opti-build") + 1 < len(args):
        _console()      # the exe has no console of its own; errors below need one
        opti_build = args[args.index("--opti-build") + 1]
        args.remove(opti_build)
        from core import optiscaler as _opti
        if opti_build not in _opti.BUILDS:
            print(f"error: --opti-build takes one of: "
                  f"{', '.join(k for k in _opti.BUILDS if k)}", file=sys.stderr)
            return 2
        if route and route != "optiscaler":
            print("note: --opti-build applies to --route optiscaler only; "
                  "ignored here", file=sys.stderr)
    own_fg = ""
    if "--own-fg" in args:
        _console()
        if args.index("--own-fg") + 1 >= len(args):
            print("error: --own-fg takes the path of the .dll you downloaded, or a name "
                  "you used before", file=sys.stderr)
            return 2
        picked = args[args.index("--own-fg") + 1]
        args.remove(picked)
        # a set's name in any case (SM86); anything else is a path
        if picked.lower() in __import__("core.ownfg", fromlist=["RECIPES"]).RECIPES:
            picked = picked.lower()
        from core import ownfg as _ofg
        try:
            if picked in _ofg.RECIPES:
                if not _ofg.stored(picked):
                    raise _ofg.OwnFgError(
                        f"no copy of {_ofg.label(picked).split(' (')[0]} is stored yet - give the "
                        f"path of the .dll you downloaded")
                own_fg = picked
            else:
                own_fg, files = _ofg.identify([Path(picked)])
                _ofg.store(own_fg, files)
        except (_ofg.OwnFgError, OSError) as e:
            print(f"error: --own-fg: {e}", file=sys.stderr)
            return 2
    own_files: dict = {}
    while "--own" in args:
        _console()
        i = args.index("--own")
        v = args[i + 1] if i + 1 < len(args) else ""
        kind, eq, path = v.partition("=")
        if not kind or not eq or not path:
            print(f"error: --own takes kind=path, the kind one of: {', '.join(installer.OWN_KINDS)}",
                  file=sys.stderr)
            return 2
        del args[i:i + 2]
        own_files[kind] = path
    fps_cap = None
    if "--fps-cap" in args:
        _console()
        i = args.index("--fps-cap")
        v = args.pop(i + 1) if i + 1 < len(args) else ""
        if (not (0 < len(v) <= 4 and all(c in "0123456789" for c in v))
                or int(v) > installer.FPS_CAP_MAX):
            print(f"error: --fps-cap takes frames per second, 1-{installer.FPS_CAP_MAX}, "
                  f"or 0 for no cap", file=sys.stderr)
            return 2
        fps_cap = int(v)
    if "--clip" in args:
        _console()
        from core import clip
        seconds: float = clip.DEFAULT_SECONDS
        if "--seconds" in args:
            i = args.index("--seconds")
            try:
                seconds = float(args[i + 1])
                del args[i:i + 2]
            except (IndexError, ValueError):
                print("error: --seconds takes a number", file=sys.stderr)
                return 2
        i = args.index("--clip")
        if i + 1 >= len(args) or args[i + 1].startswith("-"):
            print("error: --clip takes the game's exe or folder", file=sys.stderr)
            return 2
        try:
            clip.record(Path(args[i + 1]), seconds, on_log=print)
        except (clip.ClipError, ValueError, OSError) as e:
            print(f"error: {e}", file=sys.stderr)
            return 1
        return 0
    if "--seconds" in args:
        # without --clip its number was read as the game's folder
        _console()
        print("error: --seconds applies to --clip only", file=sys.stderr)
        return 2
    if "--self-check" in args:
        _console()
        rows = _self_check_rows()
        for name, what, present in rows:
            print(f"{name:<8}: {'ok' if present else 'MISSING'} - {what}")
        return 0 if all(r[2] for r in rows) else 1
    positional = [a for a in args if not a.startswith("-")]
    if "--video" in args:
        _console()
        from core import video
        folder = Path(positional[0]) if positional else video.default_dir()
        print(f"video player -> {folder}")
        try:
            g = video.prepare(folder, on_log=print,
                              on_prog=lambda p, m: print(f"\r  {p:3d}%  {m:<60}",
                                                         end="", flush=True))
        except Exception as e:
            print(f"\nerror: {e}", file=sys.stderr)
            return 1
        print()
        return cli(g.exe, remove="--remove" in args, check="--check" in args,
                   route=route or "feeder", dxvk=False, game=g)
    if "--mirror" in args:
        _console()
        from core import mirror
        folder = mirror.default_dir()
        print(f"{mirror.LABEL} -> {folder}")
        if not positional and "--remove" not in args and "--check" not in args:
            print("error: --mirror takes a window title or one of: "
                  + ", ".join(f"'{t}'" for t in mirror.targets()), file=sys.stderr)
            return 2
        try:
            g = mirror.prepare(folder, on_log=print)
        except (mirror.MirrorError, OSError) as e:
            print(f"error: {e}", file=sys.stderr)
            return 1
        if "--remove" in args or "--check" in args:
            return cli(g.exe, remove="--remove" in args, check="--check" in args,
                       route="feeder", dxvk=False, game=g)
        if not mirror.ready(folder):
            code = cli(g.exe, remove=False, check=False, route="feeder", dxvk=False, game=g)
            if code:
                return code
        try:
            mirror.start(folder, positional[0])
        except mirror.MirrorError as e:
            print(f"error: {e}", file=sys.stderr)
            return 1
        print(f"mirror running on '{positional[0]}' - {mirror.HOTKEY} closes it "
              f"(log: {folder / mirror.HELPER_LOG})")
        return 0
    if positional:
        _console()
        return cli(Path(positional[0]),
                   remove="--remove" in args,
                   check="--check" in args,
                   route=route,
                   vr="--vr" in args,
                   opti_build=opti_build,
                   own_fg=own_fg,
                   dxvk=(True if "--dxvk" in args
                         else False if "--no-dxvk" in args else None),
                   remix_swap="--remix-swap" in args,
                   gpu_pref="--no-gpu-pref" not in args,
                   feed_helper="--feed-helper" in args,
                   vr_headset=(True if "--vr-headset" in args
                               else False if "--no-vr-headset" in args else None),
                   fps_cap=fps_cap,
                   highlight_protect=(True if "--highlight-protect" in args
                                      else False if "--no-highlight-protect" in args else None),
                   own_files=own_files)
    if "--help" in args or "-h" in args:
        _console()
        print(__doc__)
        return 0
    if "--version" in args:
        _console()
        print(update.VERSION)
        return 0
    from core.ui import app
    return app.run()


if __name__ == "__main__":
    sys.exit(main())
