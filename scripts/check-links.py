# SPDX-License-Identifier: LGPL-2.0-or-later
"""Check relative Markdown links in Git and in the actual release archives."""

from pathlib import Path
import posixpath
import re
import subprocess
import sys
import tarfile
from urllib.parse import unquote, urlsplit
import zipfile


def files_in(archive):
    if archive.suffix in (".zip", ".whl"):
        with zipfile.ZipFile(archive) as bundle:
            for name in bundle.namelist():
                yield name, bundle.read(name) if name.endswith(".md") else None
    else:
        with tarfile.open(archive) as bundle:
            for member in bundle:
                if member.isfile():
                    data = bundle.extractfile(member).read() if member.name.endswith(".md") else None
                    yield member.name, data


def check(label, entries):
    files = {posixpath.normpath(name): data for name, data in entries}
    paths = set(files)
    for name in files:
        parts = name.split("/")
        paths.update("/".join(parts[:i]) for i in range(1, len(parts)))

    missing = []
    count = 0
    for name, data in files.items():
        if data is None:
            continue
        for line, text in enumerate(data.decode("utf-8").splitlines(), 1):
            for target in re.findall(r"\]\(([^ )]+)", text):
                url = urlsplit(target)
                if url.scheme or url.netloc or not url.path:
                    continue
                count += 1
                path = posixpath.join(posixpath.dirname(name), unquote(url.path))
                if posixpath.normpath(path) not in paths:
                    missing.append(f"{name}:{line} missing {target}")
    if missing:
        raise SystemExit(f"{label}\n" + "\n".join(missing))
    print(f"{label} checked {count} local links")


if __name__ == "__main__":
    if len(sys.argv) == 1:
        names = subprocess.check_output(["git", "ls-files", "-z"]).decode().split("\0")
        check("Checkout", ((name, Path(name).read_bytes() if name.endswith(".md") else None)
                           for name in names if name))
    for arg in sys.argv[1:]:
        check(arg, files_in(Path(arg)))
