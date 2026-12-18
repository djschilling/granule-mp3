# SPDX-License-Identifier: LGPL-2.0-or-later
"""Build CLI archives and stage a release for review without publishing it."""

import argparse
from hashlib import sha256
import json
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
    source = dist / f"{prefix}-source.tar.gz"
    windows = dist / f"{prefix}-x86_64-pc-windows-msvc.zip"
    subprocess.run(
        ["git", "archive", "--format=tar.gz", f"--prefix={prefix}/", "-o", source, "HEAD"],
        check=True,
    )
    shutil.copy2(target / "package" / f"granule-mp3-{version}.crate", dist)
    recipes = dist / "recipes"
    recipes.mkdir(exist_ok=True)
    values = {
        "@VERSION@": version,
        "@REPO@": package["repository"],
        "@SOURCE_SHA256@": digest(source),
        "@WINDOWS_SHA256@": digest(windows).upper(),
    }
    for template in Path("packaging").glob("*.in"):
        recipe = template.read_text(encoding="utf-8")
        for key, value in values.items():
            recipe = recipe.replace(key, value)
        (recipes / template.stem).write_text(recipe, encoding="utf-8")
    sums = dist / "SHA256SUMS"
    files = sorted(p for p in dist.rglob("*") if p.is_file() and p != sums)
    sums.write_text("".join(f"{digest(p)}  {p.relative_to(dist).as_posix()}\n" for p in files))


def digest(path):
    return sha256(path.read_bytes()).hexdigest()


if __name__ == "__main__":
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("step", choices=["bundle", "assemble"])
    args = parser.parse_args()
    metadata = json.loads(output("cargo", "metadata", "--no-deps", "--format-version", "1",
                                 "--locked", "--offline"))
    package = next(p for p in metadata["packages"] if p["name"] == "granule-mp3")
    target = Path(metadata["target_directory"])
    dist = target / "dist"
    dist.mkdir(parents=True, exist_ok=True)
    operation = bundle if args.step == "bundle" else assemble
    operation(target, dist, package)
