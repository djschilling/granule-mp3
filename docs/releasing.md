# Releasing Granule

The [`granule-mp3` crate](https://crates.io/crates/granule-mp3) provides the `granule_mp3` library and the `granule` command. Only the root package allows publication to crates.io. The C reference package stays in the source tree. GitHub Actions builds the downloads and creates a draft. Maintainers publish the crate and GitHub release separately.

## Prepare a revision

1. Set the version in the root Cargo manifest and update the lockfile. Add a `## X.Y.Z` section to [CHANGELOG.md](../CHANGELOG.md). Its text up to the next version heading becomes the release notes. Use absolute links in that section.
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

## Build and review the draft

Direct pushes to `main` are allowed. The [branch settings](https://github.com/djschilling/granule-mp3/blob/main/.github/main-protection.json) block force pushes and deletion. Check native CI and the FLAME comparison on the chosen revision before tagging. Run the comparison manually when its path filter skips a relevant change.

- A manual run of [Package Granule](https://github.com/djschilling/granule-mp3/actions/workflows/packages.yml) builds test artifacts only.
- Pushing a new tag in the form `vX.Y.Z` builds the same artifacts and creates an **unpublished GitHub draft**. The tag and source commit are public. Use the exact tested commit. Never move a published tag.
- Each platform builds a portable CLI, runs its integration tests and checks a short PCM encode. The assembly job checks the version, commit, links and checksums. Only the job that creates the draft has write access.
- The combined `granule-distribution` artifact lasts seven days. It includes a Cargo package, release notes, draft Homebrew and WinGet recipes and `ARTIFACT_SHA256SUMS`. These extras stay out of the release downloads.

From the extracted Actions artifact, run `shasum -a 256 -c ARTIFACT_SHA256SUMS` on macOS or `sha256sum -c ARTIFACT_SHA256SUMS` on Linux. For the six GitHub downloads, verify `SHA256SUMS` instead. On Windows use `Get-FileHash`.

Check that the draft points to the tag and contains four unsigned CLI archives (Linux x86-64, macOS Apple Silicon and Intel, Windows x64), the exact source archive and `SHA256SUMS`. Check the revision and compiler in each `BUILD.txt`. Extract source separately, run `cargo test --release --locked --offline` and rebuild the CLI with the command from `BUILD.txt`. Keep source, build files and notices available alongside the binaries.

## After approval to publish

1. Confirm the tested tag and clean tree. Use a crates.io owner account with a verified email. For token-based uploads, restrict the token to `granule-mp3` and select `publish-update` for an existing crate. Run `cargo publish -p granule-mp3 --registry crates-io --locked` from the tagged revision. A published version cannot be overwritten.
2. Compare the registry checksum with the tested package. Install the CLI with `cargo install granule-mp3 --locked`, check `granule --version` and try `cargo add granule-mp3` in a new project. Check the [API documentation](https://docs.rs/granule-mp3/) once the build finishes.
3. Review the GitHub draft and its checksums again before publishing it manually. Verify the public downloads. Update the release date and links in the changelog, README and usage guide on `main`. Check the badges and keep the security policy current.
4. Test Homebrew and WinGet separately before submitting the recipes. Verify URLs and regenerate checksums if signing or repackaging changes any files. Review pinned GitHub Actions against their upstream releases when updating them.
