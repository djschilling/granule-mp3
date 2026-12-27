# SPDX-License-Identifier: LGPL-2.0-or-later
"""Granule's native Rust MP3 encoder for WAV, NumPy and streaming PCM."""

from __future__ import annotations

from importlib.metadata import version
from os import PathLike
from pathlib import Path
from typing import TYPE_CHECKING, Iterable

from . import _native

if TYPE_CHECKING:
    import numpy as np

__version__ = version("granule-mp3")
__all__ = ["Encoder", "encode", "encode_wav"]
_Path = str | PathLike[str]


def _header(rate, samples, *, title="", artist="", album="", track="", year="", genre="",
            podcast=False, feed_url="", episode_id="", description="", category="",
            keywords="", cover=None, chapters=()):
    if not isinstance(podcast, bool):
        raise TypeError("podcast must be a bool")
    fields = [feed_url, episode_id, description, category, keywords]
    if not all(isinstance(value, str) for value in fields):
        raise TypeError("podcast fields must be strings")
    if cover is not None and not isinstance(cover, bytes):
        with Path(cover).open("rb") as image:
            cover = image.read(_native.MAX_COVER_BYTES + 1)
    markers = list(chapters)
    intervals = []
    if markers:
        if samples is None:
            raise ValueError("chapters require samples_per_channel")
        end = (samples * 1000 + rate - 1) // rate
        if end > 0xffffffff:
            raise ValueError("recording exceeds the 32-bit chapter time limit")
        if markers[-1][0] >= end:
            raise ValueError("last chapter starts outside the recording")
        for i, (start, name) in enumerate(markers):
            if type(start) is not int or start < 0:
                raise ValueError("chapter starts must be nonnegative integer milliseconds")
            stop = markers[i + 1][0] if i + 1 < len(markers) else end
            intervals.append((start, stop, name))
    return _native.id3([title, artist, album, track, year, genre],
                       fields if podcast or any(fields) else None, cover, intervals)


def _channels(array):
    import numpy as np

    if not isinstance(array, np.ndarray) or np.ma.isMaskedArray(array):
        raise TypeError("expected a NumPy array")
    if array.ndim == 1:
        return 1
    if array.ndim == 2 and array.shape[1] in (1, 2):
        return array.shape[1]
    raise ValueError("expected shape (frames,), (frames, 1) or (frames, 2)")


def _array_bytes(array):
    # Explicit byte order and C traversal also handle sliced and transposed inputs.
    kind = array.dtype.kind
    width = array.dtype.itemsize
    if kind == "i" and width == 2:
        return array.astype("<i2", copy=False).tobytes(), "s16le"
    if kind == "i" and width == 4:
        if array.size and (array.min() < -8388608 or array.max() > 8388607):
            raise ValueError("int32 input must contain right-aligned signed 24-bit PCM")
        array = array.astype("f4") / 8388608.0
    elif kind != "f" or width not in (4, 8):
        raise TypeError("expected int16, int32 (24-bit), float32 or float64")
    return array.astype("<f4", copy=False).tobytes(), "f32le"


class Encoder:
    """A single PCM stream. Write every push result and the final finish result.

    Byte blocks use format='s16le', 's24le' or 'f32le'. NumPy blocks carry
    their own format. Use parallel=True for four threads, False for one or
    None for automatic selection. Supply samples_per_channel before resampling
    for gapless output or chapters. See the package guide for metadata fields.
    """

    def __init__(self, sample_rate: int, channels: int, *, bitrate: int = 96,
                 parallel: bool | None = None, samples_per_channel: int | None = None,
                 gapless: bool = False, **metadata):
        if type(sample_rate) is not int or not 44100 <= sample_rate <= 0xffffffff:
            raise ValueError("sample_rate must be an integer of at least 44100 Hz")
        if type(channels) is not int or channels not in (1, 2):
            raise ValueError("expected one or two channels")
        if samples_per_channel is not None and (
                type(samples_per_channel) is not int or samples_per_channel <= 0):
            raise ValueError("samples_per_channel must be a positive integer")
        if type(bitrate) is not int or not 0 < bitrate <= 320:
            raise ValueError("expected an integer MP3 bitrate in kbit/s")
        if parallel is not None and not isinstance(parallel, bool):
            raise TypeError("parallel must be True, False or None")
        header = _header(sample_rate, samples_per_channel, **metadata)
        self._channels = channels
        self._stream = _native.Stream(sample_rate, channels, bitrate, parallel,
                                      samples_per_channel, gapless, header)

    def push(self, pcm: bytes | bytearray | memoryview | np.ndarray,
             *, format: str | None = None) -> bytes:
        """Submit complete sample frames. Lookahead can delay the first bytes."""
        if isinstance(pcm, (bytes, bytearray, memoryview)):
            if isinstance(pcm, memoryview) and pcm.itemsize != 1:
                raise TypeError("expected a byte view or a NumPy array")
            return self._stream.push(bytes(pcm), "s16le" if format is None else format)
        if format is not None:
            raise TypeError("format is only used for byte blocks")
        if _channels(pcm) != self._channels:
            raise ValueError("NumPy channel count differs from the stream")
        return self._stream.push(*_array_bytes(pcm))

    def finish(self) -> bytes:
        """Drain pending audio and close the stream. Call exactly once."""
        return self._stream.finish()


def _write(blocks: Iterable[bytes], output: _Path | None) -> bytes | None:
    if output is None:
        return b"".join(blocks)
    path = Path(output)
    # Exclusive creation protects the input and existing destinations.
    file = path.open("xb")
    try:
        with file:
            for block in blocks:
                file.write(block)
    except BaseException:
        path.unlink(missing_ok=True)
        raise
    return None


def encode_wav(source: _Path, output: _Path | None = None, *, bitrate: int = 96,
               parallel: bool | None = None, gapless: bool = False, **metadata) -> bytes | None:
    """Encode WAV or RF64 in blocks. Return MP3 bytes or write a new file."""
    wav = _native.Wave(Path(source))
    rate, channels, samples = wav.info()
    encoder = Encoder(rate, channels, bitrate=bitrate, parallel=parallel,
                      samples_per_channel=samples, gapless=gapless, **metadata)

    def blocks():
        while (part := wav.read_into(encoder._stream)) is not None:
            yield part
        yield encoder.finish()

    return _write(blocks(), output)


def encode(pcm: np.ndarray, sample_rate: int, output: _Path | None = None, *,
           bitrate: int = 96, parallel: bool | None = None, gapless: bool = False,
           **metadata) -> bytes | None:
    """Encode a NumPy array with one row per sample frame. The channel axis comes last."""
    encoder = Encoder(sample_rate, _channels(pcm), bitrate=bitrate, parallel=parallel,
                      samples_per_channel=len(pcm), gapless=gapless, **metadata)

    def blocks():
        for offset in range(0, len(pcm), 16384):
            yield encoder.push(pcm[offset:offset + 16384])
        yield encoder.finish()

    return _write(blocks(), output)
