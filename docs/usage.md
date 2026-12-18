# Encoding audio

## Command line

```text
granule [--serial] [-b KBPS] INPUT OUTPUT
granule [--serial] [-b KBPS] --raw --rate HZ --channels N INPUT OUTPUT
```

Use `cargo run --release --locked --` in place of `granule` to try the CLI without installing it. Use `--` before filenames beginning with a dash.

- `-b` or `--bitrate` sets the total bitrate in kbit/s. The default is 96. Supported values are 32, 40, 48, 56, 64, 80, 96, 112, 128 and 160. Stereo also accepts 192, 224, 256 and 320.
- WAV input must be little-endian RIFF/WAVE with a PCM format tag of 1, 16 bits per sample and a known data size. The first `data` chunk after `fmt ` supplies the audio. Metadata is skipped. Use a converter for float, extensible WAV, RF64 or files with multiple audio streams.
- Raw input requires `--rate 44100` or `--rate 48000` and `--channels 1` or `--channels 2`. Supply signed 16-bit little-endian samples. Stereo order is left, right, left, right.
- The CLI reads and writes in blocks. It reports errors on stderr and exits with a nonzero status. It refuses to overwrite files and attempts to remove a newly created file on failure. Discard any partial bytes already sent to a pipe. Shell redirection can itself overwrite a file.

To convert another format or sample rate, let FFmpeg send raw PCM to the encoder. This avoids having to know the WAV length before the pipe starts.

```sh
ffmpeg -v error -i interview.flac -ar 44100 -ac 2 -f s16le - |
  granule --raw --rate 44100 --channels 2 -b 128 - interview.mp3
```

## Streaming with Rust

`Encoder::new` is convenient for small clips or when running many encoders concurrently. `Encoder::parallel` starts three background threads. It can fail at startup if the OS cannot create them. Small calls to `push` can use either mode. The thread startup cost is paid once per recording.

```rust
use granule_mp3::{Channels, Config, Encoder};
use std::io::Write;

fn record(blocks: impl IntoIterator<Item = Vec<i16>>, mut out: impl Write)
    -> Result<(), Box<dyn std::error::Error>>
{
    let mut enc = Encoder::new(Config::new(48_000, Channels::Mono, 64)?);
    let mut buffer = Vec::new();
    for samples in blocks {
        enc.push(&samples, &mut buffer)?;
        out.write_all(&buffer)?;
        buffer.clear();
    }
    enc.finish(&mut buffer)?;
    out.write_all(&buffer)?;
    out.flush()?;
    Ok(())
}
```

The public API includes `Config`, `Channels`, `Encoder`, `ParallelEncoder`, `inspect` and their error and result types. `SAMPLES_PER_FRAME` counts samples per channel and `DEFAULT_LOOKAHEAD` counts future frames. The default build keeps individual encoder stages private.

Both methods append complete MP3 frames. The first calls can produce zero bytes. Keep any unmatched stereo sample for the next input block. `EncodeError::IncompletePair` rejects the entire block without consuming it. After other encoding errors discard the stream. `finish` consumes the encoder, drains worker threads and flushes the reservoir.

Each frame represents 1,152 samples per channel. The 48-frame lookahead spans 55,296 samples per channel. Parallel mode buffers up to four additional frames, about 105 ms at 44.1 kHz or 96 ms at 48 kHz. Analysis and the bit reservoir can delay physical output further. The encoder pads the last partial frame and emits one delay frame. Players may expose leading or trailing padding.

Use `granule_mp3::inspect(config, &mp3)` on a complete tag-free recording to check boundaries, headers and reservoir offsets. For an audio check, decode with an independent tool such as FFmpeg or mpg123.
