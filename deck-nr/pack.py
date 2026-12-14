"""Zip a folder reproducibly: <folder> <out.zip>. Entries are <folder name>/<path>, sorted, dated 2026-01-01, deflated."""
import os, sys, zipfile

src, out = sys.argv[1], sys.argv[2]
top = os.path.basename(os.path.normpath(src))
names = []
for d, _, files in os.walk(src):
    for f in files:
        full = os.path.join(d, f)
        names.append(os.path.relpath(full, src).replace(os.sep, "/"))
with zipfile.ZipFile(out, "w", zipfile.ZIP_DEFLATED, compresslevel=9) as z:
    for n in sorted(names):
        info = zipfile.ZipInfo(f"{top}/{n}", date_time=(2026, 1, 1, 0, 0, 0))
        info.compress_type = zipfile.ZIP_DEFLATED
        info.external_attr = 0o644 << 16
        with open(os.path.join(src, n), "rb") as fh:
            z.writestr(info, fh.read(), compresslevel=9)
print(f"{out}: {len(names)} files")
