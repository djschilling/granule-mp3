#!/usr/bin/env python3
# SPDX-License-Identifier: LGPL-2.0-or-later
"""Check ID3 fields, gapless decoding and wide WAV input with independent tools."""
import json
from pathlib import Path
from subprocess import check_output
from tempfile import TemporaryDirectory

cli = Path(__file__).resolve().parents[1] / "target/release/granule"
tags = {"title": "Bühne 🎧 " * 18 + "1", "artist": "Zoë", "album": "Live",
        "genre": "Speech", "track": "2/5", "date": "2026"}
flags = [part for key, value in tags.items()
         for part in ("--year" if key == "date" else "--" + key, value)]


def check(directory, hz, channels, kbps, count):
    # Encode the same recording as packed PCM and float WAV.
    audio = directory / "test.mp3"
    raw = b"".join(((i * 17017) % (1 << 24) - (1 << 23)).to_bytes(3, "little", signed=True)
                   for i in range(count * channels))
    args = ["-b", str(kbps), "--gapless", *flags]
    check_output([cli, "--raw", "--format", "s24le", "--rate", str(hz), "--channels",
                  str(channels), *args, "-", audio], input=raw)
    for codec in ("pcm_f32le", "pcm_s24le"):
        wav = directory / "test.wav"
        check_output(["ffmpeg", "-v", "error", "-y", "-f", "s24le", "-ar", str(hz),
                      "-ac", str(channels), "-i", "-", "-c:a", codec, wav], input=raw)
        if check_output([cli, "--serial", *args, wav, "-"]) != audio.read_bytes():
            raise ValueError(f"{codec} differs from packed PCM at {hz} Hz")
    fields = json.loads(check_output(["ffprobe", "-v", "error", "-show_entries", "format_tags",
                                     "-of", "json", audio]))["format"]["tags"]
    if not tags.items() <= fields.items():
        raise ValueError(f"Unexpected ID3 fields {fields}")
    output_rate = 44100 if hz < 48000 or hz % 44100 == 0 else 48000
    expected = (count * output_rate + hz - 1) // hz
    for cmd in (["ffmpeg", "-v", "error", "-xerror", "-i", audio, "-f", "s16le", "-"],
                ["mpg123", "-q", "-s", audio]):
        pcm = check_output(cmd)
        if len(pcm) != expected * 2 * channels or not any(pcm):
            raise ValueError(f"{cmd[0]} expected {expected} samples/channel at {hz} Hz")


with TemporaryDirectory() as tmp:
    for case in [(48000, 1, 32, 1152), (44100, 2, 96, 1153), (48000, 2, 64, 17051),
                 (88200, 1, 160, 35001), (96000, 2, 320, 48001), (46000, 2, 80, 46017)]:
        with TemporaryDirectory(dir=tmp) as path:
            check(Path(path), *case)
print("Six tagged recordings matched across input formats and decoded to the exact sample count.")
