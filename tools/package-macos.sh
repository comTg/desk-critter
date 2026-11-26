#!/bin/bash
set -euo pipefail
cd "$(dirname "$0")/.."
target=aarch64-apple-darwin
export MACOSX_DEPLOYMENT_TARGET=12.0
export CARGO_TARGET_DIR="${CARGO_TARGET_DIR:-target}"
cargo build --locked --release --target "$target"
version=$(sed -n 's/^version = "\(.*\)"/\1/p' Cargo.toml)
mkdir -p dist
root=$(mktemp -d "$PWD/dist/.macos.XXXXXX")
trap 'rm -rf "$root"' EXIT
app="$root/Desk Critter.app"
mkdir -p "$app/Contents/MacOS" "$app/Contents/Resources"
install -m 755 "$CARGO_TARGET_DIR/$target/release/desk-critter" "$app/Contents/MacOS/desk-critter"
install -m 644 assets/icon/DeskCritter.icns "$app/Contents/Resources/DeskCritter.icns"
cat > "$app/Contents/Info.plist" <<PLIST
<?xml version="1.0" encoding="UTF-8"?>
<!DOCTYPE plist PUBLIC "-//Apple//DTD PLIST 1.0//EN" "http://www.apple.com/DTDs/PropertyList-1.0.dtd">
<plist version="1.0">
<dict>
    <key>CFBundleIdentifier</key><string>com.desktops.desk-critter</string>
    <key>CFBundleName</key><string>Desk Critter</string>
    <key>CFBundleDisplayName</key><string>Desk Critter</string>
    <key>CFBundleExecutable</key><string>desk-critter</string>
    <key>CFBundleIconFile</key><string>DeskCritter.icns</string>
    <key>CFBundlePackageType</key><string>APPL</string>
    <key>CFBundleShortVersionString</key><string>$version</string>
    <key>CFBundleVersion</key><string>$version</string>
    <key>LSMinimumSystemVersion</key><string>$MACOSX_DEPLOYMENT_TARGET</string>
    <key>LSUIElement</key><true/>
    <key>NSHighResolutionCapable</key><true/>
</dict>
</plist>
PLIST
plutil -lint "$app/Contents/Info.plist"
ln -s /Applications "$root/Applications"
name="desk-critter-$version-macos-arm64.dmg"
hdiutil create -ov -format UDZO -volname "Desk Critter" -srcfolder "$root" "dist/$name"
hdiutil verify "dist/$name"
(cd dist && shasum -a 256 "$name" > "$name.sha256")
