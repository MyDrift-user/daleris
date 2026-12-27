#!/bin/sh
# Makes the extension for each kind of browser in target/extension: a folder to load as it is, and a zip for the stores.
# Needs zip.
set -eu
cd "$(dirname "$0")"
out=../target/extension
rm -rf "$out"
for kind in chromium firefox; do
  mkdir -p "$out/$kind"
  cp -R _locales icons common.js git.js page.js background.js popup.html popup.css popup.js "$out/$kind/"
done
cp manifest.firefox.json "$out/firefox/manifest.json"
# Chrome's store gives an extension its own key and refuses one that has one
grep -v '"key":' manifest.json > "$out/chromium/manifest.json"
for kind in chromium firefox; do
  (cd "$out/$kind" && zip -qrX "../daleris-$kind.zip" .)
done
cp manifest.json "$out/chromium/manifest.json"
