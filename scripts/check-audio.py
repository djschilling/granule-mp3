#!/usr/bin/env python3
# SPDX-License-Identifier: LGPL-2.0-or-later
"""Exercise the streaming example and two independent decoders on Unix."""
from array import array
import argparse
from math import log10, sin, tau
from pathlib import Path
from resource import RUSAGE_CHILDREN, getrusage
from subprocess import run
import sys

rate = 44100
parser = argparse.ArgumentParser(description=__doc__)
parser.add_argument("--native", action="store_true", help="Test native encoding for all 48 profiles.")
parser.add_argument("--baseline", type=Path, metavar="PROGRAM",
                    help="Compare MP3 bytes against a previous streaming executable.")
parser.add_argument("--serial", action="store_true", help="Run the native encoder on one thread.")
args = parser.parse_args()
if args.serial and not args.native:
    parser.error("--serial requires --native")
name = "native" if args.native else "encode"
encoder = Path(__file__).resolve().parents[1] / "target/release/examples" / name
# No Info tag: 576 samples of encoder delay + 529 of decoder delay.
delay = 576 + 529
pcm = array("h", (round(12000 * sin(tau * hz * i / rate))
                  for i in range(3 * rate) for hz in (440, 733)))


def encode(samples, hz, channels, kbps):
    if sys.byteorder != "little":
        samples = samples[:]
        samples.byteswap()
    profile = [str(hz), str(channels), str(kbps)]
    if args.serial:
        profile.append("--serial")
    pcm_bytes = samples.tobytes()
    result = run([encoder, *profile], input=pcm_bytes, stdout=-1, check=True).stdout
    if args.baseline:
        old = run([args.baseline.resolve(), *profile], input=pcm_bytes, stdout=-1, check=True)
        if result != old.stdout:
            raise ValueError(f"MP3 bytes changed at {hz} Hz, {channels} ch, {kbps} kbps")
    return result


def decode(data):
    for cmd in (["ffmpeg", "-v", "error", "-xerror", "-i", "-", "-f", "s16le", "-"],
                ["mpg123", "-q", "-s", "-"]):
        raw = run(cmd, input=data, stdout=-1, check=True).stdout
        samples = array("h", raw)
        if cmd[0] == "ffmpeg" and sys.byteorder != "little":
            samples.byteswap()
        yield cmd[0], samples


mp3 = encode(pcm, rate, 2, 96)
if not args.baseline:
    rss = getrusage(RUSAGE_CHILDREN).ru_maxrss
    print(f"{name} peak RSS: {rss / (1024**2 if sys.platform == 'darwin' else 1024):.1f} MiB")
for decoder, decoded in decode(mp3):
    if not len(pcm) + 2 * delay <= len(decoded) < len(pcm) + 2 * 3 * 1152:
        raise ValueError(f"{decoder} decoded an unexpected number of samples")
    for ch in range(2):
        original = pcm[ch::2]
        actual = decoded[delay * 2 + ch:delay * 2 + len(pcm):2]
        error = sum((x - y) ** 2 for x, y in zip(original, actual, strict=True))
        snr = 10 * log10(sum(x * x for x in original) / max(1, error))
        print(f"{decoder} channel {ch + 1} tone SNR: {snr:.1f} dB")
        if snr < 15:
            raise ValueError("Check channel order, alignment and waveform distortion")

if name == "native":
    # Silence, an attack, separate tones and an incomplete final frame.
    profiles = 0
    # Exercise a full lookahead queue when comparing two implementations.
    frames = 60 if args.baseline else 11
    for hz in (44100, 48000):
        for channels in (1, 2):
            samples = array("h", [0]) * (1152 * channels)
            samples.extend([32767] * channels)
            samples.extend(round(15000 * sin(tau * tone * i / hz))
                           for i in range(1153, frames * 1152 + 57)
                           for tone in (440, 770)[:channels])
            for kbps in (32, 40, 48, 56, 64, 80, 96, 112, 128, 160, 192, 224, 256, 320):
                if channels == 1 and kbps > 160:
                    continue
                profile = (hz, channels, kbps)
                for decoder, decoded in decode(encode(samples, *profile)):
                    if len(decoded) != (frames + 2) * 1152 * channels or not any(decoded):
                        raise ValueError(f"{decoder} invalid output for {profile}")
                profiles += 1
    print(f"{profiles} native CBR profiles decoded with FFmpeg and mpg123")
if args.baseline:
    print(f"All MP3 outputs match {args.baseline}")
