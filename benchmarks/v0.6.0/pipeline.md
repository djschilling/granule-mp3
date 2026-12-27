# Parallel encoder scheduling

The [count1 and bit price pass](count1.md) is the starting tree (`current`). The caller analyzes PCM, chooses stereo modes and writes MP3 frames. Two builders alternate frames. One solver advances the 48-frame preview, assigns the bit budget and quantizes in output order.

## Where the threads spend time

[Stage timings](pipeline-stages.csv) are sums of per-profile medians in milliseconds for the [21 active inputs](../flame-7f495df/cases.csv). Separate instrumented release builds used Rust's `Instant` and per-stage counters with one warmup and three rotating rounds. These elapsed intervals overlap across threads. They include scheduling delays. The solver's startup wait is part of its total input wait, and the final drain includes planning and quantization. The timers cover the encoder stages. Whole-file measurements below also include process startup, PCM input and file output.

The starting serial encoder spent 235.12 ms on input analysis, 57.29 ms on stereo processing, 592.55 ms building tables and sampling curves, 38.82 ms planning, 550.16 ms quantizing, 18.82 ms applying and updating feedback and calibration, and 21.23 ms packing frames.

| Parallel stage | Starting tree | Updated workers |
|---|---:|---:|
| Caller analysis and stereo | 305.67 | 322.05 |
| Caller waiting for results | 358.53 | 340.80 |
| Caller bitstream packing | 25.31 | 26.16 |
| Builder 0 / 1 preparing candidates early | 154.18 / 152.39 | 257.32 / 256.01 |
| Builder 0 / 1 waiting for prices | 297.66 / 309.02 | 254.47 / 262.81 |
| Builder 0 / 1 selecting and extending at the exact price | 114.50 / 113.38 | 39.32 / 38.31 |
| Solver waiting for builders, including startup | 47.17 | 35.37 |
| Of which, first 48 frames | 23.23 | 22.98 |
| Solver completing curves, queueing and sending prices | 41.29 | 44.44 |
| Solver budget planning | 44.10 | 44.69 |
| Solver quantization | 547.32 | 559.71 |
| Solver final drain | 69.27 | 69.60 |

Both workers had similar workloads. They were often waiting for the preceding frame's price. The updated workers use their last active price cutoff to decide which unpenalized bands to prepare early. For these bands they compute up to 24 nonzero steps, keeping the existing 28-step limit during startup and for bands with a hole penalty. A worker with no price history starts with an infinite cutoff. If the exact price is available, the worker can still skip speculation.

The solver's input wait fell by 25% in this run. Final quantization still dominates the ordered thread. Moving work earlier increases speculative computation, so the shorter wait does not translate directly into elapsed time saved.

## Whole-file comparison

Apple M5 Pro, macOS 27.0.1, Rust 1.100.0. We used the streaming native example with PCM input and MP3 output. [FLAME 7f495df](https://github.com/marcoarment/flame/tree/7f495df1fab3872e51bdd28ddcdc6dec3a5777c1) uses one thread. The [first run](pipeline.csv) used one warmup and five timed rounds. The [repeat](pipeline-repeat.csv) used one warmup and six timed rounds with the final code. Execution order rotated. Times sum per-profile medians over 21 active inputs in milliseconds. Compare within each run because absolute times varied.

| Build | Serial | Four threads | Serial repeat | Four-thread repeat |
|---|---:|---:|---:|---:|
| FLAME | 1,861.03 | — | 1,626.47 | — |
| Granule 0.5.1 | 1,781.67 | 931.24 | 1,545.35 | 763.16 |
| Starting tree | 1,741.17 | 884.57 | 1,500.91 | 724.54 |
| Previous center, up to 28 steps | 1,758.22 | 866.69 | 1,499.76 | 714.35 |
| Bounded price channel alone | 1,753.95 | 911.38 | — | — |
| Previous center and bounded channel | 1,749.52 | 858.49 | — | — |
| Previous cutoff, up to 24 steps | 1,738.52 | 847.72 | 1,501.23 | 712.29 |

The 24-step schedule (`limit24`, then `worker` with the cutoff calculation shared) reduced parallel wall time by **4.17%** and **1.69%** over the starting tree, improving 15 and 16 of 21 profiles. The bounded price channel alone took 3.03% longer and was dropped. Serial encoding uses the same algorithm throughout. Its elapsed time moved by −0.15% and +0.02% for the retained schedule.

In the repeat the four-thread encoder took 6.67% less time than 0.5.1 and delivered 2.28× the throughput of single-threaded FLAME. The additional speculative work cost 1.89% more CPU time across threads than the starting tree (1,661.33 vs 1,630.44 ms). Peak median RSS was 10.80 MiB for both. The separate parallel silence and pause controls took 7.05 and 21.77 ms vs 7.14 and 21.95 ms initially in that run. Both controls were slower in the first run.

### Paired confirmation

In the [ten-pair check](pipeline-paired.csv) the four-thread encoder took **1.40% less time** (708.83 vs 718.90 ms). It won 144 of 210 pairs and had a lower median on 16 of 21 profiles. Total CPU time across threads rose by 2.24%. The four mono cases together were nearly flat. The largest relative slowdown was speech at 64 kbit/s (9.12 vs 8.98 ms). Serial elapsed time changed by −0.12% (1,490.57 vs 1,492.38 ms).

The paired CSV gives the median of each program's measurements and the median percentage change across matched pairs. Those statistics can have different signs. Negative percentages indicate shorter elapsed time.

## Output checks

Once the solver supplies the actual price, every band uses the original stopping condition. A worker can discard unused candidates or resume a band it skipped. The regression test compares both paths against direct evaluation at the exact zero-step threshold, adjacent floating-point values and deeper searches. Frame order, reservoir accounting, calibration, feedback and the four-frame streaming delay are unchanged.

The full comparisons checked every Rust file, including warmups, byte for byte against serial 0.5.1. The archived PCM, Rust and C digests were verified separately. FLAME outputs were checked against their own baseline. The instrumented and paired runs independently verified each Rust output against its archived digest.

All 48 CBR profiles matched 0.5.1 in serial and parallel encoding. Both FFmpeg and mpg123 decoded every result. Automatic, serial and parallel batch runs also matched 0.5.1 on all 48 profiles. The reproduction steps below generated the same three native executables used for the final comparison.

Both modes matched the starting tree and 0.5.1 on 96 additional deterministic PCM inputs. On x86-64 under Rosetta, both matched the x86-64 build of 0.5.1 for all 21 corpus profiles. All timing results use native Apple Silicon.

## Preliminary trials

The [screening data](pipeline-screening.csv) use the [six-profile subset](experiments.md#screening), one warmup and three measured rounds in rotating and reversing order. Each group includes FLAME, 0.5.1 and the starting tree. Compare within each group. All times are sums of per-profile medians in milliseconds.

| Group | Changes relative to the starting tree |
|---|---|
| 1 | Use the previous cutoff for speculation on unpenalized bands (`hint`), always speculate (`all`), or use a preallocated price channel with 52 slots (`bound`). |
| 2 | Release consumed stereo input on the builder (`cleanup`), submit the next job before collecting the oldest result (`early`), defer unpenalized bands during startup (`startup`), or combine `bound` and `hint` (`combo`). |
| 3 | Limit speculative work on unpenalized bands to 12, 18 or 24 steps with the previous cutoff (`limit12`, `limit18`, `limit24`), try eight times that cutoff (`some`), or repeat the original `hint`. |

For the full comparison, `center` uses the last sampling center directly instead of scaling the previous cutoff by eight. The `bounded` experiment uses five price slots, matching the existing job queues. The solver sends one price per job after startup. Each builder clears deferred silence notifications before applying an active price.

## Reproduction

Prepare the [PCM corpus](README.md#reproduction). From the repository root at this revision, build the release, the starting tree with the previous solver changes, and the final parallel encoder. The batch CLI is outside the native example's execution path.

```sh
out=$(mktemp -d)
git archive v0.5.1 | tar -xf - -C "$out"
build_native() {
    cargo build --locked --offline --release --example native --manifest-path "$out/Cargo.toml" &&
        cp "$out/target/release/examples/native" "$out/$1"
}
build_native v051
for file in band huffman polish rdoq search solve; do
    cp "src/quantize/$file.rs" "$out/src/quantize/"
done
build_native current
cp src/quantize/parallel.rs "$out/src/quantize/"
build_native worker
./scripts/setup-reference.sh
cargo build --locked --offline --release -p flame-reference --example encode
python3 benchmarks/v0.5.0/measure.py target/comparison "$out/v051" \
    target/release/examples/encode "$out/results.csv" --baseline-name v051 \
    --variant current "$out/current" --variant worker "$out/worker" --rounds 6
```

For the paired check, alternate the order of the starting and updated encoders for each profile and mode. Reverse the starting order on alternate profiles and between modes. Discard one warmup, compare the next ten pairs and check each MP3 against the archived SHA-256 digest.
