#!/usr/bin/env bash
# Builds dlss5-deck-nr-runtime-v<version>.zip: TheAutomatic's DLSSNR-AMD (https://github.com/TheAutomatic/DLSSNR-AMD),
# branch dlssnr_rdna2_port_evaluation at a pinned commit, plus deck-nr/decknr-rdna2-vit-gemm.patch, built by upstream's
# own Windows package script (Ubuntu 24.04, mingw-w64). Under Proton the Deck runs this Windows build.
# usage: deck-nr/build.sh <version> <out dir>    (from the repository root; needs the apt packages in release.yml)
# Writes <out dir>/dlss5-deck-nr-runtime-v<version>.zip and .zip.sha256; prints the hash.
set -euo pipefail
VERSION="$1"
OUT="$(realpath -m "$2")"
HERE="$(cd "$(dirname "$0")" && pwd)"
UPSTREAM=https://github.com/TheAutomatic/DLSSNR-AMD.git
COMMIT=17816daac5fddc69b01c66f3bcdd2e78650f7594
WORK="$(mktemp -d)"
NAME="dlss5-deck-nr-runtime-v${VERSION}"

if [ -n "${DECKNR_BUILT_TREE:-}" ]; then
    # an upstream tree already patched and built (testing the packing alone); it must be at the pinned commit
    UP="$DECKNR_BUILT_TREE"
    [ "$(git -C "$UP" rev-parse HEAD)" = "$COMMIT" ] || { echo "::error::$UP is not at $COMMIT"; exit 1; }
else
    UP="$WORK/up"
    git clone -q "$UPSTREAM" "$UP"
    git -C "$UP" checkout -q "$COMMIT"
    [ "$(git -C "$UP" rev-parse HEAD)" = "$COMMIT" ] || { echo "::error::upstream is not at $COMMIT"; exit 1; }
    git -C "$UP" apply --whitespace=nowarn "$HERE/decknr-rdna2-vit-gemm.patch"
    (cd "$UP" && bash fetch_deps.sh --windows && NR_JOBS="$(nproc)" bash windows/build/build_package.sh)
fi
cd "$UP"

PKG="$(ls windows/package/DLSSNR-AMD-Vulkan-Windows-*-x86_64.zip)"
[ "$(echo "$PKG" | wc -l)" = 1 ] || { echo "::error::expected one x86_64 package, got: $PKG"; exit 1; }
mkdir -p "$WORK/unz" "$WORK/$NAME"
python3 -m zipfile -e "$PKG" "$WORK/unz"
# upstream's zip holds one top folder; ours holds its contents directly
TOP="$(find "$WORK/unz" -mindepth 1 -maxdepth 1)"
if [ "$(echo "$TOP" | wc -l)" = 1 ] && [ -d "$TOP" ]; then cp -a "$TOP/." "$WORK/$NAME/"; else cp -a "$WORK/unz/." "$WORK/$NAME/"; fi
# upstream's Linux model tools (python3, standard library only): the model is made on the Deck from the user's own DLL
cp -a linux/package/model-tools "$WORK/$NAME/model-tools-linux"
rm -rf "$WORK/$NAME/model-tools-linux/__pycache__"
# upstream's licence and notice at the top, next to our credits line
for f in LICENSE NOTICE THIRD_PARTY.md; do cp "$UP/$f" "$WORK/$NAME/$f"; done
grep -q 'decknr ViT GEMM Kernels' "$WORK/$NAME/NOTICE" || { echo "::error::NOTICE lacks the patch's section"; exit 1; }
cp "$HERE/CREDITS.txt" "$HERE/decknr-rdna2-vit-gemm.patch" "$WORK/$NAME/"
echo "upstream $UPSTREAM $COMMIT; package $(basename "$PKG")" > "$WORK/$NAME/SOURCE.txt"

# never an NVIDIA file
if find "$WORK/$NAME" -type f \( -iname 'nvngx_dlssnr*.dll' -o -name 'CC_SMALL_FP8*.bin' -o -name 'CC_SILVER_AARDWOLD*.bin' \) | grep -q .; then
    echo "::error::the package holds an NVIDIA file"; exit 1
fi
# the kernels this package was patched for
find "$WORK/$NAME" -name 'g_gemmdkres1.spv' | grep -q . || { echo "::error::the decknr kernels are missing"; exit 1; }

mkdir -p "$OUT"
# the same bytes from the same files: sorted names, one fixed date, no extra fields
python3 "$HERE/pack.py" "$WORK/$NAME" "$OUT/$NAME.zip"
cd "$OUT"
sha256sum "$NAME.zip" > "$NAME.zip.sha256"
cat "$NAME.zip.sha256"
