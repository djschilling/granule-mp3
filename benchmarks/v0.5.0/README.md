# Granule 0.5.0 measurements

## Release comparison

On 2026-12-22 we ran the [release benchmark](release.csv) on an Apple M5 Pro with rustc 1.100.0. The regular corpus covers 21 speech and music cases. Each number sums per-case medians over five measured rounds after warm-up, except for peak RSS, which averages the medians. Wall time includes process startup and I/O. The two extra silence and pause controls are excluded from the table. Both Rust modes matched 0.4.2 byte for byte on all 23 cases. FLAME was checked against its own reference output.

| Build | Mode | Wall (ms) | CPU (ms) | Peak RSS (MiB) |
|---|---|---:|---:|---:|
| FLAME 7f495df | C | 1,696.54 | 1,647.20 | 28.17 |
| 0.4.2 | serial | 1,660.04 | 1,614.99 | 9.09 |
| 0.4.2 | parallel | 820.00 | 1,753.82 | 9.74 |
| 0.5.0 | serial | 1,612.12 | 1,569.02 | 8.20 |
| 0.5.0 | parallel | 798.03 | 1,717.93 | 8.88 |

To repeat this comparison, prepare the PCM corpus, `v042` and `flame` as described in [Reproduce](#reproduce). Then run the following commands at the release revision.

```sh
cargo build --locked --release --example native
python3 benchmarks/v0.5.0/measure.py target/comparison "$out/v042" "$out/flame" "$out/release.csv" --variant v050 target/release/examples/native
```

## Development measurements

The [short recording benchmarks](#short-recordings) cover automatic thread selection. The [latest quantization measurements](#quantization-tables-and-rate-distortion-curves) compare two changes with the [cached candidate prices](#pricing-quantization-candidates), 0.4.2 and FLAME. The [earlier quantization measurements](#quantization-and-worker-scheduling) use the encoder with silent transform skipping as their baseline. The [silence optimization](#silent-transform-overlap) and [discarded pool experiment](#candidate-pool) were measured independently on top of the first four changes in [aa55c00](https://github.com/djschilling/granule-mp3/commit/aa55c006d83606d53854d987507fcd9d80fe5919). The measurements dated 2026-12-21 refer to that earlier build.

On an Apple M5 Pro, peak RSS across 21 speech and music cases fell by **6.5% serial and 6.3% parallel** compared with 0.4.2. Total wall time changed by less than 0.2% in both modes. Parallel throughput was 2.06× that of single-threaded FLAME. Every tested Rust MP3 matched 0.4.2 byte for byte.

Measured on 2026-12-21 with rustc 1.100.0, default release settings, and [FLAME 7f495df](https://github.com/marcoarment/flame/tree/7f495df1fab3872e51bdd28ddcdc6dec3a5777c1) built by Apple Clang with `-O3 -ffast-math -fomit-frame-pointer`.

## Speech and music at 44.1 and 48 kHz

Each isolated build adds a single optimization to 0.4.2. The 0.5.0 rows include the first four changes. The resampler is inactive at these input rates.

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

## Quantization and worker scheduling

The starting build (`overlap`) includes the silent transform shortcut above. All measurements in this section were made on 2026-12-22 on the same M5 Pro, with release builds, the same Rust toolchain and the same FLAME revision. Times include process startup and I/O.

- **Solver only** skips repeated price probes when every unit has an empty band list. The first price wins all ties. Ordinary quantization at that price preserves block metadata and leaves the solver's calibration ratios unchanged.
- **Worker only** lets a table builder return zero totals before its sampling price arrives for an empty frame. The worker consumes those notifications in order before using the next active frame's price. The ordered solver still controls calibration, reservoir state and the 48-frame lookahead.

The [main run](quantize.csv) and [longer controls](quantize-long.csv) used 11 timed rounds per build after warmup. Each change was built separately on the starting build. “Both” combines the two changes. The worker change affects only parallel operation. Its serial timings help show measurement noise.

Wall times in milliseconds. “Corpus” sums the 21 archived speech and music medians. The two pause columns repeat a mono speech clip followed by an equal duration of exact zeros. Each silence control is stereo.

| Build | Mode | Corpus | 12 s silence | 3 cycles | 120 s silence | 10 cycles |
|---|---|---:|---:|---:|---:|---:|
| FLAME | C | 1,722.96 | 18.21 | 40.28 | 139.92 | 126.07 |
| 0.4.2 | serial | 1,676.02 | 18.32 | 40.97 | 151.35 | 128.57 |
| Starting build | serial | 1,689.60 | 7.60 | 37.46 | 45.56 | 118.43 |
| Solver only | serial | 1,686.88 | 7.24 | 37.20 | 40.99 | 115.43 |
| Worker only | serial | 1,687.96 | 7.61 | 37.68 | 45.28 | 118.82 |
| Both | serial | 1,683.33 | 6.94 | 37.09 | 40.75 | 115.31 |
| 0.4.2 | parallel | 837.52 | 17.99 | 25.86 | 144.14 | 78.19 |
| Starting build | parallel | 835.15 | 7.20 | 24.33 | 39.80 | 72.80 |
| Solver only | parallel | 828.19 | 6.92 | 23.90 | 38.79 | 74.75 |
| Worker only | parallel | 832.89 | 6.86 | 24.01 | 37.51 | 76.48 |
| Both | parallel | 834.65 | 6.76 | 23.83 | 37.78 | 74.97 |

The two changes together saved 10.6% serial and 5.1% parallel on 120 seconds of digital silence. Parallel CPU time summed across threads fell from 81.31 to 72.09 ms. The corpus totals changed by less than 0.4%. On ten speech/pause cycles parallel elapsed time increased by 3.0%. A [22-round repeat](quantize-repeat.csv) found a 3.7% decrease on that input and confirmed the silence improvements (10.5% serial and 4.1% parallel). The mixed workload gives no reliable evidence of a speedup.

Early screening also tried one table builder, more frames in flight and splitting coefficient refinement across threads. No consistent gain justified those changes. The pipeline retains two builders, one ordered solver and four extra in-flight frames.

### Candidate scoring and final comparison

The third change makes two decisions once per scalefactor band before evaluating groups of four candidates. The chosen loop computes the envelope adjustment and the penalty for lost energy only when each applies. The floating-point operations and tie order for each candidate are unchanged.

The [nine-round comparison](batch.csv) and [longer controls](batch-long.csv) include this change alone and all three changes together. The starting build is identical to the one in the preceding experiment. Compare rows within each run because absolute times vary between runs.

| Build | Mode | Corpus (ms) | CPU (ms) | Peak RSS (MiB) | 120 s silence (ms) | 10 cycles (ms) |
|---|---|---:|---:|---:|---:|---:|
| FLAME | C | 1,676.69 | 1,631.36 | 30.58 | 142.07 | 124.20 |
| 0.4.2 | serial | 1,641.46 | 1,601.93 | 10.56 | 156.71 | 128.85 |
| Starting build | serial | 1,644.25 | 1,603.66 | 10.02 | 47.36 | 117.93 |
| Scoring only | serial | 1,618.66 | 1,579.63 | 9.73 | 47.38 | 115.93 |
| All three | serial | 1,620.16 | 1,581.38 | 9.97 | 42.63 | 115.87 |
| 0.4.2 | parallel | 809.95 | 1,739.57 | 11.41 | 148.64 | 79.35 |
| Starting build | parallel | 814.46 | 1,745.71 | 10.78 | 40.30 | 74.07 |
| Scoring only | parallel | 805.53 | 1,718.30 | 10.62 | 40.56 | 73.78 |
| All three | parallel | 806.71 | 1,720.56 | 10.77 | 39.01 | 73.05 |

Scoring alone reduced corpus elapsed time by 1.56% serial and 1.10% parallel. With all three changes it fell by 1.47% serial (21 of 21 cases improved) and 0.95% parallel (15 of 21 improved). CPU and RSS refer to the corpus. Parallel throughput was 2.08× single-threaded FLAME. The short three-cycle pause control took 24.83 ms parallel versus 24.59 ms initially (+0.96%). The ten-cycle control moved in the opposite direction. Avoid extrapolating these small changes to other recordings or machines.

### Worker waits

Separate diagnostic builds counted calls to the blocking sampling receiver and timed them with Rust's `Instant`. This includes receiving an already queued price. For each of seven runs after warmup, counts and times were summed across both builders before taking medians. These are aggregate receive times, which can overlap each other and the solver. They do not measure total worker idle time. No counters are in the release builds timed above.

| Input | Frames | Calls before → after | Receive time before → after |
|---|---:|---:|---:|
| 120 s silence | 5,001 | 2,225 → 0 | 21.73 → 0 ms |
| 10 speech/pause cycles | 2,284 | 2,156 → 1,105 | 95.37 → 47.55 ms |
| Stereo mix, 44.1 kHz, 96 kbit/s | 478 | 430 → 430 | 32.21 → 32.36 ms |

## Silent transform overlap

The two FFT windows cover the whole input frame. When they contain only zeros and the filterbank and MDCT have no signal left, the streaming encoder omits both transforms and the work on empty bands. The first full zero frame after a signal still processes both granules. The public analysis API continues to return complete spectra.

The [2026-12-22 comparison](overlap.csv) used the same M5 Pro, toolchain and FLAME revision as above. Each program ran seven timed rounds after warmup. Times are end-to-end wall milliseconds. The first column of measurements sums the 21 case medians. The two controls each show one median.

| Build | Mode | Speech and music | Digital silence | Speech with pauses |
|---|---|---:|---:|---:|
| FLAME | C | 1,763.51 | 20.14 | 41.84 |
| 0.4.2 | serial | 1,698.13 | 19.94 | 41.80 |
| aa55c00 | serial | 1,707.05 | 14.23 | 40.79 |
| With silence shortcut | serial | 1,707.73 | 8.34 | 38.41 |
| 0.4.2 | parallel | 852.08 | 18.61 | 26.53 |
| aa55c00 | parallel | 856.34 | 13.72 | 25.51 |
| With silence shortcut | parallel | 851.64 | 7.83 | 24.77 |

Relative to aa55c00, elapsed time fell by **41.4% serial and 43.0% parallel on silence**, and by **5.8% and 2.9%** on speech with inserted pauses. Both controls use exact digital zeros. Room noise still requires full analysis. The 21-case totals changed by +0.04% serial and −0.55% parallel, too little to claim a general speedup. Peak RSS across those cases changed from 10.05 to 10.03 MiB serial and from 10.70 to 10.81 MiB parallel. Every Rust MP3 matched 0.4.2 byte for byte.

## Final quantization in the serial solver

The starting build includes all three changes from the preceding comparison. The solver runs in frame order in both encoding modes. On 2026-12-22 we built two independent changes on that starting point and tested them together on the same M5 Pro.

- **Score** accumulates distortion and the penalty for lost energy during reconstruction. It sums the edited band states once and reuses the distortion if the edit wins. Both sums keep the original band order.
- **Regions** bounds the long-block Huffman search once and uses an exclusive upper limit for the second split. The same one to eight middle bands are eligible, in FLAME's tie order. This also applies to the exact bit counts used during final scalefactor adjustments.

The [end-to-end run](solver.csv) rotated all eleven programs for eleven rounds after warmup. The [refinement measurements](refine.csv) used separate serial Rust builds, with one warmup and ten timed rounds in rotating order. These builds summed time inside `Frame::refine_candidate` with `std::time::Instant` across each recording, including coefficient reconstruction, exact Huffman counts and RDOQ. They exclude price selection and subsequent scalefactor polishing. The C executable was timed end to end only. No timing probes are in the encoder.

| Build | Mode | Wall (ms) | CPU (ms) | Peak RSS (MiB) | Refinement (ms) |
|---|---|---:|---:|---:|---:|
| FLAME | C | 1,707.77 | 1,658.49 | 30.58 | — |
| 0.4.2 | serial | 1,659.99 | 1,617.03 | 10.61 | 264.47 |
| Starting build | serial | 1,645.44 | 1,603.95 | 9.97 | 264.02 |
| Score only | serial | 1,650.14 | 1,606.88 | 9.89 | 262.24 |
| Regions only | serial | 1,650.14 | 1,599.53 | 10.02 | 261.81 |
| Both | serial | 1,645.49 | 1,601.40 | 9.97 | 261.31 |
| 0.4.2 | parallel | 830.09 | 1,771.74 | 11.41 | — |
| Starting build | parallel | 826.09 | 1,752.88 | 10.80 | — |
| Score only | parallel | 823.37 | 1,747.80 | 10.59 | — |
| Regions only | parallel | 824.11 | 1,747.61 | 10.69 | — |
| Both | parallel | 820.73 | 1,750.31 | 10.70 | — |

Refinement took 0.68% less time with Score alone (17 of 21 cases improved), 0.84% less with Regions alone (15 of 21) and 1.03% less with both (19 of 21). The combined build spent 1.20% less time in this step than 0.4.2. These small differences apply to this machine and corpus.

End to end, each isolated change took 0.29% longer in serial mode. With both changes, serial time was effectively unchanged (+0.05 ms across the corpus, with 8 of 21 cases faster). Parallel time fell by 0.65% (16 of 21 faster). Compared with 0.4.2, elapsed time fell by 0.87% serial and 1.13% parallel. Throughput was 1.04× and 2.08× that of single-threaded FLAME. The measurements do not establish an overall serial speedup over the starting build.

All Rust outputs matched serial 0.4.2 byte for byte, including the two additional end-to-end controls for silence and pauses. The reference executable matched its own archived hashes. Preliminary trials with cached band maps, reusing unsigned magnitudes and specialized pair-edit loops showed no consistent advantage and were left out.

## Global gain and scalefactor search

The starting build includes both refinement changes above. This experiment on 2026-12-22 changes only how the search accumulates each band's costs across candidate global gains. Each additional bit doubles the number of possible scalefactors. The encoder now calls the same reduction with fixed offsets for each supported bit width, alternating its two scratch buffers. The choices, addition order and tie handling are unchanged for both long and short blocks.

The [end-to-end comparison](gains.csv) rotates seven programs through 14 timed rounds after warmup. The [search diagnostic](gain-search.csv) measures only the Rust search on prepared prices in serial mode, over nine timed rounds. It includes global and subblock gains, scalefactor widths, scale and pre-emphasis. It excludes pricing the rows and writing the winning scalefactors. FLAME was timed end to end. These are sums of per-case medians on the same M5 Pro across the 21 archived cases. Background load varied, so compare builds within this run.

| Build | Mode | Wall (ms) | CPU (ms) | Peak RSS (MiB) | Search (ms) |
|---|---|---:|---:|---:|---:|
| FLAME | C | 1,883.93 | 1,808.65 | 30.58 | — |
| 0.4.2 | serial | 1,830.72 | 1,766.85 | 10.62 | 93.28 |
| Starting build | serial | 1,803.12 | 1,738.91 | 9.96 | 92.46 |
| Fixed widths | serial | 1,798.20 | 1,733.79 | 10.04 | 80.22 |
| 0.4.2 | parallel | 931.65 | 1,949.31 | 11.50 | — |
| Starting build | parallel | 920.57 | 1,918.03 | 10.76 | — |
| Fixed widths | parallel | 910.93 | 1,911.92 | 10.77 | — |

The search took **13.25% less time** than in the starting build and 14.01% less than in 0.4.2. All 21 cases improved against both Rust baselines. This step accounts for only a small fraction of total encoding time.

End-to-end elapsed time fell by 0.27% serial and 1.05% parallel against the starting build, with 16 of 21 cases improving in each mode. The serial difference is small relative to timing noise. Peak RSS increased by 0.08 MiB serial and 0.01 MiB parallel. Compared with 0.4.2, elapsed time fell by 1.78% serial and 2.22% parallel. Throughput was 1.05× and 2.07× that of single-threaded FLAME.

In a [28-round repeat](gains-repeat.csv), the 320 kbit/s case went from +2.31% serial and +1.00% parallel in the main run to −0.68% and −1.88% relative to the starting build. The 96 kbit/s guitar case moved from +1.97% and −1.40% to −0.36% and +1.94%. The parallel silence and pause controls also changed direction. These small differences did not reproduce consistently. The repeat is separate from the totals above.

Every Rust encode matched the serial 0.4.2 output byte for byte. FLAME matched its own archived hashes. Separate trials changing the gain tie reduction, deferring short-block gain indices and packing candidate prices did not consistently improve whole-file times and were discarded.

## Pricing quantization candidates

The baseline for this experiment is the fixed-width gain search above. Each isolated build adds one change to that baseline. All builds used the same M5 Pro on 2026-12-22.

- **Rate** stores the rounded sum of the Huffman bits and the energy penalty in the previous penalty slot. Feedback preserves the original rounding through a separate penalty. Actual bit counts still come from the integer field.
- **Cap** drops the inner fused multiply-add when the bit price is at or below the penalty cap. Above the cap the encoder still charges the full price for actual bits.
- **Selection** records only the minimum price for each step. After gain search it resolves ties by finding the first matching candidate at the chosen step. A step with a single candidate needs no second price calculation.

The [end-to-end run](pricing.csv) used 13 timed rounds per input and build after warmup. A [separate diagnostic](pricing-detail.csv) used six timed rounds in serial Rust builds. The last two columns measure the time spent pricing all bands and the combined time for pricing and final selection, respectively. The combined time includes scalefactor assignment and resolving the rounding choice. It excludes the intervening gain search. FLAME was measured end to end.

| Build | Mode | Wall (ms) | CPU (ms) | Peak RSS (MiB) | Pricing (ms) | Pricing and selection (ms) |
|---|---|---:|---:|---:|---:|---:|
| FLAME | C | 1,922.10 | 1,846.85 | 30.58 | — | — |
| 0.4.2 | serial | 1,855.45 | 1,788.03 | 10.62 | 61.29 | 73.97 |
| Starting build | serial | 1,825.47 | 1,758.46 | 10.05 | 61.95 | 74.67 |
| Rate only | serial | 1,812.01 | 1,749.55 | 9.95 | 57.67 | 70.29 |
| Cap only | serial | 1,825.95 | 1,759.76 | 10.02 | 62.10 | 74.77 |
| Selection only | serial | 1,842.30 | 1,776.13 | 9.80 | 72.73 | 92.15 |
| All three | serial | 1,835.41 | 1,765.95 | 10.03 | 68.06 | 87.31 |
| 0.4.2 | parallel | 945.70 | 1,976.68 | 11.44 | — | — |
| Starting build | parallel | 921.19 | 1,931.61 | 10.81 | — | — |
| Rate only | parallel | 916.42 | 1,930.71 | 10.81 | — | — |
| Cap only | parallel | 923.30 | 1,937.98 | 10.78 | — | — |
| Selection only | parallel | 937.40 | 1,950.17 | 10.62 | — | — |
| All three | parallel | 932.85 | 1,946.88 | 10.88 | — | — |

Caching the effective rate reduced the time spent pricing candidates by **6.91%** against the starting build and 5.91% against 0.4.2. Including final selection, time fell by 5.87% and 4.97%. Both measurements improved on every input. The cap shortcut alone had little effect. Deferring the candidate choice increased pricing and selection time by 23.41% despite a smaller scratch buffer. The deferred version also replaced the separate loop for steps with a single candidate. We discarded it and kept the measurements for comparison.

In the main run the rate change alone reduced end-to-end time by 0.74% serial (12 of 21 inputs faster) and 0.52% parallel (14 of 21 faster) compared with the starting build. Relative to 0.4.2, elapsed time fell by 2.34% and 3.10%. Throughput was 1.06× and 2.10× that of single-threaded FLAME. The small total differences vary with background load. For example, the parallel pause control took 28.12 ms versus 27.27 ms initially.

In a [second comparison](pricing-repeat.csv) with nine rounds, the rate change alone took 0.74% longer serially and 0.20% longer in parallel than the starting build. Adding the cap shortcut moved these differences to +0.99% and −1.33%. We kept only the rate change. Its benefit inside the pricing loop was consistent, but neither run establishes an end-to-end speedup over the starting build. In the repeat it still took 1.41% less time serially and 2.51% less in parallel than 0.4.2, with 1.05× and 2.07× the throughput of FLAME.

The retained serial build executed [0.48% fewer instructions](pricing-instructions.csv) than the starting build across the corpus, with reductions on all 21 cases. For this control, use macOS `/usr/bin/time -l` on each serial executable, rotating the four programs for four rounds after warmup and taking the per-case median of `instructions retired`. Instruction counts alone do not predict elapsed time.

Every Rust run matched the 0.4.2 MP3 byte for byte. The end-to-end runs also checked silence and pauses separately. FLAME matched its own archived hashes.

## Quantization tables and rate-distortion curves

Each experiment starts from the version with cached effective bit costs above. The builds use the same release settings on the M5 Pro on 2026-12-22.

- **Pair costs** uses the maximum coefficient already available when building the candidate table. For magnitudes 3 through 15 the encoder takes the minimum of the three accumulated Huffman costs. Larger values use the escape books directly and still include extension bits. This calculation only estimates candidate size. The final bitstream writer still selects the actual books.
- **Ninth probe** uses the spare slot in the 16-price batch to evaluate the ninth upward price. The downward sweep can extend the candidate table before that price is needed. If the table depth or center changed, the encoder evaluates this price again. It preserves the reference behavior for the first eight upward prices and the rounding of the center.

The [end-to-end run](rd.csv) used eleven timed rounds after warmup. The [serial diagnostic](rd-detail.csv) used five rounds in separate Rust builds. The table measurement includes preparing bands and extending them to the initial price floor. Sampling includes any deeper extensions, frontier filtering and interpolation. The C reference was timed end to end. Each time is the sum of per-input medians over 21 speech and music cases. Silence and pause controls are separate.

| Build | Mode | Wall (ms) | CPU (ms) | Peak RSS (MiB) | Tables (ms) | Sampling (ms) |
|---|---|---:|---:|---:|---:|---:|
| FLAME | C | 1,693.15 | 1,645.86 | 30.58 | — | — |
| 0.4.2 | serial | 1,647.52 | 1,605.59 | 10.59 | 514.78 | 81.21 |
| Starting build | serial | 1,602.35 | 1,562.09 | 9.94 | 493.35 | 79.75 |
| Pair costs only | serial | 1,597.58 | 1,558.94 | 9.98 | 491.53 | 79.46 |
| Ninth probe only | serial | 1,598.67 | 1,557.93 | 9.94 | 492.16 | 77.24 |
| Both | serial | 1,595.76 | 1,556.44 | 9.95 | 490.55 | 77.45 |
| 0.4.2 | parallel | 818.77 | 1,755.41 | 11.42 | — | — |
| Starting build | parallel | 796.32 | 1,719.35 | 10.75 | — | — |
| Pair costs only | parallel | 794.37 | 1,714.32 | 10.77 | — | — |
| Ninth probe only | parallel | 790.00 | 1,707.57 | 10.73 | — | — |
| Both | parallel | 792.08 | 1,711.31 | 10.69 | — | — |

The pair change alone reduced table time by **0.37%** (15 of 21 inputs faster). Reusing the ninth probe reduced sampling time by **3.15%** (20 of 21 faster). Together they reduced those times by 0.57% and 2.89% relative to the starting build.

With both changes, elapsed time fell by **0.41% serial** (17 of 21 faster) and **0.53% parallel** (13 of 21 faster). Against 0.4.2 the reductions were 3.14% and 3.26%. Throughput was 1.06× and 2.14× that of single-threaded FLAME. The ninth probe alone had the lowest parallel time in this run, 0.26% ahead of the combination. Differences this small can vary with background activity. The parallel pause control took 23.66 ms versus 23.59 ms initially.

We [repeated five cases](rd-repeat.csv) that took longer in at least one mode. Use the same programs with 22 timed rounds and restrict the inputs to speech at 32, mix at 96 and 128, guitar at 96 and castanets at 80 kbit/s. With both changes the parallel difference for mix at 96 kbit/s moved from +3.08% to −0.86% against the starting build. Guitar still took 0.14% longer in parallel. Across these five inputs the combined build took 0.72% less time serially and 1.15% less in parallel. It also edged ahead of the ninth probe alone in both modes. We kept both changes. These selected cases are separate from the main results.

The [serial instruction counts](rd-instructions.csv) fell by 0.18% overall with both changes, with fewer instructions on 20 of 21 inputs. The pair change alone had little effect on this count (−0.005%). Every Rust output matched serial 0.4.2 byte for byte. The archived FLAME hashes were checked independently. The final Rust builds contain no timing instrumentation.

## Short recordings

On the Apple M5 Pro, worker startup outweighs the time saved by parallel processing for very short recordings. The CLI and `EncoderWriter::auto` use one thread through **50 ms mono** and **25 ms stereo**, inclusive. The comparison uses the input rate and samples per channel. Unknown-length raw pipes keep the parallel default. The decision never depends on the first input block, signal level or bitrate.

The [per-recording measurements](short.csv) cover 15 lengths from 5 to 1,000 ms and three excerpts per length from each of six [speech and music sources](../flame-7f495df/cases.csv). The mono inputs use 48 and 64 kbit/s. Stereo uses 64, 96 and 320 kbit/s. A separate digital silence control brings the total to 315 inputs. Every CLI output matched the serial 0.4.2 baseline byte for byte.

At the selected cutoffs, serial encoding took less time on all six active profiles in both the in-memory and CLI measurements. The crossover varied by input. At 60 ms mono the CLI already favored parallel encoding, while the in-memory comparison still favored serial. The stereo results were mixed from 30 to 50 ms. By 100 ms all six active profiles favored parallel in both measurements. Digital silence still favored serial at 1 s. Detecting an entirely silent recording would require reading it in advance, so the policy uses only length and channel count. These cutoffs are estimates from one machine.

For the 96 short speech and music excerpts, the sum of per-profile and duration medians fell from 14.43 to 12.16 ms in memory when switching from parallel to serial. In the CLI, the corresponding time fell from 19.29 ms with the previous default to 16.46 ms with automatic selection. The CLI timer includes file creation, audio I/O, encoding and finalization. It excludes process startup and header parsing.

### Whole-process timings

Times in milliseconds include startup and file I/O. Each row sums six medians, one per active source. Positive savings denote less elapsed time relative to the build immediately before automatic selection. The forced parallel column measures the new executable with `--parallel`.

| Workload | Previous default | Forced parallel | Automatic | Savings |
|---|---:|---:|---:|---:|
| 96 short files in six batches | 82.30 | 82.08 | 73.36 | 10.87% |
| Same batches, repeat | 84.76 | 84.08 | 76.22 | 10.07% |
| Six 20 ms files in separate processes | 25.06 | 24.23 | 23.40 | 6.59% |
| Same single files, repeat | 24.86 | 24.83 | 24.77 | 0.37% |
| 36 files of 250 and 500 ms in six batches | 107.44 | 106.14 | 105.78 | 1.54% |
| Same longer batches, repeat | 103.18 | 103.80 | 102.67 | 0.50% |

The [first run](short-wall.csv) used 15 timed rounds and the [repeat](short-repeat.csv) used 21. Short batches consistently benefited. Single-file savings varied with process startup. The longer controls used parallel encoding throughout, and the small differences do not establish a speedup there.

### Reproduce the short-clip measurements

Use the PCM preparation and v0.4.2 native example from the reproduction instructions below. The [driver](short.py) chooses excerpts at 25%, 50% and 75% of the available start range, discards one warmup, rotates program order and checks output after timing. The [in-memory helper](short.rs) includes encoder creation, one push, finish and teardown. Each duration in `short.csv` is the median of three per-excerpt medians over 11 timed rounds. Whole-process single-file tests use the middle excerpt.

```sh
b=benchmarks/v0.5.0
out=target/comparison-050
cargo build --release --locked --offline --bin granule --lib
rustc -O --edition 2024 -L dependency=target/release/deps \
  --extern granule_mp3=target/release/libgranule_mp3.rlib "$b/short.rs" -o "$out/short"
python3 "$b/short.py" target/comparison "$out/v042" "$out/short" target/release/granule "$out/short.csv"
python3 "$b/short.py" target/comparison "$out/v042" "$out/short" target/release/granule "$out/wall.csv" --wall --rounds 15
```

For the repeat use `--wall --rounds 21`. The archived runs additionally passed `--before PATH` with the local CLI build after batch support and before automatic selection. Without this optional binary the current forced parallel mode provides the control.

## Candidate pool

**Rejected.** A separate prototype stored only populated candidate rows in shared pages of 4,096 entries while frames waited in the lookahead queue. It restored the rows before feedback. Rates above 64 kbit/s per channel bypassed the pool after preliminary tests showed higher peak memory at 320 kbit/s in parallel mode.

In the [seven-round experiment](pool.csv) on 2026-12-22, copying the candidates reduced mean per-case peak RSS across the 21 archived cases from 8.17 to 7.69 MiB serially and from 8.84 to 8.46 MiB in parallel. The largest peaks barely changed. Serial wall time went from 1,669.18 to 1,672.60 ms (+0.2%) and parallel time from 827.69 to 844.80 ms (+2.1%). The parallel prototype was slower on 18 of 21 cases. All Rust outputs matched 0.4.2. The prototype was removed, so only its measurements are archived.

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
git show bba28c4:examples/native.rs > "$out/base/examples/native.rs"
(cd "$out/base" && cargo build --locked --release --example native)
cp "$out/base/target/release/examples/native" "$out/v042"
./scripts/setup-reference.sh
cargo build --locked --release -p flame-reference --example encode
cp target/release/examples/encode "$out/flame"
mkdir -p "$out/parent"
git archive aa55c00 | tar -x -C "$out/parent"
(cd "$out/parent" && cargo build --locked --release --example native)
cp "$out/parent/target/release/examples/native" "$out/first-four"
# Build each variant from the same source with silent transform skipping.
for build in overlap solve worker combined batch final; do
    mkdir -p "$out/$build"
    git archive aa55c00 | tar -x -C "$out/$build"
    cp src/encoder.rs "$out/$build/src/"
    cp src/psycho/mod.rs "$out/$build/src/psycho/"
    cp src/stereo/mod.rs "$out/$build/src/stereo/"
    case "$build" in
        solve|combined|final) cp src/quantize/solve.rs "$out/$build/src/quantize/" ;;
    esac
    case "$build" in
        worker|combined|final) cp src/quantize/parallel.rs "$out/$build/src/quantize/" ;;
    esac
    case "$build" in
        batch|final) python3 benchmarks/v0.5.0/pricing.py "$out/$build" batch ;;
    esac
    (cd "$out/$build" && cargo build --locked --release --example native)
    cp "$out/$build/target/release/examples/native" "$out/$build-bin"
done
compare_quantization() {
    python3 benchmarks/v0.5.0/measure.py target/comparison "$out/v042" "$out/flame" "$@" \
        --variant overlap "$out/overlap-bin" --variant solve "$out/solve-bin" \
        --variant worker "$out/worker-bin" --variant combined "$out/combined-bin"
}
compare_quantization "$out/quantize.csv"
compare_quantization "$out/quantize-long.csv" --long-pauses
compare_quantization "$out/quantize-repeat.csv" --long-pauses --rounds 22
compare_scoring() {
    python3 benchmarks/v0.5.0/measure.py target/comparison "$out/v042" "$out/flame" "$@" \
        --variant overlap "$out/overlap-bin" --variant batch "$out/batch-bin" \
        --variant combined "$out/final-bin"
}
compare_scoring "$out/batch.csv"
compare_scoring "$out/batch-long.csv" --long-pauses
# The final build from the previous comparison starts the refinement study.
for build in score regions both; do
    mkdir -p "$out/$build"
    git archive aa55c00 | tar -x -C "$out/$build"
    cp -R "$out/final/src/." "$out/$build/src/"
    case "$build" in
        score|both) cp src/quantize/rdoq.rs "$out/$build/src/quantize/" ;;
    esac
    case "$build" in
        regions|both) python3 benchmarks/v0.5.0/pricing.py "$out/$build" regions ;;
    esac
    (cd "$out/$build" && cargo build --locked --release --example native)
    cp "$out/$build/target/release/examples/native" "$out/$build-bin"
done
python3 benchmarks/v0.5.0/measure.py target/comparison "$out/v042" "$out/flame" \
    "$out/solver.csv" --variant start "$out/final-bin" --variant score "$out/score-bin" \
    --variant regions "$out/regions-bin" --variant both "$out/both-bin"
# The combined refinement build is the baseline for the gain search.
for build in levels rate cap pair; do
    mkdir -p "$out/$build"
    git archive aa55c00 | tar -x -C "$out/$build"
    cp -R "$out/both/src/." "$out/$build/src/"
    python3 benchmarks/v0.5.0/pricing.py "$out/$build" "$build"
    (cd "$out/$build" && cargo build --locked --release --example native)
    cp "$out/$build/target/release/examples/native" "$out/$build-bin"
done
# The cached-rate build is the baseline for table construction and sampling.
for build in pairs lane tables; do
    mkdir -p "$out/$build"
    git archive aa55c00 | tar -x -C "$out/$build"
    cp -R "$out/rate/src/." "$out/$build/src/"
    case "$build" in
        pairs|tables)
            cp src/quantize/huffman.rs "$out/$build/src/quantize/"
            cp src/quantize/band/kernel.rs "$out/$build/src/quantize/band/" ;;
    esac
    case "$build" in
        lane|tables) cp src/quantize/rate.rs "$out/$build/src/quantize/" ;;
    esac
    (cd "$out/$build" && cargo build --locked --release --example native)
    cp "$out/$build/target/release/examples/native" "$out/$build-bin"
done
python3 benchmarks/v0.5.0/measure.py target/comparison "$out/v042" "$out/flame" \
    "$out/rd.csv" --variant start "$out/rate-bin" --variant pairs "$out/pairs-bin" \
    --variant lane "$out/lane-bin" --variant combined "$out/tables-bin"
python3 benchmarks/v0.5.0/measure.py target/comparison "$out/v042" "$out/flame" \
    "$out/pricing-repeat.csv" --variant start "$out/levels-bin" --variant rate "$out/rate-bin" \
    --variant pair "$out/pair-bin"
python3 benchmarks/v0.5.0/measure.py target/comparison "$out/v042" "$out/flame" \
    "$out/pricing-isolated.csv" --variant start "$out/levels-bin" --variant rate "$out/rate-bin" \
    --variant cap "$out/cap-bin" --rounds 13
python3 benchmarks/v0.5.0/measure.py target/comparison "$out/v042" "$out/flame" \
    "$out/gains.csv" --variant start "$out/both-bin" --variant levels "$out/levels-bin" --rounds 14
python3 benchmarks/v0.5.0/measure.py target/comparison "$out/v042" "$out/flame" \
    "$out/overlap.csv" --variant aa55c00 "$out/first-four" --variant overlap "$out/overlap-bin"
python3 benchmarks/v0.5.0/measure.py target/comparison "$out/v042" "$out/flame" \
    "$out/cases.csv" --variant combined "$out/first-four" --rounds 11
python3 benchmarks/v0.5.0/measure.py target/comparison "$out/v042" "$out/flame" \
    "$out/rates.csv" --variant combined "$out/first-four" --fractional --rounds 14
```

To repeat the refinement diagnostic, use separate copies of the `base`, `final`, `score`, `regions` and `both` builds above. Start an `Instant` at entry to `Frame::refine_candidate` and add elapsed nanoseconds immediately before returning to a process-local `AtomicU64` with relaxed ordering. Print the total to stderr after encoding. Run each archived case with `--serial`, checking stdout against `rust_sha256`. Rotate the five builds by one position per round and per input. Skip the warmup and take the median of ten totals per case and build.

For the gain search diagnostic, use the same timing method around the `search(rows, short, lambda)` call in `src/quantize/search.rs`. Rotate `base`, `both` and `levels` over nine rounds after warmup. To repeat the additional end-to-end controls, run the gain comparison with `--rounds 28`, restricting the archived cases to guitar at 96 kbit/s and steely at 320 kbit/s and retaining silence and pauses.

The [pricing helper](pricing.py) reconstructs the native benchmark sources in the temporary trees. The deferred candidate experiment was removed, so the isolated rerun above omits the two rows per mode that used it. For the pricing diagnostic, time the loop calling `row.price` in `select` with an `Instant` and separately time the block from `TrialUnit` initialization to its return. Accumulate pricing alone and the sum of both intervals per recording, using the same serial setup as the refinement diagnostic and six timed rounds after warmup.

For the table and curve diagnostic, apply the same serial timing method to `Frame::analyze_stream` in `src/quantize/mod.rs`. Time `Self::tables` through the initial `rate::extend` together, then time `Self::sample` separately. Rotate the five Rust builds for five timed rounds. For the instruction comparison use the pricing counter method above with all six executables for six rounds.

For the first four isolated measurements, start each build from the same 0.4.2 source with the updated example. Build `--release --example native` and save the executable under a unique name. Pass each as `--variant NAME PATH` before the combined build. The first run used the first three variants and the second used only the resampler variant.

| Build | Only change from 0.4.2 |
|---|---|
| `capacity` | In `src/quantize/band.rs`, reserve 41 candidates up to 40 kbit/s per channel, 53 up to 64 and 64 above that. Grow by 12 when needed, including for SIMD padding. |
| `index` | In the same file, keep the first 16 step offsets and derive subsequent offsets from the candidate count. Leave vector capacity and growth unchanged. |
| `quiet` | Use the new `src/psycho/mod.rs` and `src/psycho/partition.rs` to skip spectral masking for all-zero input windows. |
| `resample` | Use the new `src/resample.rs` to evaluate eight independent fractional-rate windows together. Standard rates bypass this filter. |
