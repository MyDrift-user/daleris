#!/usr/bin/env bash
# Makes logo.png, the two .ico files and the MSI wizard's pictures from the SVGs here. Tempo is the logo; tabs is the other
# one people can choose. The -small ones are drawn for up to 24 pixels. Needs rsvg-convert and ImageMagick.
set -euo pipefail
here=$(cd "$(dirname "$0")" && pwd)
assets=$(dirname "$here")
work=$(mktemp -d)
trap 'rm -rf "$work"' EXIT

icon() { # name, file
    local files=()
    for s in 16 20 24 32 40 48 64 128 256; do
        local svg="$here/$1.svg"
        [ "$s" -le 24 ] && svg="$here/$1-small.svg"
        rsvg-convert -w "$s" -h "$s" "$svg" -o "$work/$1-$s.png"
        files+=("$work/$1-$s.png")
    done
    magick "${files[@]}" "$assets/$2"
}
icon tempo icon.ico
icon tabs icon-tabs.ico
rsvg-convert -w 512 -h 512 "$here/tempo.svg" -o "$assets/logo.png"

# the wizard's first and last page have a panel on the left, the others a strip at the top
rsvg-convert -w 116 -h 116 "$here/tempo.svg" -o "$work/panel.png"
magick -size 493x312 xc:white \( -size 164x312 gradient:'#eef2f8-#d9e1ec' \) -composite "$work/panel.png" -geometry +24+98 -composite -type truecolor "BMP3:$assets/installer-dialog.bmp"
rsvg-convert -w 44 -h 44 "$here/tempo.svg" -o "$work/strip.png"
magick -size 493x58 xc:white "$work/strip.png" -geometry +440+7 -composite -type truecolor "BMP3:$assets/installer-banner.bmp"
