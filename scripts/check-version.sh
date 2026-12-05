#!/usr/bin/env bash
# Checks that the Rust workspace, the web app and the changelog agree on the version.
set -euo pipefail
cd "$(dirname "$0")/.."
cargo_v=$(sed -n '/^\[workspace.package\]/,/^\[/{s/^version = "\(.*\)"/\1/p}' Cargo.toml)
web_v=$(sed -n 's/^  "version": "\(.*\)",/\1/p' apps/web/package.json)
fail=0
if [ "$cargo_v" != "$web_v" ]; then
  echo "version mismatch: Cargo.toml $cargo_v, apps/web/package.json $web_v"; fail=1
fi
if ! grep -q "^## \[$cargo_v\] - " CHANGELOG.md; then
  echo "CHANGELOG.md has no '## [$cargo_v] - <date>' section"; fail=1
fi
if ! grep -q "^## \[Unreleased\]" CHANGELOG.md; then
  echo "CHANGELOG.md has no '## [Unreleased]' section"; fail=1
fi
[ $fail -eq 0 ] && echo "version $cargo_v OK"
exit $fail
