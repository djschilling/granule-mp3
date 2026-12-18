# SPDX-License-Identifier: LGPL-2.0-or-later
"""Compare both runnable examples to the CLI on a deterministic recording."""
from io import BytesIO
from pathlib import Path
from struct import pack
from subprocess import check_output, run
from tempfile import TemporaryDirectory
import wave

release = Path(__file__).resolve().parents[1] / "target/release"
examples = release / "examples"
cli = release / "granule"


def samples(count):
    return b"".join(pack("<h", (i * 997) % 65536 - 32768) for i in range(count))


mono = samples(72001)
raw = check_output([cli, "--raw", "--rate", "48000", "--channels", "1",
                    "-b", "64", "-", "-"], input=mono)
if not raw or check_output([examples / "streaming"], input=mono) != raw:
    raise ValueError("streaming example differs from the CLI")
if run([examples / "streaming"], input=b"x", capture_output=True).returncode == 0:
    raise ValueError("streaming example accepted a partial sample")

with TemporaryDirectory() as tmp:
    path = Path(tmp) / "stereo.wav"
    buf = BytesIO()
    with wave.open(buf, "wb") as wav:
        wav.setparams((2, 2, 96000, 0, "NONE", "NONE"))
        wav.writeframes(samples(2 * 144001))
    path.write_bytes(buf.getvalue())
    expected = check_output([cli, path, "-"])
    if not expected or check_output([examples / "encode_wav", path]) != expected:
        raise ValueError("WAV example differs from the CLI")
    path.write_bytes(buf.getvalue()[:-1])
    if run([examples / "encode_wav", path], capture_output=True).returncode == 0:
        raise ValueError("WAV example accepted truncated audio")
print("Both examples match the CLI and reject incomplete input.")
