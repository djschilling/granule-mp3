#!/bin/sh
# SPDX-License-Identifier: LGPL-2.0-or-later
# Stage the actual demo build, the ESM entry points and corresponding source.
set -eu
cd "$(dirname "$0")/.."
./scripts/build-web.sh
out=target/npm
mkdir -p "$out"
version=$(sed -n 's/^version = "\([^"]*\)"/\1/p' Cargo.toml)
test -n "$version"
sed "s/@VERSION@/$version/" npm/package.json.in > "$out/package.json"
cp npm/*.mjs npm/*.d.mts npm/README.md "$out/"
for file in granule.wasm encoder.mjs COPYING.txt LICENSING.md NOTICE.md source.tar.gz; do
  cp "target/web/$file" "$out/"
done
(cd "$out" && npm pack --ignore-scripts --offline --silent)
