#!/bin/sh
# Fails when line coverage of apple/Sources/EntrevoixKit is under the gate (default 85%).
# Run after: ENTREVOIX_CORE_LOCAL=1 swift test --enable-code-coverage
# Usage: scripts/check-kit-coverage.sh [min-percent]
set -eu

root=$(cd "$(dirname "$0")/.." && pwd)
min=${1:-85}
bin=$(cd "$root" && swift build --show-bin-path)
profdata=$bin/codecov/default.profdata
# One bundle per test target (swiftbuild) or one entrevoix-corePackageTests bundle (older
# SwiftPM); coverage is the union over all of them.
set --
for bundle in "$bin"/*.xctest; do
	[ -d "$bundle" ] || continue
	exe=$bundle/Contents/MacOS/$(basename "$bundle" .xctest)
	# llvm-cov takes the first binary positionally and the others with -object.
	if [ $# -eq 0 ]; then set -- "$exe"; else set -- "$@" -object "$exe"; fi
done
[ $# -gt 0 ] || { echo "no .xctest bundle in $bin; run swift test --enable-code-coverage first"; exit 1; }

report=$(xcrun llvm-cov report "$@" -instr-profile="$profdata" -- "$root/apple/Sources/EntrevoixKit")
echo "$report"
# TOTAL columns: regions missed cover functions missed cover lines missed cover ...
echo "$report" | awk -v min="$min" '$1 == "TOTAL" {
	pct = 100 * ($8 - $9) / $8
	printf "EntrevoixKit line coverage: %.2f%% (gate %s%%)\n", pct, min
	found = 1
	exit pct < min
} END { if (!found) { print "no TOTAL line in llvm-cov report"; exit 1 } }'
