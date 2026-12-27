# Granule roadmap

## [0.6.0](https://github.com/djschilling/granule-mp3/releases/tag/v0.6.0) · Batch throughput and integrations

Keep the Rust encoder dependency-free. Preserve the 48-frame lookahead and require byte-identical MP3 output against 0.5.1 on the same target. Prioritize elapsed time over small memory savings. Compare single-file latency separately from total batch time.

1. [x] **Parallel batch encoding.** Added `--jobs N` and `--jobs auto` with ordered reports, independent failures and existing-file protection. [Benchmarks and byte comparisons](benchmarks/v0.6.0/README.md) cover one and four threads per file, automatic scheduling, Granule 0.5.1 and FLAME.
2. [ ] **Encoder performance.** The [first pass](benchmarks/v0.6.0/README.md#single-file-encoding) simplified gain search initialization and extended speculative band evaluation. The [serial solver pass](benchmarks/v0.6.0/solver.md) cut measured solver time by 5.87% on the M5 Pro. Whole-file throughput reached 1.078× serial and 2.223× with four threads relative to single-threaded FLAME in the repeat. The goals of 1.15× and 2.40× remain open. The [RDOQ pass](benchmarks/v0.6.0/refinement.md) reduced refinement time by 3.56% in the control run with phase timers only. Serial whole-file time fell by 0.18% and 0.96% in two runs. Parallel timing was inconclusive. The [count1 and price retry pass](benchmarks/v0.6.0/count1.md) removed 29 duplicate probes and reduced measured solver time by 1.17%. The paired comparison took 0.54% less time serially and 0.28% less time with four threads. Whole-file results varied between runs. The [parallel scheduling pass](benchmarks/v0.6.0/pipeline.md) reduced solver input waits by 25% in the profile. The repeat took 1.69% less time with four threads and reached 2.28× the throughput of single-threaded FLAME. The [final quantization pass](benchmarks/v0.6.0/final-quantization.md) reused rejected high-band edits and precomputed shorter scalefactor codes. Measured solver time fell by 1.52%. Whole-file time fell by 0.45% serially and 0.51% with four threads in the confirmation run. The [adjacent scalefactor search](benchmarks/v0.6.0/neighbors.md) took 4.45% less time across 21 profiles on the M5 Pro. Keep reservoir decisions, calibration and feedback in order. Compare each change with its parent, 0.5.1 and FLAME. Track [allocations and worker waits](benchmarks/v0.6.0/experiments.md) alongside runtime.
3. [x] **Python bindings.** The [Python package](python/README.md) supports WAV/RF64, NumPy, streaming PCM, parallel encoding and podcast metadata. It has a separate Cargo workspace.
   - The [Python workflow](.github/workflows/python.yml) tests installed wheels on six targets. The [publish workflow](.github/workflows/pypi.yml) uses the tested artifacts from the tagged revision.
4. [x] **JavaScript and WebAssembly metadata.** [Podcast tags, covers and chapters](docs/browser.md#podcast-metadata) use the Rust ID3 writer. Compare tags with the CLI, inspect the result with FFprobe and check the audio against untagged WASM output.
5. [x] **Long browser recordings.** [Direct saving and local recovery](docs/browser.md#local-storage-and-recovery) support long microphone sessions with bounded buffering, optional chapters and a download fallback. Test cancellation, interrupted writes and recovery after a reload.
6. [ ] **Intel Mac performance.** Repeat paired measurements on an idle physical Intel Mac and profile serial encoding there. Keep hosted runners for compatibility checks.
7. [ ] **Portability and reliability.** Benchmark AVX2/FMA, Linux ARM64 and WASM SIMD. Exercise multi-hour streams, abrupt level changes and near silence. Fuzz WAV/RF64 headers and PCM block boundaries.

The [release comparison](benchmarks/v0.6.0/README.md#release-comparison) covers single files, batches and regressions. Carry the remaining performance targets, Intel hardware profiling and portability tests into the next development cycle.

## [0.5.0](https://github.com/djschilling/granule-mp3/releases/tag/v0.5.0) · Performance, streaming and podcast workflows

Keep the native encoder in Rust with no external crates or C dependencies. Preserve the 48-frame lookahead and compare MP3 bytes against 0.4.2 on the same platform. Optional metadata may change the file header. The audio frames must stay identical.

**Prioritize encoding time.** Compare every optimization with its immediate parent in both modes. Reject a repeatable slowdown for a small memory saving. Keep memory as a secondary metric and report regressions, noise and workload-specific effects.

### 1. Speed up the encoder

- [x] Skip silent FFT windows and batch fractional resampling. See the [first measurements](benchmarks/v0.5.0/README.md).
- [x] Skip filterbank, MDCT and band processing during sustained digital silence once both transform histories have drained. Check impulses, short pauses and stream boundaries.
- [x] Select the scoring loop once per band based on the envelope and penalty flags. Preserve rounding at both thresholds. See the [final comparison](benchmarks/v0.5.0/README.md#candidate-scoring-and-final-comparison).
- [x] Profile worker waits and skip redundant price searches and synchronization for empty frames. See the [isolated benchmarks](benchmarks/v0.5.0/README.md#quantization-and-worker-scheduling).
- [x] Measure final quantization separately on active frames. [Refinement time fell by 1.03%](benchmarks/v0.5.0/README.md#final-quantization-in-the-serial-solver), with no measurable change in total serial time.
- [x] Specialize the global gain and scalefactor search by bit width. [Search time fell by 13.25%](benchmarks/v0.5.0/README.md#global-gain-and-scalefactor-search) on the M5 Pro.
- [x] Cache the effective bit cost of each quantization candidate. [Pricing took 6.91% less time](benchmarks/v0.5.0/README.md#pricing-quantization-candidates) on the M5 Pro. Whole-file timing remained inconclusive.
- [x] Specialize pair costs during table construction and reuse the spare price lane when sampling the rate-distortion curve. [Isolated timings](benchmarks/v0.5.0/README.md#quantization-tables-and-rate-distortion-curves) fell by 0.37% and 3.15% respectively on the M5 Pro.
- [x] Measure the [crossover for short clips](benchmarks/v0.5.0/README.md#short-recordings). Select a mode per known-length recording and keep explicit mode selection.
- [x] Investigate the Intel Mac slowdown and compare runtime CPU dispatch with portable output. See the [paired benchmarks](benchmarks/x86-dispatch/README.md) and [original measurements](benchmarks/platforms/README.md).

On the M5 Pro, aim for in-memory throughput of 1.10× serial and 2.30× parallel compared with single-threaded FLAME. These are exploratory targets.

### 2. Reduce lookahead memory without slowing down encoding

- [x] Reserve candidates by bitrate and narrow the step index.
- [x] Evaluate pooling live quantization candidates during lookahead. [Rejected the copying approach](benchmarks/v0.5.0/README.md#candidate-pool) because it slowed parallel encoding. Revisit only if the solver can read shared storage directly.

Explore peak RSS below 8 MiB serial and 9 MiB parallel on the same corpus if throughput holds.

### 3. Simplify Rust integration

- [x] Add a one-shot PCM helper and a streaming adapter for `std::io::Write`. Handle short writes and surface errors during finalization.
- [x] Provide output size bounds for input blocks and `finish` in both modes. Test the final burst at 128–320 kbit/s, including the reservoir and parallel queue. See [FLAME issue 7](https://github.com/marcoarment/flame/issues/7).
- [x] Expose the shared WAV reader and accept separate left and right PCM slices in addition to interleaved audio.

### 4. Support live PCM in JavaScript

- [x] Accept `Int16Array`, `Float32Array` and Web Audio `AudioBuffer` input. Allow incremental input and output without a seekable WAV file.
- [x] Add a module worker example and local microphone recording with MP3 export to the browser demo. Keep microphone access opt-in and support cancellation.

### 5. Improve podcast and CLI workflows

- [x] Add optional ID3v2.4 cover art (APIC), chapter markers (CHAP and CTOC) and podcast metadata. Validate tags in independent readers.
- [x] Support batch encoding, machine-readable statistics via `--stats-json` and RF64 WAV inputs larger than 4 GiB. Keep binary stdout clean and document Info frame limits.

### 6. Verify before release

- [x] Record [isolated optimization measurements and the release comparison](benchmarks/v0.5.0/README.md) against 0.4.2 and the [pinned FLAME revision](reference/REVISION). Keep whole-process measurements separate from in-memory timings.
- [x] Check serial and parallel byte identity, all CBR profiles, chunk boundaries, high-rate PCM, gapless trim and independent decoding. Repeat on ARM64, x86-64 and WebAssembly where supported.
- [x] Run the Rust, CLI, browser and npm suites, including installation from packaged artifacts. Update the changelog and usage examples.

## Later exploration

- Explore a C-compatible API and native FFmpeg integration for 0.7, then VBR and ABR for 0.8.
- Evaluate a Swift package for macOS and iOS, then measure whether browser workers can improve single-file encoding.
- GPU experiments only if CPU profiling suggests enough parallel work to offset transfer and startup costs.
- Psychoacoustic changes in a separate quality study with listening tests and new baselines.

The [closed FLAME optimization PR](https://github.com/marcoarment/flame/pull/1) by sayrer inspired the memory and scheduling experiments. Its results are specific to that implementation and hardware.
