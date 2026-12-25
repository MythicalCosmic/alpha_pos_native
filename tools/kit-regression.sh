#!/bin/bash
# The "no regressions" proof for one brand kit: builds the till as that kit from
# an older commit (default main) and from the working tree, renders both with
# --snapshot at the same moment (the demo's order times follow the wall clock)
# at 1024x768 and 1920x1080, and compares every picture to the pixel with
# tools/snapshot-diff.py. Exit 0 when no picture changed.
#
#   tools/kit-regression.sh sultan              # main vs the working tree
#   tools/kit-regression.sh shehir e9c89dc      # that commit vs the working tree
#
# Everything goes to target/regression/<kit>/ (base/, new/, diffs/). Both builds
# share this tree's target dir (the dependencies are built once); cargo names
# path crates by their place in the workspace, so the two trees would pick up
# each other's workspace crates: they are cleaned before and after the old
# build. ALPHA_POS_BUILD_LOCK=<file> runs every build and render under
# `flock <file>` (a shared machine); CARGO_BUILD_JOBS is honoured.
set -euo pipefail
kit=${1:?usage: tools/kit-regression.sh <smartfood|shehir|sultan> [base commit]}
ref=${2:-main}
root=$(cd "$(dirname "$0")/.." && pwd)
out=$root/target/regression/$kit
lock=()
[ -n "${ALPHA_POS_BUILD_LOCK:-}" ] && lock=(flock "$ALPHA_POS_BUILD_LOCK")
export CARGO_TARGET_DIR=$root/target
if [ "$kit" = smartfood ]; then unset ALPHA_POS_BRAND_KIT; else export ALPHA_POS_BRAND_KIT=$kit; fi
unset ALPHA_POS_BRAND_PACK
export ALPHA_POS_LANG=en
crates=(-p alpha-pos-core -p alpha-pos-api -p alpha-pos-print -p alpha-pos-link -p alpha-pos-reports -p alpha-pos)

rm -rf "$out" && mkdir -p "$out/src" "$out/base" "$out/new"
git -C "$root" archive "$ref" | tar -x -C "$out/src"

build() { # <source tree> <binary out>
  # No debug info for the app crate: faster, smaller, the pictures are the same.
  (cd "$1" && cargo build -p alpha-pos ${CARGO_BUILD_JOBS:+-j $CARGO_BUILD_JOBS} --quiet --config 'profile.dev.package.alpha-pos.debug=0')
  cp "$root/target/debug/alpha-pos" "$2"
}
echo "== $kit: $ref"
"${lock[@]}" bash -c "set -e; $(declare -f build); root=$root
  cd $out/src && cargo clean ${crates[*]} --quiet
  build $out/src $out/alpha-pos-base
  cd $out/src && cargo clean ${crates[*]} --quiet"
echo "== $kit: the working tree"
"${lock[@]}" bash -c "set -e; $(declare -f build); root=$root; build $root $out/alpha-pos-new"
echo "== $kit: rendering both"
"${lock[@]}" bash -c "
  for size in 1024x768 1920x1080; do
    $out/alpha-pos-base --snapshot $out/base --size \$size > /dev/null 2>&1 &
    $out/alpha-pos-new --snapshot $out/new --size \$size > /dev/null 2>&1 &
    wait
  done"
python3 "$root/tools/snapshot-diff.py" "$out/base" "$out/new" --diffs "$out/diffs"
