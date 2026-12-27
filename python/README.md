# Granule for Python

Encode WAV files, NumPy arrays or live PCM with the same Rust MP3 encoder as the Granule CLI. No external executable is required. Granule is an independent Rust port of [FLAME](https://github.com/marcoarment/flame), based on [LAME](https://lame.sourceforge.io/), built with extensive AI assistance.

## Install

Use CPython 3.10 or later in a virtual environment. Install the base package for WAV and PCM, or include NumPy for arrays.

```sh
python -m pip install granule-mp3
python -m pip install "granule-mp3[numpy]"
```

The wheels target macOS, Linux with glibc 2.34 or later and Windows on x86-64 and ARM64. For a source build, install Rust 1.91 or later and a linker, then run `python -m pip install .` from the repository root.

## WAV and RF64

```python
import granule_mp3 as granule

granule.encode_wav(
    "episode.wav", "episode.mp3", bitrate=96, gapless=True,
    title="Episode 42", artist="Alex", album="Field Notes",
    cover="cover.jpg", episode_id="ep-42",
    chapters=[(0, "Opening"), (12500, "Interview")],
)
mp3 = granule.encode_wav("episode.wav", bitrate=128)
```

Omit the destination to get MP3 bytes. With a destination, both convenience functions write in blocks, return `None` and refuse to overwrite files. WAV input accepts mono or stereo 16-bit PCM, 24-bit PCM and 32-bit IEEE float, including RF64. Input rates start at 44,100 Hz. The encoder converts higher rates to 44,100 or 48,000 Hz as needed.

## NumPy

```python
import numpy as np
from granule_mp3 import encode

samples = np.zeros((48000, 2), dtype=np.int16)
mp3 = encode(samples, sample_rate=48000, bitrate=128, parallel=True)
```

Use shape `(frames,)` or `(frames, 1)` for mono and `(frames, 2)` for stereo, left first. Slices and non-native byte order work. Use signed `int16`, right-aligned signed **24-bit** samples in `int32`, or normalized `float32` or `float64`. Floats convert to single precision and must remain finite. The encoder clips them to ±1.

## Streaming PCM

```python
from granule_mp3 import Encoder

encoder = Encoder(48000, 2, bitrate=128)
with open("input.pcm", "rb") as source, open("output.mp3", "xb") as out:
    while block := source.read(16384):
        out.write(encoder.push(block, format="s16le"))
    out.write(encoder.finish())
```

Pass interleaved little-endian bytes as `s16le` (default), packed `s24le` or `f32le`. Each block must contain whole sample frames. Pass a NumPy array without a format to use its dtype. An invalid PCM block can be corrected and retried. The 48-frame lookahead may delay all audio until `finish()`. Always write that final block. A failed finish closes the stream. Discard partial output on failure.

## Options

- `bitrate` is the total CBR rate in kbit/s. Choose 32, 40, 48, 56, 64, 80, 96 (default), 112, 128 or 160. Stereo also accepts 192, 224, 256 and 320.
- `parallel=True` uses four threads including the caller. `False` uses one. The default `None` uses the CLI's short-clip heuristic for known lengths and four threads for unknown lengths. Encoding releases the GIL. Use a separate encoder per recording and submit blocks in order.
- `gapless=True` adds a delay and padding Info frame. The default is off. For streaming, gapless output and chapters require `samples_per_channel`, the exact input length per channel before resampling. The encoder checks any declared length.
- Optional UTF-8 strings are `title`, `artist`, `album`, `track`, `year` and `genre`. Use `podcast=True` or supply `feed_url`, `episode_id`, `description`, `category` or `keywords` for podcast tags. Use an ASCII HTTP(S) feed URL.
- `cover` accepts a path or JPEG/PNG bytes up to 16 MiB. `chapters` accepts up to 255 increasing `(start_ms, title)` pairs with integer milliseconds. Each ends at the next start or the recording's rounded-up duration. ID3 and gapless headers leave the underlying audio frames unchanged.

## Build and verify

Run these commands from the source root in a fresh virtual environment. The build creates a source archive and a native wheel for the current platform. Tests use the installed wheel and the release CLI.

```sh
python -m pip install "maturin>=1.12,<2" numpy mutagen
cargo build --release --locked --bin granule
maturin build --release --sdist --out target/py-dist
python -m pip install --no-index --find-links target/py-dist --only-binary=:all: --pre granule-mp3
python -m unittest discover -s python/tests -v
```

The Python adapter uses PyO3 in an independent Cargo workspace. The Rust encoder has no Python dependency. Granule is licensed under LGPL-2.0-or-later. See [license and attribution](https://github.com/djschilling/granule-mp3/blob/main/NOTICE.md) and the bundled license files.
