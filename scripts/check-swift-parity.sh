#!/usr/bin/env bash
# Fails when a Swift test has no Rust mirror tagged `// Swift: <File>.swift:<line> <name>`
# (or the older `// Swift: <File>.swift::<name>`) under crates/. When differing scanned files
# share a basename and test name, <File> must be the path relative to the app checkout.
# Usage: scripts/check-swift-parity.sh [path-to-a-pre-migration entrevoix-macos tree]
# Without a path, the Swift tests come from entrevoix-macos at $ENTREVOIX_MACOS_REF (default
# 1528354, the last commit before phase 2 removed them), read from the sibling git checkout.
set -euo pipefail

root=$(cd "$(dirname "$0")/.." && pwd)
main=$(cd "$root" && cd "$(git rev-parse --git-common-dir)/.." && pwd)
app=${1:-${ENTREVOIX_MACOS_DIR:-}}
if [ -z "$app" ]; then
  app=$(mktemp -d)
  trap 'rm -rf "$app"' EXIT
  git -C "$main/../entrevoix-macos" archive "${ENTREVOIX_MACOS_REF:-1528354}" Tests Vendor/entrevoix-shared/Tests \
    | tar -x -C "$app"
fi
allow="$root/scripts/swift-parity-allowlist.txt"
[ -d "$app/Tests/EntrevoixCoreTests" ] || { echo "app checkout not found: $app" >&2; exit 2; }
app=$(cd "$app" && pwd)

files=$(
  find "$app/Tests/EntrevoixCoreTests" "$app/Vendor/entrevoix-shared/Tests" -name '*.swift' 2>/dev/null
  for f in Features/ConnectionTestCoordinatorTests Infrastructure/NetworkSafetyTests \
    Infrastructure/ProviderRoutingAndCatalogTests Infrastructure/OpenAITextCleanupServiceTests \
    Infrastructure/OpenAITranscriptionServiceTests; do
    echo "$app/Tests/EntrevoixTests/$f.swift"
  done
)

# "path/File.swift:line name" for every XCTest `func test*` and every swift-testing `@Test`
# function, with the path relative to the app checkout.
tests=$(for f in $files; do
  awk -v file="${f#"$app"/}" '
    /@Test/ { pending = 1 }
    match($0, /func [A-Za-z0-9_]+/) {
      name = substr($0, RSTART + 5, RLENGTH - 5)
      if (pending || name ~ /^test/) print file ":" FNR " " name
      pending = 0
    }' "$f"
done | sort -u)

# "File.swift name" pairs found in several scanned files that are not byte-identical: a bare
# basename tag would cover every copy, so these need a tag naming the app-relative path.
ambiguous=$(while read -r loc name; do path=${loc%%:*}; echo "${path##*/} $name $path"; done <<<"$tests" |
  awk '{ key = $1 " " $2; paths[key] = paths[key] " " $3; count[key]++ }
    END { for (key in count) if (count[key] > 1) print key paths[key] }' |
  while read -r base name first rest; do
    for path in $rest; do cmp -s "$app/$first" "$app/$path" || { echo "$base $name"; break; }; done
  done)

# "File.swift name" (or "path/File.swift name") for every tag.
tags=$(grep -rhoE '// Swift: [A-Za-z0-9_./-]+\.swift(::|:[0-9]+ +)[A-Za-z0-9_]+' "$root/crates" |
  sed -E 's#// Swift: ([^:]+)(::|:[0-9]+ +)#\1 #' | sort -u)
allowed=$(sed -E 's/#.*//; /^[[:space:]]*$/d; s/[[:space:]]+$//' "$allow" | sort -u)
known=$(printf '%s\n%s\n' "$tags" "$allowed")

missing=0
while read -r loc name; do
  path=${loc%%:*}
  file=${path##*/}
  for key in "$path" "$file"; do
    [ "$key" = "$file" ] && grep -qxF "$file $name" <<<"$ambiguous" && break
    grep -qxF "$key $name" <<<"$known" && continue 2
  done
  echo "missing Rust mirror: $loc $name"
  missing=$((missing + 1))
done <<<"$tests"

echo "$(wc -l <<<"$tests" | tr -d ' ') Swift tests checked, $missing missing"
[ "$missing" -eq 0 ]
