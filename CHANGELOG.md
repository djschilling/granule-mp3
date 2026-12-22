# Changelog

## 0.5.0 (unreleased)

- Reduce lookahead memory by reserving fewer quantization candidates per band and storing fewer step offsets. All 64 steps remain available.
- Skip FFT and masking calculations for completely silent windows while preserving block transitions and masking history.
- Skip filterbank, MDCT and band processing during sustained digital silence once both transform histories have drained.
- Choose the quantization scoring loop once per band to skip unnecessary envelope and penalty calculations.
- Reuse the rounded sum of Huffman bits and the energy penalty across quantization price probes.
- Use the known coefficient range to count Huffman bits when building quantization tables. Batch one more rate-distortion probe when the table depth stays unchanged.
- Speed up the global gain search by evaluating each scalefactor width with fixed offsets, preserving all candidate choices and ties.
- Accumulate distortion and energy penalties during final coefficient reconstruction and simplify the bounds of the exhaustive Huffman region search.
- Avoid repeated price searches on frames with no active bands. Parallel workers can forward their zero costs without waiting for a price.
- Process eight fractional-rate resampling windows together, preserving the original tap order.
- Add single-call encoding for 16-bit, 24-bit and float PCM, separate stereo channels and a streaming adapter for `std::io::Write`.
- Expose a streaming WAV reader and output size bounds for both encoders, including the final lookahead and reservoir drain.
- Add incremental PCM input and MP3 output in JavaScript and WebAssembly via `createEncoder`, with optional gapless metadata for known-length recordings.
- Record from the microphone in the browser demo, preview the MP3 and download it. Capture and encoding run locally.
- Finish captured audio when the browser suspends recording. Let Safari prepare bitrate comparisons while playback is blocked and resume on a tap.
- Add optional ID3v2.4 podcast fields, JPEG and PNG front covers and ordered chapters to the Rust API and CLI. Existing text tags, gapless metadata and encoded audio stay byte-identical.
- Encode multiple files with `--batch DIR` and emit one JSON result per input on stderr with `--stats-json`.
- Stream RF64 WAV recordings larger than 4 GiB in Rust, the CLI and WebAssembly.
- Avoid worker startup for clips up to 50 ms mono or 25 ms stereo. The CLI selects a mode per input and accepts `--serial` or `--parallel` overrides. Rust callers can opt in with `EncoderWriter::auto`.

The existing encoder methods and CLI options remain available. The streaming examples now accept input rates above 48 kHz for comparisons with FLAME.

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
