#!/usr/bin/env bash
# Rasterize the whole sheet so each portrait keeps its 100-unit crop.
set -euo pipefail
cd "$(dirname "$0")"
tmp=$(mktemp -d)
trap 'rm -rf -- "$tmp"' EXIT
rsvg-convert -w 720 faces.svg | magick png:- -crop 144x144 +repage -strip "$tmp/%d.png"
mapfile -t ids < <(sed -n 's/.*<g id="\(fx-[^"]*\)".*/\1/p' faces.svg)
for i in "${!ids[@]}"; do
    magick "$tmp/$i.png" -colors 192 -strip -define png:compression-level=9 "${ids[i]}.png"
done
