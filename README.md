# DLSS 5 Autopilot

Puts DLSS 5 neural rendering into games that never shipped it. It finds your
games, reads each one, picks the route that fits the game and your card, and
downloads every part from its own publisher at run time. After you play,
**did it work?** reads the game's logs and says what happened and whose part
stopped; **uninstall** takes every file back out and puts back what it
replaced. One `.exe`, nothing to install, no admin.

**[Download the latest release](../../releases/latest)** · Windows 10/11 ·
NVIDIA RTX 20 or newer, Radeon RX 9000 (RX 7000 experimental) ·
in English, Chinese (Simplified), Russian, Spanish and Portuguese (Brazil)

DLSS5-Autopilot is published only on this repository's
[Releases page](../../releases). Repositories with similar names - "DLSS5
injector", "DLSS5 for GTA 5", "DLSS 5 swapper" and the like - are not this
project.

**[Shared results, one page per game](https://kizzuwatnaa.github.io/DLSS5-Autopilot/games/)** ·
**[Log doctor](https://kizzuwatnaa.github.io/DLSS5-Autopilot/doctor/)** - paste a
DLSS 5 log and read what went wrong

<p align="center"><img src="docs/screenshots/library.png" alt="The library: every game with its cover, and a line saying whether DLSS 5 is installed, needs an update or has an anti-cheat" width="900"></p>

## What it does

### 1. It tries routes until the game draws

Press **autopilot** on a game's page: it installs a route, starts the
game, reads which DLLs the running game loaded and asks the in-game probe
whether frames were drawn - and, on the feeder route, whether the DLSS 5 feed
ran. A route that loaded and drew nothing is not counted as working; the autopilot says what it saw and
moves on to the next route. The order comes from the game, your card and
what other people's results show on your driver (experimental). After a
failed answer, or an install that stopped, **let autopilot try the rest**
runs that loop over the routes the game has not had.

The probe is a ReShade add-on that every ReShade route installs. In the
game, ReShade's overlay has a **DLSS 5 Autopilot** tab: frames presented,
on the feeder route whether the feed ran, frame time, what the effects cost,
VRAM in use against the game's budget, **works** / **does not work**,
**on/off screenshot**, **record 20 s clip** and **benchmark 60 s**.

### 2. It says what went wrong, and whose part it was

Play, close the game, and the answer comes up by itself, or press
**did it work?**: the tool reads ReShade's log, the add-on's,
OptiScaler's, what the game had loaded and Windows' own crash record, and
says whether the model ran - and when it did not, which part stopped (this
tool's install, the component, the NVIDIA driver, the game or something
else on the PC) and what to do next. When another route could change that
answer, it offers **try _route_**; a crash with the work area above 50 %
offers **try work area 50%**. Every change to the diagnosis is replayed
against the logs of 188 bug reports people sent.

The same diagnosis runs in the browser as the
[log doctor](https://kizzuwatnaa.github.io/DLSS5-Autopilot/doctor/): drop
the logs of the components listed on its page, whichever tool installed
them, and read whose bug it is and what to do. The logs never leave the
browser.

### 3. It shows what worked for everyone else

**share the result** adds your session to a public list, through a GitHub
issue you see before it is sent: the game, route, card, driver, whether it
worked, and the settings and benchmark when there are some. The game's
page in the tool reads that list before you install: how often each route
worked in this game, the routes nobody has tried there yet when every
route tried has failed, and - once three working results agree -
**apply what worked (N of M)**, which sets those settings in one press.
**settings code** copies your route and settings as a short `D5-...` code
for a forum post; **paste code** sets them on someone else's PC.

The list is also a site:
[one page per game](https://kizzuwatnaa.github.io/DLSS5-Autopilot/games/),
with the route that worked most often,
every route and driver with its counts, the settings that worked with
their code, and benchmarks by graphics card. **shared results** on a
game's page opens its page there.

### 4. Your games, set up in one press

The library shows every game it found - Steam, Epic, GOG, EA, Ubisoft,
Battle.net, Rockstar, Amazon, itch, Heroic, Xbox/Game Pass, folders and 19
emulators - with its cover and
one line: installed, working, needs a look, update, anti-cheat. Open a
game and press **install**: the tool has already read the executable and
the folder, and picked one of eleven routes for DirectX 8 through 12,
Vulkan, OpenGL, 32-bit, emulators and RTX Remix mods. **settings** shows
only what that route reads, and **uninstall** puts back every file it
replaced.

When a game update removes or replaces those files, the game's page says
so and **put our files back** reinstalls with the same settings. Every
session you mark as working keeps the versions it ran with - ReShade,
OptiScaler, `nvngx_dlssnr.dll`, DLSS, the feeder and the renodx add-on;
**go back to what worked** reinstalls exactly those, for when an update
breaks a game.

<p align="center"><img src="docs/screenshots/game.png" alt="A game's page: its art, what was read from the executable, the route, and the buttons for where it stands" width="900"></p>

### 5. Every game's DLSS, kept current

The **dlss** page lists every game that ships NVIDIA's DLSS files - super
resolution, frame generation, ray reconstruction - with the version each
one has against NVIDIA's newest, for games DLSS 5 was never installed into
too. **update** swaps in the new build, and the game's own file stays
beside it for **restore original**.

<p align="center"><img src="docs/screenshots/dlss.png" alt="The dlss page: each game's DLSS versions against NVIDIA's newest, with an update button per game" width="900"></p>

### 6. Beyond games

The same neural pass runs on a video file, a live YouTube link, a webcam
or a captured part of the screen, in a portable MPC-HC the tool sets up.
The **remix** page finds the games in your library that have an RTX Remix
mod and switches DLSS 5 on inside the mod's own renderer. The **vr** page
registers ReShade's OpenXR layer for headset games: ReShade loads into the
headset image, and the DLSS 5 pass of the ReShade routes does not run there
(#90). The foveated route runs CheekyFoveatedDLSS's own NR pass, in VR too.
**DLSS 5 on any window** (experimental) on the video page runs the pass
over another program's window or a whole monitor.
The **deck** page holds the Steam Deck route (experimental) and the Linux
build; the **captures** page keeps every game's on/off screenshots, clips,
benchmarks and share cards.

<p align="center"><img src="docs/screenshots/deck.png" alt="The deck page: the Steam Deck route's estimated frame rates, the install command for the Deck, frame generation per API and streaming from this PC through Apollo" width="900"></p>

<p align="center"><img src="docs/screenshots/captures.png" alt="The captures page: each game's clips, share cards and on/off screenshots, grouped under its library name" width="900"></p>

[Video, YouTube, webcam](#video-youtube-webcam) · [RTX Remix](#rtx-remix) · [VR](#vr)

<details>
<summary>And the rest</summary>

- **Everything the chain needs.** The right `nvngx_dlssnr.dll` for your
  card's architecture, ReShade with add-on support, motion-vector shaders,
  DXVK for DirectX 9, a 64-bit helper for 32-bit games, frame generation
  where the card has it.
- **Every part from its publisher.** Each component is fetched from its
  own publisher, at run time, at a version the tool resolves that day. The
  one part packaged with a release is the Steam Deck NR runtime
  (TheAutomatic's DLSSNR-AMD, under its own licence).
- **You can read it before it is written.** **what will happen?** lists
  every file an install would write, back up and remove, and writes none of
  them; **aim for** works the work area out from what your own last runs
  measured, says how sure it is, and applies nothing on its own.
- **It tells you what it costs.** On optiscaler and the feeder's 64-bit
  D3D11 path it reads the last session back out of the add-on's own log -
  the model's own cost where that is logged, the frame rate where it is
  not - and prints the price of that setting and of the ones you did not
  use, in milliseconds a frame.
- **It reads what happened to everyone else.** Results people choose to
  share are pooled into one list the tool reads before an install: once a
  game has five, you are told which route worked most often on it, and
  whether the one you picked did worse. Once three results that worked on
  a route carry a measurement, you are told what those sessions ran at.
- **It watches from the tray too.** With **keep watching in the tray when
  the window is closed** on (behind the eye at the bottom of the left bar),
  closing the window leaves an icon in the notification area and the
  answers arrive as Windows notifications.
- **Launch arguments.** Set once per game; the tool adds them whenever it
  starts the game, **add to Steam** writes them into a Steam shortcut, and
  **copy command line** / **copy for Playnite** give them to other
  launchers.
- **Benchmark and share card.** **benchmark 60 s** (feeder route)
  measures 30 s with ReShade's effects on (the DLSS 5 feed, its motion
  vectors and the highlight shader) and 30 s with them off while you hold
  the same scene, and gives both frame rates;
  **make share card** puts the on/off screenshot, a frame of the clip, the
  frame rates, the card and the route into one picture in your Pictures
  folder. Nothing is uploaded.
- **It knows what else is in the folder.** A game that ships DLSS 5 itself
  is told to turn it on in its own settings; CheekyFoveatedDLSS, Mod
  Organizer 2 and Vortex are recognised. An install that would overwrite
  CheekyFoveatedDLSS's loader, or that points at a mod manager's own
  folder instead of the game's, stops before writing anything.
- **When the driver changes.** On the first start after an NVIDIA driver
  update, each installed game whose route the shared results show failing
  more often on the new driver is listed, and, where the shared results
  rank another route first for that game, that route.
- **When a game crashes.** After a crash on launch, the next install of
  that game offers **install with DLSS 5 off**; **test without DLSS 5** in
  the settings does the same by hand: everything goes in with the neural
  pass switched off, so a crash that remains is not DLSS 5's.
- **Your own file.** **your own file** in the game's settings takes
  `nvngx_dlssnr.dll`, the OptiScaler package, ReShade's DLL or the
  DLSS5-Feeder add-on from a file you already have, with the checks a
  download gets; uninstall and **update all** treat it like the rest.
- **Keyboard.** **Ctrl+K** jumps to a page, a game or an action; the
  **new in 3.0** card lists what this release added and where it is.

</details>

> This repository holds the installer and its own small parts (the probe
> add-on, a highlight shader, the window mirror). No game files and no
> NVIDIA binaries are redistributed; every other component is fetched at
> run time from its original publisher. The one exception is the Steam
> Deck NR runtime, TheAutomatic's DLSSNR-AMD packaged under its own
> licence. [Credits and licensing](#credits-and-licensing).

## What DLSS 5 is

A network that runs over a finished frame and re-lights it: materials,
skin, tone. NVIDIA shipped it on 3 September 2026 in NBA 2K27, for RTX 50,
and a few games carry it through NVIDIA's Streamline (Hogwarts Legacy
among them) - the tool says so on such a game's page. The community wired
it into other games through ReShade add-ons and an
OptiScaler fork, and re-targeted the runtime so RTX 40, 30 and 20 run it
too. This tool automates that setup. Unofficial; the tool resolves the
current version of every part each time it runs.

## Using it

1. Run `dlss5-autopilot.exe` and press **find my games**. It reads Steam, Epic, GOG, EA, Ubisoft,
   Battle.net, Rockstar, Amazon, itch, Heroic, Xbox/Game Pass, `D:\Games\*`
   folders and 19 emulators. Anything else: **add a game** beside **scan** (ctrl+o), then pick the folder its .exe is in; ctrl+f searches the list. With **read the
   library when the tool opens** on (the **view** menu) - the default - later runs open straight on that
   library; **scan** → **rescan** picks up games installed or removed since the last scan, and
   **full rescan** reads every launcher, game folder and emulator location
   again, as the first scan does.
2. Pick the game. Each one shows its cover (Steam's own library art; for
   other stores, Epic's catalog art or Steam's store art found by the game's
   name; the executable's icon when there is none) and one line: installed, working, needs a
   look, update, anti-cheat - and, once other people have shared results
   for it, how many of them it worked for. Type anywhere to search; the
   arrow keys and Enter work too. Right-click a game to hide it, open its
   folder, pick your own cover, background or logo, or take DLSS 5 back out;
   **view** shows hidden games again and sorts the library.
3. The game's page says what was read - 32/64-bit, graphics API, where it
   came from - and the route it will take. Press **install**. Then
   **play**, press the key the tool named, and afterwards **did it work?**
   reads the game's logs and reports what happened. **settings** opens every
   choice that applies to that route, in place; a setting that does nothing
   on the route is not shown.
   Or press **autopilot** instead: it installs, starts the game itself,
   reads which DLLs the running game loaded, and tries the next route when
   ours are not in it. Experimental.

The window follows the Windows language on first start - English, Chinese
(Simplified), Russian, Spanish or Portuguese (Brazil) - and **help >
language** changes it. Reports, logs and shared results stay in English.

The log is in a drawer at the bottom: drag its edge to give it more room,
or **pop out** to read it in a window of its own. Esc closes whatever is
open, then goes back; Backspace goes back; Ctrl+H goes to games.

**uninstall** - on the game's page, beside **open folder**, and in a game's
right-click menu in the library - removes exactly what was written, restores
anything it replaced, and nothing else.

## Which route a game gets

<p align="center"><img src="docs/routes.svg" alt="Which route a game gets: a PC whose only graphics is a Radeon means amd, for DirectX 10/11/12 and Vulkan games with an upscaler option; otherwise an RTX Remix mod means remix; 32-bit means feeder; 64-bit DirectX 9 means renodx-dlss; Vulkan means bridge with DLSS and feeder without; OpenGL and DirectX 10 mean feeder; DirectX 11/12 with DLSS means optiscaler on D3D12 (native and neural-upstream offered too) or bridge on D3D11, and feeder without DLSS - standalone instead on driver 616.64 and newer for a game with no DLSS of its own, where the renodx-dlss5 add-on faults in many games. Beside them, offered and never picked by auto: foveated, for 64-bit D3D11/12 and Vulkan games with DLSS and D3D11/12 games in VR" width="900"></p>

The **route** dropdown in the game's settings lists every route the game
allows, marks the recommended one and marks what your card cannot run
*(not for this pc)*.
Once other people have shared results for the game, its page shows how
each route did for them.

The graphics API comes from the executable's import table, with one
exception: a d3d9.dll import is checked against the delay-load table, a
D3D12 Agility SDK in the folder and the executable's own names before the
game is called DirectX 9, because engines keep that import long after they
stop drawing with it. When the table names no graphics DLL at all (the
engine loads its renderer at run time), the tool reads the DLL names inside
the exe, the imports of the DLLs beside it and the names inside the largest
of them, and ranks them as the import table would: a Direct3D name anywhere
outranks OpenGL or Vulkan, because an engine that can drive several
backends names all of them and draws with Direct3D on Windows. A Unity game
(UnityPlayer.dll beside the exe) is Direct3D 11 unless started with
-force-d3d12, -force-vulkan or -force-glcore. An import table can also lie
- R.U.S.E. links D3D11 and renders with Direct3D 9 - so the game's settings
have a **graphics api** dropdown (auto / DirectX 9 / 10 / 11 / 12 / Vulkan /
OpenGL); the choice is remembered for that folder.

| Route | What it is | For | FPS dial |
|---|---|---|---|
| **native** | Krish's `renodx-dlss5` add-on hooks the DLSS calls the game already makes | 64-bit D3D12 games with DLSS; on an RTX card optiscaler is recommended first, native is one click away | the game's DLSS mode |
| **neural-upstream** | matiasLombo's add-on runs the network at render resolution, *before* the game's DLSS upscales | 64-bit D3D12 games with DLSS | cadence (every 1st/2nd/3rd frame) |
| **optiscaler** | Dagherbou's OptiScaler fork (or y4my4my4m's, or wilsjo2's - which is installed with its neural pass before the upscaler, the placement it exists for - or wilsjo2's RTX 40 multi-frame generation package, on RTX 40 cards only, or Janblade's fork of wilsjo2's, with the same placement, or jlrouzies' fork of wilsjo2's, which applies the neural-rendering settings in OptiScaler.ini while the game runs; the pre-upscaler builds run the model 1-3 times, **model passes**) replaces the upscaler and runs the model over its output; no ReShade | 64-bit D3D11/12 with DLSS, or with FSR 2/3 / XeSS redirected into DLSS | **model resolution 25-100 %** - cost falls with the square; optional **frame generation** (FSR 3.1, any card, D3D12) |
| **bridge** | NIGos' `dlss5-bridge` mirrors the game's DLSS contract onto a private D3D12 session | D3D11 and Vulkan games with DLSS; offered without one too, from the driver's optical flow | the game's DLSS mode |
| **feeder** | jlrouzies-fr's `DLSS5-Feeder` builds a DLAA contract from ReShade's depth buffer and shader motion vectors | games with **no** DLSS: D3D10/11/12, Vulkan, OpenGL, 32-bit (host64 helper, DirectX 8 and 9 through DXVK) | work area 50-100 % (64-bit D3D11) |
| **standalone-dlssnr** | kibblerz's add-on: own feed, DLAA or DLSS Super Resolution, frame generation, shown through its own window | 64-bit D3D11/12, with or without DLSS; experimental | run the game below native |
| **renodx-dlss** | ShortFuse's add-on hooks D3D9/11/12 in-process; no bridge, no shaders | 64-bit DirectX 9 (gitc-uplift too); reported failing in many other games | the game's DLSS mode |
| **gitc-uplift** | ghostinthecamera's GITC-Uplift add-on runs the network itself, on the finished frame or inside the game's own DLSS; a 64-bit helper serves 32-bit games | DirectX 9-12, Vulkan and OpenGL, 32- and 64-bit; offered beside the others, never picked by auto | resolution and pass count in its tab |
| **foveated** | ClarkCheekyKent's [CheekyFoveatedDLSS](https://github.com/ClarkCheekyKent/CheekyFoveatedDLSS) hooks the game's own DLSS, foveates it, and runs its own NR pass in the centre of the frame; it loads as `dxgi.dll` (`version.dll` beside another program's `dxgi.dll`), no ReShade | 64-bit D3D11/12 and Vulkan games with DLSS, D3D11/12 games in VR; offered beside the others, never picked by auto | NR resolution 10-100 %, preset, 1-3 passes, foveated NR on/off |
| **amd** | TheAutomatic's DLSSNR-AMD runs the network on a **Radeon** card through Vulkan; NVIDIA's runtime is not used. Games with a DLSS, FSR or XeSS option get it as an OptiScaler plugin, the others through ReShade | Radeon PCs only, where it is the one route: DirectX 10/11/12 (32-bit DX10/11 too), 64-bit Vulkan games with an upscaler option | its NR Control menu (**End**) |
| **remix** | the game has an **RTX Remix** mod; DLSS 5 runs inside the Remix runtime, after its upscaler. Nothing injected | any game with a `.trex` folder beside it | Remix's Neural Uplift sliders |

**Five things that override the diagram.** A PC whose only graphics is a
Radeon gets *amd*, always - every other route needs NVIDIA's runtime - or
no route at all for a game DLSSNR-AMD cannot reach.

On an NVIDIA PC, a Remix mod present means *remix*, always - ReShade
crashes a Remix game before it draws.

On NVIDIA driver 616.64 and newer, the native, bridge and feeder routes
reach the driver's NGX runtime through the `renodx-dlss5` add-on, which
faults there in a good number of games. The tool pins that add-on to 4.55
on those routes, which gets most games through and not all. For a game with
**no DLSS of its own** - the feeder's case - the recommendation moves to
*standalone-dlssnr* where that route is offered (64-bit, D3D11 or D3D12):
it does not load the add-on at all. A game that ships its own DLSS is not
moved - native or optiscaler on D3D12, the bridge on D3D11 - because those
routes run the game's own DLSS quality mode and standalone ignores it; the
pre-install warning names the driver either way. The renodx-dlss route
reaches the same runtime through ShortFuse's own add-on, which has no such
pin and no report either way on these drivers. Rolling the driver back to
616.56 is the other answer.

Shared results move the recommendation too, for a game with fewer than
five results of its own: once two offered routes each have 20 results
from games with the same graphics API and the same DLSS, FSR, XeSS or
none, and their ranges do not overlap. The reason is printed in the log
when the game's page opens.

And an online game with anti-cheat (BattlEye, EAC, Vanguard, EA Javelin, HoYoverse, GameGuard,
XIGNCODE3, Denuvo Anti-Cheat, PunkBuster, FACEIT, Ricochet, ACE) is marked
in the library and asks for confirmation before an install: ReShade add-ons and
anti-cheat do not coexist, and a ban is on the person who chooses to
install anyway.

### Frame generation

Three options, all off by default:

- **Frame generation, any RTX card** (optiscaler route, D3D12). OptiScaler
  ships AMD's FSR 3.1 frame-generation libraries; the tool turns them on
  with the upscaler it already runs as the input. One generated frame per
  rendered one - 2x - on RTX 20 through 50. Turn the game's own frame
  generation off; expect added latency; the HUD is the part that varies
  by game.
- **Multi-frame generation on RTX 40** (ReShade routes, D3D12 and Vulkan).
  dashdogy's [RTX40MFG-Unlock](https://github.com/dashdogy/RTX40MFG-Unlock)
  raises the multiplier of a DLSS Frame Generation the game *already has*
  to 3x/4x, in memory, with the Ada temporal correction; the tool places it
  with [Ultimate ASI Loader](https://github.com/ThirteenAG/Ultimate-ASI-Loader)
  under a proxy name the executable imports. Offered only on an RTX 40 and
  only when `nvngx_dlssg.dll` or `sl.dlss_g.dll` is in the folder. Research
  software: higher multipliers and Vulkan can freeze or crash. The
  multiplier is chosen in ReShade's **DLSS MFG** tab.
- **Frame generation files you downloaded** (optiscaler route, D3D12).
  For DLSS Frame Generation on RTX 30 (dlssg_for_sm86) or RTX 20/30 (DLSS
  Enabler) through a project this tool cannot download - **frame
  generation files** -> **add your own...** takes the `version.dll` you
  downloaded (for dlssg_for_sm86, with its `dlssg_sm86.ini` beside it; a
  proxy from its `alternatives` folder keeps its own name - copy the ini
  beside it first). The install places them beside the game and records
  them, OptiScaler never takes the name those files need, and uninstall
  takes them out again. The tool only uses the copy you give it; **forget
  frame generation files** deletes that copy.
  Experimental.

The first works in any D3D12 game on the optiscaler route; the second only
raises a multiplier the game already has; the third uses files you bring. NVIDIA's own multi-frame
generation stays an RTX 50 feature.

## Keeping a game's DLSS up to date

A game ships the DLSS build it was released with and keeps it for as long
as the studio does not patch one in. Newer builds of NVIDIA's runtimes
sharpen the picture and cut the shimmer in the same game, on the same card,
and the tool can put a newer one in:

| | what it is | how it is chosen |
|---|---|---|
| `nvngx_dlss.dll` | super resolution - the upscaler itself | the **nvngx_dlss** dropdown in the game's settings, and the **keep the game's own nvngx_dlss** switch |
| `nvngx_dlssd.dll` | ray reconstruction - the denoiser a path-traced game uses | its own dropdown, shown only for a game that already ships one; not on the optiscaler or remix routes, whose install cannot act on it |
| `nvngx_dlssg.dll` | frame generation | fetched when the route needs one, unless the game has its own and **keep the game's own nvngx_dlss** is on |

All three come from NVIDIA's own repository, read at its release tag, and
the download is checked for being a 64-bit Windows DLL before anything is
overwritten. The game's own file is backed up and comes back on uninstall.
The ray-reconstruction dropdown starts on **keep the game's own**. The
**nvngx_dlss** dropdown starts on **auto** - NVIDIA's own newest build - and the
**keep the game's own nvngx_dlss** switch - on by default - is what decides
whether a game that has its own DLSS keeps it.

The parts a game was set up with are recorded, and **check versions** reads
that record against what the publishers offer now: a game whose DLSS - or
ReShade, or the neural-rendering runtime, or OptiScaler - has moved on is
marked **update**, with how many of its parts need installing again - a
newer build, or the same version in a package that changed. A game whose
update or "verify files" removed files the tool wrote is marked **update** as
well. Pressing
**update** on the game's page fetches the newest of everything and keeps your
settings and backups.

A swap is worth knowing two things about: a launcher that verifies its files
puts its own copy back, and in an online game an anti-cheat can treat a
changed file as tampering. For anything you play online, leave these on
"keep the game's own".

### The dlss page

The **dlss** page on the left keeps the same three files current for every
game in the library, including games DLSS 5 was never installed into. It
lists each 64-bit game that ships one of them, with the version it has and
NVIDIA's newest (`3.7.20 -> 310.9.1`), and marks the games that are behind.
The tool reads the games a few seconds after it starts, and again when the
page is opened if the last read is a day old or the library has games it has
not read; **check again** reads them
now. **update** on a row replaces that game's files; **update all** does
every game that is behind, except games with an anti-cheat, games that
are running and games marked **keep its own** (the link under a game's
**update**; **allow updates** takes it back). The game's own file stays beside the new one as
`<name>.dlss5-dlss-original`, the swaps are recorded in
`dlss5-dlss-update.json` in the game folder, and **restore original** puts
the game's own files back. Once the page has read a game, that game's own
page shows a line such as `dlss 3.7.20 -> 310.9.1  update` while it is
behind, and pressing it runs the same update.

The page and a DLSS 5 install share these files:

- a file the DLSS 5 install swapped reads **set by the dlss 5 install** and
  is changed from the game's settings, not from this page;
- a DLSS 5 install over a file updated on the page keeps the update as the
  file it restores, so uninstalling DLSS 5 leaves the update in place;
- **restore original** while DLSS 5 is installed on top hands the game's own
  file to the DLSS 5 install, and uninstalling DLSS 5 then puts it back; if
  the file changed since the update, the page asks you to uninstall DLSS 5
  first.

Not offered: 32-bit games. A game that is running is refused until it is
closed - Windows does not let a file a program has open be replaced. A game
with an anti-cheat is updated only after a question that names the
anti-cheat; for a game you play online, do not update it. When a launcher
puts its own file back, the page leaves that file alone and lists it as the
game's again. When restore or an update finds a file in the way that is
neither the game's own nor a build the page wrote, it keeps it beside the
runtime as `<name>.dlss5-dlss-displaced-<time>` instead of deleting it.

## Where the files come from

Neural rendering itself is not in NVIDIA's SDK. `nvngx_dlssnr.dll` comes
from the community build that matches your card, which is what the next
section is about.

## Your graphics card

`nvngx_dlssnr.dll` is compiled per architecture. NVIDIA's build is FP8 for
RTX 50; the community re-targeted it for older cards. The tool detects the
card, picks the matching build, then opens the file and checks its CUDA
fatbin records against the card before installing it.

| Card | Build | Cost |
|---|---|---|
| RTX 50 | `310.8.0`, NVIDIA's own | full speed |
| RTX 40 | `310.8.0-RTX40`, community, sm_89 | moderate |
| RTX 20 / 30 | `310.8.SF` / `SF-v2`, community, FP16 | heavy - about half your fps at 100 % model resolution; use the dial |
| GTX (GTX 16 included) | - | does not run |
| Radeon RX 9000 (RDNA4) | the **amd** route | DLSSNR-AMD's main target |
| Radeon RX 7000, 700M/800M (RDNA3 / 3.5) | the **amd** route | experimental |
| older Radeon (RX 6000 and before) | - | DLSSNR-AMD's Windows package does not support them; this tool runs its RDNA 2 port only on the Steam Deck |
| Intel | - | does not run |

On a Radeon card the tool installs TheAutomatic's
[DLSSNR-AMD](https://github.com/TheAutomatic/DLSSNR-AMD), which runs the same
network through Vulkan compute. Its model is read out of NVIDIA's
`nvngx_dlssnr.dll` 310.9.16 at install time, by DLSSNR-AMD's own extractor;
that DLL is downloaded for this and never loaded. 64-bit games with a DLSS,
FSR or XeSS option get it as an OptiScaler plugin (**End** opens NR Control,
**Insert** OptiScaler's menu); other DirectX 10/11/12 games get it through
ReShade, with shader motion vectors. DirectX 9, OpenGL and Vulkan games
without an upscaler option are not offered: DLSSNR-AMD reaches those only
through a Vulkan layer of its own that this tool does not install. A PC with
an NVIDIA card as well uses the NVIDIA routes.

Swapping the DLL alone does nothing on any card: a game has to *ask* for
neural rendering. Only the games that ship DLSS 5 themselves do (NBA 2K27,
and a few through NVIDIA's Streamline, such as Hogwarts Legacy); for every
other game that request is what the add-on or OptiScaler makes.

## Roadmap

The big items, with the last number. Progress on the Deck is posted in its
tracking issue, [#1099](https://github.com/Kizzuwatnaa/DLSS5-Autopilot/issues/1099).

| Item | State |
|---|---|
| Steam Deck, on the Deck itself | In 3.0, experimental. `dlss5-autopilot-linux deck install <game>` sets it up on the Deck: TheAutomatic's [DLSSNR-AMD](https://github.com/TheAutomatic/DLSSNR-AMD), branch `dlssnr_rdna2_port_evaluation` (the RDNA 2 port by Haoz, based on work by Matheus Ferreira de Souza; DLSSNR-AMD builds on mochizuki0323's DLSSNR-AMD), packaged with one patch of ours - int8 ViT kernels, a lower resolution floor and the network on every Nth frame. The runtime runs as TheAutomatic built it unless those are switched on; the installer switches all three on. The model is made on the Deck from NVIDIA's `nvngx_dlssnr.dll`, which the tool downloads and never ships. FSR upscaling and frame generation come through OptiScaler, or PancakeTAS' [lsfg-vk](https://github.com/PancakeTAS/lsfg-vk) where the Decky plugin is installed. The network runs on every 2nd frame at 256x160 by default, the frames between moving its last edit along the motion vectors; scale, interleave and frame generation are set by hand (`--scale`, `--interleave`, `--fg`). Estimate for a game at 40 fps (an estimate, not a measurement): NR on every frame 24-26 fps; every 2nd frame 30-32 fps, 61-63 with 2x frame generation; every 3rd frame 33-34 fps, 66-68 with 2x frame generation. The first fps from a Deck go in #1099. |
| Linux (Proton), NVIDIA | In 3.0, experimental. `dlss5-autopilot-linux` finds Steam, Heroic and Lutris games and installs the renodx route or the feeder's helper mode. The helper mode needs DLSS5-Feeder PR #162, which is not in a feeder release; until it is, that route draws nothing. |
| Steam Deck by streaming | A side path, experimental: the game runs on a PC with DLSS 5 and streams to the Deck through [Sunshine](https://github.com/LizardByte/Sunshine) or [Apollo](https://github.com/ClassicOldSong/Apollo) and [Moonlight](https://github.com/moonlight-stream/moonlight-qt). The **deck** page adds the game to Sunshine's list. |

## In the game

The keys below are the defaults. A keyboard without an Insert or a Home key
has no way into the overlay at all, so the **overlay key** setting in a
game's settings rebinds both ReShade's and OptiScaler's, and every instruction
the tool prints then names the key that was chosen. Pause and Scroll Lock
are there for a board with no navigation cluster at all.

| Route | Keys |
|---|---|
| optiscaler | **Insert** opens the overlay; neural rendering is already on |
| native · bridge | **Home** → DLSS 5 tab → neural rendering on (F5 toggles it in add-on 4.6+); keep the game's DLSS on |
| neural-upstream | **Home** → NR Pre-Upscale tab; keep the game's DLSS on; with DLSS Frame Generation set the cadence to Quality |
| feeder | **Home** → tick `LUMENITE: Kernel 2.0` (or VORT) and `DLSS 5 Feed`, provider above the feed (with built-in motion vectors, `DLSS 5 Feed` alone) → DLSS 5 panel → on. **Alt+C** opens the feeder's own menu (feeder 2.0.0 and newer). 32-bit games and the helper mode: the panel is a separate helper window beside the game |
| renodx-dlss | **Home** → RenoDX DLSS tab; already on |
| remix | **Alt+X** → Developer Settings → Post-Processing → Enable Neural Uplift |
| standalone-dlssnr | **F10** compares |
| gitc-uplift | **Home** → GITC Uplift tab → tick **Enable**; the card at the top says whether it runs |
| foveated | keep the game's DLSS on; **F8** opens its menu, which saves its own settings; **Alt+Shift+>** switches its NR |
| amd | OptiScaler plugin: turn DLSS, FSR or XeSS on in the game, **End** opens NR Control. ReShade: **Home** → Add-ons → DLSSNR-AMD |

Everywhere: MSAA/SSAA off. Set resolution and display mode **before**
turning neural rendering on - the feature is built for one back-buffer
size, and a rebuild mid-session is where crashes live. Prefer borderless
over exclusive fullscreen for the same reason. *"No .fx files found"* in
ReShade's overlay is normal on the add-on routes; the add-on tab is what
matters.

## Settings worth knowing

- **work area** (the slider; on the optiscaler route its ini and log call
  the same dial model resolution): 75 % is about half the cost of 100 %,
  50 % a quarter. The frame keeps full detail; only the model's
  contribution is computed small.
- **nvngx_dlssnr** (the neural runtime): on NVIDIA cards auto installs 310.8.
  310.9.16 adds a smaller model and uses it by default. On an RTX 4060 Ti at 2560x1440 it took
  about a third less GPU time than 310.8, measured offline on one picture, not
  in a game. `310.9.16` has code for RTX 20 to 50; `310.9.16-nvidia` is
  NVIDIA's own file and runs on RTX 50 only. The picture differs slightly;
  on the optiscaler route the model preset *Original* brings the 310.8 model
  back. Leave 32-bit games on auto: crashes at the first neural frame have
  been reported there.
- **feeder build**: newest release, newest pre-release, or any exact release when
  the newest breaks a game. Builds before 0.8 pair with add-on 4.55 and the
  tool pins it. OpenGL games are pinned to 4.60 (4.70 stalls on GL).
- **motion vectors** (feeder): LumeniteFX Kernel by default; **VORT
  Motion** (optical flow) on OpenGL, where LumeniteFX reads nothing - the
  tool installs whichever is chosen and puts it above the feed. **Built in**
  (feeder 2.0.0 and newer, not on Direct3D 10 or Vulkan) uses the estimator
  inside `DLSS5_Feed.fx`: nothing to download, no second technique.
- **run DLSS in a helper process** (feeder, 64-bit games, feeder 1.18.0 and
  newer): DLSS runs in `host64\dlss5-feed-host64.exe` instead of the game's
  own process, for a game whose process cannot start it. The work area is
  100 % there.
- **profile**: save the dials under a name; Quality / Balanced /
  Performance are built in.
- **frame cap** (optiscaler): holds the game at 30 to 240 fps through
  OptiScaler's `FramerateLimit`; off by default.
- **protect highlights** (feeder, bridge; the **look** group): a shader
  after the neural pass that keeps bright skies, lamps and fire from being
  flattened, with **how much** and **from brightness**.
- **in-game probe**: on by default on every ReShade route; the **DLSS 5
  Autopilot** tab in ReShade's overlay and the benchmark need it.
- **launch arguments**: added whenever the tool starts the game; **add to
  Steam**, **copy command line** and **copy for Playnite** carry them to a
  launcher.
- **read the library when the tool opens** (the library's **view** menu): off means no scan at all -
  *rescan* and *add a game* still work. The scan never walks a whole
  disk (launcher registries, `XboxGames`, folders named Games and the
  like, emulator locations) and skips removable drives. What it finds is
  kept in `%LOCALAPPDATA%\dlss5-autopilot\library.json`, so later launches
  show the list at once; a game that has changed on disk since is read
  again. **rescan** asks the launchers what is installed and reads only the
  games it has not seen; **full rescan** walks everything, emulators
  included.
- **sidebar pages** (the library's **view** menu): video, remix and vr
  can come off the sidebar and go back on; a right-click on one of them in
  the sidebar hides it too.
- **aim for _ fps** (optiscaler, and the feeder's 64-bit D3D11 path - the
  same places the work-area slider applies): put in the frame rate you want
  and the tool works out the work area to reach it, from what the last runs
  of that game actually measured. It says how confident it is and never
  applies anything on its own.
- **What the work area costs.** After each session on those same two
  routes, whether or not a target is set:

  ```
  === what the work area costs here ===
  > in this game, on this card:
  >    50%     1.8 ms of model
  >    75%     4.0 ms of model
  >   100%     7.2 ms of model   (this session)
  > this route writes down what the model cost but not your frame rate, so there is no fps here - only the cost of the dial itself.
  ```

  Frame time splits into a part the dial does not touch and a part that
  grows with the area. On the OptiScaler route the model's own cost is in
  its log, so one session is enough - with no fps column. On the feeder
  route it takes two sessions at work areas at least five points apart,
  and each row then gains the frame rate it implies. On the feeder the
  milliseconds are everything that grows with the work area - the model
  and the feed together - because that route logs no model cost of its
  own.
- **overlay key**: ReShade opens its panel on Home and OptiScaler on
  Insert. A keyboard with neither can bind another key here, once, for
  every game - Home, Insert, End, Delete, Page Up, Page Down, Backspace,
  F9 to F12, Pause or Scroll Lock. On the standalone route, F10 is the
  add-on's own before/after key, so picking F10 there gives one key two
  jobs and the tool says so.
- **nvngx_dlss** and **ray reconstruction**: the game's own DLSS runtimes,
  replaceable with newer builds - see [Keeping a game's DLSS up to
  date](#keeping-a-games-dlss-up-to-date).
- **what will happen?** lists what an install would write, back up and remove,
  without writing anything.
- **before / after** puts the last two ReShade screenshots side by side.
- **check versions**: games you set up earlier are checked against what
  their publishers offer now - DLSS, ReShade, the neural-rendering runtime,
  OptiScaler - and the game is marked **update** with how many of its parts
  need installing again.
- The tool updates itself: a new release downloads in the background, its
  SHA-256 is checked against the `SHA256SUMS.txt` GitHub published, and the
  window offers a one-click restart. `"auto_update": false` in
  `%LOCALAPPDATA%\dlss5-autopilot\settings.json` keeps it manual.

## Video, YouTube, webcam

The feed does not care what draws the frame. The **video** page
(on the left bar) fetches a portable MPC-HC into a folder of your choice, sets its renderer
to D3D11 and installs DLSS 5 into it like a game. Open a file, paste a
YouTube link (played live via yt-dlp, or downloaded first), render a clip
through DLSS 5 offline with **pick a video and render it**, or point a webcam at it.
**F6** toggles the effect while playing. Neural rendering redraws the whole
window, menus included; expect text to look hand-drawn.

**Anything on your screen.** The **screen** row captures part of the
desktop (Desktop Duplication on the GPU, NVENC, 30 fps) and plays it
through DLSS 5 about half a second behind: a browser playing YouTube or
Twitch, an emulator, a video call, a game with anti-cheat. Two methods:
**screen** - with one monitor the left 62 % of the screen is captured and
the player is parked on the right, on top; with two monitors the whole
screen is captured and the player goes to the other one. **window** - one
window from the list is captured on its own, wherever it is and whatever
covers it, so the player can go fullscreen over it. Nothing is injected
into the source; the delay makes this for watching, not for playing.

**DLSS 5 on any window** (experimental) lays a click-through copy over a
window or a whole monitor, with the feeder route installed into the
mirror's own folder, never into a game. It shares the graphics card with
what it shows, so it is refused while a game is running - a game gets its
own install instead. `Ctrl+Alt+Shift+M` closes it; on the command line,
`--mirror "window title"` or `--mirror "screen 1"`.

## RTX Remix

A Remix mod rebuilds an old DirectX 8/9 game with path tracing. Once one is
installed its runtime sits in a `.trex` folder beside the game; press
**rescan**, the game appears with *remix* chosen, and **install** does three
things: the matching `nvngx_dlssnr.dll` into `.trex`, one line in
`rtx.conf`, and - only if you turn on **swap the Remix runtime** - a
DLSS 5-capable community runtime in place of one that has no neural pass
(original backed up; experimental, it can undo a mod's own fixes).

The **remix** page on the left bar names the games in your library that
have a mod, and lists every project the tool knows about;
for the two that publish a complete install as a plain zip on their own
releases page - **GTA IV** and **NFS Underground 2** - the list offers
**download & install** when the game is in your library. Nothing is
mirrored; every
other project is a link.

<details>
<summary>Known Remix projects</summary>

| Game | Mod |
|---|---|
| Portal with RTX · Portal: Prelude RTX · Half-Life 2 RTX | official, already Remix |
| Grand Theft Auto IV | [xoxor4d/gta4-rtx](https://github.com/xoxor4d/gta4-rtx) - the mod this route is tested against |
| Need for Speed: Underground 2 | [Ekozmaster/NFSU2-RTX-Remix](https://github.com/Ekozmaster/NFSU2-RTX-Remix) |
| Garry's Mod | [Xenthio/garrys-mod-rtx-remixed](https://github.com/Xenthio/garrys-mod-rtx-remixed) |
| Deus Ex | [onnoj/DeusExEchelonRenderer](https://github.com/onnoj/DeusExEchelonRenderer) |
| Thief Gold | [Night1099/thief-gold-rtx-remix](https://github.com/Night1099/thief-gold-rtx-remix) |
| Morrowind | [BrunchyChineapple/Morrowind-RTX-Remix-source](https://github.com/BrunchyChineapple/Morrowind-RTX-Remix-source) |
| Vampire: Bloodlines | [CattoSalad/VTMB-RTX-Remix](https://github.com/CattoSalad/VTMB-RTX-Remix) |
| Prince of Persia: Sands of Time | [kaminoer/pop-sot-rtx](https://github.com/kaminoer/pop-sot-rtx) |
| Saints Row 2 · Saints Row: The Third | [BRAGme/sr2-rtx-remix-proxy](https://github.com/BRAGme/sr2-rtx-remix-proxy) · [PurrsianMilkman](https://github.com/PurrsianMilkman/Saints-Row-The-Third-RTX-REMIX-compatibility-mod) |
| Red Faction · Total Overdose · Assassin's Creed II | [BRAGme/RedFaction-RTX](https://github.com/BRAGme/RedFaction-RTX) · [Utkar5hM](https://github.com/Utkar5hM/TotalOverDoseRTXRemix) · [Kamzik123/ac2-rtx](https://github.com/Kamzik123/ac2-rtx) |
| Populous: The Beginning · Silent Storm · Dungeon Keeper 2 | [xmarre](https://github.com/xmarre/Populous-3-RTX-Remix) · [WormSlayer](https://github.com/WormSlayer/silent-storm-rtx) · [mencelot](https://github.com/mencelot/dk2-dxwrapper-with-path-tracing-support) |
| GTA: Vice City · Cry of Fear · Chess Titans | [GmanRO](https://github.com/GmanRO/GTA-VICE-CITY-RTX-REMIX-.ASI-compiled-within-linux-) · [michaelabilliot](https://github.com/michaelabilliot/CryofFear_RTX-REMIX) · [Kamilkampfwagen-II](https://github.com/Kamilkampfwagen-II/Chess-Titans-RTX) |

More on [ModDB](https://www.moddb.com/rtx). A mod existing is not the same
as it running well.
</details>

## VR

A VR game on OpenXR draws the headset's two eye images through the OpenXR
runtime; the window on your desktop is only a mirror of it. A proxy DLL or
the Vulkan layer reaches that mirror, so the headset sees nothing. ReShade's
**OpenXR layer** is the one that reaches what the eyes get, and the **vr**
page in the window is where that lives:

- whether a layer is registered for your user, and whether it is ours or
  ReShade's own installer's;
- which games in your library carry `openxr_loader.dll`, the only evidence
  read from disk that a game goes through OpenXR at all;
- the button that takes our registration out again.

Installing it is part of a game's install: tick **VR headset (OpenXR layer)**
in a 64-bit game's settings. The registration is per user, not per game.
Games that only offer OpenVR/SteamVR are not reached by this layer.
**headset mode (no proxy DLL)** (experimental) puts ReShade in through
that layer alone, with no DLL beside the game's exe - the window on the
monitor then gets no ReShade. The **vr** page also lists
CheekyFoveatedDLSS's OpenXR layers when they are registered.

In a headset the layer loads and ReShade sees the game's OpenXR swapchain
(#90, Quest 3). The DLSS 5 pass of the ReShade routes does not run on that
image: the feeder, the standalone add-on and GITC-Uplift have no OpenXR
code, and in #90 the feed stopped after starting. The box puts ReShade into
the headset image, not DLSS 5.

The **foveated** route is the other way in: CheekyFoveatedDLSS runs its own
NR pass and, according to its author, works in OpenXR, OpenVR and Oculus
sessions. For OpenXR it needs its own installer (`CheekyOpenXRSetup.exe`
from its release), which this tool does not run. A result shared from a
headset goes into the shared results like any other.
[The whole of it, in detail](docs/vr.md)

## When it does not work

**did it work?** reads `ReShade.log`, `dlss5-feed.log`, `OptiScaler.log`,
`dlss5-bridge.log`, the DXVK and Remix logs, what the game had loaded while the tool watched it
run, and - when the game left no log at all - Windows' own Application Error
record, and names the cause. The watcher reads the same logs, and Windows'
crash record, when a game closes.

<details>
<summary>The game closes a second after starting, no message</summary>

Some games quit the moment ReShade hooks Direct3D (Metal Gear Solid V is
the known one). The tool runs those through **DXVK**: the game renders on
Vulkan and ReShade loads as a Vulkan layer outside it. Any D3D11 game can
take that path with **run through DXVK (Vulkan)** in its settings or `--dxvk`; DirectX 9
always does. Use borderless there - alt-tab in exclusive fullscreen
re-creates the swap chain, and the second feature creation crashes.
</details>

<details>
<summary>The desktop mirror changes, the VR headset does not</summary>

A VR game that runs on OpenXR draws the headset's image through it; the
desktop window is a mirror of it, and that is where a proxy DLL or the
Vulkan layer puts ReShade. **VR headset (OpenXR layer)** in the game's
settings (or `--vr`) registers ReShade's OpenXR layer as well, which
hooks the image the headset shows. ReShade loads there; the DLSS 5 pass
of the ReShade routes does not run on the headset image (#90), so the
headset keeps the game's own picture. Games on OpenVR/SteamVR are not
reached by it. The foveated route (CheekyFoveatedDLSS) runs its own NR pass
in a headset; see [VR](#vr). It is global for the user, like the Vulkan layer, and the
last VR uninstall removes it.
</details>

<details>
<summary>Laptops: the game has to draw on the NVIDIA card</summary>

On a machine with an NVIDIA card and a second GPU - a laptop, or a desktop
with the processor's graphics switched on - Windows picks the GPU per
program, and DLSS 5 only exists on the NVIDIA one. The install sets Windows'
graphics setting (Settings > System > Display > Graphics) to High performance for the
game and, on feeder installs that use it (32-bit games, the helper mode), for the helper in `host64`. A choice
already made there is left alone, and uninstall takes the setting back out
while it still says High performance. Turning **use the NVIDIA card (Windows
setting)** off in the game's settings, or `--no-gpu-pref`, skips it, and
an install with it off takes back out a setting an earlier install made.
</details>

<details>
<summary>Driver 616.64 or newer: everything loads, nothing changes</summary>

NVIDIA's DLSS 5 launch drivers route the neural feature into the runtime
itself, and the `renodx-dlss5` 4.6/4.7 add-on faults on every evaluate
there (measured by the feeder's author: 4.7 passes 0/300, 4.55 passes
300/300). With the add-on dropdown on *auto* the tool installs 4.55 on
these drivers; a build picked from the list is used as picked. That is a
way round it and not a fix - some games fault on 4.55 too.

For a 64-bit D3D11 or D3D12 game, the **standalone** route is worth trying
before the driver: it runs its own feed and does not load `renodx-dlss5`.
It is experimental; the compatibility list is where the evidence for it
builds up. The bridge
route works around the fault in memory (dlss5-bridge 1.4.9). Rolling the
driver back to 616.56 is the surer test, and 616.56 works with every build.
On these drivers `Failed to find NVSDK_NGX_..._EvaluateFeature` in
ReShade.log does not mean the driver is too old - updating is not the
answer there.
</details>

<details>
<summary>Everything says it works and the picture never changes</summary>

A bordered window makes the swap chain the client area - 1920x1071 instead
of 1920x1080 - and the neural result never lands on screen while every log
reports success. Use borderless or true fullscreen at the display's own
resolution, then press F6. Seen on 32-bit DirectX 9 games.
</details>

<details>
<summary>"ReShade Vulkan layer is not registered"</summary>

DirectX 9 and Vulkan games reach ReShade as a Vulkan *layer* - a registry
entry, not a file. A 32-bit game needs the 32-bit layer; ReShade's own
installer registers only the 64-bit one. Install again: the tool adds the
missing one and says so in the log.
</details>

<details>
<summary>It worked, then stopped after a display change</summary>

The contract is built on ReShade's depth buffer, matched against the back
buffer. Borderless vs fullscreen, Windows scaling or a render scale below
100 % can leave none selected. ReShade → Add-ons → depth buffer list: one
entry must be selected; if none, turn off *Use aspect ratio heuristics*.
</details>

<details>
<summary>A Capcom RE Engine game crashes the instant ReShade loads</summary>

RE Engine rejects ReShade's add-on support on several titles, worst with
Denuvo (Resident Evil Requiem). The tool detects the engine and installs
**REFramework** first, which loads before the engine's own checks. Not
guaranteed on every title or update.
</details>

<details>
<summary>Antivirus quarantined a file</summary>

`renodx-dlss5.addon64`, `nvngx_dlssnr.dll` and OptiScaler are unsigned,
new, uncommon and hook graphics APIs - everything heuristics look for. The
tool notices the missing file and names it; restore it and exclude the
game folder. A download that dies with `SSL: DECRYPTION_FAILED` is an
antivirus or VPN inside the HTTPS connection; turn that off for the tool.
</details>

<details>
<summary>The tool does not list my game</summary>

Not every launcher is in the registry, and an executable locked at scan
time (antivirus, an updater, OneDrive placeholders) cannot be read.
**open the log file** (the **help** menu) shows what each store returned;
**add a game** (beside **scan**) always works. Xbox/Game Pass: some games protect only the executable and let files
beside it be written. For those, choose **architecture** in the game's
settings and check **graphics api** there (both are remembered for that
folder). Where Windows refuses writes into the folder itself, only games
whose publisher allows modding have *Enable mods* (or *Manage > Files >
Browse*) in the Xbox app - turn it on and press **rescan**. Without it the
folder cannot be changed, and the Steam version of the game can be set up.
</details>

<details>
<summary>Reading the logs yourself</summary>

| Line | Meaning |
|---|---|
| `feature ready … DLAA` | the contract was established |
| `frame N delivered` | frames are being processed |
| `MV probe … N% non-zero` | should not be 0 % while moving |
| `CreateFeature raised exception 0xC0000005` | add-on / feeder version mismatch, or a runtime that does not match the card |
</details>

Bugs: **report a bug** (on a game's result, or in the **help** menu) asks two questions - did the game start,
and what happened - and then opens a GitHub issue already filled in with
version, card, driver, game, route, the last diagnosis, the log tails and,
when Windows recorded one, the faulting module of the crash. The whole
report is saved to a file and put on the clipboard first; when it is too long
for a link, the page holds its start and the window says how to paste the whole.
**copy report** and **save zip** (the report with its logs) stay on the
result. Nothing is sent by itself - you see it in the browser and decide.

**share the result** does the same for the compatibility list: the game's
name and executable, the route and build, the graphics API, whether the game ships DLSS, FSR or XeSS, the card and
driver, this tool's version, whether it worked, the one-line verdict the
diagnosis reached, and - where the session was measured - the work area it
ran at, the milliseconds a frame spent on what grows with that area, and
the frame rate. On OptiScaler that is the model's own cost; on the feeder
it is the model and the feed together. It also carries the settings the
game was installed with (passes, style, preset, motion vectors, work area,
the dlssnr build, the OptiScaler build, frame generation on/off) and, after
a benchmark, its two frame rates with the size and length it ran at. No
paths, no user name, nothing else. Where the logs cannot show whether
DLSS 5 ran - a route that logs no frames - your answer in the probe's tab
is used, or it asks you, and the result says the answer was yours. Those results
are added up into one file the tool reads before an install; once a game has
five results, the next person with it is told which route worked most often,
and whether the one they picked did worse. The issue is closed as soon as it
is read - it is a record, not a bug report - and still counts.

Every shared result, by game, card, driver and build:
[the compatibility list](https://kizzuwatnaa.github.io/DLSS5-Autopilot/) (also in the tool's **help** menu),
with [a page per game](https://kizzuwatnaa.github.io/DLSS5-Autopilot/games/).
Logs from a game you did not set up with this tool, or from another PC:
[the log doctor](https://kizzuwatnaa.github.io/DLSS5-Autopilot/doctor/) (also in the **help** menu).

## Command line

```
dlss5-autopilot.exe "D:\Games\Game"                 install
dlss5-autopilot.exe "D:\Games\Game" --check         detect only, write nothing
dlss5-autopilot.exe "D:\Games\Game" --remove        uninstall
dlss5-autopilot.exe "D:\Games\Game" --route feeder  native, upstream, optiscaler, renodx, bridge, feeder, standalone, uplift, remix, amd, foveated
dlss5-autopilot.exe "D:\Games\Game" --route remix --remix-swap   replace a Remix runtime that has no neural pass
dlss5-autopilot.exe "D:\Games\Game" --dxvk          run the game on Vulkan through DXVK (--no-dxvk turns the automatic choice off)
dlss5-autopilot.exe "D:\Games\Game" --vr            register ReShade's OpenXR layer as well (VR, OpenXR games; experimental)
dlss5-autopilot.exe "D:\Games\Game" --no-gpu-pref   leave Windows' graphics setting alone (two-GPU machines)
dlss5-autopilot.exe "D:\Games\Game" --route optiscaler --opti-build y4my4my4m   another OptiScaler build than Dagherbou's
dlss5-autopilot.exe "D:\Games\Game" --route optiscaler --opti-build wilsjo2     ...the neural pass before the upscaler, 1-3 passes
dlss5-autopilot.exe "D:\Games\Game" --route optiscaler --opti-build wilsjo2-mfg   ...the same with RTX 40 multi-frame generation (RTX 40 only)
dlss5-autopilot.exe "D:\Games\Game" --route optiscaler --opti-build janblade     ...Janblade's fork of wilsjo2's, the same placement
dlss5-autopilot.exe "D:\Games\Game" --route optiscaler --opti-build jlrouzies    ...jlrouzies' fork of wilsjo2's, settings applied while the game runs
dlss5-autopilot.exe "D:\Games\Game" --route feeder --feed-helper                 DLSS in the feeder's helper process (64-bit games)
dlss5-autopilot.exe "D:\Games\Game" --route optiscaler --own-fg "D:\Downloads\version.dll"   your dlssg_for_sm86 / DLSS Enabler files, D3D12 (after the first time its name: sm86, sm86-winmm, enabler...; experimental)
dlss5-autopilot.exe --video ["D:\DLSS5 Player"]     set up the video player
dlss5-autopilot.exe --clip "D:\Games\Game\game.exe" [--seconds 20]   record a before/after clip of the running game
dlss5-autopilot.exe --mirror "window title" | "screen 1"           DLSS 5 over another window or a monitor (experimental; --remove takes it out)
dlss5-autopilot-linux deck install <game> [--scale 20] [--interleave 2] [--fg on|off]   Steam Deck route (experimental)
```

## Is it safe

- **Every release is built by GitHub, not uploaded by a person.** A version
  tag runs [`release.yml`](.github/workflows/release.yml) on GitHub's
  runner, which builds the exe from the commit you can read, writes
  `SHA256SUMS.txt` and attaches a signed provenance attestation.
  `certutil -hashfile dlss5-autopilot.exe SHA256` against the release page;
  `gh attestation verify dlss5-autopilot.exe --repo Kizzuwatnaa/DLSS5-Autopilot`.
- **Or skip the exe.** The release's `dlss5-autopilot.exe` is the Rust
  program in `rust/`, built with cargo from the committed `Cargo.lock`.
  The Python source of the same version also runs as it is:
  standard library and tkinter only, no PyPI packages (the share card alone
  needs Pillow). `git clone` and `python dlss5_autopilot.py`.
- It writes only into the game folders you install into or update DLSS in
  (plus, for Vulkan games, one per-user registry value it announces first
  and removes with the last Vulkan game; run as administrator it also
  registers a copy of that layer for all users, under Program Files, and
  only the tool run as administrator takes that one off again; when you
  ask for them, screenshots, clips and share cards in
  `Pictures\DLSS5-Autopilot` / `Videos\DLSS5-Autopilot`, a Steam shortcut
  with a backup of the list, and a Sunshine or Apollo app entry), keeps its
  cache, its log, its
  settings, the scanned library, cover pictures, the dlss page's last read
  and `sightings.json` - the path of the executable that ran and the DLLs it
  had loaded, for a game it installed into - in
  `%LOCALAPPDATA%\dlss5-autopilot`, never asks for administrator rights
  (running it that way helps a Vulkan or DXVK game that itself runs as
  administrator; it also lets the tool install into a folder only an
  administrator can write to, but ReShade inside a game started normally
  cannot write its log or settings there either),
  and has no telemetry and no account. The one thing it can send is a
  game's name to Steam's store search to find a cover, and only after you
  said yes to that (see Network access).
- **Network access**, and nothing else: `reshade.me`,
  `raw.githubusercontent.com`, `api.github.com`, `github.com`,
  `objects.githubusercontent.com`, `codeload.github.com`. Download URLs and
  version pins are in [`core/sources.py`](core/sources.py)
  ([`rust/crates/net/src/sources.rs`](rust/crates/net/src/sources.rs) in the
  exe); the video
  player's, the update check's and the shared-results list's are in
  `core/video.py`, `core/update.py` and `core/community.py`. Covers for games
  outside Steam come from Epic's image servers (the https address Epic's own
  catalog cache names for the game, usually `cdn1.epicgames.com`) and from `store.steampowered.com`,
  `api.steampowered.com`, `shared.fastly.steamstatic.com` and
  `cdn.cloudflare.steamstatic.com` (every other store): the store search
  sends the game's name, the other requests an app number or an image
  address. The URLs are in [`core/covers.py`](core/covers.py). None of it
  happens until you answer yes to the question the library asks the first
  time a game has no cover; **view** → *look up covers online* switches it
  off again, and the icon is shown instead.
- **Antivirus warnings.** Defender's cloud heuristics (`Wacatac.B!ml`,
  `Ulthar.A!ml` - the `!ml` is a confidence score, not a match) can delete
  a new release in its first hours, before enough PCs have run it;
  the same file is left alone a day later. Every release is submitted to
  Microsoft as a false positive when it is published; if it happens to
  you, Windows Security → Protection history → Restore → Allow, or run
  from source. SmartScreen's *Windows protected your PC* is the missing
  paid certificate, not the file: More info → Run anyway. Report false
  positives: <https://www.microsoft.com/en-us/wdsi/filesubmission>.

## Code signing policy

Free code signing provided by [SignPath.io](https://signpath.io), certificate
by [SignPath Foundation](https://signpath.org). Signing happens inside the
GitHub Actions release workflow, on GitHub-hosted runners; SignPath verifies
that a build came out of that workflow before it signs it, so a signed
`dlss5-autopilot.exe` is exactly what the tagged commit builds.

- **Team roles.** Author, reviewer and approver: [Kizzuwatnaa](https://github.com/Kizzuwatnaa)
  (project owner). Changes proposed by others are reviewed by the owner
  before they are merged; only the owner approves a signing request.
- **Privacy policy.** This program will not transfer any information to
  other networked systems unless specifically requested by the user. It
  downloads the components it installs from the publishers listed under
  [Network access](#is-it-safe). No telemetry, no account. Covers are
  looked up online only after the person answers yes to the library's
  question (and while *look up covers online* in its **view** menu stays
  on); then the name of a game with no Steam, Epic or Xbox art is sent to
  Steam's store search. The components it installs are third-party software with
  their own terms, linked below.

## Credits and licensing

This tool is a downloader and configurator. Each component stays under its
own licence, fetched from its own publisher. Its own parts - the probe
add-on, the highlight shader and the window mirror - are built from this
repository; the Steam Deck NR runtime is TheAutomatic's DLSSNR-AMD,
packaged with its LICENSE, NOTICE and CREDITS.

| Component | Project | Licence |
|---|---|---|
| ReShade, shader headers | [crosire/reshade](https://github.com/crosire/reshade) · [reshade-shaders](https://github.com/crosire/reshade-shaders) | BSD-3-Clause · per file |
| DLSS5-Feeder | [jlrouzies-fr/DLSS5-Feeder](https://github.com/jlrouzies-fr/DLSS5-Feeder) | see repository |
| dlss5-bridge | [NIGos/dlss5-bridge](https://github.com/NIGos/dlss5-bridge) | MIT |
| neural-upstream | [matiasLombo/neural-upstream](https://github.com/matiasLombo/neural-upstream) | MIT |
| standalone-dlssnr | [kibblerz/DLSS5-Reshade-AIO](https://github.com/kibblerz/DLSS5-Reshade-AIO) | Apache-2.0 |
| GITC-Uplift | [ghostinthecamera/GITC-Uplift](https://github.com/ghostinthecamera/GITC-Uplift) | MIT |
| DLSSNR-AMD | [TheAutomatic/DLSSNR-AMD](https://github.com/TheAutomatic/DLSSNR-AMD) (downloaded from its releases, never mirrored) | PolyForm Noncommercial 1.0.0 |
| Steam Deck NR runtime (Linux, deck route only) | TheAutomatic's [DLSSNR-AMD](https://github.com/TheAutomatic/DLSSNR-AMD), branch `dlssnr_rdna2_port_evaluation`: the RDNA 2 port by Haoz, based on work by [Matheus Ferreira de Souza](https://github.com/MatheusFerreiraS); DLSSNR-AMD builds on [mochizuki0323's DLSSNR-AMD](https://gitlab.com/mochizuki0323/DLSSNR-AMD) (MIT). Packaged with this project's patch (`deck-nr/`) as `dlss5-deck-nr-runtime-<version>.zip` | PolyForm Noncommercial 1.0.0 |
| OptiScaler (Steam Deck route) | [optiscaler/OptiScaler](https://github.com/optiscaler/OptiScaler) 0.9.5 | GPL-3.0 |
| lsfg-vk, decky-lsfg-vk (Steam Deck route; detected, never downloaded) | PancakeTAS' [lsfg-vk](https://github.com/PancakeTAS/lsfg-vk) · [xXJSONDeruloXx/decky-lsfg-vk](https://github.com/xXJSONDeruloXx/decky-lsfg-vk) | CC BY-NC-ND 4.0 · BSD-3-Clause |
| CheekyFoveatedDLSS (the foveated route; also recognised in a game folder) | [ClarkCheekyKent/CheekyFoveatedDLSS](https://github.com/ClarkCheekyKent/CheekyFoveatedDLSS) (v0.7.0, downloaded from its releases and checked against its SHA-256, never mirrored; its `licenses/` folder is installed with it) | GPL-3.0 |
| Parts compiled into the dlss5-probe add-on | ReShade add-on headers ([crosire/reshade](https://github.com/crosire/reshade)) · [Dear ImGui](https://github.com/ocornut/imgui) · [stb_image_write](https://github.com/nothings/stb) | BSD-3-Clause · MIT · public domain / MIT |
| OptiScaler DLSS-NR fork | [Dagherbou/OptiScaler_DLSSNR](https://github.com/Dagherbou/OptiScaler_DLSSNR) | GPL-3.0 |
| OptiScaler fork, multi-frame generation | [y4my4my4m/OptiScaler_DLSSNR_Multipass_MFG](https://github.com/y4my4my4m/OptiScaler_DLSSNR_Multipass_MFG) | GPL-3.0 |
| OptiScaler fork, neural pass before the upscaler | [wilsjo2/OptiScaler-DLSSNR-PreSR-Multipass](https://github.com/wilsjo2/OptiScaler-DLSSNR-PreSR-Multipass) | GPL-3.0 |
| OptiScaler fork of wilsjo2's fork | [Janblade/OptiScaler-F5-DLSSNR-Multipass](https://github.com/Janblade/OptiScaler-F5-DLSSNR-Multipass) | GPL-3.0 |
| OptiScaler fork of wilsjo2's fork, live settings | [jlrouzies-fr/OptiScaler-DLSSNR-PreSR-Multipass](https://github.com/jlrouzies-fr/OptiScaler-DLSSNR-PreSR-Multipass) | GPL-3.0 |
| LumeniteFX · VORT shaders | [umar-afzaal/LumeniteFX](https://github.com/umar-afzaal/LumeniteFX) · [vortigern11/vort_Shaders](https://github.com/vortigern11/vort_Shaders) | AGNYA · MIT |
| DXVK | [doitsujin/dxvk](https://github.com/doitsujin/dxvk) | zlib/libpng |
| REFramework (RE Engine games only) | [praydog/REFramework-nightly](https://github.com/praydog/REFramework-nightly) | MIT |
| Remix runtime with DLSS 5 (swap option only) | [lunks/dxvk-remix-plus-dlssnr](https://github.com/lunks/dxvk-remix-plus-dlssnr) | see repository |
| RTX40MFG-Unlock, Ultimate ASI Loader (multi-frame generation option only) | [dashdogy/RTX40MFG-Unlock](https://github.com/dashdogy/RTX40MFG-Unlock) · [ThirteenAG/Ultimate-ASI-Loader](https://github.com/ThirteenAG/Ultimate-ASI-Loader) | MIT · MIT |
| MPC-HC, yt-dlp, ffmpeg (video only) | their own releases | GPL / Unlicense / GPL |
| Sunshine, Apollo, Moonlight (streaming to a Deck; detected, never downloaded) | [LizardByte/Sunshine](https://github.com/LizardByte/Sunshine) · [ClassicOldSong/Apollo](https://github.com/ClassicOldSong/Apollo) · [moonlight-stream](https://github.com/moonlight-stream/moonlight-qt) | GPL-3.0 · GPL-3.0 · GPL-3.0 |
| video2dlssnr (rendering a video file, video only) | [DaniilSokolyuk/video2dlssnr](https://github.com/DaniilSokolyuk/video2dlssnr) | MIT |
| RenoDX DLSS 5 add-ons (Krish, ShortFuse - [renodx](https://github.com/clshortfuse/renodx)) | community mirror [RankFTW/rhi-repo](https://github.com/RankFTW/rhi-repo) | **proprietary, no public licence** |
| NVIDIA DLSS runtimes (super resolution, ray reconstruction, frame generation) | [NVIDIA/DLSS](https://github.com/NVIDIA/DLSS) | NVIDIA DLSS SDK licence |
| NVIDIA NGX neural-rendering runtime | community mirror [RankFTW/rhi-repo](https://github.com/RankFTW/rhi-repo) | **proprietary, no public licence** |

The DLSS 5 add-ons and the neural-rendering runtime are closed-source with
no published licence. They are not in this repository, not in the release
archive, and not redistributed here; the tool downloads them from a public
community mirror exactly as a person would by hand. If you are not
comfortable with that, do not use this tool. The three NVIDIA runtimes are
taken from NVIDIA's own repository under NVIDIA's SDK licence; the mirror's
builds of the same three stay in the list behind them, so a build picked by
hand can still come from the mirror. Remix mods are never mirrored.
Nothing here is affiliated with or endorsed by NVIDIA, ReShade, RenoDX,
OptiScaler, RTX Remix or any project above. The installer's own code is
MIT - see [LICENSE](LICENSE); what that does and does not cover is in
[NOTICE](NOTICE). Rights holders: open an issue and it will be
addressed.

Thanks to [perseval-BLR/dlss5-classic-games](https://github.com/perseval-BLR/dlss5-classic-games)
for the OpenGL findings.

<details>
<summary>Building, tests, layout</summary>

```
build.bat                      needs Python 3.10+ and pyinstaller; the release build is GitHub's
cd rust && cargo build --release   the Rust program (dlss5-autopilot.exe); the release build is GitHub's
python test_all.py             the whole suite
python test_install.py         end-to-end install + uninstall in temp folders
python test_clean_machine.py   empty cache, no local files
```

```
dlss5_autopilot.py    entry point (GUI + CLI)
core/games.py         library scanning     core/emulators.py   emulator profiles
core/library.py       the library, kept between launches
core/pe.py            PE parsing, API detection, exe ranking
core/gpu.py           card, driver, CUDA architecture, build tiers
core/dlss.py          which route fits the game and the card
core/sources.py       every download URL and version pin
core/net.py           download, cache, extract
core/covers.py        covers for games outside Steam: Epic, Xbox, Steam's store
core/installer.py     install engine, route switching, uninstall
core/optiscaler.py    the OptiScaler route      core/remix*.py    the Remix route
core/vulkan.py        ReShade as a Vulkan layer  core/dxvk.py      D3D9/D3D11 -> Vulkan
core/refw.py          REFramework               core/anticheat.py anti-cheat markers
core/reshade_ini.py   ReShade.ini and presets    core/feedcfg.py   feeder / bridge cfg
core/diagnose/        logs -> verdict, bug-report body
core/wincrash.py      Windows' own Application Error record
core/autotune.py      the work area to reach a frame rate, from what it cost
core/community.py     what other people found in this game
core/autopilot.py     install, start the game, read what loaded, try the next
core/watch.py         which processes are up, and which DLLs are in them
core/lookout.py       the watcher: installed games starting and closing
core/verdicts.py      which answers another route could change
core/reportui.py      the two questions a bug report needs answered
core/components.py    are the installed parts still current?
core/update.py / selfupdate.py    update check, verified swap-in
core/video.py         MPC-HC, YouTube, offline processing, webcam
core/probe.py         what the in-game probe saw   probe/   the probe add-on (C++)
core/clip.py          the before/after clip        core/stream.py      Sunshine / Apollo app entries
core/amdnr.py         the amd route (DLSSNR-AMD)
core/benchmark.py     the 60 s on/off run          core/sharecard.py   the share card
core/setcode.py       D5- settings codes           core/drivernote.py  after a driver change
core/mirror.py        DLSS 5 on any window         mirror/  its helper (C++)
core/i18n.py, lang/   the window's languages
rust/                 the Rust program, crate by crate; crates/linux is the Linux command line
deck-nr/              how the Steam Deck NR runtime package is built
site/doctor/          the log doctor's page
core/ui/              interface: shell (window, log drawer, dialogs), kit
                      (controls), library, game page and settings, video,
                      remix, vr, deck and captures pages, the tray icon,
                      game art and colours

_tools/upstream_watch.py     what moved upstream, and what they say they fixed
_tools/replay_report.py      a bug report's own logs, through the diagnosis
_tools/gui_scale_check.py    the window measured at other display scalings
_tools/walkthrough.py        the window itself, driven through every route
_tools/detect_check.py       what every game in a library detects as
docs/releases/               the notes for every release, named after its tag
```
</details>
