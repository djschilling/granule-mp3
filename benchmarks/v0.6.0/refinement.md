# RDOQ coefficient refinement

The starting point is the [previous solver pass](solver.md) including both polishing changes and the eight-line silence check. These measurements used the same Apple M5 Pro, Rust 1.100.0 release profile, [21 PCM profiles](../flame-7f495df/cases.csv) and [single-threaded FLAME 7f495df](https://github.com/marcoarment/flame/tree/7f495df1fab3872e51bdd28ddcdc6dec3a5777c1). The FLAME time covers the C reference through the streaming harness. Granule's four-thread mode keeps the solver on one thread.

## Inside the serial encoder

[Separate instrumented builds](refinement-detail.csv) used one warmup and six timed rounds in rotating order. The refinement interval includes the first candidate and any price retries before final polishing. Timers inside that interval measure the pair scan, count1 edits, reverse trim and other work. Durations are sums of per-profile medians in milliseconds. Each column has an independent median.

| Build | Pairs | Count1 edits | Trim | Refinement and retries | Solver |
|---|---:|---:|---:|---:|---:|
| Starting tree | 103.84 | 71.96 | 17.92 | 331.82 | 642.89 |
| Pair scan only | 91.82 | 72.15 | 17.77 | 318.51 | 628.88 |
| Sparse trimming only | 98.08 | 72.22 | 13.92 | 317.36 | 624.99 |
| Both | 91.28 | 71.95 | 13.95 | 309.81 | 617.28 |

The pair scan alone reduced pair time on 20 of 21 inputs. Sparse trimming reduced trim time on all 21. Together, the two changes reduced measured refinement time by **6.63%** and solver time by **3.98%**. Refinement was faster on 19 of 21 inputs. The median reduction across individual profiles was **5.18%**. The aggregate includes an unusually slow pair scan in the starting build on the 128 kbit/s mix. Even the trim-only build had a shorter pair time on this input. Use the independent whole-file results to judge the effect on throughput.

### Control with fewer timers

A [seven-round control](refinement-outer.csv) kept the solver phase timers and removed all timers within coefficient refinement. We use this result as the main estimate because the inner loops ran uninstrumented. The combined build reduced refinement time on **all 21 profiles** and total solver time on 18. The median reduction across individual profiles was 3.42% for refinement.

| Build | Refinement and retries (ms) | Reduction | Solver (ms) |
|---|---:|---:|---:|
| Starting tree | 274.74 | — | 546.26 |
| Pair scan only | 268.70 | 2.20% | 540.46 |
| Sparse trimming only | 271.42 | 1.21% | 543.97 |
| Both | 264.97 | **3.56%** | 536.44 |

## Whole-file comparisons

The [six-round run](refinement.csv) and [seven-round repeat](refinement-repeat.csv) each started with one warmup, rotated execution order and included startup, raw PCM input and MP3 output. Each row sums the 21 per-profile median wall times in milliseconds. Both individual builds start from the same tree. The repeat rebuilt each variant from a clean archive. The CSV files also include CPU time, peak RSS and separate silence and speech/pause controls.

| Build | Serial | Four threads | Serial repeat | Four-thread repeat |
|---|---:|---:|---:|---:|
| FLAME | 1,778.40 | — | 2,017.71 | — |
| Granule 0.5.1 | 1,678.57 | 853.46 | 1,858.03 | 988.90 |
| Starting tree | 1,655.49 | 827.60 | 1,857.23 | 932.73 |
| Pair scan only | 1,654.51 | 825.02 | 1,868.45 | 959.91 |
| Sparse trimming only | 1,659.93 | 820.37 | 1,861.10 | 940.66 |
| Both | 1,652.47 | 820.20 | 1,839.41 | 933.13 |

[Instruction counts](refinement-instructions.csv) come from three separate serial runs per profile and build under macOS `/usr/bin/time -l`. Both changes together reduced the sum of median retired instructions by 0.04% and reduced cycles on 16 of 21 inputs. The aggregate cycle count rose by 0.14%. These results suggest a small effect on the whole encoder.

Both changes together reduced serial elapsed time by **0.18%** in the first run and **0.96%** in the repeat. With four threads, elapsed time fell by **0.89%** in the first run and rose by **0.04%** in the repeat. Neither change on its own reliably improved whole-file elapsed time. The combined build had lower serial and parallel CPU time than the starting build in both runs. These results support a small serial improvement. They do not establish a consistent parallel speedup.

Compared with 0.5.1, the combined build took 1.56% and 1.00% less time serially and 3.90% and 5.64% less time with four threads. Relative to single-threaded FLAME, throughput was 1.076× and 1.097× serially and 2.168× and 2.162× with four threads. Compare variants within each run because absolute times varied with machine load.

The parallel speech/pause control took 24.69 ms versus 23.20 ms at the start and 28.59 ms versus 27.62 ms in the repeat. For serial speech/pauses and for silence the direction varied between runs. Both controls are excluded from the active-profile totals.

## Output checks

For each whole-file run, including warmup, the harness compares every Rust MP3 byte for byte with the serial 0.5.1 build. The FLAME executable has its own output baseline. Both baselines matched their archived SHA-256 digests on Apple Silicon. The instrumented and instruction-count runs also checked the archived Rust digests.

The final serial and parallel encoders matched 0.5.1 across all 48 CBR profiles with successful FFmpeg and mpg123 decoding. The batch comparison passed for the same profiles. Another 96 deterministic PCM inputs mixed silence, impulses and different noise levels at 44.1, 48, 88.2 and 96 kHz. Both modes matched the starting build and 0.5.1. Under Rosetta, the x86-64 build matched x86-64 0.5.1 across all 21 corpus profiles in both modes. We used native Apple Silicon for all timings.

## How the loops work

- **Pair scan** (`linear`). Walk each band in one loop. Band starts and Huffman region boundaries are even. The low bit of the local index selects the lane. Toggling it reads the partner, so an accepted first edit immediately affects the second lane's Huffman price. The order of downward and upward trials stays the same.
- **Sparse trimming** (`sparse`). The reverse trim pass already computes a four-bit count1 code to price each group. Visit its set bits from most to least significant, skipping zero lines. This preserves the order of the fused noise and energy updates, including groups that cross a band boundary. The pass still prices empty groups and tests every possible cut.

## Screening

[Screening results](refinement-screening.csv) use the [six-profile subset](experiments.md#screening), five timed rounds after warmup and alternating order. Each trial changes just one aspect of the starting tree. Compare within each group. Short trials helped select candidates for full measurements.

| Group | Experiments |
|---|---|
| 1 | Flatten the pair loop (`flat`), bound a candidate's gain before scoring it (`bound`), check high-band fill eligibility per pair (`halves`), or shorten the loop over single-line edits (`pending`). |
| 2 | Select zero for unedited lanes in joint scoring (`mask`), specialize joint edits within one band (`single`), stop after the last eligible line (`last`), or iterate the nonzero lines during trimming (`trim`). |
| 3 | Store only accepted pair edits (`store`), specialize pairs without hole penalties (`nohole`), index pairs by lane number (`lane`), or bypass the penalty bound when the penalty is always zero (`shortcut`). |
| 4 | Use the integer logarithm to locate the first set bit in the trim mask (`bits`), check the peak of an empty quad (`skipquad`), reuse band data within a quad (`hoist`), or check the rounding mode before testing zero eligibility (`early`). |

## Reproduction

Prepare the [PCM corpus](README.md#reproduction) and run the [variant builder](solver.py) from the repository root at this revision. It uses the v0.5.1 tag and the current source to reconstruct the starting tree and both individual changes in a temporary directory. Omit `--refinement` for the preceding solver experiment.

```sh
./scripts/setup-reference.sh
cargo build --locked --offline --release -p flame-reference --example encode
python3 benchmarks/v0.6.0/solver.py target/comparison target/release/examples/encode target/refinement.csv --refinement --rounds 6
```
