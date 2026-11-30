#!/usr/bin/env bash
# Generates the 3840x2160 benchmark images under target/bench.
# Needs: magick (ImageMagick 7).
set -euo pipefail

ROOT="$(cd "$(dirname "${BASH_SOURCE[0]}")/.." && pwd)"
OUT="$ROOT/target/bench"
mkdir -p "$OUT"
cd "$OUT"

magick -seed 7 -size 3840x2160 plasma:fractal -depth 8 base.miff

magick base.miff -strip -quality 90 -sampling-factor 4:2:0 -interlace None 4k.jpg
magick base.miff -strip -quality 90 -sampling-factor 4:2:0 -interlace Plane 4k-prog.jpg
# The PNG speed target is measured on 8-bit RGB (ruling R9).
magick base.miff -strip -depth 8 PNG24:4k.png
rm base.miff

ls -l 4k.jpg 4k-prog.jpg 4k.png
