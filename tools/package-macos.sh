#!/bin/bash
set -euo pipefail
cd "$(dirname "$0")/.."
target=aarch64-apple-darwin
export MACOSX_DEPLOYMENT_TARGET=12.0
export CARGO_TARGET_DIR="${CARGO_TARGET_DIR:-target}"
export DESK_CRITTER_RELEASE=1
cargo build --locked --release --target "$target"
version=$(sed -n 's/^version = "\(.*\)"/\1/p' Cargo.toml)
dist=${DIST_DIR:-dist}
mkdir -p "$dist"
dist=$(cd "$dist" && pwd)
root=$(mktemp -d "$dist/.macos.XXXXXX")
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
# The linker signs only the executable; seal the completed application bundle.
codesign --force --sign - "$app"
codesign --verify --deep --strict --verbose=2 "$app"
ln -s /Applications "$root/Applications"
name="desk-critter-$version-macos-arm64.dmg"
update="desk-critter-$version-macos-arm64-update.zip"
hdiutil create -ov -format UDZO -volname "Desk Critter" -srcfolder "$root" "$dist/$name"
hdiutil verify "$dist/$name"
ditto -c -k --keepParent "$app" "$root/$update"
mv -f "$root/$update" "$dist/$update"
unzip -tq "$dist/$update"
mkdir "$root/check"
ditto -x -k "$dist/$update" "$root/check"
unpacked="$root/check/Desk Critter.app"
codesign --verify --deep --strict --verbose=2 "$unpacked"
actual_version=$("$unpacked/Contents/MacOS/desk-critter" --version)
if [[ "$actual_version" != "desk-critter $version" ]]; then
    printf 'Expected desk-critter %s in the update ZIP, got %s\n' "$version" "$actual_version" >&2
    exit 1
fi
(cd "$dist" && shasum -a 256 "$name" "$update" > "$name.sha256")
