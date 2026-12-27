# Changelog

## 0.6.0

Granule 0.6.0 adds parallel batch encoding, a Python package, JavaScript podcast metadata and local recovery for browser recordings. In our tests, the encoded audio matched 0.5.1 byte for byte on the same target across all 48 CBR profiles.

- **CLI** · Use `granule --batch output --jobs auto *.wav` to encode independent files concurrently. Set a limit with `--jobs N`. Results stay in input order. Without `--jobs`, files run one at a time.
- **Python** · Install with `python -m pip install granule-mp3` for [WAV, RF64 and streaming PCM](https://github.com/djschilling/granule-mp3/blob/v0.6.0/python/README.md). The optional NumPy extra adds array input. Both serial and parallel encoding support podcast metadata.
- **JavaScript and WebAssembly** · Add [ID3v2.4 metadata](https://github.com/djschilling/granule-mp3/blob/v0.6.0/docs/browser.md#podcast-metadata), JPEG or PNG covers and chapter markers to WAV and PCM streams.
- **Browser** · [Record locally](https://djschilling.github.io/granule-mp3/) with optional chapter markers and direct saving in supported browsers. A local recovery copy is enabled by default where available. After a crash the last few seconds and unfinished tags may be missing.
- **Performance** · On an M5 Pro, 21 single-file cases took 4.9% less time serially and 8.7% less time with four threads than in 0.5.1. The four-thread encoder reached 2.25× the throughput of single-threaded FLAME. See [measurements and regressions](https://github.com/djschilling/granule-mp3/blob/v0.6.0/benchmarks/v0.6.0/README.md#release-comparison).

[CLI and source](https://github.com/djschilling/granule-mp3/releases/tag/v0.6.0) · [crates.io](https://crates.io/crates/granule-mp3/0.6.0) · [npm](https://www.npmjs.com/package/granule-mp3/v/0.6.0) · [PyPI](https://pypi.org/project/granule-mp3/0.6.0/) · [Rust API](https://docs.rs/granule-mp3/0.6.0/granule_mp3/)

## 0.5.1

Granule 0.5.1 fixes an encoding failure after very quiet passages. If a recording failed with `invalid frame size, price or calibration`, retry it with this version. The fix applies to the Rust library, CLI, browser demo and npm package.

- Keep the starting value for the next frame's quantization search within its accepted range. Thanks to [BashfulBits for the FLAME investigation and test case](https://github.com/marcoarment/flame/pull/9).
- Verify the original recording at all ten mono bitrates and add regression tests for quiet audio followed by louder sound. The serial and parallel encoders matched 0.5.0 byte for byte across all 48 CBR profiles and 29 additional test cases.

[CLI and source downloads](https://github.com/djschilling/granule-mp3/releases/tag/v0.5.1) · [crates.io](https://crates.io/crates/granule-mp3/0.5.1) · [npm](https://www.npmjs.com/package/granule-mp3/v/0.5.1) · [Rust API](https://docs.rs/granule-mp3/0.5.1/granule_mp3/)

## 0.5.0

Released on 2026-12-22 · [CLI and source downloads](https://github.com/djschilling/granule-mp3/releases/tag/v0.5.0) · [crates.io](https://crates.io/crates/granule-mp3/0.5.0) · [npm](https://www.npmjs.com/package/granule-mp3/v/0.5.0) · [Rust API](https://docs.rs/granule-mp3/0.5.0/granule_mp3/)

Granule 0.5.0 adds live PCM streaming, local microphone recording and tools for publishing podcasts. The existing Rust encoder methods and CLI options remain available. On the same build target, the tested MP3 audio frames match 0.4.2 byte for byte.

### Recording and streaming

- [Record in your browser](https://djschilling.github.io/granule-mp3/) and export an MP3 locally. Granule tries to finish the recording if the browser interrupts audio. Safari can prepare bitrate comparisons before playback starts.
- Stream PCM into JavaScript and WebAssembly with `createEncoder`. Supply a sample count for gapless output or encode live input of unknown length. See the [JavaScript guide](https://github.com/djschilling/granule-mp3/blob/v0.5.0/npm/README.md).
- Encode a complete buffer in one Rust call, stream into `std::io::Write`, pass separate stereo channels or read WAV input incrementally. Both encoders expose output size bounds for input blocks and finalization.

### Podcast and batch workflows

- Add ID3v2.4 podcast fields, JPEG or PNG cover art and ordered chapter markers in Rust or the CLI.
- Encode multiple files with `--batch DIR` and report per-file results on stderr with `--stats-json`. Rust, the CLI and WebAssembly can read RF64 recordings larger than 4 GiB. See the [usage guide](https://github.com/djschilling/granule-mp3/blob/v0.5.0/docs/usage.md).

### Performance

- The CLI skips worker startup for clips up to 50 ms mono or 25 ms stereo. Use `--serial` or `--parallel` to override the choice. Rust callers can opt in with `EncoderWriter::auto`.
- Reduce lookahead memory, skip redundant analysis of digital silence and speed up resampling and quantization searches. See the [measurements against Granule 0.4.2 and FLAME](https://github.com/djschilling/granule-mp3/blob/v0.5.0/benchmarks/v0.5.0/README.md).

## 0.4.2

Released on 2026-12-21 · [CLI and source downloads](https://github.com/djschilling/granule-mp3/releases/tag/v0.4.2) · [crates.io](https://crates.io/crates/granule-mp3/0.4.2) · [Rust API](https://docs.rs/granule-mp3/0.4.2/granule_mp3/)

- The Windows x64 and ARM64 downloads now link the MSVC runtime statically. Both architectures have native WinGet installation tests.
- Granule checks every legal long-block Huffman region split, following [BashfulBits' fix for FLAME](https://github.com/marcoarment/flame/pull/5). This can change the encoded bytes for some inputs. The C reference is now [FLAME 7f495df](https://github.com/marcoarment/flame/commit/7f495df1fab3872e51bdd28ddcdc6dec3a5777c1).
- Integer-ratio downsampling processes four output samples per channel together while preserving the original arithmetic order. This speeds up serial encoding of high-rate inputs such as 96 kHz recordings.

The Rust API and CLI options are unchanged. The [npm package](https://www.npmjs.com/package/granule-mp3/v/0.4.0) remains at 0.4.0.

## 0.4.1

Released on 2026-12-20 · [CLI and source downloads](https://github.com/djschilling/granule-mp3/releases/tag/v0.4.1) · [crates.io](https://crates.io/crates/granule-mp3/0.4.1) · [Rust API](https://docs.rs/granule-mp3/0.4.1/granule_mp3/)

Running `granule` without arguments now prints the same help as `granule --help` and exits successfully. This lets installation checks launch the CLI without input files. Incomplete commands and invalid options still return an error.

The encoder, Rust API and audio output are unchanged. The [npm package](https://www.npmjs.com/package/granule-mp3/v/0.4.0) stays at 0.4.0.

## 0.4.0

Released on 2026-12-19 · [CLI and source downloads](https://github.com/djschilling/granule-mp3/releases/tag/v0.4.0) · [crates.io](https://crates.io/crates/granule-mp3/0.4.0) · [npm](https://www.npmjs.com/package/granule-mp3/v/0.4.0) · [Rust API](https://docs.rs/granule-mp3/0.4.0/granule_mp3/)

Granule 0.4.0 accelerates MP3 encoding on x86-64 and brings the Rust port of [Marco Arment's FLAME](https://github.com/marcoarment/flame) to JavaScript and TypeScript. On six synthetic cases, the four-thread encoder delivered 3.63× the previous throughput on an Intel Mac and 2.15× on an AMD EPYC 7763. The MP3 output matched the previous build byte for byte on each test machine.

### Changes since 0.3.0

- Automatically use AVX2 and FMA on compatible x86-64 processors for resampling, analysis, masking, stereo weighting, quantization and rate estimation. Other CPUs keep the portable implementation. See the [benchmark results](https://github.com/djschilling/granule-mp3/blob/v0.4.0/benchmarks/x86-dispatch/README.md).
- Compare a local WAV excerpt at 64, 80, 96 and 128 kbit/s plus the selected bitrate in the [browser demo](https://djschilling.github.io/granule-mp3/). Playback shares a clock and matches levels across versions.
- Choose any two versions for a ten-round ABX blind test. Each round assigns X independently. The score appears after the final answer.
- Run `npm install granule-mp3` for browsers and Node.js 22+. The [WebAssembly package](https://github.com/djschilling/granule-mp3/blob/v0.4.0/npm/README.md) includes TypeScript declarations, streaming MP3 output, cancellation, notices and matching source.
- The encoding algorithm, Rust API and CLI options are unchanged. Rust applications using 0.3 can update the dependency to `granule-mp3 = "0.4"`.

## 0.3.0

Released on 2026-12-19 · [CLI and source downloads](https://github.com/djschilling/granule-mp3/releases/tag/v0.3.0) · [crates.io](https://crates.io/crates/granule-mp3/0.3.0) · [API documentation](https://docs.rs/granule-mp3/0.3.0/granule_mp3/)

[Try Granule in your browser](https://djschilling.github.io/granule-mp3/). Compare a local WAV file or the built-in sample with the MP3, adjust the bitrate and download the result. The serial Rust encoder runs locally in WebAssembly. You can also [use the JavaScript module](https://github.com/djschilling/granule-mp3/blob/v0.3.0/docs/browser.md) with a File or Blob.

### Changes since 0.1.0

- Encode signed 24-bit PCM and 32-bit float audio from WAV files and raw streams. Both Rust encoders now expose `push_i24` and `push_f32`.
- Add UTF-8 ID3v2.4 text tags and gapless playback information from the CLI or Rust. Output stays tag-free by default.
- Use `--progress` and `--stats` to monitor encoding on stderr, including when streaming MP3 data to stdout.
- Download native ARM64 binaries for Linux and Windows. Homebrew now installs a verified binary on all supported Macs and Linux systems.

For example, run `granule --progress --stats --gapless --title "Episode 1" interview.wav episode.mp3`.

### Upgrading Rust applications

Update the `granule-mp3` dependency to `"0.3"`. Exhaustive matches on `EncodeError` must handle the new `InvalidSample` variant. You can correct the rejected input block and retry it with the same encoder.

The 16-bit encoding path is unchanged. Regression tests compare the default MP3 bytes against 0.1.0 across 48 profiles in both serial and parallel modes. Granule remains an independent Rust port of [Marco Arment's FLAME](https://github.com/marcoarment/flame), built on [LAME](https://lame.sourceforge.io/).

## 0.1.0

Released on 2026-12-18 · [CLI and source downloads](https://github.com/djschilling/granule-mp3/releases/tag/v0.1.0) · [crates.io](https://crates.io/crates/granule-mp3/0.1.0) · [API documentation](https://docs.rs/granule-mp3/0.1.0/granule_mp3/)

Granule's first release brings [Marco Arment's FLAME](https://github.com/marcoarment/flame) MP3 encoder to safe Rust. FLAME builds on [LAME](https://lame.sourceforge.io/). This independent port, its tests and documentation were developed with extensive AI assistance.

### Highlights

- Encode WAV files and raw PCM pipes with the `granule` CLI, or stream signed 16-bit mono or stereo samples through the `granule-mp3` library. Neither requires C or third-party crates.
- Write constant-bitrate MPEG-1 Layer III at 44.1 or 48 kHz. Higher input rates are downsampled automatically by the CLI and `Config::for_input`.
- Choose serial or parallel encoding with 48 frames of lookahead, reservoir planning and final quantization refinement. Both modes produce the same bytes for the same input and build.
- Includes the [FLAME 1a4f065](https://github.com/marcoarment/flame/commit/1a4f0656f9f3759c3ede49cbb3b6e82d6f810f2d) improvements for sparse Huffman regions, band weighting and 48 kHz stereo at 64 and 80 kbit/s.

### Getting started

With Rust 1.91 or later, install this CLI with `cargo install granule-mp3 --version '=0.1.0' --locked` or add the library to a project with `cargo add granule-mp3@=0.1.0`.

The GitHub release includes unsigned binaries for Linux x86-64, macOS Apple Silicon and Intel, and Windows x64. Verify the archive against `SHA256SUMS`, extract it into a new directory and run `granule -b 96 input.wav output.mp3`.

This is an experimental encoder. The API may change before 1.0. Output contains audio frames only, without ID3 tags or gapless metadata.

[Usage guide](https://github.com/djschilling/granule-mp3/blob/v0.1.0/docs/usage.md) · [Benchmarks](https://github.com/djschilling/granule-mp3/blob/v0.1.0/benchmarks/flame-1a4f065/README.md) · [LGPL-2.0-or-later and notices](https://github.com/djschilling/granule-mp3/blob/v0.1.0/LICENSING.md)
