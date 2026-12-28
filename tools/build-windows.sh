#!/bin/sh
# Build halyard.exe, check it, and only then put it in dist/.
set -eu
cd "$(dirname "$0")/.."
export CARGO_TARGET_DIR=target/windows
# Keep this computer's folder names out of the program. Adds to .cargo/config.toml.
export CARGO_TARGET_X86_64_PC_WINDOWS_GNU_RUSTFLAGS="--remap-path-prefix=${CARGO_HOME:-$HOME/.cargo}/registry/src=crates --remap-path-prefix=$PWD=halyard"
cargo build --release --target x86_64-pc-windows-gnu
exe=target/windows/x86_64-pc-windows-gnu/release/halyard.exe
rm -f dist/halyard.exe
python3 tools/check_exe.py "$exe"
if grep -qaF "$HOME" "$exe"; then echo "The program still contains $HOME" >&2; exit 1; fi
mkdir -p dist
cp "$exe" dist/halyard.exe
echo "Ready: dist/halyard.exe"
