#!/bin/sh
# SPDX-License-Identifier: LGPL-2.0-or-later
# Build a standalone static directory, including the corresponding Rust sources.
set -eu
cd "$(dirname "$0")/.."
cargo build --release --locked --offline --target wasm32-unknown-unknown -p granule-wasm
out=target/web
mkdir -p "$out"
cp "${CARGO_TARGET_DIR:-target}/wasm32-unknown-unknown/release/granule_wasm.wasm" "$out/granule.wasm"
cp web/*.mjs web/index.html web/style.css web/mark.svg NOTICE.md LICENSING.md "$out/"
cp COPYING "$out/COPYING.txt"
export COPYFILE_DISABLE=1
tar --exclude=.DS_Store --exclude=__pycache__ -czf "$out/source.tar.gz" Cargo.toml Cargo.lock src examples tests docs wasm web reference scripts \
  README.md COPYING LICENSING.md NOTICE.md SECURITY.md CHANGELOG.md
