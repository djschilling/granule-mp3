# SPDX-License-Identifier: LGPL-2.0-or-later
"""Render parallel.svg from the individual CLI measurements in parallel.csv."""
import csv
from html import escape
from math import isfinite
from pathlib import Path
from statistics import median

here = Path(__file__).parent
names = {"anna": "Anna (TTS)", "speech": "Speech", "mix": "Mix",
         "guitar": "Guitar", "steely": "Music", "castanets": "Castanets"}
navy, gray = "#162e44", "#41596b"
variants = {
    "parallel": ("Rust parallel", "optimized", "#b94118"),
    "before": ("Rust parallel", "baseline", "#72518d"),
    "serial": ("Rust serial", "1 thread", "#325f95"),
    "C": ("FLAME (C)", "1 thread", "#006e75"),
}


def measurements():
    cases = {}
    with (here / "parallel.csv").open(newline="", encoding="utf-8") as file:
        for row in csv.DictReader(file):
            key = row["clip"], row["kbps"]
            times = cases.setdefault(key, {v: {} for v in variants})[row["variant"]]
            trial = int(row["round"])
            pair = float(row["real_ms"]), float(row["cpu_ms"])
            if trial in times or not all(isfinite(x) and x > 0 for x in pair):
                raise ValueError(f"Invalid measurement for {key} in round {trial}")
            times[trial] = pair
            if key[0] == "long":
                duration = float(row["seconds"])
    if len(cases) != 14 or ("long", "96") not in cases:
        raise ValueError("Expected 13 short cases and the long mix at 96 kbps")
    rounds = len(cases["long", "96"]["parallel"])
    expected = set(range(1, rounds + 1))
    for key, series in cases.items():
        for variant, times in series.items():
            if not rounds or times.keys() != expected:
                raise ValueError(f"Incomplete rounds for {key} {variant}")
            series[variant] = tuple(map(median, zip(*times.values())))
    long_mix = cases.pop(("long", "96"))
    return cases, long_mix, duration, rounds


def fmt(value, digits=1):
    return f"{value:.{digits}f}"


def change(times):
    delta = 100 * (times["parallel"] / times["before"] - 1)
    if round(delta, 1) == 0:
        return "0.0%"
    return f"{delta:+.1f}%".replace("-", "−")


def label(x, y, value, color=navy, size=15, weight=450, anchor="start"):
    svg.append(f'<text x="{x}" y="{y}" text-anchor="{anchor}" font-weight="{weight}" '
               f'font-size="{size}" fill="{color}">{escape(value)}</text>')


def rect(x, y, width, height, color, radius=4):
    svg.append(f'<rect x="{x}" y="{y}" width="{width:.2f}" height="{height}" '
               f'rx="{radius}" fill="{color}"/>')


data, long, seconds, count = measurements()
svg = ['<svg xmlns="http://www.w3.org/2000/svg" width="1340" height="938" '
       'viewBox="0 0 1340 938" font-family="system-ui,sans-serif" '
       'style="font-variant-numeric:tabular-nums" xml:lang="en">',
       '<title>MP3 encoding times on Apple M5 Pro</title>',
       '<desc>Median times for 13 short clips and one long speech and music mix. '
       'Shorter bars indicate faster encoding.</desc>']
rect(0, 0, 1340, 938, "#ffffff", 14)
label(24, 37, "MP3 encoding on Apple M5 Pro", size=25, weight=700)
label(24, 64, f"13 CBR tests  ·  Wall time in milliseconds including process startup  ·  "
              f"Median of {count} runs per encoder and case  ·  Shorter is faster", gray)
label(24, 101, "Clip", weight=700)
label(185, 101, "Bitrate", weight=700, anchor="end")
label(185, 120, "kbit/s", gray, 13, anchor="end")
columns = dict(zip(variants, (211, 444, 677, 910)))
for v, (title, detail, color) in variants.items():
    label(columns[v], 101, title, color, 17, 700)
    label(columns[v], 120, detail, gray, 13)
label(1314, 101, "Rust parallel", weight=700, anchor="end")
label(1314, 120, "Change vs. baseline", gray, 13, anchor="end")

maximum = max(pair[0] for series in data.values() for pair in series.values())
total = dict.fromkeys(variants, 0.)
for i, ((clip, rate), series) in enumerate(data.items()):
    y = 149 + i * 34
    if i % 2 == 0:
        rect(14, y - 17, 1312, 34, "#f1f5f8")
    label(24, y + 5, names[clip])
    label(185, y + 5, rate, anchor="end")
    wall = {v: series[v][0] for v in variants}
    for v, x in columns.items():
        value = wall[v]
        total[v] += value
        color = variants[v][2]
        rect(x, y - 4, 145 * value / maximum, 8, color)
        label(x + 207, y + 5, fmt(value), color, 15, 650, "end")
    label(1314, y + 5, change(wall), weight=600, anchor="end")

rect(14, 584, 1312, 43, navy, 6)
label(24, 611, "Sum of medians", "#fff", 15, 650)
for v, x in columns.items():
    label(x + 207, 611, fmt(total[v]) + " ms", "#fff", 16, 700, "end")
label(1314, 611, change(total), "#fff", 16, 700, "end")

label(24, 675, "Long stream with speech and music", size=22, weight=700)
label(24, 701, f"{fmt(seconds, 2)} s of continuous audio  ·  96 kbit/s  ·  Stereo  ·  "
               "Wall time and CPU time on the same scale", gray)
for x, title in [(24, "Encoder"), (245, "Wall time (ms)"), (632, "CPU time (ms)")]:
    label(x, 738, title, weight=700)
label(1145, 738, "CPU / wall time", weight=700, anchor="end")
label(1314, 738, "× real time", weight=700, anchor="end")
maximum = max(max(pair) for pair in long.values())
for i, (v, (title, detail, color)) in enumerate(variants.items()):
    y = 766 + i * 36
    if i % 2 == 0:
        rect(14, y - 18, 1312, 36, "#f1f5f8")
    label(24, y + 5, title + (" · " + detail if v in ("parallel", "before") else ""),
          color, 15, 650)
    wall, cpu = long[v]
    for x, value in [(245, wall), (632, cpu)]:
        rect(x, y - 5, 285 * value / maximum, 10, color)
        label(x + 356, y + 5, fmt(value), color, 15, 650, "end")
    label(1145, y + 5, fmt(cpu / wall, 2), anchor="end")
    label(1314, y + 5, fmt(1000 * seconds / wall), anchor="end")
label(24, 919, "CPU time includes all threads. The CPU to wall time ratio estimates "
               "the average number of cores used during encoding.", gray, 14)
svg.append("</svg>")
(here / "parallel.svg").write_text("\n".join(svg) + "\n", encoding="utf-8")
