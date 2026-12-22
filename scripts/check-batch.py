#!/usr/bin/env python3
# SPDX-License-Identifier: LGPL-2.0-or-later
"""Read the CLI's JSON Lines with a real parser and compare FFmpeg RIFF/RF64 inputs."""
import json
from pathlib import Path
from subprocess import check_output, run
from tempfile import TemporaryDirectory

cli = Path(__file__).resolve().parents[1] / "target/release/granule"


def report(*args, data=None, success=True):
    result = run([cli, "--stats-json", *args], input=data, capture_output=True)
    assert (result.returncode == 0) == success, result.stderr
    records = [json.loads(line) for line in result.stderr.splitlines()]
    assert all(r["ok"] or r["error"] for r in records)
    return result.stdout, records


with TemporaryDirectory() as tmp:
    root = Path(tmp)
    # Exercise JSON control characters and UTF-8 paths on Unix.
    riff = root / 'a"b\\c\t\n音.wav'
    rf64 = root / 'second.rf64'
    missing = root / 'bad"\nfile.wav'
    out = root / 'mp3'
    pcm = b"".join(((i * 17017) % 65536 - 32768).to_bytes(2, "little", signed=True)
                   for i in range(96001 * 2))
    for path, layout in [(riff, "never"), (rf64, "always")]:
        check_output(["ffmpeg", "-v", "error", "-f", "s16le", "-ar", "96000", "-ac", "2",
                      "-i", "-", "-c:a", "pcm_s24le", "-rf64", layout, "-f", "wav", path], input=pcm)
    assert rf64.read_bytes()[:4] == b"RF64"
    common = ["--title", "Test", "--chapter", "0", "Intro", "--gapless", "-b", "128"]
    baseline = check_output([cli, *common, riff, "-"])
    piped, [single] = report(*common, "--serial", "-", "-", data=rf64.read_bytes())
    assert piped == baseline and single["mode"] == "serial" and single["ok"]
    assert single["input"] == single["output"] == "-"
    stdout, rows = report(*common, "--batch", out, riff, missing, rf64, success=False)
    assert not stdout and [r["ok"] for r in rows] == [True, False, True]
    assert [r["input"] for r in rows] == [str(riff), str(missing), str(rf64)]
    for row in rows[::2]:
        assert row["mode"] == "parallel"
        assert Path(row["output"]).read_bytes() == baseline
    for row in [single, *rows[::2]]:
        assert row["samples_per_channel"] == 96001 and row["duration_seconds"] == 96001 / 96000
        assert (row["input_hz"], row["output_hz"], row["channels"]) == (96000, 48000, 2)
        assert row["bitrate_kbps"] == 128 and row["output_bytes"] == len(baseline)
        assert row["elapsed_seconds"] > 0 and row["speed"] > 0
    # Jobs can differ by one input sample in a batch. Choose once per file,
    # including resampled RF64, and report the actual mode after overrides.
    paths = []
    for frames in (2400, 2401):
        path = root / f"{frames}.rf64"
        check_output(["ffmpeg", "-v", "error", "-f", "s16le", "-ar", "96000", "-ac", "2",
                      "-i", "-", "-rf64", "always", "-f", "wav", path], input=pcm[:frames * 4])
        paths.append(path)
    for flags, modes in [([], ["serial", "parallel"]), (["--parallel"], ["parallel"] * 2),
                         (["--serial"], ["serial"] * 2)]:
        stdout, rows = report(*common, *flags, "--batch", root / (flags or ["auto"])[0], *paths)
        assert not stdout and [r["mode"] for r in rows] == modes
        for r in rows:
            expected = check_output([cli, "--serial", *common, r["input"], "-"])
            assert Path(r["output"]).read_bytes() == expected
    stdout, [error] = report("--progress", "-", "-", success=False)
    assert not stdout and not error["ok"]
print("Verified JSON Lines, escaped paths, batch failures, RF64 pipes and byte-identical output.")
