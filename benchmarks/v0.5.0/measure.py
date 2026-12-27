#!/usr/bin/env python3
# SPDX-License-Identifier: LGPL-2.0-or-later
"""Compare streaming executables against the pinned FLAME corpus on macOS or Linux."""
import argparse
import csv
from hashlib import sha256
from pathlib import Path
import runpy
from statistics import median
import subprocess
from tempfile import TemporaryDirectory

ROOT = Path(__file__).resolve().parents[2]
measure = runpy.run_path(str(ROOT / "scripts/compare-parallel.py"))["measure"]
CORPUS = ROOT / "benchmarks/flame-7f495df/cases.csv"


def fractional_cases(folder, temp):
    for hz, channels in [(46000, 2), (50000, 2), (100000, 2), (100000, 1)]:
        path = temp / "resampled.raw"
        subprocess.run(["ffmpeg", "-v", "error", "-f", "s16le", "-ar", "44100", "-ac", "2",
                        "-i", folder / "mix.raw", "-ar", str(hz), "-ac", str(channels),
                        "-f", "s16le", "-y", path], check=True)
        yield dict(clip="mix", hz=str(hz), channels=str(channels), kbps="96"), path


def cases(folder, temp):
    with CORPUS.open() as source:
        for row in csv.DictReader(source):
            path = folder / (row["clip"] + ".raw")
            if sha256(path.read_bytes()).hexdigest() != row["pcm_sha256"]:
                raise ValueError(f"Unexpected PCM in {path}")
            yield row, path
    # Two separate controls for exact silence and transitions into speech.
    speech = (folder / "speech.raw").read_bytes()
    for name, data, channels, rate in (
        ("silence", bytes(48000 * 4 * 12), 2, 96),
        ("pauses", (speech + bytes(len(speech))) * 3, 1, 64),
    ):
        path = temp / (name + ".raw")
        path.write_bytes(data)
        yield dict(clip=name, hz="48000", channels=str(channels), kbps=str(rate)), path


def long_pauses(folder, temp):
    with CORPUS.open() as source:
        expected = next(row["pcm_sha256"] for row in csv.DictReader(source) if row["clip"] == "speech")
    speech = (folder / "speech.raw").read_bytes()
    if sha256(speech).hexdigest() != expected:
        raise ValueError("Unexpected speech PCM")
    for name, data, channels, rate in (
        ("silence120", bytes(48000 * 4 * 120), 2, 96),
        ("pauses10", (speech + bytes(len(speech))) * 10, 1, 64),
    ):
        path = temp / (name + ".raw")
        path.write_bytes(data)
        yield dict(clip=name, hz="48000", channels=str(channels), kbps=str(rate)), path


def benchmark(args, temp, writer):
    programs = [("flame", "C", args.flame, [])]
    for name, path in [(args.baseline_name, args.baseline), *args.variant]:
        for mode, flags in [("serial", ["--serial"]), ("parallel", [])]:
            programs.append((name, mode, path, flags))
    count = len(programs)
    rounds = args.rounds or count
    output = temp / "output.mp3"
    inputs = args.inputs
    for index, (row, path) in enumerate(inputs(args.pcm, temp)):
        profile = [row[k] for k in ("hz", "channels", "kbps")]
        label = [row["clip"], *profile]
        expected = {}
        for lang, binary, flags in [("rust", args.baseline, ["--serial"]), ("c", args.flame, [])]:
            with path.open("rb") as source:
                data = subprocess.check_output([binary, *profile, *flags], stdin=source)
            digest = row.get(lang + "_sha256")
            if not data or (digest and sha256(data).hexdigest() != digest):
                raise ValueError(f"Incorrect {lang} baseline for {label}")
            expected[lang] = data
        results = [[] for _ in programs]
        for trial in range(rounds + 1):
            for position in range(count):
                i = (position + trial + index) % count
                name, mode, binary, flags = programs[i]
                wall, user, system, rss = measure([binary, *profile, *flags], path, output)
                if output.read_bytes() != expected["c" if mode == "C" else "rust"]:
                    raise ValueError(f"MP3 mismatch in {label} {name} {mode} round {trial}")
                if trial:
                    results[i].append((wall, user + system, rss))
        for (name, mode, _, _), runs in zip(programs, results):
            stats = [round(median(series), 4) for series in zip(*runs)]
            writer.writerow([*label, name, mode, rounds, *stats])
        print(*label, flush=True)


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("pcm", type=Path)
    parser.add_argument("baseline", type=Path)
    parser.add_argument("--baseline-name", default="v042", help="Build label for the Rust baseline")
    parser.add_argument("flame", type=Path)
    parser.add_argument("output", type=Path)
    parser.add_argument("--variant", nargs=2, metavar=("NAME", "BINARY"), action="append", required=True)
    parser.add_argument("--rounds", type=int)
    parser.set_defaults(inputs=cases)
    group = parser.add_mutually_exclusive_group()
    group.add_argument("--fractional", dest="inputs", action="store_const", const=fractional_cases,
                       help="Run the separate resampling set")
    group.add_argument("--long-pauses", dest="inputs", action="store_const", const=long_pauses,
                       help="Run 120 seconds of silence and ten speech/pause cycles")
    args = parser.parse_args()
    with TemporaryDirectory() as temp, args.output.open("w", newline="") as output:
        writer = csv.writer(output, lineterminator="\n")
        writer.writerow("clip hz channels kbps build mode rounds wall_ms cpu_ms rss_mib".split())
        benchmark(args, Path(temp), writer)


if __name__ == "__main__":
    main()
