# dlss5-autopilot-linux

A command-line build for Linux: puts the DLSS 5 files into a Proton or Wine
game's folder and prints the launch options to paste.

**Untested with this tool.** Nobody has run it on Linux and reported back yet.
The two routes it offers worked for other people under Proton with
other installers (see below). If you try it, please open an issue with the
output, working or not.

## Usage

    dlss5-autopilot-linux scan
    dlss5-autopilot-linux install <game> [--route renodx|feeder] [--exe <path>]
    dlss5-autopilot-linux uninstall <game>
    dlss5-autopilot-linux status
    dlss5-autopilot-linux deck check
    dlss5-autopilot-linux deck install <game> [--scale 20|256x160] [--upscale performance]
                          [--interleave 2] [--fg on|off] [--base-fps N] [--nr on|off]
                          [--exe <path>]
    dlss5-autopilot-linux deck uninstall <game>

`<game>` is a Steam app id, a name or part of one (as `scan` prints it), or
a game folder. `--exe` picks the exe when the detected one is wrong.

After `install`, two steps are yours:

1. Put the native `d3dcompiler_47` into the game's prefix. ReShade cannot
   compile its effects with Wine's own copy. The tool prints the command,
   for example `protontricks 1091500 -q d3dcompiler_47`, and skips this step
   when the prefix already has the native DLL.
2. Paste the launch options. For Steam, go to Properties > General >
   Launch Options:

       WINEDLLOVERRIDES="dxgi=n,b" PROTON_ENABLE_NVAPI=1 %command%

   For Heroic and Lutris the tool prints the same values as environment
   variables, plus `DXVK_ENABLE_NVAPI=1`.

The tool never edits Steam's `localconfig.vdf`, because Steam rewrites it
while it runs.

## What is supported

- **Stores:** Steam (`~/.steam/steam`, `~/.local/share/Steam`, Flatpak
  `~/.var/app/com.valvesoftware.Steam`, every library in
  `libraryfolders.vdf`, Proton prefixes in `steamapps/compatdata/<appid>/pfx`),
  Heroic (Epic, GOG, Amazon; native and Flatpak) and Lutris (Wine games from
  its `games/*.yml`).
- **Cards:** NVIDIA RTX 20 and newer, using the proprietary driver. The card
  and the driver version are read from `/proc/driver/nvidia`.
- **Games:** 64-bit Direct3D 10, 11 and 12 games, because ReShade goes in as
  `dxgi.dll`.
- **Routes:**
  - `renodx` (the default): ReShade as `dxgi.dll`, the renodx-dlss5
    add-on, `nvngx_dlssnr.dll` and `nvngx_dlss.dll`. Upstream report:
    clshortfuse/renodx#732 (Proton, RTX 5070 Ti, driver 620.70.06).
  - `feeder`: helper mode only, Direct3D 11 only. The add-on goes beside the
    game, and the helper with its own ReShade goes in `host64/`. The route
    also writes `dxvk.conf` with `dxvk.enableDescriptorHeap = False`.
    Upstream report: DLSS5-Swapper-Linux-Support#4. The helper also needs
    DLSS5-Feeder PR #162 (a CPU-sync fence fallback), which is not in a
    release yet. Without it, nothing is drawn under Wine.
- **Not offered:** the other routes (standalone, upstream, uplift, bridge,
  OptiScaler, Remix). No Linux success report was found for them, or only
  failure reports. OpenGL, Vulkan, Direct3D 9 and 32-bit games are not
  offered either.
- **AMD:** refused. DLSS 5 on AMD under Linux comes from
  [DLSSNR-AMD](https://gitlab.com/mochizuki0323/DLSSNR-AMD) and
  [AMD-NR](https://github.com/3zwr1/AMD-NR---OptiScaler), not from this tool.
- **Steam Deck (EXPERIMENTAL):** `deck check` detects the Deck (DMI board
  Jupiter or Galileo, the GPU's PCI id, gfx1033 in the KFD topology, or
  RADV's VANGOGH device in `vulkaninfo`) and prints the int8 dot-product
  fields. `deck install` sets up three parts, each with its own switch:
  - **NR on the Deck's GPU** (`--nr`, default on): TheAutomatic's
    [DLSSNR-AMD](https://github.com/TheAutomatic/DLSSNR-AMD), branch
    `dlssnr_rdna2_port_evaluation` (PolyForm Noncommercial), which builds on
    mochizuki0323's DLSSNR-AMD; its RDNA2 port is based on work by Matheus
    Ferreira de Souza, ported by Haoz. The package
    (`dlss5-deck-nr-runtime-v<ver>.zip`, release asset) is pinned by the
    SHA-256 the release build bakes in; a build without the pin refuses NR
    before anything is written. The model is made on the Deck from NVIDIA's
    `nvngx_dlssnr.dll` 310.9.16 (bash + python3) and kept in the cache.
    - Direct3D 11/12: NR runs as a plugin inside OptiScaler, before the
      upscaler. Vulkan: as a ReShade Vulkan layer at Present.
    - `--scale` is the working size as a share of the 1280x800 screen
      (default 20 = 256x160). NR's own setting (`NRResolutionScale`) is a
      share of the picture NR receives, so the tool converts: inside
      OptiScaler NR receives the render size of the FSR mode you pick in the
      game (`--upscale`, default performance = 640x400, so 256x160 is 0.40);
      the Vulkan layer receives 1280x800 (0.20). Clamped to 0.20-1.
    - `--interleave N` (1-8, default 2) runs the network on every Nth
      frame; the frames between move its last edit along the game's motion
      vectors. It goes into the launch option as `NR_DECKNR_INTERLEAVE=N`
      (with `NR_DECKNR_VIT=1` and `NR_DECKNR_LOWRES=1`); 1 runs the network
      on every frame and writes no such variable.
    - Upstream tested its plugin with an OptiScaler 10 nightly; this route
      uses OptiScaler 0.9.5, so the pairing is new.
    - `--nr off` installs the upscale and frame generation alone.
  - **Upscale:** OptiScaler 0.9.5 from optiscaler/OptiScaler (GPL-3.0),
    pinned by the archive's SHA-256, FSR 3.1, as `dxgi.dll` (`winmm.dll` for
    Vulkan games). It works in games that offer DLSS, FSR 2/3 or XeSS. The
    archive is a .7z: the tool unpacks it with `7zz`, `7z`, `7za` or
    `bsdtar` (SteamOS ships bsdtar).
  - **Frame generation** (`--fg on|off`): off unless the game runs at 30 fps
    or more without it (`--base-fps`). Direct3D 12 games get OptiScaler's
    FSR FG. Direct3D 11 and Vulkan games get
    [lsfg-vk](https://lsfg-vk.dev) when it is installed (the
    [LSFG-VK Decky plugin](https://github.com/xXJSONDeruloXx/decky-lsfg-vk)
    and your own Lossless Scaling on its lsfg-vk branch): the tool prints the
    profile and the launch line, and never downloads lsfg-vk or its DLL.
    Never two at once: a game with an lsfg-vk profile keeps OptiScaler's FG
    off.
  - Decky-Framegen's `~/fgmod` is named as a conflict; an OptiScaler the
    tool did not install stops the install before the first write.
  - `deck uninstall` removes every file it lists and puts the game's own
    files back. Results and fps go to
    [#1099](https://github.com/Kizzuwatnaa/DLSS5-Autopilot/issues/1099).

## Files and uninstall

Files go beside the game's exe, with the same names and the same record
(`dlss5-autopilot.json`) as the Windows build. A game file that gets
replaced is kept as `<name>.dlss5-autopilot-backup`. A `d3dcompiler_47.dll`
in the game folder is renamed to `.dlss5-off`. `uninstall` removes what the
record lists and puts both back. It also reads a record that the Windows
build wrote on a shared disk. The folders this tool installed into are
listed in `~/.local/share/dlss5-autopilot-linux/installs.json`. Downloads
are cached in `~/.cache/dlss5-autopilot-linux`.

## Building

    cargo build --release -p dlss5-linux          # on Linux
    cargo check -p dlss5-linux --target x86_64-unknown-linux-gnu   # from Windows

On Windows, a cross check needs a C compiler for the `ring` crate, for
example LLVM's clang with `CC_x86_64_unknown_linux_gnu` set. The release
workflow's `linux` job tests and builds it on Ubuntu and uploads
`dlss5-autopilot-linux-v<version>-x86_64.tar.gz` with its `.sha256`.
