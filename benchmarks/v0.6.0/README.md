# Granule 0.6.0 benchmarks

See the [serial solver comparison](solver.md), [RDOQ refinement results](refinement.md), [count1 and bit price measurements](count1.md), [parallel scheduling](pipeline.md), [final quantization](final-quantization.md) and [adjacent scalefactors](neighbors.md) for isolated changes, solver timings and whole-file comparisons.

## Release comparison

The [release measurements](release.csv) cover 21 speech and music profiles on an Apple M5 Pro, macOS 27, Rust 1.100.0. We ran each executable once to warm up, rotated the order for seven timed runs and summed the per-profile medians. Wall time includes startup and file I/O. CPU time includes all threads. Peak RSS is the largest median among the profiles.

| Encoder | Threads | Wall (ms) | CPU (ms) | Peak RSS (MiB) | Throughput vs FLAME |
|---|---:|---:|---:|---:|---:|
| FLAME 7f495df | 1 | 1,825.79 | 1,763.29 | 30.56 | 1.00× |
| Granule 0.5.1 | 1 | 1,744.52 | 1,673.73 | 10.08 | 1.05× |
| Granule 0.6.0 | 1 | 1,659.25 | 1,607.09 | 9.98 | 1.10× |
| Granule 0.5.1 | 4 | 887.56 | 1,901.34 | 10.84 | 2.06× |
| Granule 0.6.0 | 4 | 810.73 | 1,905.64 | 10.78 | 2.25× |

Compared with 0.5.1, wall time fell 4.9% serially and 8.7% with four threads. One serial profile took 0.8% longer (steely at 128 kbit/s). All 21 four-thread profiles finished faster, though aggregate CPU time rose 0.2%. The two separate controls show a regression for parallel silence (8.55 to 9.80 ms) and improvements for speech with pauses in both modes. Every Granule output matched the serial 0.5.1 baseline byte for byte. Every FLAME output matched its own baseline.

The [release batch run](release-batch.csv) used the five-run protocol described below. Times are milliseconds per complete batch. Concurrent FLAME uses the faster median of the two process limits. The last column compares automatic file scheduling with the default sequential batch in 0.5.1. The default in 0.6.0 still processes one file at a time.

| Input | 0.5.1 | FLAME sequential | FLAME concurrent | 0.6.0 --jobs auto | Speedup vs 0.5.1 |
|---|---:|---:|---:|---:|---:|
| 64 × 20 ms mono | 38.99 | 358.21 | 106.81 | 8.81 | 4.43× |
| 32 × 500 ms stereo | 130.62 | 370.14 | 72.50 | 22.23 | 5.88× |
| 2 × 60 s mono | 325.03 | 591.00 | 305.69 | 160.06 | 2.03× |
| 8 × 8 s stereo | 431.70 | 829.95 | 122.36 | 110.60 | 3.90× |
| 17 mixed mono | 98.99 | 280.25 | 124.58 | 42.52 | 2.33× |

Use the [batch reproduction steps](#method-and-reproduction) to build the 0.5.1 CLI and the pinned FLAME reference. For single-file measurements, prepare the PCM corpus as described under [Single-file encoding](#single-file-encoding). Build the release examples and run the following from the repository root with `out` pointing to the extracted 0.5.1 tree.

```sh
cargo build --manifest-path "$out/Cargo.toml" --locked --offline --release --example native
cargo build --locked --offline --release -p flame-reference --example encode
cargo build --locked --offline --release --example native
python3 benchmarks/v0.5.0/measure.py target/comparison "$out/target/release/examples/native" \
  target/release/examples/encode "$out/release.csv" --baseline-name v051 \
  --variant v060 target/release/examples/native --rounds 7
```

## Parallel batch encoding

These numbers measure the time to finish a **whole batch**, including CLI startup, WAV input and MP3 output. They do not measure the latency of encoding a single file. These measurements predate the single-file experiments and use the 0.5.1 Rust encoder.

### Results

Median milliseconds for five runs after a warmup on an Apple M5 Pro with 18 logical CPUs, macOS 27.0.1, Rust 1.100.0 and Apple Clang 21.0.0. Lower is better. The baseline uses the default 0.5.1 batch mode. FLAME uses the [pinned 7f495df CLI](https://github.com/marcoarment/flame/tree/7f495df1fab3872e51bdd28ddcdc6dec3a5777c1) in separate processes for independent files.

| WAV inputs | 0.5.1 | FLAME one at a time | FLAME concurrent¹ | Jobs 4, serial | Jobs 4, parallel | Jobs auto | Speedup vs 0.5.1 |
|---|---:|---:|---:|---:|---:|---:|---:|
| 64 × 20 ms mono | 31.45 | 304.85 | 92.14 | 12.09 | 14.19 | 7.91 | 3.98× |
| 32 × 500 ms stereo | 124.70 | 364.27 | 72.56 | 52.07 | 40.81 | 21.84 | 5.71× |
| 2 × 60 s mono | 235.02 | 472.90 | 241.98 | 237.26 | 139.22 | 140.94 | 1.67× |
| 8 × 8 s stereo | 282.77 | 593.13 | 104.12 | 160.67 | 89.92 | 91.98 | 3.07× |
| 17 mixed mono | 78.73 | 213.65 | 99.14 | 83.67 | 48.54 | 41.57 | 1.89× |

¹ Faster median of two configurations, up to four and up to 18 processes. Process launch and Python orchestration account for part of the difference, especially for 20 ms clips. The [full results](batch.csv) include both configurations and comparable pools of 0.5.1 processes. For example, two 0.5.1 processes with four threads each took 141.95 ms for the 60 s pair, close to the new automatic mode at 140.94 ms.

- For many short files, automatic mode used up to 18 serial encoders. Two long files could each use a four-thread encoder. For eight equal files, eight serial encoders took 91.98 ms. Four parallel encoders were slightly faster at 89.92 ms with an explicit limit of four files.
- The mixed batch repeats 20 ms, 500 ms, 3 s and 250 ms four times, then adds a 16 s file. Starting the largest file first with four available parallel encoders took 41.57 ms. Forcing serial encoders took 69.64 ms. File size only approximates work, especially across WAV formats, sample rates and channel counts.
- With one job, the largest difference from 0.5.1 was a 5.6% slowdown on the 60 s pair. A separate [18-round control](control.csv) rotated all six orderings of the three commands after warmup. Medians were 227.67 ms for 0.5.1, 235.28 ms for the new default and 225.36 ms for explicit `--jobs 1`. The latter two use the same code path. The initial slowdown did not repeat consistently.

### Method and reproduction

[batch.py](batch.py) generates deterministic 48 kHz, signed 16-bit WAVs with transients, periodic waveforms and noise. All runs encode 96 kbit/s CBR. Each variant receives identical files. The script rotates the order between trials, waits for all processes and hashes output outside the timed interval. It checks every Rust file against the corresponding 0.5.1 output, including warmup, and every C file against sequential FLAME. Rust and C use separate baselines. The CSV digest is SHA-256 over the concatenated binary SHA-256 digests in input order.

Run from the repository root with Python 3, Rust and the [reference build prerequisites](../../CONTRIBUTING.md). Use a quiet machine. The Python process pools default to the logical CPU count reported by the OS. Use `--cpus N` to match the CPUs available to Rust if the OS imposes a quota.

```sh
out=$(mktemp -d)
git archive v0.5.1 | tar -x -C "$out"
cargo build --manifest-path "$out/Cargo.toml" --release --locked --offline --bin granule
cargo build --release --locked --offline --bin granule
./scripts/setup-reference.sh
python3 benchmarks/v0.6.0/batch.py "$out/target/release/granule" "$out/results.csv"
python3 scripts/check-batch.py --baseline "$out/target/release/granule"
```

The last command needs FFmpeg. It checks JSON Lines, RF64 and errors, then compares 48 CBR profiles in three batch modes with 0.5.1. Each profile includes four raw PCM lengths, an ID3 title and gapless metadata.

## Single-file encoding

The [final comparison](retained.csv) uses the same Apple M5 Pro as the batch test. The serial and four-thread Rust encoders each process one file at a time. FLAME 7f495df runs on a single thread. We compare these changes individually against the starting tree, the 0.5.1 tag and FLAME.

- **Gain search** initializes the 39 scratch rows with a single clear on this machine and keeps the probe out of line. It preserves the first candidate on ties.
- **Worker lookahead** lets the two band workers prepare up to 28 nonzero steps per band instead of 20 while waiting for the previous frame. Only the parallel encoder uses this work. The exact price still selects the depth. The 48-frame reservoir lookahead, calibration and feedback order are unchanged.

Each time sums per-case medians for the 21 active [corpus profiles](../flame-7f495df/cases.csv). The runner rotates execution order and takes seven timed runs after one warmup. CPU time includes all threads. Peak RSS is the largest median across cases. Silence and speech/pause controls are separate.

| Build | Serial wall (ms) | Parallel wall (ms) | Serial CPU (ms) | Parallel CPU (ms) | Serial RSS (MiB) | Parallel RSS (MiB) |
|---|---:|---:|---:|---:|---:|---:|
| FLAME | 1,703.07 | — | 1,651.98 | — | 30.56 | — |
| Granule 0.5.1 | 1,608.07 | 808.53 | 1,558.14 | 1,733.30 | 10.06 | 10.80 |
| Starting tree | 1,628.66 | 818.23 | 1,579.66 | 1,752.77 | 10.09 | 10.84 |
| Gain search only | 1,626.91 | 823.41 | 1,577.25 | 1,767.63 | 9.92 | 10.73 |
| Worker lookahead only | 1,625.30 | 806.65 | 1,578.33 | 1,758.86 | 9.91 | 10.77 |
| Both changes | 1,615.34 | 805.25 | 1,569.69 | 1,757.68 | 9.92 | 10.89 |

Relative to the starting tree, the final build used **0.82% less wall time serially** and **1.59% less with four threads**. The two controls had identical executable bytes, yet the 0.5.1 run was 1.26% and 1.19% faster than the starting run. Compared with 0.5.1, the final build took 0.45% longer serially and 0.40% less time in parallel. Neither result establishes a speedup over the release.

The worker change alone reduced parallel time on 16 of 21 inputs against the starting tree. The combined build was faster on 14 of 21 in each mode. Its throughput was **1.054×** serial and **2.115×** with four threads relative to FLAME. The targets of 1.15× and 2.40× remain open.

On the pause control, the final build took 37.96 ms serially and 24.38 ms in parallel compared with 36.36 and 24.10 ms at the start. On silence it took 7.55 and 7.16 ms compared with 7.29 and 7.17 ms.

Two additional runs used five timed rounds each. Across [120 seconds of silence and ten speech/pause cycles](long-pauses.csv), the final build took 153.20 / 111.17 ms (serial / parallel) against 152.35 / 110.42 ms for the starting tree. Across [four resampling profiles](fractional.csv), it took 313.93 / 146.98 ms against 314.31 / 152.00 ms. Repeat with `--long-pauses` or `--fractional`, omit the two isolated variants and set `--rounds 5`.

The runner checks every output after timing, including warmups. All Rust output must match the 0.5.1 MP3 byte for byte. FLAME has its own expected output. Both baselines must also match the archived SHA-256 digests on this target. See the [experiment log](experiments.md) for profiling, rejected changes, allocation counts and the isolated search diagnostic.

### Reproduction

Prepare the [seven raw PCM files](../flame-1a4f065/README.md#reproduce-the-main-and-additional-sets) under `target/comparison`, including `mix48.raw`. The [measurement tool](../v0.5.0/measure.py) requires macOS or Linux. Run from the repository root at this revision. The isolated variants below copy one source file at a time into a clean 0.5.1 tree. The batch-only changes do not affect the native example, so the 0.5.1 executable can also serve as the second control.

```sh
set -eu
out=$(mktemp -d)
git archive v0.5.1 | tar -x -C "$out"
for build in v051 clear deep final; do
    git show v0.5.1:src/quantize/search.rs > "$out/src/quantize/search.rs"
    case "$build" in
        clear) cp src/quantize/search.rs "$out/src/quantize/" ;;
        deep) cp src/quantize/band.rs "$out/src/quantize/" ;;
        final) cp src/quantize/band.rs src/quantize/search.rs "$out/src/quantize/" ;;
    esac
    cargo build --manifest-path "$out/Cargo.toml" --locked --offline --release --example native
    cp "$out/target/release/examples/native" "$out/$build"
done
./scripts/setup-reference.sh
cargo build --locked --offline --release -p flame-reference --example encode
cargo build --locked --offline --release --example native
python3 benchmarks/v0.5.0/measure.py target/comparison "$out/v051" \
    target/release/examples/encode "$out/comparison.csv" --baseline-name v051 \
    --variant base "$out/v051" --variant clear "$out/clear" --variant deep "$out/deep" \
    --variant final "$out/final" --rounds 7
python3 scripts/check-audio.py --native --baseline "$out/v051"
python3 scripts/check-audio.py --native --serial --baseline "$out/v051"
```

The audio checks also require FFmpeg and mpg123.
