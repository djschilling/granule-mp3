# SPDX-License-Identifier: LGPL-2.0-or-later
"""Generate the comparison chart from the archived CSVs with Python 3."""
import csv
from html import escape
from pathlib import Path
from statistics import median

here = Path(__file__).parent
names = {"anna": "Anna (TTS)", "speech": "Speech", "mix": "Mix",
         "guitar": "Guitar", "steely": "Music", "castanets": "Castanets"}


def rows(name):
    with (here/name).open() as data:
        return list(csv.DictReader(data))


def fmt(x, digits):
    return f"{float(x):.{digits}f}"


data = rows("performance.csv")
before = rows("pre-single/performance.csv")
quality = rows("quality.csv")
repeat = rows("single-repeat.csv")
height = 180 + 40*len(data)
navy, gray, rust, c = "#162e44", "#41596b", "#bb461e", "#006e75"
svg = [f'<svg xmlns="http://www.w3.org/2000/svg" width="1340" height="{height}" '
       f'viewBox="0 0 1340 {height}" font-family="system-ui,sans-serif" '
       'style="font-variant-numeric:tabular-nums">',
       '<title>Native Rust and FLAME C encoders</title>',
       '<rect width="100%" height="100%" rx="14" fill="#ffffff"/>']


def label(x, y, value, color=navy, size=14, weight=450, anchor="start"):
    svg.append(f'<text x="{x}" y="{y}" text-anchor="{anchor}" font-weight="{weight}" '
               f'font-size="{size}" fill="{color}">{escape(value)}</text>')


def bar(x, y, length, color):
    svg.append(f'<rect x="{x}" y="{y}" width="{length:.2f}" height="6" rx="3" fill="{color}"/>')


label(24, 35, "MP3 encoding on Apple M5 Pro", size=24, weight=690)
label(24, 62, "13 CBR tests  ·  44.1 and 48 kHz  ·  Medians of 8 timings, 16 control runs and 3 RSS measurements per case", gray)
for x, key, color in [(864, "Rust (1 thread)", rust), (1090, "C (1 thread)", c)]:
    bar(x, 24, 24, color)
    label(x+30, 33, key, color, 16, 700)
for x, title, detail in [(24, "Clip", "Mono or stereo"), (165, "Bitrate", "kbit/s"),
                         (246, "Speed", "× real time  ↑"), (574, "Peak RSS", "MiB  ↓"),
                         (866, "ViSQOL Audio", "MOS-LQO  ↑"),
                         (1044, "Rust vs. baseline", "Wall time")]:
    label(x, 96, title, size=16, weight=680)
    label(x, 115, detail, gray, 13)
label(1132, 115, "Control", gray, 13)
label(1232, 115, "Peak RSS", gray, 13)
for i, (p, q, old) in enumerate(zip(data, quality, before, strict=True)):
    assert all(p[k] == q[k] == old[k] for k in ("clip", "hz", "channels", "kbps"))
    assert all(p[k] == old[k] for k in ("pcm_sha256", "rust_sha256", "c_sha256"))
    y = 145 + i*40
    if i % 2 == 0:
        svg.append(f'<rect x="14" y="{y-20}" width="1312" height="40" rx="5" fill="#f1f5f8"/>')
    label(24, y+5, names[p["clip"]])
    label(210, y+5, p["kbps"], anchor="end")
    control = {}
    for encoder in ("Rust", "Rust-before"):
        times = [int(r["value"]) for r in repeat if r["trial"] != "0" and r["encoder"] == encoder
                 and all(r[k] == p[k] for k in ("clip", "hz", "channels", "kbps"))]
        assert len(times) == 16
        control[encoder] = median(times)
    for end, ratio in [(1110, float(p["rust_ms"]) / float(p["rust_before_ms"])),
                       (1206, control["Rust"] / control["Rust-before"]),
                       (1310, float(p["rust_mib"]) / float(p["rust_before_mib"]))]:
        change = 100 * (ratio - 1)
        label(end, y+5, ("+" if change > 0 else "")+fmt(change, 1)+"%", rust, 14, 650, "end")
    for j, (key, color) in enumerate([("rust", rust), ("c", c)]):
        for x, field, width, end in [(246, "x", 163, 478), (574, "mib", 129, 761)]:
            v = p[key+"_"+field]
            maximum = max(float(r[s+"_"+field]) for r in data for s in ("rust", "c"))
            bar(x, y-8+j*10, width*float(v)/maximum, color)
            label(end+j*63, y+5, fmt(v, 1), color, 14, 600, "end")
        label(927+j*92, y+5, fmt(q[key+"_mos"], 3), color, 14, 600, "end")
label(24, height-19, "Speech and Anna are mono. All other clips are stereo. ViSQOL estimates audio quality on a scale of 1 to 5.", gray, 13)
svg.append("</svg>")
(here/"comparison.svg").write_text("\n".join(svg)+"\n")
