#!/usr/bin/env python3
# SPDX-License-Identifier: LGPL-2.0-or-later
"""Time complete CLI batches. Only generated WAV data is needed."""
import argparse
from array import array
from concurrent.futures import ThreadPoolExecutor
import csv
from hashlib import sha256
import os
from pathlib import Path
from statistics import median
import subprocess
import sys
from tempfile import TemporaryDirectory
from time import perf_counter_ns
import wave

ROOT = Path(__file__).resolve().parents[2]
REVISION = (ROOT / 'reference/REVISION').read_text().strip()
HZ = 48000
# Durations in milliseconds. One slow file among short jobs exercises the tail.
CASES = {
    'tiny': (1, [20] * 64),
    'short': (2, [500] * 32),
    'pair': (1, [60000] * 2),
    'long': (2, [8000] * 8),
    'mixed': (1, [20, 500, 3000, 250] * 4 + [16000]),
}


def signal(channels):
    pcm = array('h')
    state = 12345
    for i in range(HZ):
        state = (1664525 * state + 1013904223) & 0xffffffff
        phase = i % (HZ // 2)
        tone = (abs(i % 256 - 128) - 64) * 180 + (abs(i % 148 - 74) - 37) * 80
        noise = (state >> 19) - 4096
        pcm.append(0 if phase < 1024 else 32000 if phase == 1024 else tone + noise // 4)
        if channels == 2:
            pcm.append(tone // 2 - noise)
    if sys.byteorder != "little":
        pcm.byteswap()
    return pcm.tobytes()


def inputs(root, channels, lengths):
    stride = 2 * channels
    data = signal(channels)
    paths = []
    for i, ms in enumerate(lengths):
        start = (i * 911 % HZ) * stride
        size = ms * 48 * stride
        path = root / f'{i}.wav'
        with wave.open(str(path), 'wb') as wav:
            wav.setparams((channels, 2, HZ, 0, 'NONE', ''))
            wav.writeframes((data * (ms // 1000 + 2))[start:start + size])
        paths.append(path)
    return paths


def run(cmd):
    subprocess.run(cmd, check=True, stdout=subprocess.DEVNULL)


def measure(program, flags, processes, paths, out):
    outputs = [out / path.with_suffix('.mp3').name for path in paths]
    start = perf_counter_ns()
    if not processes:
        run([program, *flags, '--batch', out, *paths])
    else:
        commands = [[program, *flags, src, dst] for src, dst in zip(paths, outputs)]
        if processes == 1:
            for cmd in commands:
                run(cmd)
        else:
            with ThreadPoolExecutor(processes) as pool:
                list(pool.map(run, commands))
    elapsed = (perf_counter_ns() - start) / 1e6
    hashes = []
    for path in outputs:
        data = path.read_bytes()
        if not data.startswith(b'\xff\xfb'):
            raise ValueError(f'Invalid MP3 header in {path}')
        hashes.append(sha256(data).digest())
        path.unlink()
    return elapsed, hashes


def benchmark(args, root, writer):
    out = root / 'out'
    out.mkdir()
    for case, (channels, lengths) in CASES.items():
        paths = inputs(root, channels, lengths)
        jobs = min(len(paths), args.cpus)
        pipelines = min(len(paths), max(1, args.cpus // 4))
        c = ['--silent', '--noreplaygain', '-t', '--cbr', '-b', '96',
             '-m', 'm' if channels == 1 else 'j']
        variants = [
            ('v051', args.baseline, [], 0),
            ('v051-processes', args.baseline, ['--serial'], jobs),
            ('v051-pipelines', args.baseline, ['--parallel'], pipelines),
            ('flame', args.flame, c, 1),
            ('flame-processes', args.flame, c, jobs),
            ('flame-4', args.flame, c, min(4, jobs)),
            ('jobs-1', args.cli, ['--jobs', '1'], 0),
            ('jobs-4', args.cli, ['--jobs', '4'], 0),
            ('serial-4', args.cli, ['--jobs', '4', '--serial'], 0),
            ('parallel-4', args.cli, ['--jobs', '4', '--parallel'], 0),
            ('serial-auto', args.cli, ['--jobs', 'auto', '--serial'], 0),
            ('parallel-auto', args.cli, ['--jobs', 'auto', '--parallel'], 0),
            ('auto', args.cli, ['--jobs', 'auto'], 0),
        ]
        times = {name: [] for name, *_ in variants}
        expected = {}
        for trial in range(args.rounds + 1):
            # One warmup, then rotate order and reverse alternating rounds.
            shift = (trial * 3) % len(variants)
            order = variants[shift:] + variants[:shift]
            for name, exe, flags, procs in (reversed(order) if trial % 2 else order):
                elapsed, hashes = measure(exe, flags, procs, paths, out)
                reference = 'flame' if name.startswith('flame') else 'v051'
                if name == reference and not trial:
                    expected[reference] = hashes
                if hashes != expected[reference]:
                    raise ValueError(f'MP3 mismatch in {case}, {name}, round {trial}')
                if trial:
                    times[name].append(elapsed)
        for name, values in times.items():
            reference = 'flame' if name.startswith('flame') else 'v051'
            digest = sha256(b''.join(expected[reference])).hexdigest()
            writer.writerow([case, len(paths), sum(lengths) / 1000, name, digest,
                             f'{median(values):.3f}', *(f'{t:.3f}' for t in values)])
        print(case, {name: round(median(values), 2) for name, values in times.items()}, flush=True)


if __name__ == '__main__':
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument('baseline', type=Path)
    parser.add_argument('output', type=Path)
    parser.add_argument('--cli', type=Path, default=ROOT / 'target/release/granule')
    parser.add_argument('--flame', type=Path, default=ROOT / '.reference' / REVISION / 'lame')
    parser.add_argument('--cpus', type=int, default=os.cpu_count() or 1)
    parser.add_argument('--rounds', type=int, default=5)
    args = parser.parse_args()
    if args.rounds < 1 or args.cpus < 1:
        parser.error('rounds and cpus must be positive')
    if subprocess.check_output([args.baseline, '--version']).strip() != b'granule 0.5.1':
        parser.error('expected Granule 0.5.1 as the baseline')
    with TemporaryDirectory() as tmp, args.output.open('w', newline='') as dest:
        writer = csv.writer(dest, lineterminator='\n')
        writer.writerow(['case', 'files', 'seconds', 'strategy', 'output_sha256', 'median_ms',
                         *(f'run{i + 1}_ms' for i in range(args.rounds))])
        benchmark(args, Path(tmp), writer)
