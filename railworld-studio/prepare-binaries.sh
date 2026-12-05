#!/bin/sh
# Builds railworld and railgen and puts them where the app's bundle takes them from: binaries/<name>-<target triple>.
#
#   ./prepare-binaries.sh [target triple]    (default: this machine's)
#
# Run before `cargo tauri build` (and before a first `cargo build` of the app: Tauri checks that they are there).
set -eu
cd "$(dirname "$0")"
TARGET=${1:-$(rustc -vV | sed -n 's/^host: //p')}
EXE=""
case "$TARGET" in *windows*) EXE=".exe" ;; esac
mkdir -p binaries
for crate in railworld railgen; do
  cargo build --release --locked --manifest-path "../$crate/Cargo.toml" --target "$TARGET"
  cp "../$crate/target/$TARGET/release/$crate$EXE" "binaries/$crate-$TARGET$EXE"
done
ls -la binaries
