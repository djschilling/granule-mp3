# Granule and FLAME 1a4f065

Measured on 2026-12-18 with [FLAME 1a4f065](https://github.com/marcoarment/flame/commit/1a4f0656f9f3759c3ede49cbb3b6e82d6f810f2d) on an Apple M5 Pro, macOS 27.0.1. The previous Granule build is [9270296](https://github.com/djschilling/granule-mp3/tree/92702960f4ae67eb28e845a8df20689eb1a5e2e6). The port updates Huffman region selection, the cost of trailing zeros, high-band feedback and the 48 kHz stereo presets.

[Per-case results and SHA-256 hashes](cases.csv) · [Individual timing rounds](timings.csv)

## Throughput

The main set uses the same 13 speech, music and mixed clips and bitrates as the [earlier comparison](../README.md). Times are sums of median wall times per case, excluding one warmup. Speedups divide the C total by the corresponding Rust total. The parallel encoder uses four threads. No CPU affinity was enforced.

| Workload | Rounds | FLAME | Rust serial | Rust parallel | C / serial | C / parallel |
|---|---:|---:|---:|---:|---:|---:|
| Main, 13 cases | 18 | 947.95 ms | 934.97 ms | 469.15 ms | 1.014× | 2.021× |
| Main, reverse order | 12 | 927.80 ms | 927.06 ms | 446.96 ms | 1.001× | 2.076× |
| Additional 48 kHz, 8 cases | 12 | 640.83 ms | 642.02 ms | 294.66 ms | 0.998× | 2.175× |
| Combined, 21 cases | 18 or 12 | 1,588.77 ms | 1,576.99 ms | 763.82 ms | 1.007× | 2.080× |
| Continuous mix, 124.54 s | 6 | 782.89 ms | 777.20 ms | 363.14 ms | 1.007× | 2.156× |
| Main, CLI including startup and pipes | 6 | 1,097.34 ms | 1,074.13 ms | 557.34 ms | 1.022× | 1.969× |

Parallel Rust won all 21 cases. Serial Rust won 12. The small serial lead varied with case order. At 48 kHz stereo and 64 or 80 kbit/s, serial Rust took 665.46 ms versus 659.52 ms for C. Parallel Rust took 310.30 ms on those eight cases.

The in-memory harness uses Rust 1.100.0 in release mode with `-Ctarget-cpu=native` and Apple Clang 21.0.0 with `-O3 -ffast-math -fomit-frame-pointer`. The CLI measurement uses the portable Cargo release profile and upstream's `lame` executable, raw PCM on stdin and tag-free MP3 on stdout. All six execution orders are represented. In the timing data, `C`, `s` and `p` identify C, serial Rust and parallel Rust. Round zero is the warmup. The continuous test encodes ten copies of the 44.1 kHz mix as one recording at 96 kbit/s.

## Audio quality

Each row averages cases equally. The new 48 kHz presets are a subset of the 21 cases. Each covers the voice and guitar mix, guitar, castanets and Steely at both 64 and 80 kbit/s.

| Cases | Previous Granule ViSQOL | Granule ViSQOL | FLAME ViSQOL | Previous Granule SNR | Granule SNR | FLAME SNR |
|---|---:|---:|---:|---:|---:|---:|
| Main 13 | 4.2802 | 4.2924 | 4.2889 | 21.516 dB | 21.494 dB | 21.500 dB |
| New presets, 8 | 4.0121 | 4.1142 | 4.1141 | 15.764 dB | 15.611 dB | 15.601 dB |
| All 21 | 4.2229 | 4.2648 | 4.2620 | 19.872 dB | 19.819 dB | 19.825 dB |

The largest ViSQOL gain over previous Granule was +0.260 for castanets at 80 kbit/s. SNR fell slightly on average. Across all 21 cases the mean absolute ViSQOL difference between current Granule and FLAME was 0.0044, with individual signed differences ranging from −0.0079 to +0.0419. These objective scores cannot establish perceptual equivalence. No listening test was performed.

Both Rust modes produced byte-identical MP3s in every case. The C wrapper matched the upstream CLI. All three produced the same sizes and frame counts. Only Steely at 128 kbit/s produced identical MP3 bytes across languages. FFmpeg and mpg123 decoded both implementations. The [quality script](../../scripts/compare.py) aligns decoded float PCM to the input, measures SNR at the input rate and scores each channel with ViSQOL audio mode at 48 kHz. See the [original protocol](../README.md#audio-quality) for tool versions and alignment details.

### High-rate input checks

Separate checks used the first eight seconds of the mix or guitar, converted to signed 16-bit stereo with FFmpeg at the listed input rate. Both CLIs selected the output rate automatically and encoded at 80 kbit/s. The original clip at the output rate served as the reference. These checks include conversion losses and are excluded from the timing and quality aggregates.

| Source | Input → output (kHz) | Granule ViSQOL | FLAME ViSQOL |
|---|---|---:|---:|
| Mix | 46 → 44.1 | 4.4505 | 4.4423 |
| Mix | 88.2 → 44.1 | 4.4462 | 4.4447 |
| Guitar | 96 → 48 | 4.1731 | 4.1750 |
| Mix | 176.4 → 44.1 | 4.4142 | 4.4118 |
| Guitar | 192 → 48 | 4.1589 | 4.1476 |

## Reproduce the main and additional sets

Follow the [setup instructions](../README.md#reproduce-the-comparison) through the Python dependency installation. The German speech sample requires the macOS Anna voice. Check the PCM hashes in `cases.csv` before comparing results on another system.

```sh
target/comparison/venv/bin/python scripts/compare.py --serial
python3 scripts/compare-parallel.py --in-memory --rounds 18
python3 scripts/compare-parallel.py --in-memory --reverse --rounds 12
target/comparison/venv/bin/python scripts/compare.py --serial --extra-48k
python3 scripts/compare-parallel.py --in-memory --extra-48k --rounds 12
```

The main measurements go to `target/comparison/`. Additional measurements go to `target/comparison/extra-48k/`. The additional set uses a 48 kHz version of the same mix at 64, 80 and 96 kbit/s, guitar and castanets at 64 and 80, and Steely at 80. Steely at 64 is already in the main set.
