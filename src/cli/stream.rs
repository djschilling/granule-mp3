// SPDX-License-Identifier: LGPL-2.0-or-later
use granule_mp3::{Config, Encoder, ParallelEncoder};
use std::io::{Read, Write};

pub fn encode(
    config: Config,
    serial: bool,
    mut input: impl Read,
    mut output: impl Write,
) -> Result<(), Box<dyn std::error::Error>> {
    let channels = config.channels();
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
    let mut pcm = Vec::with_capacity(buf.len() / 2);
    let mut pending = 0;
    loop {
        let read = input.read(&mut buf[pending..])?;
        if read == 0 {
            break;
        }
        let total = pending + read;
        pending = total % (2 * channels.count());
        let end = total - pending;
        pcm.clear();
        pcm.extend(
            buf[..end]
                .as_chunks::<2>()
                .0
                .iter()
                .copied()
                .map(i16::from_le_bytes),
        );
        buf.copy_within(end..total, 0);
        match &mut encoder {
            Mode::Serial(enc) => enc.push(&pcm, &mut mp3)?,
            Mode::Parallel(enc) => enc.push(&pcm, &mut mp3)?,
        }
        output.write_all(&mp3)?;
        mp3.clear();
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
    Ok(())
}
