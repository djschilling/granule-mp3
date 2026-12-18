// SPDX-License-Identifier: LGPL-2.0-or-later
//! Paired in-memory timing. Validation, file I/O and PCM conversion are untimed.
use granule_mp3::{Channels, Config, Encoder, inspect};
use std::io::{self, Read};
use std::time::Instant;

fn main() -> Result<(), Box<dyn std::error::Error>> {
    let args: Vec<_> = std::env::args().skip(1).collect();
    let serial = args.last().is_some_and(|s| s == "--serial");
    let both = args.last().is_some_and(|s| s == "--both");
    let [hz, channels, kbps, repeats] = &args[..args.len() - usize::from(serial || both)] else {
        return Err(
            "usage: compare <Hz> <channels> <kbps> <repeats> [--serial|--both] < audio.s16le"
                .into(),
        );
    };
    let channels = match channels.as_str() {
        "1" => Channels::Mono,
        "2" => Channels::Stereo,
        _ => return Err("expected 1 or 2 channels".into()),
    };
    let config = Config::new(hz.parse()?, channels, kbps.parse()?)?;
    let mut raw = Vec::new();
    io::stdin().read_to_end(&mut raw)?;
    if raw.is_empty() || !raw.len().is_multiple_of(2 * channels.count()) {
        return Err("invalid PCM size".into());
    }
    let pcm: Vec<_> = raw
        .as_chunks::<2>()
        .0
        .iter()
        .copied()
        .map(i16::from_le_bytes)
        .collect();
    let mut baseline: [Option<Vec<u8>>; 2] = [None, None];
    let mut output = Vec::new();
    let frames = (pcm.len() / channels.count()).div_ceil(1152) + 1;
    for round in 0..=repeats.parse::<usize>()? {
        // Try each of the six possible orders once per block. The
        // original paired benchmark still alternates Rust and C.
        let order: &[usize] = if both {
            &[
                [0, 1, 2],
                [1, 2, 0],
                [2, 0, 1],
                [2, 1, 0],
                [1, 0, 2],
                [0, 2, 1],
            ][round % 6]
        } else if round.is_multiple_of(2) {
            &[0, 1]
        } else {
            &[1, 0]
        };
        for &which in order {
            output.clear();
            let start = Instant::now();
            if which == 2 || (which == 0 && serial) {
                let mut encoder = Encoder::new(config);
                for chunk in pcm.chunks(4096 * channels.count()) {
                    encoder.push(chunk, &mut output)?;
                }
                encoder.finish(&mut output)?;
            } else if which == 0 {
                let mut encoder = Encoder::parallel(config)?;
                for chunk in pcm.chunks(4096 * channels.count()) {
                    encoder.push(chunk, &mut output)?;
                }
                encoder.finish(&mut output)?;
            } else {
                let mut encoder = flame_reference::Encoder::new(config)?;
                for chunk in pcm.chunks(4096 * channels.count()) {
                    encoder.push(chunk, &mut output)?;
                }
                encoder.finish(&mut output)?;
            }
            let ns = start.elapsed().as_nanos();
            assert_eq!(inspect(config, &output)?.frames, frames);
            // Both Rust modes must produce exactly the same bytes.
            let first = baseline[which % 2].get_or_insert_with(|| output.clone());
            assert!(output == *first, "non-deterministic output");
            println!(
                "{round},{},{ns},{frames},{}",
                ["Rust", "C", "Rust-serial"][which],
                output.len()
            );
        }
    }
    assert_eq!(
        baseline[0].as_ref().unwrap().len(),
        baseline[1].as_ref().unwrap().len()
    );
    Ok(())
}
