#!/usr/bin/env bash
# Fails when a Swift test has no Rust mirror tagged `// Swift: <File>.swift:<line> <name>`
# (or the older `// Swift: <File>.swift::<name>`) under crates/.
# Usage: scripts/check-swift-parity.sh [path-to-entrevoix-macos checkout]
set -euo pipefail

root=$(cd "$(dirname "$0")/.." && pwd)
main=$(cd "$root" && cd "$(git rev-parse --git-common-dir)/.." && pwd)
app=${1:-${ENTREVOIX_MACOS_DIR:-$main/../entrevoix-macos-rust}}
allow="$root/scripts/swift-parity-allowlist.txt"
[ -d "$app/Tests/EntrevoixCoreTests" ] || { echo "app checkout not found: $app" >&2; exit 2; }

files=$(
  find "$app/Tests/EntrevoixCoreTests" "$app/Vendor/entrevoix-shared/Tests" -name '*.swift' 2>/dev/null
  for f in Features/ConnectionTestCoordinatorTests Infrastructure/NetworkSafetyTests \
    Infrastructure/ProviderRoutingAndCatalogTests Infrastructure/OpenAITextCleanupServiceTests \
    Infrastructure/OpenAITranscriptionServiceTests; do
    echo "$app/Tests/EntrevoixTests/$f.swift"
  done
)

# "File.swift:line name" for every XCTest `func test*` and every swift-testing `@Test` function.
tests=$(for f in $files; do
  awk -v file="$(basename "$f")" '
    /@Test/ { pending = 1 }
    match($0, /func [A-Za-z0-9_]+/) {
      name = substr($0, RSTART + 5, RLENGTH - 5)
      if (pending || name ~ /^test/) print file ":" FNR " " name
      pending = 0
    }' "$f"
done | sort -u)

# "File.swift name" for every tag.
tags=$(grep -rhoE '// Swift: [A-Za-z0-9_]+\.swift(::|:[0-9]+ +)[A-Za-z0-9_]+' "$root/crates" |
  sed -E 's#// Swift: ([^:]+)(::|:[0-9]+ +)#\1 #' | sort -u)
allowed=$(sed -E 's/#.*//; /^[[:space:]]*$/d; s/[[:space:]]+$//' "$allow" | sort -u)

missing=0
while read -r loc name; do
  file=${loc%%:*}
  grep -qxF "$file $name" <<<"$tags" && continue
  grep -qxF "$file $name" <<<"$allowed" && continue
  echo "missing Rust mirror: $loc $name"
  missing=$((missing + 1))
done <<<"$tests"

echo "$(wc -l <<<"$tests" | tr -d ' ') Swift tests checked, $missing missing"
[ "$missing" -eq 0 ]
