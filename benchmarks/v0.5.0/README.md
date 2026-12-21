# Granule 0.5.0 development measurements

On an Apple M5 Pro, peak RSS across 21 speech and music cases fell by **6.5% serial and 6.3% parallel** compared with 0.4.2. Total wall time changed by less than 0.2% in both modes. Parallel throughput was 2.06× that of single-threaded FLAME. Every tested Rust MP3 matched 0.4.2 byte for byte.

Measured on 2026-12-21 with rustc 1.100.0, default release settings, and [FLAME 7f495df](https://github.com/marcoarment/flame/tree/7f495df1fab3872e51bdd28ddcdc6dec3a5777c1) built by Apple Clang with `-O3 -ffast-math -fomit-frame-pointer`.

## Speech and music at 44.1 and 48 kHz

Each isolated build adds a single optimization to 0.4.2. The 0.5.0 rows include all changes. The resampler is inactive at these input rates.

| Build | Mode | Wall (ms) | CPU (ms) | Peak RSS (MiB) |
|---|---|---:|---:|---:|
| FLAME | C | 1,652.75 | 1,603.28 | 30.58 |
| 0.4.2 | serial | 1,619.07 | 1,578.45 | 10.59 |
| 0.4.2 | parallel | 800.19 | 1,715.86 | 11.41 |
| Capacity only | serial | 1,619.41 | 1,578.94 | 10.52 |
| Capacity only | parallel | 800.82 | 1,722.29 | 11.42 |
| Index only | serial | 1,616.73 | 1,577.10 | 10.17 |
| Index only | parallel | 800.68 | 1,718.80 | 10.91 |
| Quiet only | serial | 1,619.68 | 1,579.17 | 10.45 |
| Quiet only | parallel | 802.22 | 1,723.32 | 11.39 |
| 0.5.0 | serial | 1,620.03 | 1,573.54 | 9.91 |
| 0.5.0 | parallel | 801.13 | 1,723.40 | 10.69 |

The compact index saves 48 bytes per band. Capacity tuning has a larger effect on typical inputs than on the single largest case. Averaging the per-case median peaks, all changes together reduced RSS from 9.07 to 8.14 MiB serial and 9.73 to 8.82 MiB parallel. A fixed initial capacity of 41 increased peak RSS at 320 kbit/s during screening. Higher bitrates now reserve more slots up front.

## Encoding in memory

The [paired in-memory run](in-memory.csv) excludes process startup, file I/O, PCM conversion and output checks. The C control is built from the same FLAME revision in both workspaces. Its total moved by 0.20%. The small Rust differences give no evidence of a general speedup on this corpus.

| Workspace | Serial Rust | Parallel Rust | FLAME |
|---|---:|---:|---:|
| 0.4.2 | 1,508.73 ms | 713.26 ms | 1,514.39 ms |
| 0.5.0 | 1,506.10 ms | 715.68 ms | 1,511.33 ms |

Follow the [in-memory protocol](../flame-7f495df/README.md#reproduce) for both builds on each input. Alternate which build runs first, starting with 0.5.0. Use six timed rounds covering all encoder orders after one warmup, then sum the per-case medians.

## Exact silence and pauses

The fast path requires every input sample in the analysis window to be zero. Low-level room noise still goes through the full FFT. The encoder continues to update masking history and detect attacks. The combined build took 26–27% less time on silence and 2–4% less time on the speech control with inserted pauses.

| Build | Silence serial (ms) | Silence parallel (ms) | Pauses serial (ms) | Pauses parallel (ms) |
|---|---:|---:|---:|---:|
| FLAME | 17.99 | — | 40.29 | — |
| 0.4.2 | 18.25 | 17.61 | 40.78 | 25.68 |
| Quiet only | 13.39 | 12.87 | 39.20 | 24.56 |
| 0.5.0 | 13.47 | 12.86 | 39.02 | 25.06 |

## Fractional resampling

Across 46, 50 and 100 kHz stereo and 100 kHz mono, all at 96 kbit/s, the combined build took 1.9% less time serially. The 0.5% parallel difference is small enough to be timing noise.

| Build | Mode | Wall (ms) | CPU (ms) | Peak RSS (MiB) |
|---|---|---:|---:|---:|
| FLAME | C | 392.28 | 384.00 | 30.45 |
| 0.4.2 | serial | 323.39 | 316.78 | 9.27 |
| 0.4.2 | parallel | 146.58 | 344.13 | 9.95 |
| Resampler only | serial | 317.41 | 310.34 | 9.26 |
| Resampler only | parallel | 145.82 | 338.62 | 10.03 |
| 0.5.0 | serial | 317.23 | 310.23 | 8.43 |
| 0.5.0 | parallel | 145.79 | 338.26 | 9.13 |

## Method

The [main cases](cases.csv) use the [21 archived inputs and output hashes](../flame-7f495df/cases.csv). The two extra controls are 12 seconds of digital silence and three repetitions of the mono speech clip followed by an equal duration of silence. The [fractional-rate set](rates.csv) uses the same stereo mix converted by FFmpeg. These controls are reported separately.

Each row contains the median elapsed time, median CPU time across threads and median peak resident set size (RSS) for one case and one build. The tables sum median times across cases and take the largest median RSS. The [driver](measure.py) rotates the process order, discards one warmup per program and runs each program 11 times on the main set and 14 times on the fractional set. These are end-to-end measurements including startup, PCM conversion, file I/O and flushing. Hashing and byte comparisons run outside the timer. The [older in-memory measurements](../flame-7f495df/README.md) exclude those costs.

Every Rust run must match the serial 0.4.2 MP3 byte for byte. FLAME has its own expected output. For the archived cases the driver also checks the PCM, Rust and C hashes against the previous release. Matching MP3s preserve the prior decoded samples and quality scores on those inputs.

## Reproduce

Use the [PCM preparation instructions](../flame-1a4f065/README.md#reproduce-the-main-and-additional-sets) and put the seven raw files in `target/comparison`. The process runner uses `wait4` on macOS or Linux. Run the following from the project root with Rust, Python 3 and FFmpeg installed.

```sh
set -eu
out="$PWD/target/comparison-050"
mkdir -p "$out/base"
git archive v0.4.2 | tar -x -C "$out/base"
# Use the same input-rate-aware example in every Rust build.
cp examples/native.rs "$out/base/examples/native.rs"
(cd "$out/base" && cargo build --locked --release --example native)
cp "$out/base/target/release/examples/native" "$out/v042"
./scripts/setup-reference.sh
cargo build --locked --release -p flame-reference --example encode
cp target/release/examples/encode "$out/flame"
cargo build --locked --release --example native
cp target/release/examples/native "$out/combined"
python3 benchmarks/v0.5.0/measure.py target/comparison "$out/v042" "$out/flame" \
    "$out/cases.csv" --variant combined "$out/combined" --rounds 11
python3 benchmarks/v0.5.0/measure.py target/comparison "$out/v042" "$out/flame" \
    "$out/rates.csv" --variant combined "$out/combined" --fractional --rounds 14
```

For isolated measurements, start each build from the same 0.4.2 source with the updated example. Build `--release --example native` and save the executable under a unique name. Pass each as `--variant NAME PATH` before the combined build. The first run used the first three variants and the second used only the resampler variant.

| Build | Only change from 0.4.2 |
|---|---|
| `capacity` | In `src/quantize/band.rs`, reserve 41 candidates up to 40 kbit/s per channel, 53 up to 64 and 64 above that. Grow by 12 when needed, including for SIMD padding. |
| `index` | In the same file, keep the first 16 step offsets and derive subsequent offsets from the candidate count. Leave vector capacity and growth unchanged. |
| `quiet` | Use the new `src/psycho/mod.rs` and `src/psycho/partition.rs` to skip spectral masking for all-zero input windows. |
| `resample` | Use the new `src/resample.rs` to evaluate eight independent fractional-rate windows together. Standard rates bypass this filter. |
