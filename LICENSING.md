# Licensing Granule

Granule is an independent Rust port of [FLAME](https://github.com/marcoarment/flame/tree/7f495df1fab3872e51bdd28ddcdc6dec3a5777c1), which builds on [LAME](https://lame.sourceforge.io/). The project uses the **GNU Library General Public License, version 2 or any later version** ([LGPL-2.0-or-later](https://spdx.org/licenses/LGPL-2.0-or-later.html)). See [COPYING](COPYING) for the license and [NOTICE.md](NOTICE.md) for authors, dates, changes and original notices.

## What each build contains

| Component | Origin and license | When included |
|---|---|---|
| `granule_mp3` library (`src/` except `src/cli/`) | Rust port of FLAME and LAME, including tables, transforms and Granule's own streaming and parallel code. LGPL-2.0-or-later | Every native build, serial or parallel |
| `granule` executable (`src/cli/`) | Granule's WAV and PCM frontend, LGPL-2.0-or-later | CLI builds link the Rust encoder into the executable |
| Python package (`python/`) | Granule's LGPL-2.0-or-later wrapper around the Rust library. The wheel includes third-party notices for PyO3, libc and once_cell | Python builds only |
| `unstable-internals` | Additional Rust interfaces for comparison tests, LGPL-2.0-or-later | Opt-in Cargo feature. Enabling it alone builds no C code |
| `reference/` and `scripts/setup-reference.sh` | Granule's comparison harness and instrumentation, LGPL-2.0-or-later | Development only. Building `flame-reference` links a separately built C library |
| Examples, tests, synthetic fixtures, scripts, packaging, documentation and benchmark results | Granule contributions, LGPL-2.0-or-later | Development, verification and distribution |

Source files use `SPDX-License-Identifier: LGPL-2.0-or-later`. Granule’s Cargo manifests declare the same license. The default build contains the port even though it has no C dependency.

The [pinned C sources](https://github.com/marcoarment/flame/blob/7f495df1fab3872e51bdd28ddcdc6dec3a5777c1/README.md#license), external analysis tools, downloaded recordings and synthesized audio retain their respective terms. Granule's distribution archives exclude those downloads and external tools.

## Redistributing Granule

The following describes the project's approach under version 2. Consult [COPYING](COPYING) for the full conditions and alternatives, or the applicable text if you choose a later version.

- **Source (§§ 1–2).** Keep the license, copyright and warranty notices. Mark modified files with what changed and when. Distribute the modified library under the LGPL.
- **Compiled library (§ 4).** Provide complete, matching, machine-readable source, including modifications and build scripts. For downloads, make that source equally accessible from the same place.
- **Granule CLI (§§ 5–6).** Ship the notices and license with each binary. Offer the exact source archive for the CLI and library alongside the binary, including the manifests, lockfile, build instructions and required build inputs. Users can edit the library and run `cargo build --release --locked --offline --bin granule` from the source root to relink the executable. Run `granule --license` to read the embedded notices and license.
- **Other applications (§§ 5–6).** Give prominent notice of the library and its license. Include the license and, if your program displays copyright notices, include Granule's copyright and direct users to the license. Your terms must permit modification for the user's own use and reverse engineering to debug those modifications. For the source or object code route in § 6(a), provide the matching library source and enough application source or linkable objects, data and utilities for users to rebuild with a modified library. Test relinking with the actual Rust toolchain and build settings.

## Upstream review

The [LAME distribution note](https://github.com/marcoarment/flame/blob/7f495df1fab3872e51bdd28ddcdc6dec3a5777c1/lame/LICENSE) discusses commercial use, credit, linking and returning modifications to LAME. How to return a Rust port remains open. The [original transform notices](NOTICE.md#fft-and-hartley-transform) also describe uncertainty about rights to the historical implementation. Preserving them documents its provenance without settling those questions.

See the [source correspondence and review notes](https://github.com/djschilling/granule-mp3/blob/main/docs/upstream.md) and [release checklist](https://github.com/djschilling/granule-mp3/blob/main/docs/releasing.md) before public distribution.
