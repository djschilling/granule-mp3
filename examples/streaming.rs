// SPDX-License-Identifier: LGPL-2.0-or-later
//! Pipe signed little-endian 16-bit mono PCM at 48 kHz to stdin.
//! cargo run --release --example streaming < voice.pcm > voice.mp3
use granule_mp3::{Channels, Config, Encoder};
use std::io::{self, Read};

fn main() -> Result<(), Box<dyn std::error::Error>> {
    let mut encoder =
        Encoder::new(Config::new(48_000, Channels::Mono, 64)?).into_writer(io::stdout().lock());
    let mut input = io::stdin().lock();
    let mut bytes = [0; 8192];
    let mut pcm = Vec::with_capacity(bytes.len() / 2);
    let mut pending = 0;
    loop {
        let read = input.read(&mut bytes[pending..])?;
        if read == 0 {
            break;
        }
        // A pipe can split a sample across two reads.
        let (samples, tail) = bytes[..pending + read].as_chunks::<2>();
        pcm.clear();
        pcm.extend(samples.iter().copied().map(i16::from_le_bytes));
        pending = tail.len();
        if let [byte] = tail {
            bytes[0] = *byte;
        }

        encoder.push(&pcm)?;
    }
    if pending != 0 {
        return Err("incomplete 16-bit PCM sample".into());
    }
    drop(encoder.finish()?);
    Ok(())
}
