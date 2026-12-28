#!/bin/sh
# Makes the extension for each kind of browser in target/extension: a folder to load as it is, a zip for the stores, and
# with VERSION set one for the release on GitHub, in dist. Needs zip.
set -eu
cd "$(dirname "$0")"
out=../target/extension
rm -rf "$out"
for kind in chromium firefox; do
  mkdir -p "$out/$kind"
  cp -R _locales icons common.js git.js page.js background.js popup.html popup.css popup.js "$out/$kind/"
done
# a release's have its number, so it's plain which belong together
stamp() { sed "s/^  \"version\": \".*\"/  \"version\": \"${VERSION:-$(sed -n 's/^  "version": "\(.*\)",/\1/p' "$1")}\"/" "$1"; }
stamp manifest.firefox.json > "$out/firefox/manifest.json"
# Chrome's store gives an extension its own key and refuses one that has one
stamp manifest.json | grep -v '"key":' > "$out/chromium/manifest.json"
for kind in chromium firefox; do
  (cd "$out/$kind" && zip -qrX "../daleris-$kind.zip" .)
done
stamp manifest.json > "$out/chromium/manifest.json"
# Without the key a browser makes up an id, and Daleris doesn't answer an extension it doesn't know
if [ -n "${VERSION:-}" ]; then
  mkdir -p ../dist
  for kind in chromium firefox; do
    zip="$PWD/../dist/daleris-v$VERSION-browser-extension-$kind.zip"
    rm -f "$zip"
    (cd "$out/$kind" && zip -qrX "$zip" .)
  done
fi
