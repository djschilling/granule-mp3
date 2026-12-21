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

HOSTS = {
    "x86_64-unknown-linux-gnu": "LINUX_X64",
    "aarch64-unknown-linux-gnu": "LINUX_ARM64",
    "x86_64-apple-darwin": "MACOS_X64",
    "aarch64-apple-darwin": "MACOS_ARM64",
    "x86_64-pc-windows-msvc": "WINDOWS_X64",
    "aarch64-pc-windows-msvc": "WINDOWS_ARM64",
}


def filename(version, host):
    extension = "zip" if host.endswith("windows-msvc") else "tar.gz"
    return f"granule-{version}-{host}.{extension}"


def output(*args):
    return subprocess.check_output(args, text=True).strip()


def bundle(target, dist, package):
    version = package["version"]
    compiler = output("rustc", "-vV")
    host = next(line.split()[1] for line in compiler.splitlines() if line.startswith("host:"))
    if host not in HOSTS or host != os.environ.get("EXPECTED_HOST", host):
        raise ValueError(f"Unexpected Rust host: {host}")
    prefix = f"granule-{version}"
    windows = host.endswith("-windows-msvc")
    binary = target / "release" / ("granule.exe" if windows else "granule")
    with tempfile.TemporaryDirectory() as tmp:
        cli = Path(tmp) / binary.name
        shutil.copy2(binary, cli)
        if output(cli, "--version") != f"granule {version}":
            raise ValueError("CLI version does not match Cargo.toml")
        # Exercise the actual release binary on every architecture before packaging.
        usage = subprocess.check_output([cli], stdin=subprocess.DEVNULL, timeout=10)
        if b"Usage: granule " not in usage:
            raise ValueError("CLI without arguments did not show usage")
        pcm = bytes(1152 * 2)
        mp3 = subprocess.check_output(
            [cli, "--raw", "--rate", "48000", "--channels", "1", "-", "-"], input=pcm
        )
        if not mp3.startswith(b"\xff\xfb"):
            raise ValueError("CLI smoke test did not produce MPEG-1 Layer III")
        for file in ("COPYING", "NOTICE.md", "LICENSING.md", "README.md", "docs/usage.md",
                     "docs/browser.md", "CHANGELOG.md", "SECURITY.md"):
            destination = Path(tmp) / file
            destination.parent.mkdir(exist_ok=True)
            shutil.copy2(file, destination)
        commit = output("git", "rev-parse", "HEAD")
        flags = "Environment: RUSTFLAGS=-Ctarget-feature=+crt-static\n" if windows else ""
        (Path(tmp) / "BUILD.txt").write_text(
            f"Granule {version}\n{package['repository']}/tree/{commit}\n"
            f"Source archive: {prefix}-source.tar.gz\n"
            f"{flags}Build: cargo build --release --locked --offline --bin granule\n\n{compiler}\n",
            encoding="utf-8",
        )
        shutil.make_archive(str(dist / f"{prefix}-{host}"), "zip" if windows else "gztar", tmp)


def check_build(path, package, host, commit=None):
    """Reject bundles from another build, even if the file names match."""
    if path.suffix == ".zip":
        with zipfile.ZipFile(path) as archive:
            if archive.namelist().count("granule.exe") != 1:
                raise ValueError("WinGet requires granule.exe at the root of the ZIP")
            text = archive.read("BUILD.txt")
            binary = archive.read("granule.exe")
            pe = int.from_bytes(binary[60:64], "little")
            machine = b"\x64\x86" if host.startswith("x86_64") else b"\x64\xaa"
            valid = binary.startswith(b"MZ") and binary[pe:pe + 6] == b"PE\0\0" + machine
    else:
        with tarfile.open(path) as archive:
            text = archive.extractfile("./BUILD.txt").read()
            cli = archive.getmember("./granule")
            header = archive.extractfile(cli).read(20)
            arm = host.startswith("aarch64")
            if host.endswith("linux-gnu"):
                valid = header.startswith(b"\x7fELF\x02\x01") and header[18:20] == (
                    b"\xb7\x00" if arm else b"\x3e\x00")
            else:
                valid = header.startswith(b"\xcf\xfa\xed\xfe" + (b"\x0c" if arm else b"\x07") + b"\0\0\x01")
            valid = valid and cli.isfile() and cli.mode & 0o111
    lines = text.decode().splitlines()
    if not valid or lines[0] != f"Granule {package['version']}" or f"host: {host}" not in lines:
        raise ValueError(f"{path.name} does not match the expected version or CPU")
    if commit and lines[1] != f"{package['repository']}/tree/{commit}":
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
    required = {filename(version, host) for host in HOSTS}
    if {p.name for p in dist.iterdir()} != required:
        raise ValueError(f"Expected a fresh directory with exactly these archives: {required}")
    commit = output("git", "rev-parse", "HEAD")
    if os.getenv("GITHUB_REF_TYPE") == "tag" and os.getenv("GITHUB_REF_NAME") != f"v{version}":
        raise ValueError("Git tag must match the Cargo package version")
    source = dist / f"{prefix}-source.tar.gz"
    subprocess.run(
        ["git", "archive", "--format=tar.gz", f"--prefix={prefix}/", "-o", source, "HEAD"],
        check=True,
    )
    shutil.copy2(target / "package" / f"granule-mp3-{version}.crate", dist)
    # The release manifest covers exactly the downloads attached to GitHub.
    checksums(dist / "SHA256SUMS", [source, *(dist / name for name in required)])
    render_recipes(dist, package, commit)
    # The Actions artifact also contains the crate, notes and draft recipes.
    (dist / "RELEASE_NOTES.md").write_text(release_notes(version), encoding="utf-8")
    checksums(dist / "ARTIFACT_SHA256SUMS", (p for p in dist.rglob("*") if p.is_file()))


def render_recipes(dist, package, commit=None):
    version = package["version"]
    source = dist / f"granule-{version}-source.tar.gz"
    sums = (dist / "SHA256SUMS").read_text(encoding="utf-8").splitlines()
    values = {"@VERSION@": version, "@REPO@": package["repository"]}
    expected = {f"{digest(source)}  {source.name}"}
    for host, key in HOSTS.items():
        archive = dist / filename(version, host)
        checksum = digest(archive)
        expected.add(f"{checksum}  {archive.name}")
        values[f"@{key}_SHA256@"] = checksum.upper() if key.startswith("WINDOWS") else checksum
    if len(sums) != len(expected) or set(sums) != expected:
        raise ValueError("SHA256SUMS does not match the source and six CLI archives")
    for host in HOSTS:
        check_build(dist / filename(version, host), package, host, commit)

    recipes = dist / "recipes"
    manifests = recipes / "manifests/d/djschilling/Granule" / version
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
