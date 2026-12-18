# Release checklist

The `granule-mp3` package provides the `granule_mp3` Rust library and the `granule` command. A Git checkout supports both local installation and Cargo path dependencies. Both manifests currently set `publish = false`. Keep the C reference package private.

## Private test builds

Run **Package Granule** in GitHub Actions on the branch under review. The workflow has read-only repository access. It runs the CLI tests and encodes a short PCM input on Linux x86-64, macOS Apple Silicon, macOS Intel and Windows x64. It checks relative documentation links inside the source archive, Cargo package and each CLI archive. It creates no tag, release or registry entry.

Download the combined `granule-distribution` artifact within seven days. It contains four unsigned CLI archives, their matching Git source archive, a verified Cargo package, draft Homebrew and WinGet recipes, and SHA-256 checksums. The individual platform artifacts expire after one day.

1. Extract the combined artifact. Run `shasum -a 256 -c SHA256SUMS` on macOS or `sha256sum -c SHA256SUMS` on Linux. On Windows compare `Get-FileHash` output with the manifest.
2. Extract the archive for your platform into a new directory. Check the revision and compiler in `BUILD.txt`. Run `./granule --version` and encode a [test file](usage.md) with the extracted executable.
3. Extract the source archive separately. From its root, run `cargo test --release --locked --offline` and build the CLI using the command in `BUILD.txt`.

## Before making the repository public

- [ ] Review the [source correspondence and open upstream questions](upstream.md). Check the [licensing guide](../LICENSING.md), SPDX identifiers and dated change notices. Compare the full transform notices in the Rust source and NOTICE.md with the pinned fft.c and fft_pvt.h. Compare `COPYING` byte for byte with the version in the pinned FLAME checkout.
- [ ] Review all branches, tags, Actions logs and artifacts for private material. Check the provenance of any new audio. Scan the complete Git history for secrets and let private test artifacts expire before switching visibility if they should remain private.
- [ ] Confirm the [security contact](../SECURITY.md), issue templates, changelog, HTTPS clone example, project name and repository URL.
- [ ] Run the [native, decoder and reference checks](https://github.com/djschilling/granule-mp3/blob/main/CONTRIBUTING.md) on the final revision and review the platform matrix. Start FLAME comparison manually if the path filter skipped it. Repeat the [audio quality benchmarks](https://github.com/djschilling/granule-mp3/blob/main/benchmarks/README.md) before a release. Record the compiler and target used for each release.
- [ ] Obtain explicit approval before changing visibility. Opening the repository and distributing packages are separate decisions.

## Repository settings

The [branch protection configuration](https://github.com/djschilling/granule-mp3/blob/main/.github/main-protection.json) requires the three stable platform checks, Minimum Rust and Audio decoders on an up-to-date branch. It blocks force pushes and deletion, including for administrators. The separate FLAME comparison runs only for relevant paths or on request, so making it mandatory could block documentation changes.

Once the repository plan supports branch protection, confirm the check names in GitHub Actions. Review any existing rules before applying the configuration because the PUT request replaces classic protection settings. From the repository root, an administrator can run

```sh
gh api --method PUT repos/djschilling/granule-mp3/branches/main/protection --input .github/main-protection.json
gh api repos/djschilling/granule-mp3/branches/main/protection
```

After an approved switch to public visibility, enable [private vulnerability reporting](https://docs.github.com/en/code-security/how-tos/report-and-fix-vulnerabilities/report-privately) and verify that the Security tab offers a private report form. Keep the email option in [SECURITY.md](../SECURITY.md).

```sh
gh api --method PUT repos/djschilling/granule-mp3/private-vulnerability-reporting
gh api repos/djschilling/granule-mp3/private-vulnerability-reporting
```

Dependabot checks pinned GitHub Actions weekly. Review proposed SHA changes against the corresponding upstream releases.

## Source and Cargo package

Verify the repository URL in the root manifest. Check that the selected package name is available before tagging. Keep documentation links usable from the published package. Run these checks from a clean checkout.

```sh
cargo package --locked --offline --list
cargo package --locked --offline
cargo install --path . --locked --offline
granule --version
```

Verify that the archive includes the native code, examples, tests, license and notices, and excludes the reference build and downloaded audio. When ready for a registry release, enable publishing only for the root package. Check `cargo publish --dry-run` and review the archive again. Choose a version tag and record the commit and changes for each release.

## Binary distribution

Build portable release binaries for tested targets. Reserve `-Ctarget-cpu=native` for local benchmarks. Include COPYING, NOTICE.md, LICENSING.md, version, platform, build instructions and SHA-256 checksums. Make complete matching source for both CLI and library, including the build files, available beside the binaries. Check that users can rebuild with a modified library. Review LGPL sections 4–6 before distributing linked executables, particularly when integrating the library into a closed-source application.

## After approval for public distribution

- Tag the exact tested commit as `v<version>` and attach the matching source, archives and checksums to the GitHub release. Only advertise `cargo install granule-mp3 --locked` once the crate is available.
- The draft recipes under `recipes/` point to the future GitHub release assets. Check the URLs and hashes again after signing or repackaging. The Homebrew formula builds from source. Test it in a tap with `brew install --build-from-source` and `brew test`. The WinGet manifest installs the portable executable from the Windows ZIP. Run `winget validate --manifest recipes/djschilling.Granule.yaml` and test installation on Windows.
- Publish or submit the recipes separately only after testing. The packaging workflow never pushes to a tap or package registry.
