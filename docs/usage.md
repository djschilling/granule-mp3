# Encoding audio

## Install the CLI

### Homebrew on macOS and Linux

Install from the [Granule tap](https://github.com/djschilling/homebrew-tap) and check the version.

```sh
brew install djschilling/tap/granule
granule --version
```

For 0.1.0 the tap downloads a checksum-verified binary on macOS (Apple Silicon and Intel) and Linux x86-64. Only Linux ARM64 needs the Rust build dependency. Run `brew upgrade djschilling/tap/granule` to update or `brew uninstall djschilling/tap/granule` to remove it.

### Cargo

With Rust 1.91 or later, run `cargo install granule-mp3 --locked` to install the `granule` command from [crates.io](https://crates.io/crates/granule-mp3).

### Prebuilt binaries

On Windows x64, use the ZIP while the [WinGet submission](https://github.com/microsoft/winget-pkgs/pull/510879) is under review.

To use a prebuilt binary, download the archive for your system and `SHA256SUMS` from the [GitHub release](https://github.com/djschilling/granule-mp3/releases/latest). The binaries are unsigned. Compare the SHA-256 hash of the archive with the entry for its exact filename before extracting it.

| Platform | Archive suffix | Checksum command |
|---|---|---|
| Linux x86-64 | `x86_64-unknown-linux-gnu.tar.gz` | `sha256sum FILE` |
| macOS Apple Silicon | `aarch64-apple-darwin.tar.gz` | `shasum -a 256 FILE` |
| macOS Intel | `x86_64-apple-darwin.tar.gz` | `shasum -a 256 FILE` |
| Windows x64 | `x86_64-pc-windows-msvc.zip` | `Get-FileHash FILE -Algorithm SHA256` in PowerShell |

Replace `FILE` with the downloaded filename. Extract the archive into an empty directory and run `./granule --version` there (`.\granule.exe --version` in PowerShell). Add that directory to your `PATH` to use `granule` from anywhere.

## Command line

```text
granule [--serial] [-b KBPS] INPUT OUTPUT
granule [--serial] [-b KBPS] --raw --rate HZ --channels N INPUT OUTPUT
```

Use `--` before filenames beginning with a dash.

- `-b` or `--bitrate` sets the total bitrate in kbit/s. The default is 96. Supported values are 32, 40, 48, 56, 64, 80, 96, 112, 128 and 160. Stereo also accepts 192, 224, 256 and 320.
- WAV input must be little-endian RIFF/WAVE with a PCM format tag of 1, 16 bits per sample and a known data size. The first `data` chunk after `fmt ` supplies the audio. Metadata is skipped. Use a converter for float, extensible WAV, RF64 or files with multiple audio streams.
- Raw input requires `--rate HZ` and `--channels 1` or `--channels 2`. Supply signed 16-bit little-endian samples. Stereo order is left, right, left, right.
- The CLI reads and writes in blocks. It reports errors on stderr and exits with a nonzero status. It refuses to overwrite files and attempts to remove a newly created file on failure. Discard any partial bytes already sent to a pipe. Shell redirection can itself overwrite a file.

The CLI and `Config::for_input(hz, channels, kbps)` accept input from 44,100 Hz upwards. They preserve 44.1 and 48 kHz. Multiples of 44.1 kHz such as 88.2 and 176.4 kHz go to 44.1 kHz. Rates between 44.1 and 48 kHz also go to 44.1 kHz. All remaining higher rates go to 48 kHz, including 96 and 192 kHz. The stream uses a Blackman-windowed sinc filter with 16 samples of lookahead per channel. Call `input_sample_rate()` for the input rate and `sample_rate()` for the MP3 rate. Use `Config::new` to require matching rates.

To convert another format or a lower sample rate, let FFmpeg send raw PCM to the encoder. This avoids having to know the WAV length before the pipe starts.

```sh
ffmpeg -v error -i interview.flac -ar 44100 -ac 2 -f s16le - |
  granule --raw --rate 44100 --channels 2 -b 128 - interview.mp3
```

## Streaming with Rust

Run `cargo add granule-mp3` in your Rust project. The [library](https://docs.rs/granule-mp3/latest/granule_mp3/) accepts signed 16-bit PCM samples in memory.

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

Each frame represents 1,152 samples per channel at the MP3 rate. The 48-frame lookahead spans 55,296 samples per channel. Parallel mode buffers up to four additional frames, about 105 ms at 44.1 kHz or 96 ms at 48 kHz. Analysis and the bit reservoir can delay physical output further. The encoder pads the last partial frame and emits one delay frame. Players may expose leading or trailing padding.

Use `granule_mp3::inspect(config, &mp3)` on a complete tag-free recording to check boundaries, headers and reservoir offsets. For an audio check, decode with an independent tool such as FFmpeg or mpg123.

## Run the examples from source

Extract `granule-0.1.0-source.tar.gz` from [the 0.1.0 release](https://github.com/djschilling/granule-mp3/releases/tag/v0.1.0). Run these commands from the directory containing `Cargo.toml` with your own input files. The streaming example expects 48 kHz mono PCM in signed 16-bit little-endian format.

```sh
cargo run --release --locked --example encode_wav -- episode.wav > episode.mp3
cargo run --release --locked --example streaming < voice.pcm > voice.mp3
```

To try the CLI from the same directory without installing it, use `cargo run --release --locked --` in place of `granule`.
