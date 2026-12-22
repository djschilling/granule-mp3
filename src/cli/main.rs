// SPDX-License-Identifier: LGPL-2.0-or-later
//! Encode WAV files and raw PCM streams using the Granule library.

mod stream;
use granule_mp3::wav;

use granule_mp3::{
    Channels, Config,
    metadata::{Tags, gapless_frame},
};
use std::{
    env,
    ffi::OsString,
    fs::{self, File},
    io::{self, BufRead, BufReader, Read, Seek, SeekFrom, Write},
    path::PathBuf,
    process::ExitCode,
    time::{Duration, Instant},
};
use wav::Format;

const HELP: &str = "\
Granule encodes WAV or raw PCM to constant-bitrate MP3.

Usage: granule [OPTIONS] INPUT OUTPUT

Use - for standard input or output. Existing files are never overwritten.
WAV input supports 16/24-bit PCM or 32-bit float, mono or stereo, from 44100 Hz.
Higher rates are downsampled to 44100 or 48000 Hz.

Options:
  -b, --bitrate KBPS   Total bitrate in kbit/s [default: 96]
      --serial         Use one thread instead of four
      --raw            Read raw interleaved little-endian PCM
      --format FORMAT  Raw samples: s16le (default), s24le or f32le
      --rate HZ        Raw input sample rate (at least 44100)
      --channels N     Raw input channel count (1 or 2)
      --progress       Show progress on stderr
      --stats          Show duration, output size and speed on stderr
      --gapless        Add an Info frame with encoder delay and padding
                       (raw stdin requires a file destination)
      --title TEXT     Set ID3v2.4 title
      --artist TEXT    Set artist
      --album TEXT     Set album
      --track TEXT     Set track number
      --year YYYY      Set recording year
      --genre TEXT     Set genre
  -h, --help           Show this help
  -V, --version        Show the version
      --license        Show the license and upstream notices

Examples:
  granule -b 128 input.wav output.mp3
  granule --raw --rate 48000 --channels 1 -b 64 - - < voice.pcm > voice.mp3

Licensed under LGPL-2.0-or-later. Includes code adapted from FLAME and LAME.
Run granule --license for details. No warranty.";

type Result<T> = std::result::Result<T, Box<dyn std::error::Error>>;

struct Options {
    input: PathBuf,
    output: PathBuf,
    raw: Option<(u32, Channels, Format)>,
    progress: bool,
    stats: bool,
    gapless: bool,
    id3: Vec<u8>,
    bitrate: u16,
    serial: bool,
}

fn number(args: &mut impl Iterator<Item = OsString>, name: &str) -> Result<u32> {
    args.next()
        .and_then(|v| v.to_str()?.parse().ok())
        .ok_or_else(|| format!("expected a number after {name}").into())
}

fn parse() -> Result<Option<Options>> {
    let mut args = env::args_os().skip(1);
    if args.len() == 0 {
        println!("{HELP}");
        return Ok(None);
    }
    let mut paths = Vec::new();
    let (mut raw, mut serial) = (false, false);
    let (mut rate, mut channels) = (None, None);
    let mut bitrate = 96;
    let (mut progress, mut stats, mut gapless) = (false, false, false);
    let mut format = None;
    let mut fields = [const { String::new() }; 6];
    const TAGS: [&str; 6] = [
        "--title", "--artist", "--album", "--track", "--year", "--genre",
    ];
    while let Some(arg) = args.next() {
        match arg.to_str() {
            Some("-h" | "--help") => {
                println!("{HELP}");
                return Ok(None);
            }
            Some("-V" | "--version") => {
                println!("granule {}", env!("CARGO_PKG_VERSION"));
                return Ok(None);
            }
            Some("--license") => {
                print!(
                    "{}\n{}",
                    include_str!("../../NOTICE.md"),
                    include_str!("../../COPYING")
                );
                return Ok(None);
            }
            Some("--") => {
                paths.extend(args);
                break;
            }
            Some("--serial") => serial = true,
            Some("--raw") => raw = true,
            Some("--progress") => progress = true,
            Some("--stats") => stats = true,
            Some("--gapless") => gapless = true,
            Some("--format") => {
                format = Some(match args.next().as_deref().and_then(|s| s.to_str()) {
                    Some("s16le") => Format::S16,
                    Some("s24le") => Format::S24,
                    Some("f32le") => Format::F32,
                    _ => return Err("expected --format s16le, s24le or f32le".into()),
                });
            }
            Some(flag) if TAGS.contains(&flag) => {
                let value = args
                    .next()
                    .and_then(|a| a.into_string().ok())
                    .filter(|s| !s.is_empty())
                    .ok_or_else(|| format!("expected UTF-8 text after {flag}"))?;
                fields[TAGS.iter().position(|&k| k == flag).unwrap()] = value;
            }
            Some("-b" | "--bitrate") => {
                bitrate =
                    u16::try_from(number(&mut args, "--bitrate")?).map_err(|_| "invalid bitrate")?
            }
            Some("--rate") => rate = Some(number(&mut args, "--rate")?),
            Some("--channels") => {
                channels = Some(match number(&mut args, "--channels")? {
                    1 => Channels::Mono,
                    2 => Channels::Stereo,
                    _ => return Err("expected --channels 1 or 2".into()),
                })
            }
            Some(flag) if flag.starts_with('-') && flag != "-" => {
                return Err(format!("unknown option {flag}").into());
            }
            _ => paths.push(arg),
        }
    }
    let [input, output]: [OsString; 2] = paths
        .try_into()
        .map_err(|_| "expected INPUT and OUTPUT (see --help)")?;
    let raw = match (raw, rate, channels) {
        (true, Some(hz), Some(ch)) => Some((hz, ch, format.unwrap_or(Format::S16))),
        (false, None, None) if format.is_none() => None,
        (true, _, _) => return Err("--raw requires --rate and --channels".into()),
        _ => return Err("--rate, --channels and --format require --raw".into()),
    };
    let [title, artist, album, track, year, genre] = &fields;
    let id3 = Tags {
        title,
        artist,
        album,
        track,
        year,
        genre,
    }
    .id3v2()?;
    Ok(Some(Options {
        progress,
        stats,
        gapless,
        id3,
        input: input.into(),
        output: output.into(),
        raw,
        bitrate,
        serial,
    }))
}

fn run() -> Result<()> {
    let Some(opts) = parse()? else {
        return Ok(());
    };
    let stdout = opts.output.as_os_str() == "-";
    let mut file_len = None;
    let reader: Box<dyn Read> = if opts.input.as_os_str() == "-" {
        Box::new(io::stdin().lock())
    } else {
        let file = File::open(&opts.input).map_err(|e| format!("{}: {e}", opts.input.display()))?;
        let meta = file.metadata()?;
        if meta.is_file() {
            file_len = Some(meta.len());
        }
        Box::new(file)
    };
    let mut input = BufReader::new(reader);
    let (hz, ch, format, len) = match opts.raw {
        Some((hz, ch, format)) => (hz, ch, format, file_len),
        None => {
            let (hz, ch, format, len) = wav::header(&mut input)?;
            (hz, ch, format, Some(len))
        }
    };
    let config = Config::for_input(hz, ch, opts.bitrate)?;
    let stride = (ch.count() * format.bytes()) as u64;
    if len.is_some_and(|n| !n.is_multiple_of(stride)) {
        return Err("incomplete PCM sample or channel pair".into());
    }
    let total = len.map(|bytes| bytes / stride);
    let info = if opts.gapless {
        if total.is_none() && stdout {
            return Err("--gapless needs a file destination for raw PCM of unknown length".into());
        }
        gapless_frame(config, total.unwrap_or(1))?
    } else {
        Vec::new()
    };

    if opts.raw.is_some() && input.fill_buf()?.is_empty() {
        return Err("empty PCM input".into());
    }
    let start = Instant::now();
    let mut last = start;
    let encode = |out: &mut dyn Write| -> Result<(u64, u64)> {
        out.write_all(&opts.id3)?;
        out.write_all(&info)?;
        let mut audio = input.take(len.unwrap_or(u64::MAX));
        let result = stream::encode(config, opts.serial, format, &mut audio, out, |n| {
            if opts.progress && last.elapsed() >= Duration::from_millis(200) {
                let seconds = n as f64 / f64::from(hz);
                if let Some(total) = total {
                    eprint!(
                        "\rEncoding {:3.0}% ({seconds:.1} s)",
                        (100. * n as f64 / total as f64).min(99.)
                    );
                } else {
                    eprint!("\rEncoding {seconds:.1} s");
                }
                last = Instant::now();
            }
        })?;
        if len.is_some() && audio.limit() != 0 {
            return Err("truncated audio data".into());
        }
        Ok(result)
    };
    let (samples, bytes) = if stdout {
        encode(&mut io::stdout().lock())?
    } else {
        let mut file = File::create_new(&opts.output)
            .map_err(|e| format!("{}: {e}", opts.output.display()))?;
        let result = encode(&mut file).and_then(|counts| {
            if opts.gapless && total.is_none() {
                file.seek(SeekFrom::Start(opts.id3.len() as u64))?;
                file.write_all(&gapless_frame(config, counts.0)?)?;
                file.flush()?;
            }
            Ok(counts)
        });
        if result.is_err() {
            drop(file);
            let _ = fs::remove_file(&opts.output);
        }
        result?
    };
    let seconds = samples as f64 / f64::from(hz);
    if opts.progress {
        eprintln!("\rEncoded 100% ({seconds:.2} s)     ");
    }
    if opts.stats {
        let elapsed = start.elapsed().as_secs_f64().max(1e-9);
        let speed = seconds / elapsed;
        let size = bytes + (opts.id3.len() + info.len()) as u64;
        let mode = if opts.serial { "serial" } else { "parallel" };
        eprintln!(
            "{mode}, {samples} samples/channel, {seconds:.3} s, {hz} -> {} Hz, {} ch, {} kbit/s, {size} bytes, {elapsed:.3} s elapsed, {speed:.2}x realtime",
            config.sample_rate(),
            ch.count(),
            config.kbps()
        );
    }
    Ok(())
}

fn main() -> ExitCode {
    match run() {
        Ok(()) => ExitCode::SUCCESS,
        Err(e) => {
            eprintln!("granule: {e}");
            ExitCode::FAILURE
        }
    }
}
