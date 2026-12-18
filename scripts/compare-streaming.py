# SPDX-License-Identifier: LGPL-2.0-or-later
"""Measure elapsed and CPU time for one long stream on a POSIX host."""
import argparse
import csv
from hashlib import sha256
from pathlib import Path
import resource
from statistics import median
import subprocess
from time import monotonic_ns

ROOT = Path(__file__).resolve().parents[1]
OUT = ROOT / "target/comparison"
EXAMPLES = ROOT / "target/release/examples"


def measure(command, source, output):
    with source.open("rb") as pcm, output.open("wb") as mp3:
        before = resource.getrusage(resource.RUSAGE_CHILDREN)
        start = monotonic_ns()
        subprocess.run(command, stdin=pcm, stdout=mp3, check=True)
        elapsed = (monotonic_ns() - start) / 1e6
        after = resource.getrusage(resource.RUSAGE_CHILDREN)
    user = (after.ru_utime - before.ru_utime) * 1000
    system = (after.ru_stime - before.ru_stime) * 1000
    return elapsed, user, system, sha256(output.read_bytes()).hexdigest()


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--previous-native", required=True, type=Path)
    parser.add_argument("--previous-serial", action="store_true",
                        help="Select --serial in the older native executable as well.")
    args = parser.parse_args()
    with (OUT / "performance.csv").open() as source:
        case = next(row for row in csv.DictReader(source)
                    if row["clip"] == "mix" and row["kbps"] == "96")
    mix = (OUT / "mix.raw").read_bytes()
    if sha256(mix).hexdigest() != case["pcm_sha256"]:
        raise ValueError("Changed input for the speech and music mix")
    source = OUT / "long.raw"
    source.write_bytes(mix * 10)
    profile = [case[k] for k in ("hz", "channels", "kbps")]
    programs = {
        "before": [args.previous_native.resolve(), *profile],
        "serial": [EXAMPLES / "native", *profile, "--serial"],
        "parallel": [EXAMPLES / "native", *profile],
        "C": [EXAMPLES / "encode", *profile],
    }
    if args.previous_serial:
        programs["before"].append("--serial")
    hashes = {}
    order = list(programs)
    results = {key: [] for key in order}
    with (OUT / "streaming.csv").open("w") as log:
        writer = csv.writer(log, lineterminator="\n")
        writer.writerow("round position variant real_ms user_ms system_ms mp3_sha256".split())
        for batch in range(2 * len(order)):
            for position, key in enumerate(order, start=1):
                wall, user, system, digest = measure(programs[key], source, OUT / f"long-{key}.mp3")
                encoder = "C" if key == "C" else "Rust"
                if hashes.setdefault(encoder, digest) != digest:
                    raise ValueError(f"{key} output differs at round {batch + 1}")
                times = [round(x, 3) for x in (wall, user, system)]
                writer.writerow([batch + 1, position, key, *times, digest])
                results[key].append((wall, user + system))
            order.append(order.pop(0))
    for key, times in results.items():
        wall, cpu = map(median, zip(*times))
        print(f"{key:8s} elapsed {wall:.1f} ms  CPU {cpu:.1f} ms  CPU/elapsed {cpu/wall:.2f}")


if __name__ == "__main__":
    main()
