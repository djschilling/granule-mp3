# Granule and FLAME across CPUs

These measurements predate runtime AVX2 and FMA detection. See the [paired comparison](../x86-dispatch/README.md) for the development build.

How much does parallel encoding help on different machines? We ran the same six generated inputs through FLAME in C, Granule on one thread and Granule on four threads. All builds use the same encoder sources as Granule 0.1.0 and the pinned [FLAME revision](https://github.com/marcoarment/flame/commit/1a4f0656f9f3759c3ede49cbb3b6e82d6f810f2d).

| Host | FLAME (ms) | Rust serial (ms) | Rust parallel (ms) | Parallel throughput vs. FLAME |
|---|---:|---:|---:|---:|
| Intel Xeon 6975P-C | 614.2 | 1125.5 | 539.2 | 1.14× |
| AMD EPYC 9V74 | 619.0 | 1166.9 | 548.0 | 1.13× |
| Linux ARM64 | 424.2 | 438.2 | 216.4 | 1.96× |
| Intel Mac | 972.8 | 5405.7 | 2351.6 | 0.41× |
| Apple M1 | 308.5 | 312.3 | 176.7 | 1.75× |
| Apple M5 Pro | 184.0 | 182.3 | 98.3 | 1.87× |

On the two Linux x86-64 hosts, serial Rust took about 1.8 to 1.9 times as long as FLAME. Parallel Rust was 13–14% faster than FLAME in throughput. FLAME was faster in both comparisons on the Intel Mac. Even with four threads, Granule took 2.42 times as long there. Compare encoders within a row. The hosted machines differ in CPU allocation and load.

## Method

The table sums six median wall times per encoder. The last column divides the FLAME sum by the parallel Rust sum. Each case uses one warm-up and 18 timed rounds covering all six possible execution orders three times. Timing includes encoder setup, streaming and finalization. It excludes file I/O, PCM conversion and output checks.

Each signal lasts five seconds plus 17 samples per channel, with silence, impulses, periodic waveforms and seeded noise. Stereo alternates between identical and differing channels. The profiles cover 48 kHz mono at 32 and 64 kbit/s, 44.1 kHz stereo at 96 and 192 kbit/s and 48 kHz stereo at 64 and 80 kbit/s.

Both Rust modes must produce the same bytes on each host. The benchmark checks repeatability and MP3 frame counts and lengths. Some MP3 hashes differ between operating systems for the same PCM. These timings do not measure perceived quality. See the [speech and music comparison](../flame-1a4f065/README.md) for quality measurements.

- [Raw wall times](times.csv) include the excluded warm-up in a separate column.
- [Inputs and outputs](hashes.csv) record SHA-256 digests and stream sizes.
- [Builds and hosts](hosts.csv) include the compiler versions and logical CPU counts. The M5 Pro ran locally. GitHub Actions provided the [Intel Linux run](https://github.com/djschilling/granule-mp3/actions/runs/50386147505/job/155451643898) and [other hosted results](https://github.com/djschilling/granule-mp3/actions/runs/50386489644). The Intel Mac required a separate linker flag for the C reference.

## Repeat the comparison

Run [Cross-platform benchmarks](https://github.com/djschilling/granule-mp3/actions/workflows/benchmarks.yml) manually or use the following commands on Linux or macOS with the [reference prerequisites](../../CONTRIBUTING.md). Hosted CPU models can change between runs.

```sh
./scripts/setup-reference.sh
cargo build --locked --offline --release -p flame-reference --example compare
cargo build --locked --offline --release --example native
python3 scripts/compare-parallel.py --synthetic
```

On Intel Macs, apply the [workflow's Clang runtime settings](../../.github/workflows/benchmarks.yml) before building. The script writes the PCM, host details, hashes and per-round CSV under `target/comparison/synthetic/`. The printed time ratios use the median of per-case ratios. Use the summed wall times to reproduce the last column above.
