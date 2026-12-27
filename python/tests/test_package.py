# SPDX-License-Identifier: LGPL-2.0-or-later
"""Run against the installed wheel and the release-mode Rust CLI."""
import base64
import io
import os
from pathlib import Path
import struct
import subprocess
import tempfile
import unittest
import wave
from concurrent.futures import ThreadPoolExecutor

import granule_mp3 as granule

try:
    import numpy as np
except ImportError:
    np = None

try:
    from mutagen.id3 import ID3
except ImportError:
    ID3 = None

ROOT = Path(__file__).resolve().parents[2]
CLI = os.environ.get("GRANULE_CLI", ROOT / "target/release/granule")
PCM = bytes(range(256)) * 1200
PNG = base64.b64decode("iVBORw0KGgoAAAANSUhEUgAAAAEAAAABCAQAAAC1HAwCAAAAC0lEQVR42mNk"
                       "+A8AAQUBAScY42YAAAAASUVORK5CYII=")


def reference(path, *options):
    return subprocess.check_output([CLI, "--serial", *options, path, "-"], timeout=30)


class PackageTests(unittest.TestCase):
    def setUp(self):
        tmp = tempfile.TemporaryDirectory()
        self.addCleanup(tmp.cleanup)
        self.root = Path(tmp.name)
        self.wav = self.root / "Übung.wav"
        self.output = self.root / "result.mp3"

    def write(self, data=PCM, rate=48000, channels=2, width=2):
        with wave.open(str(self.wav), "wb") as file:
            file.setparams((channels, width, rate, 0, "NONE", "NONE"))
            file.writeframes(data)

    def test_profiles(self):
        for rate in (44100, 48000):
            for channels in (1, 2):
                block = PCM[:(1152 * 64 + 1) * 2 * channels]
                self.write(block, rate, channels)
                for bitrate in (32, 40, 48, 56, 64, 80, 96, 112, 128, 160, 192, 224, 256, 320):
                    if channels == 1 and bitrate > 160:
                        continue
                    with self.subTest(hz=rate, channels=channels, kbps=bitrate):
                        expected = reference(self.wav, "-b", str(bitrate))
                        self.assertTrue(expected)
                        for parallel in (True, False):
                            actual = granule.encode_wav(self.wav, bitrate=bitrate, parallel=parallel)
                            self.assertTrue(expected == actual)
                            stream = granule.Encoder(rate, channels, bitrate=bitrate, parallel=parallel)
                            size = 2 * channels * 1013
                            parts = [stream.push(block[i:i + size]) for i in range(0, len(block), size)]
                            self.assertFalse(parts[0])
                            self.assertTrue(any(parts))
                            self.assertTrue(expected == b"".join(parts) + stream.finish())
                        if np is not None:
                            pcm = np.frombuffer(block, "<i2").reshape(-1, channels)
                            self.assertTrue(expected == granule.encode(pcm, rate, bitrate=bitrate))

    def test_files_and_cleanup(self):
        self.write(PCM[:400])
        for parallel in (True, False):
            stream = granule.Encoder(48000, 2, parallel=parallel)
            self.assertEqual(stream.push(PCM[:400]), b"")
            self.assertEqual(stream.finish(), reference(self.wav))
        self.assertIsNone(granule.encode_wav(str(self.wav), self.output))
        self.assertEqual(self.output.read_bytes(), reference(self.wav))
        with self.assertRaises(FileExistsError):
            granule.encode_wav(self.wav, self.output)
        with self.assertRaises(FileExistsError):
            granule.encode_wav(self.wav, self.wav)
        self.output.unlink()
        self.wav.write_bytes(self.wav.read_bytes()[:-1])
        with self.assertRaises(ValueError):
            granule.encode_wav(self.wav, self.output)
        self.assertFalse(self.output.exists())
        with self.assertRaises(FileNotFoundError):
            granule.encode_wav(self.output)
        self.wav.write_bytes(b"not audio")
        with self.assertRaises(ValueError):
            granule.encode_wav(self.wav)

    def test_rf64_float_and_stream(self):
        data = struct.pack("<ff", -0.5, 0.00000095) * 95001
        fmt = struct.pack("<HHIIHH", 3, 2, 96000, 768000, 8, 32)
        sizes = struct.pack("<QQQI", len(data) + 72, len(data), len(data) // 8, 0)
        self.wav.write_bytes(b"RF64\xff\xff\xff\xffWAVEds64\x1c\0\0\0" + sizes +
                             b"fmt \x10\0\0\0" + fmt + b"data\xff\xff\xff\xff" + data)
        expected = reference(self.wav, "--gapless")
        self.assertEqual(expected, granule.encode_wav(self.wav, gapless=True))
        stream = granule.Encoder(96000, 2, gapless=True, samples_per_channel=95001)
        self.assertEqual(expected, stream.push(data, format="f32le") + stream.finish())

    def test_invalid_blocks_and_lengths(self):
        for options in (dict(gapless=True), dict(chapters=[(0, "Intro")]), dict(bitrate=320),
                        dict(feed_url="file://bad"), dict(cover=b"bad"), dict(title="\0"),
                        dict(samples_per_channel=48, chapters=[(1, "Late")]),
                        dict(samples_per_channel=120, chapters=[(0, "First"), (0, "Second")])):
            with self.assertRaises(ValueError):
                granule.Encoder(48000, 1, **options)
        with self.assertRaises(ValueError):
            granule.Encoder(32000, 1)
        with self.assertRaises(ValueError):
            granule.Encoder(48000, 3)
        stream = granule.Encoder(48000, 2, samples_per_channel=2)
        for block, fmt in ((b"x", "s16le"), (b"xx", "s16le"), (bytes(12), "s16le"),
                           (struct.pack("<ff", 0., float("nan")), "f32le"), (b"", "unknown")):
            with self.assertRaises(ValueError):
                stream.push(block, format=fmt)
        self.write(PCM[:8])
        self.assertEqual(stream.push(memoryview(PCM[:8])) + stream.finish(), reference(self.wav))
        with self.assertRaises(RuntimeError):
            stream.finish()
        with self.assertRaises(RuntimeError):
            stream.push(PCM)
        stream = granule.Encoder(48000, 1, samples_per_channel=10)
        stream.push(b"xx")
        with self.assertRaises(ValueError):
            stream.finish()
        with self.assertRaises(ValueError):
            granule.Encoder(48000, 1).finish()

    def test_independent_parallel_streams(self):
        self.write()
        expected = reference(self.wav)
        with ThreadPoolExecutor(3) as pool:
            outputs = list(pool.map(granule.encode_wav, [self.wav] * 6))
        self.assertEqual(outputs, [expected] * 6)

    def test_metadata(self):
        data = PCM[:96001 * 2]
        self.write(data, 96000, 1)
        cover = self.root / "art.png"
        cover.write_bytes(PNG)
        fields = dict(title="Episode 🎧", artist="Zoë", album="Show", track="4/5", year="2026",
                      genre="Speech", feed_url="https://example.org/rss", episode_id="ep4",
                      description="About", category="Arts", keywords="one,two")
        args = [arg for key, value in fields.items() for arg in ("--" + key.replace("_", "-"), value)]
        expected = reference(self.wav, *args, "--gapless", "--cover", cover,
                             "--chapter", "0", "Intro", "--chapter", "0.503", "End")
        options = dict(**fields, gapless=True, chapters=[(0, "Intro"), (503, "End")])
        self.assertEqual(expected, granule.encode_wav(self.wav, cover=cover, **options))
        enc = granule.Encoder(96000, 1, samples_per_channel=96001, cover=PNG, **options)
        self.assertEqual(expected, enc.push(data[:100]) + enc.push(data[100:]) + enc.finish())
        self.assertTrue(expected.endswith(reference(self.wav)))
        if np is not None:
            self.assertEqual(expected, granule.encode(np.frombuffer(data, "<i2"), 96000,
                                                      cover=PNG, **options))
        if ID3 is not None:
            tags = ID3(io.BytesIO(expected))
            self.assertEqual(str(tags["TIT2"]), fields["title"])
            self.assertEqual(tags.getall("APIC")[0].data, PNG)
            self.assertIn("PCST", tags)
            self.assertEqual(tags["CHAP:ch0"].end_time, 503)
            self.assertEqual(tags["CHAP:ch1"].end_time, 1001)
            self.assertEqual(tags["WFED"].url, fields["feed_url"])

    @unittest.skipIf(np is None, "optional NumPy support")
    def test_arrays(self):
        pcm = np.frombuffer(PCM, "<i2").reshape(-1, 2)[::2, ::-1]
        self.write(pcm.tobytes(), 46000)
        expected = reference(self.wav)
        for data in (pcm, pcm.astype(">i2"), np.asfortranarray(pcm),
                     pcm.astype("f4") / 32768, pcm.astype(">f8") / 32768):
            self.assertEqual(expected, granule.encode(data, 46000))
            enc = granule.Encoder(46000, 2)
            self.assertEqual(expected, enc.push(data[:3]) + enc.push(data[3:]) + enc.finish())
        granule.encode(pcm, 46000, self.output)
        self.assertEqual(expected, self.output.read_bytes())
        self.write(PCM, 88200, 1, 3)
        samples = np.frombuffer(PCM, "u1").reshape(-1, 3).astype("i4")
        pcm24 = (samples[:, 0] | samples[:, 1] << 8 | samples[:, 2] << 16) << 8 >> 8
        enc = granule.Encoder(88200, 1)
        self.assertEqual(reference(self.wav), enc.push(PCM, format="s24le") + enc.finish())
        self.assertEqual(reference(self.wav), granule.encode(pcm24, 88200))

    @unittest.skipIf(np is None, "optional NumPy support")
    def test_bad_arrays(self):
        for data in (np.zeros((2, 20)), np.zeros((3, 3)), np.zeros(2, dtype="u2"),
                     np.array([np.inf]), np.array([8388608], dtype="i4"), np.empty(0)):
            with self.assertRaises((ValueError, TypeError)):
                granule.encode(data, 48000)
        with self.assertRaises(ValueError):
            granule.Encoder(48000, 2).push(np.zeros(4))
