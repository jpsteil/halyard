#!/bin/sh
# Build the Windows installer, dist/halyard-setup-VERSION.exe. Needs the nsis package.
set -eu
cd "$(dirname "$0")/.."
command -v makensis >/dev/null || { echo "Install NSIS first: sudo apt install nsis" >&2; exit 1; }
version=$(sed -n 's/^version = "\(.*\)"/\1/p' Cargo.toml | head -1)
tools/build-windows.sh
makensis -V2 -WX "-DVERSION=$version" packaging/halyard.nsi
echo "Ready: dist/halyard-setup-$version.exe"
