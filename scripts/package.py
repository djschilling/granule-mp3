# SPDX-License-Identifier: LGPL-2.0-or-later
"""Build CLI archives, stage a release or render recipes from published downloads."""

import argparse
from hashlib import sha256
import json
import os
import re
import tarfile
import zipfile
from pathlib import Path
import shutil
import subprocess
import tempfile


def output(*args):
    return subprocess.check_output(args, text=True).strip()


def bundle(target, dist, package):
    version = package["version"]
    prefix = f"granule-{version}"
    compiler = output("rustc", "-vV")
    host = next(line.split()[1] for line in compiler.splitlines() if line.startswith("host:"))
    windows = host.endswith("-windows-msvc")
    binary = target / "release" / ("granule.exe" if windows else "granule")
    with tempfile.TemporaryDirectory() as tmp:
        cli = Path(tmp) / binary.name
        shutil.copy2(binary, cli)
        if output(cli, "--version") != f"granule {version}":
            raise ValueError("CLI version does not match Cargo.toml")
        pcm = bytes(1152 * 2)
        mp3 = subprocess.check_output(
            [cli, "--raw", "--rate", "48000", "--channels", "1", "-", "-"], input=pcm
        )
        if not mp3.startswith(b"\xff\xfb"):
            raise ValueError("CLI smoke test did not produce MPEG-1 Layer III")
        for file in ("COPYING", "NOTICE.md", "LICENSING.md", "README.md", "docs/usage.md",
                     "CHANGELOG.md", "SECURITY.md"):
            destination = Path(tmp) / file
            destination.parent.mkdir(exist_ok=True)
            shutil.copy2(file, destination)
        commit = output("git", "rev-parse", "HEAD")
        (Path(tmp) / "BUILD.txt").write_text(
            f"Granule {version}\n{package['repository']}/tree/{commit}\n"
            f"Source archive: {prefix}-source.tar.gz\n"
            f"Build: cargo build --release --locked --offline --bin granule\n\n{compiler}\n",
            encoding="utf-8",
        )
        shutil.make_archive(str(dist / f"{prefix}-{host}"), "zip" if windows else "gztar", tmp)


def check_build(path, package, commit):
    """Reject bundles from another build, even if the file names match."""
    if path.suffix == ".zip":
        with zipfile.ZipFile(path) as archive:
            text = archive.read("BUILD.txt")
    else:
        with tarfile.open(path) as archive:
            text = archive.extractfile("./BUILD.txt").read()
    expected = [f"Granule {package['version']}", f"{package['repository']}/tree/{commit}"]
    if text.decode().splitlines()[:2] != expected:
        raise ValueError(f"{path.name} does not match the release revision")


def release_notes(version):
    lines = Path("CHANGELOG.md").read_text(encoding="utf-8").splitlines()
    start = lines.index(f"## {version}") + 1
    end = next((i for i in range(start, len(lines)) if lines[i].startswith("## ")), len(lines))
    notes = "\n".join(lines[start:end]).strip()
    if not notes:
        raise ValueError("Missing release notes")
    return notes + "\n"


def checksums(path, files):
    path.write_text("".join(
        f"{digest(p)}  {p.relative_to(path.parent).as_posix()}\n" for p in sorted(files)
    ), encoding="utf-8")


def assemble(target, dist, package):
    version = package["version"]
    prefix = f"granule-{version}"
    required = {
        f"{prefix}-{host}.tar.gz" for host in (
            "x86_64-unknown-linux-gnu", "aarch64-apple-darwin", "x86_64-apple-darwin"
        )
    }
    required.add(f"{prefix}-x86_64-pc-windows-msvc.zip")
    if {p.name for p in dist.iterdir()} != required:
        raise ValueError(f"Expected a fresh directory with exactly these archives: {required}")
    commit = output("git", "rev-parse", "HEAD")
    if os.getenv("GITHUB_REF_TYPE") == "tag" and os.getenv("GITHUB_REF_NAME") != f"v{version}":
        raise ValueError("Git tag must match the Cargo package version")
    for name in required:
        check_build(dist / name, package, commit)
    source = dist / f"{prefix}-source.tar.gz"
    subprocess.run(
        ["git", "archive", "--format=tar.gz", f"--prefix={prefix}/", "-o", source, "HEAD"],
        check=True,
    )
    shutil.copy2(target / "package" / f"granule-mp3-{version}.crate", dist)
    # The release manifest covers exactly the downloads attached to GitHub.
    checksums(dist / "SHA256SUMS", [source, *(dist / name for name in required)])
    render_recipes(dist, package)
    # The Actions artifact also contains the crate, notes and draft recipes.
    (dist / "RELEASE_NOTES.md").write_text(release_notes(version), encoding="utf-8")
    checksums(dist / "ARTIFACT_SHA256SUMS", (p for p in dist.rglob("*") if p.is_file()))


def render_recipes(dist, package):
    version = package["version"]
    prefix = f"granule-{version}"
    source = dist / f"{prefix}-source.tar.gz"
    windows = dist / f"{prefix}-x86_64-pc-windows-msvc.zip"
    sums = (dist / "SHA256SUMS").read_text(encoding="utf-8").splitlines()
    for archive in (source, windows):
        if sums.count(f"{digest(archive)}  {archive.name}") != 1:
            raise ValueError(f"Missing or incorrect SHA256SUMS entry for {archive.name}")
    with zipfile.ZipFile(windows) as bundle:
        if bundle.namelist().count("granule.exe") != 1:
            raise ValueError("WinGet requires granule.exe at the root of the ZIP")

    recipes = dist / "recipes"
    manifests = recipes / "manifests/d/djschilling/Granule" / version
    values = {
        "@VERSION@": version,
        "@REPO@": package["repository"],
        "@SOURCE_SHA256@": digest(source),
        "@WINDOWS_SHA256@": digest(windows).upper(),
    }
    for template in sorted(Path("packaging").glob("*.in")):
        recipe = template.read_text(encoding="utf-8")
        for key, value in values.items():
            recipe = recipe.replace(key, value)
        if re.search(r"@[A-Z0-9_]+@", recipe):
            raise ValueError(f"Unresolved placeholder in {template}")
        is_yaml = template.stem.endswith(".yaml")
        folder = manifests if is_yaml else recipes / "Formula"
        folder.mkdir(parents=True, exist_ok=True)
        if is_yaml:
            recipe = recipe.replace("\n", "\r\n")
        (folder / template.stem).write_bytes(recipe.encode("utf-8"))


def digest(path):
    return sha256(path.read_bytes()).hexdigest()


if __name__ == "__main__":
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("step", choices=["bundle", "assemble", "recipes"])
    args = parser.parse_args()
    metadata = json.loads(output("cargo", "metadata", "--no-deps", "--format-version", "1",
                                 "--locked", "--offline"))
    package = next(p for p in metadata["packages"] if p["name"] == "granule-mp3")
    target = Path(metadata["target_directory"])
    dist = target / "dist"
    dist.mkdir(parents=True, exist_ok=True)
    if args.step == "recipes":
        render_recipes(dist, package)
    elif args.step == "bundle":
        bundle(target, dist, package)
    else:
        assemble(target, dist, package)
