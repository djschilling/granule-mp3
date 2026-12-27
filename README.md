# Granule

[![Native Rust CI](https://github.com/djschilling/granule-mp3/actions/workflows/ci.yml/badge.svg?branch=main)](https://github.com/djschilling/granule-mp3/actions/workflows/ci.yml)
[![crates.io](https://img.shields.io/crates/v/granule-mp3.svg)](https://crates.io/crates/granule-mp3)
[![npm](https://img.shields.io/npm/v/granule-mp3.svg)](https://www.npmjs.com/package/granule-mp3)
[![docs.rs](https://docs.rs/granule-mp3/badge.svg)](https://docs.rs/granule-mp3)
[![GitHub release](https://img.shields.io/github/v/release/djschilling/granule-mp3)](https://github.com/djschilling/granule-mp3/releases)
[![Rust 1.91+](https://img.shields.io/badge/Rust-1.91%2B-orange)](https://www.rust-lang.org/tools/install)
[![License LGPL-2.0-or-later](https://img.shields.io/badge/license-LGPL--2.0--or--later-blue)](COPYING)

Granule is an independent **Rust port of [FLAME](https://github.com/marcoarment/flame)**, the podcast-focused MP3 encoder developed for [Forecast](https://overcast.fm/forecast). Encode WAV files from the command line or stream PCM into the Rust library. Both use the same Rust encoder with **no external crates or C dependencies**.

**Granule was built with extensive AI assistance**, including the port from C, performance optimization, testing and documentation. The project is experimental and its API may change before 1.0.

**[Try Granule in your browser](https://djschilling.github.io/granule-mp3/)** · Record from your microphone, drop a WAV file or try the built-in sample. Compare bitrates, take a ten-round ABX blind test or download an MP3. WebAssembly runs the encoder on your device. Your audio stays local. [How the listening test works](docs/browser.md#compare-bitrates-and-take-a-blind-test).

## Install

| Install | Command |
|---|---|
| CLI with [Homebrew](https://github.com/djschilling/homebrew-tap) on macOS or Linux | `brew install djschilling/tap/granule` |
| CLI with Cargo | `cargo install granule-mp3 --locked` |
| Library in a Rust project | `cargo add granule-mp3` |
| [JavaScript and TypeScript](docs/browser.md#use-the-npm-package) in browsers and Node.js 22+ | `npm install granule-mp3` |
| [Python 3.10+](https://github.com/djschilling/granule-mp3/blob/v0.6.0/python/README.md) | `python -m pip install granule-mp3` |

[Granule 0.6.0](https://github.com/djschilling/granule-mp3/releases/tag/v0.6.0) includes prebuilt binaries for macOS, Linux and Windows on ARM64 and x86-64. Homebrew downloads the matching binary on macOS and Linux. See the [usage guide](docs/usage.md#install-the-cli) to verify a download or install on Windows.

Building from [crates.io](https://crates.io/crates/granule-mp3) requires Rust 1.91 or later. For existing Rust projects, update the dependency to `granule-mp3 = "0.6"`. Upgrading from 0.1.0? See the [migration note](CHANGELOG.md#030) for the new error variant.

## Encode a recording

```sh
granule -b 96 episode.wav episode.mp3
```

The CLI reads the sample rate and channel count from the WAV header. It defaults to 96 kbit/s and refuses to overwrite an existing output file. Use `-` for stdin or stdout. For example, to encode raw mono audio from a pipe, run

```sh
granule --raw --rate 48000 --channels 1 -b 64 - - < voice.pcm > voice.mp3
```

To add a title and gapless playback information, use the following options. Progress and statistics go to stderr, so you can still pipe the MP3 to another command.

```sh
granule --progress --stats --gapless --title "Episode 1" interview.wav episode.mp3
```

The CLI supports [batch encoding, JSON statistics and RF64 input](docs/usage.md#batch-encoding-and-rf64). It automatically uses one thread for very short recordings. Both the CLI and Rust API support [podcast fields, cover art and chapters](docs/usage.md#podcast-metadata).

Run `granule` or `granule --help` for options and `granule --license` for license terms. See the [usage guide](docs/usage.md) for FFmpeg, streaming and error handling.

## Use the library

After running `cargo add granule-mp3` in your project, import the crate as `granule_mp3`. The [API documentation](https://docs.rs/granule-mp3/latest/granule_mp3/) covers both serial and parallel encoding.

```rust
use granule_mp3::{Channels, Config, Encoder};

fn encode(pcm: &[i16]) -> Result<Vec<u8>, Box<dyn std::error::Error>> {
    let config = Config::new(44_100, Channels::Stereo, 96)?;
    let mut encoder = Encoder::parallel(config)?;
    let mut mp3 = Vec::new();
    for block in pcm.chunks(8192) {
        encoder.push(block, &mut mp3)?;
    }
    encoder.finish(&mut mp3)?;
    Ok(mp3)
}
```

Pass complete left/right pairs for stereo. Keep one encoder per recording and always call `finish`. Use `Encoder::new(config)` or the CLI flag `--serial` to run on one thread. Parallel mode uses four threads and produces the same MP3 bytes for the same input and build.

The [Rust API](docs/usage.md#rust-api-additions) also supports `encode(&pcm, config)`, direct output to `std::io::Write`, separate stereo channels, a WAV reader and output buffer bounds.

See the [WAV](https://github.com/djschilling/granule-mp3/blob/v0.6.0/examples/encode_wav.rs) and [PCM streaming](https://github.com/djschilling/granule-mp3/blob/v0.6.0/examples/streaming.rs) examples for complete programs.

## Encode a WAV file in JavaScript

The [npm package](https://www.npmjs.com/package/granule-mp3) uses WebAssembly and includes TypeScript declarations. Pass a browser File or a Blob from Node.js.

```js
import { encodeWav } from 'granule-mp3';

const mp3 = await encodeWav(file, { kbps: 96 });
```

The result is an MP3 Blob. The encoder also supports [podcast metadata, covers and chapters](docs/browser.md#podcast-metadata). For streaming output and details on serving the WASM file, see the [package guide](https://github.com/djschilling/granule-mp3/blob/v0.6.0/npm/README.md).

The [PCM streaming API](docs/browser.md#streaming-pcm) accepts live `Int16Array`, `Float32Array` and Web Audio `AudioBuffer` blocks. The demo uses it to [record from your microphone](docs/browser.md#record-from-the-microphone). It supports chapter markers, [local recovery](docs/browser.md#local-storage-and-recovery) and direct saving where the browser allows file access.

## Python

Encode a WAV file or use the [Python API](https://github.com/djschilling/granule-mp3/blob/v0.6.0/python/README.md) for PCM streaming, NumPy arrays and podcast metadata. Install the optional NumPy dependency with `python -m pip install "granule-mp3[numpy]"`.

```python
import granule_mp3

granule_mp3.encode_wav("episode.wav", "episode.mp3", bitrate=96, gapless=True)
```

## Supported audio

| Property | Supported values |
|---|---|
| Input | Mono or interleaved stereo at 44.1 kHz or higher. Signed 16-bit or 24-bit PCM, or 32-bit float |
| Output | MPEG-1 Layer III at 44.1 or 48 kHz, constant bitrate, 32–160 kbit/s mono or 32–320 kbit/s stereo |
| Latency | 48 frames of lookahead, about 1.25 s at 44.1 kHz, plus processing and reservoir delay |

The CLI downsamples higher rates automatically. In Rust, use `Config::for_input` for the same behavior. See the [usage guide](docs/usage.md) for rate selection. The default output contains audio frames only. You can add ID3v2.4 tags, cover art, chapters and gapless playback metadata. Granule does not support VBR or MP3 decoding.

## Performance and development

Granule checks for AVX2 and FMA at runtime on x86-64. Compatible CPUs use both for signal analysis, resampling and quantization. Other CPUs use the portable implementation. The [dispatcher](https://github.com/djschilling/granule-mp3/blob/main/src/cpu.rs) contains the encoder's only unsafe block, a call following both feature checks. The audio kernels use safe Rust.

On an Apple M5 Pro, Granule 0.6.0 reached **2.25× the throughput of single-threaded FLAME with four threads**. Each row sums the median wall times for 21 speech and music cases, with seven measured runs per case including process startup and file I/O.

| Encoder | Total time | Relative throughput |
|---|---:|---:|
| FLAME (C, one thread) | 1,825.8 ms | 1.00× |
| Granule (Rust, one thread) | 1,659.2 ms | 1.10× |
| Granule (Rust, four threads) | 810.7 ms | 2.25× |

To encode multiple files concurrently, run `granule --batch output --jobs auto *.wav`. The default remains one file at a time.

Results depend on input, hardware and build flags. See the [0.6.0 measurements](https://github.com/djschilling/granule-mp3/blob/v0.6.0/benchmarks/v0.6.0/README.md#release-comparison), the [audio quality comparison](https://github.com/djschilling/granule-mp3/blob/main/benchmarks/flame-7f495df/README.md) and [x86-64 measurements](https://github.com/djschilling/granule-mp3/blob/main/benchmarks/x86-dispatch/README.md).

To run the native tests and open the API documentation, clone the repository and run

```sh
git clone https://github.com/djschilling/granule-mp3.git
cd granule-mp3
cargo test --locked --offline
cargo doc --no-deps --open
```

[Encoder internals](https://github.com/djschilling/granule-mp3/blob/main/docs/encoder.md) · [Contributing and C reference tests](https://github.com/djschilling/granule-mp3/blob/main/CONTRIBUTING.md) · [Changelog](CHANGELOG.md) · [Security](SECURITY.md)

## Credits

The encoding algorithms and tuning come from two upstream projects.

- **[Marco Arment](https://github.com/marcoarment)** published the source to Forecast's encoder as [FLAME](https://github.com/marcoarment/flame). Granule follows FLAME's podcast presets, perceptual weighting, rate–distortion search and 48-frame lookahead. The [original C implementation](https://github.com/marcoarment/flame/tree/7f495df1fab3872e51bdd28ddcdc6dec3a5777c1) is also the reference for our tests.
- **[LAME](https://lame.sourceforge.io/) and its contributors** built the MP3 encoder that FLAME extends. Granule draws on their filterbank, transforms, psychoacoustic model, Huffman tables and bitstream writer. [NOTICE.md](NOTICE.md) credits the authors of the individual components.

Our thanks also go to [FFmpeg](https://ffmpeg.org/) and [mpg123](https://www.mpg123.de/) for the decoders we test against, and to [ViSQOL](https://github.com/google/visqol) and its [Python port](https://github.com/talker93/visqol-python) for the audio quality tests.

Thank you to the FLAME and LAME contributors for sharing their work. Granule adds Rust streaming interfaces, a parallel pipeline and the `granule` CLI. Neither upstream project maintains Granule.

## License

[LGPL-2.0-or-later](COPYING). This project includes code and tables adapted from FLAME and LAME. See [NOTICE.md](NOTICE.md) for attribution and original notices, and [LICENSING.md](LICENSING.md) for component licenses, redistribution and open upstream questions.
