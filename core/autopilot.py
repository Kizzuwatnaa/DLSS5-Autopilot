r"""Install, watch the game start, and try the next route when nothing loaded.

The tool has always stopped at the same place: it writes the files, says
what it wrote, and the person is on their own from there. Two classes of
report come straight out of that gap - "the install stopped part way" and
"nothing we wrote ever loaded" are 32 of the 87 reports in the corpus - and
both were answerable at the time, by the machine, in about a minute.

This is that minute. One pass is:

    install the route -> start the game (or ask, when this tool may not) ->
    wait for the process and let it settle -> read its module list

and the module list decides. Our dxgi.dll in the process means the chain is
in and the person can play; our dxgi.dll beside the game while System32's is
the one loaded means this route cannot work here, however many times it is
installed - so the next route is tried without anybody having to know that.

What it deliberately does NOT do:

  * decide whether the picture is better. That needs frames, a log and
    somebody looking at the screen; "did it work?" answers it afterwards.
  * start a game with anti-cheat, or a launcher executable. The first can
    read a started process as tampering, the second starts the wrong thing.
  * keep going forever. Three routes, then it stops and says so - a loop
    that reinstalls all night is not autopilot, it is a fault.

Nothing here writes into a game folder: the installs are `installer.install`
as the window runs it, and the watching is `watch`, which only reads.
"""
from __future__ import annotations

import os
import time
from dataclasses import dataclass, field, replace
from pathlib import Path

from . import anticheat, child, community, installer, log, pe, prefs, watch, wincrash
from . import probe as inprobe

# Three, and the first one is the route the tool recommended. A fourth try
# has never rescued a game in the corpus, and every attempt costs a download,
# an install and a launch of somebody's game.
MAX_ATTEMPTS = 3

# How long to wait for the game to appear before giving up on this pass.
# A cold start off a hard disk with a launcher in front of it is slow.
START_SECONDS = 300.0

# After the module list says ours is in, how long the in-game probe is
# given to say whether ReShade drew anything (it writes its heartbeat once
# a second from the first present). "Loaded" is not "drawing": a proxy can
# sit in the process while ReShade never presents a frame (#252's class).
PROBE_SECONDS = 20.0
# The probe's states that mean this route did not reach the picture.
NOT_DRAWING = ("no-frames", "frames-no-feed")
# The add-on writes its heartbeat the moment it loads, with presents 0, and
# the feeder's effects do not run while ReShade is still compiling them. A
# launcher, a splash screen, Denuvo or a first-launch compile all outlast
# PROBE_SECONDS, so a "not drawing" at the end of the window is pending, not
# missing. It decides only on evidence the game got there and still did not
# draw: "no-frames" from the game's own shutdown heartbeat (its pid), and
# "frames-no-feed" once the effects were loaded (techniques_total) and this
# many more frames went by with no feed.
DECISIVE_PRESENTS = 120

# And how long to wait for it to close again before the next route. The
# installer cannot replace a DLL the running game has mapped in, so this
# loop has to wait for the game it just started to go away.
CLOSE_SECONDS = 600.0


@dataclass
class Attempt:
    """One route, from install to what the process had loaded."""
    route: str
    installed: bool = False
    started: bool = False
    ours: list[str] = field(default_factory=list)
    missing: list[str] = field(default_factory=list)
    elsewhere: list[str] = field(default_factory=list)
    note: str = ""             # advice about the launch, never a reason
    why: str = ""              # why this attempt could not answer
    no_record: bool = False    # installed, but nothing could record it
    # The in-game probe's word on this launch (probe.state): "drawing", one
    # of NOT_DRAWING, or "" when it said nothing (no probe on this route,
    # probe off, an older add-on).
    drawing: str = ""

    @property
    def loaded(self) -> bool:
        """Our files in the process, none of them shadowed, and - where the
        probe could say - frames drawn through them.

        A name loaded from somewhere else while ours sits beside the game is
        the exact fault this pass exists to find - ours being in the process
        as well does not undo it, so it is not "it worked". Neither is a
        process that holds our files and never draws a frame through them.
        """
        return bool(self.ours) and not self.elsewhere and self.drawing not in NOT_DRAWING


@dataclass
class Outcome:
    attempts: list[Attempt] = field(default_factory=list)
    route: str = ""
    ok: bool = False
    stopped: str = ""
    installed: str = ""        # the route this pass installed and kept
    left: str = ""             # what the folder's own record says is in it

    @property
    def note(self) -> str:
        """Whatever the last attempt had to say about starting the game."""
        return self.attempts[-1].note if self.attempts else ""

    @property
    def tried(self) -> list[str]:
        return [a.route for a in self.attempts]


def plan(first: str, offer: list[str], data: dict | None = None,
         game=None, limit: int = MAX_ATTEMPTS, klass: str = "",
         driver: str = "") -> list[str]:
    """The routes to try, in order, starting with the recommended one.

    Only routes this game is actually offered: naming one that is not in the
    dropdown is #148's shape, and installing one would be worse. What other
    people's results say goes second, so a route that rescued this game
    elsewhere is tried before the rest of the list.
    """
    # The amd route is offered on a Radeon only, where none of the NVIDIA
    # routes can run: it is the whole plan, whatever else a list holds.
    from .dlss import AMD
    if AMD in (offer or []):
        return [AMD]
    out = [first] if first and first in (offer or [first]) else []
    # A route offered but never recommended (GITC-Uplift) is tried only when
    # it is the person's own choice: an untried route is not picked for them.
    from .dlss import NEVER_AUTO
    rest = [n for n in (offer or []) if n not in out and n not in NEVER_AUTO]
    if data is not None and game is not None:
        try:
            # every remaining route in the order the shared results put them
            # in, not just one promoted by matching a sentence
            rest = [n for n, _why in community.rank_routes(data, game, rest, klass, driver)]
        except Exception:
            pass
    return (out + rest)[:max(1, limit)]


def plan_reasons(offer: list[str], data: dict | None, game=None,
                 klass: str = "", driver: str = "") -> list[tuple[str, str]]:
    """(route, why it is in that place) for a plan, for the log to print.

    A pass that reorders itself has to say what reordered it, or the person
    watching the log sees the tool choose and cannot tell why.
    """
    if data is None or game is None:
        return [(n, "") for n in offer]
    try:
        said = dict(community.rank_routes(data, game, offer, klass, driver))
    except Exception:
        said = {}
    return [(n, said.get(n, "")) for n in offer]


def _through_user_layer(game) -> bool:
    """Does the install in this game's folder reach it as a Vulkan layer?

    Read from the install record, never guessed: a folder with no record
    answers False, and so does anything that cannot be read.
    """
    try:
        man = installer._previous_manifest(Path(game.install_dir)) or {}
        return man.get("proxy") == installer.VULKAN_LAYER
    except Exception:
        return False


def _layer_reaches_elevated(game) -> bool:
    """Is a ReShade layer this game can load on the machine's own list?

    False when it cannot be read - the refusal it guards is the safe answer.
    """
    try:
        from . import vulkan
        bits = getattr(game, "bitness", None)
        return bits in (32, 64) and vulkan.reaches_elevated(bits == 64)
    except Exception:
        return False


def may_start(game, check_running: bool = False) -> tuple[bool, str]:
    """Whether this tool may start the game itself, and why not when it may not.

    Never a guess dressed as a yes: when the answer is no the person is told
    what to press, which is what they would have done anyway.

    `check_running` asks the process table as well, which costs a snapshot of
    every process on the machine and a PE read per candidate. start() asks
    for it; the callers that only want the question answered to word a
    dialog do not, because they ask on the Tk thread (#8, #18, #32).
    """
    exe = getattr(game, "exe", None)
    if exe is None:
        return False, "this game has no executable picked"
    # A folder that cannot be read is a refusal, not a pass. The cost of
    # being wrong here is not symmetric: one button press against a ban.
    try:
        found = anticheat.detect(Path(game.install_dir), Path(game.folder))
    except Exception as e:
        log.write(f"autopilot: could not read {game.folder} for anti-cheat:"
                  f" {e}", "warn")
        return False, ("this folder could not be read to check for "
                       "anti-cheat, so start the game yourself")
    if found.present:
        return False, (f"{found.summary} is in this folder ("
                       f"{', '.join(found.evidence[:2])}) - an anti-cheat can "
                       f"read a game started by another program as tampering, "
                       f"so start it yourself the way you always do")
    # Starting a second copy of a running game is never what was meant, and
    # the button's own 10-second lock only covers a double press. THE GAME,
    # though: from_folder returns everything running out of the folder, and
    # this tool writes one of those itself - the 32-bit feeder's
    # host64\dlss5-feed-host64.exe, which outlives the game by a few
    # seconds. Refusing on our own helper, or on a launcher that lives in
    # the folder, is a dead button with a nonsense reason (gate 1.9.1, and
    # the standing rule that our own files are never evidence about a game).
    if check_running:
        want = Path(exe).name.lower()
        host = str(Path(game.install_dir) / installer.HOST_DIR).lower()

        def _is_the_game(p) -> bool:
            path = str(p.path or "").lower()
            if not path or path.startswith(host):
                return False     # our own 64-bit helper, never the game
            if os.path.basename(path) == want:
                return True
            # The picked exe is not always the process: a launcher in the
            # folder starts the real one (#191), and an Unreal game picked
            # as Game.exe runs as Game-Win64-Shipping.exe. Those are still
            # this game running.
            try:
                return pe.looks_like_game(Path(p.path))
            except Exception:
                return False

        try:
            running = [p for p in watch.from_folder(Path(game.install_dir),
                                                    exe=str(exe))
                       if _is_the_game(p)]
        except Exception:
            running = []
        if running:
            return False, (f"{running[0].name} is already running - "
                           f"switch to it rather than starting a second copy")
    try:
        if pe.launcher_like(Path(exe)):
            return False, (f"{Path(exe).name} is a launcher, not the game - "
                           f"starting it would start the wrong thing")
    except Exception:
        pass
    # A program this tool starts inherits its token. Run as administrator,
    # that makes the game elevated too, and an elevated process does not get
    # the Vulkan layers registered per user - which is where ReShade's is.
    # On a route that reaches the game through that layer the start itself
    # would decide the answer: DXVK runs, ReShade never does, and autopilot
    # records the route as failed (#400, #348).
    # ...unless the layer is on the machine's list as well, which an install
    # made as administrator puts there (#562): then the elevated start gets
    # ReShade like any other.
    if _through_user_layer(game) and wincrash.elevated() \
            and not _layer_reaches_elevated(game):
        return False, ("this tool is running as administrator, and a game it "
                       "starts would be too - the Vulkan loader gives an elevated "
                       "game none of the per-user layers ReShade needs on "
                       "this route. Install again from here to put the layer "
                       "where an elevated game looks, or start the game "
                       "yourself the way you always do")
    src = str(getattr(game, "source", "") or "")
    if src and src.lower() not in ("manual", "emulator"):
        return True, (f"{src} game: it starts from the executable here, but "
                      f"if {src} wants to own the launch, start it there "
                      f"instead - the watching is the same either way")
    return True, ""


def split_args(text: str) -> list[str]:
    """A command line's arguments the way a Windows program reads them
    (CommandLineToArgvW): blanks separate, double quotes group, 2n
    backslashes before a quote are n and the quote counts, 2n+1 are n and a
    literal quote; any other backslash is itself."""
    out: list[str] = []
    cur: list[str] = []
    have = quoted = False
    i, n = 0, len(text)
    while i < n:
        c = text[i]
        if c == "\\":
            j = i
            while j < n and text[j] == "\\":
                j += 1
            if j < n and text[j] == '"':
                cur.append("\\" * ((j - i) // 2))
                if (j - i) % 2:
                    cur.append('"')
                    i = j + 1
                else:
                    i = j
                have = True
                continue
            cur.append(text[i:j])
            have = True
            i = j
            continue
        if c == '"':
            quoted = not quoted
            have = True
        elif c in " \t" and not quoted:
            if have:
                out.append("".join(cur))
                cur, have = [], False
        else:
            cur.append(c)
            have = True
        i += 1
    if have:
        out.append("".join(cur))
    return out


def start(game) -> tuple[bool, str]:
    """Start the game. (started, what to say about it.)

    With the arguments set for this game (prefs.launch_args, request #15),
    so a game that needs -dx12 or a profile switch starts the way it is
    played."""
    ok, why = may_start(game, check_running=True)
    if not ok:
        return False, why
    exe = Path(game.exe)
    try:
        args = split_args(prefs.launch_args(game.install_dir))
    except Exception:
        args = []
    try:
        child.popen([str(exe)] + args, cwd=str(exe.parent),
                         close_fds=True)
        return True, why
    except Exception as e:                      # a store stub, a permission
        log.write(f"autopilot: could not start {exe.name}: {e}", "warn")
        return False, (f"{exe.name} would not start ({e}) - start it the "
                       f"way you normally do")


class Hooks:
    """Everything here that touches the world, so a test can hand in its own.

    Plain instance attributes rather than a dataclass: a function stored as
    a CLASS attribute is a descriptor, so `hooks.install(...)` would arrive
    with the Hooks object as its first argument.
    """

    def __init__(self, install=None, wait=None, start=None, log=None,
                 stop=None, seconds: float = START_SECONDS, closed=None,
                 options=None, probe=None, probe_seconds: float = PROBE_SECONDS):
        self.install = install or installer.install
        # Route by route, because half of Options is route-specific: the
        # OptiScaler dials, frame generation, the Remix runtime swap. Taking
        # the first route's Options for all three installed the second and
        # third as weaker versions of themselves - a remix attempt that
        # could never swap a runtime with no neural pass, which is the only
        # reason that route exists.
        self.options = options or (lambda opt, route: replace(opt, path=route))
        self.wait = wait or watch.wait_for
        self.start = start or globals()["start"]
        self.log = log or (lambda text, kind="": None)
        self.stop = stop or (lambda: False)
        self.seconds = seconds
        self.closed = closed or (lambda folder, exe, hooks: wait_closed(
            folder, exe, hooks))
        # The probe's heartbeat for a launch that started at or after
        # `since` (probe.read), or None.
        self.probe = probe or (lambda folder, since: inprobe.read(folder, since))
        self.probe_seconds = probe_seconds


def _files(root: Path) -> tuple[list[str], str]:
    man = installer._previous_manifest(root) or {}
    return list(man.get("files") or []), str(man.get("exe") or "")


def attempt(game, opt, route: str, hooks: Hooks) -> Attempt:
    """One route: install it, get the game up, read what it loaded."""
    a = Attempt(route=route)
    hooks.log(f"> {route}: installing", "head")
    try:
        rep = hooks.install(game, hooks.options(opt, route))
        a.installed = True
        if installer.record_lost(rep):
            # The next route would take these files for the game's own and
            # back them up; the message says how to undo it by hand.
            a.no_record = True
            a.why = next(w for w in rep.warnings if w.startswith(installer.RECORD_LOST_HEAD))
            hooks.log(f"  {route}: {a.why}", "warn")
            return a
    except Exception as e:
        # An install that stops is this route's answer, not the pass's: a
        # 5xx from one publisher, a route this game refuses, a file the
        # game holds open. The next route is a different download and a
        # different set of files, so it is still worth trying.
        # The cause, not the first line: a failed install opens with what
        # was taken back out (gate 2.0.7), and the lock test below reads this.
        a.why = installer.cause_of(e)
        hooks.log(f"  {route}: the install stopped - {a.why}", "warn")
        log.write(f"autopilot: {route} install failed: {e}", "warn")
        return a
    root = Path(game.install_dir)
    ours, exe = _files(root)

    since = time.time()
    started, note = hooks.start(game)
    a.note = note                        # advice about the launch, not a reason
    if started:
        hooks.log(f"  started {Path(game.exe).name} - watching", "")
    else:
        # A note here is always the reason the tool did not start it, so
        # it stands on its own - prefixing it produced "start the game now
        # - it is already running" (gate 1.9.1).
        hooks.log(f"  {note}" if note else
                  "  start the game now - watching for it", "warn")

    seen = hooks.wait(root, ours, exe, seconds=hooks.seconds,
                      tick=lambda _s, _p: not hooks.stop())
    if not seen:
        a.why = "the game was never seen running"
        return a
    a.started = True
    # seen[0] is the game (watch.from_folder puts it first and that is the
    # one remembered); the rest are its children and our own helpers, and
    # their module lists are not what "did this install get in" means.
    s = seen[0]
    a.ours, a.missing, a.elsewhere = list(s.ours), list(s.missing), list(s.elsewhere)
    others = [p.proc.name for p in seen[1:]]
    if others:
        hooks.log(f"  (also running from this folder: {', '.join(others[:3])})",
                  "")
    # The module list is the whole point of the pass, and until it is
    # written down it exists only in this object: the report reads it back
    # through watch.last_sighting(), and the summary tells people the report
    # carries it. It has to be true when they press the button.
    try:
        watch.remember(root, seen[0])
    except Exception:
        log.exception("recording what the game had loaded")
    if a.ours and not a.elsewhere:
        a.drawing = _drawing(root, route, ours, since, hooks,
                             getattr(getattr(s, "proc", None), "pid", None))
    return a


def _drawing(root: Path, route: str, ours: list, since: float, hooks: Hooks,
             pid: int | None = None) -> str:
    """What the in-game probe says about this launch: "drawing", one of
    NOT_DRAWING, or "" when it says nothing.

    Asked only where this install put the probe add-on in; polled for
    hooks.probe_seconds. Only "drawing" or the game's own shutdown ends the
    wait early, and a "not drawing" counts only when it is decisive (see
    DECISIVE_PRESENTS): a game still loading is unknown, not failed."""
    names = {os.path.basename(str(f).replace("\\", "/")).lower() for f in ours}
    if not names & {inprobe.ADDON64, inprobe.ADDON32}:
        return ""
    end = time.monotonic() + max(0.0, hooks.probe_seconds)
    st, presents, loaded_at, own_end = "", 0, None, False
    while True:
        try:
            d = hooks.probe(root, since)
        except Exception:
            d = None
        d = d if isinstance(d, dict) and d else None
        st = inprobe.state(d, route) if d else ""
        if st == "drawing":
            hooks.log(f"  {route}: the in-game probe sees frames drawn through it", "ok")
            return st
        presents = _count(d.get("presents")) if d else 0
        if st == "frames-no-feed" and _count(d.get("techniques_total")) > 0:
            loaded_at = presents if loaded_at is None else loaded_at
        else:
            loaded_at = None
        own_end = (d is not None and d.get("reason") == "shutdown"
                   and pid is not None and type(d.get("pid")) is int
                   and d.get("pid") == pid)
        if own_end or time.monotonic() >= end or hooks.stop():
            break
        time.sleep(1.0)
    if st == "no-frames" and own_end:
        return st
    if st == "frames-no-feed" and loaded_at is not None \
            and presents - loaded_at >= DECISIVE_PRESENTS:
        return st
    if st in NOT_DRAWING:
        hooks.log(f"  {route}: the game has not drawn through ReShade yet (still "
                  f"loading?) - not counted as a failure", "")
    return ""


def _count(v) -> int:
    """A heartbeat count, 0 for anything that is not one (the fake hooks
    hand in what they like; probe.read already whitelists the real file)."""
    return v if type(v) is int and 0 <= v < 2 ** 63 else 0


def probe_verdict(game) -> tuple[bool, str] | None:
    """The person's own answer in the probe's overlay tab ("works" / "does
    not work") for a launch after the current install, or None.

    A "works" here is one of the answers that records the versions that
    worked (installer.remember_working), the same as "did it work?" yes.
    The watcher calls this when the game closes."""
    root = Path(game.install_dir)
    try:
        since = (root / installer.MANIFEST).stat().st_mtime
    except OSError:
        return None
    ans = inprobe.user_answer(inprobe.read(root, since))
    if ans and ans[0]:
        installer.remember_working(root, "probe")
    return ans


def _exe_name(game, root: Path) -> str:
    """The executable to wait for: the record's, or the game's own.

    A failed install leaves no record, and waiting on "" means waiting for
    any process under the folder - which includes the 64-bit helper this
    tool puts there itself.
    """
    name = _files(root)[1]
    if name:
        return name
    exe = getattr(game, "exe", None)
    return Path(exe).name if exe else ""


def wait_closed(folder: Path, exe: str, hooks: Hooks,
                seconds: float = CLOSE_SECONDS) -> bool:
    """Wait for the game to exit. True when it is gone.

    The installer replaces the very DLLs the running game has mapped in, and
    Windows does not allow that: switching route under a game that is still
    up is a PermissionError, and this loop is what puts the game there in
    the first place. So it asks, and waits.
    """
    end = time.monotonic() + max(1.0, seconds)
    said = False
    while time.monotonic() < end:
        if not watch.from_folder(Path(folder), exe=exe):
            return True
        if hooks.stop():
            return False
        if not said:
            hooks.log("  close the game and this carries on with the next "
                      "route", "warn")
            said = True
        time.sleep(2.0)
    return not watch.from_folder(Path(folder), exe=exe)


def run(game, opt, routes: list[str], hooks: Hooks | None = None) -> Outcome:
    """Try each route in turn until the game has our files in it."""
    hooks = hooks or Hooks()
    out = Outcome()
    todo = routes[:MAX_ATTEMPTS]
    for i, route in enumerate(todo):
        if hooks.stop():
            out.stopped = "you pressed stop"
            break
        a = attempt(game, opt, route, hooks)
        out.attempts.append(a)
        if a.loaded:
            out.ok, out.route = True, route
            hooks.log(f"  {route}: {_names(a.ours)} loaded in the game", "ok")
            if a.drawing == "drawing":
                # Frames drawn through this install: the versions that did
                # it are worth going back to, the same as a "works" answer.
                # Loaded alone is not that (#252's class).
                installer.remember_working(game.install_dir, "autopilot")
            out.stopped = "loaded"
            break
        if a.no_record:
            out.stopped = a.why
            break
        if not a.installed:
            # This route could not be put in place. The next one is a
            # different download and a different set of files.
            if i + 1 < len(todo):
                if "refused to write" in a.why or "is running" in a.why \
                        or "being used by another process" in a.why:
                    # Windows refused the file because the game has it open,
                    # and the next route writes into the same folder. If it
                    # never closes, the next route fails the same way.
                    root = Path(game.install_dir)
                    if not hooks.closed(root, _exe_name(game, root), hooks):
                        out.stopped = ("you pressed stop" if hooks.stop() else
                                       "the game is still running - the files "
                                       "it has open cannot be replaced while "
                                       "it is up")
                        break
                continue
            out.stopped = a.why or "the install did not finish"
            break
        if not a.started:
            # Why it could not answer - never the launch advice, which says
            # nothing about what happened ("Steam game: it starts from the
            # executable here..." is not a reason a pass stopped). And a
            # stop arrives here as "nothing came back", so it is asked
            # about first: the person knows why it stopped.
            out.stopped = ("you pressed stop" if hooks.stop()
                           else a.why or "the game was never seen running")
            break                               # nothing to learn from a rerun
        if a.elsewhere:
            hooks.log(f"  {route}: the game loaded {a.elsewhere[0]} from "
                      f"somewhere else, not ours", "warn")
        elif a.ours and a.drawing in NOT_DRAWING:
            hooks.log(f"  {route}: {_names(a.ours)} loaded, but "
                      f"{_NOT_DRAWN[a.drawing]}", "warn")
        else:
            hooks.log(f"  {route}: the game ran and loaded none of our files",
                      "warn")
        if i + 1 < len(todo):
            root = Path(game.install_dir)
            if not hooks.closed(root, _exe_name(game, root), hooks):
                out.stopped = ("you pressed stop" if hooks.stop() else
                               "the game is still running - the files it has "
                               "open cannot be replaced while it is up")
                break
    else:
        out.stopped = "every route tried"
    # What is in the folder is what the RECORD says, whatever this pass
    # managed to finish: an install that stopped part way writes its files
    # and its record too, and saying "nothing was left" over that folder
    # hides the uninstall that would clean it up.
    out.installed = next((a.route for a in reversed(out.attempts)
                          if a.installed), "")
    try:
        man = installer._previous_manifest(Path(game.install_dir)) or {}
        # A failed fresh install is taken back out and may leave a record
        # holding only its reason (2.0.6): that route is not an install in
        # the folder.
        rolled = installer.net.ROLLED_BACK_NOTE in (man.get("notes") or [])
        out.left = ("" if rolled else str(man.get("path") or "")) \
            or out.installed
    except Exception:
        out.left = out.installed
    return out


def _names(paths: list[str]) -> str:
    """The file names of what was loaded, without their paths."""
    seen = sorted({os.path.basename(p) for p in paths})
    if len(seen) <= 3:
        return ", ".join(seen)
    return ", ".join(seen[:3]) + f" and {len(seen) - 3} more"


# The two ends of the pass. Anything else in `stopped` is a sentence about
# this person's machine, and saying it beats any summary written in advance.
_LOADED, _EXHAUSTED = "loaded", "every route tried"


_NOT_DRAWN = {"no-frames": "the in-game probe saw no frame drawn through ReShade",
              "frames-no-feed": "the in-game probe saw frames, and the DLSS 5 feed never ran"}


def summary(out: Outcome) -> str:
    """One line for the window, and for the person who has to decide."""
    if out.ok:
        last = out.attempts[-1]
        drawn = (" and the in-game probe sees frames drawn through it"
                 if last.drawing == "drawing" else "")
        return (f"The {out.route} install is loaded in the game "
                f"({_names(last.ours)}){drawn}. Play for a few minutes, then press "
                f"'did it work?'.")
    if not out.attempts:
        return "Nothing was tried."
    # What is in the folder NOW is the first thing the person needs: this
    # stops with an install in place, and leaving that unsaid is how
    # somebody ends up with a route they never chose and no idea of it.
    if out.attempts[-1].no_record:
        where = ""      # the stopped text already says what to remove by hand
    elif out.installed:
        where = (f" The {out.installed} route is what is installed in the "
                 f"folder now - 'uninstall' takes it back out.")
    elif out.left:
        where = (f" The folder's record says a {out.left} install is in it - "
                 f"'uninstall' takes that back out.")
    else:
        where = " Nothing of ours is in the folder."
    if out.stopped not in (_LOADED, _EXHAUSTED):
        # It stopped for a reason of this machine's: the game would not
        # close, the install did not finish, nobody started it. That
        # sentence is the answer - a summary about routes is not.
        said = out.stopped.rstrip(". ")
        # The launch advice belongs only where nobody managed to start it.
        advice = out.note if (out.attempts and not out.attempts[-1].started
                              and out.note) else ""
        return f"Stopped: {said}.{where}" + (f" {advice}" if advice else "")
    last = out.attempts[-1]
    if last.elsewhere:
        what = (f"the game loaded {_names(last.elsewhere)} from another "
                f"folder, so the copy beside it is never reached")
    elif last.ours and last.drawing in NOT_DRAWING:
        what = f"ours loaded, but {_NOT_DRAWN[last.drawing]}"
    else:
        what = "nothing of ours ended up running in the game"
    return (f"Tried {', '.join(out.tried)} - {what}. Use "
            f"'report a bug' in the help menu: what the game had loaded is recorded and "
            f"goes into the report.{where}")


# --- launch arguments outside this tool (request #15) ------------------------
# Steam rewrites its shortcut list from memory when it exits, so an edit made
# while it runs is lost (or, worse, half kept): the list is written only when
# Steam is closed, and otherwise the person gets the steps.
STEAM_RUNNING = ("Steam is running, and it writes its shortcut list back when it "
                 "closes, so nothing was changed. In Steam: right-click {name} in the "
                 "Library > Properties > Launch options, and enter: {args}")
STEAM_UNREADABLE = ("{file} is not a Steam shortcut list this tool can read - "
                    "nothing was changed.")
SHORTCUTS_BACKUP = ".dlss5-autopilot-backup"
VDF_MAX = 4 * 1024 * 1024
VDF_DEPTH = 32

# A game Steam itself owns keeps its launch options in the account's
# localconfig.vdf (UserLocalConfigStore > Software > Valve > Steam > apps >
# <appid> > LaunchOptions), not in the shortcut list: adding it there made a
# second, non-Steam copy of the game. That file is text Steam also writes, so
# it is changed in place - one value replaced or one line added, every other
# byte kept - and only in a shape this reader knows; anything else is left
# alone and the person gets the steps.
LOCALCONFIG = "localconfig.vdf"
LOCALCONFIG_MAX = 64 * 1024 * 1024
STEAM_RUNNING_OWN = ("Steam is running, and it writes its settings back when it "
                     "closes, so nothing was changed. In Steam: right-click {name} in the "
                     "Library > Properties > Launch options, and enter: {args}")
STEAM_CONFIG_UNREADABLE = ("{file} is not a Steam settings file this tool can read - "
                           "nothing was changed. In Steam: right-click {name} in the "
                           "Library > Properties > Launch options, and enter: {args}")
STEAM_NO_APP = ("This Steam account has no settings for {name} yet, so nothing was "
                "changed. In Steam: right-click {name} in the Library > Properties > "
                "Launch options, and enter: {args}")
STEAM_NO_ARGS = ("No launch arguments are set for {name} here, so its launch options "
                 "in Steam were left as they are.")
_KV_PATH = ("userlocalconfigstore", "software", "valve", "steam", "apps")
_KV_WS = " \t\r\n"


def _kv_lower(s: str) -> str:
    return s.lower() if s.isascii() else s


def _kv_unescape(s: str) -> str:
    out, i = [], 0
    while i < len(s):
        c = s[i]
        if c == "\\" and i + 1 < len(s):
            n = s[i + 1]
            out.append({"n": "\n", "t": "\t", "\\": "\\", '"': '"'}.get(n, c + n))
            i += 2
            continue
        out.append(c)
        i += 1
    return "".join(out)


def _kv_escape(s: str) -> str:
    return s.replace("\\", "\\\\").replace('"', '\\"')


def _kv_tree(text: str):
    """Steam's text key-values as [(key, (start, end) of the value token,
    children or None)], every value token's span into `text`; None for
    anything else (unquoted words, #include, conditionals, unbalanced
    braces, past VDF_DEPTH)."""
    toks, i, n = [], 0, len(text)
    while i < n:
        c = text[i]
        if c in _KV_WS:
            i += 1
        elif c == "/" and text.startswith("//", i):
            j = text.find("\n", i)
            i = n if j < 0 else j
        elif c in "{}":
            toks.append((c, i, i + 1))
            i += 1
        elif c == '"':
            j = i + 1
            while j < n and text[j] != '"':
                j += 2 if text[j] == "\\" else 1
            if j >= n:
                return None
            toks.append(('"', i, j + 1))
            i = j + 1
        else:
            return None
    pos = 0

    def block(depth: int, top: bool):
        nonlocal pos
        if depth > VDF_DEPTH:
            return None
        out = []
        while pos < len(toks):
            kind, s, e = toks[pos]
            if kind == "}":
                if top:
                    return None
                return out
            if kind != '"' or pos + 1 >= len(toks):
                return None
            key = _kv_unescape(text[s + 1:e - 1])
            vk, vs, ve = toks[pos + 1]
            pos += 2
            if vk == '"':
                out.append((key, (vs, ve), None))
            elif vk == "{":
                kids = block(depth + 1, False)
                if kids is None or pos >= len(toks) or toks[pos][0] != "}":
                    return None
                out.append((key, (vs, toks[pos][2]), kids))
                pos += 1
            else:
                return None
        return out if top else None

    return block(0, True)


def _kv_one(nodes: list, key: str):
    """The one child named `key` (ASCII case ignored), "" when none, None
    when there are several."""
    got = [x for x in nodes if _kv_lower(x[0]) == key]
    return "" if not got else (got[0] if len(got) == 1 else None)


def steam_launch_options(vdf: Path, appid: str, args: str, name: str) -> tuple[bool, str]:
    """Set a Steam-owned game's Launch options in one account's
    localconfig.vdf. (written, what to say.) The caller has checked that
    Steam is closed and that `args` is not empty."""
    vdf = Path(vdf)
    unreadable = (False, STEAM_CONFIG_UNREADABLE.format(file=vdf, name=name, args=args))
    try:
        if not vdf.is_file():
            return False, STEAM_NO_APP.format(name=name, args=args)
        raw = vdf.read_bytes()
    except OSError:
        return unreadable
    if len(raw) > LOCALCONFIG_MAX:
        return unreadable
    try:
        text = raw.decode("utf-8")
    except UnicodeDecodeError:
        return unreadable
    nodes = _kv_tree(text)
    if not nodes or len(nodes) != 1:
        return unreadable
    node = nodes[0]
    if _kv_lower(node[0]) != _KV_PATH[0] or node[2] is None:
        return unreadable
    for key in _KV_PATH[1:]:
        node = _kv_one(node[2], key)
        if node == "":
            # a new account has no settings for any game yet
            return False, STEAM_NO_APP.format(name=name, args=args)
        if node is None or node[2] is None:
            return unreadable
    app = [x for x in node[2] if x[0] == appid]
    if not app:
        return False, STEAM_NO_APP.format(name=name, args=args)
    if len(app) > 1 or app[0][2] is None:
        return unreadable
    app = app[0]
    lo = _kv_one(app[2], "launchoptions")
    if lo is None or (lo and lo[2] is not None):
        return unreadable
    nl = "\r\n" if "\r\n" in text else "\n"
    value = '"' + _kv_escape(args) + '"'
    if lo:
        s, e = lo[1]
        if _kv_unescape(text[s + 1:e - 1]) == args:
            return True, f"{name}'s launch options in Steam are already: {args}"
        new = text[:s] + value + text[e:]
    else:
        close = app[1][1] - 1                      # the app block's "}"
        line = text.rfind("\n", 0, close) + 1
        indent = text[line:close]
        if line == 0 or indent.strip(" \t"):
            return unreadable
        new = (text[:line] + indent + '\t"LaunchOptions"\t\t' + value + nl
               + text[line:])
    try:
        bak = vdf.with_name(vdf.name + SHORTCUTS_BACKUP)
        if not bak.exists():
            bak.write_bytes(raw)
        tmp = vdf.with_name(vdf.name + ".tmp")
        tmp.write_bytes(new.encode("utf-8"))
        os.replace(tmp, vdf)
    except OSError:
        return False, f"Could not write {vdf} - nothing was changed."
    return True, f"{name}'s launch options in Steam are now: {args}"


def _vdf_read(b: bytes) -> list | None:
    """Steam's binary key-value file as nested [(key, value)] lists (value:
    str, int or a list), or None when it is not one."""
    pos = 0

    def cstr() -> str:
        nonlocal pos
        end = b.index(b"\0", pos)
        s = b[pos:end].decode("utf-8")
        pos = end + 1
        return s

    def node(depth: int) -> list:
        nonlocal pos
        if depth > VDF_DEPTH:
            raise ValueError("too deep")
        out = []
        while True:
            if pos >= len(b):
                raise ValueError("cut short")
            kind = b[pos]
            pos += 1
            if kind == 8:
                return out
            key = cstr()
            if kind == 0:
                out.append((key, node(depth + 1)))
            elif kind == 1:
                out.append((key, cstr()))
            elif kind == 2:
                if pos + 4 > len(b):
                    raise ValueError("cut short")
                out.append((key, int.from_bytes(b[pos:pos + 4], "little", signed=True)))
                pos += 4
            else:
                raise ValueError("type")

    try:
        top = node(0)
    except (ValueError, UnicodeDecodeError):
        return None
    return top if pos == len(b) else None


def _vdf_write(nodes: list) -> bytes:
    out = bytearray()
    for key, v in nodes:
        k = key.encode("utf-8") + b"\0"
        if isinstance(v, list):
            out += b"\x00" + k + _vdf_write(v)
        elif isinstance(v, int):
            out += b"\x02" + k + (v & 0xFFFFFFFF).to_bytes(4, "little")
        else:
            out += b"\x01" + k + str(v).encode("utf-8") + b"\0"
    return bytes(out + b"\x08")


def _shortcut_appid(exe_q: str, name: str) -> int:
    """The id Steam gives a non-Steam shortcut: crc32 of exe + name, top bit
    set, stored as a signed 32-bit number."""
    import zlib
    v = zlib.crc32((exe_q + name).encode("utf-8")) | 0x80000000
    return v - (1 << 32)


def _get(entry: list, key: str):
    for k, v in entry:
        if k.lower() == key.lower():
            return v
    return None


def steam_running() -> bool:
    """Is Steam's client running for this account?"""
    try:
        return any(p.name.lower() == "steam.exe" for p in watch.procs())
    except Exception:
        return True                     # cannot tell: treat it as running


def shortcut_files() -> list[Path]:
    """Every Steam account's shortcut list on this PC (userdata/<id>/config)."""
    from . import games
    root = games._steam_root()
    if root is None:
        return []
    # An account that never added a non-Steam game has no shortcuts.vdf yet;
    # its config folder (localconfig.vdf) still says it is an account, and
    # steam_shortcut creates the list there.
    try:
        out = []
        for d in (root / "userdata").iterdir():
            cfg = d / "config"
            if d.name.isascii() and d.name.isdigit() and d.name != "0" and (
                    (cfg / "shortcuts.vdf").is_file() or (cfg / LOCALCONFIG).is_file()):
                out.append(cfg / "shortcuts.vdf")
        return sorted(out, key=str)
    except OSError:
        return []


def steam_shortcut(vdf: Path, game, running: bool) -> tuple[bool, str]:
    """Put this game's launch arguments (prefs.launch_args) into a Steam
    shortcut list: the entry for its exe gets them as Launch options, or a
    new entry is added. (written, what to say.) Writes only when Steam is
    closed (`running` from steam_running()); backs the list up once.
    A game Steam owns (stream.steam_appid) gets them on its own entry in
    the same account's localconfig.vdf instead (steam_launch_options)."""
    if not game.exe:
        return False, "No executable is known for this game, so there is nothing to add."
    try:
        args = prefs.launch_args(game.install_dir)
    except Exception:
        args = ""
    exe = Path(game.exe)
    name = str(game.name or exe.stem)
    from .stream import steam_appid
    try:
        appid = steam_appid(game)
    except Exception:
        appid = ""
    if appid:
        # Steam's own game: its entry gets the options, never a second copy
        if running:
            return False, STEAM_RUNNING_OWN.format(name=name, args=args or "(none set)")
        if not args:
            return False, STEAM_NO_ARGS.format(name=name)
        return steam_launch_options(Path(vdf).with_name(LOCALCONFIG), appid, args, name)
    if running:
        return False, STEAM_RUNNING.format(name=name, args=args or "(none set)")
    vdf = Path(vdf)
    try:
        raw = vdf.read_bytes() if vdf.is_file() else None
    except OSError:
        raw = b""
    if raw is not None and len(raw) > VDF_MAX:
        raw = b""
    top = [("shortcuts", [])] if raw is None else _vdf_read(raw)
    if not top or len(top) != 1 or top[0][0].lower() != "shortcuts" or not isinstance(top[0][1], list):
        return False, STEAM_UNREADABLE.format(file=vdf)
    items = top[0][1]
    want = os.path.normcase(str(exe))
    found = False
    for _k, e in items:
        x = _get(e, "exe") if isinstance(e, list) else None
        if not isinstance(x, str) or os.path.normcase(x.strip().strip('"')) != want:
            continue
        found = True
        if any(k.lower() == "launchoptions" for k, _v in e):
            e[:] = [(k, args if k.lower() == "launchoptions" else v) for k, v in e]
        else:
            e.append(("LaunchOptions", args))
    if not found:
        nums = [int(k) for k, _v in items if k.isdigit() and k.isascii() and len(k) < 10]
        exe_q = f'"{exe}"'
        items.append((str(max(nums) + 1 if nums else 0), [
            ("appid", _shortcut_appid(exe_q, name)), ("AppName", name), ("Exe", exe_q),
            ("StartDir", f'"{exe.parent}"'), ("icon", ""), ("ShortcutPath", ""),
            ("LaunchOptions", args), ("IsHidden", 0), ("AllowDesktopConfig", 1),
            ("AllowOverlay", 1), ("OpenVR", 0), ("Devkit", 0), ("DevkitGameID", ""),
            ("DevkitOverrideAppID", 0), ("LastPlayTime", 0), ("FlatpakAppID", ""), ("tags", [])]))
    data = _vdf_write(top)
    try:
        vdf.parent.mkdir(parents=True, exist_ok=True)
        bak = vdf.with_name(vdf.name + SHORTCUTS_BACKUP)
        if raw and not bak.exists():
            bak.write_bytes(raw)
        tmp = vdf.with_name(vdf.name + ".tmp")
        tmp.write_bytes(data)
        os.replace(tmp, vdf)
    except OSError:
        return False, f"Could not write {vdf} - nothing was changed."
    shown = args or "(none)"
    if found:
        return True, f"{name}'s launch options in Steam are now: {shown}"
    return True, f"Added {name} to Steam as a non-Steam game, with launch options: {shown}"


def launch_line(game) -> str:
    """The game's command line with its launch arguments, for any launcher."""
    if not game.exe:
        return ""
    try:
        args = prefs.launch_args(game.install_dir)
    except Exception:
        args = ""
    return (f'"{game.exe}" {args}').strip()


def playnite_action(game) -> dict:
    """The fields of a Playnite "File" play action that starts this game with
    its launch arguments (Edit game > Actions > Add action)."""
    if not game.exe:
        return {}
    try:
        args = prefs.launch_args(game.install_dir)
    except Exception:
        args = ""
    exe = Path(game.exe)
    return {"Type": "File", "Path": str(exe), "Arguments": args, "WorkingDir": str(exe.parent)}
