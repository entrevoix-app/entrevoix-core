#!/bin/sh
# Builds entrevoix-ffi (release) and generates Swift and Kotlin bindings.
# Usage: scripts/generate-bindings.sh [out-dir]   (default: <target>/bindings)
# Outputs: <out>/swift/{entrevoix_ffi.swift,entrevoix_ffiFFI.h,entrevoix_ffiFFI.modulemap},
#          <out>/kotlin/uniffi/entrevoix_ffi/entrevoix_ffi.kt, and the libraries in
#          <target>/release (link libentrevoix_ffi.a by path: -l picks the dylib on macOS).
set -eu

root=$(cd "$(dirname "$0")/.." && pwd)
target=${CARGO_TARGET_DIR:-$root/target}
out=${1:-$target/bindings}
case $(uname) in
Darwin) library=$target/release/libentrevoix_ffi.dylib ;;
*) library=$target/release/libentrevoix_ffi.so ;;
esac

# Library mode runs `cargo metadata`, so stay inside the workspace.
cd "$root"
# The generator first: its feature set would otherwise overwrite the shipped libraries.
cargo build --release -p entrevoix-ffi --features bindgen --bin uniffi-bindgen
cargo build --release -p entrevoix-ffi --lib
bindgen=$target/release/uniffi-bindgen

rm -rf "$out/swift" "$out/kotlin"
"$bindgen" generate --library "$library" --language swift --out-dir "$out/swift"
"$bindgen" generate --library "$library" --language kotlin --no-format --out-dir "$out/kotlin"

swift=$out/swift/entrevoix_ffi.swift
perl -0pi "$root/scripts/patch-swift-bindings.pl" "$swift"
[ "$(grep -c 'let makeCall = makeCallBox.value' "$swift")" -eq 2 ] || {
	echo "generate-bindings: the Swift async-callback patch did not apply twice" >&2
	exit 1
}
echo "Bindings written to $out"
