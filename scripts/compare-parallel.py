#!/usr/bin/env python3
# SPDX-License-Identifier: LGPL-2.0-or-later
"""Compare streaming processes or in-memory encoders on PCM from compare.py."""
import argparse
from array import array
import csv
from hashlib import sha256
import os
from pathlib import Path
import platform
from statistics import median
import subprocess
import sys
from tempfile import TemporaryDirectory
from time import monotonic_ns

ROOT = Path(__file__).resolve().parents[1]
BENCH = ROOT / "benchmarks"
OUT = ROOT / "target/comparison"
BIN = ROOT / "target/release/examples"
VARIANTS = ("before", "serial", "parallel", "C")
PROFILE = ("clip", "hz", "channels", "kbps")


def cases(quick, include_long):
    with (BENCH / "performance.csv").open() as source:
        rows = list(csv.DictReader(source))
    if quick:
        return [next(r for r in rows if r["clip"] == "speech" and r["kbps"] == "32")]

    if not include_long:
        return rows

    # The long stream has its own encoder history across all ten copies.
    # Use the MP3 hashes from the archived serial runs, independent of today's binaries.
    mix = next(r for r in rows if r["clip"] == "mix" and r["kbps"] == "96")
    pcm = (OUT / "mix.raw").read_bytes()
    if sha256(pcm).hexdigest() != mix["pcm_sha256"]:
        raise ValueError("mix.raw differs from benchmarks/performance.csv")
    long_pcm = pcm * 10
    path = OUT / "long.raw"
    if not path.exists():
        path.write_bytes(long_pcm)
    hashes = {}
    with (BENCH / "single-streaming.csv").open() as source:
        for row in csv.DictReader(source):
            key = "c_sha256" if row["variant"] == "C" else "rust_sha256"
            digest = row["mp3_sha256"]
            if hashes.setdefault(key, digest) != digest:
                raise ValueError("Inconsistent long-stream hashes in single-streaming.csv")
    return rows + [dict(clip="long", hz=mix["hz"], channels=mix["channels"],
                        kbps=mix["kbps"], pcm_sha256=sha256(long_pcm).hexdigest(), **hashes)]


def order(round_index):
    # Each variant takes each position once and directly follows every
    # other variant once within a block of four rounds.
    return [VARIANTS[(i + round_index) % 4] for i in (0, 1, 3, 2)]


def synthetic(folder, baseline=None):
    """Portable integer PCM for hosts without the local speech and music corpus."""
    folder.mkdir(parents=True, exist_ok=True)
    if sys.platform == "darwin":
        cpu = subprocess.check_output(["sysctl", "-n", "machdep.cpu.brand_string"], text=True).strip()
    else:
        cpu = next((line.split(":", 1)[1].strip() for line in Path("/proc/cpuinfo").read_text().splitlines()
                    if line.startswith("model name")), platform.machine())
    with (folder / "host.txt").open("w") as host:
        print(cpu, platform.platform(), f"{os.cpu_count()} logical CPUs", sep="\n", file=host)
        print("FLAME", (ROOT / "reference/REVISION").read_text().strip(), file=host)
        for cmd in (["git", "rev-parse", "HEAD"], ["rustc", "-V"], ["cc", "--version"]):
            print(subprocess.check_output(cmd, text=True).splitlines()[0], file=host)
        print("RUSTFLAGS", os.environ.get("RUSTFLAGS", ""), file=host)
        if baseline:
            print("Baseline", subprocess.check_output(
                ["git", "-C", baseline, "rev-parse", "HEAD"], text=True).strip(), file=host)
        features = subprocess.check_output(
            ["rustc", "--print", "cfg", "-C", "target-cpu=native"], text=True)
        for feature in ["avx2", "fma"]:
            print(feature, f'target_feature="{feature}"' in features, file=host)
    rows = []
    for hz, channels, rates in [(48000, 1, [32, 64]), (44100, 2, [96, 192]), (48000, 2, [64, 80])]:
        name = f"synthetic-{hz}-{channels}"
        pcm = array("h")
        seed = 12345
        samples = 5 * hz + 17
        for i in range(samples):
            seed = (1664525 * seed + 1013904223) & 0xffffffff
            noise = (seed >> 19) - 4096
            phase = i % (hz // 2)
            tone = (abs(i % 256 - 128) - 64) * 180 + (abs(i % 148 - 74) - 37) * 80
            left = 0 if phase < 1024 else 32000 if phase == 1024 else tone + noise // 4
            pcm.append(left)
            if channels == 2:
                pcm.append(left if phase < hz // 4 else tone - noise)
        if sys.byteorder != "little":
            pcm.byteswap()
        raw = pcm.tobytes()
        (folder / f"{name}.raw").write_bytes(raw)
        for kbps in rates:
            profile = list(map(str, (hz, channels, kbps)))
            encoded = subprocess.check_output([BIN / "native", *profile, "--serial"], input=raw)
            if baseline:
                for binary, mode in [(baseline / "native", ["--serial"]), (BIN / "native", [])]:
                    if subprocess.check_output([binary, *profile, *mode], input=raw) != encoded:
                        raise ValueError(f"{name} {kbps} MP3 differs from baseline or serial output")
            rows.append(dict(zip(PROFILE, [name, *profile]), frames=str((samples + 1151) // 1152 + 1),
                             bytes=str(len(encoded)), pcm_sha256=sha256(raw).hexdigest(),
                             rust_sha256=sha256(encoded).hexdigest()))
    with (folder / "inputs.csv").open("w", newline="") as output:
        writer = csv.DictWriter(output, fieldnames=rows[0], lineterminator="\n")
        writer.writeheader()
        writer.writerows(rows)
    return rows


def measure(command, source, dest):
    # Match shell redirection. Include process startup and all encoder I/O,
    # excluding file preparation and verification. wait4 isolates child RSS.
    with source.open("rb") as pcm, dest.open("wb") as mp3:
        start = monotonic_ns()
        with subprocess.Popen(command, stdin=pcm, stdout=mp3) as child:
            _, status, usage = os.wait4(child.pid, 0)
            wall = (monotonic_ns() - start) / 1e6
            child.returncode = os.waitstatus_to_exitcode(status)
            if child.returncode:
                raise subprocess.CalledProcessError(child.returncode, command)
    user, system = 1000 * usage.ru_utime, 1000 * usage.ru_stime
    rss = usage.ru_maxrss / (1024 ** 2 if sys.platform == "darwin" else 1024)
    return wall, user, system, rss


def report(label, wall, cpu, rss):
    print(label)
    for key in VARIANTS:
        print(f"  {key:8}  wall {wall[key]:9.3f} ms  CPU {cpu[key]:9.3f} ms"
              f"  RSS {rss[key]:6.2f} MiB  time/parallel {wall[key]/wall['parallel']:.3f}x")
    sys.stdout.flush()


def benchmark(row, index, args, dest, log):
    name, hz, channels, rate = (row[k] for k in PROFILE)
    source = OUT / f"{name}.raw"
    if sha256(source.read_bytes()).hexdigest() != row["pcm_sha256"]:
        raise ValueError(f"{source} differs from the reference PCM")
    seconds = source.stat().st_size / (2 * int(channels) * int(hz))
    profile = [hz, channels, rate]
    programs = {
        "before": [args.previous_native, *profile],
        "serial": [BIN / "native", *profile, "--serial"],
        "parallel": [BIN / "native", *profile],
        "C": [BIN / "encode", *profile],
    }
    results = {key: [] for key in VARIANTS}
    for trial in range(args.rounds):
        for position, key in enumerate(order(index + trial), 1):
            wall, user, system, rss = measure(programs[key], source, dest)
            digest = sha256(dest.read_bytes()).hexdigest()
            expected = row["c_sha256" if key == "C" else "rust_sha256"]
            if digest != expected:
                raise ValueError(f"{name} {rate} {key} round {trial + 1} "
                                 f"MP3 SHA-256 {digest}, expected {expected}")
            timings = [round(x, 6) for x in (wall, user, system, user + system, rss)]
            log.writerow([name, *profile, round(seconds, 6), trial + 1, position, key,
                          *timings, dest.stat().st_size, row["pcm_sha256"], digest])
            results[key].append((wall, user + system, rss))
    stats = [{key: median(t[i] for t in runs) for key, runs in results.items()}
             for i in range(3)]
    report(f"{name} {rate} kbps, medians", *stats)
    return stats


def length_cases(rows, directory, previous):
    """Use prefixes of the same two clips, looping the PCM for long streams."""
    for row in rows:
        name, hz, channels, rate = (row[k] for k in PROFILE)
        if (name, rate) not in {("speech", "32"), ("mix", "96")}:
            continue
        original = (OUT / f"{name}.raw").read_bytes()
        if sha256(original).hexdigest() != row["pcm_sha256"]:
            raise ValueError(f"{name} PCM differs from the original benchmark")
        for n in (1, 4, 16, 48, 96, 480, 4800):
            size = n * 1152 * 2 * int(channels)
            copies, rest = divmod(size, len(original))
            pcm = original * copies + original[:rest]
            source = directory / "clip.raw"
            source.write_bytes(pcm)
            expected = subprocess.check_output([previous, hz, channels, rate], input=pcm)
            for mode in ([], ["--serial"]):
                actual = subprocess.check_output([BIN / "native", hz, channels, rate, *mode],
                                                 input=pcm)
                if actual != expected:
                    raise ValueError(f"{name} {n} input frames differ from previous encoder")
            yield dict(row, clip=f"{name}-{n}", source=source, frames=str(n + 1),
                       bytes=str(len(expected)), pcm_sha256=sha256(pcm).hexdigest())


def paired_runs(source, profile, rounds, baseline, index):
    # Alternate which build goes first per case. Each still runs all six
    # orders of C, serial and parallel Rust with its own warmup.
    builds = [("", BIN)]
    if baseline:
        builds.append(("before-", baseline))
        if index % 2:
            builds.reverse()
    for prefix, directory in builds:
        with source.open("rb") as pcm:
            lines = subprocess.check_output(
                [directory / "compare", *profile, str(rounds), "--both"], stdin=pcm, text=True)
        for i, line in enumerate(lines.splitlines()):
            trial, key, ns, frames, size = line.split(",")
            yield trial, 1 + i % 3, prefix + key, ns, frames, size


def in_memory(rows, rounds, quick, lengths_baseline=None, folder=OUT, reverse=False, baseline=None):
    """Measure all current encoders together. Keep round zero out of the medians."""
    dest = folder / ("parallel-memory-quick.csv" if quick else "parallel-memory.csv")
    if reverse:
        rows = rows[::-1]
        dest = folder / "parallel-control.csv"
    names = {"Rust": "parallel", "Rust-serial": "serial", "C": "C"}
    if baseline:
        names.update({"before-" + k: "before-" + v for k, v in names.items()})
    corpus = []
    with TemporaryDirectory(dir=folder) as tmp:
        if lengths_baseline:
            dest = OUT / "parallel-lengths.csv"
            rows = length_cases(rows, Path(tmp), lengths_baseline)
        pending = Path(tmp) / dest.name
        with pending.open("w", newline="") as file:
            log = csv.writer(file, lineterminator="\n")
            log.writerow([*PROFILE, "round", "position", "variant", "time_ns", "frames", "bytes"])
            for index, case in enumerate(rows):
                name, hz, channels, rate = (case[k] for k in PROFILE)
                source = case.get("source", folder / f"{name}.raw")
                if sha256(source.read_bytes()).hexdigest() != case["pcm_sha256"]:
                    raise ValueError(f"{name} PCM differs from the original benchmark")
                times = {key: [] for key in names.values()}
                runs = paired_runs(source, [hz, channels, rate], rounds, baseline, index)
                for trial, position, key, ns, frames, size in runs:
                    variant = names[key]
                    if (frames, size) != (case["frames"], case["bytes"]):
                        raise ValueError(f"{name} {rate} frame count or length changed")
                    log.writerow([name, hz, channels, rate, trial, position, variant, ns, frames, size])
                    if trial != "0":
                        times[variant].append(int(ns))
                if any(len(values) != rounds for values in times.values()):
                    raise ValueError(f"Incomplete timing series for {name} {rate}")
                medians = {k: median(values) / 1e6 for k, values in times.items()}
                corpus.append(medians)
                print(f"{name} {rate} kbps, median ms",
                      {k: round(v, 3) for k, v in medians.items()}, flush=True)
        pending.replace(dest)
    if lengths_baseline:
        # A sum would primarily measure the longest two streams.
        print(dest)
        return
    print(f"{len(corpus)} cases in memory, summed medians and median of per-case ratios")
    for key in names.values():
        summed = sum(row[key] for row in corpus)
        ratio = median(row[key] / row["parallel"] for row in corpus)
        print(f"  {key:8}  wall {summed:9.3f} ms  time/parallel {ratio:.3f}x")
    print(dest)


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--rounds", type=int,
                        help="Runs per variant and clip (default 16, or 18 in memory)")
    parser.add_argument("--previous-native", type=Path, default=ROOT / "target/before-par/native",
                        help="Previous parallel executable (default target/before-par/native)")
    parser.add_argument("--quick", action="store_true",
                        help="Only measure speech at 32 kbps and add -quick to the output name")
    parser.add_argument("--in-memory", action="store_true",
                        help="Measure the three current encoders in memory")
    parser.add_argument("--synthetic", action="store_true",
                        help="Generate six reproducible cases and time both Rust modes and C in memory")
    parser.add_argument("--baseline-examples", type=Path,
                        help="Also check and time native and compare from an earlier checkout (--synthetic)")
    parser.add_argument("--lengths", action="store_true",
                        help="Measure speech and mix from 1 to 4800 input frames in memory")
    parser.add_argument("--extra-48k", action="store_true",
                        help="Use the extra 48 kHz measurements from compare.py")
    parser.add_argument("--reverse", action="store_true",
                        help="Repeat the in-memory cases in reverse order as parallel-control.csv")
    args = parser.parse_args()
    if args.baseline_examples and not args.synthetic:
        parser.error("--baseline-examples requires --synthetic")
    if args.synthetic:
        if args.quick or args.lengths or args.extra_48k or args.reverse:
            parser.error("--synthetic uses a separate, fixed corpus")
        args.in_memory = True
    if (args.extra_48k or args.reverse) and (not args.in_memory or args.quick or args.lengths):
        parser.error("--extra-48k and --reverse require a full --in-memory run")
    if args.rounds is None:
        args.rounds = 18 if args.in_memory or args.lengths else 16
    if args.rounds < 1:
        parser.error("--rounds must be positive")
    args.previous_native = args.previous_native.resolve()
    if args.synthetic:
        if args.rounds % 6:
            parser.error("Use a multiple of six rounds to balance execution order")
        folder = OUT / "synthetic"
        baseline = args.baseline_examples
        return in_memory(synthetic(folder, baseline), args.rounds, False, folder=folder, baseline=baseline)
    if args.lengths:
        if args.quick:
            parser.error("--lengths cannot be combined with --quick")
        return in_memory(cases(False, False), args.rounds, False, args.previous_native)
    if args.in_memory:
        folder = OUT / "extra-48k" if args.extra_48k else OUT
        if args.extra_48k:
            with (folder / "performance.csv").open() as source:
                rows = list(csv.DictReader(source))
        else:
            rows = cases(args.quick, False)
        return in_memory(rows, args.rounds, args.quick, folder=folder, reverse=args.reverse)
    for exe in (args.previous_native, BIN / "native", BIN / "encode"):
        if not exe.is_file() or not os.access(exe, os.X_OK):
            parser.error(f"Missing executable {exe}")
    rows = cases(args.quick, True)
    output = OUT / ("parallel-quick.csv" if args.quick else "parallel.csv")
    # Reuse the same destination for every CLI. Publish only verified series.
    with TemporaryDirectory(dir=OUT) as tmp:
        pending = Path(tmp) / output.name
        corpus = []
        with pending.open("w", newline="") as file:
            log = csv.writer(file, lineterminator="\n")
            log.writerow([*PROFILE, *("seconds round position variant real_ms user_ms system_ms "
                                     "cpu_ms rss_mib bytes pcm_sha256 mp3_sha256").split()])
            for index, row in enumerate(rows):
                stats = benchmark(row, index, args, Path(tmp) / "output.mp3", log)
                if row["clip"] != "long":
                    corpus.append(stats)
        pending.replace(output)
    if len(corpus) > 1:
        totals = [{key: op(case[i][key] for case in corpus) for key in VARIANTS}
                  for i, op in enumerate((sum, sum, max))]
        report(f"{len(corpus)} cases excluding long, summed medians and max median RSS", *totals)
    print(output)


if __name__ == "__main__":
    main()
