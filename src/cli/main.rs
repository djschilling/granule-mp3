// SPDX-License-Identifier: LGPL-2.0-or-later
//! Encode 16-bit WAV files and raw PCM streams using the Granule library.

mod stream;
mod wav;

use granule_mp3::{Channels, Config};
use std::{
    env,
    ffi::OsString,
    fs::{self, File},
    io::{self, BufRead, BufReader, Read, Write},
    path::PathBuf,
    process::ExitCode,
};

const HELP: &str = "\
Granule encodes WAV or raw PCM to constant-bitrate MP3.

Usage: granule [OPTIONS] INPUT OUTPUT

Use - for standard input or output. Existing files are never overwritten.
WAV input must be 16-bit integer PCM, mono or stereo, at 44100 Hz or higher.
Higher rates are downsampled to 44100 or 48000 Hz.

Options:
  -b, --bitrate KBPS   Total bitrate in kbit/s [default: 96]
      --serial         Use one thread instead of four
      --raw            Read interleaved signed 16-bit little-endian PCM
      --rate HZ        Raw input sample rate (at least 44100)
      --channels N     Raw input channel count (1 or 2)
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
    raw: Option<(u32, Channels)>,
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
    let mut paths = Vec::new();
    let (mut raw, mut serial) = (false, false);
    let (mut rate, mut channels) = (None, None);
    let mut bitrate = 96;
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
        (true, Some(hz), Some(ch)) => Some((hz, ch)),
        (false, None, None) => None,
        (true, _, _) => return Err("--raw requires --rate and --channels".into()),
        _ => return Err("--rate and --channels require --raw".into()),
    };
    Ok(Some(Options {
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
    let reader: Box<dyn Read> = if opts.input.as_os_str() == "-" {
        Box::new(io::stdin().lock())
    } else {
        Box::new(File::open(&opts.input).map_err(|e| format!("{}: {e}", opts.input.display()))?)
    };
    let mut input = BufReader::new(reader);
    let (hz, ch, len) = match opts.raw {
        Some((hz, ch)) => (hz, ch, None),
        None => {
            let (hz, ch, len) = wav::header(&mut input)?;
            (hz, ch, Some(len))
        }
    };
    let config = Config::for_input(hz, ch, opts.bitrate)?;
    if len.is_none() && input.fill_buf()?.is_empty() {
        return Err("empty PCM input".into());
    }
    let encode = |out: &mut dyn Write| -> Result<()> {
        if let Some(size) = len {
            let mut audio = input.take(size);
            stream::encode(config, opts.serial, &mut audio, out)?;
            if audio.limit() != 0 {
                return Err("truncated WAV audio data".into());
            }
        } else {
            stream::encode(config, opts.serial, input, out)?;
        }
        Ok(())
    };
    if opts.output.as_os_str() == "-" {
        encode(&mut io::stdout().lock())
    } else {
        let mut file = File::create_new(&opts.output)
            .map_err(|e| format!("{}: {e}", opts.output.display()))?;
        let result = encode(&mut file);
        if result.is_err() {
            drop(file);
            let _ = fs::remove_file(&opts.output);
        }
        result
    }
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
