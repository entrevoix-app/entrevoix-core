#!/bin/sh
# Builds target/apple/EntrevoixCoreFFI.xcframework (static library) and refreshes the
# committed Swift bindings in apple/Sources/EntrevoixFFI.
# shortcut: host architecture only (Apple silicon), like the app's release build; add
# x86_64 and iOS slices with lipo / extra -library entries when phase 3 needs them.
set -eu

root=$(cd "$(dirname "$0")/.." && pwd)
target=${CARGO_TARGET_DIR:-$root/target}
out=$target/apple
framework=$out/EntrevoixCoreFFI.xcframework
# Match the app's minimum macOS, or C objects (aws-lc) target the build host and ld warns.
export MACOSX_DEPLOYMENT_TARGET=${MACOSX_DEPLOYMENT_TARGET:-26.0}

"$root/scripts/generate-bindings.sh" "$target/bindings"

rm -rf "$out/headers" "$framework"
mkdir -p "$out/headers"
cp "$target/bindings/swift/entrevoix_ffiFFI.h" "$out/headers/"
cp "$target/bindings/swift/entrevoix_ffiFFI.modulemap" "$out/headers/module.modulemap"
xcodebuild -create-xcframework \
	-library "$target/release/libentrevoix_ffi.a" \
	-headers "$out/headers" \
	-output "$framework" >/dev/null
cp "$target/bindings/swift/entrevoix_ffi.swift" "$root/apple/Sources/EntrevoixFFI/entrevoix_ffi.swift"
echo "Built $framework"
