// SPDX-License-Identifier: LGPL-2.0-or-later
//! Encode a PCM or float WAV file to stdout.
//! cargo run --release --example encode_wav -- episode.wav > episode.mp3
use granule_mp3::Config;
use std::fs::File;
use std::io::{self, BufReader, Read};

// Reuse the CLI's RIFF parser to skip metadata and validate channel alignment.
#[path = "../src/cli/stream.rs"]
mod stream;
#[path = "../src/cli/wav.rs"]
mod wav;

fn main() -> Result<(), Box<dyn std::error::Error>> {
    let path = std::env::args_os()
        .nth(1)
        .ok_or("expected an input WAV path")?;
    let mut input = BufReader::new(File::open(path)?);
    let (rate, channels, format, len) = wav::header(&mut input)?;
    let config = Config::for_input(rate, channels, 96)?;
    let mut audio = input.take(len);
    stream::encode(
        config,
        false,
        format,
        &mut audio,
        io::stdout().lock(),
        |_| {},
    )?;
    if audio.limit() != 0 {
        return Err("truncated WAV audio data".into());
    }
    Ok(())
}
