#!/bin/bash
set -euo pipefail
cd "$(dirname "$0")/.."
target=x86_64-pc-windows-gnu
# GNU dlltool does not quote its assembler's temporary filenames.
if [[ -z "${CARGO_TARGET_DIR:-}" ]]; then
    CARGO_TARGET_DIR=$(mktemp -d /tmp/desk-critter-windows.XXXXXX)
    trap 'rm -rf "$CARGO_TARGET_DIR"' EXIT
else
    mkdir -p "$CARGO_TARGET_DIR"
    CARGO_TARGET_DIR=$(cd "$CARGO_TARGET_DIR" && pwd)
fi
if [[ "$CARGO_TARGET_DIR" == *" "* ]]; then
    echo "Set CARGO_TARGET_DIR to a path without spaces for GNU dlltool." >&2
    exit 1
fi
export CARGO_TARGET_DIR
if [[ "${OS:-}" == Windows_NT ]]; then
    cargo build --locked --release --target "$target"
else
    cargo zigbuild --locked --release --target "$target"
fi
version=$(sed -n 's/^version = "\(.*\)"/\1/p' Cargo.toml)
mkdir -p dist
install -m 755 "$CARGO_TARGET_DIR/$target/release/desk-critter.exe" dist/desk-critter.exe
name="desk-critter-$version-windows-x86_64.zip"
(cd dist && zip -FS -9 -j "$name" desk-critter.exe && shasum -a 256 "$name" desk-critter.exe > "$name.sha256")
unzip -t "dist/$name"
