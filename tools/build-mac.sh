#!/bin/sh
# Build the Mac disk image, dist/halyard-VERSION.dmg, for Apple Silicon and Intel.
# Runs on a Mac only: GitHub does it, see .github/workflows/mac.yml.
set -eu
cd "$(dirname "$0")/.."
[ "$(uname)" = Darwin ] || { echo "This needs a Mac" >&2; exit 1; }
version=$(sed -n 's/^version = "\(.*\)"/\1/p' Cargo.toml | head -1)
export MACOSX_DEPLOYMENT_TARGET=11.0 CARGO_TARGET_DIR=target/mac
# Keep this computer's folder names out of the program.
export RUSTFLAGS="--remap-path-prefix=${CARGO_HOME:-$HOME/.cargo}/registry/src=crates --remap-path-prefix=$PWD=halyard"
cargo build --release --locked --target aarch64-apple-darwin --target x86_64-apple-darwin
root=$(mktemp -d); trap 'rm -rf "$root"' EXIT
app="$root/Halyard.app"
mkdir -p "$app/Contents/MacOS" "$app/Contents/Resources"
exe="$app/Contents/MacOS/halyard"
lipo -create -output "$exe" target/mac/aarch64-apple-darwin/release/halyard target/mac/x86_64-apple-darwin/release/halyard
lipo "$exe" -verify_arch arm64 x86_64
if grep -qaF "$HOME" "$exe"; then echo "The program still contains $HOME" >&2; exit 1; fi
sed "s/@VERSION@/$version/" packaging/Info.plist > "$app/Contents/Info.plist"
plutil -lint "$app/Contents/Info.plist"
cp assets/icon.icns "$app/Contents/Resources/icon.icns"
cp assets/README.md "$app/Contents/Resources/fonts.md"
# No Apple developer account, so this names no publisher. Apple Silicon refuses to run a program with no signature at all.
codesign --force --sign - "$app"
codesign --verify --strict "$app"
ln -s /Applications "$root/Applications"
mkdir -p dist
hdiutil create -quiet -ov -volname Halyard -srcfolder "$root" -format UDZO "dist/halyard-$version.dmg"
echo "Ready: dist/halyard-$version.dmg"
