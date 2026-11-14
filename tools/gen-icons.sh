#!/bin/sh
# Regenerates ui/icons.slint from the SVGs in assets/icons.
cd "$(dirname "$0")/.." || exit 1
{
  echo "// Generated from assets/icons (Lucide, ISC licence: assets/icons/LICENSE-lucide.txt)."
  echo "// Add an SVG there and run tools/gen-icons.sh."
  echo "export global Icons {"
  for f in assets/icons/*.svg; do
    n=$(basename "$f" .svg)
    echo "    out property <image> $n: @image-url(\"../assets/icons/$n.svg\");"
  done
  echo "}"
} > ui/icons.slint
