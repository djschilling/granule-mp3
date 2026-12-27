# Adjacent scalefactors in the serial solver

The starting tree includes the [previous final quantization changes](final-quantization.md). Both the serial and four-thread encoders run this search in frame order. The comparisons use the same PCM with Granule 0.5.1 and [FLAME 7f495df](https://github.com/marcoarment/flame/tree/7f495df1fab3872e51bdd28ddcdc6dec3a5777c1).

## Where the work goes

An [untimed count](neighbors-counts.csv) across the [21 active profiles](../flame-7f495df/cases.csv) found 892,219 legal ±1 trials. Of these, 798,316 changed the quantized coefficients. The search scored the current band 511,675 times. The initial budget check let 125,696 trials through, 78,037 required a full Huffman search and 23,557 won.

We measured two changes independently and together.

- **Shared scoring** (`scores`) reconstructs the accepted band and its first changed neighbor in one pass. Each candidate keeps its own noise and energy sums in line order. A bitwise OR detects a silent band and selects its precomputed energy. This matters because the table and the running sum can round differently. The second trial still uses the original scalefactor as its starting point and compares against the latest accepted score.
- **Magnitude reduction** (`merged`) finds the trial maximum while copying absolute coefficients into the unsigned Huffman scratch buffer. The maximum selects the same codebook family as the separate scan.

## Method

We used an Apple M5 Pro, macOS 27.0.1 and Rust 1.100.0. All times are sums of per-profile medians in milliseconds. One warmup preceded each set of timed rounds. Execution order rotated across builds. The [first run](neighbors.csv) used five rounds. The [repeat](neighbors-repeat.csv) rebuilt the executables from source and used six. The totals exclude two additional controls for silence and speech with pauses. FLAME ran on one thread. The four Rust threads include the caller.

## Whole-file wall time

| Build | Serial, first | Serial, repeat | Four threads, first | Four threads, repeat |
|---|---:|---:|---:|---:|
| FLAME | 1,804.71 | 1,905.06 | — | — |
| 0.5.1 | 1,692.50 | 1,833.32 | 865.85 | 932.72 |
| Starting tree | 1,645.29 | 1,725.16 | 795.95 | 848.43 |
| Shared scoring | 1,640.53 | 1,722.68 | 789.88 | 849.97 |
| Magnitude reduction | 1,647.24 | 1,738.92 | 800.10 | 846.27 |
| Both | 1,632.52 | 1,733.53 | 792.98 | 840.97 |

## Inside the solver

The [serial stage timings](neighbors-detail.csv) use separate instrumented builds. The neighbor search is part of polishing, which is part of the solver. [Retired instructions](neighbors-instructions.csv) cover the entire serial process.

| Build | Neighbor search | Polishing | Solver | Instructions (billions) |
|---|---:|---:|---:|---:|
| Starting tree | 89.30 | 131.80 | 524.01 | 30.01 |
| Shared scoring | 85.32 | 128.15 | 520.74 | 30.02 |
| Magnitude reduction | 89.30 | 132.15 | 525.38 | 29.99 |
| Both | 84.80 | 127.53 | 518.80 | 30.00 |

## Decision

Keep shared scoring. It cut the neighbor search by 4.45% and improved 20 of 21 profiles in the instrumented run. Polishing took 2.77% less time and the solver took 0.62% less. The serial process retired 0.03% more instructions and used 0.54% fewer cycles. The two independent chains can overlap even when the instruction count barely changes.

Across complete files, serial time fell by 0.29% and 0.14% compared with the starting tree. Four-thread time fell by 0.76% in the first run and rose by 0.18% in the repeat. These small shifts depend on scheduling and run order. The repeat reached 1.106× the throughput of single-threaded FLAME in serial mode and 2.241× with four threads. These ratios include all earlier work since 0.5.1.

Leave out the magnitude reduction. On its own it was slower in both serial runs. Combining it with shared scoring improved the instrumented search a little further, but the serial repeat took 0.49% longer than the starting tree.

A [paired check](neighbors-paired.csv) alternated the starting tree and shared scoring on each input after warmup. Across ten pairs per profile, the sums of medians fell by 2.22% serially and 0.94% with four threads. Shared scoring won only 103 of 210 serial pairs and 108 of 210 parallel pairs. The data support a faster neighbor search. They do not establish a consistent whole-file speedup.

## Output checks

In both full comparisons every serial and parallel Rust output matched 0.5.1 byte for byte, including warmups, silence and pauses. The harness independently checked the archived Rust and C digests for the 21 active inputs. FLAME has its own output baseline.

The regression tests compare both states against separate reconstructions, including zero coefficients, signed extremes, short remainders, envelope weighting, side channels and both step sizes. A second test starts with a silent band and checks that the first successful neighbor can either stay selected or be replaced by the second.
The selected build matched 0.5.1 on 48 CBR profiles in both encoder modes and all three batch strategies. FFmpeg and mpg123 decoded both individual modes. Another 96 deterministic PCM inputs matched the starting tree and 0.5.1. Under Rosetta, both x86-64 modes matched the x86-64 release across all 21 active inputs. All performance measurements above used native arm64.

## Short experiments

The [screening results](neighbors-screening.csv) compare each prototype separately against the starting tree, 0.5.1 and FLAME. Each group used one warmup and three rounds on speech at 64, mix at 96, guitar at 96, mix48 at 80 and steely at 128 and 320 kbit/s. These short runs guided selection for longer measurements.

| Group | Changes tried separately |
|---|---|
| 1 | Reuse the step factors (`factors`), borrow the band once (`local`), combine magnitude copy and reduction (`merged`), delay the original family check (`margin`). |
| 2 | Bound the scan by the previous count1 end and edited band (`limit`), find the last pair from that bound (`end`), screen against zero distortion (`bound`), fuse rounding with reconstruction (`fuse`). |
| 3 | Score two bands together with a separate fallback for silence (`pairscore`), defer both family checks (`defer`), index the first candidate directly (`direct`), cache the previous rate estimate (`cache`). |
| 4 | Rank Huffman splits per row (`row`) or globally (`packed`), delay resolving the winning region rules (`lazy`) or the count1 shift flag (`shift`). |

## Reproduction

Prepare the [PCM corpus](README.md#reproduction). From the repository root at this revision, run the [variant builder](solver.py) with the v0.5.1 tag available locally.

```sh
./scripts/setup-reference.sh
cargo build --locked --offline --release -p flame-reference --example encode
python3 benchmarks/v0.6.0/solver.py target/comparison target/release/examples/encode target/neighbors.csv --neighbors --rounds 6
```

For the separate diagnostic run, time each of the three passes in `polish` across all units and accumulate durations with `Instant`. Time the coarse search, refinement with retries, polishing and the whole solve separately. Use five rotating serial rounds after warmup. Collect hardware counters with macOS `/usr/bin/time -l` in three separate serial runs per profile.
