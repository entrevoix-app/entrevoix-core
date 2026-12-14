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

# shortcut: uniffi 0.32.2's async callback helpers fail Swift 6 region isolation
# (closures passed to `Task` are not Sendable). 0.33 fixes it upstream; drop this patch
# when uniffi-bindgen-cs supports 0.33 and the workspace upgrades.
swift=$out/swift/entrevoix_ffi.swift
perl -0pi -e 's/(    lowerError: \@escaping \(E\) -> RustBuffer,\n.*\n\) \{\n)/$1    nonisolated(unsafe) let lowerError = lowerError\n/; s/(\) \{\n)(    (?:nonisolated\(unsafe\) let lowerError = lowerError\n    )?let task = Task \{\n)/$1    nonisolated(unsafe) let makeCall = makeCall, handleSuccess = handleSuccess, handleError = handleError\n$2/g' "$swift"
[ "$(grep -c 'nonisolated(unsafe) let makeCall' "$swift")" -eq 2 ] || {
	echo "generate-bindings: the Swift async-callback patch did not apply twice" >&2
	exit 1
}
echo "Bindings written to $out"
