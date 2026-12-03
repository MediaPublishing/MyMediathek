#!/bin/bash
# Build MyMediathek.app and a drag-and-drop DMG (app + link to Applications).
#
#   packaging/macos.sh              # for this Mac's processor
#   UNIVERSAL=1 packaging/macos.sh  # Apple Silicon + Intel in one app
#                                   # (needs: rustup target add aarch64-apple-darwin x86_64-apple-darwin)
#   SIGN_ID="Developer ID Application: Name (TEAMID)" packaging/macos.sh
#                                   # signs with your Apple certificate instead of ad hoc
#
# Output: dist/MyMediathek.app and dist/MyMediathek-<version>.dmg
set -euo pipefail

cd "$(dirname "$0")/.."
NAME="MyMediathek"
BIN="my-mediathek"
VERSION="$(sed -n 's/^version = "\(.*\)"/\1/p' Cargo.toml | head -1)"
DIST="dist"
APP="$DIST/$NAME.app"
WORK="$DIST/.work"

rm -rf "$APP" "$WORK"
mkdir -p "$APP/Contents/MacOS" "$APP/Contents/Resources" "$WORK"

echo "Baue Version $VERSION …"
if [[ "${UNIVERSAL:-0}" == "1" ]]; then
  cargo build --locked --release --target aarch64-apple-darwin
  cargo build --locked --release --target x86_64-apple-darwin
  lipo -create \
    "target/aarch64-apple-darwin/release/$BIN" \
    "target/x86_64-apple-darwin/release/$BIN" \
    -output "$APP/Contents/MacOS/$NAME"
else
  cargo build --locked --release
  cp "target/release/$BIN" "$APP/Contents/MacOS/$NAME"
fi

echo "Erzeuge das App-Symbol …"
ICONSET="$WORK/$NAME.iconset"
mkdir -p "$ICONSET"
for size in 16 32 128 256 512; do
  sips -z "$size" "$size" assets/icon.png --out "$ICONSET/icon_${size}x${size}.png" >/dev/null
  double=$((size * 2))
  sips -z "$double" "$double" assets/icon.png --out "$ICONSET/icon_${size}x${size}@2x.png" >/dev/null
done
iconutil -c icns "$ICONSET" -o "$APP/Contents/Resources/$NAME.icns"
cp LICENSE "$APP/Contents/Resources/LICENSE.txt"

cat > "$APP/Contents/Info.plist" <<PLIST
<?xml version="1.0" encoding="UTF-8"?>
<!DOCTYPE plist PUBLIC "-//Apple//DTD PLIST 1.0//EN" "http://www.apple.com/DTDs/PropertyList-1.0.dtd">
<plist version="1.0">
<dict>
  <key>CFBundleName</key><string>$NAME</string>
  <key>CFBundleDisplayName</key><string>$NAME</string>
  <key>CFBundleIdentifier</key><string>app.mymediathek.desktop</string>
  <key>CFBundleExecutable</key><string>$NAME</string>
  <key>CFBundleIconFile</key><string>$NAME</string>
  <key>CFBundlePackageType</key><string>APPL</string>
  <key>CFBundleShortVersionString</key><string>$VERSION</string>
  <key>CFBundleVersion</key><string>$VERSION</string>
  <key>CFBundleDevelopmentRegion</key><string>de</string>
  <key>LSMinimumSystemVersion</key><string>11.0</string>
  <key>LSApplicationCategoryType</key><string>public.app-category.entertainment</string>
  <key>NSHighResolutionCapable</key><true/>
  <key>NSHumanReadableCopyright</key><string>MyMediathek</string>
</dict>
</plist>
PLIST

echo "Signiere …"
if [[ -n "${SIGN_ID:-}" ]]; then
  codesign --force --options runtime --timestamp --sign "$SIGN_ID" "$APP"
else
  codesign --force --options runtime --sign - "$APP"
fi
codesign --verify --deep --strict "$APP"

echo "Packe das DMG …"
STAGE="$WORK/dmg"
mkdir -p "$STAGE"
cp -R "$APP" "$STAGE/"
ln -s /Applications "$STAGE/Programme"
cp LICENSE "$STAGE/Lizenz (GPL-3.0).txt"
DMG="$DIST/$NAME-$VERSION.dmg"
rm -f "$DMG"
hdiutil create -volname "$NAME" -srcfolder "$STAGE" -ov -format UDZO "$DMG" >/dev/null
if [[ -n "${SIGN_ID:-}" ]]; then
  codesign --timestamp --sign "$SIGN_ID" "$DMG"
  codesign --verify --strict "$DMG"
fi
rm -rf "$WORK"

echo "Fertig:"
echo "  $APP"
echo "  $DMG"
