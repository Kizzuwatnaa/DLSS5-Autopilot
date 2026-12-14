# DLSS 5 in a headset

Short version: the tool registers ReShade's OpenXR layer, and ReShade loads
into the headset image. The DLSS 5 pass does not run on that image with the
current add-ons - the headset keeps the game's own picture. This page says
what runs, what is registered on your PC, and what is known from a headset.

## Why a proxy DLL is not enough

A VR game on **OpenXR** draws two eye images through the OpenXR runtime. The
window on your desktop is a mirror of that - a copy, drawn after the fact.

- A proxy DLL (`dxgi.dll`, `d3d11.dll`) or the Vulkan layer hooks the game's
  own device, which draws the **mirror**. The pass runs, the desktop window
  changes, and the headset sees nothing (issue #33).
- ReShade 6 also ships an **OpenXR API layer** (`ReShade64_XR.json`, loading
  the same `ReShade64.dll`). That layer hooks the OpenXR swapchain - the
  picture the eyes get.

So VR needs the OpenXR layer, not a DLL beside the executable.

Games on **OpenVR / SteamVR** are not reached by this layer at all. If the
game only offers SteamVR, nothing here applies to it.

## What the tool does

Tick **VR headset (OpenXR layer)** in a 64-bit game's settings and install.
On top of the route's own files, the install:

1. extracts `ReShade64.dll` and `ReShade64_XR.json` next to the Vulkan layer
   files this tool keeps for you;
2. registers the manifest for **your user account**:

   ```
   HKCU\Software\Khronos\OpenXR\1\ApiLayers\Implicit
       <path>\ReShade64_XR.json  =  (DWORD) 0
   ```

That registration is **global for your user**, like the Vulkan layer: once it
is there, ReShade loads into every OpenXR application you start, not only the
game you installed from. A registration made by ReShade's own installer is
reused and never rewritten.

The **vr** page in the window shows whether a layer is registered and whose
it is, lists the games in your library that carry OpenXR's own loader
(`openxr_loader.dll` - the only evidence read from disk that a game goes
through OpenXR), and has the one button that takes **our** registration out
again. Uninstalling the last VR install removes it too.

## What is known

| | |
|---|---|
| the layer registers, the files land, uninstall removes it | yes |
| ReShade loads into an OpenXR game and sees its swapchain | yes (#90, Quest 3: the layer loaded, `xrCreateSwapchain` in ReShade.log) |
| the DLSS 5 pass on the headset image | **no** - the feeder, the standalone add-on and GITC-Uplift have no OpenXR code; in #90 the feed stopped after starting, and the standalone route did not run in the headset either |
| SteamVR-only titles | out of reach of this layer |

DLSS 5 in a headset needs an add-on that runs on the OpenXR swapchain, and
none of the current ones does. A report from a headset still goes into the shared list like any other.

## If it does not work

- Check the **vr** page first: if it says *not registered*, the install never
  got that far - the log drawer will say why (`ReShade64.dll` in use by a
  running Vulkan or OpenXR program is the usual one; close SteamVR and the
  headset's own software and install again).
- `ReShade.log` beside the game says which layer loaded. No log at all means
  nothing of ours was ever loaded (see the README's diagnosis notes).
- One layer per user: if another tool registered its own copy of ReShade's
  OpenXR layer, ours is not added on top - the page names the file that is
  registered so you can decide which to keep.
