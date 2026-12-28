#!/bin/bash
# Build MyMediathek.app and a drag-and-drop DMG (app + link to Applications).
#
#   packaging/macos.sh                                    # auto-uses installed Developer ID if present
#   UNIVERSAL=1 packaging/macos.sh                        # Apple Silicon + Intel in one app
#   SIGN_ID="Developer ID Application: ..." packaging/macos.sh
#   NOTARY_PROFILE="MyMediathek" packaging/macos.sh       # submits DMG to Apple notarization & staples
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

# Auto-select an installed Developer ID Application certificate when SIGN_ID is not set.
if [[ -z "${SIGN_ID+x}" ]]; then
  AUTO_ID="$(security find-identity -v -p codesigning 2>/dev/null | sed -n 's/.*"\(Developer ID Application: [^"]*\)".*/\1/p' | head -1 || true)"
  SIGN_ID="${AUTO_ID:--}"
fi

rm -rf "$APP" "$WORK"
mkdir -p "$APP/Contents/MacOS" "$APP/Contents/Resources" "$WORK"

export MACOSX_DEPLOYMENT_TARGET="${MACOSX_DEPLOYMENT_TARGET:-11.0}"

# Keep the build machine's home directory out of Rust source locations.
export RUSTFLAGS="${RUSTFLAGS:-} --remap-path-prefix=$HOME=/build"
echo "Baue Version $VERSION …"
if [[ "${UNIVERSAL:-0}" == "1" ]]; then
  if [[ -d "/opt/homebrew/opt/rustup/bin" ]]; then
    export PATH="/opt/homebrew/opt/rustup/bin:$PATH"
  fi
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
  <key>NSAppTransportSecurity</key><dict><key>NSAllowsLocalNetworking</key><true/></dict>
</dict>
</plist>
PLIST

SIGN_FLAGS=(--force --deep --options runtime)
if [[ "$SIGN_ID" != "-" ]]; then
  SIGN_FLAGS+=(--timestamp)
fi

echo "Signiere App mit: $SIGN_ID …"
codesign "${SIGN_FLAGS[@]}" --sign "$SIGN_ID" "$APP"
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
rm -rf "$WORK"

if [[ "$SIGN_ID" != "-" ]]; then
  echo "Signiere DMG mit sicherem Zeitstempel …"
  codesign --force --timestamp --sign "$SIGN_ID" "$DMG"
  codesign --verify --verbose=2 "$DMG"
fi

if [[ -n "${NOTARY_PROFILE:-}" ]]; then
  if [[ "$SIGN_ID" == "-" ]]; then
    echo "Fehler: Für die Notarisierung wird ein Developer-ID-Zertifikat benötigt." >&2
    exit 1
  fi
  echo "Reiche DMG zur Apple-Notarisierung ein (Profil: $NOTARY_PROFILE) …"
  xcrun notarytool submit "$DMG" --keychain-profile "$NOTARY_PROFILE" --wait
  echo "Hefte Notarisierungs-Ticket an (Stapling) …"
  xcrun stapler staple "$DMG"
  xcrun stapler validate "$DMG"
  xcrun stapler staple "$APP"
  xcrun stapler validate "$APP"
  spctl -a -t open --context context:primary-signature -v "$DMG"
  spctl -a -t exec -vv "$APP"
fi

echo "Fertig:"
echo "  $APP"
echo "  $DMG"
