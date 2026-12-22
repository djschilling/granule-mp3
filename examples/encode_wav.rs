// SPDX-License-Identifier: LGPL-2.0-or-later
//! Encode a PCM or float WAV file to stdout.
//! cargo run --release --example encode_wav -- episode.wav > episode.mp3
use granule_mp3::{Config, Encoder, wav};
use std::fs::File;
use std::io::{self, BufReader};

fn main() -> Result<(), Box<dyn std::error::Error>> {
    let path = std::env::args_os()
        .nth(1)
        .ok_or("expected an input WAV path")?;
    let mut wav = wav::Reader::new(BufReader::new(File::open(path)?))?;
    let config = Config::for_input(wav.sample_rate(), wav.channels(), 96)?;
    let mut writer = Encoder::parallel(config)?.into_writer(io::stdout().lock());
    let mut pcm = [0.; 4096];
    loop {
        let n = wav.read_samples(&mut pcm)?;
        if n == 0 {
            break;
        }
        writer.push_f32(&pcm[..n])?;
    }
    drop(writer.finish()?);
    Ok(())
}
