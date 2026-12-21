// SPDX-License-Identifier: LGPL-2.0-or-later
//! Pipe raw signed 16-bit little-endian PCM through the reference encoder.
use flame_reference::Encoder;
use granule_mp3::{Channels, Config};
use std::io::{self, Read, Write};

fn main() -> Result<(), Box<dyn std::error::Error>> {
    let args: Vec<_> = std::env::args().skip(1).collect();
    let [hz, channels, kbps] = args.as_slice() else {
        return Err("usage: encode <input-hz> <1|2> <kbps> < in.s16le > out.mp3".into());
    };
    let channels = match channels.as_str() {
        "1" => Channels::Mono,
        "2" => Channels::Stereo,
        _ => return Err("expected 1 or 2 channels".into()),
    };
    let config = Config::for_input(hz.parse()?, channels, kbps.parse()?)?;
    let mut encoder = Encoder::new(config)?;
    let mut input = io::stdin().lock();
    let mut output = io::stdout().lock();
    let mut buf = [0u8; 16384];
    let mut pcm = Vec::with_capacity(buf.len() / 2);
    let mut mp3 = Vec::new();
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
        mp3.clear();
        encoder.push(&pcm, &mut mp3)?;
        output.write_all(&mp3)?;
    }
    if pending != 0 {
        return Err("incomplete PCM sample or channel pair".into());
    }
    mp3.clear();
    encoder.finish(&mut mp3)?;
    output.write_all(&mp3)?;
    output.flush()?;
    Ok(())
}
