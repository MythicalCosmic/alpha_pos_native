#!/bin/sh
# Cross-builds the Windows release exe of Alpha POS on Linux:
#
#   tools/build-windows.sh                              -> dist/windows/alpha-pos.exe
#   ALPHA_POS_BRAND_KIT=shehir tools/build-windows.sh   -> dist/windows/shehir/alpha-pos.exe
#   ALPHA_POS_BRAND_KIT=sultan tools/build-windows.sh   -> dist/windows/sultan/alpha-pos.exe
#
# ALPHA_POS_BRAND_KIT picks the cafe's brand kit (crates/app/src/brand.rs);
# without it the build is Smart Food's.
# Uses the isolated cross toolchain in ~/.local/share/alpha-pos-toolchain
# (rustup + llvm-mingw; its env.sh sets everything, nothing global). Another
# env.sh can be given with ALPHA_POS_TOOLCHAIN_ENV. The target comes from
# env.sh (x86_64-pc-windows-gnullvm); set ALPHA_POS_WIN_TARGET to build a
# different one, which then lands in dist/windows/<target>/.
set -eu
cd "$(dirname "$0")/.."

toolchain_env=${ALPHA_POS_TOOLCHAIN_ENV:-$HOME/.local/share/alpha-pos-toolchain/env.sh}
if [ ! -f "$toolchain_env" ]; then
    echo "build-windows: $toolchain_env not found (the Windows cross toolchain)" >&2
    exit 1
fi
requested_target=${ALPHA_POS_WIN_TARGET:-}
. "$toolchain_env"
target=${requested_target:-$ALPHA_POS_WIN_TARGET}

export CARGO_TARGET_DIR=target/windows
cargo build --release --target "$target" -p alpha-pos

kit=${ALPHA_POS_BRAND_KIT:-smartfood}
out=dist/windows
[ "$kit" = smartfood ] || out=$out/$kit
[ "$target" = "$ALPHA_POS_WIN_TARGET" ] || out=$out/$target
mkdir -p "$out"
cp "$CARGO_TARGET_DIR/$target/release/alpha-pos.exe" "$out/alpha-pos.exe"

# The exe must run on a bare Windows 10/11: only system DLLs, no MinGW runtime.
if llvm-objdump -p "$out/alpha-pos.exe" | grep -iE 'DLL Name: (libunwind|libc\+\+|libwinpthread|libgcc|libstdc)'; then
    echo "build-windows: $out/alpha-pos.exe needs a MinGW runtime DLL (see above)" >&2
    exit 1
fi

bytes=$(wc -c < "$out/alpha-pos.exe")
echo "$out/alpha-pos.exe  $(awk -v b="$bytes" 'BEGIN { printf "%.1f MiB (%d bytes)", b / 1048576, b }')  [$target, kit $kit]"
