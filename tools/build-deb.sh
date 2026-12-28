#!/bin/sh
# Build the Linux package, dist/halyard_VERSION_amd64.deb.
# It runs on this system's version of Linux or newer, not older.
set -eu
cd "$(dirname "$0")/.."
version=$(sed -n 's/^version = "\(.*\)"/\1/p' Cargo.toml | head -1)
# Keep this computer's folder names out of the program.
export CARGO_TARGET_X86_64_UNKNOWN_LINUX_GNU_RUSTFLAGS="--remap-path-prefix=${CARGO_HOME:-$HOME/.cargo}/registry/src=crates --remap-path-prefix=$PWD=halyard"
CARGO_TARGET_DIR=target/package cargo build --release
exe=target/package/release/halyard
if grep -qaF "$HOME" "$exe"; then echo "The program still contains $HOME" >&2; exit 1; fi
libc=$(objdump -T "$exe" | grep -oE 'GLIBC_[0-9.]+' | sort -Vu | tail -1 | cut -d_ -f2)
root=$(mktemp -d); trap 'rm -rf "$root"' EXIT; chmod 755 "$root"
install -Dm755 "$exe" "$root/usr/bin/halyard"
install -Dm644 packaging/halyard.desktop "$root/usr/share/applications/halyard.desktop"
install -Dm644 assets/icon.png "$root/usr/share/icons/hicolor/256x256/apps/halyard.png"
install -Dm644 assets/icon.svg "$root/usr/share/icons/hicolor/scalable/apps/halyard.svg"
install -Dm644 assets/README.md "$root/usr/share/doc/halyard/fonts.md"
mkdir "$root/DEBIAN"
# The graphics and window libraries are loaded while running, so list them by hand.
cat > "$root/DEBIAN/control" <<C
Package: halyard
Version: $version
Architecture: amd64
Maintainer: Halyard <halyard@localhost>
Installed-Size: $(du -sk "$root/usr" | cut -f1)
Depends: libc6 (>= $libc), libgcc-s1, libegl1, libgl1, libx11-6, libx11-xcb1, libxcursor1, libxi6, libxkbcommon0, libxkbcommon-x11-0, libwayland-client0, libwayland-egl1
Recommends: cups-client
Section: net
Priority: optional
Description: Client for IBM i systems
 A 5250 terminal, SPOOL file viewer, IFS file browser and SQL tool.
C
mkdir -p dist
dpkg-deb --root-owner-group --build "$root" "dist/halyard_${version}_amd64.deb"
