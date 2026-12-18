#!/bin/sh
# SPDX-License-Identifier: LGPL-2.0-or-later
# Build the library and command-line oracle from exactly the same sources.
set -eu
cd "$(dirname "$0")/.."
rev=$(cat reference/REVISION)
dest="$PWD/.reference/$rev"
if [ -f "$dest/libflame_reference.a" ] && [ -x "$dest/lame" ] &&
    [ -x "$dest/trace" ] && cmp -s reference/trace.sed "$dest/trace.sed" &&
    cmp -s reference/quant_trace.inc "$dest/quant_trace.inc" &&
    cmp -s reference/bitstream_trace.inc "$dest/bitstream_trace.inc" &&
    cmp -s reference/psy_trace.inc "$dest/psy_trace.inc" &&
    cmp -s reference/analysis.sed "$dest/analysis.sed"; then
    echo "FLAME $rev is already built."
    exit 0
fi
mkdir -p .reference
work=$(mktemp -d "$PWD/.reference/build.XXXXXX")
trap 'rm -rf "$work"' EXIT
git -C "$work" init -q
git -C "$work" fetch -q --depth=1 https://github.com/marcoarment/flame.git "$rev"
git -C "$work" checkout -q --detach "$rev"
(
    cd "$work/lame" &&
    chmod +x configure config.guess config.sub install-sh missing depcomp compile &&
    CFLAGS="-O3 -ffast-math -fomit-frame-pointer" ./configure \
        --disable-shared --enable-static --disable-decoder &&
    make -j"${JOBS:-4}"
) > "$work/build.log" 2>&1 || { tail -60 "$work/build.log" >&2; exit 1; }
mkdir -p "$dest"
cp "$work/lame/libmp3lame/.libs/libmp3lame.a" "$dest/libflame_reference.a"
cp "$work/COPYING" "$dest/"
cp "$work/lame/frontend/lame" "$dest/lame"
# Rebuild only the CLI used by the differential tests with trace points.
header="$work/lame/libmp3lame/flame_quant.h"
cp reference/quant_trace.inc reference/bitstream_trace.inc "$work/lame/libmp3lame/"
sed -f reference/trace.sed "$header" > "$work/instrumented.h"
mv "$work/instrumented.h" "$header"
# Some Makefiles miss the dependency of quantize.c on flame_quant.h.
# Force the trace build to compile the instrumented header.
rm -f "$work/lame/libmp3lame/quantize.lo"
mdct="$work/lame/libmp3lame/newmdct.c"
sed -f reference/analysis.sed "$mdct" > "$work/instrumented.c"
mv "$work/instrumented.c" "$mdct"
encoder="$work/lame/libmp3lame/encoder.c"
cp reference/psy_trace.inc "$work/lame/libmp3lame/"
sed '/mdct_sub48(gfc, inbuf/a\
#include "psy_trace.inc"
' "$encoder" > "$work/instrumented.c"
mv "$work/instrumented.c" "$encoder"
make -C "$work/lame" -j"${JOBS:-4}" > "$work/trace.log" 2>&1 || {
    tail -60 "$work/trace.log" >&2
    exit 1
}
cp "$work/lame/frontend/lame" "$dest/trace"
cp reference/trace.sed reference/quant_trace.inc reference/analysis.sed reference/psy_trace.inc reference/bitstream_trace.inc "$dest/"
echo "Built FLAME $rev in $dest"
