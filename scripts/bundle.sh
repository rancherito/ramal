#!/bin/sh
# Compila en release y arma dist/Ramal.app (firma local, solo para este equipo).
set -e
cd "$(dirname "$0")/.."
cargo build --release
VERSION=$(sed -n 's/^version = "\(.*\)"/\1/p' Cargo.toml | head -1)
# macOS guarda los íconos por nombre y versión: si no cambian, el Dock sigue
# mostrando el anterior.
BUILD=$(date +%Y%m%d.%H%M)
ICON=Ramal-$(cksum < assets/Ramal.icns | cut -d' ' -f1)
APP=dist/Ramal.app
rm -rf "$APP"
mkdir -p "$APP/Contents/MacOS" "$APP/Contents/Resources"
cp target/release/ramal "$APP/Contents/MacOS/ramal"
cp assets/Ramal.icns "$APP/Contents/Resources/$ICON.icns"
cat > "$APP/Contents/Info.plist" <<PLIST
<?xml version="1.0" encoding="UTF-8"?>
<!DOCTYPE plist PUBLIC "-//Apple//DTD PLIST 1.0//EN" "http://www.apple.com/DTDs/PropertyList-1.0.dtd">
<plist version="1.0"><dict>
  <key>CFBundleName</key><string>Ramal</string>
  <key>CFBundleDisplayName</key><string>Ramal</string>
  <key>CFBundleIdentifier</key><string>io.github.rancherito.ramal</string>
  <key>CFBundleExecutable</key><string>ramal</string>
  <key>CFBundleIconFile</key><string>$ICON</string>
  <key>CFBundlePackageType</key><string>APPL</string>
  <key>CFBundleShortVersionString</key><string>$VERSION</string>
  <key>CFBundleVersion</key><string>$BUILD</string>
  <key>CFBundleDevelopmentRegion</key><string>es</string>
  <key>LSMinimumSystemVersion</key><string>11.0</string>
  <key>LSApplicationCategoryType</key><string>public.app-category.developer-tools</string>
  <key>NSHighResolutionCapable</key><true/>
  <key>NSSupportsAutomaticGraphicsSwitching</key><true/>
</dict></plist>
PLIST
codesign --force --sign - "$APP" 2>/dev/null
du -sh "$APP"
