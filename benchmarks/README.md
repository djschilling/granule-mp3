# MP3 encoding benchmarks

See the [0.6.0 benchmarks](v0.6.0/README.md) for batch throughput, [individual encoder changes](v0.6.0/README.md#single-file-encoding), the [serial solver](v0.6.0/solver.md), [RDOQ refinement](v0.6.0/refinement.md), [count1 and price retries](v0.6.0/count1.md), [parallel scheduling](v0.6.0/pipeline.md), [final quantization](v0.6.0/final-quantization.md) and [adjacent scalefactors](v0.6.0/neighbors.md) against 0.5.1 and FLAME.

See the [0.5.0 development measurements](v0.5.0/README.md) for per-change timings, peak memory and byte comparisons with 0.4.2 and FLAME.

See the [0.4.2 comparison with FLAME 7f495df](flame-7f495df/README.md) for updated timings, audio quality and reproduction steps. The measurements below use the previous FLAME revision 28370fe. The archived MP3 hashes apply only to that version of the encoder.

The [runtime CPU detection benchmarks](x86-dispatch/README.md) compare the previous and current Rust builds with the pinned C reference on the same hosts. They use the six generated inputs from the [original cross-platform measurements](platforms/README.md). You can repeat them without downloading audio.

## Previous development measurements

On an Apple M5 Pro, the four-thread Rust encoder achieved **1.93× the throughput of serial Rust** and **2.02× the throughput of single-threaded FLAME** in memory. Each figure is the median of 13 per-case speed ratios. These are measurements of the [encoder](../src/encoder.rs) on one machine during development. The command-line timings use the [raw PCM example](../examples/native.rs) from that run. They exclude the new WAV reader.

## Process timings

![Wall time for 13 cases and CPU use for a continuous stereo mix](parallel.svg)

| Encoder | Wall time | CPU time | Peak RSS |
|---|---:|---:|---:|
| Rust parallel, optimized | 498.7 ms | 1,020.9 ms | 11.69 MiB |
| Rust parallel, baseline | 531.9 ms | 1,162.8 ms | 13.08 MiB |
| Rust serial | 964.5 ms | 934.0 ms | 10.81 MiB |
| FLAME in C | 1,011.3 ms | 974.0 ms | 30.59 MiB |

The [process benchmark](../scripts/compare-parallel.py) includes startup, input, encoding and output. Every encoder runs 16 times per case with balanced positions and immediate predecessors. The table sums the 13 median times and reports the largest median peak RSS. CPU time is user plus system time across all threads, collected with `wait4`. [Raw timings and hashes](parallel.csv)

Parallel Rust reduced wall time by 6.3% and CPU time by 12.2% compared with the previous parallel implementation. It improved 11 cases. Speech at 32 kbit/s took 0.1% longer and the mix at 64 kbit/s took 0.5% longer. The order flipped in individual blocks of four runs. Across those four blocks, total savings ranged from 3.6% to 9.7%. A separate [eight-round control](parallel-control.csv) saved 7.9% wall time and 13.4% CPU time. Compared with serial Rust, the new parallel version saved 48.3% wall time while using 9.3% more CPU time.

## Continuous recording

Ten copies of the mix form one 124.54-second stereo stream at 44.1 kHz and 96 kbit/s. This test is separate from the 13 cases above.

| Encoder | Wall time | CPU time | Peak RSS | × real time |
|---|---:|---:|---:|---:|
| Rust parallel, optimized | 331.9 ms | 796.1 ms | 10.95 MiB | 375.2 |
| Rust parallel, baseline | 366.3 ms | 921.4 ms | 12.19 MiB | 340.0 |
| Rust serial | 750.8 ms | 746.2 ms | 10.55 MiB | 165.9 |
| FLAME in C | 766.5 ms | 762.1 ms | 30.42 MiB | 162.5 |

The parallel encoder used an average of 2.40 cores. It achieved 2.26× serial Rust throughput and 2.31× C throughput. Savings over the previous parallel version varied more here, from 9.4% in the main run to 2.4% in the control. In the control, parallel Rust took 375.3 ms, serial Rust 762.1 ms and C 777.8 ms.

## In-memory results

The [comparison harness](../reference/examples/compare.rs) times initialization, encoding, finalization and teardown in one process. It passes up to 4,096 samples per channel at a time and reuses an output buffer. Reading, PCM conversion and validation happen outside the timer. After a warm-up round, each of the six possible orders runs three times. Median times per case sum to 454.8 ms parallel, 903.8 ms serial and 925.4 ms for C. The headline ratios use the median of the individual ratios. [All rounds](parallel-memory.csv)

### Recording length

Starting threads costs time. Serial Rust won on single-frame inputs. Parallel Rust won on both signals at every tested length of 16 frames or more. A new encoder was created for each recording. Small blocks passed to an existing encoder do not incur that startup cost.

| Input frames | Mono speech | Parallel / serial throughput | Stereo mix | Parallel / serial throughput |
|---:|---:|---:|---:|---:|
| 1 | 0.024 s | 0.75× | 0.026 s | 0.82× |
| 4 | 0.096 s | 0.92× | 0.104 s | 1.13× |
| 16 | 0.384 s | 1.32× | 0.418 s | 1.43× |
| 48 | 1.152 s | 1.44× | 1.254 s | 1.54× |
| 96 | 2.304 s | 1.52× | 2.508 s | 1.71× |
| 480 | 11.520 s | 1.74× | 12.539 s | 2.10× |
| 4,800 | 115.200 s | 1.73× | 125.388 s | 2.22× |

The [length tests](parallel-lengths.csv) repeat or truncate the speech clip at 32 kbit/s and the mix at 96 kbit/s. The number in each clip name counts 1,152-sample input frames per channel. MP3 output includes one additional delay frame.

## Audio quality

Both Rust modes matched the previous Rust MP3 bytes for all 13 cases, the continuous recording, all 14 length tests and synthetic signals across all 48 supported profiles. FFmpeg and mpg123 decoded all profiles. Recomputing [ViSQOL and SNR](quality.csv) from fresh encodes reproduced every archived value.

Rust and FLAME produced the same sizes and frame counts. Their MP3 bytes generally differ. Only speech at 64 kbit/s had identical aligned PCM throughout. The mean absolute ViSQOL difference was 0.0026 points. The largest difference was at 32 kbit/s for speech, with 3.6854 for Rust and 3.7004 for C. SNR differed by at most 0.141 dB. These results cover six short signals, including a synthetic voice also used in the mix. Repeated bitrates are correlated. Per-channel metrics cannot establish perceptual equivalence or fully capture stereo imaging. Blind listening tests on longer recordings would help.

The script checks decodability with mpg123 1.33.7 and decodes float PCM with FFmpeg 9.0.1. Cross-correlation of the mono downmix found an offset of 1,105 samples in all 26 files. After alignment it trims to the original length.

- [ViSQOL](https://github.com/google/visqol) uses the [Python port](https://github.com/talker93/visqol-python) 3.8.0 and audio SVR model. Resample 44.1 kHz signals to 48 kHz at 160/147. Disable automatic global alignment and average channel scores on the 1–5 MOS-LQO scale.
- SNR is `10 log10(sum(original²) / sum((original − decoded)²))` at the input rate without gain adjustment. `difference_snr_db` uses decoded C audio as the reference. `inf` indicates identical samples. `delta_` columns are Rust minus C.

## Environment and inputs

Measured on 2026-12-18 with macOS 27.0.1, Apple M5 Pro (arm64, 48 GiB), Rust 1.100.0 in release mode with `-Ctarget-cpu=native` and Apple Clang 21.0.0 with `-O3 -ffast-math -fomit-frame-pointer`. The [pinned C library](https://github.com/marcoarment/flame/tree/28370fe33d6177208f731a3ef1f290605d117a04) runs through a [Rust wrapper](../reference/src/lib.rs). Both implementations use CBR, 48-frame lookahead and RDOQ without ID3 or Info frames. Scheduler decisions and clock speeds affect timings.

| Clip | Source | kHz | Channels | kbit/s |
|---|---|---:|---:|---|
| speech | CA01_01 | 48 | 1 | 32, 64 |
| anna | German macOS Anna voice, 165 words/min | 44.1 | 1 | 48, 64 |
| mix | Centered Anna over stereo guitar | 44.1 | 2 | 64, 80, 96, 128 |
| guitar | guitar48_stereo | 48 | 2 | 96 |
| castanets | castanets48_stereo | 48 | 2 | 96 |
| steely | steely48_stereo | 48 | 2 | 64, 128, 320 |

[Input preparation](../scripts/compare.py) verifies the SHA-256 hashes of four WAV files from [Google's ViSQOL data](https://github.com/google/visqol/tree/a1598b143e73441b19d7ca054f55cd8f920565bf/testdata). Both encoders receive the same signed 16-bit little-endian PCM. The mix ends with the shorter track. Guitar RMS is one quarter of speech RMS. The final absolute peak is 30,000.

## Reproduce the comparison

The tables preserve development measurements. The earlier baseline implementations are outside the initial Git snapshot. You can compare the current Rust and C encoders, check archived hashes and save your own binaries for paired runs.

Run from the repository root with Python 3.12, FFmpeg, mpg123 and the [reference build tools](../CONTRIBUTING.md). The [German speech fixture](fixtures/anna-de.txt) preserves the original input to the speech synthesizer. The script uses macOS `say` with Anna unless `target/comparison/sources/de.aiff` already exists. Voice versions, toolchains and custom audio can change the hashes. Exact comparisons intentionally reject different inputs. Use portable compiler settings for distributed builds.

```sh
./scripts/setup-reference.sh
export RUSTFLAGS="-Ctarget-cpu=native"
cargo build --release --example native --locked --offline
cargo build --release --locked --offline -p flame-reference --example encode --example compare
python3.12 -m venv target/comparison/venv
target/comparison/venv/bin/python -m pip install -r benchmarks/requirements.txt
target/comparison/venv/bin/python scripts/compare.py --serial
python3 scripts/compare-parallel.py --in-memory --rounds 18
```

The first run downloads audio and writes results under `target/comparison/`. Use `target/comparison/venv/bin/python scripts/compare.py --quality-only` to rescore existing files. For a paired comparison, save both executables before changing the encoder. Rebuild the examples after your edits using the same compiler options.

The remaining historical commands require builds that reproduce the archived MP3 bytes. Use the [current benchmark commands](flame-7f495df/README.md#reproduce) for this checkout.

```sh
before=$(mktemp -d "$PWD/target/baseline.XXXXXX")
cp target/release/examples/native target/release/examples/compare "$before/"
old_native="$before/native"

# After making changes
cargo build --release --example native --locked --offline
cargo build --release --locked --offline -p flame-reference --example encode --example compare
python3 scripts/compare-parallel.py --rounds 8 --previous-native "$old_native"
mv target/comparison/parallel.csv target/comparison/parallel-control.csv
python3 scripts/compare-parallel.py --rounds 16 --previous-native "$old_native"
python3 scripts/compare-parallel.py --lengths --rounds 18 --previous-native "$old_native"
python3 scripts/check-audio.py --native --baseline "$old_native"
python3 scripts/check-audio.py --native --serial --baseline "$old_native"
```

The scripts leave the archived data unchanged. The process benchmark verifies PCM and MP3 hashes against [performance.csv](performance.csv) and [single-streaming.csv](single-streaming.csv). Regenerate the archived figures with `python3 benchmarks/parallel-chart.py` and `python3 benchmarks/chart.py`.

## Historical single-thread comparison

After serial optimization the median serial Rust time was 98.1% of the C time, with 97.4% in a repeat run. Rust won 12 of 13 cases in the main run. The median time saving against the earlier serial baseline was 41.5%. The main series used eight timed rounds after warm-up, the control used 16 and peak RSS used the median of three fresh processes. Earlier runs are independent of the current comparison.

![Historical single-thread throughput, peak RSS and estimated quality](comparison.svg)

[Timings and hashes](performance.csv) · [Raw trials](trials.csv) · [Control](single-repeat.csv) · [Continuous recording](single-streaming.csv) · [Earlier C profiling](c-profile/README.md)

To check the archived inputs and output hashes on the earlier Granule revision 9270296, run

```sh
target/comparison/venv/bin/python scripts/compare.py --serial --baseline benchmarks/pre-single/performance.csv
```

For a paired run, use the executables saved in `$before` above. The new Rust binary comes from your working tree.

```sh
target/comparison/venv/bin/python scripts/compare.py --serial --baseline benchmarks/pre-single/performance.csv \
  --previous "$before/compare" --previous-native "$before/native"
python3 scripts/repeat-comparison.py --serial --previous "$before/compare"
python3 scripts/check-audio.py --native --serial --baseline "$before/native"
```

The [control script](../scripts/repeat-comparison.py) writes `repeat.csv`. The [long-stream script](../scripts/compare-streaming.py) writes `streaming.csv`.

```sh
python3 scripts/compare-streaming.py --previous-native "$before/native" --previous-serial
```

### Optimization history

The [encoder guide](../docs/encoder.md) describes the current implementation. Each archived directory contains timings, individual trials and audio quality results from before the named change.

| Change | Baseline and additional measurements |
|---|---|
| Initial search and Huffman changes | [Baseline](baseline/) |
| Vectorized candidate generation | [Before vectorization](pre-vectorization/) |
| Distortion scoring and math approximations | [Before distortion changes](pre-distortion/) |
| Incremental Huffman regions | [Before region search](pre-regions/) |
| Lazy reconstruction | [Before lazy tables](pre-lazy/), [work counts](lazy-counts.csv) |
| Combined quantization, reconstruction, distortion and bit counting | [Before fusion](pre-fusion/), [repeat](fusion-repeat.csv) |
| Bounded gain search and reusable rows | [Before search changes](pre-search/), [work counts](search-counts.csv), [repeat](search-repeat.csv) |
| Reservoir planning and psychoacoustic masking | [Before planning changes](pre-planning/), [repeat](planning-repeat.csv), [stage split](planning-split.csv) |
| Parallel scheduling | [Before parallelism](pre-speed/), [repeat](speed-repeat.csv), [long stream](speed-streaming.csv) |
| Single-thread optimizations | [Before serial changes](pre-single/) |

In two exploratory comparisons of one, two and three candidate workers, two workers had the lowest total time. A third added about 2.7% CPU time and did not consistently improve the long stream. The four threads in the main results include the caller and the ordered solver.
