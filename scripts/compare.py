#!/usr/bin/env python3
# SPDX-License-Identifier: LGPL-2.0-or-later
"""Compare streaming CBR encoders. See benchmarks/README.md for the protocol."""
import argparse
import csv
from hashlib import sha256
import os
from pathlib import Path
from statistics import median
import subprocess as sp
import sys
import urllib.request

import numpy as np
from scipy import signal

ROOT = Path(__file__).resolve().parents[1]
OUT = ROOT / "target/comparison"
SRC = OUT / "sources"
BIN = ROOT / "target/release/examples"
TOOLS = {"Rust": "native", "C": "encode"}
BASE = "https://raw.githubusercontent.com/google/visqol/a1598b143e73441b19d7ca054f55cd8f920565bf/testdata/"
TRACKS = {
    "CA01_01": "9d150f092cd14a98c2ae2ff8ca8e5bc9445e245a95db5074ca75103bad61ae16",
    "guitar48_stereo": "88225befce729ca347b9d8ba9401c16fcbb3b5b54f057ba1da60fcebfb6d0872",
    "castanets48_stereo": "9d47aac38d9ccca511be0419222a0bf6125b411f8b4600c6a289fbcd78bd0cb7",
    "steely48_stereo": "4ea466e5ee48224d78502799b9547ee4fbab1e3b8552757b3f1019017676b67a",
}
# The archived measurements use a specific German speech stimulus.
PROMPT = ROOT / "benchmarks/fixtures/anna-de.txt"
CASES = [
    ("speech", 48000, 1, (32, 64)),
    ("anna", 44100, 1, (48, 64)),
    ("mix", 44100, 2, (64, 80, 96, 128)),
    ("guitar", 48000, 2, (96,)),
    ("castanets", 48000, 2, (96,)),
    ("steely", 48000, 2, (64, 128, 320)),
]

# Together with steely at 64 kbit/s in the main set, this exercises
# both new 48 kHz stereo presets on four clips. Mix at 96 is a control.
EXTRA_48K = [
    ("mix48", 48000, 2, (64, 80, 96)),
    ("guitar", 48000, 2, (64, 80)),
    ("castanets", 48000, 2, (64, 80)),
    ("steely", 48000, 2, (80,)),
]


def inputs():
    OUT.mkdir(exist_ok=True, parents=True)
    SRC.mkdir(exist_ok=True, parents=True)
    for name, digest in TRACKS.items():
        path = SRC / (name + ".wav")
        if not path.exists():
            folder = "clean_speech" if name == "CA01_01" else "conformance_testdata_subset"
            with urllib.request.urlopen(BASE + folder + "/" + path.name, timeout=60) as f:
                data = f.read()
        else:
            data = path.read_bytes()
        if sha256(data).hexdigest() != digest:
            raise ValueError(f"Checksum mismatch: {path}")
        if not path.exists():
            path.write_bytes(data)
    de = SRC / "de.aiff"
    if not de.exists():
        prompt = PROMPT.read_text(encoding="utf-8").rstrip("\n")
        sp.run(["say", "-v", "Anna", "-r", "165", "-o", de, prompt], check=True)

    def convert(path, hz, ch):
        raw = sp.check_output(["ffmpeg", "-v", "error", "-i", path, "-ar", str(hz),
                               "-ac", str(ch), "-f", "s16le", "-"])
        return np.frombuffer(raw, dtype="<i2").reshape(-1, ch)

    for name, hz, channels, rates in CASES:
        if name == "anna":
            pcm = convert(de, hz, 1)
        elif name in ("mix", "mix48"):
            voice = convert(de, hz, 1).astype(float)
            music = convert(SRC / "guitar48_stereo.wav", hz, 2).astype(float)
            n = min(len(voice), len(music))

            def rms(x):
                return np.mean(x[:n] ** 2) ** 0.5

            mix = voice[:n] + 0.25 * rms(voice) / rms(music) * music[:n]
            pcm = np.rint(mix * (30000 / np.max(np.abs(mix)))).astype("<i2")
        else:
            key = "CA01_01" if name == "speech" else name + "48_stereo"
            pcm = convert(SRC / (key + ".wav"), hz, channels)
        path = OUT / (name + ".raw")
        path.write_bytes(pcm.tobytes())
        for rate in rates:
            yield name, hz, channels, rate, path


def stream(exe, args, source, dest):
    # wait4 returns the peak of this child only, independent of previous jobs.
    with source.open("rb") as stdin, dest.open("wb") as stdout:
        with sp.Popen([BIN / exe, *args], stdin=stdin, stdout=stdout) as child:
            _, status, usage = os.wait4(child.pid, 0)
            child.returncode = os.waitstatus_to_exitcode(status)
            if child.returncode:
                raise sp.CalledProcessError(child.returncode, child.args)
    return usage.ru_maxrss / (1024 ** 2 if sys.platform == "darwin" else 1024)


def measure(name, hz, channels, rate, path, log, previous, reverse, previous_native, serial):
    args = list(map(str, (hz, channels, rate)))
    mode = ["--serial"] if serial else []
    # An even number gives each implementation the first position equally often.
    rounds = 8 if serial else 5
    seconds = path.stat().st_size / (2 * channels * hz)
    programs = [(BIN / "compare", "")]
    if previous:
        programs.append((previous, "-before"))
    if reverse:
        programs.reverse()
    times = {}
    streams = TOOLS.copy()
    if previous_native:
        streams["Rust-before"] = previous_native.resolve()
    peaks = {key: [] for key in streams}
    hashes = {}
    prefix = [name, hz, channels, rate]
    dimensions = set()
    for program, suffix in programs:
        with path.open("rb") as pcm:
            lines = sp.check_output([program, *args, str(rounds), *mode], stdin=pcm, text=True)
        for line in lines.splitlines():
            trial, key, ns, frames, size = line.split(",")
            dimensions.add((frames, size))
            key += suffix
            log.writerow([*prefix, key, "time_ns", trial, ns])
            if trial != "0":
                times.setdefault(key, []).append(int(ns) * 1e-9)
    if len(dimensions) != 1 or any(len(times.get(k+s, [])) != rounds for _, s in programs for k in TOOLS):
        raise ValueError(f"{name} {rate}: inconsistent benchmark output")
    frames, size = dimensions.pop()
    for trial in range(1, 4):
        for key in list(streams)[::1 if trial % 2 else -1]:
            dest = OUT / f"{name}-{rate}-{key}.mp3"
            rss = stream(streams[key], args if key == "C" else args + mode, path, dest)
            log.writerow([*prefix, key, "rss_mib", trial, rss])
            peaks[key].append(rss)
            digest = sha256(dest.read_bytes()).hexdigest()
            if hashes.setdefault(key, digest) != digest or dest.stat().st_size != int(size):
                raise ValueError(f"{dest}: inconsistent output")
    result = []
    for key in TOOLS:
        t = median(times[key])
        result.extend([round(t*1000, 3), round(seconds/t, 3), round(median(peaks[key]), 3)])
    ratio = median(times["Rust"])/median(times["C"])
    extra = []
    if previous:
        old = median(times["Rust-before"])
        extra = [round(old * 1000, 3), round(old / median(times["Rust"]), 4)]
    if previous_native:
        if hashes["Rust-before"] != hashes["Rust"]:
            raise ValueError(f"{name} {rate}: native MP3 output changed")
        extra.append(round(median(peaks["Rust-before"]), 3))
    print(name, rate, result, round(ratio, 2), extra, flush=True)
    return [*prefix, round(seconds, 6), frames, size, *result, round(ratio, 4),
            sha256(path.read_bytes()).hexdigest(), hashes["Rust"], hashes["C"], *extra]


def performance(cases, previous, previous_native, serial):
    with (OUT/"performance.csv").open("w") as summary, (OUT/"trials.csv").open("w") as raw:
        table = csv.writer(summary, lineterminator="\n")
        log = csv.writer(raw, lineterminator="\n")
        log.writerow("clip hz channels kbps encoder metric trial value".split())
        columns = ("clip hz channels kbps seconds frames bytes rust_ms rust_x rust_mib "
                   "c_ms c_x c_mib rust_over_c pcm_sha256 rust_sha256 c_sha256").split()
        if previous:
            columns.extend(["rust_before_ms", "rust_speedup"])
        if previous_native:
            columns.append("rust_before_mib")
        table.writerow(columns)
        for index, case in enumerate(cases):
            table.writerow(measure(*case, log, previous, index % 2 == 0, previous_native, serial))
            summary.flush()
            raw.flush()


def decode(path, ref, frames):
    # The encoders write no gapless tags. Decode to float so that MP3
    # overshoots are not clipped to 16 bits before calculating the error.
    sp.run(["mpg123", "-q", "-t", path], check=True)
    data = sp.check_output(["ffmpeg", "-v", "error", "-xerror", "-i", path,
                            "-f", "f32le", "-"])
    decoded = np.frombuffer(data, dtype="<f4").astype(float).reshape(-1, ref.shape[1])
    if len(decoded) != frames * 1152 or not np.isfinite(decoded).all():
        raise ValueError(f"{path}: invalid decoded samples")
    corr = signal.correlate(decoded.mean(axis=1), ref.mean(axis=1), method="fft")
    delay = int(np.argmax(corr)) - len(ref) + 1
    if delay != 1105:
        raise ValueError(f"{path}: unexpected delay {delay}")
    return decoded[delay:delay + len(ref)]


def snr(ref, test):
    mse = np.mean((ref-test)**2)
    return 10 * np.log10(np.mean(ref**2) / mse) if mse else float("inf")


def quality():
    from visqol import VisqolApi

    api = VisqolApi()
    api.create(mode="audio", disable_global_alignment=True)

    def score(x, y):
        return np.mean([api.measure_from_arrays(a, b, 48000).moslqo
                        for a, b in zip(x.T, y.T, strict=True)])

    with (OUT / "performance.csv").open() as source:
        rows = list(csv.DictReader(source))
    expected = [(name, hz, ch, rate) for name, hz, ch, rates in CASES for rate in rates]
    actual = [(r["clip"], int(r["hz"]), int(r["channels"]), int(r["kbps"])) for r in rows]
    if actual != expected:
        raise ValueError("Incomplete or outdated measurements. Run without --quality-only.")

    pending = OUT / "quality.csv.tmp"
    with pending.open("w") as summary:
        table = csv.writer(summary, lineterminator="\n")
        table.writerow(("clip hz channels kbps rust_mos c_mos delta_mos rust_snr_db c_snr_db "
                        "delta_snr_db difference_snr_db identical_pcm_pct").split())
        for row in rows:
            name = row["clip"]
            hz, ch, rate, frames = (int(row[k]) for k in ("hz", "channels", "kbps", "frames"))
            pcm = (OUT / (name + ".raw")).read_bytes()
            if sha256(pcm).hexdigest() != row["pcm_sha256"]:
                raise ValueError(f"{name}: input changed")
            ref = np.frombuffer(pcm, dtype="<i2").reshape(-1, ch) / 32768.

            def up(x):
                return x if hz == 48000 else signal.resample_poly(x, 160, 147, axis=0)

            ref48 = up(ref)
            decoded, scores, ratios = {}, {}, {}
            for key in TOOLS:
                path = OUT / f"{name}-{rate}-{key}.mp3"
                if sha256(path.read_bytes()).hexdigest() != row[key.lower()+"_sha256"]:
                    raise ValueError(f"{path}: output changed")
                decoded[key] = decode(path, ref, frames)
                ratios[key] = snr(ref, decoded[key])
                scores[key] = score(ref48, up(decoded[key]))
                if not 1 <= scores[key] <= 5:
                    raise ValueError(f"{path}: invalid quality score")
            r, c = decoded["Rust"], decoded["C"]
            values = [scores["Rust"], scores["C"], scores["Rust"] - scores["C"],
                      ratios["Rust"], ratios["C"], ratios["Rust"] - ratios["C"],
                      snr(c, r), 100*np.mean(c == r)]
            print(name, rate, np.round(values, 5), flush=True)
            table.writerow([name, hz, ch, rate, *(round(x, 7) + 0.0 for x in values)])
            summary.flush()
    pending.replace(OUT / "quality.csv")


def verify_baseline(path):
    """Require the very same inputs and MP3 bytes for both implementations."""
    with path.open() as old, (OUT / "performance.csv").open() as new:
        for before, after in zip(csv.DictReader(old), csv.DictReader(new), strict=True):
            for key in ("clip", "hz", "channels", "kbps", "frames", "bytes",
                        "pcm_sha256", "rust_sha256", "c_sha256"):
                if before[key] != after[key]:
                    raise ValueError(f"{after['clip']} {after['kbps']}: {key} differs from {path}")
    print(f"All PCM and MP3 hashes match {path}", flush=True)


if __name__ == "__main__":
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--quality-only", action="store_true",
                        help="Use the previous run's PCM and MP3 files after checking hashes.")
    parser.add_argument("--baseline", type=Path, metavar="CSV",
                        help="Require unchanged input and output hashes against a performance.csv.")
    parser.add_argument("--previous", type=Path, metavar="PROGRAM",
                        help="Also time an older compare executable, alternating order by case.")
    parser.add_argument("--previous-native", type=Path, metavar="PROGRAM",
                        help="Measure the older native encoder's peak RSS and require identical MP3 bytes.")
    parser.add_argument("--serial", action="store_true",
                        help="Measure the single-threaded Rust encoder in both builds.")
    parser.add_argument("--extra-48k", action="store_true",
                        help="Measure the additional stereo cases under target/comparison/extra-48k.")
    args = parser.parse_args()
    if args.extra_48k:
        OUT = OUT / "extra-48k"
        CASES = EXTRA_48K
    if (args.previous or args.previous_native) and args.quality_only:
        parser.error("Comparing executables requires timing runs")
    if not args.quality_only:
        performance(list(inputs()), args.previous, args.previous_native, args.serial)
    if args.baseline:
        verify_baseline(args.baseline)
    quality()
