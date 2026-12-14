r"""Downloading and applying an update to this executable.

A running .exe cannot overwrite itself on Windows, so the swap is done by a
tiny batch file that waits for this process to exit, replaces the file, and
starts the new one. The old executable is kept as .old.exe through the new
build's first run, so a bad build can be rolled back by hand, and removed the
next time the tool starts (settle()).

Deliberately conservative:
  - the download is verified to be a real 64-bit PE of a sane size before
    anything is replaced;
  - the swap only happens after the user asks for it, never on its own;
  - nothing is deleted during the swap, only renamed; the old build goes
    only after the new one has come up once (settle()).

Two release layouts are understood. Today's is one self-contained .exe.
A release may instead ship the .exe with an `_internal` folder beside it
(PyInstaller's one-folder build, which antivirus heuristics take far less
exception to than a self-extracting single file); then the whole folder is
fetched and the swap replaces the folder as well as the .exe. This updater
has to know both BEFORE such a release exists: the copy already on
someone's PC is the one that will install it.
"""
from __future__ import annotations

import hashlib
import os
import shutil
import struct
import subprocess
import sys
import tempfile
import time
import zipfile
from pathlib import Path

from . import net, update

MIN_BYTES = 4 * 1024 * 1024          # a real one-file build is ~11 MB
# PyInstaller's one-folder layout keeps the runtime beside the .exe here.
INTERNAL = "_internal"


class UpdateError(RuntimeError):
    pass


def running_exe() -> Path | None:
    """The .exe to replace, or None when running from source."""
    if getattr(sys, "frozen", False):
        return Path(sys.executable)
    return None


def _is_win64_pe(p: Path) -> bool:
    try:
        with open(p, "rb") as f:
            head = f.read(0x40)
            if len(head) < 0x40 or head[:2] != b"MZ":
                return False
            (off,) = struct.unpack_from("<I", head, 0x3C)
            f.seek(off)
            sig = f.read(6)
            return len(sig) == 6 and sig[:4] == b"PE\0\0" and \
                struct.unpack_from("<H", sig, 4)[0] == 0x8664
    except OSError:
        return False


PREFIX = "dlss5-autopilot-update-"


def fetch(progress=None) -> Path:
    """Download the latest release and return the extracted .exe.

    The staging folder goes if anything fails; one from an update that
    finished is emptied by the swap script and removed on the next fetch.
    Nothing removed them before, and a failed or refused download left one
    in %TEMP% each time.
    """
    _prune_old_staging()
    workdir = Path(tempfile.mkdtemp(prefix=PREFIX))
    try:
        return _fetch(workdir, progress)
    except BaseException:
        shutil.rmtree(workdir, ignore_errors=True)
        raise


def _prune_old_staging(max_age: float = 24 * 3600) -> None:
    """Staging folders of ours older than a day: a finished or failed update."""
    now = time.time()
    try:
        for d in Path(tempfile.gettempdir()).glob(PREFIX + "*"):
            try:
                if d.is_dir() and now - d.stat().st_mtime > max_age:
                    shutil.rmtree(d, ignore_errors=True)
            except OSError:
                continue
    except OSError:
        pass


def _fetch(workdir: Path, progress=None) -> Path:
    rel = net.json_get(update.API)
    assets = rel.get("assets", [])
    zip_url = next((a["browser_download_url"] for a in assets
                    if a["name"].lower().endswith(".zip")), None)
    exe_url = next((a["browser_download_url"] for a in assets
                    if a["name"].lower().endswith(".exe")), None)
    sums_url = next((a["browser_download_url"] for a in assets
                     if a["name"] == "SHA256SUMS.txt"), None)
    tag = (rel.get("tag_name") or "new").lstrip("vV")

    # Always fetched fresh: the cache is keyed by tag, and a tag that was
    # rebuilt kept serving the first build, which then failed the hash.
    if zip_url:
        z = net.download(zip_url, f"update-{tag}.zip", progress=progress,
                         force=True)
        with zipfile.ZipFile(z) as arc:
            member = next((n for n in arc.namelist()
                           if n.lower().endswith(".exe")), None)
            if not member:
                raise UpdateError("The release archive contains no executable.")
            base = member.rsplit("/", 1)[0] + "/" if "/" in member else ""
            folder = [n for n in arc.namelist()
                      if n.startswith(base + INTERNAL + "/") and not n.endswith("/")]
            if folder:
                # One-folder build: the .exe and everything under _internal,
                # kept together - the .exe alone cannot start.
                for n in folder + [member]:
                    # Member names come out of a downloaded archive, so they
                    # are somebody else's strings: a `../` in one writes
                    # outside the temporary folder, and it happens before the
                    # build checks below can reject the download (#79).
                    try:
                        dest = net.inside(workdir, n[len(base):])
                    except net.OutsideError as e:
                        raise UpdateError(
                            f"The release archive contains a path that writes "
                            f"outside the update folder - refusing it. ({e})"
                        ) from None
                    dest.parent.mkdir(parents=True, exist_ok=True)
                    with arc.open(n) as src, open(dest, "wb") as dst:
                        dst.write(src.read())
                out = workdir / Path(member).name
            else:
                out = workdir / Path(member).name
                with arc.open(member) as src, open(out, "wb") as dst:
                    dst.write(src.read())
    elif exe_url:
        got = net.download(exe_url, f"update-{tag}.exe", progress=progress,
                           force=True)
        out = workdir / got.name
        out.write_bytes(got.read_bytes())
    else:
        raise UpdateError("The release has no downloadable build.")

    # A one-folder build keeps its bulk in _internal; the exe alone is the
    # bootloader plus the app, a couple of MB. Judge the whole download.
    got = out.stat().st_size
    if (out.parent / INTERNAL).is_dir():
        got += sum(p.stat().st_size for p in (out.parent / INTERNAL).rglob("*")
                   if p.is_file())
    if got < MIN_BYTES:
        raise UpdateError(f"The downloaded build is only {got} "
                          f"bytes - refusing to install it.")
    if not _is_win64_pe(out):
        raise UpdateError("The downloaded file is not a 64-bit Windows "
                          "executable - refusing to install it.")
    # The release workflow publishes SHA256SUMS.txt next to the build. When
    # it is there, the executable must match it: a swapped or corrupted
    # download is refused rather than started. When it is missing (an older
    # release, or a hand-made one) the shape checks above still apply.
    if sums_url:
        try:
            sums = net.fetch_text(sums_url).decode("utf8", "replace")
        except Exception as e:
            raise UpdateError(f"Could not read SHA256SUMS.txt for the release "
                              f"({e}) - refusing to install an unverified build.") from e
        want = _expected_hash(sums, "dlss5-autopilot.exe")
        if not want:
            raise UpdateError("SHA256SUMS.txt does not list dlss5-autopilot.exe "
                              "- refusing to install an unverified build.")
        have = _sha256(out)
        if have != want:
            raise UpdateError(f"The downloaded build does not match the hash "
                              f"GitHub published ({have[:12]}... vs "
                              f"{want[:12]}...) - refusing to install it.")
    return out


def _expected_hash(sums: str, name: str) -> str | None:
    """The hash for `name` from a sha256sum-style listing (paths allowed)."""
    for line in sums.splitlines():
        parts = line.strip().split()
        if len(parts) >= 2 and parts[1].lstrip("*").replace("\\", "/").endswith(name):
            return parts[0].lower()
    return None


def _sha256(p: Path) -> str:
    h = hashlib.sha256()
    with open(p, "rb") as f:
        for chunk in iter(lambda: f.read(1 << 20), b""):
            h.update(chunk)
    return h.hexdigest()


def swap_script(current: Path, new_exe: Path) -> str:
    """The batch file that replaces `current` with `new_exe` once we exit.

    ping is the portable way to wait a moment in a .bat; the loop retries
    while the old process still holds the file handle. When the new build
    brings an _internal folder, the folder is swapped the same way - the old
    one kept as _internal.old beside the .old.exe, so the pair can be put
    back by hand.
    """
    old, old_int = old_build(current)
    new_int = new_exe.parent / INTERNAL
    cur_int = current.parent / INTERNAL
    lines = [
        "@echo off",
        # the script is UTF-8 and cmd reads it in the OEM code page (857 on a
        # Turkish Windows): a path with a non-ASCII letter never matched and
        # the update gave up after 30 tries ("Yeni klasor", 2.1.1 -> 3.0.0)
        "chcp 65001 >nul",
        "setlocal",
        f'set "TARGET={current}"',
        f'set "SOURCE={new_exe}"',
        f'set "BACKUP={old}"',
        "for /L %%i in (1,1,30) do (",
        "  ping -n 2 127.0.0.1 >nul",
        '  if exist "%BACKUP%" del /q "%BACKUP%" >nul 2>&1',
        '  move /y "%TARGET%" "%BACKUP%" >nul 2>&1 && goto swap',
        ")",
        "echo Could not replace the executable; it is still running.",
        "pause",
        "exit /b 1",
        ":swap",
    ]
    if new_int.is_dir():
        # The download is staged under %TEMP%, which may be another drive
        # than the install: cmd's `move` cannot move a directory across
        # drives (and reports success anyway), so the folder is copied with
        # xcopy and the copy is checked before anything is committed. The
        # exe is copied too, for the same reason; the old pair stays as
        # .old.exe + _internal.old until settle() removes it.
        lines += [
            f'if exist "{old_int}" rmdir /s /q "{old_int}" >nul 2>&1',
            f'if exist "{cur_int}" move /y "{cur_int}" "{old_int}" >nul 2>&1',
            f'xcopy "{new_int}" "{cur_int}\\" /E /I /Q /Y /H >nul 2>&1',
            f'if errorlevel 1 goto rollback',
            f'if not exist "{cur_int}\\*" goto rollback',
            'copy /y "%SOURCE%" "%TARGET%" >nul 2>&1',
            'if errorlevel 1 goto rollback',
            f'rmdir /s /q "{new_int}" >nul 2>&1',
            'del /q "%SOURCE%" >nul 2>&1',
            'goto done',
            ':rollback',
            f'if exist "{cur_int}" rmdir /s /q "{cur_int}" >nul 2>&1',
            f'if exist "{old_int}" move /y "{old_int}" "{cur_int}" >nul 2>&1',
            'if exist "%TARGET%" del /q "%TARGET%" >nul 2>&1',
            'move /y "%BACKUP%" "%TARGET%" >nul 2>&1',
            'echo The update could not be applied; the previous build was restored.',
            ':done',
        ]
    else:
        lines += [
            'copy /y "%SOURCE%" "%TARGET%" >nul 2>&1',
            'if not exist "%TARGET%" move /y "%BACKUP%" "%TARGET%" >nul 2>&1',
            'del /q "%SOURCE%" >nul 2>&1',
        ]
    if new_exe.parent.name.startswith(PREFIX):
        # Our own staging folder, now empty: rmdir without /s removes
        # nothing else, so a folder that still holds anything stays.
        lines.append(f'rmdir "{new_exe.parent}" >nul 2>&1')
    lines += [
        # The new build must start as a fresh top-level process, not as a
        # child of the onefile bootloader we were: without this its own
        # bootloader sees our _PYI_* variables and dies with "failed to
        # obtain executable path for parent process" (#136).
        'set "PYINSTALLER_RESET_ENVIRONMENT=1"',
        'start "" "%TARGET%"',
        'del /q "%~f0" >nul 2>&1',
    ]
    return "\r\n".join(lines) + "\r\n"


def clean_env() -> dict[str, str]:
    """Our environment minus PyInstaller's onefile bookkeeping.

    The onefile bootloader passes _PYI_* variables to the Python process it
    unpacks. Inherited by the swap script and then by the new exe, they made
    the new bootloader believe it was our child, and it quit with "Security
    validation failure: failed to obtain executable path for parent process"
    - every self-update relaunch died (#136). PYINSTALLER_RESET_ENVIRONMENT
    is PyInstaller's own switch for "start as a new top-level instance".
    """
    env = {k: v for k, v in os.environ.items()
           if not k.upper().startswith("_PYI_")}
    env["PYINSTALLER_RESET_ENVIRONMENT"] = "1"
    return env


# The version whose window has come up at least once on this machine.
SETTLED = "update_settled"


def old_build(current: Path) -> tuple[Path, Path]:
    """Where the swap keeps the previous build: the .exe and, for a
    one-folder build, its _internal folder."""
    return current.with_suffix(".old.exe"), current.parent / (INTERNAL + ".old")


def settle(version: str = "") -> list[Path]:
    """Remove the previous build once this one has proved it starts (#450).

    Called a few seconds after the main window is up. The first time a
    version gets here it only records that it did; the next start of the
    same version removes the .old.exe and _internal.old the swap left. So the
    old build is there for the whole of the new one's first run - long
    enough to notice a build that is broken and go back - and a new build
    that dies before its window appears never records itself, so the old
    one stays until one does. "Until the next update" left it there for
    good, and people read the leftover as a failed update.
    """
    from . import prefs
    current = running_exe()
    if current is None:
        return []
    version = version or update.VERSION
    if prefs.get(SETTLED) != version:
        prefs.set_(SETTLED, version)
        return []
    removed: list[Path] = []
    old, old_int = old_build(current)
    try:
        if old.is_file() and old != current:
            old.unlink()
            removed.append(old)
    except OSError:
        pass            # running, or held by a scanner: the next start tries again
    try:
        # Only once the .exe is gone: an old build somebody went back to and
        # is running right now needs its folder.
        if old_int.is_dir() and not old.exists():
            shutil.rmtree(old_int)
            removed.append(old_int)
    except OSError:
        pass
    return removed


def _swap_in_place(current: Path, new_exe: Path) -> None:
    """apply_and_restart's first way (the Rust twin's swap_in_place). Returns
    when it is not possible here; exits the process when it worked."""
    # The swap in this process, no script and no window (the Rust twin's
    # swap_in_place): a running .exe can be renamed, so the old build moves
    # aside to .old.exe, the new one is copied in and started, and this one
    # exits; the new one waits for this process (DLSS5_WAIT_PID). A folder
    # build, or a rename Windows refuses, goes to the hidden batch file.
    if (new_exe.parent / INTERNAL).is_dir():
        return
    old, _old_int = old_build(current)
    try:
        old.unlink(missing_ok=True)
        os.replace(current, old)
    except OSError:
        return
    try:
        shutil.copyfile(new_exe, current)
        env = clean_env()
        env["DLSS5_WAIT_PID"] = str(os.getpid())
        subprocess.Popen([str(current)], close_fds=True, cwd=str(current.parent), env=env,
                         stdin=subprocess.DEVNULL, stdout=subprocess.DEVNULL, stderr=subprocess.DEVNULL)
    except OSError as e:
        try:
            current.unlink(missing_ok=True)
            os.replace(old, current)
        except OSError:
            pass
        raise UpdateError(f"Could not put the new build in place ({e}).") from e
    try:
        new_exe.unlink()
    except OSError:
        pass
    os._exit(0)



def apply_and_restart(new_exe: Path) -> None:
    """Hand the swap to a helper batch file and quit so it can run."""
    current = running_exe()
    if current is None:
        raise UpdateError("Running from source, not a built executable - "
                          "nothing to replace.")
    if not Path(new_exe).is_file():
        # Staged more than a day ago and cleared since by another copy of
        # the tool (_prune_old_staging): say so, rather than restart into the
        # old build without a word.
        raise UpdateError("The downloaded update is no longer there - press "
                          "update again to fetch it.")

    _swap_in_place(current, Path(new_exe))

    bat = Path(tempfile.gettempdir()) / "dlss5-autopilot-update.bat"
    bat.write_text(swap_script(current, new_exe), encoding="utf8")

    # CREATE_NO_WINDOW alone: with DETACHED_PROCESS beside it Windows ignores
    # it, cmd runs with no console, and every ping in the wait loop opened a
    # visible window of its own (seen updating 2.1.1 -> 3.0.0)
    creation = 0x08000000                     # CREATE_NO_WINDOW
    subprocess.Popen(["cmd", "/c", str(bat)], creationflags=creation,
                     close_fds=True, cwd=str(Path(tempfile.gettempdir())),
                     env=clean_env())
    os._exit(0)
