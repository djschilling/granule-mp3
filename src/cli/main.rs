// SPDX-License-Identifier: LGPL-2.0-or-later
//! Encode WAV files and raw PCM streams using the Granule library.

mod batch;
mod stats;
mod stream;
mod tags;
use granule_mp3::wav;

use granule_mp3::{Channels, Config, metadata::gapless_frame};
use stats::Stats;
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
       granule [OPTIONS] --batch DIR INPUT...

Use - for standard input or output. Existing files are never overwritten.
RIFF and RF64 WAV input supports 16/24-bit PCM or 32-bit float, mono or stereo, from 44100 Hz.
Higher rates are downsampled to 44100 or 48000 Hz.
Short inputs use one thread by default (up to 50 ms mono or 25 ms stereo).
Longer inputs normally use four threads unless multiple files share the CPU.

Options:
  -b, --bitrate KBPS   Total bitrate in kbit/s [default: 96]
      --serial         Use one thread per file
      --parallel       Use four threads per file
      --batch DIR      Encode to DIR/<stem>.mp3, continuing on errors
      --jobs N|auto    Concurrent batch files (default: 1, at most available CPUs)
                       Results are reported in input order
      --raw            Read raw interleaved little-endian PCM
      --format FORMAT  Raw samples: s16le (default), s24le or f32le
      --rate HZ        Raw input sample rate (at least 44100)
      --channels N     Raw input channel count (1 or 2)
      --progress       Show progress on stderr
      --stats          Show duration, output size and speed on stderr
      --stats-json     Write one JSON result per input to stderr
                       (cannot be combined with --stats or --progress)
      --gapless        Add an Info frame with encoder delay and padding
                       (raw stdin requires a file destination)
      --title TEXT     Set ID3v2.4 title
      --artist TEXT    Set artist
      --album TEXT     Set album
      --track TEXT     Set track number
      --year YYYY      Set recording year
      --genre TEXT     Set genre
      --cover FILE     Embed a JPEG or PNG front cover (up to 16 MiB)
      --chapter TIME TITLE
                       Add a chapter at seconds, MM:SS or HH:MM:SS
                       (optional .mmm, repeat in order, raw stdin needs file output)
      --podcast        Mark as podcast (also implied by the next five options)
      --feed-url URL   Podcast RSS feed URL
      --episode-id ID  Episode identifier or RSS GUID
      --description TEXT  Episode description
      --category TEXT  Podcast category
      --keywords TEXT  Podcast keywords
  -h, --help           Show this help
  -V, --version        Show the version
      --license        Show the license and upstream notices

Examples:
  granule -b 128 input.wav output.mp3
  granule --batch mp3 --jobs auto --stats-json first.wav second.wav
  granule --raw --rate 48000 --channels 1 -b 64 - - < voice.pcm > voice.mp3

Licensed under LGPL-2.0-or-later. Includes code adapted from FLAME and LAME.
Run granule --license for details. No warranty.";

type Result<T> = std::result::Result<T, Box<dyn std::error::Error>>;

struct Job {
    input: PathBuf,
    output: PathBuf,
}

fn jobs(paths: Vec<OsString>, batch: Option<PathBuf>) -> Result<Vec<Job>> {
    let Some(dir) = batch else {
        let [input, output]: [OsString; 2] = paths
            .try_into()
            .map_err(|_| "expected INPUT and OUTPUT (see --help)")?;
        return Ok(vec![Job {
            input: input.into(),
            output: output.into(),
        }]);
    };
    if paths.is_empty() || dir.as_os_str().is_empty() || dir.as_os_str() == "-" {
        return Err("expected --batch DIR INPUT... (see --help)".into());
    }
    let mut jobs = Vec::with_capacity(paths.len());
    let mut names = std::collections::HashSet::new();
    for path in paths {
        if path == "-" {
            return Err("--batch requires file inputs, not stdin".into());
        }
        let input = PathBuf::from(path);
        let name = input.file_name().ok_or("expected an input file name")?;
        let output = dir.join(name).with_extension("mp3");
        if !names.insert(output.clone()) {
            return Err(format!("multiple inputs map to {}", output.display()).into());
        }
        jobs.push(Job { input, output });
    }
    fs::create_dir_all(&dir).map_err(|e| format!("{}: {e}", dir.display()))?;
    Ok(jobs)
}

struct Options {
    jobs: Vec<Job>,
    batch: bool,
    raw: Option<(u32, Channels, Format)>,
    progress: bool,
    stats: bool,
    json: bool,
    gapless: bool,
    tags: tags::TagOptions,
    bitrate: u16,
    plan: batch::Plan,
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
    let mut batch = None;
    let mut concurrency = None;
    let mut json = false;
    let mut raw = false;
    let mut force_serial = None;
    let (mut rate, mut channels) = (None, None);
    let mut bitrate = 96;
    let (mut progress, mut stats, mut gapless) = (false, false, false);
    let mut format = None;
    let mut tags = tags::TagOptions::default();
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
            Some(flag @ ("--serial" | "--parallel")) => {
                let serial = flag == "--serial";
                if force_serial.is_some_and(|prev| prev != serial) {
                    return Err("--serial and --parallel cannot be combined".into());
                }
                force_serial = Some(serial);
            }
            Some("--raw") => raw = true,
            Some("--progress") => progress = true,
            Some("--stats") => stats = true,
            Some("--stats-json") => json = true,
            Some("--jobs") => {
                if concurrency.is_some() {
                    return Err("expected only one --jobs option".into());
                }
                concurrency = Some(batch::Jobs::parse(args.next())?);
            }
            Some("--batch") => {
                if batch.is_some() {
                    return Err("expected only one --batch directory".into());
                }
                batch = Some(PathBuf::from(
                    args.next().ok_or("expected a directory after --batch")?,
                ));
            }
            Some("--gapless") => gapless = true,
            Some("--format") => {
                format = Some(match args.next().as_deref().and_then(|s| s.to_str()) {
                    Some("s16le") => Format::S16,
                    Some("s24le") => Format::S24,
                    Some("f32le") => Format::F32,
                    _ => return Err("expected --format s16le, s24le or f32le".into()),
                });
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
                tags.parse(flag, &mut args)?;
            }
            _ => paths.push(arg),
        }
    }
    if json && (stats || progress) {
        return Err("--stats-json cannot be combined with --stats or --progress".into());
    }
    let raw = match (raw, rate, channels) {
        (true, Some(hz), Some(ch)) => Some((hz, ch, format.unwrap_or(Format::S16))),
        (false, None, None) if format.is_none() => None,
        (true, _, _) => return Err("--raw requires --rate and --channels".into()),
        _ => return Err("--rate, --channels and --format require --raw".into()),
    };
    if concurrency.is_some() && batch.is_none() {
        return Err("--jobs requires --batch".into());
    }
    let batch_mode = batch.is_some();
    let jobs = jobs(paths, batch)?;
    let plan = concurrency
        .unwrap_or(batch::Jobs::Limit(1))
        .plan(&jobs, force_serial);
    Ok(Some(Options {
        progress,
        stats,
        json,
        gapless,
        tags,
        batch: batch_mode,
        jobs,
        raw,
        bitrate,
        plan,
    }))
}

fn encode_one(opts: &Options, job: &Job) -> Result<Stats> {
    let stdout = job.output.as_os_str() == "-";
    let mut file_len = None;
    let reader: Box<dyn Read> = if job.input.as_os_str() == "-" {
        Box::new(io::stdin().lock())
    } else {
        let file = File::open(&job.input).map_err(|e| format!("{}: {e}", job.input.display()))?;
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
    let serial = opts
        .plan
        .force_serial
        .unwrap_or_else(|| total.is_some_and(|n| !config.prefers_parallel(n)));
    let needs_end_time = opts.tags.has_chapters() && total.is_none();
    if needs_end_time && stdout {
        return Err("--chapter needs a file destination for raw PCM of unknown length".into());
    }
    let id3 = opts.tags.id3v2(total, hz)?;
    let id3_len = id3.len();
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
        out.write_all(&id3)?;
        drop(id3);
        out.write_all(&info)?;
        let mut audio = input.take(len.unwrap_or(u64::MAX));
        let result = stream::encode(config, serial, format, &mut audio, out, |n| {
            if opts.progress && last.elapsed() >= Duration::from_millis(200) {
                let seconds = n as f64 / f64::from(hz);
                let progress = |message: std::fmt::Arguments<'_>| {
                    if opts.plan.workers > 1 {
                        eprintln!("{}: {message}", job.input.display());
                    } else {
                        eprint!("\r{message}");
                    }
                };
                if let Some(total) = total {
                    progress(format_args!(
                        "Encoding {:3.0}% ({seconds:.1} s)",
                        (100. * n as f64 / total as f64).min(99.)
                    ));
                } else {
                    progress(format_args!("Encoding {seconds:.1} s"));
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
        let mut file =
            File::create_new(&job.output).map_err(|e| format!("{}: {e}", job.output.display()))?;
        let result = encode(&mut file).and_then(|counts| {
            if needs_end_time {
                let final_tag = opts.tags.id3v2(Some(counts.0), hz)?;
                if final_tag.len() != id3_len {
                    return Err("chapter tag size changed during encoding".into());
                }
                file.rewind()?;
                file.write_all(&final_tag)?;
            }
            if opts.gapless && total.is_none() {
                file.seek(SeekFrom::Start(id3_len as u64))?;
                file.write_all(&gapless_frame(config, counts.0)?)?;
                file.flush()?;
            }
            Ok(counts)
        });
        if result.is_err() {
            drop(file);
            let _ = fs::remove_file(&job.output);
        }
        result?
    };
    let seconds = samples as f64 / f64::from(hz);
    if opts.progress {
        if opts.plan.workers > 1 {
            eprintln!("{}: Encoded 100% ({seconds:.2} s)", job.input.display());
        } else {
            eprintln!("\rEncoded 100% ({seconds:.2} s)     ");
        }
    }
    Ok(Stats {
        config,
        serial,
        samples,
        bytes: bytes + (id3_len + info.len()) as u64,
        elapsed: start.elapsed(),
    })
}

fn run(opts: Options) -> ExitCode {
    let mut status = ExitCode::SUCCESS;
    batch::run(
        &opts.plan,
        opts.jobs.len(),
        |i| {
            let job = &opts.jobs[i];
            if opts.batch && opts.plan.workers == 1 && (opts.progress || opts.stats) {
                eprintln!("{} -> {}", job.input.display(), job.output.display());
            }
            encode_one(&opts, job).map_err(|error| error.to_string())
        },
        |i, result| {
            let job = &opts.jobs[i];
            if opts.plan.workers > 1 && opts.stats {
                eprintln!("{} -> {}", job.input.display(), job.output.display());
            }
            match result {
                Ok(stats) => {
                    if opts.stats || opts.json {
                        stats.print(job, opts.json);
                    }
                }
                Err(error) => {
                    status = ExitCode::FAILURE;
                    if opts.json {
                        stats::error(Some(job), &error);
                    } else if opts.batch {
                        eprintln!("granule: {}: {error}", job.input.display());
                    } else {
                        eprintln!("granule: {error}");
                    }
                }
            }
        },
    );
    status
}

fn main() -> ExitCode {
    match parse() {
        Ok(Some(opts)) => run(opts),
        Ok(None) => ExitCode::SUCCESS,
        Err(e) => {
            // Parsing may have failed before reaching the reporting option.
            if env::args_os()
                .skip(1)
                .take_while(|a| a != "--")
                .any(|a| a == "--stats-json")
            {
                stats::error(None, &e.to_string());
            } else {
                eprintln!("granule: {e}");
            }
            ExitCode::FAILURE
        }
    }
}
