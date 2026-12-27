# Releasing Granule

The [`granule-mp3` crate](https://crates.io/crates/granule-mp3) provides the `granule_mp3` library and the `granule` command. Only the root package allows publication to crates.io. The C reference package stays in the source tree. GitHub Actions builds the downloads and creates a draft. Maintainers publish the crate and GitHub release separately.

## Prepare a revision

1. Set the version in the root and WebAssembly Cargo manifests and update the lockfile. Add a `## X.Y.Z` section to [CHANGELOG.md](../CHANGELOG.md). Its text up to the next version heading becomes the release notes. Use absolute links in that section. Replace the Unreleased marker with the intended notes before tagging.
2. Review [source correspondence and upstream questions](upstream.md), [licensing](../LICENSING.md), [attribution](../NOTICE.md), the [security policy](../SECURITY.md) and new audio fixtures. Keep the upstream license and FFT notices intact.
3. Run the [native, decoder and C comparison tests](https://github.com/djschilling/granule-mp3/blob/main/CONTRIBUTING.md). Build the examples and CLI, then run `python3 scripts/check-examples.py`. For encoder changes, repeat the [benchmarks](https://github.com/djschilling/granule-mp3/blob/main/benchmarks/README.md).
4. Confirm the new version is unused on [crates.io](https://crates.io/crates/granule-mp3/versions) and has no existing Git tag. Check the package in a clean checkout.

```sh
cargo package -p granule-mp3 --list --locked --offline
cargo package -p granule-mp3 --locked --offline
cargo publish -p granule-mp3 --registry crates-io --locked --dry-run
python3 scripts/check-links.py target/package/granule-mp3-*.crate
```

Check that the crate contains the library, CLI, examples, tests, license and notices. It excludes the C reference and benchmark audio. Install from the extracted crate in a temporary directory outside the workspace. Check `granule --version` and encode a [test file](usage.md).

The [web build](browser.md) uses a separate, unpublished workspace member. Check the `granule-web` CI artifact, including its source archive, license and notices, and try playback and download in a browser. After a push to `main` passes the native, minimum Rust, audio decoder and WebAssembly jobs, CI publishes the tested `target/web` directory to [GitHub Pages](https://djschilling.github.io/granule-mp3/). Pull requests and tags skip deployment. This updates the demo independently of GitHub releases and crates.io.

For the npm distribution, run `./scripts/build-npm.sh` on the tested checkout and `node scripts/check-npm.mjs`. Verify the package name and version, its runtime exports, the WASM file, license notices and corresponding source in the generated tarball under `target/npm`. Use `TSC=/path/to/tsc node scripts/check-npm.mjs` to check the declarations with TypeScript 5.7 or later. CI tests a local install only. Verify the npm account with `npm whoami`. From the repository root, run `npm publish ./target/npm/granule-mp3-X.Y.Z.tgz --access public --dry-run` with the exact version. Check the packed files and keep this tested archive for publication.

## Python distribution

Set the version in `python/Cargo.toml` as well. Refresh both local packages with `cargo update --manifest-path python/Cargo.toml --offline -p granule-mp3 -p granule-python`. Follow the [Python build instructions](https://github.com/djschilling/granule-mp3/blob/main/python/README.md#build-and-verify) and inspect the source archive, wheel and license files. The Python package workflow builds and tests six stable ABI wheels with and without NumPy. Keep the successful run ID for the release commit on main. The artifacts expire after 14 days.

## Build and review the draft

Direct pushes to `main` are allowed. The [branch settings](https://github.com/djschilling/granule-mp3/blob/main/.github/main-protection.json) block force pushes and deletion. Check native CI and the FLAME comparison on the chosen revision before tagging. Run the comparison manually when its path filter skips a relevant change.

- A manual run of [Package Granule](https://github.com/djschilling/granule-mp3/actions/workflows/packages.yml) on `main` builds test artifacts only. Run `gh workflow run packages.yml --ref main` to test without creating a tag or draft.
- Pushing a new tag in the form `vX.Y.Z` builds the same artifacts and creates an **unpublished GitHub draft**. The tag and source commit are public. Use the exact tested commit. Never move a published tag.
- Each platform builds a portable CLI, runs the Rust tests and checks a short PCM encode. The assembly job verifies the executable architecture, version, commit, links and checksums. Homebrew installs the staged archives on all four Mac and Linux targets. The Windows jobs set `RUSTFLAGS=-Ctarget-feature=+crt-static` for the release CLI. The assembly job inspects both ZIPs for dynamic MSVC imports. WinGet validates the manifests and installs each ZIP on its native architecture from a local server. Only the job that creates the draft has write access.
- The combined `granule-distribution` artifact lasts seven days. It includes a Cargo package, release notes, draft Homebrew and WinGet recipes and `ARTIFACT_SHA256SUMS`. These extras stay out of the release downloads.

From the extracted Actions artifact, run `shasum -a 256 -c ARTIFACT_SHA256SUMS` on macOS or `sha256sum -c ARTIFACT_SHA256SUMS` on Linux. For the public downloads, `SHA256SUMS` lists the six CLI archives and the source archive. On Windows use `Get-FileHash`.

Check that the draft points to the tag and contains six unsigned CLI archives (ARM64 and x86-64 for each of Linux, macOS and Windows), the exact source archive and `SHA256SUMS`. Check the revision and compiler in each `BUILD.txt`. Extract source separately, run `cargo test --release --locked --offline` and rebuild the CLI with the command from `BUILD.txt`. Keep source, build files and notices available alongside the binaries.

## After approval to publish

1. Confirm the tested tag and clean tree. Use a crates.io owner account with a verified email. For token-based uploads, restrict the token to `granule-mp3` and select `publish-update` for an existing crate. Run `cargo publish -p granule-mp3 --registry crates-io --locked` from the tagged revision. A published version cannot be overwritten.
2. Compare the registry checksum with the tested package. Install the CLI with `cargo install granule-mp3 --locked`, check `granule --version` and try `cargo add granule-mp3` in a new project. Check the [API documentation](https://docs.rs/granule-mp3/) once the build finishes.
3. Publish the exact tested tarball with `npm publish ./target/npm/granule-mp3-X.Y.Z.tgz --access public` and complete npm authentication. Compare the registry's `dist.integrity` with the archive and install the published version in a clean project. Test the Node.js and browser entry points.
4. For PyPI, configure the GitHub trusted publisher for `djschilling/granule-mp3`, workflow `pypi.yml`, environment `pypi`. Run `gh workflow run pypi.yml --ref vX.Y.Z -f build=RUN_ID` with the tested Python workflow run from main. The publish job checks the revision, version and artifact count before uploading. Verify all six wheel hashes and the source archive against PyPI, then install in a fresh virtual environment and run the Python tests.
5. Review the GitHub draft and its checksums again before publishing it manually. Verify the public downloads. Update the release date and links in the changelog, README and usage guide on `main`. Check the badges and keep the security policy current.
6. Follow the package manager steps below. Review pinned GitHub Actions against their upstream releases when updating them.

## Homebrew and WinGet

Publishing a GitHub release triggers [Test published packages](https://github.com/djschilling/granule-mp3/actions/workflows/recipes.yml). To repeat the checks, run the workflow manually on a revision whose Cargo version matches the public release. The workflow downloads the source and all six CLI archives, verifies them against `SHA256SUMS` and runs `python scripts/package.py recipes`. It validates the local manifests on Windows x64 and ARM64, installs the native CLI, checks startup, encodes a sample and uninstalls it. Check both jobs before using the recipes.

Download the successful run's `granule-recipes-X.Y.Z` artifact within 30 days. Use these files for distribution. A new build of the same version can have different checksums.

1. Copy `Formula/granule.rb` to the [Homebrew tap](https://github.com/djschilling/homebrew-tap). Verify all four URLs and archive hashes, then commit the formula. The tap tests installation, encoding, audit and removal on macOS and Linux.
2. Copy only `manifests/d/djschilling/Granule/X.Y.Z/` to a new branch of a fork of [microsoft/winget-pkgs](https://github.com/microsoft/winget-pkgs). Check for duplicate submissions and follow the [submission checklist](https://github.com/microsoft/winget-pkgs/blob/master/doc/FirstContribution.md). Include the Windows test run in the pull request.
3. After Microsoft publishes the package, verify `winget show --id djschilling.Granule --exact --source winget` and test installation from the public catalog before documenting availability.
