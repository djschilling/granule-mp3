# Runtime CPU detection in Granule

We compared [Granule before CPU detection](https://github.com/djschilling/granule-mp3/tree/102abc0ed6cf5b189daa75754853207116411f0b), the [optimized development build](https://github.com/djschilling/granule-mp3/tree/87d59a9a08a5bfcd881277c9b9d0538eeef3b88f) and [FLAME in C](https://github.com/marcoarment/flame/tree/1a4f0656f9f3759c3ede49cbb3b6e82d6f810f2d) on each machine. Both Rust versions used the same release settings and compiler on that host.

## Throughput

Each column compares the new build to the indicated baseline. A ratio above 1 means Granule encoded more audio per second. Serial uses one thread and parallel uses four. The C reference uses one thread.

| Host | Serial vs previous serial | Parallel vs previous parallel | Serial vs FLAME | Parallel vs FLAME |
|---|---:|---:|---:|---:|
| Intel Mac i7-8700B | 4.75× | 3.63× | 0.91× | 1.55× |
| AMD EPYC 7763 | 2.65× | 2.15× | 1.44× | 2.32× |
| Linux ARM64 | 1.03× | 1.01× | 0.97× | 2.00× |
| Apple M1 (VM) | 1.02× | 0.96× | 0.99× | 1.45× |
| Apple M5 Pro | 1.02× | 1.02× | 1.02× | 1.87× |

On the Intel Mac, serial throughput reached 91% of FLAME and the parallel encoder overtook FLAME. The earlier parallel build reached only 40% of its C control on this machine. On the AMD host, both Rust modes outperformed FLAME.

ARM64 machines used the portable path throughout. On the virtual M1, parallel throughput fell about 4% versus the earlier Rust build in this run. Compare results within each row, as the hosts have different CPU counts and background load.

## What changed

Portable x86-64 builds can turn Rust's `mul_add` into a call to a math library inside a tight loop. The [dispatcher](../../src/cpu.rs) checks for AVX2 and FMA at runtime. When both are available, the compiler can use hardware fused multiply-add instructions in the selected loops. Both paths use the same Rust arithmetic, with the original order of operations and rounding. The native encoder remains independent of C. No special build flags or CLI options are required.

The two paths add code to the x86-64 binary. With Rust 1.100.0 and `cargo build --release --target x86_64-apple-darwin --bin granule`, the local CLI grew from 1,362,056 to 1,504,488 bytes (+10.5%). This measures executable size on disk.

## Encoding times in milliseconds

| Host | Earlier C control | Earlier serial | Earlier parallel | FLAME | Serial | Parallel |
|---|---:|---:|---:|---:|---:|---:|
| Intel Mac i7-8700B | 794.97 | 4351.18 | 1966.38 | 837.62 | 916.09 | 541.57 |
| AMD EPYC 7763 | 741.58 | 1369.69 | 690.15 | 742.06 | 516.41 | 320.27 |
| Linux ARM64 | 340.33 | 364.57 | 171.81 | 340.09 | 352.41 | 169.84 |
| Apple M1 (VM) | 353.04 | 356.24 | 228.79 | 345.99 | 348.14 | 239.16 |
| Apple M5 Pro | 183.62 | 183.22 | 99.68 | 182.99 | 179.58 | 97.64 |

Each time is the sum of six per-case medians. Divide the earlier Rust time or the FLAME time by the corresponding new Rust time to reproduce the ratios above. The two C columns time the same reference linked with each build. Differences between those columns illustrate run-to-run variation. Shared runners can also vary in how much CPU time is available to parallel workers.

The [six generated cases](../platforms/README.md#method) cover mono and stereo at 44.1 or 48 kHz and 32–192 kbit/s. We alternate which build runs first across cases. For each build and case the [harness](../../reference/examples/compare.rs) excludes one warm-up, then runs the three encoders in all six orders three times each. Timing includes initialization, streaming and finalization. It excludes file I/O, PCM conversion and validation.

- [Raw timings](times.csv) include the excluded warm-up and all 18 rounds, in nanoseconds.
- [Inputs and outputs](hashes.csv) record PCM and MP3 hashes. Within each host the Rust outputs matched byte for byte across both builds and both modes. Cross-platform floating-point differences can still change MP3 bytes.
- [Hosts and compilers](hosts.csv) cover the [GitHub Actions run](https://github.com/djschilling/granule-mp3/actions/runs/50466136396) and a local Apple M5 Pro. The x86-64 feature columns describe the host. The builds use Cargo's default release CPU target. We built FLAME with `-O3 -ffast-math -fomit-frame-pointer`. The Intel Mac requires a linker flag for the C reference.

The [dispatcher test](../../src/cpu.rs) compares automatic selection with the portable path for 44.1, 48 and 96 kHz input. The [Linux decoder job](https://github.com/djschilling/granule-mp3/actions/runs/50466137222) checks 48 profiles in both modes against 0.1.0 and decodes each output with FFmpeg and mpg123. We separately checked all 48 on the x86-64 fallback under Rosetta against the previous build.

The local M5 Pro also reproduced the archived MP3 hashes for all [21 speech and music cases](../flame-1a4f065/cases.csv) in both Rust modes. The comparison with FLAME here measures throughput. See the [separate quality evaluation](../flame-1a4f065/README.md) for audio metrics.

## Reproduce

Run the [benchmark workflow](../../.github/workflows/benchmarks.yml) or use the following commands in a fresh checkout with the [reference prerequisites](../../CONTRIBUTING.md#optional-c-reference). On Intel Macs, first apply the workflow's Clang runtime settings. Use a separate target directory for each build.

```sh
./scripts/setup-reference.sh
git worktree add --detach target/baseline 102abc0ed6cf5b189daa75754853207116411f0b
ln -s "$PWD/.reference" target/baseline/.reference
for dir in . target/baseline; do
    (
        cd "$dir"
        cargo build --locked --offline --release -p flame-reference --example compare
        cargo build --locked --offline --release --example native
    )
done
python3 scripts/compare-parallel.py --synthetic \
    --baseline-examples target/baseline/target/release/examples
```

To remove the temporary checkout after the benchmark, run `unlink target/baseline/.reference` followed by `git worktree remove target/baseline`. The script saves the inputs, timings and host details under `target/comparison/synthetic/`. Use the printed wall time totals for the table above. The script also prints a separate median of per-case ratios.
