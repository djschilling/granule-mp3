# Upstream review for Granule

Granule is an independent Rust port of [FLAME at 7f495df](https://github.com/marcoarment/flame/tree/7f495df1fab3872e51bdd28ddcdc6dec3a5777c1). FLAME builds on the LAME encoder. The [notices](../NOTICE.md) identify the contributors, the version and the changes. The port and tests were developed with extensive AI assistance.

## Source correspondence

The [0.6.0 release](https://github.com/djschilling/granule-mp3/releases/tag/v0.6.0) pairs six CLI archives with `granule-0.6.0-source.tar.gz` and checksums. The [npm archive](https://www.npmjs.com/package/granule-mp3/v/0.6.0) includes the WebAssembly source. The [Python source distribution](https://pypi.org/project/granule-mp3/0.6.0/#files) includes the Rust encoder and Python adapter. The wheels include the license and third-party notices.

The [0.5.1 release](https://github.com/djschilling/granule-mp3/releases/tag/v0.5.1) pairs the six CLI builds with `granule-0.5.1-source.tar.gz` and `SHA256SUMS`. The [npm archive](https://www.npmjs.com/package/granule-mp3/v/0.5.1) includes the matching Rust and WebAssembly sources. The fix for quiet passages is in Rust. The pinned C reference is unchanged.

The [0.5.0 release](https://github.com/djschilling/granule-mp3/releases/tag/v0.5.0) includes `granule-0.5.0-source.tar.gz` and `SHA256SUMS`. Each CLI archive identifies its source revision in `BUILD.txt`. The [npm package](https://www.npmjs.com/package/granule-mp3/v/0.5.0) includes the source for its WebAssembly module in `source.tar.gz`. The [browser demo](browser.md) provides its own matching source archive because it is deployed from `main`.

All six 0.5.0 binaries use [commit e9e5e48](https://github.com/djschilling/granule-mp3/commit/e9e5e48c85f0a3b789c510d988a4b22fe55ab971). The Apple Silicon binary was built locally with rustc 1.100.0 because the hosted macOS ARM64 runner was unavailable. The five other binaries came from the [tag build](https://github.com/djschilling/granule-mp3/actions/runs/51106283144) with rustc 1.100.1. The pending workflow was stopped after those five jobs passed. The release was assembled with `scripts/package.py`. The [Windows installation tests](https://github.com/djschilling/granule-mp3/actions/runs/51108903729) used the published ZIP files.

Granule 0.1.0 was published on 2026-12-18 from [commit bfa1fee](https://github.com/djschilling/granule-mp3/commit/bfa1fee238eb3084286a22e7233d8f61b8130cb8). The [GitHub release](https://github.com/djschilling/granule-mp3/releases/tag/v0.1.0) includes the matching `granule-0.1.0-source.tar.gz` and `SHA256SUMS`. The archive contains the native implementation and the code used to reproduce the comparisons. The optional [development setup](https://github.com/djschilling/granule-mp3/blob/v0.1.0/CONTRIBUTING.md) downloads the pinned C tree separately.

| Upstream source in libmp3lame | Granule implementation |
|---|---|
| lame.c, util.c | [Sample rate selection](../src/lib.rs) and [input resampling](../src/resample.rs) |
| newmdct.c, encoder.c | [Analysis](../src/analysis/mod.rs), [filterbank](../src/analysis/filterbank.rs) and [MDCT](../src/analysis/mdct.rs) |
| fft.c, fft_pvt.h | [FFT and Hartley transform](../src/psycho/fft.rs) |
| psymodel.c, presets.c, util.c, quantize_pvt.c | [Psychoacoustics](../src/psycho/mod.rs) and [hearing thresholds](../src/psycho/hearing.rs) |
| encoder.c, lame.c, quantize.c, flame_quant.h | [Stereo selection](../src/stereo/mod.rs) and [band weights](../src/stereo/weights.rs) |
| reservoir.c, flame_quant.h | [Reservoir](../src/reservoir.rs), [planning](../src/planner.rs) and [streaming](../src/encoder.rs) |
| flame_quant.h, quantize_pvt.c, takehiro.c | [Quantization](../src/quantize/mod.rs), [coefficient refinement](../src/quantize/rdoq.rs) and [Huffman search](../src/quantize/huffman.rs) |
| tables.c, bitstream.c | [Code lengths](../src/quantize/lengths.rs), [codewords](../src/bitstream/codes.rs) and [bitstream](../src/bitstream/mod.rs) |

## Open upstream questions

1. Read the [LAME distribution note](https://github.com/marcoarment/flame/blob/7f495df1fab3872e51bdd28ddcdc6dec3a5777c1/lame/LICENSE) alongside [COPYING](../COPYING). LAME asks for changes back under the LGPL. Its [patch tracker](https://sourceforge.net/p/lame/patches/) is one possible channel for applicable C patches. Confirm how to handle a separate Rust port. Record what was actually shared and when.
2. The full notices from [fft.c](https://github.com/marcoarment/flame/blob/7f495df1fab3872e51bdd28ddcdc6dec3a5777c1/lame/libmp3lame/fft.c#L1-L39) and [fft_pvt.h](https://github.com/marcoarment/flame/blob/7f495df1fab3872e51bdd28ddcdc6dec3a5777c1/lame/libmp3lame/fft_pvt.h#L1-L7) appear in [the Rust source](../src/psycho/fft.rs) and [NOTICE.md](../NOTICE.md#fft-and-hartley-transform). A [LAME maintainer acknowledged the uncertainty in November 2026](https://sourceforge.net/p/lame/mailman/message/59436779/). Check for updates and obtain qualified review if the rights remain unclear.

For future releases, keep the exact source revision and archive, checksums, license, attribution, this correspondence table and comparison instructions available alongside the binaries. Record any public upstream discussion in the release notes. Do not include private correspondence without permission.

## GitHub license display

The [FLAME grant](https://github.com/marcoarment/flame/blob/7f495df1fab3872e51bdd28ddcdc6dec3a5777c1/README.md#license) and both Cargo manifests use [LGPL-2.0-or-later](https://spdx.org/licenses/LGPL-2.0-or-later.html). Keep the upstream license text intact. GitHub may show “Other” while support for LGPL 2.0 is [under discussion](https://github.com/github/choosealicense.com/issues/946). The README badge states the project's declared license independently of automatic detection.
