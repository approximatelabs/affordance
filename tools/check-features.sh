#!/usr/bin/env bash
# Each crate with tests, tested alone (`cargo test -p affordance-vm`), needs the same features of
# its dependencies as the whole workspace does. Where they differ, Cargo compiles the dependency
# and every crate above it a second time. crates/test-support/Cargo.toml evens them out.
set -euo pipefail
cd "$(dirname "$0")/.."
# The resolved packages with their features, one a line. The arguments choose what is built.
resolved() {
  cargo tree --offline --locked -e normal,build,dev --prefix none -f '{p} [{f}]' "$@" | sed 's/ (\*)$//' | sort -u
}
whole=$(resolved --workspace)
failed=0
for manifest in $(grep -l '^affordance-test-support.workspace' Cargo.toml crates/*/Cargo.toml); do
  crate=$(sed -n '/^\[package\]/,/^name/s/^name = "\(.*\)"/\1/p' "$manifest")
  alone=$(comm -23 <(resolved -p "$crate") <(echo "$whole"))
  [ -z "$alone" ] && continue
  echo "$crate, tested alone, needs other features than the whole workspace does:" >&2
  while read -r name version features; do
    echo "  $name $version $features (the workspace: $(echo "$whole" | grep "^$name $version " | sed 's/.*\[/[/' | tr '\n' ' '))" >&2
  done <<< "$alone"
  failed=1
done
[ "$failed" = 0 ] || echo "Name the missing features in crates/test-support/Cargo.toml." >&2
exit "$failed"
