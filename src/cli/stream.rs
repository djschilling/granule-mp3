// SPDX-License-Identifier: LGPL-2.0-or-later
use crate::wav::Format;
use granule_mp3::{Config, Encoder, ParallelEncoder};
use std::io::{Read, Write};

/// Return the per-channel input sample count and encoded audio bytes.
pub fn encode(
    config: Config,
    serial: bool,
    format: Format,
    mut input: impl Read,
    mut output: impl Write,
    mut progress: impl FnMut(u64),
) -> Result<(u64, u64), Box<dyn std::error::Error>> {
    let stride = format.bytes() * config.channels().count();
    enum Mode {
        Serial(Encoder),
        Parallel(ParallelEncoder),
    }
    let mut encoder = if serial {
        Mode::Serial(Encoder::new(config))
    } else {
        Mode::Parallel(Encoder::parallel(config)?)
    };
    let mut mp3 = Vec::new();
    let mut buf = [0u8; 16384];
    let mut integers = Vec::new();
    let mut wide = Vec::new();
    let mut floats = Vec::new();
    let (mut pending, mut samples, mut bytes) = (0, 0, 0);
    loop {
        let read = input.read(&mut buf[pending..])?;
        if read == 0 {
            break;
        }
        let total = pending + read;
        pending = total % stride;
        let end = total - pending;
        let block = &buf[..end];
        match format {
            Format::S16 => {
                integers.clear();
                integers.extend(
                    block
                        .as_chunks::<2>()
                        .0
                        .iter()
                        .copied()
                        .map(i16::from_le_bytes),
                );
                match &mut encoder {
                    Mode::Serial(enc) => enc.push(&integers, &mut mp3)?,
                    Mode::Parallel(enc) => enc.push(&integers, &mut mp3)?,
                }
            }
            Format::S24 | Format::S24In32 => {
                wide.clear();
                // Extensible WAV left-aligns 24 significant bits in a 32-bit container.
                wide.extend(block.chunks_exact(format.bytes()).map(|b| {
                    let s = &b[b.len() - 3..];
                    i32::from_le_bytes([0, s[0], s[1], s[2]]) >> 8
                }));
                match &mut encoder {
                    Mode::Serial(enc) => enc.push_i24(&wide, &mut mp3)?,
                    Mode::Parallel(enc) => enc.push_i24(&wide, &mut mp3)?,
                }
            }
            Format::F32 => {
                floats.clear();
                floats.extend(
                    block
                        .as_chunks::<4>()
                        .0
                        .iter()
                        .copied()
                        .map(f32::from_le_bytes),
                );
                match &mut encoder {
                    Mode::Serial(enc) => enc.push_f32(&floats, &mut mp3)?,
                    Mode::Parallel(enc) => enc.push_f32(&floats, &mut mp3)?,
                }
            }
        }
        buf.copy_within(end..total, 0);
        output.write_all(&mp3)?;
        bytes += mp3.len() as u64;
        mp3.clear();
        samples += (end / stride) as u64;
        progress(samples);
    }
    if pending != 0 {
        return Err("incomplete PCM sample or channel pair".into());
    }
    match encoder {
        Mode::Serial(enc) => enc.finish(&mut mp3)?,
        Mode::Parallel(enc) => enc.finish(&mut mp3)?,
    }
    output.write_all(&mp3)?;
    output.flush()?;
    Ok((samples, bytes + mp3.len() as u64))
}
