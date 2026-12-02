#!/bin/bash
set -euo pipefail
cd "$(dirname "$0")/.."
target=x86_64-pc-windows-gnu
export DESK_CRITTER_RELEASE=1
if [[ "${OS:-}" == Windows_NT ]]; then
    target=x86_64-pc-windows-msvc
    export RUSTFLAGS="${RUSTFLAGS:+$RUSTFLAGS }-C target-feature=+crt-static"
    cargo build --locked --release --target "$target"
    python=python
else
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
    cargo zigbuild --locked --release --target "$target"
    python=python3
fi
version=$(sed -n 's/^version = "\(.*\)"/\1/p' Cargo.toml)
dist=${DIST_DIR:-dist}
mkdir -p "$dist"
install -m 755 "${CARGO_TARGET_DIR:-target}/$target/release/desk-critter.exe" "$dist/desk-critter.exe"
name="desk-critter-$version-windows-x86_64.zip"
update="desk-critter-$version-windows-x86_64-update.exe"
cp "$dist/desk-critter.exe" "$dist/$update"
cd "$dist"
"$python" - "$name" "$update" <<'PY'
import hashlib
import sys
from pathlib import Path
from zipfile import ZIP_DEFLATED, ZipFile

package, update = sys.argv[1:]
executable = Path(update).read_bytes()
pe_offset = int.from_bytes(executable[0x3c:0x40], "little")
optional_header = pe_offset + 24
subsystem = int.from_bytes(executable[optional_header + 68:optional_header + 70], "little")
if (executable[:2] != b"MZ" or executable[pe_offset:pe_offset + 6] != b"PE\0\0\x64\x86"
        or subsystem != 2):  # IMAGE_SUBSYSTEM_WINDOWS_GUI
    raise SystemExit("Expected a Windows x64 GUI executable")
with ZipFile(package, "w", ZIP_DEFLATED, compresslevel=9) as archive:
    archive.write("desk-critter.exe")
with ZipFile(package) as archive:
    if archive.read("desk-critter.exe") != executable:
        raise SystemExit("Windows update EXE does not match the ZIP")
checksums = "".join(
    f"{hashlib.sha256(Path(name).read_bytes()).hexdigest()}  {name}\n"
    for name in (package, update)
)
Path(f"{package}.sha256").write_bytes(checksums.encode("ascii"))
PY
