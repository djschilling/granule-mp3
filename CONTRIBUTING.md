# Contributing to Granule

Use English for code comments, documentation, commit messages and pull requests. Include a small reproducible test case for changes to the encoder. Use synthetic or redistributable audio only.

Report security issues through [the private contact](SECURITY.md). For ordinary bugs, include the platform, encoder settings, expected behavior and a minimal reproducer. Update [the changelog](CHANGELOG.md) for user-facing changes.

## Native checks

Run these commands from the repository root with stable Rust, rustfmt and Clippy. The default workspace member is the dependency-free Rust package. Granule supports Rust 1.91 and later.

```sh
cargo fmt --all -- --check
cargo clippy --locked --offline --all-targets -- -D warnings
cargo test --release --locked --offline
RUSTDOCFLAGS="-D warnings -D missing-docs" cargo doc --no-deps --locked --offline
cargo test --release --doc --all-features --locked --offline
```

The release test suite includes deterministic stress tests. It mutates WAV headers and MP3 frames and compares serial and parallel encoding across random chunk sizes, resampling ratios and lookahead boundaries. To run just these integration test files, use `cargo test --release --test cli --test frames --test encoder`.

The Native Rust workflow runs the stable checks on Linux, macOS and Windows. It also tests the minimum supported compiler on Linux with `cargo +1.91.0 test --locked --offline --release --all-features`. Install that toolchain with `rustup toolchain install 1.91.0 --profile minimal`.

The [stage tests](tests/codec) run as unit tests with access to private modules. The separate reference package enables `unstable-internals` to compare each stage against C. Applications should use the default features. Run `cargo test --release --lib codec_tests::quantization` for one group of native tests.

The [CLI tests](tests/cli.rs) cover WAV chunk parsing, raw input, file safety and byte equality with the library. The [streaming tests](tests/encoder.rs) cover input boundaries, feedback, parallel streams and shutdown. Performance changes should preserve the encoded bytes unless an intentional quality change is documented.

## Optional C reference

The [setup script](scripts/setup-reference.sh) needs Git, a POSIX shell, Make, a C compiler and network access on the first run. It fetches the [pinned FLAME revision](reference/REVISION) and builds a static library, the original CLI and an instrumented CLI in `.reference/`.

The FLAME comparison workflow runs for pull requests and pushes to `main` that touch the encoder, tests, reference tools, Cargo files or the workflow itself. You can also start it manually. CI uses Xcode 27 on Apple Silicon to match the reference measurements. FLAME uses `-ffast-math`, so changing the C compiler can affect floating-point results. Use a fresh checkout when switching toolchains to avoid reusing cached C binaries.

```sh
./scripts/setup-reference.sh
cargo test --workspace --all-targets --release --locked --offline
cargo clippy --workspace --all-targets --locked --offline -- -D warnings
```

To run a single comparison, use `cargo test --release -p flame-reference --test quantization rdoq_and_lookahead -- --nocapture`. The [reference wrapper](reference/src/lib.rs) serializes C calls because the library initializes shared tables on first use.

| Test | What is compared |
|---|---|
| [Analysis](reference/tests/analysis.rs) | Filterbank and MDCT separately and together. Peak error up to 10⁻⁶ of the channel granule peak, relative RMS error up to 3 × 10⁻⁷. |
| [Psychoacoustics](reference/tests/psycho.rs) | Exact block types and pre-stereo masks and thresholds within 5 × 10⁻⁵ relative error. Zero must match exactly. |
| [Stereo](reference/tests/stereo.rs) | Entropy decision, final mode, spectra, masking, temporal feedback and quantization weights. |
| [Planning](reference/tests/planner.rs) | Target bits and reservoir accounting exactly. Future costs within 10⁻⁵ × max(1, absolute reference value). |
| [Quantization](reference/tests/quantization.rs) | Curves, scalefactors, gains, coefficients and bit counts. A separate 54-frame test exercises full lookahead and RDOQ. |
| [Bitstream](reference/tests/bitstream.rs) | Identical bytes given the same quantized data, including the reference padding marker. Normal Rust output omits that marker. |
| [End to end](reference/tests/encode.rs) | Frame counts, headers, delay, input handling and wrapper versus CLI output. |

The two [MP3 fixtures](tests/fixtures) contain a [synthetic signal](reference/support/signal.rs) lasting two seconds plus 17 samples per channel. To deliberately regenerate them, run `cargo run -p flame-reference --example fixtures` and inspect the diff. Platform-dependent rounding can change the bytes.

## Decoder and performance checks

With Python 3.10+, FFmpeg and mpg123 on a Unix system, run

```sh
cargo build --release --example native --locked --offline
python3 scripts/check-audio.py --native
python3 scripts/check-audio.py --native --serial
```

Run `python3 scripts/check-metadata.py` with FFmpeg, ffprobe and mpg123 installed to test 24-bit and float files, JPEG and PNG covers, chapters and exact decoded sample counts. With Python Mutagen installed, add `--mutagen` to verify the podcast fields, original image bytes, chapter index and long Unicode titles as in CI.

On Unix, run `python3 scripts/check-batch.py` to compare FFmpeg-generated RIFF and RF64 inputs, parse JSON statistics and test batch failures and unusual file names.

The Audio decoders job runs both modes on Linux for pushes and pull requests. Both decoders must accept all 48 profiles. The job also builds the pinned 0.1.0 example with the same compiler and checks that every MP3 is byte-identical. Pass `--baseline PATH` to compare each MP3 with a previous build of the streaming example. See the [benchmark protocol](benchmarks/README.md) for speed, memory and quality measurements and the [release checklist](docs/releasing.md) for distribution.

On x86-64, `cargo test --release --lib cpu::tests` compares the runtime-selected encoder with a portable path forced only on the test thread. Run a standard release build on a host with both AVX2 and FMA to exercise both implementations. Global CPU-specific compiler flags can enable those instructions in the fallback too. Keep feature checks and the single unsafe call in [the dispatcher](src/cpu.rs). The [paired benchmark](benchmarks/x86-dispatch/README.md) also checks the previous build on identical inputs.

## Browser checks

Follow the [browser build instructions](docs/browser.md) and run `node scripts/check-web.mjs` after building the release CLI. CI runs the WebAssembly module under Node, validates the gapless header against the native CLI and checks the decoded sample count and tone in each channel. It also uploads the tested static directory as `granule-web`. For comparison or JavaScript API changes, run `node scripts/check-listening.mjs`, `./scripts/build-npm.sh` and `node scripts/check-npm.mjs`. Check the browser controls on desktop and mobile, including a complete blind test and cancelling during preparation.

For UI changes, test choosing and dropping a WAV, switching between Original and MP3 during playback, downloading the result, changing the bitrate and cancelling an encode. Check invalid files, mono bitrate limits and a narrow viewport. Confirm the network log only contains requests for static assets and local blob URLs during encoding.

Repeat the recording flow in Safari, Firefox, iOS Safari and Android Chrome on localhost or HTTPS. Use a synthetic audio stream for automated runs. Check denied access, cancellation before and after permission, and a second recording after export. Suspend the audio context mid-block and verify that **Recording interrupted** still offers a playable MP3. Check that the input track ends in each case. The Node recording test compares the full MP3 against the same PCM encoded in one pass, including the final partial block. Report simulator and physical hardware results separately.
