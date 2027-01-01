#!/bin/sh
# Build the portable Windows version, dist/halyard-VERSION-windows.zip: halyard.exe to run from any folder.
set -eu
cd "$(dirname "$0")/.."
version=$(sed -n 's/^version = "\(.*\)"/\1/p' Cargo.toml | head -1)
tools/build-windows.sh
# Without uninstall.exe, which is how the update check knows a copy that was installed.
cp assets/README.md dist/fonts.txt
rm -f "dist/halyard-$version-windows.zip"
python3 -m zipfile -c "dist/halyard-$version-windows.zip" dist/halyard.exe dist/fonts.txt
rm dist/fonts.txt
echo "Ready: dist/halyard-$version-windows.zip"
