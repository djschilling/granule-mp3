# Granule 0.4.2 and FLAME 7f495df

On 2026-12-21 we ran the [21 speech and music cases](cases.csv) on an Apple M5 Pro. The C reference is [FLAME 7f495df](https://github.com/marcoarment/flame/tree/7f495df1fab3872e51bdd28ddcdc6dec3a5777c1). The Rust release build used rustc 1.100.0 and the default CPU target. The C build used Apple Clang with `-O3 -ffast-math -fomit-frame-pointer`.

| Encoder | Sum of median times | Mean ViSQOL | Mean SNR |
|---|---:|---:|---:|
| FLAME | 1,553.5 ms | 4.2621 | 19.824 dB |
| Granule serial | 1,544.6 ms | 4.2645 | 19.810 dB |
| Granule parallel | 743.4 ms | 4.2645 | 19.810 dB |

Parallel throughput was 2.09× FLAME on this workload. The serial difference was less than 1% and may reflect timing noise. Each case had one warmup and six timed runs covering all orders. File I/O, PCM conversion and output checks were outside the timed interval. Both Rust modes produced identical bytes. FFmpeg and mpg123 decoded all outputs.

## Changes since 0.4.1

The [Huffman correction](https://github.com/marcoarment/flame/pull/5) changed seven Rust outputs. All 21 input hashes, frame counts and file sizes stayed the same. We verified the 0.4.1 MP3 hashes against the [previous measurements](../flame-1a4f065/cases.csv) and reused their scores. Mean ViSQOL changed from 4.2648 to 4.2645. The largest absolute change was 0.0027 for guitar at 80 kbit/s. These are objective measurements, with no listening test.

The [upstream regression clip](https://github.com/marcoarment/flame/issues/4) also encoded and decoded at 64, 80 and 96 kbit/s in both implementations. At 80 kbit/s the corrected Rust file differed from 0.4.1 by seven bytes. This clip is outside the 21-case comparison.

### High-rate inputs

The same mix resampled with FFmpeg to signed 16-bit WAV exercises the new integer-ratio filter loop. These separate CLI timings include process startup and I/O. We alternated the corrected encoder with and without the four-window filter, discarded one warmup each and took the median of 12 runs per build at 96 kbit/s. All paired outputs matched byte for byte.

| Input | Serial before | Serial after |
|---|---:|---:|
| 88.2 kHz stereo | 88.56 ms | 85.45 ms |
| 96 kHz stereo | 91.35 ms | 87.48 ms |
| 96 kHz mono | 59.30 ms | 55.75 ms |
| 192 kHz stereo | 92.80 ms | 89.60 ms |

The parallel change was smaller than the variation in a control using the unchanged fractional-rate path. Inputs at 44.1 or 48 kHz skip this filter.

## Reproduce

Use the [previous input preparation and quality protocol](../flame-1a4f065/README.md#reproduce-the-main-and-additional-sets) on this revision and compare PCM hashes. Build the new reference and timing harness with the default Cargo release settings. Pass each row's raw PCM and parameters to the harness. For example, for the main 96 kbit/s mix run

```sh
./scripts/setup-reference.sh
cargo build --release --locked --offline -p flame-reference --example compare
target/release/examples/compare 44100 2 96 6 --both < target/comparison/mix.raw
```

The columns are round, encoder, elapsed nanoseconds, frame count and output bytes. Discard round zero, compute medians per case and encoder, then sum them across the 21 cases. For the high-rate examples, convert the mix with `ffmpeg -f s16le -ar 44100 -ac 2 -i target/comparison/mix.raw -ar 96000 mix.wav` and run `granule --serial -b 96 mix.wav - > /dev/null`. Use `-ac 1` after the input for mono.
