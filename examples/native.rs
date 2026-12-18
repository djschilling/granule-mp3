// SPDX-License-Identifier: LGPL-2.0-or-later
//! Native CBR pipeline with 48 future frames and RDOQ.
#[path = "../src/cli/stream.rs"]
mod stream;
#[path = "../src/cli/wav.rs"]
pub mod wav;

use granule_mp3::{Channels, Config};
use std::io;

fn main() -> Result<(), Box<dyn std::error::Error>> {
    let args: Vec<_> = std::env::args().skip(1).collect();
    let serial = args.last().is_some_and(|s| s == "--serial");
    let [hz, channels, kbps] = &args[..args.len() - usize::from(serial)] else {
        return Err(
            "usage: native <44100|48000> <1|2> <kbps> [--serial] < in.s16le > out.mp3".into(),
        );
    };
    let channels = match channels.as_str() {
        "1" => Channels::Mono,
        "2" => Channels::Stereo,
        _ => return Err("expected 1 or 2 channels".into()),
    };
    let config = Config::new(hz.parse()?, channels, kbps.parse()?)?;
    stream::encode(
        config,
        serial,
        wav::Format::S16,
        io::stdin().lock(),
        io::stdout().lock(),
        |_| {},
    )?;
    Ok(())
}
