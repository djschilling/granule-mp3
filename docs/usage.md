# Encoding audio

This guide covers Granule 0.5.1 and clearly marked development features. See the guides for [0.4.2](https://github.com/djschilling/granule-mp3/blob/v0.4.2/docs/usage.md), [0.3.0](https://github.com/djschilling/granule-mp3/blob/v0.3.0/docs/usage.md) and [0.1.0](https://github.com/djschilling/granule-mp3/blob/v0.1.0/docs/usage.md) for earlier releases.

The [browser demo](browser.md) offers a local alternative for WAV input with bitrate selection and gapless playback.

## Install the CLI

### Homebrew on macOS and Linux

Install from the [Granule tap](https://github.com/djschilling/homebrew-tap) and check the version.

```sh
brew install djschilling/tap/granule
granule --version
```

The tap verifies and installs a prebuilt binary on macOS and Linux (ARM64 and x86-64). Run `brew upgrade djschilling/tap/granule` to update or `brew uninstall djschilling/tap/granule` to remove it.

### Cargo

With Rust 1.91 or later, run `cargo install granule-mp3 --locked` to install the `granule` command from [crates.io](https://crates.io/crates/granule-mp3).

### Prebuilt binaries

The Windows release binaries link the MSVC runtime statically. They do not require a separate Visual C++ Redistributable installation. On x64 or ARM64, use the ZIP while the [WinGet submission](https://github.com/microsoft/winget-pkgs/pull/510879) is under review.

To use a prebuilt binary, download the archive for your system and `SHA256SUMS` from the [GitHub release](https://github.com/djschilling/granule-mp3/releases/latest). The binaries are unsigned. Compare the SHA-256 hash of the archive with the entry for its exact filename before extracting it.

| Platform | Archive suffix | Checksum command |
|---|---|---|
| Linux ARM64 | `aarch64-unknown-linux-gnu.tar.gz` | `sha256sum FILE` |
| Linux x86-64 | `x86_64-unknown-linux-gnu.tar.gz` | `sha256sum FILE` |
| macOS Apple Silicon | `aarch64-apple-darwin.tar.gz` | `shasum -a 256 FILE` |
| macOS Intel | `x86_64-apple-darwin.tar.gz` | `shasum -a 256 FILE` |
| Windows ARM64 | `aarch64-pc-windows-msvc.zip` | `Get-FileHash FILE -Algorithm SHA256` in PowerShell |
| Windows x64 | `x86_64-pc-windows-msvc.zip` | `Get-FileHash FILE -Algorithm SHA256` in PowerShell |

Replace `FILE` with the downloaded filename. Extract the archive into an empty directory and run `./granule --version` there (`.\granule.exe --version` in PowerShell). Add that directory to your `PATH` to use `granule` from anywhere.

## Command line

Running `granule` without arguments prints the same help as `granule --help` and exits with code 0. Incomplete commands such as `granule input.wav` still fail.

```text
granule [OPTIONS] INPUT OUTPUT
granule [OPTIONS] --batch DIR INPUT...
granule [OPTIONS] --raw --rate HZ --channels N [--format FORMAT] INPUT OUTPUT
```

Use `--` before filenames beginning with a dash.

- `-b` or `--bitrate` sets the total bitrate in kbit/s. The default is 96. Supported values are 32, 40, 48, 56, 64, 80, 96, 112, 128 and 160. Stereo also accepts 192, 224, 256 and 320.
- WAV input supports little-endian RIFF/WAVE with signed 16-bit or 24-bit PCM, or 32-bit IEEE float. WAVE_FORMAT_EXTENSIBLE can also carry 24 significant bits left-aligned in 32 bits. The first `data` chunk after `fmt ` must have a known size. Other metadata is skipped. Convert multichannel audio to mono or stereo first. RF64 support starts in 0.5.0.
- Raw input requires `--rate HZ` and `--channels 1` or `--channels 2`. Select `--format s16le` (default), `s24le` (three bytes per sample) or `f32le`. Stereo order is left, right, left, right.
- Float samples are normalized to ±1. Finite values outside that range are clipped. NaNs and infinities are errors. The encoder converts high-precision inputs directly to floating point for analysis, preserving values between 16-bit steps.
- `--progress` reports elapsed audio time and the percentage when the input length is known. `--stats` prints the input sample count, duration, input and output rates, channel count, bitrate, output size including metadata, encoding time and speed. Both use stderr, leaving stdout available for audio.
- The CLI reads and writes in blocks. It reports errors on stderr and exits with a nonzero status. It refuses to overwrite files and attempts to remove a newly created file on failure. Discard any partial bytes already sent to a pipe. Shell redirection can itself overwrite a file.

The CLI and `Config::for_input(hz, channels, kbps)` accept input from 44,100 Hz upwards. They preserve 44.1 and 48 kHz. Multiples of 44.1 kHz such as 88.2 and 176.4 kHz go to 44.1 kHz. Rates between 44.1 and 48 kHz also go to 44.1 kHz. All remaining higher rates go to 48 kHz, including 96 and 192 kHz. The stream uses a Blackman-windowed sinc filter with 16 samples of lookahead per channel. Call `input_sample_rate()` for the input rate and `sample_rate()` for the MP3 rate. Use `Config::new` to require matching rates.

To convert another format or a lower sample rate, let FFmpeg send raw PCM to the encoder. This avoids having to know the WAV length before the pipe starts.

```sh
ffmpeg -v error -i interview.flac -ar 44100 -ac 2 -f s16le - |
  granule --raw --rate 44100 --channels 2 -b 128 - interview.mp3
```

### Batch encoding and RF64

Pass a destination directory followed by input paths. To encode a whole folder, use a shell that expands wildcards.

```sh
granule --batch mp3 --gapless -b 96 interviews/*.wav
granule --stats-json --batch out one.wav two.rf64 2> results.jsonl
granule --stats-json episode.wav - > episode.mp3 2> result.json
```

Granule creates the directory if needed. Each input gets its own encoder and an MP3 named after the input stem. By default files run one at a time in argument order. Options and tags apply to every recording. For a raw batch, all files must share the same PCM layout. Batch mode requires file paths and rejects `-`.

Duplicate destination paths in one command are rejected before encoding. Existing files are never overwritten. A failed job leaves successful outputs in place and the next job still runs. Any error makes the command exit with a nonzero status.

**Concurrent files (unreleased, planned for 0.6.0).** When building from this checkout, add `--jobs` to a batch command.

```sh
granule --batch mp3 --jobs auto interviews/*.wav
granule --batch out --jobs 4 --serial --stats-json clips/*.wav 2> results.jsonl
```

- `--jobs 1` preserves the default. A positive integer sets an upper limit on concurrent files, capped by the available CPUs and the number of inputs. Use fewer jobs to limit memory and disk traffic.
- `--jobs auto` favors one thread per file when many inputs share the CPU. If four threads fit per file, longer inputs can use the parallel encoder. When a large input would dominate a batch, Granule estimates work from file sizes, schedules larger files first and reserves four threads per active file. File size is only a hint, especially across different PCM formats.
- `--serial` and `--parallel` select the encoder **per file**. With `--parallel --jobs auto`, Granule runs at most one file per four available CPUs, with a minimum of one file. An explicit `--jobs N --parallel` can start up to `4 × N` threads even if fewer CPUs are available.
- Concurrent files can finish in any order. Progress lines include filenames. Statistics and errors stay in argument order, so a slow early file can delay later reports. Elapsed time in each record measures that file, excluding time spent waiting for a worker.

**Thread selection.** With one job the CLI chooses once per recording. It avoids starting workers for mono inputs up to 50 ms and stereo inputs up to 25 ms. Longer recordings use four threads. WAV and RF64 pipes carry a length in the header. Raw pipes of unknown length start in parallel immediately. Use `--serial` or `--parallel` to override the choice. Both statistics formats report the actual mode. The cutoffs are [measured heuristics](https://github.com/djschilling/granule-mp3/blob/main/benchmarks/v0.5.0/README.md#short-recordings) and can vary in effectiveness by CPU and content.

**JSON statistics.** `--stats-json` writes one UTF-8 JSON object per input on stderr, in order. Use it separately from `--stats` and `--progress`. Each result includes `input`, `output` and `ok`. Failed jobs include an `error` message. Command-level errors can omit both paths. Paths that cannot be represented in UTF-8 use replacement characters.

| Successful result | Meaning |
|---|---|
| `mode` | `serial` or `parallel` |
| `samples_per_channel`, `duration_seconds` | Source sample count per channel and duration |
| `input_hz`, `output_hz`, `channels`, `bitrate_kbps` | Input and MP3 sample rates, channel count and total CBR bitrate |
| `output_bytes` | Complete MP3 size including ID3 and Info metadata |
| `elapsed_seconds`, `speed` | Encoding time including audio I/O and ratio of source duration to elapsed time |

**RF64.** The CLI and Rust `wav::Reader` detect RF64 from the header and stream recordings larger than 4 GiB without seeking. The first chunk must be `ds64` with known container and audio lengths and at most 4,096 extra size entries. A zero sample count is treated as unspecified. The PCM formats and channel limits match RIFF. For live audio of unknown length use `--raw`.

The optional gapless Info frame still has a 32-bit MP3 byte count. Omit `--gapless` if the **output** would reach 4 GiB excluding ID3. An RF64 input over 4 GiB can still use gapless playback when its compressed output fits.

## Metadata and gapless playback

```sh
granule --title "Evening set" --artist "River" --album "Live" --track 2 --year 2026 \
  --genre Jazz --gapless --progress --stats set.wav set.mp3
```

Each text option adds a UTF-8 ID3v2.4 field. Supply a four-digit year. Use `--gapless` independently to prepend a CBR Info frame with the encoder delay and final padding. Compatible players can trim both ends. The frame uses its own bitrate when necessary. The audio frames are unchanged. Without any of these flags Granule writes a tag-free stream.

For WAV or a regular raw file, Granule knows the input length and can write gapless MP3 to stdout. For raw stdin or another stream with unknown length, choose a file destination so Granule can update the Info frame after encoding. The Info byte count is limited to 32 bits (less than 4 GiB excluding ID3).

```sh
granule --raw --format f32le --rate 96000 --channels 2 --gapless - live.mp3 < live.f32le
```

### Podcast metadata

For an episode longer than 83.5 seconds, try

```sh
granule --title "On location" --album "Field Notes" --artist "River" \
  --feed-url "https://example.org/feed.xml" --episode-id "field-notes-42" \
  --description "A conversation by the river" --category "Arts" --keywords "sound,nature" \
  --cover cover.jpg --chapter 0 "Introduction" --chapter 1:23.500 "Interview" \
  --gapless episode.wav episode.mp3
```

Each feature is optional. The ID3v2.4 tag precedes the optional Info frame. The encoded audio bytes stay identical.

- **Show and episode.** Use `--album` for the show and `--title` for the episode. `--podcast` sets the podcast marker (`PCST`). Any of `--feed-url` (`WFED`), `--episode-id` (`TGID`), `--description` (`TDES`), `--category` (`TCAT`) and `--keywords` (`TKWD`) also sets it. Use the RSS item GUID and an ASCII HTTP(S) feed URL. Granule stores the URL without contacting the feed. Support for these [podcast extensions](https://docs.mp3tag.de/mapping/) varies by player.
- **Cover.** `--cover FILE` embeds one JPEG or PNG of up to 16 MiB as the front cover (`APIC`). Granule checks the file signature and end marker, then embeds the original bytes. Any metadata in the image is preserved.
- **Chapters.** Repeat `--chapter TIME "Title"` in increasing order for up to 255 entries. Use seconds, `MM:SS` or `HH:MM:SS` with up to three fractional digits. Each chapter ends at the next start. The last ends at the recording duration rounded up to milliseconds. The limit is 4,294,967,295 ms. Raw streams of unknown length require file output so Granule can fill in the final time. WAV pipes can use stdout.
- **Player compatibility.** Granule writes [CHAP and an ordered CTOC](https://id3.org/id3v2-chapters-1.0) with UTF-8 titles. FFprobe 9.0.1 skipped chapters with titles longer than 126 UTF-8 bytes in our tests. Mutagen read the full titles. Keep titles short for wider compatibility.

In Rust, provide explicit start and end times in milliseconds. Use ordered, non-overlapping intervals within the recording. Write the tag once before streaming the audio.

```rust
use granule_mp3::metadata::{Chapter, Metadata, Podcast, Tags};
use std::io::{self, Write};

fn write_intro(out: &mut impl Write, cover: &[u8]) -> io::Result<()> {
    let tag = Metadata {
        tags: Tags { title: "On location", album: "Field Notes", ..Tags::default() },
        podcast: Some(Podcast { episode_id: "field-notes-42", ..Podcast::default() }),
        cover: Some(cover),
        chapters: &[
            Chapter { start_ms: 0, end_ms: 83_500, title: "Introduction" },
            Chapter { start_ms: 83_500, end_ms: 240_000, title: "Interview" },
        ],
    }.id3v2()?;
    out.write_all(&tag)
}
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

Both encoders also accept `push_i24(&[i32], out)` for sign-extended samples from −8,388,608 through 8,388,607 and `push_f32(&[f32], out)` for normalized floats. You can retry blocks rejected with `EncodeError::InvalidSample` or `EncodeError::IncompletePair` without losing samples. The following example knows the sample count before writing metadata.

```rust
use granule_mp3::{Channels, Config, Encoder, metadata::{Tags, gapless_frame}};

fn encode_mono(pcm: &[f32]) -> Result<Vec<u8>, Box<dyn std::error::Error>> {
    let config = Config::for_input(96_000, Channels::Mono, 64)?;
    let mut mp3 = Tags { title: "Morning", ..Tags::default() }.id3v2()?;
    mp3.extend(gapless_frame(config, pcm.len() as u64)?);
    let mut encoder = Encoder::new(config);
    encoder.push_f32(pcm, &mut mp3)?;
    encoder.finish(&mut mp3)?;
    Ok(mp3)
}
```

The public API includes `Config`, `Channels`, `Encoder`, `ParallelEncoder`, `inspect` and their error and result types. `SAMPLES_PER_FRAME` counts samples per channel and `DEFAULT_LOOKAHEAD` counts future frames. The default build keeps individual encoder stages private.

Both methods append complete MP3 frames. The first calls can produce zero bytes. Keep any unmatched stereo sample for the next input block. After errors other than the two input validation errors, discard the stream. `finish` consumes the encoder, drains worker threads and flushes the reservoir.

Each frame represents 1,152 samples per channel at the MP3 rate. The 48-frame lookahead spans 55,296 samples per channel. Parallel mode buffers up to four additional frames, about 105 ms at 44.1 kHz or 96 ms at 48 kHz. Analysis and the bit reservoir can delay physical output further. The encoder pads the last partial frame and emits one delay frame. Players may expose leading or trailing padding.

Use `granule_mp3::inspect(config, &mp3)` on a complete tag-free recording to check boundaries, headers and reservoir offsets. For an audio check, decode with an independent tool such as FFmpeg or mpg123.

### Rust API additions

These examples require `granule-mp3 = "0.5"` in your Cargo dependencies.

For a complete recording in memory, use `encode` for signed 16-bit PCM, `encode_i24` for right-aligned signed 24-bit values in `i32`, or `encode_f32` for normalized floats. These helpers use the serial encoder and return a tag-free MP3.

```rust
use granule_mp3::{Channels, Config, encode};

# fn main() -> Result<(), Box<dyn std::error::Error>> {
let config = Config::new(48_000, Channels::Mono, 64)?;
let pcm = vec![0i16; 48_000];
let mp3 = encode(&pcm, config)?;
# assert!(!mp3.is_empty());
# Ok(())
# }
```

Use `EncoderWriter::auto` for the CLI's thread selection in Rust. Pass the total number of input samples per channel before resampling. This is a scheduling hint. A different actual length or block size has no effect on the choice. Use `config.prefers_parallel(samples_per_channel)` to check the recommendation without starting an encoder. WebAssembly stays serial.

```rust
use granule_mp3::{Channels, Config, EncoderWriter};

fn encode_clip(pcm: &[i16]) -> std::io::Result<Vec<u8>> {
    let config = Config::new(48000, Channels::Mono, 64).unwrap();
    let mut writer = EncoderWriter::auto(config, pcm.len() as u64, Vec::new())?;
    writer.push(pcm)?;
    writer.finish()
}
```

For longer recordings, call `into_writer` on either encoder. The adapter buffers a bounded batch of MP3 frames and handles short writes. Use the existing interleaved methods or provide equal-length left and right slices with `push_stereo`, `push_stereo_i24` or `push_stereo_f32`. Separate channels require a stereo configuration. All three methods also work on the original encoders with an extra output vector argument.

```rust
use granule_mp3::{Channels, Config, Encoder};
use std::io::Write;

fn record_stereo<W: Write>(blocks: impl Iterator<Item = (Vec<f32>, Vec<f32>)>, out: W)
    -> Result<W, Box<dyn std::error::Error>>
{
    let config = Config::new(48_000, Channels::Stereo, 96)?;
    let mut writer = Encoder::parallel(config)?.into_writer(out);
    for (left, right) in blocks {
        writer.push_stereo_f32(&left, &right)?;
    }
    Ok(writer.finish()?)
}
```

Always check the result of `finish()`. It drains pending audio, flushes the destination and returns it. Dropping the adapter skips finalization. Invalid PCM is rejected before the block is consumed. Encoding failures are wrapped in `io::Error` and destination errors pass through. Discard the stream after either failure, even if the destination accepted only a few bytes.

For WAV input, start with `wav::Reader::new(input)?` on any `Read` source. Use `Config::for_input(reader.sample_rate(), reader.channels(), kbps)?` and pass each block returned by `read_samples` to `push_f32`. The reader returns the total number of interleaved values written. Zero marks the end of the data chunk. See the [WAV example](https://github.com/djschilling/granule-mp3/blob/v0.5.1/examples/encode_wav.rs).

#### Reserving output space

A single call can release older frames held by the bit reservoir. The final call also drains the 48-frame lookahead, pending worker jobs and the analysis delay. For example, finishing five seconds of 44.1 kHz stereo at 320 kbit/s can emit over 50 KiB. Query each bound immediately before the corresponding call. Both bounds count **additional bytes** of tag-free audio. Pass the input sample count **per channel** before resampling.

```rust
use granule_mp3::{Channels, Config, Encoder};

fn encode_blocks(blocks: &[Vec<i16>]) -> Result<Vec<u8>, Box<dyn std::error::Error>> {
    let config = Config::new(44_100, Channels::Stereo, 320)?;
    let mut encoder = Encoder::parallel(config)?;
    let mut out = Vec::new();
    for block in blocks {
        out.try_reserve(encoder.max_push_bytes(block.len() / 2))?;
        encoder.push(block, &mut out)?;
    }
    out.try_reserve(encoder.max_finish_bytes())?;
    encoder.finish(&mut out)?;
    Ok(out)
}
```

## Run the examples from source

Extract `granule-0.5.1-source.tar.gz` from [the 0.5.1 release](https://github.com/djschilling/granule-mp3/releases/tag/v0.5.1). Run these commands from the directory containing `Cargo.toml` with your own input files. The streaming example expects 48 kHz mono PCM in signed 16-bit little-endian format.

```sh
cargo run --release --locked --example encode_wav -- episode.wav > episode.mp3
cargo run --release --locked --example streaming < voice.pcm > voice.mp3
```

To try the CLI from the same directory without installing it, use `cargo run --release --locked --` in place of `granule`.
