#!/usr/bin/env python3
# SPDX-License-Identifier: LGPL-2.0-or-later
"""Measure short recordings using the archived 16-bit PCM corpus."""
import argparse
import csv
from hashlib import sha256
import json
from pathlib import Path
from statistics import median
import subprocess as sp
from tempfile import TemporaryDirectory
from time import perf_counter_ns

PROFILES = [
    ("speech", 48000, 1, 64), ("anna", 44100, 1, 48),
    ("mix", 44100, 2, 96), ("steely", 48000, 2, 320),
    ("guitar", 48000, 2, 64), ("castanets", 48000, 2, 96),
    ("silence", 48000, 2, 96),
]
LENGTHS = (5, 10, 20, 25, 30, 35, 40, 50, 60, 75, 100, 150, 250, 500, 1000)
CORPUS = Path(__file__).resolve().parents[1] / "flame-7f495df/cases.csv"


def excerpts(directory, folder, name, hz, channels):
    if name == "silence":
        data = bytes(hz * channels * 2 * 3)
    else:
        with CORPUS.open() as f:
            row = next(r for r in csv.DictReader(f) if r["clip"] == name)
        data = (folder / (name + ".raw")).read_bytes()
        if sha256(data).hexdigest() != row["pcm_sha256"]:
            raise ValueError(f"Incorrect source for {name}")
    stride = 2 * channels
    for ms in LENGTHS:
        length = hz * ms // 1000
        for position in range(1, 4):
            start = (len(data) // stride - length) * position // 4
            path = directory / f"{ms}-{position}.raw"
            path.write_bytes(data[start * stride:(start + length) * stride])
            yield ms, path


def bench(args, profile, directory, writer):
    name, hz, channels, kbps = profile
    files = list(excerpts(directory, args.pcm, name, hz, channels))
    raw = [path for _, path in files]
    params = [str(hz), str(channels), str(kbps)]
    opts = ["--raw", "--rate", str(hz), "--channels", str(channels), "-b", str(kbps)]
    expected = [sp.check_output([args.baseline, *params, "--serial"], input=p.read_bytes()) for p in raw]
    memory = sp.check_output([args.memory, *params, str(args.rounds), *raw], text=True)
    programs = {"serial": [args.cli, "--serial"], "parallel": [args.cli, "--parallel"]}
    if args.before:
        programs["before"] = [args.before]
    programs["auto"] = [args.cli]
    times = {key: [[] for _ in raw] for key in programs}
    selected = {}
    for trial in range(args.rounds + 1):
        order = list(programs)
        shift = trial % len(order)
        for key in order[shift:] + order[:shift]:
            dest = directory / key
            cmd = [*programs[key], *opts, "--stats-json", "--batch", dest, *raw]
            result = sp.run(cmd, check=True, capture_output=True)
            assert not result.stdout
            for i, line in zip(range(len(raw)), result.stderr.splitlines(), strict=True):
                record = json.loads(line)
                output = Path(record["output"])
                assert record["ok"] and output.read_bytes() == expected[i]
                output.unlink()
                if key == "auto":
                    assert selected.setdefault(files[i][0], record["mode"]) == record["mode"]
                else:
                    assert record["mode"] == ("parallel" if key == "before" else key)
                if trial:
                    times[key][i].append(record["elapsed_seconds"] * 1e6)
    pairs = [list(map(int, row.split())) for row in memory.splitlines()]
    assert len(pairs) == len(raw)
    for ms in LENGTHS:
        indices = [i for i, (length, _) in enumerate(files) if length == ms]
        values = [median(pairs[i][j] for i in indices) / 1000 for j in range(2)]
        values += [median(median(runs[i]) for i in indices) for runs in times.values()]
        writer.writerow([*profile, ms, *(round(x, 2) for x in values), selected.get(ms, "")])
    print(name, flush=True)


def wall(args, profile, directory, writer):
    name, hz, channels, kbps = profile
    files = list(excerpts(directory, args.pcm, name, hz, channels))
    opts = ["--raw", "--rate", str(hz), "--channels", str(channels), "-b", str(kbps)]
    modes = {"parallel": [args.cli, "--parallel"], "auto": [args.cli]}
    if args.before:
        modes["before"] = [args.before]
    for label, inputs in [
        ("single20", [p for ms, p in files if ms == 20][1:2]),
        ("short", [p for ms, p in files if ms <= (50 if channels == 1 else 25)]),
        ("long", [p for ms, p in files if ms in (250, 500)]),
    ]:
        dest = directory / "out"
        dest.mkdir(exist_ok=True)
        outputs = [dest / p.with_suffix(".mp3").name for p in inputs]
        paths = [*inputs, *outputs] if len(inputs) == 1 else ["--batch", dest, *inputs]
        expected = [sp.check_output([args.baseline, str(hz), str(channels), str(kbps), "--serial"],
                                    input=p.read_bytes()) for p in inputs]
        timings = {key: [] for key in modes}
        for trial in range(args.rounds + 1):
            order = list(modes)
            shift = trial % len(order)
            for key in order[shift:] + order[:shift]:
                cmd = [*modes[key], *opts, *paths]
                start = perf_counter_ns()
                sp.run(cmd, check=True)
                elapsed = (perf_counter_ns() - start) / 1e6
                for path, ref in zip(outputs, expected, strict=True):
                    assert path.read_bytes() == ref
                    path.unlink()
                if trial:
                    timings[key].append(elapsed)
        writer.writerow([*profile, label, len(inputs),
                         *(round(median(series), 4) for series in timings.values())])
    print(name, flush=True)


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    for key in ("pcm", "baseline", "memory", "cli", "output"):
        parser.add_argument(key, type=Path)
    parser.add_argument("--before", type=Path)
    parser.add_argument("--rounds", default=11, type=int)
    parser.add_argument("--wall", action="store_true", help="Time the entire CLI process")
    args = parser.parse_args()
    if args.rounds < 1 or args.rounds % 2 == 0:
        parser.error("Use a positive odd number of timed rounds")
    with args.output.open("w", newline="") as out:
        writer = csv.writer(out, lineterminator="\n")
        header = ["clip", "hz", "channels", "kbps"]
        if args.wall:
            header += ["group", "files", "parallel_ms", "auto_ms"]
            if args.before:
                header.append("before_ms")
        else:
            header += ["ms", "memory_serial_us", "memory_parallel_us", "cli_serial_us", "cli_parallel_us"]
            if args.before:
                header.append("before_us")
            header += ["auto_us", "selected"]
        writer.writerow(header)
        measure = wall if args.wall else bench
        for profile in PROFILES:
            with TemporaryDirectory() as temp:
                measure(args, profile, Path(temp), writer)
            out.flush()


if __name__ == "__main__":
    main()
