// SPDX-License-Identifier: LGPL-2.0-or-later
//! Encode a 16-bit PCM WAV file to stdout.
//! cargo run --release --example encode_wav -- episode.wav > episode.mp3
use granule_mp3::{Config, Encoder};
use std::fs::File;
use std::io::{self, BufReader, Read, Write};

// Reuse the CLI's RIFF parser to skip metadata and validate channel alignment.
#[path = "../src/cli/wav.rs"]
mod wav;

fn main() -> Result<(), Box<dyn std::error::Error>> {
    let path = std::env::args_os()
        .nth(1)
        .ok_or("expected an input WAV path")?;
    let mut input = BufReader::new(File::open(path)?);
    let (rate, channels, mut remaining) = wav::header(&mut input)?;
    let config = Config::for_input(rate, channels, 96)?;
    let mut encoder = Encoder::parallel(config)?;
    let mut output = io::stdout().lock();
    let mut bytes = [0; 8192];
    let mut pcm = Vec::with_capacity(bytes.len() / 2);
    let mut mp3 = Vec::new();

    // Read only the data chunk. Each block contains complete samples or pairs.
    while remaining > 0 {
        let len = remaining.min(bytes.len() as u64) as usize;
        input.read_exact(&mut bytes[..len])?;
        remaining -= len as u64;
        pcm.clear();
        pcm.extend(
            bytes[..len]
                .as_chunks::<2>()
                .0
                .iter()
                .copied()
                .map(i16::from_le_bytes),
        );
        encoder.push(&pcm, &mut mp3)?;
        output.write_all(&mp3)?;
        mp3.clear();
    }
    encoder.finish(&mut mp3)?;
    output.write_all(&mp3)?;
    output.flush()?;
    Ok(())
}
