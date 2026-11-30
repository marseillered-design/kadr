#!/bin/bash
# Kadr.app and the .dmg from the Rust build (target/release/kadr), the same layout and names as the Qt version's
# so copies installed from either update into each other. Usage (from rust/): packaging/macos.sh 1.5.0 AppleSilicon
# Needs: iconutil, codesign, hdiutil (macOS), create-dmg (brew), python3 with PySide6 for the window background.
set -euo pipefail
VER="${1:-0.0.0}"
ARCH="${2:-AppleSilicon}"
cd "$(dirname "$0")/.."
ICONS=../icons
APP=target/pkg/Kadr.app
rm -rf target/pkg && mkdir -p "$APP/Contents/MacOS" "$APP/Contents/Resources"
cp target/release/kadr "$APP/Contents/MacOS/Kadr"

# the icon: every size macOS asks for, from the PNGs in icons/
SET=target/pkg/kadr.iconset
mkdir -p "$SET"
for s in 16 32 128 256 512; do
  cp "$ICONS/kadr-$s.png" "$SET/icon_${s}x${s}.png"
  cp "$ICONS/kadr-$((s * 2)).png" "$SET/icon_${s}x${s}@2x.png"
done
iconutil -c icns "$SET" -o "$APP/Contents/Resources/kadr.icns"

cat > "$APP/Contents/Info.plist" <<EOF
<?xml version="1.0" encoding="UTF-8"?>
<!DOCTYPE plist PUBLIC "-//Apple//DTD PLIST 1.0//EN" "http://www.apple.com/DTDs/PropertyList-1.0.dtd">
<plist version="1.0"><dict>
  <key>CFBundleName</key><string>Kadr</string>
  <key>CFBundleDisplayName</key><string>Kadr</string>
  <key>CFBundleIdentifier</key><string>app.kadr</string>
  <key>CFBundleExecutable</key><string>Kadr</string>
  <key>CFBundleIconFile</key><string>kadr</string>
  <key>CFBundlePackageType</key><string>APPL</string>
  <key>CFBundleShortVersionString</key><string>$VER</string>
  <key>CFBundleVersion</key><string>$VER</string>
  <key>LSMinimumSystemVersion</key><string>11.0</string>
  <key>LSUIElement</key><true/>
  <key>NSHighResolutionCapable</key><true/>
  <key>NSMicrophoneUsageDescription</key><string>Kadr records your voice with the screen when you turn the microphone on.</string>
  <key>CFBundleDocumentTypes</key><array><dict>
    <key>CFBundleTypeName</key><string>Image</string>
    <key>CFBundleTypeRole</key><string>Viewer</string>
    <key>LSHandlerRank</key><string>Alternate</string>
    <key>LSItemContentTypes</key><array><string>public.image</string></array>
  </dict></array>
</dict></plist>
EOF
# no paid Apple certificate: an ad-hoc signature (Apple Silicon refuses unsigned programs)
codesign --force --deep --sign - "$APP"

# the disk image: "drag Kadr to Applications", same window as the Qt version
python3 ../qt/tools/dmg_background.py
BG=../qt/build
tiffutil -cathidpicheck "$BG/dmg-background.png" "$BG/dmg-background@2x.png" -out target/pkg/dmg-background.tiff
mkdir -p target/pkg/dmgsrc && cp -R "$APP" target/pkg/dmgsrc/
DMG="target/pkg/Kadr-macOS-$ARCH.dmg"
if ! create-dmg --volname "Kadr" --background target/pkg/dmg-background.tiff --window-pos 200 120 \
     --window-size 660 448 --icon-size 112 --icon "Kadr.app" 165 170 --hide-extension "Kadr.app" \
     --app-drop-link 495 170 "$DMG" target/pkg/dmgsrc/; then
  echo "create-dmg failed, plain image with an Applications link instead"
  rm -f "$DMG"
  ln -s /Applications target/pkg/dmgsrc/Applications
  hdiutil create -volname Kadr -srcfolder target/pkg/dmgsrc -ov -format UDZO "$DMG"
fi
hdiutil convert "$DMG" -format ULMO -o target/pkg/small.dmg && mv -f target/pkg/small.dmg "$DMG"
ls -la "$DMG"
