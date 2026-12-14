#!/usr/bin/env bash
# Build the log doctor's wasm (site/doctor/doctor.wasm) and its build stamp.
#
#   bash rust/crates/logdoctor/build-wasm.sh [OUT_DIR]
#
# OUT_DIR defaults to site/doctor. Works in Git Bash on Windows and on the
# Ubuntu runner (pages-doctor in .github/workflows/doctor.yml).
#
# The diagnosis is built for wasm32-wasip1: it reads its folder through
# std::fs, and the page's WASI shim (site/doctor/wasi.js) answers from
# memory. Two crates under it do not compile for wasm (windows-sys's structs
# exist for x86/x86_64/aarch64 only; rustls-native-certs has no store
# there), and neither is used on wasm, so the build runs in a COPY of the
# workspace with both patched to the stand-ins in wasm/stubs. The real
# workspace, its Cargo.lock and its target folder are never touched.
#
# ring (under rustls) compiles a little C: clang is needed (LLVM on
# Windows, the runner's clang on Ubuntu).
set -euo pipefail

HERE="$(cd "$(dirname "${BASH_SOURCE[0]}")" && pwd)"
RUST="$(cd "$HERE/../.." && pwd)"
SRC="$(cd "$RUST/.." && pwd)"
OUT="${1:-$SRC/site/doctor}"
BASE="${DOCTOR_STAGE:-${RUNNER_TEMP:-${TMPDIR:-/tmp}}/dlss5-doctor-stage}"
# the crates embed files from beside rust/ (include_bytes!("../../../../lang/..")
# and shaders/): the stage keeps that layout, rust/ inside it, those beside
STAGE="$BASE/rust"
TARGET_DIR="${DOCTOR_TARGET_DIR:-$STAGE-target}"

CHANNEL="$(sed -n 's/^channel = "\(.*\)"/\1/p' "$RUST/rust-toolchain.toml")"
rustup target add wasm32-wasip1 --toolchain "$CHANNEL" >/dev/null

rm -rf "$BASE"
mkdir -p "$STAGE/crates"
for d in lang shaders; do
  cp -r "$RUST/../$d" "$BASE/$d"
done
cp "$RUST/Cargo.toml" "$RUST/Cargo.lock" "$RUST/rust-toolchain.toml" "$STAGE/"
for c in "$RUST"/crates/*/; do
  name="$(basename "$c")"
  mkdir -p "$STAGE/crates/$name"
  # sources only: a crate's own target/ or build output stays behind
  (cd "$c" && tar --exclude=./target -cf - .) | (cd "$STAGE/crates/$name" && tar -xf -)
done
# Only the doctor and what it pulls in: the window's crates (eframe and the
# rest) ask windows-sys for features the stand-in does not have.
sed -i 's|^members = \["crates/\*"\]|members = ["crates/logdoctor"]|' "$STAGE/Cargo.toml"
grep -q '^members = \["crates/logdoctor"\]' "$STAGE/Cargo.toml" || { echo "build-wasm.sh: the workspace members line moved"; exit 1; }
cat >> "$STAGE/Cargo.toml" <<'EOF'

# added by crates/logdoctor/build-wasm.sh for the wasm build only
[patch.crates-io]
windows-sys = { path = "crates/logdoctor/wasm/stubs/windows-sys" }
rustls-native-certs = { path = "crates/logdoctor/wasm/stubs/rustls-native-certs" }
EOF

if [ -z "${CC_wasm32_wasip1:-}" ]; then
  if command -v clang >/dev/null 2>&1; then
    export CC_wasm32_wasip1=clang
  elif [ -x "/c/Program Files/LLVM/bin/clang.exe" ]; then
    export CC_wasm32_wasip1="C:/Program Files/LLVM/bin/clang.exe"
    export AR_wasm32_wasip1="C:/Program Files/LLVM/bin/llvm-ar.exe"
  fi
fi
if [ -z "${AR_wasm32_wasip1:-}" ] && command -v llvm-ar >/dev/null 2>&1; then
  export AR_wasm32_wasip1=llvm-ar
fi

export DLSS5_REPORTS="$SRC/_tools/reports"
(cd "$STAGE" && CARGO_TARGET_DIR="$TARGET_DIR" cargo build --release --target wasm32-wasip1 -p dlss5-logdoctor --lib)

mkdir -p "$OUT"
cp "$TARGET_DIR/wasm32-wasip1/release/dlss5_logdoctor.wasm" "$OUT/doctor.wasm"

# What the page says it runs: the version, the commit and the day.
VERSION="$(sed -n 's/^version = "\(.*\)"/\1/p' "$RUST/Cargo.toml" | head -1)"
COMMIT="${GITHUB_SHA:-$(git -C "$SRC" rev-parse HEAD 2>/dev/null || echo unknown)}"
DIRTY=""
if [ -z "${GITHUB_SHA:-}" ] && ! git -C "$SRC" diff --quiet -- rust 2>/dev/null; then DIRTY="+local changes"; fi
cat > "$OUT/build.json" <<EOF
{"version": "$VERSION", "commit": "${COMMIT:0:7}$DIRTY", "built": "$(date -u +%Y-%m-%d)"}
EOF
echo "doctor.wasm: $(wc -c < "$OUT/doctor.wasm") bytes -> $OUT"
