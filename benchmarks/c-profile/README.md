# Historical profile of FLAME on Apple M5 Pro

This investigation predates [lazy candidate reconstruction](../pre-lazy/performance.csv). For the current implementation see the [benchmark report](../README.md). At the time, candidate generation, sampling and the final quantization search explained about 110 ms of the 149 ms gap on the speech and music mix.

## Stage timings

Medians of five runs after warm-up, in milliseconds. Instrumentation ran in separate builds. Process totals include startup, I/O and instrumentation. Stage boundaries differ slightly between implementations.

| Stage | Mix Rust | Mix C | Music Rust | Music C |
|---|---:|---:|---:|---:|
| Stereo, candidate tables and rate–distortion curve | 102.7 | 33.9 | 171.5 | 56.5 |
| Reservoir planning | 13.5 | 1.9 | 16.1 | 2.2 |
| Search, RDOQ and polishing | 72.8 | 31.5 | 144.8 | 57.7 |
| Whole process | 236.2 | 86.8 | 395.9 | 140.5 |

The mix was 12.45 s of stereo at 44.1 kHz and 96 kbit/s. Music was 13.57 s of stereo at 48 kHz and 320 kbit/s. Both encoders analyzed 526 and 615 frames respectively, planned 478 and 567 outputs and used 48 future frames. The remaining time includes the filterbank, psychoacoustics, bitstream, teardown and measurement overhead. Rust made 1,082 calls to `trial_at` on the mix and C made 1,085 to `fq_frame_eval`. These calls perform different work depending on the search phase.

## Where the time went

The [C quantization kernel](https://github.com/marcoarment/flame/blob/28370fe33d6177208f731a3ef1f290605d117a04/lame/libmp3lame/flame_quant.h#L4375-L4510) combined rounding, error, energy and Huffman scoring for small magnitudes. It reconstructed only chosen coefficients. Rust stored signed coefficients for every candidate and visited them again for bit counting. On the mix, `rate::extend` alone took 84.8 ms versus 27.9 ms across `fq_build` calls. These timings overlap the stage totals.

| Earlier Rust implementation | Mix | Music |
|---|---:|---:|
| Candidates excluding silence | 1,297,301 | 2,556,184 |
| Coefficients stored across the run | 34,910,278 | 61,430,156 |
| Fraction with maximum magnitude up to two | 60.8% | 41.3% |
| Candidate buffer growth events | 412,921 | 574,538 |
| Candidates visited by `Table::best` | 20,674,101 | 42,394,959 |

The mix required 66.6 MiB of cumulative coefficient writes alone. Peak RSS and memory bus traffic measure different quantities. Reserving extra capacity saved only a few percent.

- [Batched price evaluation](https://github.com/marcoarment/flame/blob/28370fe33d6177208f731a3ef1f290605d117a04/lame/libmp3lame/flame_quant.h#L10395-L10465) processed up to 16 prices in C. The mix required 937 batch calls versus 7,563 individual Rust proxy calls. Disassembly with `otool -tvV` showed vector multiply-adds and comparisons in C and scalar operations in the Rust sampler.
- The [C search](https://github.com/marcoarment/flame/blob/28370fe33d6177208f731a3ef1f290605d117a04/lame/libmp3lame/flame_quant.h#L9999-L10027) skipped reconstruction during coarse probes. Rust rebuilt rows and copied spectra, spending 34.5 ms in `trial_at`. C bounded table ranges and reused Huffman costs between trials.
- The [C planner](https://github.com/marcoarment/flame/blob/28370fe33d6177208f731a3ef1f290605d117a04/lame/libmp3lame/flame_quant.h#L11326-L11455) cached transitions for four grids. Rust recalculated shifts and clamped indices in the inner loop. Matching C here could have saved about 12 ms on the mix.

## Isolated experiments

Values show the percentage change in whole-process CPU cycles against each variant's own baseline. Positive numbers indicate more work. These effects do not add up or directly predict gains in Rust.

| Variant | Mix | Music | Same bytes as its baseline |
|---|---:|---:|---|
| C without fast math | +0.3% | +0.2% | No |
| C without `FQ_NEON` in `flame_quant.h` | +45.1% | +52.0% | No |
| C without NEON in `fq_proxy_frame_batch` | +19.8% | +24.8% | Yes |
| C without first NEON path in `fq_quant_noise_fits_fast` | +3.9% | +3.8% | Yes |
| C without explicit NEON in planning | +1.4% | +0.9% | Yes |
| Rust reserving 16 candidates and avoiding shrink operations | −2.8% | −2.2% | Yes |
| Rust using native CPU features, ThinLTO and one codegen unit | −5.6% | −2.9% | Yes |

Disabling `FQ_NEON` left compiler vectorization and other NEON code enabled. Some alternate paths also changed the algorithm. Even this C variant used 486 million cycles on the mix versus 947 million for Rust. Regular Rust retired 5.01 billion instructions versus C's 1.54 billion on the mix and 8.59 versus 2.92 billion on music. This motivated lazy coefficient generation, combined candidate scoring, reusable search buffers and multiprice sampling. The [later results](../README.md) include end-to-end checks for these changes.

## Reproduction notes

Apple M5 Pro, macOS 27.0.1, Rust 1.100.0 and Apple Clang 21.0.0. The [pinned C revision](../../reference/REVISION) used the [standard build flags](../../scripts/setup-reference.sh). Experimental copies under `target/gap/` used `mix.raw` and `steely.raw` from the [benchmark inputs](../README.md#environment-and-inputs). These historical instrumented builds are separate from the current source.

- [Trials](variants.csv) record six rounds per signal in mixed order with round zero for warm-up. `/usr/bin/time -l` reported instructions, cycles and peak RSS. `wall_ns` covers the whole invocation. `*-release` identifies Cargo examples, `*-base` identifies independent optimized controls and `*-clock` includes stage timers. `r-lto` used the Cargo release as its baseline.
- [Stages](stages.csv) aggregate Rust `Instant` and C `CLOCK_MONOTONIC_RAW` timings per invocation. Nested timings overlap. Instrumentation can change compiler optimizations.
- [Work counts](counts.csv) came from one byte-checked Rust run per clip. Capacity changes need not involve physical copies.
- `c-kernel`, `c-batch` and `c-plan` disabled selected NEON blocks starting at lines 4382, 10273 and 11394–11744 of the pinned header. `c-plain` omitted `FQ_NEON` and `c-strict` used `-fno-fast-math`. `r-capacity` reserved space for 16 candidates and their coefficients and omitted both shrink operations.

These measurements cover two stereo clips on one ARM64 computer. They cannot establish general performance across platforms.
