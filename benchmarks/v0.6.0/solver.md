# Serial solver measurements

The ordered solver selects a price for each frame, refines its quantized coefficients and makes final scalefactor edits. This stage runs in both encoding modes. The four-thread mode keeps the same ordered decisions while two workers prepare quantization tables and the caller handles input and output.

## Whole files

[Per-case results](solver.csv) use the same [21 active profiles](../flame-7f495df/cases.csv), Apple M5 Pro, Rust 1.100.0 and single-threaded [FLAME reference](https://github.com/marcoarment/flame/tree/7f495df1fab3872e51bdd28ddcdc6dec3a5777c1) as the [previous pass](README.md#single-file-encoding). The starting tree includes the gain search and worker changes from that pass. Compare within this run because machine load varied between experiments.

Each column sums per-case medians in milliseconds. One warmup preceded six timed rounds in rotating order. Wall time includes process startup, PCM input and MP3 output. CPU time sums work across threads. We compared every MP3 byte for byte with the 0.5.1 serial output, except that FLAME uses its own baseline. Both reference files must also match the archived SHA-256 digests.

| Variant | Serial wall | Four-thread wall | Serial CPU | Four-thread CPU |
|---|---:|---:|---:|---:|
| FLAME | 2,030.64 | — | 1,951.29 | — |
| 0.5.1 | 1,922.77 | 985.02 | 1,837.12 | 2,090.33 |
| Starting tree (`current`) | 1,905.37 | 971.90 | 1,836.36 | 2,096.91 |
| Direct reservoir check (`cost`) | 1,893.87 | 963.87 | 1,815.56 | 2,087.28 |
| Skip repeated suffixes (`suffix`) | 1,887.44 | 979.26 | 1,812.55 | 2,100.22 |
| Check eight lines together (`zero8`) | 1,915.52 | 961.53 | 1,833.79 | 2,074.29 |
| Both polishing changes (`joint`) | 1,884.27 | 962.28 | 1,809.07 | 2,100.19 |
| All three changes (`solved`) | 1,899.98 | 959.75 | 1,823.98 | 2,092.81 |

The three individual builds each start from `current`.

- **Direct reservoir check.** For a nonincreasing future cost curve, a proposed bit count passes the original search exactly when the cost at the remaining byte count is below the same threshold. Check ordering once per frame. Use the original partition search on irregular curves. Estimated counts retain their margins and only exact counts face the stereo limit.
- **Skip repeated suffixes.** The final pass extends a trial by one band at a time. If the preceding edit was rejected and the additional band changed no lines, the spectrum and budget are identical. Skip reconstruction and Huffman coding in that case. An accepted edit resets the comparison.
- **Eight-line check.** Check eight signed coefficients for silence at once, followed by any remaining lines, before reconstructing a band. This trial affected both refinement and final polishing.

## Inside the solver

The [serial diagnostic](solver-detail.csv) used separate instrumented builds over the same 21 cases and six timed rounds after warmup. Each timer uses Rust's monotonic clock. For each file we accumulated the duration of every call and checked the MP3 against the archived digest. The following times sum the per-file medians, in milliseconds. Region search is included in refinement and polishing. The columns have independent medians, so they need not add up exactly.

| Build | Solver | Coarse search | Refinement and retries | Polishing | Huffman layout |
|---|---:|---:|---:|---:|---:|
| Starting tree | 652.10 | 145.32 | 314.71 | 191.13 | 115.32 |
| Reservoir check | 634.73 | 144.40 | 311.37 | 177.85 | 115.06 |
| Skip repeated suffixes | 629.37 | 143.56 | 311.90 | 172.16 | 103.95 |
| Eight-line check | 635.97 | 143.37 | 307.18 | 184.24 | 114.02 |
| Both polishing changes | 623.46 | 145.48 | 313.55 | 163.63 | 105.18 |
| All three changes | 613.80 | 144.59 | 309.21 | 158.74 | 104.99 |

Together the two polishing changes reduced solver time by 4.39% and polishing time by 14.39%. Adding the eight-line check reduced solver time by 5.87% against the starting tree, with improvements on all 21 cases. The end-to-end benefit is smaller because the solver accounts for only part of the encoding time.

## Repeat and decision

The [eight-round repeat](solver-repeat.csv) compares both combinations against the same three controls. We kept **all three changes**. The first run favored the two polishing changes for serial wall time. The repeat favored all three in both modes, in line with the separate solver timings.

| Build | Serial wall (ms) | Four-thread wall (ms) | Serial CPU (ms) | Four-thread CPU (ms) |
|---|---:|---:|---:|---:|
| FLAME | 1,646.28 | — | 1,601.81 | — |
| 0.5.1 | 1,557.48 | 772.24 | 1,520.68 | 1,675.41 |
| Starting tree | 1,554.50 | 768.53 | 1,517.86 | 1,688.78 |
| Both polishing changes | 1,531.69 | 749.39 | 1,496.07 | 1,668.26 |
| All three changes | 1,526.54 | 740.59 | 1,489.13 | 1,657.55 |

Relative to the starting tree, the final build used **1.80% less wall time serially** (20 of 21 cases faster) and **3.64% less with four threads** (21 of 21 faster) in the repeat. Relative to 0.5.1, the reductions were 1.99% and 4.10%. Throughput was 1.078× and 2.223× that of single-threaded FLAME. The six-round comparison showed smaller gains against the starting tree at 0.28% and 1.25%, so the magnitude depends on the run.

For the two controls outside the main totals, serial / parallel repeat times were 7.00 / 6.96 ms on silence and 35.07 / 21.88 ms on the speech/pause clip. The starting tree took 7.05 / 6.80 ms and 35.68 / 22.79 ms respectively. The small parallel silence regression also illustrates why we report the controls separately.

## Output checks

Both encoder modes matched the 0.5.1 output for all 48 CBR profiles on Apple Silicon. FFmpeg and mpg123 decoded the files. A separate x86-64 build under Rosetta also matched an x86-64 build of 0.5.1 in serial and parallel modes across all 21 corpus cases. The emulated run checks output only. All timing results above come from native Apple Silicon.

## Candidate screening

The [screening runs](solver-screening.csv) use the [six-profile subset and timing procedure](experiments.md#screening). Each row sums medians from five timed runs per profile. We measured the same changes separately with timers inside the serial build in [three diagnostic runs](solver-profile.csv). The first diagnostic covers the first two screening groups. The second and third cover groups three and four.

| Group | Changes tested independently |
|---|---|
| 1 | Precompute compression selection (`compress`), reuse peak magnitude during high-band rescue (`peak`) or reuse gain search storage across coarse probes (`probe`). |
| 2 | Expose eight region boundaries to loop unrolling (`eight`), separate escape costs (`escape`) or restrict scalefactor iteration to the active steps (`range`). |
| 3 | Test the reservoir directly during adjacent scale edits (`direct`), extend the check to all polishing passes (`directall`) or visit four Huffman splits per iteration (`fourway`). |
| 4 | Test zero coefficients in groups of eight (`zero8`), specialize binary rounding (`binary`), check curve ordering with a full reduction (`vector`) or avoid duplicate rejected suffixes (`pull`). |

The fixed-width Huffman loop looked promising in whole-file timings but did not reduce time in the layout search. The final direct check takes the full reduction from `vector` and uses the original partition index for the fallback. The final suffix check records acceptance directly instead of comparing the entire spectrum.

## Reproduction

Follow the [PCM preparation instructions](README.md#reproduction). From the repository root, build the reference and run the [variant builder](solver.py) with macOS or Linux, Python 3 and Cargo. It builds the Rust variants in a temporary directory using the 0.5.1 tag and the source files at this revision. It leaves the working tree unchanged.

```sh
./scripts/setup-reference.sh
cargo build --locked --offline --release -p flame-reference --example encode
python3 benchmarks/v0.6.0/solver.py target/comparison target/release/examples/encode target/solver.csv
```
