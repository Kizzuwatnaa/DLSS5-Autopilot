"""Release check (memory dlss5-update-runs-for-real). End-to-end: a running exe in a folder with a non-ASCII name replaces itself
with the new app the way the update button does, with no window of its own."""
import ctypes
import hashlib
import shutil
import subprocess
import tempfile
import time
from ctypes import wintypes
from pathlib import Path

R = Path(r"C:/Users/Mustafa/Desktop/dlss 5/src/rust/target/release")
u = ctypes.windll.user32
k = ctypes.windll.kernel32


def windows():
    out = []

    @ctypes.WINFUNCTYPE(ctypes.c_bool, wintypes.HWND, wintypes.LPARAM)
    def cb(h, _):
        if u.IsWindowVisible(h):
            n = u.GetWindowTextLengthW(h)
            b = ctypes.create_unicode_buffer(n + 1)
            u.GetWindowTextW(h, b, n + 1)
            out.append(b.value)
        return True
    u.EnumWindows(cb, 0)
    return set(out)


def sha(p):
    return hashlib.sha256(Path(p).read_bytes()).hexdigest()


d = Path(tempfile.gettempdir()) / "Yeni klas\u00f6r upd \u015f\u0131"
shutil.rmtree(d, ignore_errors=True)
d.mkdir()
target = d / "dlss5-autopilot.exe"
shutil.copy(R / "examples" / "swaptest.exe", target)
stage = Path(tempfile.mkdtemp(prefix="dlss5-autopilot-update-"))
new = stage / "dlss5-autopilot.exe"
shutil.copy(R / "dlss5-autopilot.exe", new)
want = sha(new)
before = windows()
p = subprocess.Popen([str(target), str(new)])
seen = set()
end = time.time() + 30
while time.time() < end:
    seen |= windows() - before
    time.sleep(0.15)
print("exit code of the old build:", p.wait(5))
print("new windows:", sorted(seen))
print("target is the new build:", sha(target) == want)
print("old kept as .old.exe:", (d / "dlss5-autopilot.old.exe").is_file())
print("staged copy removed:", not new.exists())
ps = ("[Console]::OutputEncoding=[Text.Encoding]::UTF8; Get-CimInstance Win32_Process -Filter \"Name='dlss5-autopilot.exe'\""
      " | ForEach-Object { '' + $_.ProcessId + '|' + $_.ExecutablePath }")
lines = subprocess.run(["powershell", "-NoProfile", "-Command", ps], capture_output=True).stdout.decode("utf-8", "replace")
mine = [ln.split("|")[0] for ln in lines.splitlines() if str(d).lower() in ln.lower()]
print("new build running from the folder:", bool(mine))
for pid in mine:
    subprocess.run(["taskkill", "/pid", pid, "/f"], capture_output=True)
time.sleep(1)
shutil.rmtree(d, ignore_errors=True)
shutil.rmtree(stage, ignore_errors=True)
