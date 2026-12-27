# Count1 and repeated bit prices

The starting tree includes the [previous RDOQ changes](refinement.md). We compared four isolated changes and their combination with that tree, Granule 0.5.1 and [FLAME 7f495df](https://github.com/marcoarment/flame/tree/7f495df1fab3872e51bdd28ddcdc6dec3a5777c1). The Apple M5 Pro ran native release builds with Rust 1.100.0. All times are sums of per-profile medians in milliseconds over [21 active profiles](../flame-7f495df/cases.csv). Lower is better.

## Inside the serial solver

[Phase measurements](count1-detail.csv) used separate instrumented executables with one warmup and five timed rounds in rotating order. The count1 timer covers individual and joint edits through both passes. The layout timer covers all calls to Huffman layout selection. The retry timer covers optional probes after a frame fits, including table extension and full refinement. The intervals overlap.

| Build | Count1 edits | Huffman layout | Price retries | Refinement incl. retries | Solver |
|---|---:|---:|---:|---:|---:|
| Starting tree | 65.32 | 96.85 | 53.73 | 276.14 | 558.19 |
| Active lines | 64.25 | 96.92 | 53.05 | 274.00 | 555.74 |
| Silent bands | 64.74 | 93.07 | 53.13 | 271.68 | 549.66 |
| Bit price | 65.52 | 96.63 | 52.83 | 273.87 | 554.02 |
| Repeated probes | 65.46 | 96.35 | 52.56 | 274.44 | 555.39 |
| All four | 64.11 | 93.03 | 52.47 | 271.92 | 551.64 |

With all four changes, count1 edit time fell by 1.84% (18 of 21 inputs faster), layout time by 3.95% (20 of 21) and retry time by 2.35% (15 of 21). Total solver time fell by 1.17%. The largest isolated reduction in solver time came from checking silent bands in groups of eight.

## Whole-file results

The [first comparison](count1.csv) used five timed rounds per input and the [repeat](count1-repeat.csv) used six with fresh builds. Each run included a warmup, rotated execution order and measured startup, PCM input and MP3 output. The four-thread mode keeps the solver on one thread. FLAME uses a single thread. CPU times, peak RSS and separate silence and speech/pause controls are in the CSV files.

| Build | Serial | Four threads | Serial repeat | Four-thread repeat |
|---|---:|---:|---:|---:|
| FLAME | 1,837.54 | — | 1,781.16 | — |
| Granule 0.5.1 | 1,733.99 | 880.24 | 1,669.56 | 852.41 |
| Starting tree | 1,683.85 | 845.16 | 1,639.49 | 804.49 |
| Active lines | 1,687.34 | 837.90 | 1,632.10 | 809.42 |
| Silent bands | 1,666.64 | 843.30 | 1,635.70 | 803.37 |
| Bit price | 1,690.72 | 843.19 | 1,645.93 | 811.20 |
| Repeated probes | 1,690.78 | 844.75 | 1,644.36 | 809.76 |
| All four | 1,690.94 | 839.19 | 1,634.27 | 810.46 |

Relative to the starting tree, the combined build took **0.42% longer serially** and **0.71% less time with four threads** in the first run. In the repeat it took **0.32% less time serially** and **0.74% longer with four threads**. Only the silent-band check reduced wall time in both modes in both runs. The bit price and retry changes individually took slightly longer serially in both comparisons, even though the optional probes were faster in the instrumented run.

Compared with 0.5.1 the combined build took 2.48% and 2.11% less time serially and 4.66% and 4.92% less time with four threads. This includes the earlier solver and worker changes. Relative to FLAME its throughput was 1.087× and 1.090× serially and 2.190× and 2.198× with four threads.

Serial silence took 7.95 ms versus 7.55 ms at the start and 7.67 ms versus 7.54 ms in the repeat. Parallel silence went in opposite directions between runs. Speech with pauses was faster for both modes in both runs.

[Hardware counters](count1-instructions.csv) were recorded with macOS `/usr/bin/time -l` in three separate serial runs per input. The combined build retired 0.06% fewer instructions and used 0.55% fewer cycles in aggregate. It used fewer cycles on 14 of 21 inputs. Iterating only the active lines increased the instruction total by 0.04% in isolation, while skipping repeated probes reduced it by 0.07%.

### Paired check and decision

The [paired check](count1-paired.csv) compared the starting build and the combined build directly. Each profile and mode had one warmup pair and ten timed pairs, alternating which executable ran first. Every output matched the archived Rust digest. The final column counts pairs in which the combined build was faster. Negative percentage changes mean less elapsed time.

| Mode | Starting tree (ms) | All four (ms) | Reduction | Profiles with lower median time | Pairs won |
|---|---:|---:|---:|---:|---:|
| Serial | 1,576.21 | 1,567.70 | 0.54% | 15/21 | 112/210 |
| Four threads | 775.32 | 773.12 | 0.28% | 14/21 | 112/210 |

We kept all four changes. The measured solver phases and the paired comparison improved, with no repeatable whole-file slowdown for the combined build. The whole-file differences are small and changed direction across runs. They do not establish a consistent throughput gain over the starting tree.

## Byte comparisons

The native harness checked every Rust MP3 against the serial 0.5.1 output, including warmups. FLAME had its own expected output. Both reference files had to match the archived SHA-256 digests. The instrumented and instruction-counter runs checked the archived Rust digest independently.

The final serial and parallel encoders matched 0.5.1 on all 48 CBR profiles. FFmpeg and mpg123 decoded every profile. All 48 also matched in automatic, serial and parallel batches. For 96 additional deterministic PCM cases both modes matched the starting build and 0.5.1. On x86-64 under Rosetta, both modes matched the x86-64 build of 0.5.1 across the 21 corpus profiles. All timings used native Apple Silicon.

## How often did the solver repeat work?

[Untimed counters](count1-probes.csv) cover 9,435 solver calls. Both builds performed 20,167 coarse probes, 236 extra attempts to fit the budget and 36 table extensions. Optional price probes fell from 2,118 to 2,089. The second probe on a flat segment ran 38 times instead of 67. This removed all 29 immediate repetitions in the corpus. Joint count1 tests fell from 1,292,101 to 1,289,524 because those redundant trials also repeated coefficient refinement.

In the counter file, `same` counts consecutive identical optional prices. The separate `reused` column counts prices seen in the coarse search at the same table depth. Storing a whole rejected candidate for that case did not give a clear benefit in screening. The final implementation keeps a single rounded price with each trial.

## What changed

- **Active lines** (`lanes`). A joint count1 edit flips a subset of a four-line group. Reuse the trim iterator to visit just the selected lines. If the group spans two bands, align each two-bit mask to the top of the four-bit pattern. Both sums still accumulate from the lowest spectral index up.
- **Silent bands** (`chunks`). The Huffman layout search tests whether a band in the count1 tail is empty. Compare eight coefficients at a time, then check the remaining lines. Keep the same gap boundaries, alternate alignments and table selection order.
- **Bit price** (`price`). Retain the rounded `f32` price used to select the frame's units. The same value enters coefficient refinement for every granule and channel. The solver still uses the original `f64` logarithm to choose later probes.
- **Repeated probes** (`retry`). On a flat section of the reservoir cost curve, a rejected trial can move across the target and cause a second request for the same price. Skip it only when the next call cannot extend the candidate tables. The fallback that raises the price until a frame fits is unchanged.

## Preliminary trials

[Screening results](count1-screening.csv) cover the [six-profile subset](experiments.md#screening). Each trial starts from the same unmodified tree. Every group includes the three controls. We ran one warmup and three timed rounds per profile, rotating and reversing the execution order. Compare within each group.

| Group | Changes tested separately |
|---|---|
| 1 | Precompute masks in tie order (`masks`), split drop and fill loops (`passes`), use bounded four-bit indices (`nibble`), or precompute Huffman length differences (`delta`). |
| 2 | Skip duplicate probes (`skip`), retain the last rejected coarse candidate (`cache`), compute the bit price once per refinement (`hoist`), or share it with selection (`reuse`). |
| 3 | Iterate set bits (`active`), derive energy changes from their count (`energy`), inline the joint edit (`inline`), or start the fill pass in the first eligible band (`high`). |
| 4 | Fuse the reverse boundary search with bit counting (`fused`), locate each band's first nonzero line once (`gap`), group zero checks by eight (`chunks`), or search for the count1 boundary in blocks of 16 (`locate`). |

## Reproduction

Prepare the [PCM corpus](README.md#reproduction) and use the [variant builder](solver.py) from the repository root at this revision. It uses a temporary checkout of v0.5.1 and the local Rust sources. Run with six rounds for the repeat.

```sh
./scripts/setup-reference.sh
cargo build --locked --offline --release -p flame-reference --example encode
python3 benchmarks/v0.6.0/solver.py target/comparison target/release/examples/encode target/count1.csv --count1 --rounds 5
```
