#!/usr/bin/env bash
# What the published packages contain: the license and the notices of the code and data in them, and no
# research project, no Python runtime, no private file.
set -euo pipefail
cd "$(dirname "$0")/.."
root=$PWD
package_list=$(mktemp)
trap 'rm -f "$package_list"' EXIT
# The workspace's packages that are published, with their directories.
published=$(cargo metadata --offline --locked --no-deps --format-version 1 |
  jq -r '.packages[] | select(.publish != []) | "\(.name) \(.manifest_path | rtrimstr("/Cargo.toml"))"')
while read -r package directory; do
  cd "$directory"
  cargo package --list --allow-dirty --offline -p "$package" > "$package_list"
  for file in LICENSE THIRD_PARTY_NOTICES.md; do
    if ! grep -qx "$file" "$package_list"; then
      echo "The package $package has no $file: link it into its directory and name it in the manifest's include." >&2
      exit 1
    fi
  done
  if grep -E '^(CLAUDE\.md|TICKET_|docs/design/)' "$package_list"; then
    echo "Private project files entered the package $package." >&2
    exit 1
  fi
  if grep -E '^(phase2|results|reports|models|datasets|eval|engine|adapters)/|\.py$' "$package_list"; then
    echo "Research or Python files entered the package $package." >&2
    exit 1
  fi
  while IFS= read -r file; do
    if [[ -f "$file" ]] && head -n 1 "$file" | grep -qE '^#!.*python'; then
      echo "Python executable entered the package $package: $file" >&2
      exit 1
    fi
  done < "$package_list"
  cd "$root"
done <<< "$published"
# Written as `cargo publish --workspace` would write them, without compiling them again: this
# fails if one crate cannot name the versions of the others.
packages=()
while read -r package _; do packages+=(-p "$package"); done <<< "$published"
cargo package --quiet --no-verify --allow-dirty --offline "${packages[@]}"
