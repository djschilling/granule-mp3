# SPDX-License-Identifier: LGPL-2.0-or-later
"""Repeat the timing comparison on the exact PCM files from compare.py."""
import argparse
import csv
from hashlib import sha256
from pathlib import Path
from statistics import median
import subprocess

ROOT = Path(__file__).resolve().parents[1]
OUT = ROOT / "target/comparison"


def repeat(case, previous, log, serial):
    mode = ["--serial"] if serial else []
    rounds = 4 if serial else 3
    name, hz, channels, rate = (case[k] for k in ("clip", "hz", "channels", "kbps"))
    source = OUT / (name + ".raw")
    if sha256(source.read_bytes()).hexdigest() != case["pcm_sha256"]:
        raise ValueError(f"{name} PCM differs from the original benchmark")
    programs = [(previous, "-before"), (ROOT / "target/release/examples/compare", "")]
    times = {key + tag: [] for _, tag in programs for key in ("Rust", "C")}
    for batch in range(1, 5):
        for exe, tag in programs:
            with source.open("rb") as pcm:
                lines = subprocess.check_output([exe, hz, channels, rate, str(rounds), *mode], stdin=pcm, text=True)
            for line in lines.splitlines():
                trial, key, ns, frames, size = line.split(",")
                if (frames, size) != (case["frames"], case["bytes"]):
                    raise ValueError(f"{name} {rate} frame count or length changed")
                log.writerow([name, hz, channels, rate, batch, key + tag, "time_ns", trial, ns])
                if trial != "0":
                    times[key + tag].append(int(ns))
        programs.reverse()
    if any(len(values) != 4 * rounds for values in times.values()):
        raise ValueError(f"Incomplete timing series for {name} {rate}")
    t = {key: median(values) for key, values in times.items()}
    saving = 1 - t["Rust"] / t["Rust-before"]
    ratio = t["Rust"] / t["C"]
    print(f"{name} {rate}  time saved {saving:.1%}  Rust/C {ratio:.3f}", flush=True)
    return saving, ratio


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--previous", required=True, type=Path, help="Older compare executable")
    parser.add_argument("--serial", action="store_true",
                        help="Use one Rust thread in both builds.")
    args = parser.parse_args()
    with (OUT / "performance.csv").open() as source, (OUT / "repeat.csv").open("w") as raw:
        log = csv.writer(raw, lineterminator="\n")
        log.writerow("clip hz channels kbps batch encoder metric trial value".split())
        results = [repeat(row, args.previous.resolve(), log, args.serial) for row in csv.DictReader(source)]
    savings, ratios = zip(*results)
    print(f"Median time saved {median(savings):.1%}  Rust/C {median(ratios):.3f}")


if __name__ == "__main__":
    main()
