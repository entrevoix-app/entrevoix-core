#!/bin/sh
# Builds a scratch SwiftPM package that imports EntrevoixFFI.
# Usage: scripts/smoke-consumer.sh '<.package(...) dependency>' <package identity>
# e.g.   scripts/smoke-consumer.sh '.package(path: "/path/to/entrevoix-core")' entrevoix-core
set -eu

dependency=$1
identity=$2
dir=$(mktemp -d)
trap 'rm -rf "$dir"' EXIT
mkdir -p "$dir/Sources/Smoke"
cat > "$dir/Package.swift" <<EOF
// swift-tools-version: 6.2
import PackageDescription

let package = Package(
    name: "Smoke",
    platforms: [.macOS(.v26)],
    dependencies: [$dependency],
    targets: [
        .executableTarget(
            name: "Smoke",
            dependencies: [.product(name: "EntrevoixFFI", package: "$identity")]
        )
    ]
)
EOF
printf 'import EntrevoixFFI\n\nprint("EntrevoixFFI imported")\n' > "$dir/Sources/Smoke/main.swift"
swift build --package-path "$dir"
