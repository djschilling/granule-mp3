# Encoder experiments for 0.6.0

All trials ran on an Apple M5 Pro, macOS 27.0.1, Rust 1.100.0. The native example reads signed 16-bit PCM and writes the MP3 to disk. The reported time includes process startup, input and output. A parallel encode uses the caller, two band workers and one ordered solver. FLAME uses one thread.

## Screening

[Screening results](screening.csv) sum the median wall and CPU times for six profiles from the [pinned corpus](../flame-7f495df/cases.csv). The profiles in order were speech at 64, mix at 96, steely at 128, guitar at 96, mix48 at 80 and steely at 320 kbit/s. Each had one warmup and five timed runs per executable and mode. The order rotated and reversed between runs. We compared MP3 bytes after every run, separately for Rust and FLAME.

Each group includes FLAME, the 0.5.1 tag and the working tree after the CLI batch changes (`base`). Compare within a group. The two Rust controls produced identical executables, so their spread gives an indication of timing noise. Each trial changed one aspect of that starting point. Trial names describe temporary builds. Only changes identified in the [encoder results](README.md#single-file-encoding) were retained.

| Run | Trial | Change |
|---|---|---|
| 1 | zero, fill | Skip ineligible zero coefficients earlier in RDOQ or count eligible lines before scoring sparse quads. |
| 2 | key, pack, fill | Pack the winning Huffman split into one integer, store a slot in each quad score, or repeat the eligibility count. |
| 3 | shallow, deep, ones | Change the speculative depth from 20 to 12 or 28 steps, or reuse the binary energy lookup for filled quads. |
| 4 | four, prices, outline | Try vector threshold comparisons up to magnitude four, specialize candidate pricing for single-option tables and the cap, or keep the scoring kernel out of line. |
| 5 | flat, dedup, reserve | Index scores by spectral line, drop duplicate fill options, or reserve room for three candidates at once. |
| 6 | single, thin, fat | Compare one code generation unit, thin LTO, or fat LTO with one code generation unit. |
| 7 | reuse, stack | Retain power-buffer capacity across block changes or collect rate curve samples on the stack. |
| 8 | cap, split, skip, unroll | Hoist the cap calculation, add the single-option shortcut, skip ineligible zero pairs, or explicitly test both edit directions. |

## Whole-file follow-up

[Exploration](exploration.csv) covers all 21 cases plus separate silence and pause controls. It uses five timed rounds after warmup. Each build starts from the same baseline.

- `cap` computes the lower of the price and the penalty cap once per row.
- `scratch` allows zero initialization of the gain search rows with the compiler free to inline the entire probe.
- `silent` bypasses the Huffman pass on frames with no bands.
- `deep` lets the workers evaluate up to 28 steps while waiting for the sampling price.

On the 96 kbit/s stereo mix, a sampling profile found the solver waiting in 50 of 1,628 samples, compared with about 900 and 990 for the two workers. Workers can prepare candidates early, but the preceding frame determines how many to use. The solver still applies the frame budget, calibration and feedback in order.

The original AArch64 release build initialized the search buffer with 39 calls to `memcpy` per price probe. A zero initial suffix allows a single `bzero` of 13,728 bytes. Every row receives its actual suffix before use, including rows with only the silence candidate. The follow-up also kept the probe out of line to avoid duplicating its initialization at each call site.

## Pricing experiment

We measured the serial encoder and the four-thread encoder separately on the same M5 Pro as the batch experiment. [Per-case results](encoder.csv) cover 21 speech and music profiles, 12 seconds of silence and three speech/pause cycles. The table sums the median wall times for the 21 active cases, in milliseconds. There was one warmup and seven timed rounds per case, with rotating execution order. Each run includes process startup and file I/O.

| Build | Serial | Four threads |
|---|---:|---:|
| FLAME 7f495df | 1,779.04 | — |
| Granule 0.5.1 | 1,676.47 | 849.00 |
| Starting tree after batch changes (`base`) | 1,699.56 | 853.42 |
| Zero-initialize gain search rows and keep the probe out of line (`clear`) | 1,685.88 | 856.81 |
| Share the penalty cap decision across each row (`price`) | 1,684.55 | 859.22 |
| Both search changes (`both`) | 1,671.49 | 849.29 |
| Let workers prepare 28 steps instead of 20 (`deep`) | 1,693.90 | 840.81 |
| All three changes (`combined`) | 1,683.75 | 840.39 |

Each individual variant starts from `base`. Only the parallel encoder uses the worker prefix. It can stop early or extend the table once the actual price arrives. Gain search still chooses the first equally priced candidate. The resulting bitstream uses the same 48-frame lookahead, ordered reservoir decisions and feedback.

The 0.5.1 and `base` executables had the same SHA-256 digest. The difference between their elapsed times illustrates the noise in these measurements. In this run the combined build took 0.93% less time serially and 1.53% less time in parallel than `base`. Against the release, serial time rose 0.43% and parallel time fell 1.01%. The pause control took 38.08 ms serially and 23.87 ms in parallel compared with 36.93 and 24.95 ms for `base`.

We also recorded [serial diagnostics](search.csv) with six timed rounds after warmup. These separate instrumented builds time the loop that prices the bands of each unit and the enclosing trial from scratch initialization through collection of all units. The outer interval includes the inner timer overhead. Times below sum per-case medians in milliseconds. Each MP3 matched the archived Rust digest.

| Build | Row pricing | Whole trial |
|---|---:|---:|
| Starting tree | 52.971 | 142.713 |
| Clear rows | 52.982 | 142.237 |
| Shared cap decision | 55.072 | 144.532 |
| Both | 54.927 | 144.024 |

The cap shortcut increased pricing time by 3.97% and was slower on 18 of 21 inputs. We removed it. Clearing the scratch buffer reduced measured trial time by 0.33%, a small difference. The [final comparison](README.md#single-file-encoding) retests the two remaining changes separately and together.

The [nine-round repeat](pricing-repeat.csv) tested all three changes together before we removed the cap shortcut. The combined build took 1,600.91 ms serially and 799.96 ms in parallel. The two controls measured 1,599.92 / 805.01 ms (starting tree) and 1,588.53 / 803.31 ms (0.5.1). FLAME took 1,687.51 ms.

## Recurring allocations

In separate untimed runs, a local Rust allocator counter recorded allocation and reallocation calls across all threads. The harness fed stereo PCM in four-frame chunks to the streaming API, reused an output buffer and warmed up for 256 input frames. Counts below cover the next 512 input frames, excluding finalization. Each clip loops as needed. Parallel counts can vary slightly depending on which jobs are still in flight at each boundary.

| Input | kbit/s | Starting serial | Final serial | Starting parallel | Final parallel |
|---|---:|---:|---:|---:|---:|
| Silence | 96 | 24,576 | 24,576 | 24,573 | 24,595 |
| Castanets | 96 | 61,834 | 61,834 | 61,763 | 61,763 |
| Mix | 96 | 42,201 | 42,201 | 42,218 | 42,218 |
| Steely | 320 | 54,752 | 54,752 | 53,385 | 53,384 |

The transient clip made the most allocation calls. The final changes do not materially reduce that count. Each additional speculative step costs one float per band in the worker scratch buffer and in the temporary copies used during startup. Eight extra steps add up to 4,992 bytes per full stereo buffer with 156 bands.
