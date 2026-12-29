#!/bin/bash
# Builds the macOS release files into dist/. Needs VERSION and NAME (macos-arm64 or macos-x64). With DALERIS_NIGHTLY it's
# the nightly build.
set -euo pipefail
. installer/names.sh

base="$ID-v$VERSION-$NAME"
mkdir -p dist
mkdir -p target/package
cp target/release/daleris "target/package/$ID"
cp "target/package/$ID" "dist/$base"
tar czf "dist/$base.tar.gz" -C target/package "$ID" -C "$PWD" LICENSE THIRD-PARTY-NOTICES.txt

work=$(mktemp -d)
app="$work/root/$APP.app"
mkdir -p "$app/Contents/MacOS" "$app/Contents/Resources"
cp "target/package/$ID" "$app/Contents/MacOS/"
cp LICENSE THIRD-PARTY-NOTICES.txt "$app/Contents/Resources/"
sed "s/__VERSION__/$VERSION/g; s/>Daleris</>$APP</; s/>daleris</>$ID</; s/mydrift-user\.daleris</mydrift-user.$ID</" installer/macos/Info.plist > "$app/Contents/Info.plist"

set_dir="$work/icon.iconset"
mkdir "$set_dir"
for s in 16 32 64 128 256; do sips -z "$s" "$s" "$ART/logo.png" --out "$set_dir/$s.png" >/dev/null; done
cp "$set_dir/16.png" "$set_dir/icon_16x16.png"
cp "$set_dir/32.png" "$set_dir/icon_16x16@2x.png"
cp "$set_dir/32.png" "$set_dir/icon_32x32.png"
cp "$set_dir/64.png" "$set_dir/icon_32x32@2x.png"
cp "$set_dir/128.png" "$set_dir/icon_128x128.png"
cp "$set_dir/256.png" "$set_dir/icon_128x128@2x.png"
cp "$set_dir/256.png" "$set_dir/icon_256x256.png"
rm "$set_dir"/{16,32,64,128,256}.png
iconutil -c icns -o "$app/Contents/Resources/icon.icns" "$set_dir"

# Apple Silicon refuses to start a program with no signature at all, so sign it without an identity.
codesign --force --sign - "$app"

mkdir "$work/scripts"
sed "s/Daleris\.app/$APP.app/" installer/macos/scripts/postinstall > "$work/scripts/postinstall"
chmod +x "$work/scripts/postinstall"

# Otherwise the installer "upgrades" any copy it finds elsewhere on the disk instead of using /Applications.
pkgbuild --analyze --root "$work/root" "$work/component.plist"
plutil -replace 0.BundleIsRelocatable -bool NO "$work/component.plist"
pkgbuild --root "$work/root" --component-plist "$work/component.plist" --install-location /Applications \
  --scripts "$work/scripts" \
  --identifier "io.github.mydrift-user.$ID" --version "$VERSION" "dist/$base.pkg"

ln -s /Applications "$work/root/Applications"
# hdiutil now and then fails on a busy CI machine with "Resource busy".
for try in 1 2 3; do
  hdiutil create -volname "$APP" -srcfolder "$work/root" -format UDZO -ov "dist/$base.dmg" && exit 0
  sleep 10
done
exit 1
