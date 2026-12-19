# Changelog

## 0.3.0

Unreleased. Includes the work previously staged for 0.1.1 and 0.2.0.

- Run the serial Rust encoder in WebAssembly. The [browser demo](https://github.com/djschilling/granule-mp3/blob/main/docs/browser.md) reads local WAV files in blocks, lets you compare the original and encoded audio, and saves an MP3. Select a bitrate and toggle gapless playback. Try the synthesized sample without providing a file.
- Reuse the JavaScript module with a File or Blob. The separate web build needs no C compiler, npm packages or runtime services.

- Accept signed 24-bit PCM and 32-bit float WAV and raw input. Both Rust encoders add `push_i24` and `push_f32`. Exhaustive matches on `EncodeError` must handle the new retryable `InvalidSample` variant.
- Add optional CLI progress and encoding statistics on stderr.
- Add UTF-8 ID3v2.4 text tags and optional gapless playback metadata to the CLI and the Rust library. Default output stays tag-free.
- Add native ARM64 CLI archives for Linux and Windows alongside the x86-64 builds.
- Install the matching macOS or Linux release binary with `brew install djschilling/tap/granule`. Homebrew verifies the archive without building Rust locally.
- Add reproducible cross-platform benchmarks and randomized streaming and input validation tests. The existing 16-bit path is tested against 0.1.0 for byte-identical MP3 output.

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
