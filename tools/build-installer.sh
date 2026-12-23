#!/bin/sh
# Builds the Windows installer on Linux:
#
#   tools/build-installer.sh                              -> dist/windows/AlphaPOS-Setup-<version>.exe
#   ALPHA_POS_BRAND_KIT=shehir tools/build-installer.sh   -> dist/windows/SehirCafe-AlphaPOS-Setup-<version>.exe
#   ALPHA_POS_BRAND_KIT=sultan tools/build-installer.sh   -> dist/windows/SultanTandir-AlphaPOS-Setup-<version>.exe
#
# Runs tools/build-windows.sh for the app exe, then builds crates/setup (its
# own workspace, see its Cargo.toml) with that exe inside, for the same target
# and with the same isolated toolchain.
set -eu
cd "$(dirname "$0")/.."

tools/build-windows.sh

toolchain_env=${ALPHA_POS_TOOLCHAIN_ENV:-$HOME/.local/share/alpha-pos-toolchain/env.sh}
requested_target=${ALPHA_POS_WIN_TARGET:-}
. "$toolchain_env"
target=${requested_target:-$ALPHA_POS_WIN_TARGET}
kit=${ALPHA_POS_BRAND_KIT:-smartfood}
case "$kit" in
    smartfood) name=AlphaPOS-Setup ;;
    shehir) name=SehirCafe-AlphaPOS-Setup ;;
    sultan) name=SultanTandir-AlphaPOS-Setup ;;
    *) echo "build-installer: ALPHA_POS_BRAND_KIT=$kit is not a brand kit (smartfood, shehir, sultan)" >&2; exit 1 ;;
esac
# Where build-windows.sh put the kit's exe; the installer lands in dist/windows.
exe_dir=dist/windows
[ "$kit" = smartfood ] || exe_dir=$exe_dir/$kit
out=dist/windows
[ "$target" = "$ALPHA_POS_WIN_TARGET" ] || { out=dist/windows/$target; exe_dir=$exe_dir/$target; }

# The app's version, e.g. "path+file:///.../crates/app#alpha-pos@0.1.0" -> 0.1.0
pkgid=$(cargo pkgid -p alpha-pos)
version=${pkgid##*[#@]}

export ALPHA_POS_EXE="$PWD/$exe_dir/alpha-pos.exe"
export ALPHA_POS_VERSION="$version"
export CARGO_TARGET_DIR="$PWD/target/windows"
cargo build --release --target "$target" --manifest-path crates/setup/Cargo.toml

setup="$out/$name-$version.exe"
cp "$CARGO_TARGET_DIR/$target/release/AlphaPOS-Setup.exe" "$setup"

if llvm-objdump -p "$setup" | grep -iE 'DLL Name: (libunwind|libc\+\+|libwinpthread|libgcc|libstdc)'; then
    echo "build-installer: $setup needs a MinGW runtime DLL (see above)" >&2
    exit 1
fi

bytes=$(wc -c < "$setup")
echo "$setup  $(awk -v b="$bytes" 'BEGIN { printf "%.1f MiB (%d bytes)", b / 1048576, b }')  [$target, Alpha POS $version, kit $kit]"
