r"""Is every config key the installer writes read by the component it installs?

A key a component does not read is a setting that does nothing: the install
says "set", the log prints it, and the game never sees it. GITC-Uplift's
StartEnabled, renodx-dlss's NeuralRenderingEnabled and the QuantMotion
provider were all written for months after the other side stopped reading
them (_research/AYAR-DENETIMI.md, rows 5 and 36).

    python _tools/key_check.py            check against the download cache
    python _tools/key_check.py --fetch    first download the newest renodx
                                          builds the installer would pick
    python _tools/key_check.py --plant    add a fake key; must exit 1

How it works:

1. The keys are not typed in here. The writers themselves run into a
   scratch folder (reshade_ini, feedcfg, optiscaler, mfg; amdnr.OPTI_KEYS
   and remix.enable_key are constants of theirs), plus the dial keys the
   settings page hands to optiscaler.enable_nr, read out of core/ui/
   ctl_game.py and core/profiles.py by AST. Every (file, section, key) that
   comes out is collected.
2. KEYS below says which component reads each one. A collected key with no
   entry fails ("add it here"), and so does an entry nothing writes any more.
3. Each component is the newest file of its kind in the tool's download
   cache (%LOCALAPPDATA%\dlss5-autopilot\cache), the one the installer
   last fetched. Its binaries (and .fx) are searched for the key, UTF-8 and
   UTF-16. Values that name something are checked too: a technique
   "Name@file.fx" must be a technique in that file, DLSS5_MV_PROVIDER=N a
   branch of DLSS5_Feed.fx, LoadExtraPlugins a file in the MFG package.

A component with nothing in the cache is SKIPPED (printed, not failed): the
check says what the cached build reads, and a build never downloaded on
this machine cannot be read. Exit 1 when any key or value is missing.
"""
from __future__ import annotations

import ast
import re
import shutil
import sys
import tempfile
import zipfile
from pathlib import Path

ROOT = Path(__file__).resolve().parent.parent
sys.path.insert(0, str(ROOT))

from core import (amdnr, feedcfg, installer, mfg, net, optiscaler, profiles,  # noqa: E402
                  remix, reshade_ini, sources)

RS, PRE, FEED, BRIDGE, OPTI = ("ReShade.ini", "ReShadePreset.ini", feedcfg.NAME,
                               feedcfg.BRIDGE_NAME, optiscaler.INI)
OPTI_AMD, LOADER, RTX = "OptiScaler.ini (amd route)", "<asi loader>.ini", "rtx.conf"
AMD_INI = "dlssnr-amd.ini"
FOV_INI = "CheekyFoveatedDLSS.ini"

# component -> (cache globs, basenames to read inside an archive or None for
# the file itself, how many newest files count: 1 = the one that installs;
# more = several builds the installer offers, the key has to be in one)
COMPONENTS = {
    "reshade":       (["ReShade_Setup_*_Addon.exe"], ("reshade64.dll", "reshade32.dll"), 1),
    "feeder":        (["v*-DLSS5-Feeder-*.zip"],
                      ("dlss5-feed.addon64", "dlss5-feed.addon32", "dlss5-feed-helper.addon64",
                       "dlss5_feed.fx"), 1),
    "bridge":        (["dlss5-bridge-*.addon64"], None, 1),
    "optiscaler":    (["OptiScaler-DLSSNR-*.zip", "OptiScaler_*.zip"], ("optiscaler.dll",), 6),
    "amd":           (["DLSSNR-AMD-Vulkan-*.zip"], ("optiscaler.dll", "dlssnr-amd.asi",
                                                     "dlssnr_amd.addon64"), 1),
    "renodx-dlss5":  (["renodx-[0-9]*.zip"], ("renodx-dlss5.addon64",), 3),
    "renodx-dlss-sf": (["renodx-sf-*.zip"], ("renodx-dlss.addon64",), 1),
    "uplift":        (["GITC-Uplift-*.zip"], ("gitc-uplift.addon64", "gitc-uplift.addon32"), 1),
    "asi-loader":    (["Ultimate-ASI-Loader-*.zip"], ("dinput8.dll",), 1),
    # a mod's own GITC-Uplift Remix runtime: it comes with the mod, nothing
    # of it is downloaded by the tool, so there is no cached copy to read
    "remix-uplift-runtime": ([], None, 1),
    "mfg":           (["RTX40MFG-Unlock-*.zip"], None, 1),
    "remix-runtime": (["remix-runtime-*-d3d9.dll", "phrasecheck-remix-*-d3d9.dll"], None, 1),
    "lumenite":      ([sources.LUMENITE_ZIP_NAME], (".fx",), 1),
    "vort":          ([sources.VORT_ZIP_NAME], (".fx",), 1),
    "foveated":      ([sources.FOVEATED_PREFIX + "*" + sources.FOVEATED_KIND + "*.zip"],
                      ("cheekyfoveateddlsshost.dll", "cheekyfoveateddlssruntime.dll"), 1),
}

# (file, section, key) -> component that reads it. "" is the preset's root.
# A key that only the newer of two builds reads stays here and fails until
# the build that installs reads it - that is the point.
KEYS = {
    (RS, "GENERAL", "EffectSearchPaths"): "reshade",
    (RS, "GENERAL", "TextureSearchPaths"): "reshade",
    (RS, "GENERAL", "PresetPath"): "reshade",
    (RS, "GENERAL", "PreprocessorDefinitions"): "reshade",
    (RS, "ADDON", "AddonPath"): "reshade",
    (RS, "INPUT", "KeyOverlay"): "reshade",
    (RS, reshade_ini.ADDON_SECTION, reshade_ini.ADDON_SWITCH): "renodx-dlss5",
    **{(RS, reshade_ini.SF_SECTION, k): "renodx-dlss-sf" for k in reshade_ini.LOOK_KEYS.values()},
    (RS, "RENODX-DLSS", "DirectNeuralRenderingHookStage"): "renodx-dlss-sf",
    (RS, reshade_ini.UPLIFT_SECTION, reshade_ini.UPLIFT_START_KEY): "uplift",
    (PRE, "", "Techniques"): "reshade",
    (PRE, "", "TechniqueSorting"): "reshade",
    (PRE, "", "PreprocessorDefinitions"): "reshade",
    (PRE, reshade_ini.FEED_EFFECT, "PreprocessorDefinitions"): "reshade",
    **{(FEED, "", k): "feeder" for k in (
        "enabled", "mode", "hdr", "depth_inverted", "flags", "reset_every",
        "warmup_rebuild", "rebuild", "log_frames", "create_delay", "preset",
        "work_resolution", "mv_scale_x", "mv_scale_y", "host_window")},
    **{(BRIDGE, "", k): "bridge" for k in (
        "vk_mirror", "synth", "synth_after", "ofa_grid", "ofa_perf", "mv_sign_x",
        "mv_sign_y", "source", "unwrap", "vk_sync", "vk_present")},
    **{(OPTI, optiscaler.NR_SECTION, k): "optiscaler" for k in (
        "Enabled", "WorkingScale", "Preset", "Style", "Passes", "RunBeforeSR")},
    (OPTI, "Log", "LogToFile"): "optiscaler",
    (OPTI, "Log", "LogLevel"): "optiscaler",
    (OPTI, "Hotfix", "CheckForUpdate"): "optiscaler",
    (OPTI, "Menu", "ShortcutKey"): "optiscaler",
    (OPTI, "Framerate", "FramerateLimit"): "optiscaler",
    (OPTI, "DLSSG", "AdaMfgUnlock"): "optiscaler",
    (OPTI, "FrameGen", "Enabled"): "optiscaler",
    (OPTI, "FrameGen", "FGInput"): "optiscaler",
    (OPTI, "FrameGen", "FGOutput"): "optiscaler",
    (OPTI, "OptiFG", "HUDFix"): "optiscaler",
    (OPTI, "Upscalers", "Dx11Upscaler"): "optiscaler",
    (OPTI, "Upscalers", "Dx12Upscaler"): "optiscaler",
    **{(OPTI, "Inputs", k): "optiscaler" for k in (
        "EnableFsr2Inputs", "UseFsr2Inputs", "EnableFsr3Inputs", "UseFsr3Inputs",
        "EnableFfxInputs", "UseFfxInputs", "EnableXeSSInputs", "UseFsr2Dx11Inputs")},
    (OPTI_AMD, "Plugins", "LoadAsiPlugins"): "amd",
    (OPTI_AMD, "Log", "LogToFile"): "amd",
    (OPTI_AMD, "Log", "LogLevel"): "amd",
    (OPTI_AMD, "Menu", "FGShortcutKey"): "amd",
    (AMD_INI, installer.AMD_SECTION, installer.AMD_HOOK_KEY): "amd",
    (AMD_INI, installer.AMD_SECTION, installer.AMD_SWITCH_KEY): "amd",
    **{(FOV_INI, "CheekyFoveatedDLSS", k): "foveated" for k in (
        "SchemaVersion", "Enabled", "NrEnabled", "D3D11D3D12Transport",
        *(r[0] for r in installer.FOVEATED_KEYS))},
    **{(LOADER, "GlobalSets", k): "asi-loader" for k in mfg.GLOBAL_SETS},
    # the runtime carries the prefix; ".enable" is built by a macro and is
    # not in the binary as one string (remix.py picks the prefix from it)
    (RTX, "", remix.enable_key(remix.NEURAL)): "remix-runtime",
    (RTX, "", remix.enable_key(remix.UPLIFT)): "remix-uplift-runtime",
}

# Readers that match key names case-insensitively, and whose binary holds
# them in lower case: the ASI loader stores "loadplugins" (UTF-16).
CASELESS = {"asi-loader"}

PLANT = (RS, "GENERAL", "DLSS5KeyCheckPlantedKey")


def _parse(text: str) -> list[tuple[str, str, str]]:
    """(section, key, value) of an ini or a flat key=value cfg."""
    out, sec = [], ""
    for line in text.lstrip("﻿").splitlines():
        s = line.strip()
        if not s or s[0] in ";#":
            continue
        if s.startswith("[") and s.endswith("]"):
            sec = s[1:-1]
            continue
        if "=" in s:
            k, v = s.split("=", 1)
            out.append((sec, k.strip(), v.strip()))
    return out


def _ui_nr_keys() -> set[str]:
    """Keys the settings page and the built-in profiles hand to enable_nr:
    nr["X"] = ... and settings={"X": ...} in ctl_game.py, profiles' nr."""
    keys = set(optiscaler.PRESR_BEFORE_SR)
    for b in profiles.BUILTINS.values():
        keys |= set(b.get("nr") or {})
    src = ROOT / "core" / "ui" / "ctl_game.py"
    tree = ast.parse(src.read_text(encoding="utf8"))
    for n in ast.walk(tree):
        if isinstance(n, ast.Assign):
            for t in n.targets:
                if (isinstance(t, ast.Subscript) and isinstance(t.value, ast.Name)
                        and t.value.id == "nr" and isinstance(t.slice, ast.Constant)):
                    keys.add(t.slice.value)
        if isinstance(n, ast.Call):
            for kw in n.keywords:
                if kw.arg == "settings" and isinstance(kw.value, ast.Dict):
                    keys |= {k.value for k in kw.value.keys if isinstance(k, ast.Constant)}
    return keys


def _ui_feed_keys() -> set[str]:
    """feed["X"] = ... in ctl_game.py and profiles' feed dials."""
    keys = set()
    for b in profiles.BUILTINS.values():
        keys |= set(b.get("feed") or {})
    tree = ast.parse((ROOT / "core" / "ui" / "ctl_game.py").read_text(encoding="utf8"))
    for n in ast.walk(tree):
        if isinstance(n, ast.Assign):
            for t in n.targets:
                if (isinstance(t, ast.Subscript) and isinstance(t.value, ast.Name)
                        and t.value.id == "feed" and isinstance(t.slice, ast.Constant)):
                    keys.add(t.slice.value)
    return keys


def written() -> dict[tuple[str, str, str], set[str]]:
    """Run every writer into a scratch folder; {(file, section, key): values}."""
    got: dict[tuple[str, str, str], set[str]] = {}

    def add(file: str, text: str) -> None:
        for sec, k, v in _parse(text):
            got.setdefault((file, sec, k), set()).add(v)

    tmp = Path(tempfile.mkdtemp(prefix="keycheck-"))
    try:
        for prov in reshade_ini.PROVIDERS:
            d = tmp / f"rs{prov}"
            d.mkdir()
            reshade_ini.write_reshade_ini(d, prov)
            # the effect's own section exists once feeder 2.0.0's menu wrote it
            (d / PRE).write_text(f"Techniques=\nTechniqueSorting=\n[{reshade_ini.FEED_EFFECT}]\n"
                                 f"PreprocessorDefinitions=\n", encoding="utf8")
            reshade_ini.write_preset(d, prov)
            reshade_ini.set_overlay_key(d, 0x2D)
            reshade_ini.enable_dlss5_addon(d)
            reshade_ini.enable_renodx_dlss_nr(d, next(iter(reshade_ini.START_OFF_EXES)))
            reshade_ini.enable_uplift_start(d)
            reshade_ini.write_shader_paths(d)
            reshade_ini.write_addon_only_ini(d)
            # 3.0: test without DLSS (each add-on's own switch) and SF's look
            for addon in reshade_ini.NR_SWITCHES:
                reshade_ini.set_nr_switch(d, addon, False)
            reshade_ini.write_look(d, {k: 50 for k in reshade_ini.LOOK_KEYS})
            add(RS, (d / RS).read_text(encoding="utf8"))
            add(PRE, (d / PRE).read_text(encoding="utf8"))
        d = tmp / "feed"
        d.mkdir()
        settings = {k: 1 for k in _ui_feed_keys()}
        feedcfg.write(d, settings, host_window=True)
        add(FEED, (d / FEED).read_text(encoding="utf8"))
        for native in (False, True):
            d = tmp / f"bridge{native}"
            d.mkdir()
            feedcfg.write_bridge(d, {**feedcfg.bridge_defaults(native), **feedcfg.BRIDGE_CARRY})
            add(BRIDGE, (d / BRIDGE).read_text(encoding="utf8"))
        d = tmp / "opti"
        d.mkdir()
        for rel in optiscaler.FG_LIBS:
            (d / rel).parent.mkdir(parents=True, exist_ok=True)
            (d / rel).write_bytes(b"x")
        optiscaler.enable_nr(d, settings={k: 1 for k in _ui_nr_keys()})
        optiscaler.set_overlay_key(d, 0x2D)
        optiscaler.set_fps_cap(d, 60)
        optiscaler.enable_mfg_unlock(d)
        optiscaler.enable_fg(d)
        optiscaler.set_dx11_bridged_upscaler(d)
        optiscaler.enable_inputs(d, "fsr", "DX11")
        optiscaler.enable_inputs(d, "xess", "DX12")
        add(OPTI, (d / OPTI).read_text(encoding="utf8"))
        _amd, _ = installer._amd_switches(
            f"[{installer.AMD_SECTION}]\n{installer.AMD_HOOK_KEY} = 2\n"
            f"{installer.AMD_SWITCH_KEY} = 1\n", True, True)
        add(AMD_INI, _amd)
        for sec, k, v in amdnr.OPTI_KEYS:
            got.setdefault((OPTI_AMD, sec, k), set()).add(v)
        add(FOV_INI, installer.foveated_ini(
            {r[0]: r[2] for r in installer.FOVEATED_KEYS}, "DX11"))
        p = tmp / "dinput8.ini"
        mfg._merge_ini(p)
        add(LOADER, p.read_text(encoding="utf8"))
        for f in remix.PREFIX:
            got.setdefault((RTX, "", remix.enable_key(f)), set()).add("True")
    finally:
        shutil.rmtree(tmp, ignore_errors=True)
    return got


def _cached(globs: list[str], n: int) -> list[Path]:
    seen: dict[Path, None] = {}
    for g in globs:
        for p in net.CACHE.glob(g):
            if p.is_file():
                seen[p] = None
    return sorted(seen, key=lambda p: p.stat().st_mtime, reverse=True)[:n]


def _members(path: Path, want) -> dict[str, bytes]:
    """{basename: bytes} of the parts of a cached file that matter."""
    if want is None or not zipfile.is_zipfile(path):
        return {path.name: path.read_bytes()}
    out = {}
    with zipfile.ZipFile(path) as z:
        for n in z.namelist():
            base = n.rsplit("/", 1)[-1].lower()
            if base and any(base == w or (w.startswith(".") and base.endswith(w)) for w in want):
                out[n.rsplit("/", 1)[-1]] = z.read(n)
    return out


def components() -> dict[str, list[tuple[Path, dict[str, bytes]]]]:
    out = {}
    for name, (globs, want, n) in COMPONENTS.items():
        out[name] = [(p, _members(p, want)) for p in _cached(globs, n)]
    return out


def _has(blobs: dict[str, bytes], word: str, caseless: bool = False) -> bool:
    if caseless:
        word = word.lower()
        blobs = {n: b.lower() for n, b in blobs.items()}
    w8, w16 = word.encode(), word.encode("utf-16-le")
    return any(w8 in b or w16 in b for b in blobs.values())


def _fx_files(comps) -> dict[str, str]:
    """Every .fx the installed shader packages carry, by lower-case name."""
    fx = {}
    for name in ("feeder", "lumenite", "vort"):
        for _, blobs in comps[name][:1]:
            for n, b in blobs.items():
                if n.lower().endswith(".fx"):
                    fx[n.lower()] = b.decode("utf8", "replace")
    return fx


def _value_problems(key, values, comps) -> list[str]:
    """What a value names must exist on the other side."""
    bad = []
    fx = _fx_files(comps)
    file, sec, k = key
    if file == PRE and k in ("Techniques", "TechniqueSorting"):
        for v in values:
            for t in reshade_ini.split_list(v):
                if "@" not in t:
                    continue
                tech, eff = t.split("@", 1)
                body = fx.get(eff.lower())
                if body is None:
                    bad.append(f"{t}: {eff} is in none of the cached shader packages")
                elif not re.search(rf"\btechnique\s+{re.escape(tech)}\b", body):
                    bad.append(f"{t}: {eff} has no technique {tech}")
    if k == "PreprocessorDefinitions":
        feed = fx.get(reshade_ini.FEED_EFFECT.lower(), "")
        for v in values:
            for dfn in reshade_ini.split_list(v):
                m = re.fullmatch(r"DLSS5_MV_PROVIDER=(\d+)", dfn)
                if not m or not feed:
                    continue
                n = m.group(1)
                ok = (re.search(rf"DLSS5_MV_PROVIDER\s*==\s*{n}\b", feed)
                      or (n == "0" and "DLSS5_MV_PROVIDER" in feed))
                if not ok:
                    bad.append(f"{dfn}: {reshade_ini.FEED_EFFECT} has no branch for it")
        if sec.lower().endswith(".fx") and sec.lower() not in fx:
            bad.append(f"[{sec}]: no such effect in the cached packages")
    if file == LOADER and k == "LoadExtraPlugins":
        pkg = comps["mfg"][:1]
        if pkg:
            with zipfile.ZipFile(pkg[0][0]) as z:
                names = {n.rsplit("/", 1)[-1].lower() for n in z.namelist()}
            for v in values:
                for f in v.split(","):
                    if f.strip() and f.strip().lower() not in names:
                        bad.append(f"LoadExtraPlugins={f.strip()}: not in {pkg[0][0].name}")
    return bad


def main(argv: list[str]) -> int:
    if "--fetch" in argv:
        try:
            cat = sources.rhi_catalog()
            for fam, prefix in (("renodx_sf", "renodx-sf"), ("renodx", "renodx")):
                e = (cat.get(fam) or [None])[0]
                if e:
                    net.download(e["url"], f"{prefix}-{e['label']}.zip")
                    print(f"  fetched {prefix}-{e['label']}.zip")
        except Exception as e:
            print(f"  !! fetch: {e}")
    got = written()
    table = dict(KEYS)
    if "--plant" in argv:
        got[PLANT] = {"1"}
        table[PLANT] = "reshade"
    bad = 0
    print("=" * 78)
    print("KEYS THE INSTALLER WRITES, IN THE CACHED BUILDS THAT SHOULD READ THEM")
    print("=" * 78)
    for key in sorted(set(got) - set(table)):
        bad += 1
        print(f"  !! {key[0]} [{key[1]}] {key[2]}: written, but not in key_check.KEYS - "
              f"add it with the component that reads it")
    for key in sorted(set(table) - set(got)):
        bad += 1
        print(f"  !! {key[0]} [{key[1]}] {key[2]}: in key_check.KEYS, but nothing writes it "
              f"any more - take the entry out")
    comps = components()
    for name, files in comps.items():
        where = ", ".join(p.name for p, _ in files) or "nothing cached - SKIPPED"
        print(f"  {name:15} {where}")
    print()
    for key in sorted(set(got) & set(table)):
        comp = table[key]
        files = comps.get(comp) or []
        file, sec, k = key
        label = f"{file} [{sec}] {k}" if sec else f"{file} {k}"
        if not files:
            print(f"  .. {label}: {comp} not cached, skipped")
            continue
        word = k[:-len(".enable")] if file == RTX and k.endswith(".enable") else k
        ci = comp in CASELESS
        holders = [p.name for p, blobs in files if _has(blobs, word, ci)]
        if not holders:
            bad += 1
            print(f"  !! {label}: NOT FOUND in {comp} ({', '.join(p.name for p, _ in files)})")
        sec_word = sec if sec and not sec.lower().endswith(".fx") and file not in (FEED, BRIDGE) else ""
        if holders and sec_word and not any(_has(b, sec_word, ci) for _, b in files):
            bad += 1
            print(f"  !! {label}: the key is there, the section [{sec}] is not, in {comp}")
        for why in _value_problems(key, got[key], comps):
            bad += 1
            print(f"  !! {label}: {why}")
    print()
    if bad:
        print(f"{bad} problem(s): a key the tool writes is not read by what it installs, "
              f"or this table is out of date.")
        return 1
    print(f"all {len(got)} keys the installer writes are in the cached builds that read them")
    return 0


if __name__ == "__main__":
    raise SystemExit(main(sys.argv[1:]))
