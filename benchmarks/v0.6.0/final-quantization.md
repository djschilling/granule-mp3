# Final quantization in the ordered solver

The starting point is the [parallel scheduling pass](pipeline.md). Both Rust modes run the final quantization on one ordered thread. We compared three changes independently with the starting tree, the 0.5.1 tag and the [pinned FLAME 7f495df reference](https://github.com/marcoarment/flame/tree/7f495df1fab3872e51bdd28ddcdc6dec3a5777c1).

## Changes evaluated

- **Suffix reuse** (`suffix`). When a trial reducing large high-frequency coefficients to ±1 fails, extend its scratch spectrum by one band. Keep the existing ten-edit limit across rejected attempts. Prepend the new band index so the distortion sum still runs in ascending order. After acceptance, use the new region boundary and reset the trial count.
- **Scalefactor widths** (`width`). Derive a lookup table at compile time from the 16 MPEG scalefactor codes. One group must use exactly one fewer bit. For that fixed width, the cheapest compatible code has the smallest sufficient width for the other group. Keep the first code on ties.
- **Pair shortcut** (`pair`). For normal rounding with no envelope correction and no current hole penalty, the existing eligibility rules require either edit to reduce the Huffman length. Test both bit deltas before loading the waveform and reconstructing the line. An accepted first edit still changes the cost of the second line.

## Timing the solver

The [instrumented serial executables](final-quantization-detail.csv) used one warmup and five rotating timed rounds per input. The table sums independent medians in milliseconds over [21 active profiles](../flame-7f495df/cases.csv). The pair scan is part of refinement. The scalefactor neighbor search is part of polishing. Neither column should be added to the total.

| Build | Coarse search | Refinement incl. retries | Pair scan | Polishing | Neighbor search | Solver |
|---|---:|---:|---:|---:|---:|---:|
| Starting tree | 150.87 | 298.09 | 89.26 | 155.52 | 101.16 | 605.44 |
| Suffix reuse | 152.35 | 300.45 | 89.80 | 150.69 | 101.24 | 605.37 |
| Scalefactor widths | 152.36 | 298.62 | 89.38 | 153.30 | 100.17 | 604.69 |
| Pair shortcut | 150.17 | 298.29 | 88.58 | 154.70 | 100.63 | 604.32 |
| All three | 151.75 | 298.26 | 88.86 | 147.80 | 100.52 | 598.83 |

The combined build spent 4.96% less time polishing and 1.09% less time in the solver. Solver time fell on 16 of 21 inputs. Suffix reuse alone cut polishing time by 3.11%, while the pair shortcut alone reduced measured pair time by 0.76%. Changes of this size require whole-file checks without timers.

### Control with fewer timers

A [second diagnostic](final-quantization-focus.csv) timed the three final polishing passes across all units. It kept the three top-level solver phases and removed the timers inside the search and refinement loops. Each cell again sums per-profile medians over five timed rounds.

| Build | Suffix edits | Neighbor search | Code shortening | Polishing | Solver |
|---|---:|---:|---:|---:|---:|
| Starting tree | 38.50 | 91.86 | 9.83 | 141.26 | 543.25 |
| Suffix reuse | 33.56 | 91.10 | 9.72 | 135.61 | 536.16 |
| Scalefactor widths | 38.34 | 91.68 | 8.67 | 139.93 | 543.33 |
| Pair shortcut | 38.64 | 92.38 | 9.83 | 141.98 | 542.38 |
| All three | 33.74 | 91.52 | 8.73 | 135.16 | 536.78 |

Individually, suffix reuse cut the suffix pass by 12.85% and the table cut shortening by 11.79%. Each improved its own pass on all 21 profiles. The combined build reduced polishing time by 4.32% and total solver time by 1.19%. The pair shortcut alone reduced total solver time by 0.16% and improved 9 of 21 inputs.

[Serial hardware counters](final-quantization-instructions.csv) showed 0.34% fewer retired instructions and 0.39% fewer cycles with all three changes. Suffix reuse accounted for the largest isolated instruction reduction (0.27%). Instruction counts fell on 21 inputs for that variant, 20 for the width lookup and 15 for the pair shortcut.

### Selected implementation

A [seven-round check](final-quantization-retained.csv) used the second timer setup with only the two retained polishing changes. The final polishing pass fell from 135.84 to 129.16 ms (**4.92% less time**, faster on all 21 inputs). Total solver time fell from 518.84 to 510.97 ms (**1.52% less time**, faster on 19 inputs). The suffix and shortening passes accounted for 4.82 and 1.02 ms of the reduction. The neighboring scalefactor search remained the largest part of polishing at 87.52 ms.

## Whole-file comparison

The native example reads raw PCM and writes MP3. The four-thread mode includes the caller. FLAME uses one thread. All measurements used an Apple M5 Pro, macOS 27.0.1 and Rust 1.100.0. The [first run](final-quantization.csv) used one warmup and five timed rounds. The [repeat](final-quantization-repeat.csv) rebuilt all executables in a fresh directory, then used one warmup and six timed rounds. Both rotated the order for each profile. The sums exclude two additional controls for silence and speech with pauses.

The first run included a large delay on the 80 kbit/s `mix48` input. For example, the serial pair variant took 394.18 ms of wall time for 107.27 ms of CPU time. Even FLAME took 219.75 ms for 117.41 ms of CPU time. We kept that input and all results in the totals. Treat the first run as a noisy measurement.

| Build | Serial | Four threads | Serial repeat | Four-thread repeat |
|---|---:|---:|---:|---:|
| FLAME | 1,988.56 | — | 1,930.63 | — |
| Granule 0.5.1 | 1,767.41 | 894.95 | 1,781.23 | 923.63 |
| Starting tree | 1,718.46 | 886.44 | 1,766.36 | 853.74 |
| Suffix reuse | 1,867.64 | 883.22 | 1,774.93 | 836.75 |
| Scalefactor widths | 1,925.54 | 915.51 | 1,743.78 | 842.45 |
| Pair shortcut | 1,992.86 | 989.30 | 1,754.01 | 855.42 |
| All three | 1,809.39 | 897.90 | 1,753.79 | 843.62 |

The repeat measured 0.71% less serial wall time and 1.19% less parallel wall time with all three changes relative to the starting tree. In isolation, suffix reuse took 0.49% longer serially and 1.99% less time with four threads. The width lookup reduced wall time by 1.28% and 1.32%. The pair shortcut took 0.70% less time serially and 0.20% more time in parallel.

### Confirmation

The [seven-round comparison](final-quantization-confirm.csv) tests the two polishing changes together (`polish`) and all three (`both`) against the three controls. CPU time is the sum across threads. All times are in milliseconds.

| Build | Serial wall | Four-thread wall | Serial CPU | Four-thread CPU |
|---|---:|---:|---:|---:|
| FLAME | 1,688.94 | — | 1,637.68 | — |
| Granule 0.5.1 | 1,602.95 | 806.86 | 1,552.66 | 1,729.11 |
| Starting tree | 1,560.57 | 749.43 | 1,513.58 | 1,751.21 |
| Both polishing changes | 1,553.50 | 745.61 | 1,506.21 | 1,752.69 |
| All three | 1,563.90 | 745.22 | 1,520.04 | 1,753.18 |

We retained **suffix reuse and the width lookup**. This configuration reduced elapsed time by 0.45% serially (13 of 21 inputs faster) and 0.51% with four threads (12 of 21). Adding the pair shortcut cost 10.39 ms serially and saved only 0.40 ms in parallel. The small differences across whole files vary with the run and input.

Against 0.5.1 the selected build took 3.08% less time serially and 7.59% less time with four threads, including previous changes. Throughput relative to single-threaded FLAME was 1.09× and 2.27×. The separate silence and pause controls were slightly slower in serial mode (7.41 vs 7.25 ms and 38.52 vs 38.29 ms) and faster in parallel (7.41 vs 7.61 ms and 25.66 vs 26.37 ms).

## Byte comparisons

All timed and warmup Rust outputs in the three whole-file comparisons were checked byte for byte against serial 0.5.1. The raw input, Rust and FLAME baselines also had to match the archived SHA-256 digests. FLAME has its own output baseline. Diagnostic and counter runs checked the archived Rust digest independently.

Regression tests cover gaps between rejected edits, a changed split after acceptance, exactly ten edits vs eleven, signs, and all lookup entries against an exhaustive search including ties and missing codes.

The selected release binary matched 0.5.1 on 48 CBR profiles in both streaming modes and in automatic, serial and parallel batches. FFmpeg and mpg123 decoded every profile. Another 96 deterministic PCM inputs matched the starting tree and 0.5.1. The x86-64 build under Rosetta also matched x86-64 0.5.1 for all 21 corpus profiles in both modes. All performance measurements used native Apple Silicon.

## Preliminary trials

The [six-profile screen](final-quantization-screening.csv) used [speech, mix, guitar and steely inputs](experiments.md#screening), one warmup, and three measured rounds in rotating and reversing order. Values are sums of per-profile medians in milliseconds. Each group includes the starting tree, the 0.5.1 tag and FLAME. Compare within each group. A short run alone cannot establish a throughput gain.

| Group | Changes tried individually |
|---|---|
| 1 | Look up the initial scalefactor encoding (`slen`) or the cheaper code for a shortened group (`shrink`). Try a single rounding adjustment for small magnitudes (`binary`) or skip work for scales producing all zeros (`zero`). |
| 2 | Unroll the compression search (`win`), gather padded prices directly (`gather`), start the single-option suffix earlier (`split`), or specialize the first four high bands for their common pre-emphasis shift (`shared`). |
| 3 | Skip a pair lane when no edit is eligible (`guard`), check for a bit saving before computing eligibility on normal waveform bands (`fast`), bound the best possible distortion change (`floor`), or skip escape accounting for ordinary Huffman books (`ordinary`). |
| 4 | Carry an aligned count1 tail through the exact layout check (`tail`), scan the binary suffix 16 lines at a time (`wide`), or reuse pending edits after a rejected suffix (`pull`). |

Three changes went to the full comparison. The `suffix` variant builds on `pull`, `width` derives the same lookup as `shrink` directly from the MPEG scalefactor widths and `pair` is the `fast` guard. The `both` label in the CSV files denotes all three together.

## Reproduction

Prepare the [PCM corpus](README.md#reproduction) and run the [variant builder](solver.py) from the repository root at this revision. It uses a temporary export of the v0.5.1 tag and the local Rust sources to isolate changes. Both commands keep the preceding worker and solver optimizations in the starting tree.

```sh
./scripts/setup-reference.sh
cargo build --locked --offline --release -p flame-reference --example encode
python3 benchmarks/v0.6.0/solver.py target/comparison target/release/examples/encode target/final.csv --final --rounds 6
python3 benchmarks/v0.6.0/solver.py target/comparison target/release/examples/encode target/confirm.csv --confirm --rounds 7
```

For the first diagnostic, record cumulative `Instant` durations for each call to the coarse search, the refinement and retry block, and final polishing inside `Solver::solve`. Measure row pricing, gain search and selecting the winning scalefactors separately in `select`. Record coefficient reconstruction, the pair scan and count1 before trimming inside `refine`. For the second diagnostic remove the inner timers and time each of the three passes in `polish` across all channels and granules. Use five rotating serial rounds after warmup and verify each output digest. The hardware counters use separate serial runs with macOS `/usr/bin/time -l` and the median of three trials per input.
